//! 项目阶段 Hook:在指定阶段(代码更新 / Wiki 更新)执行项目内已有命令。
//!
//! - 配置存 `project_hooks`,只允许从项目已有命令里选择:
//!   `packageScript`(package.json scripts,target_key = "<dir>\n<name>")
//!   或 `customCommand`(自定义命令,target_key = 命令 id)。
//! - 触发时按 target_key 解析**当前**命令文本,不复用创建时快照;
//!   命令已被删除/改名时静默跳过该条,不影响其余 Hook 与其他主流程。
//! - 执行复用内嵌终端会话后端入口 `run_command_session_impl`(与脚本/自定义命令一致的
//!   PTY、输出流、停止能力),kind 固定为 `hook`,不参与 npm/docker/custom 的会话复用,
//!   避免 Hook 重启用户正在运行的同一命令会话。
//! - 同一阶段内按 sort_order/id 顺序逐条执行,等前一条命令结束再启动下一条。

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::background_task::{BackgroundTask, TaskOutcome};
use crate::commands::script;
use crate::commands::terminal::{
    run_command_session_impl, session_status_with_exit_code_impl, TerminalManager,
};
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{ProjectHook, TerminalSessionStatus};

/// 支持的阶段:代码更新 / Wiki 更新
pub(crate) const STAGES: [&str; 2] = ["code_update", "wiki_update"];
/// 允许引用的命令来源
const KINDS: [&str; 2] = ["packageScript", "customCommand"];
const HOOK_COLS: &str = "id, project_id, stage, kind, target_key, label, sort_order, created_at";

const HOOKS_CHANGED_EVENT: &str = "projects://hooks-changed";

fn validate_stage(stage: &str) -> AppResult<()> {
    if STAGES.contains(&stage) {
        Ok(())
    } else {
        Err(AppError::coded(ErrorCode::HookStageUnknown, stage))
    }
}

fn validate_kind(kind: &str) -> AppResult<()> {
    if KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(AppError::coded(ErrorCode::HookKindUnknown, kind))
    }
}

fn map_hook_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectHook> {
    Ok(ProjectHook {
        id: row.get(0)?,
        project_id: row.get(1)?,
        stage: row.get(2)?,
        kind: row.get(3)?,
        target_key: row.get(4)?,
        label: row.get(5)?,
        sort_order: row.get(6)?,
        created_at: row.get(7)?,
    })
}

fn hook_select(where_clause: &str) -> String {
    format!("SELECT {HOOK_COLS} FROM project_hooks WHERE {where_clause}")
}

/// 列出项目全部 Hook,按阶段/顺序返回
pub fn list_hooks(conn: &Connection, project_id: i64) -> AppResult<Vec<ProjectHook>> {
    let sql = format!(
        "SELECT {HOOK_COLS} FROM project_hooks WHERE project_id = ?1 ORDER BY stage, sort_order, id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![project_id], map_hook_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn list_stage_hooks(
    conn: &Connection,
    project_id: i64,
    stage: &str,
) -> AppResult<Vec<ProjectHook>> {
    let sql = format!(
        "SELECT {HOOK_COLS} FROM project_hooks
         WHERE project_id = ?1 AND stage = ?2 ORDER BY sort_order, id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![project_id, stage], map_hook_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn project_path_at(conn: &Connection, project_id: i64) -> AppResult<String> {
    conn.query_row(
        "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
        params![project_id],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| AppError::coded(ErrorCode::ProjectNotFound, project_id.to_string()))
}

/// 校验工作目录仅含普通相对路径段,拒绝绝对路径与 `..`(target_key 来自前端/DB,仍做防御)
fn safe_relative_dir(dir: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in Path::new(dir).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// 解析 package.json 中的指定 script,返回 (展示名, 完整命令, 工作目录)。
/// 工作目录为相对项目根的子目录,根目录返回 None;script 不存在或 package.json 不可读返回 None。
fn resolve_package_script(
    project_path: &str,
    target_key: &str,
) -> Option<(String, String, Option<String>)> {
    let (dir, name) = target_key.split_once('\n')?;
    if name.is_empty() {
        return None;
    }
    let relative = safe_relative_dir(dir)?;
    let package_dir = Path::new(project_path).join(&relative);
    let content = std::fs::read_to_string(package_dir.join("package.json")).ok()?;
    let (_, declared, scripts) = script::parse_package_json(&content)?;
    if !scripts.iter().any(|item| item.name == name) {
        return None;
    }
    let manager = script::resolve_package_manager(declared.as_deref(), &package_dir);
    let cwd = if relative.as_os_str().is_empty() {
        None
    } else {
        // 统一走 path_util 规范化(平台原生分隔符),避免 project_path 与相对目录拼出混合分隔符
        Some(crate::path_util::clean_str(&package_dir.to_string_lossy()))
    };
    Some((name.to_string(), format!("{manager} run {name}"), cwd))
}

/// 创建时解析并校验目标命令存在,返回展示名与规范化 target_key。
fn validate_and_normalize_target(
    conn: &Connection,
    project_id: i64,
    project_path: &str,
    kind: &str,
    target_key: &str,
) -> AppResult<(String, String)> {
    match kind {
        "customCommand" => {
            let command_id: i64 = target_key
                .trim()
                .parse()
                .map_err(|_| AppError::coded(ErrorCode::HookCommandNotFound, target_key))?;
            let name: Option<String> = conn
                .query_row(
                    "SELECT name FROM custom_commands WHERE id = ?1 AND project_id = ?2",
                    params![command_id, project_id],
                    |row| row.get(0),
                )
                .optional()?;
            let name =
                name.ok_or_else(|| AppError::coded(ErrorCode::HookCommandNotFound, target_key))?;
            Ok((name, command_id.to_string()))
        }
        "packageScript" => {
            let (label, _, _) = resolve_package_script(project_path, target_key)
                .ok_or_else(|| AppError::coded(ErrorCode::HookCommandNotFound, target_key))?;
            Ok((label, target_key.to_string()))
        }
        other => Err(AppError::coded(ErrorCode::HookKindUnknown, other)),
    }
}

/// 新增 Hook(追加到阶段末尾)。同一 (project_id, stage, kind, target_key) 重复添加保持幂等并刷新展示名。
pub fn create_hook(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    kind: &str,
    target_key: &str,
) -> AppResult<ProjectHook> {
    create_hook_at(conn, project_id, stage, kind, target_key, None)
}

/// 新增(或移动已存在的同名 Hook 到)指定阶段位置;index 为 None 时追加到末尾(已存在则保持原位)。
pub fn create_hook_at(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    kind: &str,
    target_key: &str,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    validate_stage(stage)?;
    validate_kind(kind)?;
    if target_key.trim().is_empty() {
        return Err(AppError::coded(ErrorCode::HookCommandNotFound, ""));
    }
    let project_path = project_path_at(conn, project_id)?;
    let (label, normalized_key) =
        validate_and_normalize_target(conn, project_id, &project_path, kind, target_key)?;

    let tx = conn.unchecked_transaction()?;
    let existing = list_stage_hooks(&tx, project_id, stage)?;
    let existing_pos = existing
        .iter()
        .position(|h| h.kind == kind && h.target_key == normalized_key);
    let hook_id: i64 = if let Some(pos) = existing_pos {
        let id = existing[pos].id;
        tx.execute(
            "UPDATE project_hooks SET label = ?1 WHERE id = ?2",
            params![label, id],
        )?;
        id
    } else {
        let next_order: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM project_hooks WHERE project_id = ?1 AND stage = ?2",
            params![project_id, stage],
            |row| row.get(0),
        )?;
        let now = crate::time_util::now_ts();
        tx.execute(
            "INSERT INTO project_hooks (project_id, stage, kind, target_key, label, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                project_id,
                stage,
                kind,
                normalized_key,
                label,
                next_order,
                now
            ],
        )?;
        tx.last_insert_rowid()
    };

    let mut others: Vec<i64> = existing
        .iter()
        .filter(|h| h.id != hook_id)
        .map(|h| h.id)
        .collect();
    let target_pos = match index {
        Some(idx) => idx.min(others.len()),
        None => existing_pos.unwrap_or(others.len()).min(others.len()),
    };
    others.insert(target_pos, hook_id);
    for (order, id) in others.iter().enumerate() {
        tx.execute(
            "UPDATE project_hooks SET sort_order = ?1 WHERE id = ?2",
            params![order as i64, id],
        )?;
    }
    tx.commit()?;

    let sql = hook_select("id = ?1");
    Ok(conn.query_row(&sql, params![hook_id], map_hook_row)?)
}

/// 删除 Hook(不存在视为已删除,幂等)
pub fn delete_hook(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("DELETE FROM project_hooks WHERE id = ?1", params![id])?;
    Ok(())
}

/// 按传入顺序重排某项目某阶段内的 Hook(sort_order 重写为 0..n-1)。
/// UPDATE 限定 project_id 与 stage,不属于该阶段或已不存在的 id 会被安全忽略。
pub fn reorder_hooks(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    ids: &[i64],
) -> AppResult<()> {
    validate_stage(stage)?;
    let tx = conn.unchecked_transaction()?;
    let mut order = 0i64;
    for id in ids {
        let changed = tx.execute(
            "UPDATE project_hooks SET sort_order = ?1 WHERE id = ?2 AND project_id = ?3 AND stage = ?4",
            params![order, id, project_id, stage],
        )?;
        if changed > 0 {
            order += 1;
        }
    }
    tx.commit()?;
    Ok(())
}

/// 触发时解析出的可执行命令
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedHook {
    pub label: String,
    pub command: String,
    pub cwd: Option<String>,
}

/// 按当前项目状态解析某阶段的所有 Hook(顺序保持 sort_order/id)。
/// 目标命令已不存在/改名时跳过该条,不影响同阶段其余 Hook。
pub(crate) fn resolve_stage_hooks(
    conn: &Connection,
    project_id: i64,
    project_path: &str,
    stage: &str,
) -> AppResult<Vec<ResolvedHook>> {
    if !STAGES.contains(&stage) {
        return Ok(Vec::new());
    }
    let hooks = list_stage_hooks(conn, project_id, stage)?;
    let mut resolved = Vec::new();
    for hook in hooks {
        match hook.kind.as_str() {
            "customCommand" => {
                let Ok(command_id) = hook.target_key.trim().parse::<i64>() else {
                    continue;
                };
                let row: Option<(String, String)> = conn
                    .query_row(
                        "SELECT name, command FROM custom_commands WHERE id = ?1 AND project_id = ?2",
                        params![command_id, project_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                if let Some((label, command)) = row {
                    resolved.push(ResolvedHook {
                        label,
                        command,
                        cwd: None,
                    });
                }
            }
            "packageScript" => {
                if let Some((label, command, cwd)) =
                    resolve_package_script(project_path, &hook.target_key)
                {
                    resolved.push(ResolvedHook {
                        label,
                        command,
                        cwd,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(resolved)
}

fn emit_hooks_changed(app: &AppHandle) {
    let _ = app.emit(HOOKS_CHANGED_EVENT, serde_json::json!({}));
}

// ---- Tauri 命令包装 ----

#[tauri::command]
pub fn list_project_hooks(db: State<'_, Db>, project_id: i64) -> AppResult<Vec<ProjectHook>> {
    let conn = db.0.lock().unwrap();
    list_hooks(&conn, project_id)
}

#[tauri::command]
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
        create_hook_at(&conn, project_id, &stage, &kind, &target_key, index)?
    };
    emit_hooks_changed(&app);
    Ok(result)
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
        reorder_hooks(&conn, project_id, &stage, &ids)?;
    }
    emit_hooks_changed(&app);
    Ok(())
}

#[tauri::command]
pub fn delete_project_hook(app: AppHandle, db: State<'_, Db>, id: i64) -> AppResult<()> {
    {
        let conn = db.0.lock().unwrap();
        delete_hook(&conn, id)?;
    }
    emit_hooks_changed(&app);
    Ok(())
}

// ---- 触发执行 ----

fn stage_label(stage: &str) -> &'static str {
    match stage {
        "wiki_update" => "Wiki 更新",
        _ => "代码更新",
    }
}

/// 单条 Hook 是否正常完成:进程自行退出且退出码为 0(主动停止/启动失败/非零退出均算失败)。
fn session_succeeded(status: TerminalSessionStatus, exit_code: Option<i32>) -> bool {
    matches!(status, TerminalSessionStatus::Exited) && exit_code == Some(0)
}

/// 汇总一组 Hook 的后台任务终态:全成功 / 部分成功 / 全失败。
fn summarize_outcome(succeeded: usize, total: usize) -> TaskOutcome {
    if total > 0 && succeeded == total {
        TaskOutcome::Succeeded
    } else if succeeded > 0 {
        TaskOutcome::Partial
    } else {
        TaskOutcome::Failed
    }
}

/// 等待单条 Hook 会话结束并返回是否成功;会话被移除视为未成功完成。
async fn wait_for_session_finished(manager: &Arc<TerminalManager>, id: u64) -> bool {
    loop {
        match session_status_with_exit_code_impl(manager, id) {
            Some((status, exit_code)) if status != TerminalSessionStatus::Running => {
                return session_succeeded(status, exit_code);
            }
            None => return false,
            _ => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

/// 异步执行某阶段 Hook:作为后台任务上报标题栏任务中心,顺序启动内嵌终端命令并等待结束。
/// 单条失败不阻塞同阶段后续 Hook,结果汇总为 Succeeded / Partial / Failed,不影响触发方主流程。
async fn run_stage_hooks(app: &AppHandle, project_id: i64, stage: &str) {
    let Some(manager) = app.try_state::<Arc<TerminalManager>>() else {
        return;
    };
    let manager = manager.inner().clone();
    let Some(db) = app.try_state::<Db>() else {
        return;
    };
    let (project_name, project_path, hooks) = {
        let conn = db.0.lock().unwrap();
        let identity: Option<(String, String)> = conn
            .query_row(
                "SELECT name, path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                params![project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let Some((name, path)) = identity else {
            return;
        };
        let hooks = match resolve_stage_hooks(&conn, project_id, &path, stage) {
            Ok(hooks) => hooks,
            Err(error) => {
                eprintln!("[hook] 解析阶段 {stage} 的 Hook 失败(项目 {project_id}): {error}");
                return;
            }
        };
        (name, path, hooks)
    };
    if hooks.is_empty() {
        return;
    }
    let total = hooks.len();
    let mut task = BackgroundTask::new_for_project(
        app,
        "hook",
        format!("{project_name} · {}", stage_label(stage)),
        total,
        project_id,
    );
    let mut succeeded = 0usize;
    for (index, hook) in hooks.into_iter().enumerate() {
        let completed_ok = match run_command_session_impl(
            app,
            "hook",
            &manager,
            project_id,
            &project_name,
            &project_path,
            &hook.command,
            hook.cwd.as_deref(),
            None,
            Some("hook"),
            Some(&hook.label),
        ) {
            Ok(session) => wait_for_session_finished(&manager, session.id).await,
            Err(error) => {
                eprintln!(
                    "[hook] 阶段 {stage} 的 Hook「{}」启动失败(项目 {project_id}): {error}",
                    hook.label
                );
                false
            }
        };
        if completed_ok {
            succeeded += 1;
        }
        task.set_completed(index + 1);
    }
    task.finish(summarize_outcome(succeeded, total), None);
}

/// 按项目 ID 触发阶段 Hook(后台异步,不阻塞调用方)
pub(crate) fn spawn_stage_hooks(app: &AppHandle, project_id: i64, stage: &str) {
    if !STAGES.contains(&stage) {
        return;
    }
    let app = app.clone();
    let stage = stage.to_string();
    tauri::async_runtime::spawn(async move {
        run_stage_hooks(&app, project_id, &stage).await;
    });
}

/// 按项目路径触发阶段 Hook:未登记(或已归档)的路径不执行
pub(crate) fn spawn_stage_hooks_for_path(app: &AppHandle, path: &str, stage: &str) {
    if !STAGES.contains(&stage) {
        return;
    }
    let project_id = {
        let Some(db) = app.try_state::<Db>() else {
            return;
        };
        let conn = db.0.lock().unwrap();
        let clean = crate::path_util::clean_str(path);
        conn.query_row(
            "SELECT id FROM projects WHERE archived_at IS NULL AND path = ?1",
            params![clean],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
    };
    if let Some(project_id) = project_id {
        spawn_stage_hooks(app, project_id, stage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::project;
    use crate::db;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        conn
    }

    #[test]
    fn hook_outcome_only_counts_zero_exit_as_success() {
        assert!(session_succeeded(TerminalSessionStatus::Exited, Some(0)));
        assert!(!session_succeeded(TerminalSessionStatus::Exited, Some(1)));
        assert!(!session_succeeded(TerminalSessionStatus::Exited, None));
        assert!(!session_succeeded(TerminalSessionStatus::Stopped, Some(0)));
        assert!(!session_succeeded(TerminalSessionStatus::SpawnFailed, None));
        assert_eq!(summarize_outcome(3, 3), TaskOutcome::Succeeded);
        assert_eq!(summarize_outcome(2, 3), TaskOutcome::Partial);
        assert_eq!(summarize_outcome(0, 3), TaskOutcome::Failed);
        assert_eq!(stage_label("code_update"), "代码更新");
        assert_eq!(stage_label("wiki_update"), "Wiki 更新");
    }

    #[test]
    fn inserts_hooks_at_requested_position() {
        let conn = test_conn();
        let dir = temp_project_dir("insert-at");
        let pid = project::add(&conn, &dir, "demo", "").unwrap().id;
        let manifest = Path::new(&dir).join("package.json");
        std::fs::write(
            &manifest,
            r#"{"name":"demo","packageManager":"pnpm@11.10.0","scripts":{"a":"vite","b":"vite build","c":"oxlint","d":"tsc"}}"#,
        )
        .unwrap();
        let h1 = create_hook(&conn, pid, "code_update", "packageScript", ".\na").unwrap();
        let h2 = create_hook(&conn, pid, "code_update", "packageScript", ".\nb").unwrap();

        // 插入到开头
        let hd =
            create_hook_at(&conn, pid, "code_update", "packageScript", ".\nd", Some(0)).unwrap();
        let ids: Vec<i64> = list_stage_hooks(&conn, pid, "code_update")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, vec![hd.id, h1.id, h2.id]);

        // 插入到中间(index 1 -> b 之前、d 之后)
        let hc =
            create_hook_at(&conn, pid, "code_update", "packageScript", ".\nc", Some(1)).unwrap();
        let ids: Vec<i64> = list_stage_hooks(&conn, pid, "code_update")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, vec![hd.id, hc.id, h1.id, h2.id]);

        // 已存在的命令指定新位置 -> 移动而非重复;不传 index -> 原位保留
        create_hook_at(&conn, pid, "code_update", "packageScript", ".\na", Some(0)).unwrap();
        let all = list_stage_hooks(&conn, pid, "code_update").unwrap();
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].id, h1.id);
        create_hook_at(&conn, pid, "code_update", "packageScript", ".\nb", None).unwrap();
        let all = list_stage_hooks(&conn, pid, "code_update").unwrap();
        assert_eq!(all.last().map(|h| h.id), Some(h2.id));

        // index 超界夹到末尾
        let he =
            create_hook_at(&conn, pid, "code_update", "packageScript", ".\nd", Some(99)).unwrap();
        assert_eq!(he.id, hd.id);
        let all = list_stage_hooks(&conn, pid, "code_update").unwrap();
        assert_eq!(all.last().map(|h| h.id), Some(hd.id));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reorders_stage_hooks_without_touching_other_stages() {
        let conn = test_conn();
        let dir = temp_project_dir("reorder");
        let pid = project::add(&conn, &dir, "demo", "").unwrap().id;
        let manifest = Path::new(&dir).join("package.json");
        std::fs::write(
            &manifest,
            r#"{"name":"demo","packageManager":"pnpm@11.10.0","scripts":{"dev":"vite","build":"vite build","lint":"oxlint"}}"#,
        )
        .unwrap();
        let h1 = create_hook(&conn, pid, "code_update", "packageScript", ".\ndev").unwrap();
        let h2 = create_hook(&conn, pid, "code_update", "packageScript", ".\nbuild").unwrap();
        let h3 = create_hook(&conn, pid, "code_update", "packageScript", ".\nlint").unwrap();
        let other_stage =
            create_hook(&conn, pid, "wiki_update", "packageScript", ".\nbuild").unwrap();

        reorder_hooks(&conn, pid, "code_update", &[h3.id, 99999, h1.id, h2.id]).unwrap();

        let ordered = list_stage_hooks(&conn, pid, "code_update").unwrap();
        assert_eq!(
            ordered.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![h3.id, h1.id, h2.id]
        );
        assert_eq!(
            ordered.iter().map(|h| h.sort_order).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let other = list_stage_hooks(&conn, pid, "wiki_update").unwrap();
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].id, other_stage.id);
        assert_eq!(other[0].sort_order, 0);
        assert!(reorder_hooks(&conn, pid, "unknown", &[h1.id]).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_project_dir(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-hook-{tag}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().to_string()
    }

    #[test]
    fn creates_lists_and_deletes_custom_command_hooks() {
        let conn = test_conn();
        let dir = temp_project_dir("custom");
        let pid = project::add(&conn, &dir, "demo", "").unwrap().id;
        let command = script::create_command(&conn, pid, "构建", "pnpm build", "", "").unwrap();

        let hook = create_hook(
            &conn,
            pid,
            "code_update",
            "customCommand",
            &command.id.to_string(),
        )
        .unwrap();
        assert_eq!(hook.stage, "code_update");
        assert_eq!(hook.kind, "customCommand");
        assert_eq!(hook.target_key, command.id.to_string());
        assert_eq!(hook.label, "构建");

        // 重复添加幂等:不新增行,仍返回同一条并刷新展示名
        script::update_command(&conn, command.id, "构建新版", "pnpm build", "", "").unwrap();
        let again = create_hook(
            &conn,
            pid,
            "code_update",
            "customCommand",
            &command.id.to_string(),
        )
        .unwrap();
        assert_eq!(again.id, hook.id);
        assert_eq!(again.label, "构建新版");
        assert_eq!(list_hooks(&conn, pid).unwrap().len(), 1);

        // 编辑自定义命令同步展示名
        script::update_command(&conn, command.id, "build2", "pnpm build", "", "").unwrap();
        let hooks = list_hooks(&conn, pid).unwrap();
        assert_eq!(hooks[0].label, "build2");

        delete_hook(&conn, hook.id).unwrap();
        assert!(list_hooks(&conn, pid).unwrap().is_empty());

        // 删除自定义命令连带清理 Hook
        create_hook(
            &conn,
            pid,
            "wiki_update",
            "customCommand",
            &command.id.to_string(),
        )
        .unwrap();
        script::delete_command(&conn, command.id).unwrap();
        assert!(list_hooks(&conn, pid).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_stage_kind_and_existing_target() {
        let conn = test_conn();
        let dir = temp_project_dir("validate");
        let pid = project::add(&conn, &dir, "demo", "").unwrap().id;

        assert!(matches!(
            create_hook(&conn, pid, "unknown", "customCommand", "1"),
            Err(ref e) if e.is_code(ErrorCode::HookStageUnknown)
        ));
        assert!(matches!(
            create_hook(&conn, pid, "code_update", "unknown", "1"),
            Err(ref e) if e.is_code(ErrorCode::HookKindUnknown)
        ));
        assert!(matches!(
            create_hook(&conn, pid, "code_update", "customCommand", "999"),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            create_hook(&conn, pid, "code_update", "customCommand", "not-id"),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        // 项目不存在
        assert!(matches!(
            create_hook(&conn, 9999, "code_update", "customCommand", "1"),
            Err(ref e) if e.is_code(ErrorCode::ProjectNotFound)
        ));

        // package.json 里不存在的 script 与路径逃逸都拒绝
        std::fs::write(
            Path::new(&dir).join("package.json"),
            r#"{"name":"demo","scripts":{"dev":"vite"}}"#,
        )
        .unwrap();
        assert!(matches!(
            create_hook(&conn, pid, "code_update", "packageScript", ".\nmissing"),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            create_hook(&conn, pid, "code_update", "packageScript", "../dev"),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            create_hook(&conn, pid, "code_update", "packageScript", "..\npackage"),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_stage_hooks_against_current_commands() {
        let conn = test_conn();
        let dir = temp_project_dir("resolve");
        let pid = project::add(&conn, &dir, "demo", "").unwrap().id;
        let manifest = Path::new(&dir).join("package.json");
        std::fs::create_dir_all(Path::new(&dir).join("packages/api")).unwrap();
        std::fs::write(
            &manifest,
            r#"{"name":"root","packageManager":"pnpm@11.10.0","scripts":{"dev":"vite","build":"vite build"}}"#,
        )
        .unwrap();
        std::fs::write(
            Path::new(&dir).join("packages/api/package.json"),
            r#"{"name":"api","scripts":{"start":"node index.js"}}"#,
        )
        .unwrap();
        let custom = script::create_command(&conn, pid, "格式化", "pnpm format", "", "").unwrap();

        let script_hook =
            create_hook(&conn, pid, "code_update", "packageScript", ".\nbuild").unwrap();
        let custom_hook = create_hook(
            &conn,
            pid,
            "code_update",
            "customCommand",
            &custom.id.to_string(),
        )
        .unwrap();
        assert_eq!(custom_hook.sort_order, 1);

        // 自定义命令被编辑后,触发解析取最新命令文本
        script::update_command(&conn, custom.id, "格式化", "pnpm format --write", "", "").unwrap();

        let resolved = resolve_stage_hooks(&conn, pid, &dir, "code_update").unwrap();
        assert_eq!(
            resolved,
            vec![
                ResolvedHook {
                    label: "build".into(),
                    command: "pnpm run build".into(),
                    cwd: None,
                },
                ResolvedHook {
                    label: "格式化".into(),
                    command: "pnpm format --write".into(),
                    cwd: None,
                },
            ]
        );
        assert_eq!(script_hook.stage, "code_update");

        // monorepo 子包脚本带相对 cwd
        create_hook(
            &conn,
            pid,
            "wiki_update",
            "packageScript",
            "packages/api\nstart",
        )
        .unwrap();
        let wiki_hooks = resolve_stage_hooks(&conn, pid, &dir, "wiki_update").unwrap();
        assert_eq!(wiki_hooks.len(), 1);
        assert_eq!(wiki_hooks[0].command, "npm run start");
        let expected_cwd =
            crate::path_util::clean_str(&Path::new(&dir).join("packages/api").to_string_lossy());
        assert_eq!(wiki_hooks[0].cwd.as_deref(), Some(expected_cwd.as_str()));

        // 脚本被删后触发时跳过,不阻塞其他 Hook
        std::fs::write(
            &manifest,
            r#"{"name":"root","packageManager":"pnpm@11.10.0","scripts":{"dev":"vite"}}"#,
        )
        .unwrap();
        let resolved = resolve_stage_hooks(&conn, pid, &dir, "code_update").unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].label, "格式化");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_deletion_cascades_hooks() {
        let conn = test_conn();
        let dir = temp_project_dir("cascade");
        let pid = project::add(&conn, &dir, "demo", "").unwrap().id;
        std::fs::write(
            Path::new(&dir).join("package.json"),
            r#"{"name":"demo","scripts":{"dev":"vite"}}"#,
        )
        .unwrap();
        create_hook(&conn, pid, "code_update", "packageScript", ".\ndev").unwrap();
        conn.execute("DELETE FROM projects WHERE id = ?1", params![pid])
            .unwrap();
        assert!(list_hooks(&conn, pid).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
