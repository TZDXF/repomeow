use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::models::EditorKind;

mod editor;
/// macOS 终端应用选择:Terminal / iTerm / Warp / Ghostty。
/// 与 `macos_apps` 同样按 `(macos, test)` 门控 —— 非 macOS 目标上这套逻辑
/// 完全没有调用方,不门控会在 `--all-targets` 的各遍编译里报 dead_code。
pub mod mac_terminal;
/// 把 `mac_terminal` 的命令与类型提到 `open` 层级 —— `generate_handler!` 在
/// lib 根展开,要求命令符号能从 `commands::open` 直接看到。
/// 与其他子模块统一用 glob 再导出,避免逐个列举。
pub use mac_terminal::*;
/// macOS 应用目录枚举:优先从 .app bundle 识别已安装的打开方式
#[cfg(any(target_os = "macos", test))]
pub(crate) mod macos_apps;
mod path;
mod shell;
mod terminal;
#[cfg(test)]
mod tests;

/// macOS 专用:按应用目录枚举定位 `.app`(图标提取与「打开」回退共用)。
/// 必须与 editor.rs 中该函数的 `#[cfg(target_os = "macos")]` 门控严格一致,
/// 否则非 macOS 目标(CI 的 Windows job)会因导入不存在的符号而编译失败。
#[cfg(target_os = "macos")]
pub(crate) use editor::macos_app_bundle;
pub(crate) use editor::open_explorer;
pub use editor::*;
pub use path::*;
pub use shell::*;
pub(crate) use shell::{resolve_shell, resolve_shell_choice, ShellKind};
#[cfg(windows)]
pub(crate) use terminal::find_wt;
pub use terminal::*;

/// detect_editors 结果在 settings 表中的缓存 key(JSON: { "<kind>": bool })
///
/// 带 schema 版本:探测口径本身变过(旧版只用 `which` 查 PATH,新版 macOS 优先枚举
/// `/Applications` 等目录),老用户的旧结果必须失效,否则升级后界面照旧是空的。
/// 版本号变动时把旧键写进 `LEGACY_EDITORS_SETTING_KEYS`,读取时清掉。
const EDITORS_SETTING_KEY: &str = "editors_available_v5";

/// 需要清理的历史缓存键(旧探测口径,或不含后续新增编辑器的缓存)
const LEGACY_EDITORS_SETTING_KEYS: &[&str] = &[
    "editors_available",
    "editors_available_v2",
    "editors_available_v3",
    "editors_available_v4",
];

/// 命令类编辑器登记表:(kind, 前端 id, CLI 命令名)。
/// 可用性只用 where/which 查 PATH,不扫描任何安装目录;
/// explorer / terminal 不在表内(平台特判,无需探测)。
const EDITOR_CLI_TABLE: &[(EditorKind, &str, &str)] = &[
    (EditorKind::Vscode, "vscode", "code"),
    (EditorKind::Cursor, "cursor", "cursor"),
    (EditorKind::Windsurf, "windsurf", "windsurf"),
    (EditorKind::Trae, "trae", "trae"),
    (EditorKind::Vscodium, "vscodium", "codium"),
    (EditorKind::Zed, "zed", "zed"),
    (EditorKind::Sublime, "sublime", "subl"),
    (EditorKind::Idea, "idea", "idea"),
    (EditorKind::Webstorm, "webstorm", "webstorm"),
    (EditorKind::Goland, "goland", "goland"),
    (EditorKind::Pycharm, "pycharm", "pycharm"),
    (EditorKind::Clion, "clion", "clion"),
    (EditorKind::Rustrover, "rustrover", "rustrover"),
    (EditorKind::Xcode, "xcode", "xed"),
    (EditorKind::Kiro, "kiro", "kiro"),
    (EditorKind::Devin, "devin", "devin-desktop"),
];

/// 走 URL Scheme 打开工作区的桌面 AI 应用登记表:(kind, 前端 id, URL scheme)。
/// 这类工具不以「PATH 上的编辑器 CLI」分发,官方跨平台入口是深链协议:
/// - ChatGPT(Codex 桌面端合并进 ChatGPT.app):`codex://threads/new?path=...`
///   (与命令行 `--open-project <path>` 内部路由一致);
/// - ZCode:`zcode://workspace/open?path=...`(官方 Finder/右键菜单同款)。
pub(crate) const DEEP_LINK_EDITOR_TABLE: &[(EditorKind, &str, &str)] = &[
    (EditorKind::Chatgpt, "chatgpt", "codex"),
    (EditorKind::Zcode, "zcode", "zcode"),
];

pub(crate) fn cli_command(kind: EditorKind) -> Option<&'static str> {
    EDITOR_CLI_TABLE
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map(|(_, _, cli)| *cli)
}

/// Claude Code 桌面 GUI 的 CLI 命令名(`claude --desktop` 打开当前目录并退出)。
pub(crate) const CLAUDE_CLI: &str = "claude";

pub(crate) fn claude_cli_path() -> Option<std::path::PathBuf> {
    crate::commands::toolchain::cli_hits_on_path(CLAUDE_CLI)
        .into_iter()
        .next()
}

pub(crate) fn deep_link_editor_scheme(kind: EditorKind) -> Option<&'static str> {
    DEEP_LINK_EDITOR_TABLE
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map(|(_, _, scheme)| *scheme)
}

/// RFC 3986 query 分量编码:仅保留 unreserved 字符,其余按 UTF-8 字节 %XX 编码。
/// 结果里不含裸 `&` / `"` / 空格,因此经 cmd / start 传递时也不会被二次拆分。
pub(crate) fn percent_encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 深链打开方式的工作区深链 URL(不含行号语义,ChatGPT / ZCode 均以项目目录为单位打开)。
pub(crate) fn deep_link_url(kind: EditorKind, path: &str) -> Option<String> {
    let encoded = percent_encode_query_value(&crate::path_util::clean_str(path));
    match kind {
        EditorKind::Chatgpt => Some(format!("codex://threads/new?path={encoded}")),
        EditorKind::Zcode => Some(format!("zcode://workspace/open?path={encoded}")),
        _ => None,
    }
}

/// 经系统协议分发打开深链:Windows 用 rundll32(无黑窗),macOS 用 open,其他走 xdg-open。
pub(crate) fn open_deep_link_url(url: &str) -> crate::error::AppResult<()> {
    #[cfg(windows)]
    {
        hidden(Command::new("rundll32"))
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}

/// Windows 下隐藏中间进程的控制台黑窗(最终弹出的终端窗口不受影响)
pub(crate) fn hidden(#[allow(unused_mut)] mut cmd: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}
