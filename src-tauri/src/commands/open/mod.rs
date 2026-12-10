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
const EDITORS_SETTING_KEY: &str = "editors_available_v3";

/// 需要清理的历史缓存键(旧探测口径,或不含后续新增编辑器的缓存)
const LEGACY_EDITORS_SETTING_KEYS: &[&str] = &["editors_available", "editors_available_v2"];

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
];

pub(crate) fn cli_command(kind: EditorKind) -> Option<&'static str> {
    EDITOR_CLI_TABLE
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map(|(_, _, cli)| *cli)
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
