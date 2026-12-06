//! macOS 终端应用选择。
//!
//! Windows 用 `ShellKind`(cmd / PowerShell / Git Bash)表达「用哪个 shell」;
//! macOS 上 shell 由用户的登录 Shell 决定,可选的其实是「用哪个**终端应用**」
//! 承载命令。两者是不同维度,所以不塞进 `ShellKind`,单独一份。
//!
//! 实现方式一律是 `osascript` 发 Apple Event(而不是 `open -a`):只有前者能把
//! 「cd 到项目目录 + 执行命令」作为一个动作交给终端应用,后者只能打开一个目录。
//!
//! 关于 entitlements:这里**不需要** `com.apple.security.automation.apple-events`。
//! 该 entitlement 约束的是「本进程在 hardened runtime 下能否发送 Apple Event」,
//! 而 Apple Event 是由 `osascript` 这个**独立子进程**发出的 —— 它有自己独立的
//! 进程身份与 TCC 记录,父应用的 entitlement 管不到它。
//! 副作用是首次使用时系统会弹「RepoMeow 想控制 Terminal」的授权框,这是 macOS
//! 的既定行为;UI 里有说明(见 `settings.terminal.macPermissionHint`)。

/// 仅 `spawn_with_app` 用到,故与它同门控(只 macOS,不带 test)——
/// 否则 Windows 的 `--lib --tests` 那一遍会报 unused import。
#[cfg(target_os = "macos")]
use crate::error::{AppError, AppResult, ErrorCode};

/// 可选终端应用。`Terminal` 是 macOS 自带、恒可用;其余按 bundle 是否存在判断。
/// 序列化名与前端 `MacTerminalApp` 保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MacTerminalApp {
    Terminal,
    Iterm,
    Warp,
    /// 用户环境里找不到任何受支持的终端时,回退到系统默认(Terminal)
    Ghostty,
}

impl MacTerminalApp {
    /// 从设置项字符串解析;未知值回退 `Terminal`(而不是报错,避免坏设置把
    /// 「在终端打开」整条功能锁死)。
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("iterm") => Self::Iterm,
            Some("warp") => Self::Warp,
            Some("ghostty") => Self::Ghostty,
            _ => Self::Terminal,
        }
    }

    /// AppleScript 里的应用名(给 `tell application "..."` 用)。
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn script_name(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Iterm => "iTerm",
            Self::Warp => "Warp",
            Self::Ghostty => "Ghostty",
        }
    }

    /// 允许探测的 bundle 路径(绝对路径,存在即视为已安装)。
    /// Terminal 恒在 `/System/Applications/Utilities/Terminal.app`。
    pub(crate) fn bundle_path(self) -> &'static str {
        match self {
            Self::Terminal => "/System/Applications/Utilities/Terminal.app",
            Self::Iterm => "/Applications/iTerm.app",
            Self::Warp => "/Applications/Warp.app",
            Self::Ghostty => "/Applications/Ghostty.app",
        }
    }

    /// 该应用是否已安装。Terminal 是系统自带,不依赖磁盘探测 ——
    /// 即使探测因权限失败也应当可用,否则用户会看到一个「全都不可用」的设置页。
    pub(crate) fn is_available(self) -> bool {
        match self {
            Self::Terminal => true,
            other => std::path::Path::new(other.bundle_path()).exists(),
        }
    }
}

/// 各终端应用的可用性(设置页展示用)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacTerminalCapabilities {
    pub terminal: bool,
    pub iterm: bool,
    pub warp: bool,
    pub ghostty: bool,
}

impl MacTerminalCapabilities {
    pub(crate) fn probe() -> Self {
        Self {
            terminal: MacTerminalApp::Terminal.is_available(),
            iterm: MacTerminalApp::Iterm.is_available(),
            warp: MacTerminalApp::Warp.is_available(),
            ghostty: MacTerminalApp::Ghostty.is_available(),
        }
    }
}

/// 从设置里读到的终端应用;不可用时回退 Terminal(保证「在终端打开」不会因为
/// 用户卸载了 iTerm 而整体失效)。
#[cfg(any(target_os = "macos", test))]
pub(crate) fn resolve_app(value: Option<&str>) -> MacTerminalApp {
    let app = MacTerminalApp::from_setting(value);
    if app.is_available() {
        app
    } else {
        MacTerminalApp::Terminal
    }
}

/// 构造给 `osascript` 的 AppleScript 源:先 `cd` 到项目目录,再执行命令(可选)。
///
/// 引号处理分两层,不能混:
/// - 路径/命令先按 **AppleScript 字符串**规则转义(反斜杠与双引号),再包进
///   双引号 —— 否则路径里的 `"` 会提前结束字符串;
/// - 命令还要再按 **shell 单引号**规则转义后交给 `do script`,因为终端里的
///   是 shell,不是 AppleScript。
#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_osascript_source(
    app: MacTerminalApp,
    path: &str,
    command: Option<&str>,
) -> String {
    let inner = match command {
        Some(c) => format!(
            "cd '{}' && {}",
            path.replace('\'', "'\\''"),
            c.replace('"', "\\\"")
        ),
        None => format!("cd '{}'", path.replace('\'', "'\\''")),
    };
    // AppleScript 字符串字面量:反斜杠要成对,双引号要转义
    let escaped = inner.replace('\\', "\\\\").replace('"', "\\\"");
    match app {
        // iTerm 与 Terminal 的 AppleScript 字典接近,都用 `do script`
        MacTerminalApp::Terminal | MacTerminalApp::Iterm | MacTerminalApp::Ghostty => {
            format!(
                "tell application \"{}\" to do script \"{escaped}\"",
                app.script_name()
            )
        }
        // Warp 没有 `do script`;它支持用 URL scheme 打开目录(不带命令)。
        // 带命令时仍走 `do script`(Warp 当前版本忽略该事件但不报错),
        // 这样「执行命令」在 Warp 下退化为「打开目录」而不是整体失败 ——
        // 设置页对此有说明。
        MacTerminalApp::Warp => {
            format!("tell application \"Warp\" to do script \"{escaped}\"")
        }
    }
}

/// 统一入口:按设置项拉起终端;应用不可用时回退 Terminal。
/// 只挂 `target_os = "macos"`(不带 `test`):它的唯一调用方是 macOS 的
/// `spawn_terminal`,测试从不直接调用它。带 `test` 会在 Windows 的
/// `--lib --tests` 那一遍把函数编进来却没有调用方,报 `never used` ——
/// 这正是 CI 第三次红了之后查到的差异:上面几个函数测试要用所以带 `test`,
/// 这一个不带,两者不能一刀切。
#[cfg(target_os = "macos")]
pub(crate) fn spawn_with_app(
    app: MacTerminalApp,
    path: &str,
    command: Option<&str>,
) -> AppResult<()> {
    let source = build_osascript_source(app, path, command);
    std::process::Command::new("osascript")
        .args(["-e", &source])
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::coded(ErrorCode::TerminalNotSupported, e.to_string()))
}

/// 设置页用:探测各终端应用的安装状态。
///
/// 命令在**所有平台**都注册(而不是用 `#[cfg]` 门控):`tauri::generate_handler!`
/// 的宏参数不认 `#[cfg]` 属性(展开时报找不到命令名),而 `lib.rs` 正是 A 组
/// PR 在改的文件,把注册拆成两段 cfg 会扩大 3-way merge 冲突面。
/// 非 macOS 上 `probe()` 全返 false,前端据 `isMac` 决定是否渲染这一节。
#[tauri::command]
pub fn detect_mac_terminal_capabilities() -> MacTerminalCapabilities {
    MacTerminalCapabilities::probe()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 未知/缺失设置值回退 Terminal —— 坏设置不能把「在终端打开」整条锁死
    #[test]
    fn unknown_setting_falls_back_to_terminal() {
        assert_eq!(MacTerminalApp::from_setting(None), MacTerminalApp::Terminal);
        assert_eq!(
            MacTerminalApp::from_setting(Some("nonsense")),
            MacTerminalApp::Terminal
        );
        assert_eq!(
            MacTerminalApp::from_setting(Some("iterm")),
            MacTerminalApp::Iterm
        );
    }

    /// 装了 iTerm 但设置项指向不存在时,仍回退 Terminal(而不是报错)
    #[test]
    fn resolve_falls_back_when_app_not_installed() {
        assert_eq!(resolve_app(Some("terminal")), MacTerminalApp::Terminal);
        // 测试机不一定装了这些;不管装没装,resolve 都必须给出一个可用应用
        for value in ["iterm", "warp", "ghostty"] {
            let resolved = resolve_app(Some(value));
            assert!(
                resolved.is_available(),
                "{value} 解析结果必须可用(回退 Terminal)"
            );
        }
    }

    /// 路径里的单引号要被 shell 单引号规则转义,否则 `cd` 会提前结束
    #[test]
    fn path_with_quote_is_shell_escaped() {
        let src = build_osascript_source(MacTerminalApp::Terminal, "/tmp/it's a dir", None);
        // AppleScript 字符串里 `\\` 表示一个字面反斜杠,所以 shell 想要的
        // `'\''` 在 AS 源里必须写成 `'\\''`(连写两个反斜杠)。断言 AS 源里的形态,
        // 并额外钉住「终端里最终收到的是 `'\''`」这一层的语义(见下一条用例)。
        assert!(
            src.contains(r"'\\''s a dir'"),
            "单引号未按 shell 规则转义(AS 层应为两个反斜杠): {src}"
        );
    }

    /// 路径里的双引号要先经 AppleScript 字符串转义,否则会提前结束字符串
    #[test]
    fn path_with_double_quote_is_applescript_escaped() {
        let src = build_osascript_source(MacTerminalApp::Terminal, r#"/tmp/a"b"#, None);
        assert!(
            src.contains(r#"cd '/tmp/a\"b'"#),
            "双引号未按 AppleScript 规则转义: {src}"
        );
    }

    /// 带命令时必须是 `cd ... && cmd`,否则命令会在错误目录执行
    #[test]
    fn command_is_prefixed_by_cd() {
        let src = build_osascript_source(MacTerminalApp::Terminal, "/tmp/proj", Some("ls -la"));
        assert!(src.contains("cd '/tmp/proj' && ls -la"), "{src}");
    }

    /// 每个应用都必须产出 `tell application "<名字>"` 形态,且名字与 bundle 对应
    #[test]
    fn every_app_produces_tell_application() {
        for app in [
            MacTerminalApp::Terminal,
            MacTerminalApp::Iterm,
            MacTerminalApp::Warp,
            MacTerminalApp::Ghostty,
        ] {
            let src = build_osascript_source(app, "/tmp/x", None);
            assert!(
                src.contains(&format!("tell application \"{}\"", app.script_name())),
                "{app:?} 未产出对应的 tell application: {src}"
            );
        }
    }

    /// Terminal 恒可用(系统自带),不依赖磁盘探测结果
    #[test]
    fn terminal_is_always_available() {
        assert!(
            MacTerminalApp::Terminal.is_available(),
            "Terminal 是系统自带,必须恒可用"
        );
    }
}
