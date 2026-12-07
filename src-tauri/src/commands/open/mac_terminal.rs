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

/// 这份导入的门控必须与**使用它的函数**一致,两类都出现过反例:
/// - 若它只挂 `target_os = "macos"`,而 `describe_osascript_failure`
///   (`(macos, test)`)被测试调用 → Windows `--lib --tests` 报
///   `cannot find type ... in this scope`;
/// - 若它挂 `(macos, test)`,而这些函数在 Windows 上只剩 `spawn_with_app`
///   被裁、`open_dir_with_app` 也是纯 macos → 导入无人使用,报
///   `unused imports: AppError, AppResult, and ErrorCode`。
///
/// 当前实际使用者是 `open_dir_with_app` 与 `spawn_with_app`,**两者都只挂
/// `target_os = "macos"`**(测试只调用 `describe_osascript_failure`,而那个
/// 函数自身不需要这里的类型别名 —— 它返回 `String`),所以这份导入按
/// `target_os = "macos"` 门控。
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

    /// **系统级** bundle 路径(`/Applications` 那一份)。Terminal 恒在
    /// `/System/Applications/Utilities/Terminal.app`。
    ///
    /// 只有这一个路径**不足以**判定「装了没装」:实际执行走 `open -a`(即
    /// LaunchServices),它同时认每用户目录 `~/Applications`。所以判定一律用
    /// `bundle_candidates` / `is_available`,本方法是其中第一候选。
    pub(crate) fn bundle_path(self) -> &'static str {
        match self {
            Self::Terminal => "/System/Applications/Utilities/Terminal.app",
            Self::Iterm => "/Applications/iTerm.app",
            Self::Warp => "/Applications/Warp.app",
            Self::Ghostty => "/Applications/Ghostty.app",
        }
    }

    /// bundle 文件名(`~/Applications` 里与系统级同名)。Terminal 是系统自带、
    /// 不在每用户目录里,故返回 `None`。
    ///
    /// 只门控给 macOS:非 macOS 上 `bundle_candidates` 不构造每用户候选,
    /// 留着它在 Windows 的 `--lib` 那一遍就是 `dead_code`。
    #[cfg(target_os = "macos")]
    fn bundle_name(self) -> Option<&'static str> {
        match self {
            Self::Terminal => None,
            Self::Iterm => Some("iTerm.app"),
            Self::Warp => Some("Warp.app"),
            Self::Ghostty => Some("Ghostty.app"),
        }
    }

    /// 探测用的 bundle 候选目录:系统级 `/Applications` 在前,每用户
    /// `~/Applications` 在后。
    ///
    /// 为什么必须有第二个候选:`open -a` 走 LaunchServices,**两个目录都认**,
    /// 而这里原先把判定写成硬编码 `/Applications/<App>.app`。于是把
    /// Warp / iTerm / Ghostty 装在 `~/Applications`(macOS 标准的每用户应用目录)
    /// 的用户会被判成「未安装」,`resolve_app` 再静默回退 Terminal —— 不崩,但
    /// 「装了却用不上,也看不出原因」。`home` 由调用方注入(测试可造临时 home,
    /// 不必在真机上装应用)。
    pub(crate) fn bundle_candidates(
        self,
        home: Option<&std::path::Path>,
    ) -> Vec<std::path::PathBuf> {
        // 每用户候选走一个按平台分叉的小函数,不用 `let mut out` + `#[cfg] push`:
        // 非 macOS 上永远不 push,`clippy -D warnings` 会判「从没被赋值的 mut」
        // (`variable does not need to be mutable`)而让 Windows 的
        // `Lint (clippy)` 步骤失败 —— 本 PR 第一轮 CI 就是红在这里(SHA `55cac6a`)。
        std::iter::once(std::path::PathBuf::from(self.bundle_path()))
            .chain(user_bundle(self, home))
            .collect()
    }

    /// 该应用是否已安装。Terminal 是系统自带,不依赖磁盘探测 ——
    /// 即使探测因权限失败也应当可用,否则用户会看到一个「全都不可用」的设置页。
    pub(crate) fn is_available(self) -> bool {
        self.is_available_with(home_dir().as_deref())
    }

    /// 可注入 home 的可用性判定(测试用临时 home 覆盖「只装在 `~/Applications`」).
    pub(crate) fn is_available_with(self, home: Option<&std::path::Path>) -> bool {
        match self {
            Self::Terminal => true,
            other => other.bundle_candidates(home).iter().any(|p| p.exists()),
        }
    }
}

/// 每用户 `~/Applications/<App>.app` 候选(只在 macOS 上存在,`open -a` 也只在那里)。
///
/// 拆成按平台分叉的函数而不是在 `bundle_candidates` 里写 `#[cfg]` 分支:
/// 非 macOS 那一支不 push 任何东西,若写成 `let mut out` + `#[cfg] push`,
/// clippy 会判 `mut` 多余并让 Windows 的 `Lint (clippy)`(`-D warnings`)失败。
#[cfg(target_os = "macos")]
fn user_bundle(app: MacTerminalApp, home: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let name = app.bundle_name()?;
    let user = home?;
    Some(user.join("Applications").join(name))
}

/// 非 macOS:没有「每用户 Applications」这个概念,候选只有系统级那一份。
#[cfg(not(target_os = "macos"))]
fn user_bundle(
    _app: MacTerminalApp,
    _home: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    None
}

/// 用户主目录(取 `~/Applications` 用)。拿不到时 `bundle_candidates` 只剩系统级候选,
/// 判定行为与改动前一致(不误报「装了」)。
fn home_dir() -> Option<std::path::PathBuf> {
    for var in ["HOME", "USERPROFILE"] {
        if let Some(value) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return Some(std::path::PathBuf::from(value));
        }
    }
    None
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

/// 该应用是否有可用的 AppleScript「执行命令」接口。
///
/// 只有 Terminal 与 iTerm 有,iTerm 的接口与 Terminal **完全不同**(见
/// `build_osascript_source`)。Warp / Ghostty 没有可用的脚本接口,因此走
/// 「只打开目录」降级路径 —— UI 在选中时就说明了这一点
/// (`settings.terminal.macWarpHint` / `macGhosttyHint`)。
///
/// 这条判定的依据是**各应用自己的 sdef 字典**,不是猜:
/// - `sdef /System/Applications/Utilities/Terminal.app` 里
///   `<command name="do script" code="coredosc">`，属于 Terminal Suite;
/// - 对 iTerm / Warp / Ghostty / Finder 发 `tell ... to do script` 一律
///   `osacompile` 报 **-2740 `A "script" can't go after this identifier`**
///   —— 含义是「该应用字典里没有这条命令」,不是「应用未安装」
///   (对照:同一个 Finder 上 `get name` 能编译通过)。
///
/// 门控带上 `test`:测试要直接调用它(`only_terminal_branch_uses_do_script`),
/// 而它的生产调用方 `spawn_with_app` 只在 macOS —— 不带 `test` 会在 Windows
/// 的 `--lib` 那一遍报 never used。
#[cfg(any(target_os = "macos", test))]
pub(crate) fn supports_scripted_command(app: MacTerminalApp) -> bool {
    matches!(app, MacTerminalApp::Terminal | MacTerminalApp::Iterm)
}

/// 构造给 `osascript` 的 AppleScript 源:先 `cd` 到项目目录,再执行命令(可选)。
///
/// 引号处理分两层,不能混:
/// - 路径/命令先按 **AppleScript 字符串**规则转义(反斜杠与双引号),再包进
///   双引号 —— 否则路径里的 `"` 会提前结束字符串;
/// - 命令还要再按 **shell 单引号**规则转义后交给终端,因为终端里跑的是
///   shell,不是 AppleScript。
///
/// 各应用的接口互不相同,**不能都发 `do script`**:
/// - **Terminal**:`tell application "Terminal" to do script "<cmd>"`。
///   `do script` 是 Terminal 的专有命令(`sdef` 里 `coredosc`,Terminal Suite)。
/// - **iTerm**:自己的字典里没有 `do script`,要用
///   `create window with default profile` 再对 `current session of <window>`
///   发 `write text ...`(`write` 命令 `code="Itrmsntx"`,
///   参数 `text` / `newline`)。写成 `do script` 会 `-2740` 编译失败。
/// - **Warp / Ghostty**:没有可用的脚本接口,这里**不构造 AppleScript**,
///   调用方改走 `open -a <app> <dir>` 只打开目录。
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
        // Terminal 专有 `do script`
        MacTerminalApp::Terminal => {
            format!("tell application \"Terminal\" to do script \"{escaped}\"")
        }
        // iTerm 没有 `do script`:新建窗口 + 对会话 `write text`。
        // 两句必须在同一个 `tell application "iTerm"` 块里,否则 `current window`
        // 会指向别的应用,拿不到刚创建的那个窗口。
        MacTerminalApp::Iterm => format!(
            "tell application \"iTerm\"\n\
             \tset newWindow to create window with default profile\n\
             \ttell current session of newWindow\n\
             \t\twrite text \"{escaped}\"\n\
             \tend tell\n\
             end tell"
        ),
        // Warp / Ghostty:无脚本接口 —— 走不到这里,调用方已改 `open -a`。
        // 保留分支(而不是 panic)只是为了穷尽 match;返回空源会让
        // `spawn_with_app` 判定为「不支持执行命令」并回退。
        MacTerminalApp::Warp | MacTerminalApp::Ghostty => String::new(),
    }
}

/// 用 `open -a <app> <dir>` 只打开目录(不执行命令)。
///
/// **门控只挂 `target_os = "macos"`(不带 `test`)**。这一处我按「顺手统一」加了
/// `test`,CI 立刻红:`open_dir_with_app` 的唯一调用方是 macOS 的
/// `spawn_with_app`,测试并不调用它(那条用例断言的是源码字符串),于是
/// Windows 的 `--lib --tests` 那一遍(测试存在、macos 为假)把它编进来却没有
/// 任何调用方,报 `function open_dir_with_app is never used`。
///
/// 判据是「**谁会调用**,不是它属于哪个平台」:测试要调用 → 必须带 `test`
/// (`describe_osascript_failure` 属于这种);测试不调用、只有平台代码调用 →
/// 不能带 `test`(本函数与 `spawn_with_app` 属于这种)。这也纠正了我上一条回帖
/// 里「顺手把这类坑一次性清掉」的说法 —— 不能一刀切。
#[cfg(target_os = "macos")]
fn open_dir_with_app(app: MacTerminalApp, path: &str) -> AppResult<()> {
    let status = std::process::Command::new("open")
        .args(["-a", app.script_name(), path])
        .status()
        .map_err(|e| AppError::coded(ErrorCode::TerminalNotSupported, e.to_string()))?;
    if !status.success() {
        return Err(AppError::coded(
            ErrorCode::TerminalNotSupported,
            format!(
                "open -a {} exited with {:?}",
                app.script_name(),
                status.code()
            ),
        ));
    }
    Ok(())
}

/// 把 `osascript` 的失败翻译成用户能照做的一句话。
///
/// AppleScript 的原始 stderr 对用户毫无帮助(`execution error: ... (-1743)`),
/// 而这两个错误码几乎总是同一个原因:macOS 的自动化授权没给。
/// UI 的 `macPermissionHint` 已解释「首次会弹框、ad-hoc 签名下更新后会再问」,
/// 错误路径这里把「去哪儿点」说清楚,不让用户面对一串数字。
#[cfg(any(target_os = "macos", test))]
fn describe_osascript_failure(code: i32, stderr: &str, app: MacTerminalApp) -> String {
    match code {
        // errAEEventNotPermitted / errAEEventWouldRequireUserConsent
        -1743 | -1744 | -1712 => format!(
            "系统未授权本应用控制 {}(错误码 {code})。             请到「系统设置 → 隐私与安全性 → 自动化」里勾选 {} 后重试;             本应用是 ad-hoc 签名,更新版本后可能需要再次勾选。",
            app.script_name(),
            app.script_name()
        ),
        _ if stderr.is_empty() => format!("AppleScript 执行失败(退出码 {code}),无详细输出"),
        _ => format!("AppleScript 执行失败(退出码 {code}): {stderr}"),
    }
}

/// 统一入口:按设置项拉起终端;应用不可用时回退 Terminal。
///
/// **失败一律返回 Err,不吞**:`osascript` 只是启动子进程,脚本是否执行成功
/// 要看它的退出码。上一版只看 `spawn()` 成功就 `Ok(())`,于是 iTerm/Warp/
/// Ghostty(它们的 AppleScript 字典里没有 `do script`)会让用户「点了没反应、
/// UI 也不报错」—— 与本轮批评的「看起来执行了其实没有」是同一类问题。
///
/// 失败处理:应用支持脚本执行 → 发 AppleScript;**任何失败**(`osascript`
/// 非零退出,含 TCC 拒绝 `-1743`、`-1712` 超时、脚本语法错)都**直接返回 Err**,
/// 不做「回退 `open -a` 只打开目录」—— 那样「命令没执行」又会变回静默成功。
/// 不带命令时才允许降级为只开目录。这样「什么都没有发生」不可能静默发生。
#[cfg(target_os = "macos")]
pub(crate) fn spawn_with_app(
    app: MacTerminalApp,
    path: &str,
    command: Option<&str>,
) -> AppResult<()> {
    if !supports_scripted_command(app) {
        // Warp / Ghostty:没有脚本接口,只能打开目录。
        //
        // **带命令时不能静默降级成「只开目录」**:上一版就是 `return
        // open_dir_with_app(app, path)` 并返回 `Ok(())`,于是用户把终端设成
        // Warp 后点工具链面板的 `nvm alias default 20`,命令一条没跑、UI 却显示
        // 成功 —— 比「发了错命令失败」更隐蔽。工具链操作不是「打开终端查看」
        // 这类可降级动作,它就是要执行命令,所以这里明确报错、让用户自己改用
        // Terminal,而不是替他决定。
        if command.is_some() {
            return Err(AppError::coded(
                ErrorCode::TerminalNotSupported,
                format!(
                    "{} 不支持在脚本里执行命令,请把设置里的系统终端应用改为 Terminal 或 iTerm",
                    app.script_name()
                ),
            ));
        }
        // 不带命令时「只打开目录」正是用户要的,可以降级
        return open_dir_with_app(app, path);
    }
    let source = build_osascript_source(app, path, command);
    let output = std::process::Command::new("osascript")
        .args(["-e", &source])
        .output()
        .map_err(|e| AppError::coded(ErrorCode::TerminalNotSupported, e.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let code = output.status.code().unwrap_or(-1);
    Err(AppError::coded(
        ErrorCode::TerminalNotSupported,
        format!(
            "{}: {}",
            app.script_name(),
            describe_osascript_failure(code, &stderr, app)
        ),
    ))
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

    /// `~/Applications` 里的应用必须被判「已安装」—— 否则「装了却用不上,
    /// 也看不出原因」:设置页显示未安装,`resolve_app` 静默回退 Terminal。
    ///
    /// `open -a` 走 LaunchServices,系统级与每用户两个目录都认;而
    /// `bundle_path()` 原先只有硬编码的 `/Applications/<App>.app`。
    /// 这里用临时 home 造一个 bundle,**不依赖真机装了哪个终端应用**。
    #[cfg(target_os = "macos")]
    #[test]
    fn user_applications_dir_counts_as_installed() {
        use std::path::PathBuf;

        let home = std::env::temp_dir().join(format!(
            "repomeow-terminal-home-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(home.join("Applications")).unwrap();
        // 用一个系统级目录里**一定没有**的名字,避免真机干扰断言的归属
        let bundle = home.join("Applications").join("Warp.app");
        std::fs::create_dir_all(&bundle).unwrap();

        // 前置:系统级那一份不存在(否则这条用例会被系统级命中而假绿)
        let system_level = PathBuf::from(MacTerminalApp::Warp.bundle_path());
        assert!(
            !system_level.exists(),
            "本机 `/Applications/Warp.app` 存在,这条用例无法区分命中来源: {system_level:?}"
        );

        // 候选顺序:系统级在前、每用户在后(与 `open -a` 的查找语义一致)
        let candidates = MacTerminalApp::Warp.bundle_candidates(Some(&home));
        assert_eq!(
            candidates.first().map(|p| p.as_path()),
            Some(system_level.as_path()),
            "系统级候选必须在最前: {candidates:?}"
        );
        assert_eq!(
            candidates.last().map(|p| p.as_path()),
            Some(bundle.as_path()),
            "`~/Applications` 候选必须在列表里(带注入的 home 前缀): {candidates:?}"
        );

        // 核心断言:只装在 `~/Applications` 也算已安装
        assert!(
            MacTerminalApp::Warp.is_available_with(Some(&home)),
            "只装在 ~/Applications 时必须判为已安装(否则设置页显示未安装、resolve 静默回退)"
        );
        // 反方向:换一个**没有** Applications/Warp.app 的 home → 仍判未安装
        // (不能变成「什么都算装了」;也不能被上面那个临时 home 误命中)
        let other_home = home.join("other-home");
        std::fs::create_dir_all(&other_home).unwrap();
        assert!(
            !MacTerminalApp::Warp.is_available_with(Some(&other_home)),
            "home 里没有 Applications/Warp.app 时必须判未安装"
        );
        // 顺带:没有 Applications 子目录的 home 也不得误报(探测要容错)
        assert!(!MacTerminalApp::Warp.is_available_with(None));
        // Terminal 是系统自带,与 home 无关
        assert!(MacTerminalApp::Terminal.is_available_with(Some(&other_home)));

        std::fs::remove_dir_all(home).ok();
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
    fn scripted_apps_produce_tell_application() {
        // 只有 Terminal / iTerm 支持脚本执行命令;Warp / Ghostty 走 `open -a`
        for app in [MacTerminalApp::Terminal, MacTerminalApp::Iterm] {
            let src = build_osascript_source(app, "/tmp/x", None);
            assert!(
                src.contains(&format!("tell application \"{}\"", app.script_name())),
                "{app:?} 未产出对应的 tell application: {src}"
            );
            assert!(
                supports_scripted_command(app),
                "{app:?} 应被判定为支持脚本执行"
            );
        }
        // Warp / Ghostty 不应构造任何 AppleScript
        for app in [MacTerminalApp::Warp, MacTerminalApp::Ghostty] {
            assert!(
                !supports_scripted_command(app),
                "{app:?} 没有脚本接口,不该被判定为支持"
            );
            assert!(
                build_osascript_source(app, "/tmp/x", None).is_empty(),
                "{app:?} 不该构造 AppleScript(它走 open -a 只开目录)"
            );
        }
    }

    /// P1 回归:**`do script` 只对 Terminal 有效**。
    ///
    /// 这是质检用真实 `osacompile` 抓出来的:对 iTerm / Warp / Ghostty / Finder
    /// 发 `tell ... to do script` 一律 `-2740 A "script" can't go after this
    /// identifier`,而同一个 Finder 上 `get name` 能编译通过 —— 说明 -2740 的
    /// 含义是「字典里没有这条命令」,不是「应用未安装」。
    ///
    /// 所以除 Terminal 外**任何分支都不许出现 `do script`**;iTerm 必须用它
    /// 自己的 `create window with default profile` + `write text`。
    #[test]
    fn only_terminal_branch_uses_do_script() {
        let terminal_src = build_osascript_source(MacTerminalApp::Terminal, "/tmp/x", None);
        assert!(
            terminal_src.contains("do script"),
            "Terminal 分支应当用 do script: {terminal_src}"
        );

        for app in [
            MacTerminalApp::Iterm,
            MacTerminalApp::Warp,
            MacTerminalApp::Ghostty,
        ] {
            let src = build_osascript_source(app, "/tmp/x", Some("echo hi"));
            assert!(
                !src.contains("do script"),
                "{app:?} 的字典里没有 do script,不能发它(否则 -2740 静默失败): {src}"
            );
        }

        // iTerm 必须用自己字典里真实存在的命令
        let iterm_src = build_osascript_source(MacTerminalApp::Iterm, "/tmp/x", Some("echo hi"));
        assert!(
            iterm_src.contains("create window with default profile"),
            "iTerm 必须用 create window with default profile: {iterm_src}"
        );
        assert!(
            iterm_src.contains("write text"),
            "iTerm 必须用 write text 发送命令: {iterm_src}"
        );
        assert!(
            iterm_src.contains("current session of newWindow"),
            "iTerm 必须对新建窗口的 current session 写文本: {iterm_src}"
        );
    }

    /// P1 回归:**命令执行失败必须返回 Err,不能静默 `Ok(())`**。
    ///
    /// 上一版只看 `spawn()` 成功就返回 Ok,于是脚本本身失败(命令不存在 /
    /// TCC 拒绝)时用户「点了没反应、UI 也不报错」。
    ///
    /// 这条用例**不真跑 osascript**:本机无 GUI 会话时 `osascript` 会挂到
    /// AppleEvent 超时(实测单条用例 240s),把「失败→Err」的判定绑在真实执行上
    /// 既慢又不稳。改为直接验证 `spawn_with_app` 的判定契约:
    /// - 返回类型是 `AppResult`(即失败有 Err 通道),且
    /// - 实现里检查 `output.status.success()` 而不是只看 spawn
    ///   —— 这一条用源码断言钉住,防止有人改回 `.spawn().map(|_| ())`。
    #[test]
    fn spawn_with_app_checks_exit_status_not_just_spawn() {
        // 源码级不变式:必须用 `.output()`(能拿到退出码),不能退回 `.spawn()`
        // (只拿到子进程句柄,失败不可见)。同文件内自省,不依赖外部环境。
        let src = include_str!("mac_terminal.rs");
        let body = src
            .split("pub(crate) fn spawn_with_app(")
            .nth(1)
            .expect("spawn_with_app 应当存在");
        let body = body.split("/// 设置页用").next().unwrap_or(body);
        assert!(
            body.contains(".output()"),
            "spawn_with_app 必须用 .output() 以拿到退出码"
        );
        assert!(
            body.contains("output.status.success()"),
            "spawn_with_app 必须检查退出码,不能只看 spawn 成功"
        );
        assert!(
            !body.contains(".spawn()"),
            "spawn_with_app 不得退回 .spawn()(那会让失败静默变成 Ok(()) )"
        );
        assert!(
            body.contains("TerminalNotSupported"),
            "失败路径必须返回 Err(TerminalNotSupported)"
        );
    }

    /// P1 回归:**Warp/Ghostty 带命令时必须报错,不能静默「只开目录 + Ok(())」**。
    ///
    /// 上一版 `spawn_with_app` 对不支持脚本执行的应用无条件
    /// `return open_dir_with_app(app, path)` 并 `Ok(())`,于是工具链操作
    /// (`toolchain_op` 传 `Some(&command)`)在 Warp 下「命令一条没跑、UI 显示成功」。
    ///
    /// **这条是真跑,不是源码字符串断言**(质检纠正了我上一版的做法):
    /// Warp/Ghostty 分支在到达 `osascript` 之前就 `return Err`,
    /// 所以「真跑会挂 240s」那个经验不适用于这条路径 ——
    /// 240s 只出现在「Terminal/iTerm + 命令」那条真的会发 AppleEvent 的分支。
    ///
    /// 它同时钉住**次序**,但**判据不能是 `is_err`**——退化的返回值取决于
    /// 「测试机装没装这个终端应用」,两种情况不同:
    /// - **未装**(本机与 CI runner 都是):`open -a` 返回非零(实测 exit 1),
    ///   退化得到 `Err("open -a Warp exited with ...")`,`is_err` **满足**,
    ///   因此抓不到退化;
    /// - **装了**:`open -a` 成功 → `Ok(())`,`is_err` 才会红。
    ///
    /// 也就是说 `is_err` 的判据力随机器状态漂移。**唯一稳定的是下面那条
    /// 「错误内容必须是『不支持执行命令』」的断言**,两种情况都能区分
    /// (退化时要么是 `open -a` 的报错、要么是 `Ok`,都不是那句话)。
    /// 函数体内有实测说明。
    #[cfg(target_os = "macos")]
    #[test]
    fn unsupported_app_with_command_errors_instead_of_opening_dir() {
        // 前提:这两个应用没有脚本接口(与是否安装无关)
        for app in [MacTerminalApp::Warp, MacTerminalApp::Ghostty] {
            assert!(!supports_scripted_command(app));
        }
        for app in [MacTerminalApp::Warp, MacTerminalApp::Ghostty] {
            // `started` 必须每个应用各起一次:放在循环外的话,Ghostty 那次量到的
            // 是「Warp + Ghostty 累计」,虽然目前都 <3s 不影响结论,但语义不准。
            let started = std::time::Instant::now();
            let result = spawn_with_app(app, "/tmp", Some("echo hi"));
            let elapsed = started.elapsed();
            assert!(
                result.is_err(),
                "{app:?} 带命令时必须返回 Err(不能静默 Ok): {result:?}"
            );
            // 证明它没有去发 AppleEvent(那条会挂到 TCC 超时)
            assert!(
                elapsed < std::time::Duration::from_secs(3),
                "{app:?} 应在到达 osascript 之前返回,实际耗时 {elapsed:?}"
            );
            let msg = format!("{:?}", result.unwrap_err());
            // 必须是**「不支持在脚本里执行命令」**那条错误,而不是 `open -a`
            // 失败之类别的 Err —— 后者说明它走了降级路径。
            //
            // **这条消息断言是唯一稳定的爪子**(`is_err` 只在装了该应用的机器上
            // 才会红,见上方 doc 的两分支说明)。以下是**未装**机器的实测:
            //   $ open -a Warp /tmp ; echo exit=$?   →   exit=1
            //   stderr: Unable to find application named 'Warp'
            // 也就是说,若实现退化成「无条件 return open_dir_with_app(...)」,
            // `open_dir_with_app` 会拿到 exit 1 并返回
            // `Err("open -a Warp exited with Some(1)")` —— **`is_err` 单凭它就能满足**。
            // 所以只有断言错误内容才能区分「正确报错」与「退化后 open 失败」。
            //
            // 别把这条消息断言换成宽松匹配或删掉:那样爪子就没了,退化实现照样绿。
            // (我最初把这里写成「exit 0、退化会返回 Ok」,方向是反的 —— 量
            // `open -a ... | head` 的 `$?` 拿到的是 head 的退出码,才得出 0。)
            assert!(
                msg.contains("不支持在脚本里执行命令"),
                "{app:?} 的错误必须是「不支持执行命令」(而不是走了降级路径): {msg}"
            );
        }
    }

    /// P3 回归:TCC 拒绝要翻译成用户能照做的一句话,不能只甩 stderr。
    #[test]
    fn tcc_denial_is_translated_into_actionable_message() {
        for code in [-1743, -1744, -1712] {
            let msg = describe_osascript_failure(code, "", MacTerminalApp::Terminal);
            assert!(
                msg.contains("隐私与安全性") && msg.contains("自动化"),
                "错误码 {code} 应提示去系统设置的哪一页,而不是只给数字: {msg}"
            );
            assert!(
                msg.contains("系统未授权"),
                "错误码 {code} 应说明是授权问题: {msg}"
            );
        }
        // 非授权类错误保留 stderr(便于排查),但要有可读前缀
        let other = describe_osascript_failure(1, "boom", MacTerminalApp::Iterm);
        assert!(
            other.contains("boom") && other.contains("执行失败"),
            "非授权类错误应保留 stderr 并带可读前缀: {other}"
        );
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
