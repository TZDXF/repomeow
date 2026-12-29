//! Hook 配置存储、创建校验、排序启停与运行历史读写。

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::commands::script;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{ProjectHook, ProjectHookInput, ProjectHookRun};
use crate::path_util::{canonical_clean, clean_str};
use crate::time_util::now_ts;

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

/// project_hooks 全列常量(顺序与 map_hook_row 严格一致)。
pub(crate) const HOOK_COLS: &str = "id, project_id, stage, kind, target_key, label, args, action_config, working_dir, enabled, sort_order, created_at, updated_at";

const RUN_COLS: &str = "id, batch_id, hook_id, project_id, stage, label, kind, status, trigger_source, exit_code, session_id, error_message, output_summary, started_at, finished_at, duration_ms";

fn map_hook_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectHook> {
    Ok(ProjectHook {
        id: row.get(0)?,
        project_id: row.get(1)?,
        stage: row.get(2)?,
        kind: row.get(3)?,
        target_key: row.get(4)?,
        label: row.get(5)?,
        args: row.get(6)?,
        action_config: row.get(7)?,
        working_dir: row.get(8)?,
        enabled: row.get::<_, i64>(9)? != 0,
        sort_order: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn map_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectHookRun> {
    Ok(ProjectHookRun {
        id: row.get(0)?,
        batch_id: row.get(1)?,
        hook_id: row.get(2)?,
        project_id: row.get(3)?,
        stage: row.get(4)?,
        label: row.get(5)?,
        kind: row.get(6)?,
        status: row.get(7)?,
        trigger_source: row.get(8)?,
        exit_code: row.get(9)?,
        session_id: row.get::<_, Option<i64>>(10)?.map(|v| v as u64),
        error_message: row.get(11)?,
        output_summary: row.get(12)?,
        started_at: row.get(13)?,
        finished_at: row.get(14)?,
        duration_ms: row.get(15)?,
    })
}

pub(crate) fn hook_select(where_clause: &str) -> String {
    format!("SELECT {HOOK_COLS} FROM project_hooks WHERE {where_clause}")
}

pub(crate) fn get_hook(
    conn: &Connection,
    id: i64,
    project_id: i64,
) -> AppResult<Option<ProjectHook>> {
    Ok(conn
        .query_row(
            &hook_select("id = ?1 AND project_id = ?2"),
            params![id, project_id],
            map_hook_row,
        )
        .optional()?)
}

pub(crate) fn get_hook_by_id(conn: &Connection, id: i64) -> AppResult<Option<ProjectHook>> {
    Ok(conn
        .query_row(&hook_select("id = ?1"), params![id], map_hook_row)
        .optional()?)
}

pub(crate) fn list_hooks(conn: &Connection, project_id: i64) -> AppResult<Vec<ProjectHook>> {
    let sql = format!(
        "SELECT {HOOK_COLS} FROM project_hooks WHERE project_id = ?1 ORDER BY stage, sort_order, id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![project_id], map_hook_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(crate) fn list_stage_hooks(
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
pub(crate) fn safe_relative_dir(dir: &str) -> Option<PathBuf> {
    if dir.contains('\0') {
        return None;
    }
    let mut out = PathBuf::new();
    for component in Path::new(dir).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    // 防御跨平台分隔符绕过(如在 Unix 上构造含反斜杠 `..\` 的目录)
    if dir.split(['/', '\\']).any(|seg| seg == "..") {
        return None;
    }
    Some(out)
}

/// 解析 package.json 中的指定 script,返回 (展示名, 完整命令, 工作目录)。
fn resolve_package_script(
    project_path: &str,
    target_key: &str,
) -> Option<(String, String, Option<String>)> {
    let (dir, name) = target_key.split_once('\n')?;
    if name.trim().is_empty() || name.contains('\n') {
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
        Some(clean_str(&package_dir.to_string_lossy()))
    };
    Some((name.to_string(), format!("{manager} run {name}"), cwd))
}

fn invalid_config(detail: impl Into<String>) -> AppError {
    AppError::coded(ErrorCode::HookInvalidConfig, detail)
}

fn default_label(conn: &Connection, project_id: i64, input: &ProjectHookInput) -> String {
    match input.kind.as_str() {
        "customCommand" => input
            .target_key
            .trim()
            .parse::<i64>()
            .ok()
            .and_then(|cid| {
                conn.query_row(
                    "SELECT name FROM custom_commands WHERE id = ?1 AND project_id = ?2",
                    params![cid, project_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
            })
            .unwrap_or_else(|| input.target_key.trim().to_string()),
        "packageScript" => input
            .target_key
            .split_once('\n')
            .map(|(_, name)| name.trim().to_string())
            .unwrap_or_else(|| input.target_key.clone()),
        "dockerCompose" => input.target_key.trim().to_string(),
        "webhook" => reqwest::Url::parse(input.target_key.trim())
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| input.target_key.trim().to_string()),
        "inlineCommand" | "aiPrompt" => {
            let first = input
                .target_key
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .chars()
                .take(40)
                .collect::<String>();
            if first.is_empty() {
                input.kind.clone()
            } else {
                first
            }
        }
        _ => input.target_key.trim().to_string(),
    }
}

/// 创建 Hook。label 为空时按 target 推导。
/// 判重规则:同项目同阶段下 (kind, target_key, args, label) 完全相同视为重复 -> HookDuplicate。
pub(crate) fn create_hook(
    conn: &Connection,
    project_id: i64,
    input: &ProjectHookInput,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    let tx = conn.unchecked_transaction()?;
    validate_input(&tx, project_id, input)?;
    let label = if input.label.trim().is_empty() {
        default_label(&tx, project_id, input)
    } else {
        input.label.trim().to_string()
    };

    let duplicate: bool = tx.query_row(
        "SELECT COUNT(*) > 0 FROM project_hooks
         WHERE project_id = ?1 AND stage = ?2 AND kind = ?3 AND target_key = ?4
           AND args = ?5 AND label = ?6",
        params![
            project_id,
            input.stage,
            input.kind,
            input.target_key,
            input.args,
            label,
        ],
        |row| row.get(0),
    )?;
    if duplicate {
        return Err(AppError::coded(ErrorCode::HookDuplicate, label));
    }

    let now = now_ts();
    let enabled = i64::from(input.enabled);
    tx.execute(
        "INSERT INTO project_hooks (
            project_id, stage, kind, target_key, label, args, action_config, working_dir,
            enabled, sort_order, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?10)",
        params![
            project_id,
            input.stage,
            input.kind,
            input.target_key,
            label,
            input.args,
            input.action_config,
            input.working_dir,
            enabled,
            now,
        ],
    )?;
    let hook_id = tx.last_insert_rowid();

    let target_rows: Vec<i64> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM project_hooks
             WHERE project_id = ?1 AND stage = ?2 AND id != ?3 ORDER BY sort_order, id",
        )?;
        let rows = stmt.query_map(params![project_id, input.stage, hook_id], |row| row.get(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let target_pos = index.unwrap_or(target_rows.len()).min(target_rows.len());
    let mut ordered = target_rows;
    ordered.insert(target_pos, hook_id);
    for (pos, hid) in ordered.iter().enumerate() {
        tx.execute(
            "UPDATE project_hooks SET sort_order = ?1 WHERE id = ?2",
            params![pos as i64, hid],
        )?;
    }
    tx.commit()?;

    conn.query_row(&hook_select("id = ?1"), params![hook_id], map_hook_row)
        .map_err(AppError::from)
}

#[cfg(test)]
pub(crate) fn create_hook_at(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    kind: &str,
    target_key: &str,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    let input = ProjectHookInput {
        stage: stage.to_string(),
        kind: kind.to_string(),
        target_key: target_key.to_string(),
        ..ProjectHookInput::default()
    };
    create_hook(conn, project_id, &input, index)
}

/// 原地更新单条 Hook 的完整配置(校验规则与 create_hook 一致,label 为空时自动推导)。
pub(crate) fn update_hook(
    conn: &Connection,
    id: i64,
    input: &ProjectHookInput,
) -> AppResult<Option<ProjectHook>> {
    let Some(existing) = get_hook_by_id(conn, id)? else {
        return Ok(None);
    };
    let tx = conn.unchecked_transaction()?;
    validate_input(&tx, existing.project_id, input)?;
    let label = if input.label.trim().is_empty() {
        default_label(&tx, existing.project_id, input)
    } else {
        input.label.trim().to_string()
    };
    let duplicate: bool = tx.query_row(
        "SELECT COUNT(*) > 0 FROM project_hooks
         WHERE project_id = ?1 AND stage = ?2 AND kind = ?3 AND target_key = ?4
           AND args = ?5 AND label = ?6 AND id != ?7",
        params![
            existing.project_id,
            input.stage,
            input.kind,
            input.target_key,
            input.args,
            label,
            id,
        ],
        |row| row.get(0),
    )?;
    if duplicate {
        return Err(AppError::coded(ErrorCode::HookDuplicate, label));
    }
    tx.execute(
        "UPDATE project_hooks SET stage = ?1, kind = ?2, target_key = ?3, label = ?4,
            args = ?5, action_config = ?6, working_dir = ?7, enabled = ?8, updated_at = ?9
         WHERE id = ?10",
        params![
            input.stage,
            input.kind,
            input.target_key,
            label,
            input.args,
            input.action_config,
            input.working_dir,
            i64::from(input.enabled),
            now_ts(),
            id,
        ],
    )?;
    tx.commit()?;
    get_hook_by_id(conn, id)
}

pub(crate) fn set_hook_enabled(conn: &Connection, id: i64, enabled: bool) -> AppResult<()> {
    conn.execute(
        "UPDATE project_hooks SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
        params![i64::from(enabled), now_ts(), id],
    )?;
    Ok(())
}

pub(crate) fn reorder_hooks(
    conn: &Connection,
    project_id: i64,
    stage: &str,
    ids: &[i64],
) -> AppResult<()> {
    if !STAGES.contains(&stage) {
        return Err(invalid_config(stage));
    }
    let tx = conn.unchecked_transaction()?;
    let existing: Vec<i64> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM project_hooks WHERE project_id = ?1 AND stage = ?2 ORDER BY sort_order, id",
        )?;
        let rows = stmt.query_map(params![project_id, stage], |row| row.get(0))?;
        rows.collect::<Result<Vec<i64>, _>>()?
    };
    let existing_set: HashSet<i64> = existing.iter().copied().collect();
    let mut seen = HashSet::new();
    for id in ids {
        if !existing_set.contains(id) || !seen.insert(*id) {
            return Err(invalid_config(format!("invalid reorder id: {id}")));
        }
    }
    let final_order: Vec<i64> = if ids.len() == existing.len() {
        ids.to_vec()
    } else {
        // 部分列表:列出的排前,未列出的按原相对顺序跟后
        let mut rest: Vec<i64> = existing
            .into_iter()
            .filter(|id| !seen.contains(id))
            .collect();
        let mut out = ids.to_vec();
        out.append(&mut rest);
        out
    };
    for (pos, hid) in final_order.iter().enumerate() {
        tx.execute(
            "UPDATE project_hooks SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
            params![pos as i64, now_ts(), hid],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn delete_hook(conn: &Connection, id: i64) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM project_hooks WHERE id = ?1", params![id])?;
    tx.execute(
        "DELETE FROM project_hook_runs WHERE hook_id = ?1",
        params![id],
    )?;
    tx.commit()?;
    Ok(())
}

fn project_by_path(conn: &Connection, path: &str) -> Option<(i64, String, String)> {
    let clean = clean_str(path);
    if clean.is_empty() {
        return None;
    }
    conn.query_row(
        "SELECT id, name, path FROM projects WHERE path = ?1 AND archived_at IS NULL",
        params![clean],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .ok()
    .flatten()
}

/// 按仓库内任意路径(主工作区或 worktree)解析所属已登记主项目:
/// 返回 (project_id, project_name, main_project_path)。
pub(crate) fn resolve_project_for_path(
    conn: &Connection,
    path: &str,
) -> Option<(i64, String, String)> {
    if path.trim().is_empty() {
        return None;
    }
    if let Some(hit) = project_by_path(conn, path) {
        return Some(hit);
    }
    // 解析 git common dir(worktree 的 commondir 指向主仓 .git)
    let mut common_dir: Option<PathBuf> = None;
    if let Ok(repo) = git2::Repository::discover(path) {
        let raw = repo.commondir().to_path_buf();
        if raw.is_absolute() {
            common_dir = Some(raw);
        } else {
            let from_gitdir = repo.path().join(&raw);
            if from_gitdir.exists() {
                common_dir = Some(from_gitdir);
            } else {
                common_dir = Some(Path::new(path).join(&raw));
            }
        }
    }
    if common_dir.is_none() {
        // 回退 git CLI
        if let Ok(out) = std::process::Command::new("git")
            .args([
                "-C",
                path,
                "rev-parse",
                "--path-format=absolute",
                "--git-common-dir",
            ])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    common_dir = Some(PathBuf::from(text));
                }
            }
        }
    }
    if let Some(dir) = common_dir {
        let canonical = canonical_clean(&dir);
        // 常规布局:commondir = <主工作区>/.git,parent 即主工作区根
        if let Some(parent) = Path::new(&canonical).parent() {
            if let Some(hit) = project_by_path(conn, &parent.to_string_lossy()) {
                return Some(hit);
            }
        }
        // 兼容 commondir 本身即项目根的特殊布局
        if let Some(hit) = project_by_path(conn, &canonical) {
            return Some(hit);
        }
    }
    None
}

/// 校验输入配置合法性(stage/kind/target/url/docker/ai 与 working_dir 安全相对路径)。
pub(crate) fn validate_input(
    conn: &Connection,
    project_id: i64,
    input: &ProjectHookInput,
) -> AppResult<()> {
    let project_path = project_path_at(conn, project_id)?;
    if !STAGES.contains(&input.stage.as_str()) {
        return Err(invalid_config(format!("invalid stage: {}", input.stage)));
    }
    if !KINDS.contains(&input.kind.as_str()) {
        return Err(invalid_config(format!("invalid kind: {}", input.kind)));
    }
    if !input.working_dir.trim().is_empty() && safe_relative_dir(input.working_dir.trim()).is_none()
    {
        return Err(invalid_config(format!(
            "invalid working_dir: {}",
            input.working_dir
        )));
    }

    match input.kind.as_str() {
        "customCommand" => {
            let command_id: i64 =
                input.target_key.trim().parse().map_err(|_| {
                    AppError::coded(ErrorCode::HookCommandNotFound, &input.target_key)
                })?;
            let exists: bool = conn.query_row(
                "SELECT COUNT(*) > 0 FROM custom_commands WHERE id = ?1 AND project_id = ?2",
                params![command_id, project_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(AppError::coded(
                    ErrorCode::HookCommandNotFound,
                    &input.target_key,
                ));
            }
        }
        "packageScript" => {
            if resolve_package_script(&project_path, &input.target_key).is_none() {
                return Err(AppError::coded(
                    ErrorCode::HookCommandNotFound,
                    &input.target_key,
                ));
            }
        }
        "inlineCommand" | "aiPrompt" => {
            if input.target_key.trim().is_empty() {
                return Err(invalid_config(format!(
                    "target_key required for {}",
                    input.kind
                )));
            }
        }
        "webhook" => {
            let parsed = reqwest::Url::parse(input.target_key.trim()).map_err(|_| {
                invalid_config(format!("invalid webhook url: {}", input.target_key))
            })?;
            if !matches!(parsed.scheme(), "http" | "https")
                || !parsed.host_str().is_some_and(|h| !h.is_empty())
            {
                return Err(invalid_config(format!(
                    "invalid webhook url: {}",
                    input.target_key
                )));
            }
        }
        "dockerCompose" => {
            if input.target_key.trim().is_empty()
                || safe_relative_dir(input.target_key.trim()).is_none()
            {
                return Err(invalid_config(format!(
                    "invalid dockerCompose target: {}",
                    input.target_key
                )));
            }
            let cfg = input.action_config.trim();
            if !cfg.is_empty()
                && (cfg.starts_with('{') || cfg.starts_with('['))
                && serde_json::from_str::<serde_json::Value>(cfg).is_err()
            {
                return Err(invalid_config("invalid dockerCompose action_config JSON"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// 为手动运行预创建 queued 状态的运行记录(返回与 hooks 顺序对应的 run id 列表)。
pub(crate) fn insert_queued_runs(
    conn: &Connection,
    batch_id: &str,
    project_id: i64,
    hooks: &[ProjectHook],
    trigger_source: &str,
) -> AppResult<Vec<i64>> {
    let tx = conn.unchecked_transaction()?;
    let now = now_ts();
    let mut ids = Vec::with_capacity(hooks.len());
    for hook in hooks {
        tx.execute(
            "INSERT INTO project_hook_runs (
                batch_id, hook_id, project_id, stage, label, kind, status, trigger_source, started_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', ?7, ?8)",
            params![
                batch_id,
                hook.id,
                project_id,
                hook.stage,
                hook.label,
                hook.kind,
                trigger_source,
                now,
            ],
        )?;
        ids.push(tx.last_insert_rowid());
    }
    tx.commit()?;
    Ok(ids)
}

pub(crate) fn list_hook_runs(
    conn: &Connection,
    project_id: i64,
    stage: Option<&str>,
    limit: i64,
) -> AppResult<Vec<ProjectHookRun>> {
    let limit = limit.clamp(1, 500);
    let sql = match stage {
        Some(s) if !s.trim().is_empty() => format!(
            "SELECT {RUN_COLS} FROM project_hook_runs
             WHERE project_id = ?1 AND stage = ?2 ORDER BY started_at DESC, id DESC LIMIT ?3"
        ),
        _ => format!(
            "SELECT {RUN_COLS} FROM project_hook_runs
             WHERE project_id = ?1 ORDER BY started_at DESC, id DESC LIMIT ?2"
        ),
    };
    let mut stmt = conn.prepare(&sql)?;
    let runs: Vec<ProjectHookRun> = match stage {
        Some(s) if !s.trim().is_empty() => {
            let rows = stmt.query_map(params![project_id, s, limit], map_run_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        _ => {
            let rows = stmt.query_map(params![project_id, limit], map_run_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
    };
    Ok(runs)
}

pub(crate) fn clear_hook_runs(conn: &Connection, project_id: i64) -> AppResult<()> {
    clear_hook_runs_filtered(conn, project_id, None).map(|_| ())
}

/// 按项目(可选阶段)在单个 Immediate 事务内清理 Hook 运行历史,返回删除条数。
pub(crate) fn clear_hook_runs_filtered(
    conn: &Connection,
    project_id: i64,
    stage: Option<&str>,
) -> AppResult<usize> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let deleted = match stage.map(str::trim).filter(|s| !s.is_empty()) {
        Some(stage) => tx.execute(
            "DELETE FROM project_hook_runs WHERE project_id = ?1 AND stage = ?2",
            params![project_id, stage],
        )?,
        None => tx.execute(
            "DELETE FROM project_hook_runs WHERE project_id = ?1",
            params![project_id],
        )?,
    };
    tx.commit()?;
    Ok(deleted)
}

/// 每项目仅保留最新 500 条运行记录。
pub(crate) fn prune_hook_runs(conn: &Connection, project_id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM project_hook_runs WHERE project_id = ?1 AND id NOT IN (
            SELECT id FROM project_hook_runs WHERE project_id = ?1
            ORDER BY started_at DESC, id DESC LIMIT 500
         )",
        params![project_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{project, script};
    use crate::db;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        conn
    }

    fn temp_project_dir(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-hook-store-{tag}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        canonical_clean(&dir)
    }

    fn setup_project(tag: &str, scripts_json: &str) -> (Connection, i64, String) {
        let conn = test_conn();
        let dir = temp_project_dir(tag);
        if !scripts_json.is_empty() {
            std::fs::write(
                Path::new(&dir).join("package.json"),
                format!(r#"{{"name":"demo","scripts":{scripts_json}}}"#),
            )
            .unwrap();
        }
        let p = project::add(&conn, &dir, "demo", "").unwrap();
        (conn, p.id, p.path)
    }

    fn base_input(stage: &str, kind: &str, target_key: &str) -> ProjectHookInput {
        ProjectHookInput {
            stage: stage.into(),
            kind: kind.into(),
            target_key: target_key.into(),
            ..ProjectHookInput::default()
        }
    }

    #[test]
    fn validates_inputs_and_default_labels() {
        let (conn, pid, _path) = setup_project("validate", r#"{"dev":"vite","build":"tsc"}"#);
        let custom = script::create_command(&conn, pid, "格式化", "pnpm format", "", "").unwrap();

        // customCommand 默认 label 取命令名
        let c_hook = create_hook(
            &conn,
            pid,
            &base_input("code_update", "customCommand", &custom.id.to_string()),
            None,
        )
        .unwrap();
        assert_eq!(c_hook.label, "格式化");

        // customCommand 属于别的项目/不存在 -> HookCommandNotFound
        assert!(matches!(
            create_hook(&conn, pid, &base_input("code_update", "customCommand", "9999"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            create_hook(&conn, pid, &base_input("code_update", "customCommand", "abc"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));

        // packageScript 不存在/逃逸 -> HookCommandNotFound
        assert!(matches!(
            create_hook(&conn, pid, &base_input("code_update", "packageScript", ".\nmissing"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            create_hook(&conn, pid, &base_input("code_update", "packageScript", "..\ndev"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));

        // inlineCommand 默认 label 截断,webhook host 默认 label
        let long_cmd = "a".repeat(60);
        let inline = create_hook(
            &conn,
            pid,
            &base_input("commit", "inlineCommand", &long_cmd),
            None,
        )
        .unwrap();
        assert_eq!(inline.label.chars().count(), 40);

        let webhook = create_hook(
            &conn,
            pid,
            &base_input("push", "webhook", "https://example.com/hook/1"),
            None,
        )
        .unwrap();
        assert_eq!(webhook.label, "example.com");
        assert!(matches!(
            create_hook(&conn, pid, &base_input("push", "webhook", "ftp://example.com/x"), None),
            Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
        ));
        assert!(matches!(
            create_hook(&conn, pid, &base_input("push", "webhook", "not a url"), None),
            Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
        ));

        // 各类枚举/范围/相对路径校验
        for bad in [
            ProjectHookInput {
                working_dir: "../outside".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                working_dir: "/abs".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                target_key: "  ".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                stage: "nope".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                kind: "nope".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                target_key: "../compose.yml".into(),
                ..base_input("push", "dockerCompose", "../compose.yml")
            },
            ProjectHookInput {
                action_config: "{broken".into(),
                ..base_input("push", "dockerCompose", "docker-compose.yml")
            },
        ] {
            assert!(
                matches!(
                    create_hook(&conn, pid, &bad, None),
                    Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
                ),
                "expected HookInvalidConfig for {bad:?}"
            );
        }
        assert!(matches!(
            create_hook(&conn, 99999, &base_input("push", "inlineCommand", "ls"), None),
            Err(ref e) if e.is_code(ErrorCode::ProjectNotFound)
        ));
    }

    #[test]
    fn dedup_allows_different_args_and_orders_correctly() {
        let (conn, pid, _path) = setup_project("order", r#"{"a":"1","b":"2","c":"3","d":"4"}"#);
        let ha = create_hook_at(&conn, pid, "commit", "packageScript", ".\na", None).unwrap();
        let hb = create_hook_at(&conn, pid, "commit", "packageScript", ".\nb", None).unwrap();
        assert_eq!(ha.sort_order, 0);
        assert_eq!(hb.sort_order, 1);

        // 参数不同允许共存,完全相同判重
        let args_a = ProjectHookInput {
            stage: ha.stage.clone(),
            kind: ha.kind.clone(),
            target_key: ha.target_key.clone(),
            label: ha.label.clone(),
            args: "--watch".into(),
            action_config: ha.action_config.clone(),
            working_dir: ha.working_dir.clone(),
            enabled: ha.enabled,
        };
        let ha_args = create_hook(&conn, pid, &args_a, None).unwrap();
        assert_ne!(ha_args.id, ha.id);
        assert!(matches!(
            create_hook(&conn, pid, &args_a, None),
            Err(ref e) if e.is_code(ErrorCode::HookDuplicate)
        ));
        // 指定位置插入
        let hd = create_hook_at(&conn, pid, "commit", "packageScript", ".\nd", Some(0)).unwrap();
        let hc = create_hook_at(&conn, pid, "commit", "packageScript", ".\nc", Some(2)).unwrap();
        let ids: Vec<i64> = list_stage_hooks(&conn, pid, "commit")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, vec![hd.id, ha.id, hc.id, hb.id, ha_args.id]);

        // reorder 校验归属
        let other = create_hook_at(&conn, pid, "push", "packageScript", ".\nb", None).unwrap();
        assert!(reorder_hooks(&conn, pid, "commit", &[hc.id, 999999]).is_err());
        assert!(reorder_hooks(&conn, pid, "commit", &[other.id]).is_err());
        reorder_hooks(
            &conn,
            pid,
            "commit",
            &[ha.id, hd.id, hc.id, hb.id, ha_args.id],
        )
        .unwrap();
        let ids: Vec<i64> = list_stage_hooks(&conn, pid, "commit")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, vec![ha.id, hd.id, hc.id, hb.id, ha_args.id]);

        // enabled 开关
        set_hook_enabled(&conn, ha.id, false).unwrap();
        assert!(!store_hook(&conn, ha.id).enabled);
    }

    fn store_hook(conn: &Connection, id: i64) -> ProjectHook {
        conn.query_row(&hook_select("id = ?1"), params![id], map_hook_row)
            .unwrap()
    }

    #[test]
    fn resolves_worktree_and_subdirectory_to_main_project() {
        let conn = test_conn();
        let main_dir = temp_project_dir("wt-main");
        let repo = git2::Repository::init(&main_dir).unwrap();
        // 提交初始 commit 使 worktree 可用
        std::fs::write(Path::new(&main_dir).join("README.md"), "hello").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("README.md")).unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        let parent_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
        let _parent = repo.find_commit(parent_oid).unwrap();

        let p = project::add(&conn, &main_dir, "主项目", "").unwrap();
        let main_path = p.path.clone();
        assert_eq!(
            resolve_project_for_path(&conn, &main_path),
            Some((p.id, "主项目".into(), main_path.clone()))
        );

        // 子目录精确匹配不命中,但经 commondir 可解析到主项目
        let sub = Path::new(&main_dir).join("src/nested");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(
            resolve_project_for_path(&conn, &sub.to_string_lossy()),
            Some((p.id, "主项目".into(), main_path.clone()))
        );

        // 创建 worktree
        let wt_dir = temp_project_dir("wt-linked");
        std::fs::remove_dir_all(&wt_dir).unwrap();
        let status = std::process::Command::new("git")
            .args([
                "-C", &main_path, "worktree", "add", &wt_dir, "-b", "wt-test",
            ])
            .output()
            .expect("run git worktree add");
        assert!(
            status.status.success(),
            "worktree add failed: {:?}",
            status.stderr
        );
        assert_eq!(
            resolve_project_for_path(&conn, &wt_dir),
            Some((p.id, "主项目".into(), main_path.clone()))
        );
        let wt_sub = Path::new(&wt_dir).join("deep/dir");
        std::fs::create_dir_all(&wt_sub).unwrap();
        assert_eq!(
            resolve_project_for_path(&conn, &wt_sub.to_string_lossy()),
            Some((p.id, "主项目".into(), main_path.clone()))
        );

        // 未登记仓库返回 None
        let other_dir = temp_project_dir("wt-other");
        git2::Repository::init(&other_dir).unwrap();
        assert_eq!(resolve_project_for_path(&conn, &other_dir), None);

        let _ = std::fs::remove_dir_all(&main_dir);
        let _ = std::fs::remove_dir_all(&wt_dir);
        let _ = std::fs::remove_dir_all(&other_dir);
    }

    #[test]
    fn history_lifecycle() {
        let (conn, pid, path) = setup_project("history", r#"{"build":"vite build"}"#);
        let hook_a = create_hook(
            &conn,
            pid,
            &base_input("commit", "inlineCommand", "echo a"),
            None,
        )
        .unwrap();
        let hook_b = create_hook(
            &conn,
            pid,
            &base_input("commit", "inlineCommand", "echo b"),
            None,
        )
        .unwrap();

        // 运行历史:queued 插入 / 排序过滤 / 删除 hook 清理
        let hooks = vec![hook_a.clone(), hook_b.clone()];
        let run_ids = insert_queued_runs(&conn, "batch-1", pid, &hooks, "manual").unwrap();
        assert_eq!(run_ids.len(), 2);
        let listed = list_hook_runs(&conn, pid, Some("commit"), 10).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, run_ids[1]); // 同秒按 id DESC
        assert!(listed.iter().all(|r| r.status == "queued"));
        assert_eq!(list_hook_runs(&conn, pid, None, 1).unwrap().len(), 1);
        assert_eq!(list_hook_runs(&conn, pid, None, 0).unwrap().len(), 1);
        assert_eq!(list_hook_runs(&conn, pid, None, 99999).unwrap().len(), 2);

        delete_hook(&conn, hook_a.id).unwrap();
        assert!(list_hook_runs(&conn, pid, None, 100)
            .unwrap()
            .iter()
            .all(|r| r.hook_id != Some(hook_a.id)));
        assert!(list_hook_runs(&conn, pid, None, 100)
            .unwrap()
            .iter()
            .any(|r| r.hook_id == Some(hook_b.id)));

        // prune 只保留 500 条
        for i in 0..510 {
            let mut h = hook_b.clone();
            h.id = 50_000 + i;
            insert_queued_runs(&conn, &format!("b-{i}"), pid, &[h], "manual").unwrap();
        }
        prune_hook_runs(&conn, pid).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM project_hook_runs WHERE project_id = ?1",
                params![pid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 500);

        // 项目删除级联清理运行历史(FK ON DELETE CASCADE)
        conn.execute("DELETE FROM projects WHERE id = ?1", params![pid])
            .unwrap();
        assert_eq!(list_hook_runs(&conn, pid, None, 100).unwrap().len(), 0);
        let _ = path;
    }
}
