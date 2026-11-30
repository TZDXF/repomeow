//! 窗口控制命令:托盘迷你弹窗、主窗口的显示/隐藏,以及 macOS 上整页缩放时
//! 把系统交通灯(红黄绿)重新对齐到缩放后的标题栏中线。

use tauri::AppHandle;

use crate::error::AppResult;
use crate::tray;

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

#[cfg(target_os = "macos")]
mod macos_traffic_lights {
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
            .map_or(16.0, |position| position.x)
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
