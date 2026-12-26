//! 窗口控制命令:托盘迷你弹窗、主窗口的显示/隐藏,以及 macOS 上整页缩放时
//! 把系统交通灯(红黄绿)重新对齐到缩放后的标题栏中线。

use tauri::AppHandle;

use crate::error::AppResult;
use crate::tray;

/// macOS 原生交通灯的初始位置(逻辑 pt),主窗口配置与代码心跳独立浮窗共用。
/// `useUiZoom` 启动与窗口尺寸变化时会经 `sync_macos_traffic_lights` 按 36pt 顶栏居中重挂,
/// 动态创建的浮窗不在 `app.windows` 配置里,`config_start_x` 也回落到同一个横向起点。
#[cfg(target_os = "macos")]
pub(crate) const MACOS_TRAFFIC_LIGHT_START_X_PT: f64 = 16.0;
#[cfg(target_os = "macos")]
pub(crate) const MACOS_TRAFFIC_LIGHT_INITIAL_Y_PT: f64 = 20.0;

/// 显示主窗口并聚焦;带 project_id 时前端跳转到该项目详情页。
#[tauri::command]
pub fn show_main_window(app: AppHandle, project_id: Option<i64>) -> AppResult<()> {
    tray::show_main_window(&app, project_id);
    Ok(())
}

/// 隐藏托盘迷你弹窗(如弹窗内按下 Esc)。
#[tauri::command]
pub fn hide_tray_popup(app: AppHandle) -> AppResult<()> {
    tray::hide_popup(&app);
    Ok(())
}

/// 切换当前窗口的 WebView DevTools(开发者模式 F12)。
/// 依赖 Cargo `devtools` feature:release 构建默认裁剪 DevTools API,无该 feature 时此方法不存在。
#[tauri::command]
pub fn toggle_devtools(window: tauri::WebviewWindow) -> AppResult<()> {
    if window.is_devtools_open() {
        window.close_devtools();
    } else {
        window.open_devtools();
    }
    Ok(())
}

/// 把系统交通灯(close/miniaturize/zoom)按标题栏中线重新摆位。
///
/// 整页缩放(`setZoom`)放大的是 WebView 里的 CSS px,标题栏随之前后变高变矮,而 AppKit 的
/// 三个按钮是固定 14×14pt、由 tao 的 `inset_traffic_lights` 只按 `trafficLightPosition`
/// 定位(容器高度 = 按钮高 + y,按钮纵向 offset 取 AppKit 默认值)。实测结果:
/// - 50%/90% 标题栏变矮,按钮纵向中心落到标题栏以下,压进内容区;
/// - 150%/200% 标题栏变高,按钮贴着顶部,明显不在中线。
/// 运行期没有 Tauri/JS 侧入口能改这个位置(只有构建期的 `trafficLightPosition`),
/// 所以这里在 macOS 主线程上直接改 AppKit 的标题栏容器与三个标准按钮。
///
/// 做法(与 Electron 的 trafficLightPosition 同期语义一致):容器高度设成标题栏的
/// 渲染高度(逻辑 pt),`origin.y` 贴窗口顶边,三个按钮的 `origin.y` 取容器内居中,
/// x 与间距按配置值写回(窗口尺寸变化会让 AppKit 把按钮复位到 x=9 的默认位置)。
/// 按钮必须留在容器内:AppKit 对容器外区域的按钮既不绘制也不派发点击
/// (实测容器 34pt、按钮下移到容器外时 `hitTest` 命中的是 contentView)。
///
/// `height` 由前端按「`--titlebar-height` 的 CSS px × 当前缩放倍率」算好后传入(pt)。
#[tauri::command]
pub fn sync_macos_traffic_lights(window: tauri::WebviewWindow, height: f64) -> AppResult<()> {
    #[cfg(target_os = "macos")]
    macos_traffic_lights::center_in_titlebar(&window, height);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, height);
    }
    Ok(())
}

/// 让 WebView 接受「非 key 窗口上的第一次点击」,触屏上点一下即生效。
///
/// 每个页面开始加载时调用;macOS 之外是空操作。
pub fn prepare_webview(webview: &tauri::Webview<tauri::Wry>) {
    #[cfg(target_os = "macos")]
    macos_first_mouse::install(webview);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = webview;
    }
}

#[cfg(target_os = "macos")]
mod macos_traffic_lights {
    use super::MACOS_TRAFFIC_LIGHT_START_X_PT;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSWindow, NSWindowButton};
    use tauri::{Manager, WebviewWindow};

    /// 在 macOS 主线程上把三个交通灯按钮居中到高 `height`(pt)的标题栏容器里。
    ///
    /// 命令本身跑在 IPC 线程,AppKit 的视图操作只能在主线程做,于是整段调度过去;
    /// `ns_window()` 也在主线程闭包内取,避免跨线程持有只在当前 autorelease pool
    /// 内有效的裸指针。
    pub(super) fn center_in_titlebar(window: &WebviewWindow, height: f64) {
        if !height.is_finite() || height <= 0.0 {
            return;
        }
        // 横向起点取配置里的 trafficLightPosition.x:窗口尺寸变化会让 AppKit 把按钮
        // 复位到 x=9 的默认位置,重挂时必须按配置值(16)写回去,否则灯会左移压住留白。
        let start_x = config_start_x(window);
        let task_window = window.clone();
        let _ = window.run_on_main_thread(move || {
            // 窗口已销毁时 ns_window() 直接失败,静默降级(缩放进退不影响其它功能)
            let Ok(ptr) = task_window.ns_window() else {
                return;
            };
            // SAFETY: 主线程上,且窗口刚由 ns_window() 确认存活
            unsafe { apply(ptr, height, start_x) };
        });
    }

    /// 从 tauri.macos.conf.json 读交通灯的横向起点(`trafficLightPosition.x`,逻辑 pt);
    /// 配置缺失时按实测默认 16。
    fn config_start_x(window: &WebviewWindow) -> f64 {
        let handle = window.app_handle();
        handle
            .config()
            .app
            .windows
            .iter()
            .find(|config| config.label == window.label())
            .and_then(|config| config.traffic_light_position.as_ref())
            .map_or(MACOS_TRAFFIC_LIGHT_START_X_PT, |position| position.x)
            .max(0.0)
    }

    /// # Safety
    /// 必须在主线程调用,`ns_window` 必须是本进程存活的窗口指针。
    unsafe fn apply(ns_window: *mut std::ffi::c_void, height: f64, start_x: f64) {
        let Some(window) = (unsafe { Retained::retain(ns_window.cast::<NSWindow>()) }) else {
            return;
        };
        let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else {
            return;
        };
        let Some(mini) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) else {
            return;
        };
        let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) else {
            return;
        };
        // 标题栏容器是 close 的 superview 的 superview(与 tao 的 inset_traffic_lights 一致)
        let Some(container) = close.superview().and_then(|view| view.superview()) else {
            return;
        };

        let window_height = window.frame().size.height;
        let button_height = close.frame().size.height;
        // 标题栏比按钮还矮时不压缩按钮(最小取按钮高度),避免把按钮挤出容器
        let target = height.max(button_height);

        let mut container_frame = container.frame();
        container_frame.size.height = target;
        container_frame.origin.y = window_height - target;
        container.setFrame(container_frame);

        // 间距取当前布局(它与按钮水平位置无关,恒为系统默认 23pt)
        let space_between = mini.frame().origin.x - close.frame().origin.x;
        let origin_y = (target - button_height) / 2.0;
        for (index, button) in [&close, &mini, &zoom].into_iter().enumerate() {
            let mut rect = button.frame();
            rect.origin.x = start_x + index as f64 * space_between;
            rect.origin.y = origin_y;
            button.setFrameOrigin(rect.origin);
        }
    }
}

/// macOS:窗口不是 key window 时,落在它上面的点击会先被问一句 `acceptsFirstMouse:`;
/// 视图回答 NO,就只把窗口激活,不再向页面派发任何事件。wry 的实现固定返回构建属性
/// `accept_first_mouse`(默认 false),Tauri 只在 `WebviewWindowBuilder` 上暴露这个属性,
/// 由 `tauri.conf.json` 创建的主窗口没有对应的配置项可设。
///
/// 实测(macOS 27.3 + 触摸屏):窗口未激活时手指点一下,`acceptsFirstMouse:` 被问 22 次、
/// 全部回答 NO,页面收不到任何事件;窗口激活之后同一根手指点一下就正常触发 click。
/// 这就是「从别的应用切回来,第一下不算点击」。
///
/// 这里在 WebView 就绪后把它所属的类上该方法的实现换掉。语义比 `accept_first_mouse(true)`
/// 收窄一档:只有接了触摸屏才一律接受——触屏上没有「先点一下聚焦」的习惯;没有触摸屏的
/// Mac 保持系统惯例,第一下点击只激活窗口。
///
/// 该选择子与签名是 AppKit 的公开约定,不随 wry 版本变化;若将来类上找不到这个方法,
/// `install` 静默不生效(退回现状,不会更糟)。
#[cfg(target_os = "macos")]
mod macos_first_mouse {
    use objc2::runtime::{AnyObject, Bool, Imp, Sel};
    use objc2::{available, msg_send, sel, MainThreadMarker};
    use objc2_app_kit::NSScreen;
    use tauri::{Webview, Wry};

    /// `-[NSView acceptsFirstMouse:]` 的实现签名:(self, 选择子, 事件) → ObjC 的 `BOOL`
    type AcceptsFirstMouse =
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;

    unsafe extern "C-unwind" fn accepts_first_mouse(
        _this: *mut AnyObject,
        _selector: Sel,
        _event: *mut AnyObject,
    ) -> Bool {
        Bool::new(has_touch_screen())
    }

    /// 是否有屏幕支持直接触摸。`NSScreen.touchCapabilities` 是 macOS 27 才有的 API,
    /// 之前的系统没有直触,按「没有触摸屏」处理。
    pub(super) fn has_touch_screen() -> bool {
        let Some(main_thread) = MainThreadMarker::new() else {
            return false;
        };
        if !available!(macos = 27.0) {
            return false;
        }
        NSScreen::screens(main_thread).iter().any(|screen| {
            // NSScreenTouchCapabilitiesMultiTouch = 1 << 0;没有触摸能力为 0
            let capabilities: usize = unsafe { msg_send![&*screen, touchCapabilities] };
            capabilities != 0
        })
    }

    pub(super) fn install(webview: &Webview<Wry>) {
        // 所有 WebView 共用同一个类,重复调用只是把实现再换成同一个函数
        let _ = webview.with_webview(|platform| {
            // SAFETY: 闭包在主线程执行,inner() 是本进程存活的 WKWebView 指针
            let view = unsafe { &*platform.inner().cast::<AnyObject>() };
            // SAFETY: view 在主线程上存活;两个函数指针等宽,accepts_first_mouse 符合
            // AcceptsFirstMouse 的签名(调用方按 AppKit 约定传参)
            unsafe {
                replace(
                    view,
                    std::mem::transmute::<AcceptsFirstMouse, Imp>(accepts_first_mouse),
                );
            }
        });
    }

    /// 把 `view` 所属的类上 `acceptsFirstMouse:` 的实现换成 `implementation`。
    ///
    /// # Safety
    ///
    /// `view` 必须是主线程上存活的对象,`implementation` 必须符合 [`AcceptsFirstMouse`] 的签名。
    unsafe fn replace(view: &AnyObject, implementation: Imp) {
        if let Some(method) = view.class().instance_method(sel!(acceptsFirstMouse:)) {
            unsafe { method.set_implementation(implementation) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::define_class;
        use objc2::runtime::NSObject;
        use objc2::AnyThread;

        define_class!(
            #[unsafe(super(NSObject))]
            #[thread_kind = AnyThread]
            struct StubWebView;

            impl StubWebView {
                #[unsafe(method(acceptsFirstMouse:))]
                fn accepts_first_mouse(&self, _event: Option<&AnyObject>) -> bool {
                    false
                }
            }
        );

        unsafe extern "C-unwind" fn always_yes(
            _this: *mut AnyObject,
            _selector: Sel,
            _event: *mut AnyObject,
        ) -> Bool {
            Bool::YES
        }

        fn accepts_first_mouse(view: &AnyObject) -> bool {
            // SAFETY: 桩对象存活;acceptsFirstMouse: 接受任意事件参数(包括空)
            unsafe { msg_send![view, acceptsFirstMouse: std::ptr::null::<AnyObject>()] }
        }

        #[test]
        fn replaces_accepts_first_mouse_on_the_webview_class() {
            // SAFETY: 调用 NSObject 的 init,语义与 objc2 文档里定义类的构造方式一致
            let stub: objc2::rc::Retained<StubWebView> =
                unsafe { msg_send![super(StubWebView::alloc().set_ivars(())), init] };
            let view: &AnyObject = &stub;
            assert!(!accepts_first_mouse(view));

            // SAFETY: 桩对象存活;两个函数指针等宽,always_yes 符合 AcceptsFirstMouse 的签名
            unsafe {
                replace(
                    view,
                    std::mem::transmute::<AcceptsFirstMouse, Imp>(always_yes),
                );
            }
            assert!(accepts_first_mouse(view));
        }
    }
}

/// 自绘标题栏的缩放不进入全屏 Space。返回还原后的宽度，供触摸拖窗同步计算抓取点。
#[cfg(target_os = "macos")]
#[tauri::command]
pub fn macos_titlebar_zoom(
    window: tauri::WebviewWindow,
    restore_only: bool,
) -> AppResult<Option<f64>> {
    if window.label() != "main" || objc2::MainThreadMarker::new().is_none() {
        return Ok(None);
    }
    let Ok(ptr) = window.ns_window() else {
        return Ok(None);
    };
    // SAFETY: 指针来自主线程上存活的窗口。
    Ok(unsafe { zoom_frame(ptr, restore_only) })
}

#[cfg(target_os = "macos")]
unsafe fn zoom_frame(ptr: *mut std::ffi::c_void, restore_only: bool) -> Option<f64> {
    use objc2::rc::Retained;
    use objc2_app_kit::{NSWindow, NSWindowStyleMask};
    use std::cell::Cell;
    // 只服务主窗口。保存 AppKit 全局坐标，不和 WebView 的屏幕坐标混算。
    thread_local! {
        static NORMAL: Cell<Option<[f64;4]>> = const { Cell::new(None) };
    }
    // SAFETY: 已确认当前处于主线程，且从存活的 Tauri 窗口获取指针。
    let win = (unsafe { Retained::retain(ptr.cast::<NSWindow>()) })?;
    if win.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return None;
    }
    let screen = win.screen()?;
    let bounds = screen.visibleFrame();
    let mut frame = win.frame();
    let filled = (frame.size.width - bounds.size.width).abs() < 2.
        && (frame.size.height - bounds.size.height).abs() < 2.;
    if filled || win.isZoomed() {
        if let Some([x, y, w, h]) = NORMAL.take() {
            frame.size.width = w.min(bounds.size.width);
            frame.size.height = h.min(bounds.size.height);
            frame.origin.x = x.clamp(
                bounds.origin.x,
                bounds.origin.x + (bounds.size.width - frame.size.width),
            );
            frame.origin.y = y.clamp(
                bounds.origin.y,
                bounds.origin.y + (bounds.size.height - frame.size.height),
            );
            win.setFrame_display(frame, true);
        } else {
            if win.isZoomed() {
                win.zoom(None);
            }
            if win.frame().size == frame.size {
                frame.size.width = (bounds.size.width * 0.8)
                    .max(win.minSize().width)
                    .min(bounds.size.width);
                frame.size.height = (bounds.size.height * 0.8)
                    .max(win.minSize().height)
                    .min(bounds.size.height);
                frame.origin.x = bounds.origin.x + (bounds.size.width - frame.size.width) / 2.;
                frame.origin.y = bounds.origin.y + (bounds.size.height - frame.size.height) / 2.;
                win.setFrame_display(frame, true);
            }
        }
        return Some(win.frame().size.width);
    }
    if !restore_only {
        NORMAL.set(Some([
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        ]));
        win.setFrame_display(bounds, true);
    }
    None
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn sync_titlebar_touch_region(
    window: tauri::WebviewWindow,
    left: f64,
    right: f64,
    height: f64,
) -> AppResult<()> {
    use std::ffi::c_void;
    extern "C" {
        fn rm_titlebar_region(
            web: *mut c_void,
            left: f64,
            right: f64,
            height: f64,
            zoom: unsafe extern "C" fn(*mut c_void, bool),
        );
    }
    unsafe extern "C" fn zoom(ptr: *mut c_void, restore_only: bool) {
        // SAFETY: 仅由 AppKit 主线程上的手势回调传入所在窗口。
        unsafe {
            zoom_frame(ptr, restore_only);
        }
    }
    if window.label() == "main"
        && [left, right, height]
            .iter()
            .all(|n| (0.0..=1.0).contains(n))
    {
        let _ = window.with_webview(move |web| {
            if macos_first_mouse::has_touch_screen() || height == 0.0 {
                // SAFETY: with_webview 保证主线程，原生层不跨线程持有 WKWebView 指针。
                unsafe {
                    rm_titlebar_region(web.inner().cast(), left, right, height, zoom);
                }
            }
        });
    }
    Ok(())
}
