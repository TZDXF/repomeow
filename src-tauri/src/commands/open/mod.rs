use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::models::EditorKind;

mod editor;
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
const EDITORS_SETTING_KEY: &str = "editors_available";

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
