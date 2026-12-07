//! 系统托盘:图标/菜单、迷你项目列表弹窗的创建与定位。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[cfg(target_os = "macos")]
use tauri::window::{Effect, EffectState, EffectsBuilder};
#[cfg(target_os = "windows")]
use tauri::window::{Effect, EffectsBuilder};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder,
};
use tauri_plugin_store::StoreExt;

/// 迷你项目列表弹窗的窗口 label
pub(crate) const TRAY_POPUP_LABEL: &str = "tray-popup";
/// 主窗口 label(tauri.conf.json 默认)
pub(crate) const MAIN_WINDOW_LABEL: &str = "main";

const POPUP_WIDTH: f64 = 360.0;
const POPUP_HEIGHT: f64 = 480.0;
/// 弹窗与托盘图标/屏幕边缘的间距(px)
const POPUP_MARGIN: f64 = 12.0;
/// 单击响应延迟:双击事件总是先于第二击的 DoubleClick 到达两次 Click,
/// 延迟等待以区分单击/双击,避免双击时弹窗闪现。Windows 由系统派发 DoubleClick,
/// 固定 300ms 即可;macOS 没有 DoubleClick 事件,延迟取系统双击间隔(见 click_delay)
#[cfg(not(target_os = "macos"))]
const CLICK_DELAY: Duration = Duration::from_millis(300);
/// 读不到系统双击间隔时的兜底值(macOS 默认 0.5s)
#[cfg(target_os = "macos")]
const DOUBLE_CLICK_FALLBACK: Duration = Duration::from_millis(500);

/// 单击代际计数:每次单击/双击 +1,延迟任务仅在自己仍是最后一代时才执行
static CLICK_GENERATION: AtomicU64 = AtomicU64::new(0);
/// 最近一次双击的时间戳(ms,UNIX epoch):Windows 派发 DoubleClick 后系统还会补发
/// 一次 Click(Up),macOS 自行判定双击后同样会有尾随单击;两处都用它丢弃尾巴
static LAST_DOUBLE_CLICK_MS: AtomicU64 = AtomicU64::new(0);
/// 双击后忽略尾随单击的**最小**时间窗口(实际取值不短于配对窗口,见 trailing_suppress_window)
const DOUBLE_CLICK_SUPPRESS: Duration = Duration::from_millis(500);
/// 最近一次单击的时间戳(ms,UNIX epoch):macOS 托盘后端不派发 DoubleClick,
/// 只能靠两次 Click 的间隔判定双击;0 表示没有可配对的单击
#[cfg(target_os = "macos")]
static LAST_CLICK_MS: AtomicU64 = AtomicU64::new(0);

/// 上一次可配对的单击时间戳,0 表示没有。
/// 只有 macOS 需要自行配对(Windows 由系统派发 DoubleClick),其他平台恒为 0,
/// 使 Windows 的单击/双击分支与改动前完全一致。
fn pairable_click_ms() -> u64 {
    #[cfg(target_os = "macos")]
    {
        LAST_CLICK_MS.load(Ordering::SeqCst)
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

/// 记录/清除可配对的单击时间戳(macOS 专用状态,其他平台为空操作)。
fn set_pairable_click_ms(value: u64) {
    #[cfg(target_os = "macos")]
    {
        LAST_CLICK_MS.store(value, Ordering::SeqCst);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = value;
    }
}

/// 本次左键单击(Click Up)的归类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftClickKind {
    /// 普通单击:延迟后切换迷你弹窗
    Single,
    /// 双击:打开主窗口(仅 macOS 需要自己配对判定)
    Double,
    /// 双击后的尾随单击(Windows 的 Click(Up) 尾巴、macOS 双击后的补发):直接丢弃
    Trailing,
}

/// 归类一次左键 Click(Up)。
///
/// - 双击窗口内的尾随单击先于一切判定被丢弃,避免双击后弹窗又被重新打开;
/// - `last_click_ms` 为上一次可配对的单击时间戳(0 表示没有),macOS 用它把两次
///   Click(Up) 配成双击;Windows 由系统派发 DoubleClick,这里恒传 0,
///   因此 Windows 的分支行为保持原样(单击延迟切换、双击直接开主窗口)。
fn classify_left_click(
    now_ms: u64,
    last_click_ms: u64,
    last_double_click_ms: u64,
    double_click_window: Duration,
) -> LeftClickKind {
    let suppress = trailing_suppress_window(double_click_window);
    // 0 是「还没有发生过双击」的哨兵值,必须先于差值判定排除:
    // 进程内首次读数是 1(见 now_millis),`1 - 0 = 1 < suppress` 会把启动后的
    // 第一次点击误判成尾随直接丢弃(Windows 同样命中)。
    if last_double_click_ms != 0
        && now_ms.saturating_sub(last_double_click_ms) < suppress.as_millis() as u64
    {
        return LeftClickKind::Trailing;
    }
    if last_click_ms != 0
        && now_ms.saturating_sub(last_click_ms) <= double_click_window.as_millis() as u64
    {
        return LeftClickKind::Double;
    }
    LeftClickKind::Single
}

/// 单击延迟:必须不短于双击配对窗口,否则第一击的弹窗会在第二击判定双击前就闪出来。
fn click_delay() -> Duration {
    #[cfg(target_os = "macos")]
    {
        double_click_window()
    }
    #[cfg(not(target_os = "macos"))]
    {
        CLICK_DELAY
    }
}

/// 双击后忽略尾随单击的实际时间窗口:取 `DOUBLE_CLICK_SUPPRESS` 与配对窗口的较大者。
///
/// 抑制窗口必须**不短于**配对窗口:双击序列里第二击之后、仍在配对窗口内的补发 Click
/// 都要按尾巴丢弃;若抑制窗口更短(用户把系统双击间隔调到 >500ms 时),
/// 这段滞后的补发 Click 会被判成一次 Single,表现为「打开主窗口后又弹一次列表」。
/// Windows 的配对窗口固定 300ms,取 max 后仍是 500ms,行为与改动前一致。
fn trailing_suppress_window(double_click_window: Duration) -> Duration {
    DOUBLE_CLICK_SUPPRESS.max(double_click_window)
}

/// 系统双击间隔(可被用户在「系统设置 → 鼠标/触控板」调整)。
#[cfg(target_os = "macos")]
fn double_click_window() -> Duration {
    let secs = objc2_app_kit::NSEvent::doubleClickInterval();
    if secs > 0.0 && secs.is_finite() {
        Duration::from_secs_f64(secs)
    } else {
        DOUBLE_CLICK_FALLBACK
    }
}

/// 弹窗最近一次显示完成的时间戳(ms,UNIX epoch)
static LAST_POPUP_SHOWN_MS: AtomicU64 = AtomicU64::new(0);
/// 显示后忽略失焦自动收起的宽限期:首次显示时,顶层窗口先经 set_focus 拿到键盘焦点,
/// 随后 WebView2 子窗口初始化完成 / 页面 autofocus 把焦点移进子 HWND,顶层窗口会收到
/// 一次 WM_KILLFOCUS(tao 转为 Focused(false)),若照常 hide 弹窗便一闪即收
const BLUR_SUPPRESS: Duration = Duration::from_millis(800);

/// 弹窗显示后的宽限期内,失焦事件视为显示过程的焦点迁移,不应触发自动收起。
pub(crate) fn should_ignore_popup_blur() -> bool {
    let last_shown = LAST_POPUP_SHOWN_MS.load(Ordering::SeqCst);
    // 0 = 弹窗还没显示过:没有宽限期可言,不能把进程起点附近的失焦当「显示瞬间的焦点迁移」
    last_shown != 0 && now_millis().saturating_sub(last_shown) < BLUR_SUPPRESS.as_millis() as u64
}

/// 进程启动时刻,作为托盘点击/弹窗时间的单调基准。
///
/// 这里刻意不用墙钟(`SystemTime`):墙钟被 NTP 校正或手动改动而回拨时,
/// `now < last` 会让 `saturating_sub` 归 0,把一次普通单击误判成双击,
/// 或让一段点击全被当成尾随单击吞掉,直到时间重新追上记录值。
/// `Instant` 单调(Unix 走 `CLOCK_MONOTONIC`,Windows 走 `QueryPerformanceCounter`),
/// 只做相对间隔比较,不需要绝对时间语义。
static TRAY_EPOCH: std::sync::LazyLock<std::time::Instant> =
    std::sync::LazyLock::new(std::time::Instant::now);

/// 距进程启动的毫秒数,**恒 ≥ 1**:0 被保留给「没有上一次单击/弹窗」的哨兵值,
/// 单调起点若正好是 0 会与哨兵混淆。
fn now_millis() -> u64 {
    TRAY_EPOCH.elapsed().as_millis() as u64 + 1
}

/// 从 ~/.repomeow/settings.json 读取字符串设置项(与前端 tauri-plugin-store 同一文件)。
/// 读取失败返回 None,调用方自行回退默认值。
pub(crate) fn read_setting_string(app: &AppHandle, key: &str) -> Option<String> {
    let path = crate::app_data_dir(app).ok()?.join("settings.json");
    let store = app.store(path).ok()?;
    store.get(key)?.as_str().map(str::to_owned)
}

/// 加载托盘 i18n 资源文件,按 settings.json 中的 language 字段选择 zh-CN/en-US。
/// 资源文件 `src-tauri/i18n/tray/<lang>.json` 由 tauri-build 打包进 resources。
/// 加载失败时按 language 走对应语言的硬编码兜底(避免 en-US 用户资源加载失败
/// 时回退到中文菜单造成界面语言不一致)
fn load_tray_texts(app: &App) -> (String, String) {
    let lang = read_setting_string(app.handle(), "language").unwrap_or_default();
    // 兜底文案按界面语言分支(原行为是统一中文,en-US 用户资源加载失败会看到
    // 英文界面 + 中文托盘菜单,界面风格不一致)
    let fallback_zh = ("显示主窗口".to_string(), "退出".to_string());
    let fallback_en = ("Show main window".to_string(), "Quit".to_string());
    let fallback = if lang == "en-US" {
        &fallback_en
    } else {
        &fallback_zh
    };
    let file_name = if lang == "en-US" {
        "en-US.json"
    } else {
        "zh-CN.json"
    };
    let path = match app.path().resolve(
        format!("i18n/tray/{file_name}"),
        tauri::path::BaseDirectory::Resource,
    ) {
        Ok(p) => p,
        Err(_) => return fallback.clone(),
    };
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return fallback.clone(),
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return fallback.clone(),
    };
    let open = value
        .get("showMainWindow")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.0.clone());
    let quit = value
        .get("quit")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.1.clone());
    (open, quit)
}

/// 创建托盘图标:左键单击切换迷你弹窗,左键双击显示主窗口,右键打开菜单。
pub(crate) fn setup(app: &App) -> tauri::Result<()> {
    let (open_text, quit_text) = load_tray_texts(app);
    let open_item = MenuItem::with_id(app, "tray-open", open_text, true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", quit_text, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip("RepoMeow")
        // 左键留给单击/双击弹窗行为,菜单仅在右键弹出
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-open" => show_main_window(app, None),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            let app = tray.app_handle();
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    position,
                    rect,
                    ..
                } => {
                    // 锚点取托盘图标矩形(而非鼠标指针位置);个别平台/状态下 rect 可能为空,回退到点击点
                    // rect 在 tauri 内是 Position/Size 枚举(可能为逻辑坐标),统一转物理坐标后再用
                    let scale = app
                        .primary_monitor()
                        .ok()
                        .flatten()
                        .map(|m| m.scale_factor())
                        .unwrap_or(1.0);
                    let icon_pos: PhysicalPosition<f64> = rect.position.to_physical(scale);
                    let icon_size: tauri::PhysicalSize<f64> = rect.size.to_physical(scale);
                    let anchor = if icon_size.width > 0.0 && icon_size.height > 0.0 {
                        IconRect {
                            center_x: icon_pos.x + icon_size.width / 2.0,
                            top: icon_pos.y,
                            bottom: icon_pos.y + icon_size.height,
                        }
                    } else {
                        IconRect {
                            center_x: position.x,
                            top: position.y,
                            bottom: position.y,
                        }
                    };
                    let now = now_millis();
                    let kind = classify_left_click(
                        now,
                        pairable_click_ms(),
                        LAST_DOUBLE_CLICK_MS.load(Ordering::SeqCst),
                        click_delay(),
                    );
                    match kind {
                        // 双击尾巴上的 Click(Up):直接忽略,不再排入延迟任务
                        LeftClickKind::Trailing => {}
                        LeftClickKind::Double => {
                            // 作废待处理的单击任务并记录双击时间(抑制随后的尾随 Click),
                            // 直接打开主窗口
                            set_pairable_click_ms(0);
                            CLICK_GENERATION.fetch_add(1, Ordering::SeqCst);
                            LAST_DOUBLE_CLICK_MS.store(now, Ordering::SeqCst);
                            show_main_window(app, None);
                        }
                        LeftClickKind::Single => {
                            set_pairable_click_ms(now);
                            // 延迟触发:若随后到来双击则该代作废,弹窗不会闪现
                            let generation = CLICK_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
                            let app = app.clone();
                            let delay = click_delay();
                            std::thread::spawn(move || {
                                std::thread::sleep(delay);
                                if CLICK_GENERATION.load(Ordering::SeqCst) == generation {
                                    // 弹窗已按这一击的结果处理,配对状态作废
                                    set_pairable_click_ms(0);
                                    toggle_popup(&app, anchor);
                                }
                            });
                        }
                    }
                }
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    // 作废待处理的单击任务并记录双击时间(抑制随后的尾随 Click),直接打开主窗口
                    CLICK_GENERATION.fetch_add(1, Ordering::SeqCst);
                    LAST_DOUBLE_CLICK_MS.store(now_millis(), Ordering::SeqCst);
                    show_main_window(app, None);
                }
                _ => {}
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// macOS 上「Dock 图标点击 → 恢复主窗口并聚焦」的接线入口。
///
/// 点击 Dock 图标时 AppKit 走的是 NSApplicationDelegate 的
/// `applicationShouldHandleReopen:hasVisibleWindows:`，Tauri 把它转成 `RunEvent::Reopen`。
/// 这是与「托盘单击/双击」「标题栏双击」「二次启动 single-instance」都不同的一条事件，`lib.rs`
/// 的事件循环回调必须显式接上它，否则点击 Dock 图标在整个应用里没有任何响应。
///
/// 入参 `has_visible_windows` 是事件自带的真实值，**从 `RunEvent::Reopen` 逐层传到**
/// [`plan_macos_reopen`] 并被**有意忽略**——它不是「要不要恢复」的依据（原因见该函数注释）。
/// 把它一路传进来（而不是在 `lib.rs` 分支里提前卖掉、或干脆不接）是为了让
/// 「该值无论 true/false 都必须恢复」这条不变式能钉在**生产决策点**上；
/// 否则只会在一个不吃任何输入的内部常量上断言，那是假守卫（质检 P2）。
/// 其他平台没有该事件（macOS 专属），Windows/Linux 的 Dock/任务栏激活由系统自行还原窗口。
#[cfg(target_os = "macos")]
pub(crate) fn handle_macos_reopen(app: &tauri::AppHandle, has_visible_windows: bool) {
    if plan_macos_reopen(has_visible_windows) {
        show_main_window(app, None);
    }
}

/// 决定 `RunEvent::Reopen` 要不要还原主窗口。
///
/// 返回 `true` 表示「还原并聚焦主窗口」(与托盘双击 / 菜单「显示主窗口」同一路径)。
///
/// ## `has_visible_windows` 是被**有意忽略**的
///
/// 该参数取自 `RunEvent::Reopen { has_visible_windows }`，语义是「NSApplication 是否找到
/// **任何**可见窗口」——全应用口径，不是「主窗口自身是否可见」。托盘迷你弹窗
/// (`TRAY_POPUP_LABEL`：`always_on_top` / `skip_taskbar` 的独立顶层窗口)开着时它为 true，
/// 而主窗口仍可能是 red-close `hide()` 后的隐藏态。若拿它做「要不要恢复」的门，
/// 「弹窗开着 + 主窗口隐藏 + 点 Dock 图标」这一支就会依旧无响应——
/// 而那恰好是本次缺陷最容易漏掉的一条路径。
///
/// 所以这里**接收但故意不使用**，并由 `macos_reopen_ignores_has_visible_windows`
/// 穷举 true/false 两端钉住「两个取值都必须恢复」。参数留着（而不是删掉）正是为了让
/// 「不得据此门控」这件事可断言、可枚举。
///
/// `cfg(any(target_os = "macos", test))`：本函数唯一的调用点 `handle_macos_reopen`
/// 是 macOS 专属（`RunEvent::Reopen` 在 Tauri 里只有 macOS 变体），所以非 macOS 的
/// **非测试**构建里它无任何可达路径：留着会被 `dead_code` 点名，而 Windows job 的
/// `clippy --all-targets -- -D warnings` 会把该警告打成 error（实测红过）。
/// 保留 `test` 一侧让非 macOS 的 lib-test 仍能编译并跑这条用例（用例本身平台无关）。
#[cfg(any(target_os = "macos", test))]
fn plan_macos_reopen(has_visible_windows: bool) -> bool {
    // 显式声明「参数有意未用」：写成 `let _ = …` 而不是删参数，
    // 既过 clippy 的未使用检查，也不让读者以为这里漏了一行逻辑。
    let _ = has_visible_windows;
    true
}

/// 显示并聚焦主窗口;带 project_id 时通知前端跳转项目详情页。
///
/// 泛型化到 `R: Runtime` 是为了让恢复主窗口这条路径能被 `tauri::test::MockRuntime`
/// 直接驱动断言(Dock 点击 / 托盘双击 / 菜单项共用它)。
pub(crate) fn show_main_window<R: tauri::Runtime>(app: &AppHandle<R>, project_id: Option<i64>) {
    hide_popup(app);
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        if let Some(id) = project_id {
            let _ = window.emit("main://navigate", serde_json::json!({ "projectId": id }));
        }
    }
}

/// 隐藏迷你弹窗(窗口保留以便下次快速显示)。
pub(crate) fn hide_popup<R: tauri::Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(TRAY_POPUP_LABEL) {
        let _ = window.hide();
    }
}

/// 托盘图标矩形(物理坐标),作为弹窗定位锚点
#[derive(Clone, Copy)]
struct IconRect {
    /// 图标水平中心
    center_x: f64,
    /// 图标上边缘
    top: f64,
    /// 图标下边缘
    bottom: f64,
}

fn toggle_popup(app: &AppHandle, anchor: IconRect) {
    if let Some(window) = app.get_webview_window(TRAY_POPUP_LABEL) {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
            return;
        }
    }
    show_popup(app, anchor);
}

/// 在托盘图标附近显示迷你弹窗(首次调用时懒创建窗口)。
fn show_popup(app: &AppHandle, anchor: IconRect) {
    let window = match app.get_webview_window(TRAY_POPUP_LABEL) {
        Some(window) => window,
        None => {
            // 透明窗口 + 系统级背景模糊(Windows Acrylic / macOS Vibrancy),
            // 让玻璃拟态皮肤下弹窗能透出桌面;其余皮肤根节点仍是不透明底色,外观不变
            let mut builder = WebviewWindowBuilder::new(
                app,
                TRAY_POPUP_LABEL,
                WebviewUrl::App("index.html#/tray".into()),
            )
            .title("RepoMeow")
            .inner_size(POPUP_WIDTH, POPUP_HEIGHT)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .visible(false);
            // transparent 仅 Windows/Linux 的 WebviewWindowBuilder 提供,macOS 上无此方法
            #[cfg(not(target_os = "macos"))]
            {
                builder = builder.transparent(true);
            }
            #[cfg(target_os = "windows")]
            {
                builder = builder.effects(EffectsBuilder::new().effect(Effect::Acrylic).build());
            }
            #[cfg(target_os = "macos")]
            {
                builder = builder.effects(
                    EffectsBuilder::new()
                        .effect(Effect::Popover)
                        .state(EffectState::FollowsWindowActiveState)
                        .build(),
                );
            }
            let result = builder.build();
            match result {
                Ok(window) => window,
                Err(e) => {
                    eprintln!("failed to create tray popup window: {e}");
                    return;
                }
            }
        }
    };

    // 默认:水平居中于托盘图标,位于其上方
    let mut x = anchor.center_x - POPUP_WIDTH / 2.0;
    let mut y = anchor.top - POPUP_HEIGHT - POPUP_MARGIN;
    if let Ok(Some(monitor)) = app.monitor_from_point(anchor.center_x, anchor.top) {
        let work = monitor.work_area();
        let (wx, wy) = (work.position.x as f64, work.position.y as f64);
        let (ww, wh) = (work.size.width as f64, work.size.height as f64);
        // 托盘位于工作区下半部分(任务栏在底部)时弹窗贴图标上方,否则贴图标下方
        let icon_mid_y = (anchor.top + anchor.bottom) / 2.0;
        y = if icon_mid_y > wy + wh / 2.0 {
            anchor.top - POPUP_HEIGHT - POPUP_MARGIN
        } else {
            anchor.bottom + POPUP_MARGIN
        };
        x = x.clamp(wx + 8.0, wx + ww - POPUP_WIDTH - 8.0);
        y = y.clamp(wy + 8.0, wy + wh - POPUP_HEIGHT - 8.0);
    }
    let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
    let _ = window.show();
    let _ = window.set_focus();
    LAST_POPUP_SHOWN_MS.store(now_millis(), Ordering::SeqCst);
    // 通知弹窗刷新项目列表(主窗口的数据变更不会同步到弹窗的独立 Pinia 实例)
    let _ = window.emit("tray-popup://refresh", ());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows 与 macOS 的双击配对窗口都按同一份 500ms 语义断言(避免用系统设置值,
    /// 该值随用户偏好变化)
    const PICK_WINDOW: Duration = Duration::from_millis(300);

    #[test]
    fn classify_left_click_marks_first_click_as_single() {
        assert_eq!(
            classify_left_click(10_000, 0, 0, PICK_WINDOW),
            LeftClickKind::Single
        );
    }

    #[test]
    fn classify_left_click_pairs_click_inside_window_as_double() {
        // 间隔 120ms < 300ms 的双击配对窗口
        assert_eq!(
            classify_left_click(10_120, 10_000, 0, PICK_WINDOW),
            LeftClickKind::Double
        );
        // 恰好等于窗口也按双击处理(系统把边界算在同一击)
        assert_eq!(
            classify_left_click(10_300, 10_000, 0, PICK_WINDOW),
            LeftClickKind::Double
        );
    }

    #[test]
    fn classify_left_click_treats_slow_second_click_as_single() {
        // 间隔 301ms > 窗口:两次独立单击,弹窗先收再开
        assert_eq!(
            classify_left_click(10_301, 10_000, 0, PICK_WINDOW),
            LeftClickKind::Single
        );
    }

    #[test]
    fn classify_left_click_drops_trailing_click_after_double() {
        // 双击后 500ms 内系统补发的 Click(Up) 一律丢弃,避免弹窗被重新打开
        assert_eq!(
            classify_left_click(10_100, 10_050, 10_000, PICK_WINDOW),
            LeftClickKind::Trailing
        );
        // 尾随单击优先于双击配对:即使上一次单击也在窗口内,仍按尾巴丢弃
        assert_eq!(
            classify_left_click(10_200, 10_150, 10_000, PICK_WINDOW),
            LeftClickKind::Trailing
        );
    }

    #[test]
    fn classify_left_click_accepts_click_after_double_window() {
        // 超过 500ms 抑制窗口的单击恢复正常,不因历史双击而永久吞掉点击
        assert_eq!(
            classify_left_click(10_600, 0, 10_000, PICK_WINDOW),
            LeftClickKind::Single
        );
    }

    /// Windows 由系统派发 DoubleClick,事件回调恒传 last_click_ms = 0:
    /// 无论间隔多短,都不会被判成 Double,分支行为与改动前一致
    #[test]
    fn classify_left_click_never_pairs_without_previous_click() {
        assert_eq!(
            classify_left_click(10_000, 0, 0, Duration::from_secs(10)),
            LeftClickKind::Single
        );
        assert_eq!(
            classify_left_click(10_001, 0, 0, Duration::from_secs(10)),
            LeftClickKind::Single
        );
    }

    /// macOS 的单击延迟取自系统双击间隔,必须是可用的正值(用户可调,但不会为 0/NaN)
    #[test]
    fn click_delay_is_usable() {
        let delay = click_delay();
        assert!(
            delay >= Duration::from_millis(50),
            "延迟过短会闪出弹窗: {delay:?}"
        );
        assert!(
            delay <= Duration::from_secs(3),
            "延迟过长会让单击明显迟钝: {delay:?}"
        );
    }

    /// 抑制窗口对**真实**的单击延迟/配对窗口成立,而不只是对硬编码常量成立:
    /// 用户把系统双击间隔调大后,抑制窗口必须跟着放大,否则双击尾巴会漏成一次单击。
    #[test]
    fn trailing_suppression_window_covers_real_click_delay() {
        let delay = click_delay();
        let suppress = trailing_suppress_window(delay);
        assert_eq!(DOUBLE_CLICK_SUPPRESS, Duration::from_millis(500));
        assert!(
            suppress >= delay,
            "抑制窗口 {suppress:?} 短于配对窗口 {delay:?},双击尾巴会漏成单击"
        );
        // 系统双击间隔 ≤ 500ms 时抑制窗口保持既有 500ms(Windows 恒为此分支)
        if delay <= DOUBLE_CLICK_SUPPRESS {
            assert_eq!(suppress, DOUBLE_CLICK_SUPPRESS);
        } else {
            assert_eq!(suppress, delay);
        }
    }

    /// 系统双击间隔大于 500ms 时(用户把双击调慢),抑制窗口跟随配对窗口放大:
    /// 第二击之后 900ms 内的补发 Click 仍算尾随,不会漏成一次 Single
    #[test]
    fn trailing_suppression_window_grows_with_slow_system_interval() {
        let slow = Duration::from_millis(900);
        assert_eq!(trailing_suppress_window(slow), slow);
        // 900ms 的配对窗口 + 900ms 的抑制窗口:双击后 850ms 的补发仍被丢弃
        assert_eq!(
            classify_left_click(10_850, 0, 10_000, slow),
            LeftClickKind::Trailing
        );
        // 旧实现(固定 500ms 抑制)在这里会漏成 Single,这就是本次修复的缺口
        assert_eq!(
            classify_left_click(10_850, 0, 10_000, PICK_WINDOW),
            LeftClickKind::Single
        );
    }

    /// 回归(真实时序):进程里第一次读数是 1,`LAST_DOUBLE_CLICK_MS` 的哨兵是 0,
    /// 若尾随判定不看哨兵,`1 - 0 = 1 < 500` 会把启动后的首次点击直接丢弃。
    /// 这里必须用真实的 `now_millis()` 起点,伪造时间戳(`10_000` 等)覆盖不到该时序。
    #[test]
    fn first_click_after_startup_is_not_trailing() {
        let now = now_millis();
        assert_eq!(
            classify_left_click(now, 0, 0, click_delay()),
            LeftClickKind::Single,
            "启动后第一次点击被当成尾随丢弃(now={now})"
        );
        // 刚启动就点、且距进程起点的毫秒数小于抑制窗口,同样不得判尾随
        assert_ne!(
            classify_left_click(now, 0, 0, click_delay()),
            LeftClickKind::Trailing
        );
    }

    /// 回归(序列):首次点击(t1)后 120ms 内的第二击必须判 Double 并打开主窗口,
    /// 而不是「第一击被吞、第二击也被吞」。勾画真实的配对流程:
    /// t1 → Single(记录 last_click),t2 = t1+120 → Double(清零 last_click,记 last_double)。
    #[test]
    fn first_click_then_quick_second_click_is_double() {
        let t1 = now_millis();
        assert_eq!(
            classify_left_click(t1, 0, 0, click_delay()),
            LeftClickKind::Single,
            "首次点击不是 Single(now={t1})"
        );
        let t2 = t1 + 120;
        assert_eq!(
            classify_left_click(t2, t1, 0, click_delay()),
            LeftClickKind::Double,
            "首次点击后 120ms 的第二击不是 Double(t1={t1}, t2={t2})"
        );
    }

    /// 弹窗失焦宽限期同样不能把「还没显示过」(哨兵 0)当成「刚显示」:
    /// 未显示过时 `should_ignore_popup_blur()` 必须为 false,否则首次失焦会被误忽略。
    #[test]
    fn popup_blur_is_not_suppressed_before_first_show() {
        // 直接调用被测函数:单测进程里没有任何测试写入 LAST_POPUP_SHOWN_MS,它始终是哨兵 0
        assert_eq!(
            LAST_POPUP_SHOWN_MS.load(Ordering::SeqCst),
            0,
            "单测进程里不应有测试写入 LAST_POPUP_SHOWN_MS"
        );
        assert!(
            !should_ignore_popup_blur(),
            "弹窗还没显示过(哨兵 0)却忽略了失焦,守卫失效(now={})",
            now_millis()
        );
    }

    /// 托盘计时基准单调且不为 0:墙钟回拨不会让它倒退,0 留给「没有上一次」哨兵
    #[test]
    fn tray_clock_is_monotonic_and_non_zero() {
        let first = now_millis();
        assert!(first >= 1, "哨兵 0 不能被真实时间占用: {first}");
        let second = now_millis();
        assert!(second >= first, "计时基准出现倒退: {first} -> {second}");
        // 相邻两次读数的差值应当很小(毫秒级),证明基准不是墙钟跳变
        assert!(
            second - first < 1_000,
            "相邻读数差值异常: {first} -> {second}"
        );
    }

    /// 抑制窗口的**上边界**必须按 `<` 判定:恰好等于窗口的那一击不再算尾随,
    /// 而在 ≤ 配对窗口时按双击处理(与 AppKit 把边界算同一击一致)。
    /// 该用例能区分 `now - last_double < suppress` 与写成 `<=` 的实现。
    #[test]
    fn trailing_suppression_upper_bound_is_exclusive() {
        let window = Duration::from_millis(800);
        let suppress = trailing_suppress_window(window);
        assert_eq!(suppress, Duration::from_millis(800));
        // 边界前一毫秒:仍在抑制窗口内 → 尾随
        assert_eq!(
            classify_left_click(10_799, 0, 10_000, window),
            LeftClickKind::Trailing
        );
        // 恰好等于抑制窗口:不再算尾随,也没有可配对的单击 → 一次正常单击
        assert_eq!(
            classify_left_click(10_800, 0, 10_000, window),
            LeftClickKind::Single
        );
    }

    // ---- Dock 图标点击恢复主窗口(TZD-201) ----

    /// `has_visible_windows` **必须被忽略**:true / false 两个取值都要还原主窗口。
    ///
    /// 这条是质检 P2 的直接判据。`has_visible_windows` 的语义是「NSApplication 是否找到
    /// **任何**可见窗口」(全应用口径),而托盘迷你弹窗是独立顶层窗口——它开着时该值为
    /// true 而主窗口仍可能隐藏。若拿它做门,「弹窗开着 + 主窗口隐藏 + 点 Dock」依旧无响应。
    ///
    /// 穷举 true/false(而不是只测一个)才是「该值不参与决策」的可判据:
    /// 写成 `if has_visible_windows { false } else { true }` 会让 true 那半变红,
    /// 写成 `has_visible_windows` 直接返回会让 false 那半变红。
    ///
    /// 注意这条的守护强度来自「参数真的从 `RunEvent::Reopen` 传下来」:
    /// `handle_macos_reopen(app, has_visible_windows)` 是唯一生产调用点,因此
    /// 在 `lib.rs` 的 Reopen 分支里加 `if has_visible_windows { 不恢复 }` 这类门时,
    /// 真实取值就进不来,接线钉会同时变红(见 delivery 的变异证据)。
    #[test]
    fn macos_reopen_ignores_has_visible_windows() {
        for has_visible_windows in [false, true] {
            assert!(
                plan_macos_reopen(has_visible_windows),
                "has_visible_windows={has_visible_windows} 时仍必须还原主窗口:"
            );
        }
    }

    /// 接线钉:`lib.rs` 的事件循环回调必须真的把 `RunEvent::Reopen` 接进来、
    /// **把事件自带的 `has_visible_windows` 原样传下来**、且这个回调必须真被
    /// `.run(...)` 挂上去。
    ///
    /// 纯函数用例只证明「该还原」,不证明「真接上了」——两者是两件事。这里用
    /// 源码级断言钉住 `lib.rs`(同仓库 `java/tests.rs` 与 `mac_terminal.rs` 的接线钉做法):
    /// 事件处理必须用 `match` 分派(单分支 `if let Exit` 无法容纳 Dock 事件),
    /// `RunEvent::Reopen` 分支的处置必须是调 tray 的恢复入口并传下该值,
    /// 且这个函数被 `.run()` 引用。
    #[test]
    fn run_event_loop_wires_reopen_to_restore() {
        // 注释里就写着 `RunEvent::Reopen` 这几个字,全文 contains 在真接线被删掉后
        // 仍会通过(java/tests.rs 踩过这个坑),所以先滤掉注释行。
        let code: String = include_str!("lib.rs")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        // ① 事件处理函数本体:收窄到 `fn handle_run_event(` 之后,避免别处的
        //    (如 setup 里)字符让它误过。
        let body = code
            .split("fn handle_run_event(")
            .nth(1)
            .expect("lib.rs 应当有 handle_run_event(app_handle, event) 作为事件处理入口");

        assert!(
            body.contains("tauri::RunEvent::Reopen {"),
            "事件处理必须分派 RunEvent::Reopen(Dock 点击/LaunchServices 重新激活): {body}"
        );
        // 事件自带的 `has_visible_windows` 必须被**绑出来并传给** tray 层:
        // 若改成 `Reopen { .. } => tray::handle_macos_reopen(app_handle, false)`
        // (在分支里提前卖掉该值),tray 层的函数仍会绿——那是假接线。
        // 空白归一(去掉所有空白字符)后再断言,只比「符号序列」,不依赖换行缩进。
        let flat: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            flat.contains("has_visible_windows"),
            "Reopen 分支必须把事件自带的 has_visible_windows 绑出来,不得写成 `..`: {body}"
        );
        assert!(
            flat.contains("tray::handle_macos_reopen(app_handle,has_visible_windows)"),
            "Reopen 分支必须把 has_visible_windows 原样传给 tray::handle_macos_reopen \
             (不得在分支里提前卖掉、或用固定值): {body}"
        );
        // 回归守护一:不得在**真实决策点**上加 `has_visible_windows` 门。
        // 这是质检 P2 指出的坑——加在这里时用户最需要的「弹窗开着 + 主窗口隐藏」这支失效。
        assert!(
            !flat.contains("ifhas_visible_windows"),
            "不得在 lib.rs 的 Reopen 分支用 has_visible_windows 做门(应原样传给 tray 层并在那里有意忽略): {body}"
        );
        // 回归守护二:不得退回「单分支 if let Exit」的写法——那种写法里 Reopen
        // 根本无处可落,正是本次缺陷的形态。
        assert!(
            !body.contains("if let tauri::RunEvent::Exit ="),
            "事件处理必须用 match 分派,不能退回 `if let RunEvent::Exit`(后者会漏掉 Reopen): {body}"
        );

        // ② 挂载点:写好了却忘记接到 `.run()` 上,用户侧同样没有任何响应,
        //    所以「事件处理函数存在」与「它被注册为事件循环回调」需分开断言。
        //    空白字符先归一,避免因格式调整(换行缩进)误红。
        let squeezed: String = code.split_whitespace().collect();
        assert!(
            squeezed.contains(".run(handle_run_event)"),
            "handle_run_event 必须真的被 .run(...) 注册为事件循环回调,否则写对了也不生效"
        );
    }
}
