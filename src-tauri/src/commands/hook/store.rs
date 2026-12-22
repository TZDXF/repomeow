//! Hook 配置存储、校验、过滤匹配、导入导出与运行历史读写。

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use globset::{GlobBuilder, GlobMatcher};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::commands::script;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{
    CopyHooksResult, HookTriggerContext, ProjectHook, ProjectHookInput, ProjectHookRun,
};
use crate::path_util::clean_str;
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
pub(crate) const HOOK_COLS: &str = "id, project_id, stage, kind, target_key, label, args, action_config, working_dir, enabled, timeout_secs, wait_mode, on_failure, branch_filter, path_filter, source_filter, cwd_mode, notify_on_failure, sort_order, created_at, updated_at";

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
        timeout_secs: row.get(10)?,
        wait_mode: row.get(11)?,
        on_failure: row.get(12)?,
        branch_filter: row.get(13)?,
        path_filter: row.get(14)?,
        source_filter: row.get(15)?,
        cwd_mode: row.get(16)?,
        notify_on_failure: row.get::<_, i64>(17)? != 0,
        sort_order: row.get(18)?,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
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
    let tx = conn.unchecked_transaction()?;
    let saved = save_hook_inner(&tx, id, project_id, input, index)?;
    tx.commit()?;
    Ok(saved)
}

/// 不自行开启事务的 save_hook 核心,供外层事务(copy/import)复用。
fn save_hook_inner(
    conn: &Connection,
    id: Option<i64>,
    project_id: i64,
    input: &ProjectHookInput,
    index: Option<usize>,
) -> AppResult<ProjectHook> {
    validate_input(conn, project_id, input)?;
    let label = if input.label.trim().is_empty() {
        default_label(conn, project_id, input)
    } else {
        input.label.trim().to_string()
    };

    let tx = conn;
    let duplicate: bool = tx.query_row(
        "SELECT COUNT(*) > 0 FROM project_hooks
         WHERE project_id = ?1 AND stage = ?2 AND kind = ?3 AND target_key = ?4
           AND args = ?5 AND label = ?6 AND id != COALESCE(?7, -1)",
        params![
            project_id,
            input.stage,
            input.kind,
            input.target_key,
            input.args,
            label,
            id
        ],
        |row| row.get(0),
    )?;
    if duplicate {
        return Err(AppError::coded(ErrorCode::HookDuplicate, label));
    }

    let now = now_ts();
    let old_info: Option<(String, i64)> = if let Some(hook_id) = id {
        tx.query_row(
            "SELECT stage, sort_order FROM project_hooks WHERE id = ?1 AND project_id = ?2",
            params![hook_id, project_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::coded(ErrorCode::HookCommandNotFound, hook_id.to_string()))?
        .into()
    } else {
        None
    };

    let enabled = i64::from(input.enabled);
    let notify = i64::from(input.notify_on_failure);
    let hook_id = if let Some(hook_id) = id {
        tx.execute(
            "UPDATE project_hooks SET
                project_id = ?1, stage = ?2, kind = ?3, target_key = ?4, label = ?5,
                args = ?6, action_config = ?7, working_dir = ?8, enabled = ?9,
                timeout_secs = ?10, wait_mode = ?11, on_failure = ?12,
                branch_filter = ?13, path_filter = ?14, source_filter = ?15,
                cwd_mode = ?16, notify_on_failure = ?17, updated_at = ?18
             WHERE id = ?19",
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
                input.timeout_secs,
                input.wait_mode,
                input.on_failure,
                input.branch_filter,
                input.path_filter,
                input.source_filter,
                input.cwd_mode,
                notify,
                now,
                hook_id,
            ],
        )?;
        hook_id
    } else {
        tx.execute(
            "INSERT INTO project_hooks (
                project_id, stage, kind, target_key, label, args, action_config, working_dir,
                enabled, timeout_secs, wait_mode, on_failure, branch_filter, path_filter,
                source_filter, cwd_mode, notify_on_failure, sort_order, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 0, ?18, ?18)",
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
                input.timeout_secs,
                input.wait_mode,
                input.on_failure,
                input.branch_filter,
                input.path_filter,
                input.source_filter,
                input.cwd_mode,
                notify,
                now,
            ],
        )?;
        tx.last_insert_rowid()
    };

    // 目标阶段顺序重排(UPDATE 不改 sort_order,可据旧 sort_order 精确还原原相对位置)
    let target_rows: Vec<(i64, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT id, sort_order FROM project_hooks
             WHERE project_id = ?1 AND stage = ?2 AND id != ?3 ORDER BY sort_order, id",
        )?;
        let rows = stmt.query_map(params![project_id, input.stage, hook_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        rows.collect::<Result<Vec<(i64, i64)>, _>>()?
    };
    let target_pos = match index {
        Some(idx) => idx.min(target_rows.len()),
        None => match &old_info {
            Some((old_stage, old_order)) if old_stage == &input.stage => target_rows
                .iter()
                .filter(|(other_id, other_order)| {
                    *other_order < *old_order || (*other_order == *old_order && *other_id < hook_id)
                })
                .count(),
            _ => target_rows.len(),
        },
    };
    let mut ordered: Vec<i64> = target_rows
        .into_iter()
        .map(|(other_id, _)| other_id)
        .collect();
    ordered.insert(target_pos.min(ordered.len()), hook_id);
    for (pos, hid) in ordered.iter().enumerate() {
        tx.execute(
            "UPDATE project_hooks SET sort_order = ?1 WHERE id = ?2",
            params![pos as i64, hid],
        )?;
    }

    // 若跨阶段移动,压缩原阶段 sort_order
    if let Some((old, _)) = old_info {
        if old != input.stage {
            let old_ids: Vec<i64> = {
                let mut stmt = tx.prepare(
                    "SELECT id FROM project_hooks WHERE project_id = ?1 AND stage = ?2 ORDER BY sort_order, id",
                )?;
                let rows = stmt.query_map(params![project_id, old], |row| row.get(0))?;
                rows.collect::<Result<Vec<i64>, _>>()?
            };
            for (pos, hid) in old_ids.iter().enumerate() {
                tx.execute(
                    "UPDATE project_hooks SET sort_order = ?1 WHERE id = ?2",
                    params![pos as i64, hid],
                )?;
            }
        }
    }

    conn.query_row(&hook_select("id = ?1"), params![hook_id], map_hook_row)
        .map_err(AppError::from)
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
    let input = ProjectHookInput {
        stage: stage.to_string(),
        kind: kind.to_string(),
        target_key: target_key.to_string(),
        ..ProjectHookInput::default()
    };
    save_hook(conn, None, project_id, &input, index)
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
        let canonical = dir.canonicalize().unwrap_or(dir);
        // 常规布局:commondir = <主工作区>/.git,parent 即主工作区根
        if let Some(parent) = canonical.parent() {
            if let Some(hit) = project_by_path(conn, &parent.to_string_lossy()) {
                return Some(hit);
            }
        }
        // 兼容 commondir 本身即项目根的特殊布局
        if let Some(hit) = project_by_path(conn, &canonical.to_string_lossy()) {
            return Some(hit);
        }
    }
    None
}

fn compile_matcher(pattern: &str) -> Option<GlobMatcher> {
    GlobBuilder::new(pattern)
        .literal_separator(false)
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

fn pattern_matches(pattern: &str, value: &str) -> bool {
    match compile_matcher(pattern) {
        Some(m) => {
            m.is_match(value) || (value.contains('\\') && m.is_match(value.replace('\\', "/")))
        }
        None => pattern == value,
    }
}

fn source_matches(source_filter: &str, trigger_source: &str) -> bool {
    match source_filter {
        "" | "all" => true,
        "manual" => matches!(trigger_source, "manual" | "cli"),
        "automatic" => trigger_source == "automatic",
        _ => false,
    }
}

fn branch_matches(branch_filter: &str, branch: Option<&str>) -> bool {
    let patterns: Vec<&str> = branch_filter
        .split(['\n', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if patterns.is_empty() {
        return true;
    }
    let Some(branch) = branch else {
        return false;
    };
    patterns.iter().any(|pat| pattern_matches(pat, branch))
}

fn path_matches(path_filter: &str, changed_files: &[String]) -> bool {
    if path_filter.trim().is_empty() {
        return true;
    }
    if changed_files.is_empty() {
        return false;
    }
    let mut includes: Vec<&str> = Vec::new();
    let mut excludes: Vec<&str> = Vec::new();
    for line in path_filter.lines() {
        let rule = line.trim();
        if rule.is_empty() {
            continue;
        }
        if let Some(rest) = rule.strip_prefix('!') {
            let pat = rest.trim();
            if !pat.is_empty() {
                excludes.push(pat);
            }
        } else {
            includes.push(rule);
        }
    }
    if includes.is_empty() && excludes.is_empty() {
        return true;
    }
    changed_files.iter().any(|file| {
        let included = includes.is_empty() || includes.iter().any(|p| pattern_matches(p, file));
        let excluded = excludes.iter().any(|p| pattern_matches(p, file));
        included && !excluded
    })
}

/// 判断 Hook 的过滤条件是否匹配触发上下文(branch_filter / source_filter / path_filter)。
pub(crate) fn hook_matches_context(hook: &ProjectHook, ctx: &HookTriggerContext) -> bool {
    source_matches(&hook.source_filter, &ctx.trigger_source)
        && branch_matches(&hook.branch_filter, ctx.branch.as_deref())
        && path_matches(&hook.path_filter, &ctx.changed_files)
}

/// 校验输入配置合法性(stage/kind/timeout/wait_mode/on_failure/filters/url/docker/ai 必填项与 working_dir 安全相对路径)。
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
    if !(0..=86_400).contains(&input.timeout_secs) {
        return Err(invalid_config(format!(
            "invalid timeout_secs: {}",
            input.timeout_secs
        )));
    }
    if !matches!(input.wait_mode.as_str(), "exit" | "spawn") {
        return Err(invalid_config(format!(
            "invalid wait_mode: {}",
            input.wait_mode
        )));
    }
    if !matches!(input.on_failure.as_str(), "continue" | "stop") {
        return Err(invalid_config(format!(
            "invalid on_failure: {}",
            input.on_failure
        )));
    }
    if !matches!(input.source_filter.as_str(), "all" | "manual" | "automatic") {
        return Err(invalid_config(format!(
            "invalid source_filter: {}",
            input.source_filter
        )));
    }
    if !matches!(input.cwd_mode.as_str(), "project" | "worktree") {
        return Err(invalid_config(format!(
            "invalid cwd_mode: {}",
            input.cwd_mode
        )));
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
    conn.execute(
        "DELETE FROM project_hook_runs WHERE project_id = ?1",
        params![project_id],
    )?;
    Ok(())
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

fn push_skipped(skipped: &mut Vec<String>, label: &str) {
    if !skipped.iter().any(|item| item == label) {
        skipped.push(label.to_string());
    }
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
    project_path_at(conn, source_project_id)?;
    let target_path = project_path_at(conn, target_project_id)?;
    let source_hooks: Vec<ProjectHook> = match stage {
        Some(s) if !s.trim().is_empty() => list_stage_hooks(conn, source_project_id, s)?,
        _ => list_hooks(conn, source_project_id)?,
    };

    let tx = conn.unchecked_transaction()?;
    if replace {
        match stage {
            Some(s) if !s.trim().is_empty() => {
                tx.execute(
                    "DELETE FROM project_hooks WHERE project_id = ?1 AND stage = ?2",
                    params![target_project_id, s],
                )?;
            }
            _ => {
                tx.execute(
                    "DELETE FROM project_hooks WHERE project_id = ?1",
                    params![target_project_id],
                )?;
            }
        }
    }

    let mut added = 0i64;
    let mut skipped_labels: Vec<String> = Vec::new();
    for hook in &source_hooks {
        let mut input = ProjectHookInput::from_hook(hook);
        match hook.kind.as_str() {
            "customCommand" => {
                let source_cmd: Option<(String, String)> = hook
                    .target_key
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .and_then(|cid| {
                        tx.query_row(
                            "SELECT command, name FROM custom_commands WHERE id = ?1 AND project_id = ?2",
                            params![cid, source_project_id],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()
                        .ok()
                        .flatten()
                    });
                let Some((command_text, cmd_name)) = source_cmd else {
                    push_skipped(&mut skipped_labels, &hook.label);
                    continue;
                };
                let mapped_id: Option<i64> = tx
                    .query_row(
                        "SELECT id FROM custom_commands
                         WHERE project_id = ?1 AND command = ?2 ORDER BY id LIMIT 1",
                        params![target_project_id, command_text],
                        |row| row.get(0),
                    )
                    .optional()?;
                if let Some(tid) = mapped_id {
                    input.kind = "customCommand".into();
                    input.target_key = tid.to_string();
                } else {
                    input.kind = "inlineCommand".into();
                    input.target_key = command_text;
                    if input.label.trim().is_empty() {
                        input.label = cmd_name;
                    }
                }
            }
            "packageScript" if resolve_package_script(&target_path, &hook.target_key).is_none() => {
                push_skipped(&mut skipped_labels, &hook.label);
                continue;
            }
            _ => {}
        }
        let fallback_label = if input.label.trim().is_empty() {
            default_label(&tx, target_project_id, &input)
        } else {
            input.label.clone()
        };
        match save_hook_inner(&tx, None, target_project_id, &input, None) {
            Ok(_) => added += 1,
            Err(ref e) if e.code_enum() == ErrorCode::HookDuplicate => {
                push_skipped(&mut skipped_labels, &fallback_label);
            }
            Err(e) => return Err(e),
        }
    }
    tx.commit()?;
    Ok(CopyHooksResult {
        added,
        skipped_labels,
    })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HookExportFile {
    version: u32,
    hooks: Vec<ProjectHookInput>,
}

/// 导出 JSON:形如 {"version":1,"hooks":[{stage, kind, targetKey, label, ...}]}(不含项目 id/时间戳)。
pub(crate) fn export_hooks_json(conn: &Connection, project_id: i64) -> AppResult<String> {
    let hooks = list_hooks(conn, project_id)?
        .iter()
        .map(ProjectHookInput::from_hook)
        .collect();
    serde_json::to_string_pretty(&HookExportFile { version: 1, hooks })
        .map_err(|e| invalid_config(e.to_string()))
}

/// 从 JSON 导入(replace=true 时先删除 JSON 中出现的所有 stage 的现有 Hook;格式非法返回 HookInvalidConfig)。
pub(crate) fn import_hooks_json(
    conn: &Connection,
    project_id: i64,
    json: &str,
    replace: bool,
) -> AppResult<CopyHooksResult> {
    project_path_at(conn, project_id)?;
    let file: HookExportFile =
        serde_json::from_str(json).map_err(|e| invalid_config(format!("invalid JSON: {e}")))?;
    if file.version != 1 {
        return Err(invalid_config(format!(
            "unsupported export version: {}",
            file.version
        )));
    }

    let tx = conn.unchecked_transaction()?;
    if replace {
        let stages: HashSet<&str> = file.hooks.iter().map(|h| h.stage.as_str()).collect();
        for s in stages {
            tx.execute(
                "DELETE FROM project_hooks WHERE project_id = ?1 AND stage = ?2",
                params![project_id, s],
            )?;
        }
    }
    let mut added = 0i64;
    let mut skipped_labels: Vec<String> = Vec::new();
    for input in &file.hooks {
        let fallback_label = if input.label.trim().is_empty() {
            default_label(&tx, project_id, input)
        } else {
            input.label.clone()
        };
        match save_hook_inner(&tx, None, project_id, input, None) {
            Ok(_) => added += 1,
            Err(ref e) if e.code_enum() == ErrorCode::HookDuplicate => {
                push_skipped(&mut skipped_labels, &fallback_label);
            }
            Err(e) => return Err(e),
        }
    }
    tx.commit()?;
    Ok(CopyHooksResult {
        added,
        skipped_labels,
    })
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
        dir.canonicalize().unwrap().to_string_lossy().into_owned()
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
        let c_hook = save_hook(
            &conn,
            None,
            pid,
            &base_input("code_update", "customCommand", &custom.id.to_string()),
            None,
        )
        .unwrap();
        assert_eq!(c_hook.label, "格式化");

        // customCommand 属于别的项目/不存在 -> HookCommandNotFound
        assert!(matches!(
            save_hook(&conn, None, pid, &base_input("code_update", "customCommand", "9999"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            save_hook(&conn, None, pid, &base_input("code_update", "customCommand", "abc"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));

        // packageScript 不存在/逃逸 -> HookCommandNotFound
        assert!(matches!(
            save_hook(&conn, None, pid, &base_input("code_update", "packageScript", ".\nmissing"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        assert!(matches!(
            save_hook(&conn, None, pid, &base_input("code_update", "packageScript", "..\ndev"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));

        // inlineCommand 默认 label 截断,webhook host 默认 label
        let long_cmd = "a".repeat(60);
        let inline = save_hook(
            &conn,
            None,
            pid,
            &base_input("commit", "inlineCommand", &long_cmd),
            None,
        )
        .unwrap();
        assert_eq!(inline.label.chars().count(), 40);

        let webhook = save_hook(
            &conn,
            None,
            pid,
            &base_input("push", "webhook", "https://example.com/hook/1"),
            None,
        )
        .unwrap();
        assert_eq!(webhook.label, "example.com");
        assert!(matches!(
            save_hook(&conn, None, pid, &base_input("push", "webhook", "ftp://example.com/x"), None),
            Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
        ));
        assert!(matches!(
            save_hook(&conn, None, pid, &base_input("push", "webhook", "not a url"), None),
            Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
        ));

        // 各类枚举/范围/相对路径校验
        for bad in [
            ProjectHookInput {
                timeout_secs: -1,
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                timeout_secs: 86_401,
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                wait_mode: "forever".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                on_failure: "panic".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                source_filter: "cron".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
            ProjectHookInput {
                cwd_mode: "home".into(),
                ..base_input("push", "inlineCommand", "ls")
            },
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
                    save_hook(&conn, None, pid, &bad, None),
                    Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
                ),
                "expected HookInvalidConfig for {bad:?}"
            );
        }
        // 超时 0 与 86400 合法
        for ok_timeout in [0, 86_400] {
            save_hook(
                &conn,
                None,
                pid,
                &ProjectHookInput {
                    timeout_secs: ok_timeout,
                    label: format!("t{ok_timeout}"),
                    ..base_input("push", "aiPrompt", "总结变更")
                },
                None,
            )
            .unwrap();
        }
        assert!(matches!(
            save_hook(&conn, None, 99999, &base_input("push", "inlineCommand", "ls"), None),
            Err(ref e) if e.is_code(ErrorCode::ProjectNotFound)
        ));
    }

    #[test]
    fn dedup_allows_different_args_and_orders_correctly() {
        let (conn, pid, path) = setup_project("order", r#"{"a":"1","b":"2","c":"3","d":"4"}"#);
        let ha = create_hook_at(&conn, pid, "commit", "packageScript", ".\na", None).unwrap();
        let hb = create_hook_at(&conn, pid, "commit", "packageScript", ".\nb", None).unwrap();
        assert_eq!(ha.sort_order, 0);
        assert_eq!(hb.sort_order, 1);

        // 参数不同允许共存,完全相同判重
        let mut args_a = ProjectHookInput::from_hook(&ha);
        args_a.args = "--watch".into();
        let ha_args = save_hook(&conn, None, pid, &args_a, None).unwrap();
        assert_ne!(ha_args.id, ha.id);
        assert!(matches!(
            save_hook(&conn, None, pid, &args_a, None),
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

        // 同阶段更新不传 index 保持原位置
        let mut edit_hc = ProjectHookInput::from_hook(&hc);
        edit_hc.label = "c-edited".into();
        let updated = save_hook(&conn, Some(hc.id), pid, &edit_hc, None).unwrap();
        assert_eq!(updated.label, "c-edited");
        let ids: Vec<i64> = list_stage_hooks(&conn, pid, "commit")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids[2], hc.id);

        // 跨阶段移动追加到目标阶段末尾,并压缩原阶段 sort_order
        let other = create_hook_at(&conn, pid, "push", "packageScript", ".\nb", None).unwrap();
        let mut move_hd = ProjectHookInput::from_hook(&hd);
        move_hd.stage = "push".into();
        save_hook(&conn, Some(hd.id), pid, &move_hd, None).unwrap();
        let push_ids: Vec<i64> = list_stage_hooks(&conn, pid, "push")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(push_ids, vec![other.id, hd.id]);
        let commit_hooks = list_stage_hooks(&conn, pid, "commit").unwrap();
        assert_eq!(
            commit_hooks
                .iter()
                .map(|h| h.sort_order)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );

        // reorder 校验归属
        assert!(reorder_hooks(&conn, pid, "commit", &[hc.id, 999999]).is_err());
        assert!(reorder_hooks(&conn, pid, "commit", &[other.id]).is_err());
        reorder_hooks(&conn, pid, "commit", &[ha.id, hc.id, hb.id, ha_args.id]).unwrap();
        let ids: Vec<i64> = list_stage_hooks(&conn, pid, "commit")
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, vec![ha.id, hc.id, hb.id, ha_args.id]);

        // enabled 开关与更新不存在 id
        set_hook_enabled(&conn, ha.id, false).unwrap();
        assert!(!store_hook(&conn, ha.id).enabled);
        assert!(matches!(
            save_hook(&conn, Some(999999), pid, &base_input("commit", "inlineCommand", "ls"), None),
            Err(ref e) if e.is_code(ErrorCode::HookCommandNotFound)
        ));
        let _ = path;
    }

    fn store_hook(conn: &Connection, id: i64) -> ProjectHook {
        conn.query_row(&hook_select("id = ?1"), params![id], map_hook_row)
            .unwrap()
    }

    #[test]
    fn filters_branch_source_and_paths() {
        let base_hook = |branch: &str, path: &str, source: &str| ProjectHook {
            id: 1,
            project_id: 1,
            stage: "code_update".into(),
            kind: "inlineCommand".into(),
            target_key: "ls".into(),
            label: "ls".into(),
            args: String::new(),
            action_config: String::new(),
            working_dir: String::new(),
            enabled: true,
            timeout_secs: 60,
            wait_mode: "exit".into(),
            on_failure: "continue".into(),
            branch_filter: branch.into(),
            path_filter: path.into(),
            source_filter: source.into(),
            cwd_mode: "project".into(),
            notify_on_failure: false,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        };
        let ctx_with = |branch: Option<&str>, files: &[&str], source: &str| HookTriggerContext {
            branch: branch.map(str::to_string),
            changed_files: files.iter().map(|s| s.to_string()).collect(),
            trigger_source: source.into(),
            ..HookTriggerContext::default()
        };

        // source_filter
        let m = base_hook("", "", "manual");
        assert!(hook_matches_context(&m, &ctx_with(None, &[], "manual")));
        assert!(hook_matches_context(&m, &ctx_with(None, &[], "cli")));
        assert!(!hook_matches_context(&m, &ctx_with(None, &[], "automatic")));
        let a = base_hook("", "", "automatic");
        assert!(hook_matches_context(&a, &ctx_with(None, &[], "automatic")));
        assert!(!hook_matches_context(&a, &ctx_with(None, &[], "manual")));
        assert!(!hook_matches_context(&a, &ctx_with(None, &[], "cli")));
        let all = base_hook("", "", "all");
        assert!(hook_matches_context(&all, &ctx_with(None, &[], "whatever")));

        // branch_filter:逗号/换行分隔 glob、无效 glob 回退字符串相等、None 分支不匹配
        let bf = base_hook("main, release/*\nfix-[0-9]*", "", "all");
        assert!(hook_matches_context(
            &bf,
            &ctx_with(Some("main"), &[], "manual")
        ));
        assert!(hook_matches_context(
            &bf,
            &ctx_with(Some("release/1.0"), &[], "manual")
        ));
        assert!(hook_matches_context(
            &bf,
            &ctx_with(Some("fix-42"), &[], "manual")
        ));
        assert!(!hook_matches_context(
            &bf,
            &ctx_with(Some("develop"), &[], "manual")
        ));
        assert!(!hook_matches_context(&bf, &ctx_with(None, &[], "manual")));
        let invalid_glob = base_hook("a[unclosed", "", "all");
        assert!(hook_matches_context(
            &invalid_glob,
            &ctx_with(Some("a[unclosed"), &[], "manual")
        ));
        assert!(!hook_matches_context(
            &invalid_glob,
            &ctx_with(Some("abc"), &[], "manual")
        ));

        // path_filter:包含+排除、仅排除、仅包含、空 changed_files
        let inc_exc = base_hook("", "src/**/*.ts\n!src/generated/**", "all");
        assert!(hook_matches_context(
            &inc_exc,
            &ctx_with(None, &["src/a/b.ts"], "manual")
        ));
        assert!(!hook_matches_context(
            &inc_exc,
            &ctx_with(None, &["src/generated/x.ts"], "manual")
        ));
        assert!(hook_matches_context(
            &inc_exc,
            &ctx_with(None, &["src/generated/x.ts", "src/ok.ts"], "manual")
        ));
        assert!(!hook_matches_context(
            &inc_exc,
            &ctx_with(None, &["README.md"], "manual")
        ));
        assert!(!hook_matches_context(
            &inc_exc,
            &ctx_with(None, &[], "manual")
        ));

        let only_exc = base_hook("", "!docs/**\n!*.lock", "all");
        assert!(hook_matches_context(
            &only_exc,
            &ctx_with(None, &["src/main.rs"], "manual")
        ));
        assert!(!hook_matches_context(
            &only_exc,
            &ctx_with(None, &["docs/a.md", "pnpm.lock"], "manual")
        ));
        assert!(!hook_matches_context(
            &only_exc,
            &ctx_with(None, &[], "manual")
        ));

        let only_inc = base_hook("", "packages/web/**\npackage.json", "all");
        assert!(hook_matches_context(
            &only_inc,
            &ctx_with(None, &["packages/web/src/a.ts"], "manual")
        ));
        assert!(!hook_matches_context(
            &only_inc,
            &ctx_with(None, &["packages/api/a.ts"], "manual")
        ));
        // 包含逗号的 glob 不被逗号拆坏
        let comma_glob = base_hook("", "*.{ts,tsx}", "all");
        assert!(hook_matches_context(
            &comma_glob,
            &ctx_with(None, &["src/a.tsx"], "manual")
        ));
        assert!(hook_matches_context(
            &base_hook("", "", "all"),
            &ctx_with(None, &[], "manual")
        ));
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
    fn copy_export_import_and_history_lifecycle() {
        let (src_conn, src_pid, src_path) = setup_project("copy-src", r#"{"build":"vite build"}"#);
        // 共享同一内存库以跨项目复制
        let dst_dir = temp_project_dir("copy-dst");
        std::fs::write(
            Path::new(&dst_dir).join("package.json"),
            r#"{"name":"dst","scripts":{"other":"echo"}}"#,
        )
        .unwrap();
        let dst_pid = project::add(&src_conn, &dst_dir, "dst", "").unwrap().id;

        let src_custom =
            script::create_command(&src_conn, src_pid, "源命令", "pnpm lint", "", "").unwrap();
        script::create_command(&src_conn, dst_pid, "目标已有同名命令", "pnpm lint", "", "")
            .unwrap();
        let other_custom =
            script::create_command(&src_conn, src_pid, "独有命令", "pnpm test:e2e", "", "")
                .unwrap();

        let src_cc = save_hook(
            &src_conn,
            None,
            src_pid,
            &base_input("commit", "customCommand", &src_custom.id.to_string()),
            None,
        )
        .unwrap();
        let src_only = save_hook(
            &src_conn,
            None,
            src_pid,
            &base_input("commit", "customCommand", &other_custom.id.to_string()),
            None,
        )
        .unwrap();
        save_hook(
            &src_conn,
            None,
            src_pid,
            &base_input("commit", "packageScript", ".\nbuild"),
            None,
        )
        .unwrap();
        // 目标项目有 .\nbuild 不存在 -> 跳过记 skipped_labels
        save_hook(
            &src_conn,
            None,
            src_pid,
            &base_input("push", "packageScript", ".\nbuild"),
            None,
        )
        .unwrap();

        // 仅复制 commit 阶段
        let res = copy_hooks(&src_conn, src_pid, dst_pid, Some("commit"), true).unwrap();
        assert_eq!(res.added, 2);
        assert_eq!(res.skipped_labels.len(), 1);
        let dst_commit = list_stage_hooks(&src_conn, dst_pid, "commit").unwrap();
        assert_eq!(dst_commit.len(), 2);
        assert_eq!(dst_commit[0].kind, "customCommand");
        assert_eq!(dst_commit[0].target_key, {
            let target_cc: i64 = src_conn
                .query_row(
                    "SELECT id FROM custom_commands WHERE project_id = ?1 AND command = 'pnpm lint'",
                    params![dst_pid],
                    |r| r.get(0),
                )
                .unwrap();
            target_cc.to_string()
        });
        assert_eq!(dst_commit[1].kind, "inlineCommand");
        assert_eq!(dst_commit[1].target_key, "pnpm test:e2e");
        assert_eq!(dst_commit[1].label, src_only.label);
        assert!(list_stage_hooks(&src_conn, dst_pid, "push")
            .unwrap()
            .is_empty());

        // 再复制 push(含缺失 packageScript)且 replace=true 指定阶段 -> 只替换 push,不动 commit
        let res2 = copy_hooks(&src_conn, src_pid, dst_pid, Some("push"), true).unwrap();
        assert_eq!(res2.added, 0);
        assert_eq!(res2.skipped_labels, vec!["build".to_string()]);
        assert_eq!(
            list_stage_hooks(&src_conn, dst_pid, "commit")
                .unwrap()
                .len(),
            2
        );

        // 导出/导入往返:customCommand 在目标项目(源项目自身替换回环)保持映射
        let exported = export_hooks_json(&src_conn, src_pid).unwrap();
        let val: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(val["version"], 1);
        assert!(val["hooks"][0].get("targetKey").is_some());
        assert!(val["hooks"][0].get("project_id").is_none());

        // 导入回源项目:replace=true 删除 JSON 出现的 stage 后重建,往返一致
        let before_count = list_hooks(&src_conn, src_pid).unwrap().len();
        let imp = import_hooks_json(&src_conn, src_pid, &exported, true).unwrap();
        assert_eq!(imp.added, before_count as i64);
        assert_eq!(list_hooks(&src_conn, src_pid).unwrap().len(), before_count);
        // JSON 中含非法配置项时返回 HookInvalidConfig 且整体事务回滚(不残留 replace 删除)
        let missing_script_json = serde_json::json!({
            "version": 1,
            "hooks": [
                { "stage": "commit", "kind": "inlineCommand", "targetKey": "echo new" },
                { "stage": "commit", "kind": "inlineCommand", "targetKey": "" }
            ]
        })
        .to_string();
        assert!(matches!(
            import_hooks_json(&src_conn, src_pid, &missing_script_json, true),
            Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
        ));
        assert_eq!(list_hooks(&src_conn, src_pid).unwrap().len(), before_count);
        assert!(matches!(
            import_hooks_json(&src_conn, src_pid, "{invalid", false),
            Err(ref e) if e.is_code(ErrorCode::HookInvalidConfig)
        ));

        // 运行历史:queued 插入 / 排序过滤 / 删除 hook 清理 / prune 500 / 清空与项目级联
        let inline = save_hook(
            &src_conn,
            None,
            src_pid,
            &base_input("commit", "inlineCommand", "echo hi"),
            None,
        )
        .unwrap();
        let hooks = vec![inline.clone(), src_cc.clone()];
        let run_ids = insert_queued_runs(&src_conn, "batch-1", src_pid, &hooks, "manual").unwrap();
        assert_eq!(run_ids.len(), 2);
        let listed = list_hook_runs(&src_conn, src_pid, Some("commit"), 10).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, run_ids[1]); // 同秒按 id DESC
        assert!(listed.iter().all(|r| r.status == "queued"));
        assert_eq!(
            list_hook_runs(&src_conn, src_pid, None, 1).unwrap().len(),
            1
        );
        assert_eq!(
            list_hook_runs(&src_conn, src_pid, None, 0).unwrap().len(),
            1
        );
        assert_eq!(
            list_hook_runs(&src_conn, src_pid, None, 99999)
                .unwrap()
                .len(),
            2
        );

        delete_hook(&src_conn, src_cc.id).unwrap();
        assert!(list_hook_runs(&src_conn, src_pid, None, 100)
            .unwrap()
            .iter()
            .all(|r| r.hook_id != Some(src_cc.id)));
        assert!(list_hook_runs(&src_conn, src_pid, None, 100)
            .unwrap()
            .iter()
            .any(|r| r.hook_id == Some(inline.id)));

        // prune 只保留 500 条
        for i in 0..510 {
            let mut h = inline.clone();
            h.id = 50_000 + i;
            insert_queued_runs(&src_conn, &format!("b-{i}"), src_pid, &[h], "manual").unwrap();
        }
        prune_hook_runs(&src_conn, src_pid).unwrap();
        let count: i64 = src_conn
            .query_row(
                "SELECT COUNT(*) FROM project_hook_runs WHERE project_id = ?1",
                params![src_pid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 500);

        // 项目删除级联清理运行历史(FK ON DELETE CASCADE)
        src_conn
            .execute("DELETE FROM projects WHERE id = ?1", params![src_pid])
            .unwrap();
        assert_eq!(
            list_hook_runs(&src_conn, src_pid, None, 100).unwrap().len(),
            0
        );
        clear_hook_runs(&src_conn, dst_pid).unwrap();
        assert_eq!(
            list_hook_runs(&src_conn, dst_pid, None, 100).unwrap().len(),
            0
        );
        let _ = src_path;
        let _ = std::fs::remove_dir_all(&dst_dir);
    }
}
