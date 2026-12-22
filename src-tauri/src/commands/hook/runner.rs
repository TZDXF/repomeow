//! Hook 执行引擎:事件触发去重合并、手动立即运行、前置同步等待、超时/长驻处理与运行历史落库。

use tauri::AppHandle;

use crate::error::AppResult;
use crate::models::HookTriggerContext;

/// 运行记录变更事件:payload 形如 {"projectId": 1, "batchId": "..."}。
pub(crate) const HOOK_RUNS_CHANGED_EVENT: &str = "project-hook-runs://changed";

/// 由仓库路径构造触发上下文(解析主项目、当前分支与 HEAD;path 可为 worktree 路径)。
/// 未登记路径返回 project_id = 0 的上下文(spawn 方应直接忽略)。
pub(crate) fn build_trigger_context(
    app: &AppHandle,
    path: &str,
    stage: &str,
    trigger_source: &str,
) -> HookTriggerContext {
    let _ = (app, path, stage, trigger_source);
    todo!("runner::build_trigger_context")
}

/// 按项目触发后台阶段 Hook(应用过滤条件,相同 project+stage 正在运行时合并为运行结束后补跑一次)。
pub(crate) fn spawn_stage_hooks_with_context(app: &AppHandle, ctx: HookTriggerContext) {
    let _ = (app, ctx);
    todo!("runner::spawn_stage_hooks_with_context")
}

/// 手动立即运行:预创建 queued 运行记录后后台异步执行,立即返回 batch_id。
/// hook_id 为 Some 时仅运行该条(忽略 enabled 与过滤条件);None 时运行该阶段 enabled=1 的 Hook(忽略过滤条件)。
pub(crate) fn spawn_run_now(
    app: &AppHandle,
    project_id: i64,
    stage: &str,
    hook_id: Option<i64>,
    work_dir: Option<String>,
) -> AppResult<String> {
    let _ = (app, project_id, stage, hook_id, work_dir);
    todo!("runner::spawn_run_now")
}

/// 同步等待前置拦截型阶段执行完毕。无启用 Hook 直接 Ok(())。
/// 任一匹配 Hook 失败即返回 ErrorCode::HookStageBlocked(message 含失败项与原因);
/// 单个 Hook 的 on_failure 决定失败后是否继续执行本阶段剩余 Hook。
pub(crate) async fn run_pre_stage_hooks(
    app: &AppHandle,
    ctx: &HookTriggerContext,
) -> AppResult<()> {
    let _ = (app, ctx);
    todo!("runner::run_pre_stage_hooks")
}
