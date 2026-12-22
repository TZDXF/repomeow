//! 项目阶段 Hook:在指定阶段(代码更新 / Wiki 更新 / 分支切换 / 提交 / 推送 /
//! Worktree 创建 / 报告前后等)执行项目命令或扩展动作,并支持前置拦截型 Hook。
//!
//! 子模块分工:
//! - `store`:配置校验、CRUD/排序/启停、过滤纯函数、跨项目复制与导入导出、运行历史读写
//! - `runner`:阶段触发、并发去重合并、串行执行、超时/长驻等待模式、上下文环境变量注入与历史落库
//! - `actions`:模板与环境变量渲染、各类命令解析、Webhook/AI 动作执行、失败通知
//! - `native`:项目原生 Git hooks 探测(与应用事件 Hook 区分展示)

pub(crate) mod actions;
pub(crate) mod native;
pub(crate) mod runner;
pub(crate) mod store;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::db::Db;
use crate::error::AppResult;
use crate::models::{
    CopyHooksResult, NativeGitHooksInfo, ProjectHook, ProjectHookInput, ProjectHookRun,
};

#[allow(unused_imports)]
pub(crate) use store::{is_pre_stage, resolve_project_for_path, KINDS, STAGES};

pub(crate) const HOOKS_CHANGED_EVENT: &str = "projects://hooks-changed";

pub(crate) fn emit_hooks_changed(app: &AppHandle) {
    let _ = app.emit(HOOKS_CHANGED_EVENT, serde_json::json!({}));
}

#[tauri::command]
pub fn list_project_hooks(db: State<'_, Db>, project_id: i64) -> AppResult<Vec<ProjectHook>> {
    let conn = db.0.lock().unwrap();
    store::list_hooks(&conn, project_id)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn create_project_hook(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    stage: String,
    kind: String,
    target_key: String,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    let result = {
        let conn = db.0.lock().unwrap();
        store::create_hook_at(&conn, project_id, &stage, &kind, &target_key, index)?
    };
    emit_hooks_changed(&app);
    Ok(result)
}

#[tauri::command]
pub fn save_project_hook(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    id: Option<i64>,
    input: ProjectHookInput,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    let result = {
        let conn = db.0.lock().unwrap();
        store::save_hook(&conn, id, project_id, &input, index)?
    };
    emit_hooks_changed(&app);
    Ok(result)
}

#[tauri::command]
pub fn set_project_hook_enabled(
    app: AppHandle,
    db: State<'_, Db>,
    id: i64,
    enabled: bool,
) -> AppResult<()> {
    {
        let conn = db.0.lock().unwrap();
        store::set_hook_enabled(&conn, id, enabled)?;
    }
    emit_hooks_changed(&app);
    Ok(())
}

#[tauri::command]
pub fn reorder_project_hooks(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    stage: String,
    ids: Vec<i64>,
) -> AppResult<()> {
    {
        let conn = db.0.lock().unwrap();
        store::reorder_hooks(&conn, project_id, &stage, &ids)?;
    }
    emit_hooks_changed(&app);
    Ok(())
}

#[tauri::command]
pub fn delete_project_hook(app: AppHandle, db: State<'_, Db>, id: i64) -> AppResult<()> {
    {
        let conn = db.0.lock().unwrap();
        store::delete_hook(&conn, id)?;
    }
    emit_hooks_changed(&app);
    Ok(())
}

/// 手动立即运行某阶段(启用中的)Hook,或指定 hook_id 单条试运行(忽略 enabled 与过滤条件)。
/// 返回预创建运行记录所用的 batch_id,后台异步执行,前端凭 batch_id / 刷新事件追踪进度。
#[tauri::command]
pub fn run_project_hooks_now(
    app: AppHandle,
    project_id: i64,
    stage: String,
    hook_id: Option<i64>,
    work_dir: Option<String>,
) -> AppResult<String> {
    runner::spawn_run_now(&app, project_id, &stage, hook_id, work_dir)
}

#[tauri::command]
pub fn list_project_hook_runs(
    db: State<'_, Db>,
    project_id: i64,
    stage: Option<String>,
    limit: Option<u32>,
) -> AppResult<Vec<ProjectHookRun>> {
    let conn = db.0.lock().unwrap();
    store::list_hook_runs(&conn, project_id, stage.as_deref(), i64::from(limit.unwrap_or(100)))
}

#[tauri::command]
pub fn clear_project_hook_runs(db: State<'_, Db>, project_id: i64) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    store::clear_hook_runs(&conn, project_id)
}

#[tauri::command]
pub fn copy_project_hooks_from(
    app: AppHandle,
    db: State<'_, Db>,
    source_project_id: i64,
    target_project_id: i64,
    stage: Option<String>,
    replace: bool,
) -> AppResult<CopyHooksResult> {
    let result = {
        let conn = db.0.lock().unwrap();
        store::copy_hooks(
            &conn,
            source_project_id,
            target_project_id,
            stage.as_deref(),
            replace,
        )?
    };
    emit_hooks_changed(&app);
    Ok(result)
}

#[tauri::command]
pub fn export_project_hooks(db: State<'_, Db>, project_id: i64) -> AppResult<String> {
    let conn = db.0.lock().unwrap();
    store::export_hooks_json(&conn, project_id)
}

#[tauri::command]
pub fn import_project_hooks(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    json: String,
    replace: bool,
) -> AppResult<CopyHooksResult> {
    let result = {
        let conn = db.0.lock().unwrap();
        store::import_hooks_json(&conn, project_id, &json, replace)?
    };
    emit_hooks_changed(&app);
    Ok(result)
}

#[tauri::command]
pub fn get_native_git_hooks(path: String) -> AppResult<NativeGitHooksInfo> {
    native::native_git_hooks(&path)
}

/// 兼容旧调用方:按项目主工作区构造上下文触发后台 Hook(新代码优先用 spawn_stage_hooks_with_context)。
#[allow(dead_code)]
pub(crate) fn spawn_stage_hooks(app: &AppHandle, project_id: i64, stage: &str) {
    if let Some(db) = app.try_state::<Db>() {
        let path = {
            let conn = db.0.lock().unwrap();
            conn.query_row(
                "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                rusqlite::params![project_id],
                |row| row.get::<_, String>(0),
            )
            .ok()
        };
        if let Some(path) = path {
            let mut ctx = runner::build_trigger_context(app, &path, stage, "manual");
            ctx.project_id = project_id;
            runner::spawn_stage_hooks_with_context(app, ctx);
        }
    }
}

/// 兼容旧调用方:按仓库路径(含 worktree)触发后台 Hook。
#[allow(dead_code)]
pub(crate) fn spawn_stage_hooks_for_path(app: &AppHandle, path: &str, stage: &str) {
    let ctx = runner::build_trigger_context(app, path, stage, "manual");
    if ctx.project_id > 0 {
        runner::spawn_stage_hooks_with_context(app, ctx);
    }
}
