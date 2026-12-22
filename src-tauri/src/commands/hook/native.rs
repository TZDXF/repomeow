//! 原生 Git hooks 探测(区分 RepoMeow 应用事件 Hook 与 Git 自身 hooks)。

use crate::error::AppResult;
use crate::models::NativeGitHooksInfo;

/// 探测 path 所在仓库的 Git hooks 目录、core.hooksPath 与常见 hook 文件的存在/可执行状态。
pub(crate) fn native_git_hooks(path: &str) -> AppResult<NativeGitHooksInfo> {
    let _ = path;
    todo!("native::native_git_hooks")
}
