//! Hook 配置存储、校验、过滤匹配、导入导出与运行历史读写。
//! (接口签名由集成分支固定,具体实现由并行分支完成。)

use rusqlite::Connection;

use crate::error::AppResult;
use crate::models::{CopyHooksResult, ProjectHook, ProjectHookInput, ProjectHookRun};

/// 支持的阶段(顺序即界面展示顺序;before_* 为前置拦截型,其余为事后旁路型)
pub(crate) const STAGES: [&str; 10] = [
    "code_update",
    "branch_switch",
    "commit",
    "push",
    "worktree_create",
    "wiki_update",
    "report_after",
    "before_pull",
    "before_push",
    "before_report",
];

/// 允许的 Hook 种类
pub(crate) const KINDS: [&str; 6] = [
    "packageScript",
    "customCommand",
    "inlineCommand",
    "dockerCompose",
    "webhook",
    "aiPrompt",
];

/// 是否为前置拦截型阶段(非零退出/动作失败会中止触发方主流程)
pub fn is_pre_stage(stage: &str) -> bool {
    matches!(stage, "before_pull" | "before_push" | "before_report")
}

pub(crate) fn list_hooks(conn: &Connection, project_id: i64) -> AppResult<Vec<ProjectHook>> {
    let _ = (conn, project_id);
    todo!("store::list_hooks")
}

pub(crate) fn list_stage_hooks(
    conn: &Connection,
    project_id: i64,
    stage: &str,
) -> AppResult<Vec<ProjectHook>> {
    let _ = (conn, project_id, stage);
    todo!("store::list_stage_hooks")
}

/// 创建/更新 Hook(id 为 None 创建,Some 更新)。label 为空时按 target 推导。
/// 判重规则:同项目同阶段下 (kind, target_key, args, label) 完全相同视为重复 -> HookDuplicate。
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_hook(
    conn: &Connection,
    id: Option<i64>,
    project_id: i64,
    input: &ProjectHookInput,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    let _ = (conn, id, project_id, input, index);
    todo!("store::save_hook")
}

/// 兼容旧 create_project_hook 入口(按 kind/target_key 构造默认 input 并校验目标存在)。
pub(crate) fn create_hook_at(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    kind: &str,
    target_key: &str,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    let _ = (conn, project_id, stage, kind, target_key, index);
    todo!("store::create_hook_at")
}

pub(crate) fn set_hook_enabled(conn: &Connection, id: i64, enabled: bool) -> AppResult<()> {
    let _ = (conn, id, enabled);
    todo!("store::set_hook_enabled")
}

pub(crate) fn reorder_hooks(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    ids: &[i64],
) -> AppResult<()> {
    let _ = (conn, project_id, stage, ids);
    todo!("store::reorder_hooks")
}

pub(crate) fn delete_hook(conn: &Connection, id: i64) -> AppResult<()> {
    let _ = (conn, id);
    todo!("store::delete_hook")
}

/// 按仓库内任意路径(主工作区或 worktree)解析所属已登记主项目:
/// 返回 (project_id, project_name, main_project_path)。优先用 git common dir 找主工作区根,再回退精确 path 匹配。
pub(crate) fn resolve_project_for_path(
    conn: &Connection,
    path: &str,
) -> Option<(i64, String, String)> {
    let _ = (conn, path);
    todo!("store::resolve_project_for_path")
}

/// 判断 Hook 的过滤条件是否匹配触发上下文(branch_filter / source_filter / path_filter)。
/// branch_filter、path_filter 支持 glob(globset);path_filter 每行(或逗号分隔)一条规则,`!` 开头为排除规则。
pub(crate) fn hook_matches_context(hook: &ProjectHook, ctx: &crate::models::HookTriggerContext) -> bool {
    let _ = (hook, ctx);
    todo!("store::hook_matches_context")
}

/// 校验输入配置合法性(stage/kind/timeout/wait_mode/on_failure/filters/url/docker/ai 必填项与 working_dir 安全相对路径)。
pub(crate) fn validate_input(conn: &Connection, project_id: i64, input: &ProjectHookInput) -> AppResult<()> {
    let _ = (conn, project_id, input);
    todo!("store::validate_input")
}

/// 为手动运行预创建 queued 状态的运行记录(返回与 hooks 顺序对应的 run id 列表),保证 CLI 立即轮询可见。
pub(crate) fn insert_queued_runs(
    conn: &Connection,
    batch_id: &str,
    project_id: i64,
    hooks: &[ProjectHook],
    trigger_source: &str,
) -> AppResult<Vec<i64>> {
    let _ = (conn, batch_id, project_id, hooks, trigger_source);
    todo!("store::insert_queued_runs")
}

pub(crate) fn list_hook_runs(
    conn: &Connection,
    project_id: i64,
    stage: Option<&str>,
    limit: i64,
) -> AppResult<Vec<ProjectHookRun>> {
    let _ = (conn, project_id, stage, limit);
    todo!("store::list_hook_runs")
}

pub(crate) fn clear_hook_runs(conn: &Connection, project_id: i64) -> AppResult<()> {
    let _ = (conn, project_id);
    todo!("store::clear_hook_runs")
}

/// 跨项目复制(replace=true 时先清空目标项目对应阶段/全部 Hook;customCommand 按命令文本匹配目标项目,
/// 找不到则转成 inlineCommand;packageScript 目标不存在则记入 skipped_labels 跳过)。
pub(crate) fn copy_hooks(
    conn: &Connection,
    source_project_id: i64,
    target_project_id: i64,
    stage: Option<&str>,
    replace: bool,
) -> AppResult<CopyHooksResult> {
    let _ = (conn, source_project_id, target_project_id, stage, replace);
    todo!("store::copy_hooks")
}

/// 导出 JSON:形如 {"version":1,"hooks":[{stage, kind, targetKey, label, ...}]}(不含项目 id/时间戳)。
pub(crate) fn export_hooks_json(conn: &Connection, project_id: i64) -> AppResult<String> {
    let _ = (conn, project_id);
    todo!("store::export_hooks_json")
}

/// 从 JSON 导入(replace=true 时先删除 JSON 中出现的所有 stage 的现有 Hook;格式非法返回 HookInvalidConfig)。
pub(crate) fn import_hooks_json(
    conn: &Connection,
    project_id: i64,
    json: &str,
    replace: bool,
) -> AppResult<CopyHooksResult> {
    let _ = (conn, project_id, json, replace);
    todo!("store::import_hooks_json")
}
