//! Hook 执行引擎:事件触发去重合并、手动立即运行、串行等待、失败即停止与系统通知。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::background_task::{BackgroundTask, TaskOutcome};
use crate::commands::open::resolve_shell;
use crate::commands::terminal::{session_status_with_exit_code_impl, shell_name, TerminalManager};
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{HookTriggerContext, ProjectHook, TerminalSessionStatus};
use crate::path_util::clean_str;
use crate::service::{self, ServiceSpec, ServiceStatus};
use crate::time_util::{now_ms, now_ts, now_ts_nanos};

use super::{actions, store};

/// 运行记录变更事件:payload 形如 {"projectId": 1, "batchId": "..."}。
pub(crate) const HOOK_RUNS_CHANGED_EVENT: &str = "project-hook-runs://changed";
/// 单条 Hook 的固定保护超时（不再提供逐条超时或长驻策略配置）。
const HOOK_TIMEOUT_SECS: u64 = 600;

static NEXT_BATCH_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_batch_id() -> String {
    format!(
        "hook-{}-{}",
        now_ts_nanos(),
        NEXT_BATCH_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn lock_poison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct ManualJob {
    batch_id: String,
    ctx: HookTriggerContext,
    hook_ids: Vec<i64>,
    precreated_run_ids: Vec<i64>,
}

#[derive(Default)]
struct QueueState {
    running: bool,
    pending_auto: Option<HookTriggerContext>,
    manual_jobs: VecDeque<ManualJob>,
}

enum QueueItem {
    Auto(HookTriggerContext),
    Manual(ManualJob),
}

type QueueMap = HashMap<(i64, String), QueueState>;
type PreLockMap = HashMap<(i64, String), Arc<tokio::sync::Mutex<()>>>;

static QUEUES: OnceLock<Mutex<QueueMap>> = OnceLock::new();
static PRE_LOCKS: OnceLock<Mutex<PreLockMap>> = OnceLock::new();

fn queues() -> &'static Mutex<QueueMap> {
    QUEUES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn emit_runs_changed(app: &AppHandle, project_id: i64, batch_id: &str) {
    let _ = app.emit(
        HOOK_RUNS_CHANGED_EVENT,
        serde_json::json!({ "projectId": project_id, "batchId": batch_id }),
    );
}

fn stage_label(stage: &str) -> &'static str {
    match stage {
        "code_update" => "代码更新",
        "branch_switch" => "分支切换",
        "commit" => "提交",
        "push" => "推送",
        "worktree_create" => "Worktree 创建",
        "wiki_update" => "Wiki 更新",
        "report_after" => "报告生成后",
        "before_pull" => "拉取前",
        "before_push" => "推送前",
        "before_report" => "报告生成前",
        _ => "Hook",
    }
}

fn is_command_kind(kind: &str) -> bool {
    matches!(
        kind,
        "packageScript" | "customCommand" | "inlineCommand" | "dockerCompose"
    )
}

fn app_error_detail(err: &AppError) -> String {
    match err {
        AppError::Coded { code, message } => {
            if message.is_empty() {
                code.as_str().to_string()
            } else {
                format!("{}: {}", code.as_str(), message)
            }
        }
        other => other.to_string(),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 轻量清理残余控制字符与回车(PTY/日志回放兜底)。
fn clean_output_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // 跳过 CSI 序列:ESC [ 参数/中间字节 终止字节(@..=~)
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\r' {
            continue;
        }
        if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn tail_lines_and_chars(text: &str, max_lines: usize, max_chars: usize) -> String {
    let cleaned = clean_output_text(text);
    let lines: Vec<&str> = cleaned.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    let joined = lines[start..].join("\n");
    let char_vec: Vec<char> = joined.chars().collect();
    let cstart = char_vec.len().saturating_sub(max_chars);
    char_vec[cstart..].iter().collect()
}

/// 跨平台环境变量前缀包装:powershell `$env:K='..';`、cmd `set "K=V" &&`、其余 POSIX `export K='..';`。
pub(crate) fn wrap_command_with_env(
    command: &str,
    env: &[(String, String)],
    shell: Option<&str>,
) -> String {
    if env.is_empty() {
        return command.to_string();
    }
    let mut prefix = String::new();
    match shell {
        Some("powershell") => {
            for (k, v) in env {
                let escaped = v.replace('\'', "''");
                prefix.push_str(&format!("$env:{k} = '{escaped}'; "));
            }
            prefix.push_str(command);
        }
        Some("cmd") => {
            for (k, v) in env {
                let escaped = v.replace('%', "%%");
                prefix.push_str(&format!("set \"{k}={escaped}\" && "));
            }
            prefix.push_str(command);
        }
        _ => {
            for (k, v) in env {
                let escaped = v.replace('\'', "'\\''");
                prefix.push_str(&format!("export {k}='{escaped}'; "));
            }
            prefix.push_str(command);
        }
    }
    prefix
}

fn session_succeeded(status: TerminalSessionStatus, exit_code: Option<i32>) -> bool {
    matches!(status, TerminalSessionStatus::Exited) && exit_code == Some(0)
}

fn summarize_outcome(succeeded: usize, executed: usize) -> TaskOutcome {
    if executed > 0 && succeeded == executed {
        TaskOutcome::Succeeded
    } else if succeeded > 0 {
        TaskOutcome::Partial
    } else {
        TaskOutcome::Failed
    }
}

fn repo_branch_and_head(path: &str) -> (Option<String>, Option<String>) {
    let Ok(repo) = git2::Repository::discover(path) else {
        return (None, None);
    };
    let Ok(head) = repo.head() else {
        return (None, None);
    };
    let branch = head
        .shorthand()
        .ok()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "HEAD")
        .map(str::to_string);
    let sha = head.target().map(|oid| oid.to_string());
    (branch, sha)
}

/// 由仓库路径构造触发上下文(解析主项目、当前分支与 HEAD;path 可为 worktree 路径)。
/// 未登记路径返回 project_id = 0 的上下文(spawn 方应直接忽略)。
pub(crate) fn build_trigger_context(
    app: &AppHandle,
    path: &str,
    stage: &str,
    trigger_source: &str,
) -> HookTriggerContext {
    let clean_path = clean_str(path);
    let (branch, new_head) = repo_branch_and_head(&clean_path);
    let mut ctx = HookTriggerContext {
        project_id: 0,
        project_name: String::new(),
        project_path: clean_path.clone(),
        work_dir: Some(clean_path),
        branch,
        trigger_source: trigger_source.to_string(),
        stage: stage.to_string(),
        old_head: None,
        new_head,
        changed_files: Vec::new(),
        wiki_updated_pages: Vec::new(),
        report_schedule_name: None,
    };
    if let Some(db) = app.try_state::<Db>() {
        let resolved = {
            let conn = lock_poison(&db.0);
            store::resolve_project_for_path(&conn, path)
        };
        if let Some((id, name, main_path)) = resolved {
            ctx.project_id = id;
            ctx.project_name = name;
            ctx.project_path = main_path;
        }
    }
    ctx
}

/// 由 CLI Wiki 更新事件构造正常事件上下文(stage=wiki_update, trigger_source=manual):
/// 解析所属主项目并保留 worktree `work_dir`,根据桌面数据目录与 `updated_page_ids` 填充页面标题。
/// 供 spawn_stage_hooks_with_context 走事件触发队列。
pub(crate) fn build_wiki_update_context(
    conn: &Connection,
    data_dir: &Path,
    project_directory: &str,
    work_dir: Option<&str>,
    updated_page_ids: &[String],
) -> AppResult<HookTriggerContext> {
    let (project_id, project_name, project_path) =
        store::resolve_project_for_path(conn, project_directory).ok_or_else(|| {
            AppError::coded(ErrorCode::ProjectNotFound, clean_str(project_directory))
        })?;
    let work_dir_clean = work_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(clean_str)
        .unwrap_or_else(|| clean_str(project_directory));
    let (branch, new_head) = repo_branch_and_head(&work_dir_clean);
    // Wiki 目录按触发更新的仓库路径(worktree 自身路径)定位,与 ai_update_wiki 一致
    let wiki_updated_pages =
        crate::commands::ai::updated_page_titles(data_dir, &work_dir_clean, updated_page_ids);
    Ok(HookTriggerContext {
        project_id,
        project_name,
        project_path,
        work_dir: Some(work_dir_clean),
        branch,
        trigger_source: "manual".into(),
        stage: "wiki_update".into(),
        old_head: None,
        new_head,
        changed_files: Vec::new(),
        wiki_updated_pages,
        report_schedule_name: None,
    })
}

/// 合并同一队列上已挂起的自动触发上下文:保留最早 old_head、最新 new_head 与分支/目录,并集去重 changed_files。
pub(crate) fn merge_trigger_context(
    prev: HookTriggerContext,
    mut next: HookTriggerContext,
) -> HookTriggerContext {
    next.old_head = prev.old_head.or(next.old_head);
    if next.new_head.is_none() {
        next.new_head = prev.new_head;
    }
    if next.branch.is_none() {
        next.branch = prev.branch;
    }
    if next.work_dir.is_none() {
        next.work_dir = prev.work_dir;
    }
    let mut seen: HashSet<String> = next.changed_files.iter().cloned().collect();
    for file in prev.changed_files {
        if seen.insert(file.clone()) {
            next.changed_files.push(file);
        }
    }
    if next.wiki_updated_pages.is_empty() {
        next.wiki_updated_pages = prev.wiki_updated_pages;
    }
    next
}

fn ensure_worker_spawned(app: &AppHandle, key: (i64, String)) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        queue_worker(app, key).await;
    });
}

/// 按项目触发后台阶段 Hook(执行全部启用项,相同 project+stage 正在运行时合并为运行结束后补跑一次)。
pub(crate) fn spawn_stage_hooks_with_context(app: &AppHandle, ctx: HookTriggerContext) {
    if ctx.project_id <= 0
        || !store::STAGES.contains(&ctx.stage.as_str())
        || store::is_pre_stage(&ctx.stage)
    {
        return;
    }
    let key = (ctx.project_id, ctx.stage.clone());
    let should_spawn = {
        let mut map = lock_poison(queues());
        let state = map.entry(key.clone()).or_default();
        if state.running {
            state.pending_auto = Some(match state.pending_auto.take() {
                Some(prev) => merge_trigger_context(prev, ctx),
                None => ctx,
            });
            false
        } else {
            state.running = true;
            state.pending_auto = Some(ctx);
            true
        }
    };
    if should_spawn {
        ensure_worker_spawned(app, key);
    }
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
    if !store::STAGES.contains(&stage) {
        return Err(AppError::coded(ErrorCode::HookStageUnknown, stage));
    }
    let mut effective_stage = stage.to_string();
    let db = app
        .try_state::<Db>()
        .ok_or_else(|| AppError::coded(ErrorCode::ProjectNotFound, project_id.to_string()))?;

    let (project_name, project_path, hooks) = {
        let conn = lock_poison(&db.0);
        let identity: Option<(String, String)> = conn
            .query_row(
                "SELECT name, path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                params![project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((name, path)) = identity else {
            return Err(AppError::coded(
                ErrorCode::ProjectNotFound,
                project_id.to_string(),
            ));
        };
        let hooks = match hook_id {
            Some(hid) => {
                let hook = store::get_hook(&conn, hid, project_id)?.ok_or_else(|| {
                    AppError::coded(ErrorCode::HookCommandNotFound, hid.to_string())
                })?;
                // 以 Hook 自身所属阶段为准:队列键与运行记录 stage 保持一致,避免跨阶段错配。
                effective_stage = hook.stage.clone();
                vec![hook]
            }
            None => store::list_stage_hooks(&conn, project_id, stage)?
                .into_iter()
                .filter(|h| h.enabled)
                .collect(),
        };
        (name, path, hooks)
    };

    let work_dir_clean = work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(clean_str)
        .unwrap_or_else(|| project_path.clone());
    let (branch, new_head) = repo_branch_and_head(&work_dir_clean);
    let ctx = HookTriggerContext {
        project_id,
        project_name,
        project_path,
        work_dir: Some(work_dir_clean),
        branch,
        trigger_source: "manual".into(),
        stage: effective_stage.clone(),
        old_head: None,
        new_head,
        changed_files: Vec::new(),
        wiki_updated_pages: Vec::new(),
        report_schedule_name: None,
    };
    let batch_id = next_batch_id();
    if hooks.is_empty() {
        // 空批次不预插行,后台立即完成(无需入队)
        emit_runs_changed(app, project_id, &batch_id);
        return Ok(batch_id);
    }

    let hook_ids: Vec<i64> = hooks.iter().map(|h| h.id).collect();
    let precreated_run_ids = {
        let conn = lock_poison(&db.0);
        store::insert_queued_runs(&conn, &batch_id, project_id, &hooks, "manual")?
    };
    let job = ManualJob {
        batch_id: batch_id.clone(),
        ctx,
        hook_ids,
        precreated_run_ids,
    };
    let key = (project_id, effective_stage);
    let should_spawn = {
        let mut map = lock_poison(queues());
        let state = map.entry(key.clone()).or_default();
        state.manual_jobs.push_back(job);
        if !state.running {
            state.running = true;
            true
        } else {
            false
        }
    };
    emit_runs_changed(app, project_id, &batch_id);
    if should_spawn {
        ensure_worker_spawned(app, key);
    }
    Ok(batch_id)
}

fn update_hook_run_running(conn: &Connection, run_id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE project_hook_runs SET status = 'running', started_at = ?1, finished_at = NULL, duration_ms = NULL WHERE id = ?2",
        params![now_ts(), run_id],
    )?;
    Ok(())
}

fn insert_running_run(
    conn: &Connection,
    batch_id: &str,
    project_id: i64,
    hook: &ProjectHook,
    trigger_source: &str,
) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO project_hook_runs (
            batch_id, hook_id, project_id, stage, label, kind, status, trigger_source, started_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running', ?7, ?8)",
        params![
            batch_id,
            hook.id,
            project_id,
            hook.stage,
            hook.label,
            hook.kind,
            trigger_source,
            now_ts(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

struct HookOutcome {
    status: &'static str,
    exit_code: Option<i32>,
    session_id: Option<u64>,
    error_message: String,
    output_summary: String,
}

fn finish_hook_run(
    conn: &Connection,
    run_id: i64,
    start_ms: i64,
    outcome: &HookOutcome,
) -> AppResult<()> {
    let duration = now_ms().saturating_sub(start_ms).max(0);
    conn.execute(
        "UPDATE project_hook_runs SET
            status = ?1, exit_code = ?2, session_id = ?3, error_message = ?4,
            output_summary = ?5, finished_at = ?6, duration_ms = ?7
         WHERE id = ?8",
        params![
            outcome.status,
            outcome.exit_code,
            outcome.session_id.map(|v| v as i64),
            outcome.error_message,
            outcome.output_summary,
            now_ts(),
            duration,
            run_id,
        ],
    )?;
    Ok(())
}

fn mark_hook_runs_skipped(conn: &Connection, run_ids: &[i64]) {
    let now = now_ts();
    for id in run_ids {
        let _ = conn.execute(
            "UPDATE project_hook_runs SET status = 'skipped', finished_at = ?1, duration_ms = 0 WHERE id = ?2",
            params![now, id],
        );
    }
}

fn session_log_summary(
    manager: &Arc<TerminalManager>,
    id: u64,
    max_lines: usize,
    max_chars: usize,
) -> String {
    service::logs(
        &manager.0,
        id,
        Some(max_lines * 3),
        None,
        service::LOG_READ_MAX_BYTES,
    )
    .map(|l| tail_lines_and_chars(&l.content, max_lines, max_chars))
    .unwrap_or_default()
}

async fn poll_session_exit(
    manager: &Arc<TerminalManager>,
    id: u64,
) -> Option<(TerminalSessionStatus, Option<i32>)> {
    loop {
        match session_status_with_exit_code_impl(manager, id) {
            Some((status, exit_code)) if status != TerminalSessionStatus::Running => {
                return Some((status, exit_code));
            }
            None => return None,
            _ => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

fn outcome_from_exit(
    status: TerminalSessionStatus,
    exit_code: Option<i32>,
    session_id: u64,
    manager: &Arc<TerminalManager>,
) -> HookOutcome {
    let output_summary = session_log_summary(manager, session_id, 30, 3000);
    if session_succeeded(status, exit_code) {
        HookOutcome {
            status: "succeeded",
            exit_code,
            session_id: Some(session_id),
            error_message: String::new(),
            output_summary: session_log_summary(manager, session_id, 20, 2000),
        }
    } else {
        let error_message = match status {
            TerminalSessionStatus::Stopped => "会话被停止".to_string(),
            TerminalSessionStatus::SpawnFailed => "进程启动失败".to_string(),
            TerminalSessionStatus::Exited => match exit_code {
                Some(code) => format!("命令退出码非零: {code}"),
                None => "命令退出但未返回退出码".to_string(),
            },
            TerminalSessionStatus::Running => "会话异常仍处于运行状态".to_string(),
        };
        HookOutcome {
            status: "failed",
            exit_code,
            session_id: Some(session_id),
            error_message,
            output_summary,
        }
    }
}

fn base_cwd_for_hook(ctx: &HookTriggerContext) -> String {
    ctx.work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(clean_str)
        .unwrap_or_else(|| clean_str(&ctx.project_path))
}

async fn run_command_hook(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> HookOutcome {
    let base_cwd = base_cwd_for_hook(ctx);

    let args_rendered = actions::render_template(&hook.args, ctx);
    // 复用应用当前 Db 连接解析 customCommand,避免另开文件连接在自定义数据目录/测试环境下路径不一致;
    // 锁作用域限制在本表达式内,不跨 await 持锁。
    let resolved_command = if let Some(db) = app.try_state::<Db>() {
        let conn = lock_poison(&db.0);
        actions::resolve_command_action_with_conn(&conn, &base_cwd, hook, &args_rendered)
    } else {
        actions::resolve_command_action(&base_cwd, hook, &args_rendered)
    };
    let (command, cwd) = match resolved_command {
        Ok(pair) => pair,
        Err(err) => {
            return HookOutcome {
                status: "failed",
                exit_code: None,
                session_id: None,
                error_message: app_error_detail(&err),
                output_summary: String::new(),
            }
        }
    };
    if !Path::new(&cwd).is_dir() {
        return HookOutcome {
            status: "failed",
            exit_code: None,
            session_id: None,
            error_message: format!("工作目录不存在: {cwd}"),
            output_summary: String::new(),
        };
    }

    let Some(manager_state) = app.try_state::<Arc<TerminalManager>>() else {
        return HookOutcome {
            status: "failed",
            exit_code: None,
            session_id: None,
            error_message: "终端管理器不可用".into(),
            output_summary: String::new(),
        };
    };
    let manager = manager_state.inner().clone();
    let resolved_shell = resolve_shell(app);
    let shell = shell_name(resolved_shell);
    let env = actions::build_hook_env(ctx);
    let wrapped_command = wrap_command_with_env(&command, &env, shell.as_deref());

    let spec = ServiceSpec {
        project_id: ctx.project_id,
        project_path: base_cwd.clone(),
        project_name: ctx.project_name.clone(),
        name: format!("hook-{}", hook.id),
        command: wrapped_command,
        cwd: cwd.clone(),
        label: format!("hook: {}", hook.label),
        shell,
        kind: "hook".into(),
        java_home: None,
        source: "hook".into(),
        replace: true,
    };
    let ensured = match service::ensure(&manager.0, spec) {
        Ok(res) => res,
        Err(err) => {
            return HookOutcome {
                status: "failed",
                exit_code: None,
                session_id: None,
                error_message: app_error_detail(&err),
                output_summary: String::new(),
            }
        }
    };
    let session_id = ensured.session.id;
    if ensured.session.status == ServiceStatus::SpawnFailed {
        return HookOutcome {
            status: "failed",
            exit_code: ensured.session.exit_code,
            session_id: Some(session_id),
            error_message: "进程启动失败(SpawnFailed)".into(),
            output_summary: session_log_summary(&manager, session_id, 30, 3000),
        };
    }

    // 固定等待命令退出：只有退出码为 0 才算成功，才能可靠执行「失败即停止」。
    let waited = tokio::time::timeout(
        Duration::from_secs(HOOK_TIMEOUT_SECS),
        poll_session_exit(&manager, session_id),
    )
    .await;
    match waited {
        Ok(Some((status, exit_code))) => outcome_from_exit(status, exit_code, session_id, &manager),
        Ok(None) => HookOutcome {
            status: "failed",
            exit_code: None,
            session_id: Some(session_id),
            error_message: "会话不存在或已被移除".into(),
            output_summary: session_log_summary(&manager, session_id, 30, 3000),
        },
        Err(_) => {
            let _ = service::stop(&manager.0, session_id);
            HookOutcome {
                status: "timeout",
                exit_code: None,
                session_id: Some(session_id),
                error_message: format!("执行超时(超过 {HOOK_TIMEOUT_SECS} 秒)"),
                output_summary: session_log_summary(&manager, session_id, 30, 3000),
            }
        }
    }
}

async fn execute_one_hook(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> HookOutcome {
    if is_command_kind(&hook.kind) {
        return run_command_hook(app, hook, ctx).await;
    }
    let fut = actions::execute_non_command_action(app, hook, ctx);
    let result = match tokio::time::timeout(Duration::from_secs(HOOK_TIMEOUT_SECS), fut).await {
        Ok(res) => res,
        Err(_) => {
            return HookOutcome {
                status: "timeout",
                exit_code: None,
                session_id: None,
                error_message: format!("执行超时(超过 {HOOK_TIMEOUT_SECS} 秒)"),
                output_summary: String::new(),
            };
        }
    };
    match result {
        Ok(summary) => HookOutcome {
            status: "succeeded",
            exit_code: None,
            session_id: None,
            error_message: String::new(),
            output_summary: truncate_chars(&clean_output_text(&summary), 2000),
        },
        Err(err) => {
            let detail = app_error_detail(&err);
            HookOutcome {
                status: "failed",
                exit_code: None,
                session_id: None,
                error_message: truncate_chars(&detail, 1000),
                output_summary: String::new(),
            }
        }
    }
}

#[derive(Default)]
struct BatchSummary {
    executed: usize,
    succeeded: usize,
    failed: usize,
    failures: Vec<String>,
}

async fn execute_batch(
    app: &AppHandle,
    batch_id: &str,
    ctx: &HookTriggerContext,
    hooks: Vec<ProjectHook>,
    precreated_ids: Vec<Option<i64>>,
) -> BatchSummary {
    let pairs: Vec<(ProjectHook, Option<i64>)> = hooks
        .into_iter()
        .enumerate()
        .map(|(idx, hook)| (hook, precreated_ids.get(idx).copied().flatten()))
        .collect();
    if pairs.is_empty() {
        return BatchSummary::default();
    }

    let total = pairs.len();
    let project_name = if ctx.project_name.is_empty() {
        ctx.project_id.to_string()
    } else {
        ctx.project_name.clone()
    };
    let mut task = BackgroundTask::new_for_project(
        app,
        "hook",
        format!("{} · {}", project_name, stage_label(&ctx.stage)),
        total,
        ctx.project_id,
    );

    let mut summary = BatchSummary::default();
    let mut completed = 0usize;
    for (idx, (hook, pre_id)) in pairs.iter().enumerate() {
        let start_ms = now_ms();
        let run_id: Option<i64> = if let Some(db) = app.try_state::<Db>() {
            let conn = lock_poison(&db.0);
            match pre_id {
                Some(rid) => {
                    if let Err(err) = update_hook_run_running(&conn, *rid) {
                        eprintln!("[hook] 更新运行记录 running 失败(run={}): {err}", rid);
                    }
                    Some(*rid)
                }
                None => match insert_running_run(
                    &conn,
                    batch_id,
                    ctx.project_id,
                    hook,
                    &ctx.trigger_source,
                ) {
                    Ok(rid) => Some(rid),
                    Err(err) => {
                        eprintln!("[hook] 插入运行记录失败(hook={}): {err}", hook.id);
                        None
                    }
                },
            }
        } else {
            None
        };
        emit_runs_changed(app, ctx.project_id, batch_id);

        let outcome = execute_one_hook(app, hook, ctx).await;
        let is_ok = outcome.status == "succeeded";
        summary.executed += 1;
        if is_ok {
            summary.succeeded += 1;
        } else {
            summary.failed += 1;
            let reason = if let Some(code) = outcome.exit_code {
                format!("{}(退出码 {code})", outcome.error_message)
            } else if outcome.error_message.is_empty() {
                outcome.status.to_string()
            } else {
                outcome.error_message.clone()
            };
            summary.failures.push(format!("{}: {}", hook.label, reason));
        }

        if let (Some(db), Some(rid)) = (app.try_state::<Db>(), run_id) {
            let conn = lock_poison(&db.0);
            if let Err(err) = finish_hook_run(&conn, rid, start_ms, &outcome) {
                eprintln!("[hook] 写入运行结果失败(run={rid}): {err}");
            }
        }
        completed += 1;
        task.set_completed(completed);
        emit_runs_changed(app, ctx.project_id, batch_id);

        if !is_ok {
            send_system_failure_notification(app, hook, ctx, &outcome);
            // 固定失败即停止：剩余未执行项若有预创建记录则标记 skipped。
            let remaining_run_ids: Vec<i64> = pairs[idx + 1..]
                .iter()
                .filter_map(|(_, rid)| *rid)
                .collect();
            if !remaining_run_ids.is_empty() {
                if let Some(db) = app.try_state::<Db>() {
                    let conn = lock_poison(&db.0);
                    mark_hook_runs_skipped(&conn, &remaining_run_ids);
                }
            }
            completed = total;
            task.set_completed(completed);
            emit_runs_changed(app, ctx.project_id, batch_id);
            break;
        }
    }

    task.finish(summarize_outcome(summary.succeeded, summary.executed), None);
    summary
}

fn hook_failure_notification_text(
    language: &str,
    project_name: &str,
    hook_label: &str,
    stage_label: &str,
    exit_code: Option<i32>,
    detail: &str,
) -> (String, String) {
    let en = language.starts_with("en");
    let exit_label = exit_code.map_or_else(|| "-".to_string(), |code| code.to_string());
    let clean = clean_output_text(detail);
    let short_detail = clean.trim();
    let short_detail: String = short_detail.chars().take(500).collect();
    if en {
        (
            format!("⚠️ {project_name} Hook failed"),
            format!(
                "Hook: {hook_label}\nStage: {stage_label} · Exit code: {exit_label}\n{}",
                if short_detail.is_empty() {
                    "Execution failed"
                } else {
                    &short_detail
                }
            ),
        )
    } else {
        (
            format!("⚠️ {project_name} Hook 执行失败"),
            format!(
                "Hook：{hook_label}\n阶段：{stage_label} · 退出码：{exit_label}\n{}",
                if short_detail.is_empty() {
                    "执行失败"
                } else {
                    &short_detail
                }
            ),
        )
    }
}

fn send_system_failure_notification(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
    outcome: &HookOutcome,
) {
    let data_dir = crate::workday::data_dir(app);
    let language = crate::scheduler::load_language(&data_dir);
    let detail = if outcome.output_summary.is_empty() {
        outcome.error_message.clone()
    } else if outcome.error_message.is_empty() {
        outcome.output_summary.clone()
    } else {
        format!("{}\n{}", outcome.error_message, outcome.output_summary)
    };
    let (title, body) = hook_failure_notification_text(
        &language,
        &ctx.project_name,
        &hook.label,
        if language.starts_with("en") {
            &ctx.stage
        } else {
            stage_label(&ctx.stage)
        },
        outcome.exit_code,
        &detail,
    );
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        eprintln!("[hook] 发送系统失败通知失败: {error}");
    }
}

fn pre_stage_lock(project_id: i64, stage: &str) -> Arc<tokio::sync::Mutex<()>> {
    let map = PRE_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = lock_poison(map);
    guard
        .entry((project_id, stage.to_string()))
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// 同步等待前置拦截型阶段执行完毕。无启用 Hook 直接 Ok(())。
/// 任一启用 Hook 失败即停止剩余项并返回 ErrorCode::HookStageBlocked(message 含失败项与原因)。
#[allow(dead_code)] // 由触发方集成调用
pub(crate) async fn run_pre_stage_hooks(
    app: &AppHandle,
    ctx: &HookTriggerContext,
) -> AppResult<()> {
    if ctx.project_id <= 0 || !store::STAGES.contains(&ctx.stage.as_str()) {
        return Ok(());
    }
    let matching_enabled = |app: &AppHandle| -> Vec<ProjectHook> {
        let Some(db) = app.try_state::<Db>() else {
            return Vec::new();
        };
        let conn = lock_poison(&db.0);
        store::list_stage_hooks(&conn, ctx.project_id, &ctx.stage)
            .unwrap_or_default()
            .into_iter()
            .filter(|h| h.enabled)
            .collect()
    };

    if matching_enabled(app).is_empty() {
        return Ok(());
    }
    let lock = pre_stage_lock(ctx.project_id, &ctx.stage);
    let _guard = lock.lock().await;
    let hooks = matching_enabled(app);
    if hooks.is_empty() {
        return Ok(());
    }
    let batch_id = next_batch_id();
    let summary = execute_batch(app, &batch_id, ctx, hooks, Vec::new()).await;
    if let Some(db) = app.try_state::<Db>() {
        let conn = lock_poison(&db.0);
        let _ = store::prune_hook_runs(&conn, ctx.project_id);
    }
    if summary.failed > 0 {
        let detail = summary.failures.join("; ");
        let detail = truncate_chars(&detail, 500);
        return Err(AppError::coded(ErrorCode::HookStageBlocked, detail));
    }
    Ok(())
}

async fn run_queue_item(app: &AppHandle, item: QueueItem) {
    let (project_id, stage) = match &item {
        QueueItem::Auto(ctx) => (ctx.project_id, ctx.stage.clone()),
        QueueItem::Manual(job) => (job.ctx.project_id, job.ctx.stage.clone()),
    };
    // 与前置同步路径共用同一把阶段锁,保证同一 (project, stage) 的 PTY 会话不被手动队列与真实事件并发重启。
    let lock = pre_stage_lock(project_id, &stage);
    let _stage_guard = lock.lock().await;
    match item {
        QueueItem::Auto(ctx) => {
            let hooks = app
                .try_state::<Db>()
                .map(|db| {
                    let conn = lock_poison(&db.0);
                    store::list_stage_hooks(&conn, ctx.project_id, &ctx.stage)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|h| h.enabled)
                        .collect()
                })
                .unwrap_or_default();
            let batch_id = next_batch_id();
            execute_batch(app, &batch_id, &ctx, hooks, Vec::new()).await;
        }
        QueueItem::Manual(job) => {
            let all_hooks = app
                .try_state::<Db>()
                .map(|db| {
                    let conn = lock_poison(&db.0);
                    store::list_hooks(&conn, project_id).unwrap_or_default()
                })
                .unwrap_or_default();
            let mut hooks = Vec::new();
            let mut pre_ids: Vec<Option<i64>> = Vec::new();
            let mut deleted_runs: Vec<i64> = Vec::new();
            for (idx, hid) in job.hook_ids.iter().enumerate() {
                let pre = job.precreated_run_ids.get(idx).copied();
                if let Some(hook) = all_hooks.iter().find(|h| h.id == *hid) {
                    hooks.push(hook.clone());
                    pre_ids.push(pre);
                } else if let Some(rid) = pre {
                    deleted_runs.push(rid);
                }
            }
            if !deleted_runs.is_empty() {
                if let Some(db) = app.try_state::<Db>() {
                    let conn = lock_poison(&db.0);
                    mark_hook_runs_skipped(&conn, &deleted_runs);
                }
            }
            execute_batch(app, &job.batch_id, &job.ctx, hooks, pre_ids).await;
        }
    }
    if let Some(db) = app.try_state::<Db>() {
        let conn = lock_poison(&db.0);
        if let Err(err) = store::prune_hook_runs(&conn, project_id) {
            eprintln!("[hook] 清理历史运行记录失败(project={project_id}): {err}");
        }
    }
}

async fn queue_worker(app: AppHandle, key: (i64, String)) {
    loop {
        let next = {
            let mut map = lock_poison(queues());
            let state = map.entry(key.clone()).or_default();
            if let Some(job) = state.manual_jobs.pop_front() {
                Some(QueueItem::Manual(job))
            } else if let Some(ctx) = state.pending_auto.take() {
                Some(QueueItem::Auto(ctx))
            } else {
                state.running = false;
                None
            }
        };
        match next {
            Some(item) => run_queue_item(&app, item).await,
            None => break,
        }
    }
}

// ── 无头执行核心(CLI / headless 报告调度共用,不依赖 AppHandle 或桌面终端) ──

#[derive(Debug, Clone, Default)]
pub(crate) struct HeadlessBatchOutcome {
    pub(crate) batch_id: String,
    pub(crate) stage: String,
    pub(crate) succeeded: usize,
    pub(crate) failed: usize,
    pub(crate) skipped: usize,
    pub(crate) failures: Vec<String>,
}

async fn execute_one_hook_headless(
    db: &Db,
    data_dir: &Path,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> HookOutcome {
    if is_command_kind(&hook.kind) {
        let base_cwd = base_cwd_for_hook(ctx);
        let args_rendered = actions::render_template(&hook.args, ctx);
        let resolved = {
            let conn = lock_poison(&db.0);
            actions::resolve_command_action_with_conn(&conn, &base_cwd, hook, &args_rendered)
        };
        let (command, cwd) = match resolved {
            Ok(pair) => pair,
            Err(err) => {
                return HookOutcome {
                    status: "failed",
                    exit_code: None,
                    session_id: None,
                    error_message: app_error_detail(&err),
                    output_summary: String::new(),
                };
            }
        };
        if !Path::new(&cwd).is_dir() {
            return HookOutcome {
                status: "failed",
                exit_code: None,
                session_id: None,
                error_message: format!("工作目录不存在: {cwd}"),
                output_summary: String::new(),
            };
        }
        #[cfg(windows)]
        let mut cmd = {
            let mut cmd = tokio::process::Command::new("cmd");
            cmd.args(["/C", &command]);
            cmd
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut cmd = tokio::process::Command::new("sh");
            cmd.args(["-c", &command]);
            cmd
        };
        cmd.current_dir(&cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .envs(actions::build_hook_env(ctx));
        match tokio::time::timeout(Duration::from_secs(HOOK_TIMEOUT_SECS), cmd.output()).await {
            Ok(Ok(output)) => {
                let code = output.status.code();
                let mut text = String::from_utf8_lossy(&output.stdout).to_string();
                if !output.stderr.is_empty() {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(&String::from_utf8_lossy(&output.stderr));
                }
                let summary = tail_lines_and_chars(&text, 30, 3000);
                if output.status.success() {
                    HookOutcome {
                        status: "succeeded",
                        exit_code: code,
                        session_id: None,
                        error_message: String::new(),
                        output_summary: summary,
                    }
                } else {
                    HookOutcome {
                        status: "failed",
                        exit_code: code,
                        session_id: None,
                        error_message: match code {
                            Some(code) => format!("命令退出码非零: {code}"),
                            None => "命令被信号终止或未返回退出码".to_string(),
                        },
                        output_summary: summary,
                    }
                }
            }
            Ok(Err(err)) => HookOutcome {
                status: "failed",
                exit_code: None,
                session_id: None,
                error_message: format!("进程启动失败: {err}"),
                output_summary: String::new(),
            },
            Err(_) => HookOutcome {
                status: "timeout",
                exit_code: None,
                session_id: None,
                error_message: format!("执行超时(超过 {HOOK_TIMEOUT_SECS} 秒)"),
                output_summary: String::new(),
            },
        }
    } else {
        let fut = actions::execute_non_command_action_headless(db, data_dir, hook, ctx);
        match tokio::time::timeout(Duration::from_secs(HOOK_TIMEOUT_SECS), fut).await {
            Ok(Ok(summary)) => HookOutcome {
                status: "succeeded",
                exit_code: None,
                session_id: None,
                error_message: String::new(),
                output_summary: truncate_chars(&clean_output_text(&summary), 2000),
            },
            Ok(Err(err)) => {
                let detail = app_error_detail(&err);
                HookOutcome {
                    status: "failed",
                    exit_code: None,
                    session_id: None,
                    error_message: truncate_chars(&detail, 1000),
                    output_summary: String::new(),
                }
            }
            Err(_) => HookOutcome {
                status: "timeout",
                exit_code: None,
                session_id: None,
                error_message: format!("执行超时(超过 {HOOK_TIMEOUT_SECS} 秒)"),
                output_summary: String::new(),
            },
        }
    }
}

fn load_enabled_hooks_for_ctx(db: &Db, ctx: &HookTriggerContext) -> Vec<ProjectHook> {
    let conn = lock_poison(&db.0);
    store::list_stage_hooks(&conn, ctx.project_id, &ctx.stage)
        .unwrap_or_default()
        .into_iter()
        .filter(|h| h.enabled)
        .collect()
}

async fn execute_headless_selection(
    db: &Db,
    data_dir: &Path,
    ctx: &HookTriggerContext,
    hooks: Vec<ProjectHook>,
) -> AppResult<HeadlessBatchOutcome> {
    let lock = pre_stage_lock(ctx.project_id, &ctx.stage);
    let _stage_guard = lock.lock().await;
    let batch_id = next_batch_id();
    let mut outcome = HeadlessBatchOutcome {
        batch_id: batch_id.clone(),
        stage: ctx.stage.clone(),
        ..HeadlessBatchOutcome::default()
    };
    if hooks.is_empty() {
        return Ok(outcome);
    }

    let precreated = {
        let conn = lock_poison(&db.0);
        store::insert_queued_runs(
            &conn,
            &batch_id,
            ctx.project_id,
            &hooks,
            &ctx.trigger_source,
        )?
    };
    for (idx, hook) in hooks.iter().enumerate() {
        let start_ms = now_ms();
        let run_id = precreated[idx];
        {
            let conn = lock_poison(&db.0);
            update_hook_run_running(&conn, run_id)?;
        }
        let result = execute_one_hook_headless(db, data_dir, hook, ctx).await;
        let ok = result.status == "succeeded";
        {
            let conn = lock_poison(&db.0);
            finish_hook_run(&conn, run_id, start_ms, &result)?;
        }
        if ok {
            outcome.succeeded += 1;
        } else {
            outcome.failed += 1;
            let reason = if let Some(code) = result.exit_code {
                format!("{}(退出码 {code})", result.error_message)
            } else if result.error_message.is_empty() {
                result.status.to_string()
            } else {
                result.error_message.clone()
            };
            outcome.failures.push(format!("{}: {}", hook.label, reason));
        }
        if !ok {
            let remaining: Vec<i64> = precreated[idx + 1..].to_vec();
            {
                let conn = lock_poison(&db.0);
                mark_hook_runs_skipped(&conn, &remaining);
            }
            outcome.skipped = remaining.len();
            break;
        }
    }
    if let Ok(conn) = db.0.lock() {
        let _ = store::prune_hook_runs(&conn, ctx.project_id);
    }
    Ok(outcome)
}

/// 手动无头触发:--hook-id 指定单条时忽略 enabled 并以 Hook 自身 stage 为准;
/// 否则执行指定 stage 的全部 enabled Hook。全程不启动桌面进程或 PTY 会话。
pub(crate) async fn run_manual_hooks_headless(
    db: &Db,
    data_dir: &Path,
    project_id: i64,
    stage: &str,
    hook_id: Option<i64>,
    work_dir: Option<String>,
) -> AppResult<HeadlessBatchOutcome> {
    let (project_name, project_path, effective_stage, hooks) = {
        let conn = lock_poison(&db.0);
        let (name, path): (String, String) = conn.query_row(
            "SELECT name, path FROM projects WHERE id = ?1 AND archived_at IS NULL",
            params![project_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if let Some(hid) = hook_id {
            let hook = store::get_hook(&conn, hid, project_id)?
                .ok_or_else(|| AppError::coded(ErrorCode::HookCommandNotFound, hid.to_string()))?;
            let effective = hook.stage.clone();
            (name, path, effective, vec![hook])
        } else {
            if !store::STAGES.contains(&stage) {
                return Err(AppError::coded(ErrorCode::HookStageUnknown, stage));
            }
            let hooks: Vec<ProjectHook> = store::list_stage_hooks(&conn, project_id, stage)?
                .into_iter()
                .filter(|h| h.enabled)
                .collect();
            (name, path, stage.to_string(), hooks)
        }
    };
    let work_dir_clean = work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(clean_str)
        .unwrap_or_else(|| clean_str(&project_path));
    let (branch, new_head) = repo_branch_and_head(&work_dir_clean);
    let ctx = HookTriggerContext {
        project_id,
        project_name,
        project_path,
        work_dir: Some(work_dir_clean),
        branch,
        trigger_source: "manual".to_string(),
        stage: effective_stage,
        old_head: None,
        new_head,
        changed_files: Vec::new(),
        wiki_updated_pages: Vec::new(),
        report_schedule_name: None,
    };
    execute_headless_selection(db, data_dir, &ctx, hooks).await
}

/// 前置拦截阶段的无头实现:与 GUI run_pre_stage_hooks 同为串行、失败即停、失败返回 HookStageBlocked。
pub(crate) async fn run_pre_stage_hooks_headless(
    db: &Db,
    data_dir: &Path,
    ctx: &HookTriggerContext,
) -> AppResult<()> {
    if ctx.project_id <= 0 || !store::STAGES.contains(&ctx.stage.as_str()) {
        return Ok(());
    }
    let hooks = load_enabled_hooks_for_ctx(db, ctx);
    if hooks.is_empty() {
        return Ok(());
    }
    let outcome = execute_headless_selection(db, data_dir, ctx, hooks).await?;
    if outcome.failed > 0 {
        let detail = truncate_chars(&outcome.failures.join("; "), 500);
        return Err(AppError::coded(ErrorCode::HookStageBlocked, detail));
    }
    Ok(())
}

/// 事后阶段(如 report_after)的无头实现:等待启用 Hook 全部执行完,返回批次统计。
pub(crate) async fn run_stage_hooks_headless(
    db: &Db,
    data_dir: &Path,
    ctx: &HookTriggerContext,
) -> AppResult<HeadlessBatchOutcome> {
    let hooks = load_enabled_hooks_for_ctx(db, ctx);
    execute_headless_selection(db, data_dir, ctx, hooks).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_and_stage_label_helpers() {
        assert!(session_succeeded(TerminalSessionStatus::Exited, Some(0)));
        assert!(!session_succeeded(TerminalSessionStatus::Exited, Some(1)));
        assert!(!session_succeeded(TerminalSessionStatus::Exited, None));
        assert!(!session_succeeded(TerminalSessionStatus::Stopped, Some(0)));
        assert!(!session_succeeded(TerminalSessionStatus::SpawnFailed, None));
        assert_eq!(summarize_outcome(3, 3), TaskOutcome::Succeeded);
        assert_eq!(summarize_outcome(2, 3), TaskOutcome::Partial);
        assert_eq!(summarize_outcome(0, 3), TaskOutcome::Failed);
        assert_eq!(summarize_outcome(0, 0), TaskOutcome::Failed);
        for stage in store::STAGES {
            assert_ne!(stage_label(stage), "Hook", "stage {stage} label missing");
        }
        assert_eq!(stage_label("code_update"), "代码更新");
        assert_eq!(stage_label("before_pull"), "拉取前");
    }

    #[test]
    fn wraps_env_by_shell_with_escaping() {
        let env = vec![
            ("REPOMEOW_HOOK_STAGE".to_string(), "commit".to_string()),
            (
                "REPOMEOW_CHANGED_FILES".to_string(),
                "a'b\nc.md".to_string(),
            ),
        ];
        let ps = wrap_command_with_env("pnpm lint", &env, Some("powershell"));
        assert_eq!(
            ps,
            "$env:REPOMEOW_HOOK_STAGE = 'commit'; $env:REPOMEOW_CHANGED_FILES = 'a''b\nc.md'; pnpm lint"
        );
        let cmd = wrap_command_with_env("pnpm lint", &[("K".into(), "100%".into())], Some("cmd"));
        assert_eq!(cmd, "set \"K=100%%\" && pnpm lint");
        let posix = wrap_command_with_env("pnpm lint", &env, None);
        assert_eq!(
            posix,
            "export REPOMEOW_HOOK_STAGE='commit'; export REPOMEOW_CHANGED_FILES='a'\\''b\nc.md'; pnpm lint"
        );
        assert_eq!(wrap_command_with_env("ls", &[], None), "ls");
    }

    #[test]
    fn cleans_and_tails_output_safely() {
        let raw = "line1\r\n\u{1b}[31mred\u{1b}[0m\n\n中文测试";
        assert_eq!(clean_output_text(raw), "line1\nred\n\n中文测试");
        let many: String = (0..50).map(|i| format!("行{i}\n")).collect();
        let tail = tail_lines_and_chars(&many, 5, 200);
        assert_eq!(tail, "行45\n行46\n行47\n行48\n行49");
        let char_tail = tail_lines_and_chars("甲乙丙丁戊己庚辛", 10, 3);
        assert_eq!(char_tail, "己庚辛");
        let long_line = "x".repeat(5000);
        assert_eq!(
            tail_lines_and_chars(&long_line, 20, 100).chars().count(),
            100
        );
    }

    #[test]
    fn merges_auto_contexts_preserving_earliest_old_head() {
        let prev = HookTriggerContext {
            old_head: Some("old1".into()),
            new_head: Some("mid".into()),
            changed_files: vec!["a".into(), "b".into()],
            branch: Some("main".into()),
            ..HookTriggerContext::default()
        };
        let next = HookTriggerContext {
            old_head: Some("old2".into()),
            new_head: Some("new2".into()),
            changed_files: vec!["b".into(), "c".into()],
            ..HookTriggerContext::default()
        };
        let merged = merge_trigger_context(prev, next);
        assert_eq!(merged.old_head.as_deref(), Some("old1"));
        assert_eq!(merged.new_head.as_deref(), Some("new2"));
        assert_eq!(merged.branch.as_deref(), Some("main"));
        assert_eq!(merged.changed_files, vec!["b", "c", "a"]);

        // 首个触发没有 old_head 时取后一次的
        let prev_none = HookTriggerContext::default();
        let next_h = HookTriggerContext {
            old_head: Some("old3".into()),
            ..HookTriggerContext::default()
        };
        assert_eq!(
            merge_trigger_context(prev_none, next_h).old_head.as_deref(),
            Some("old3")
        );
    }

    #[test]
    fn wiki_update_event_context_preserves_worktree_and_context() {
        use crate::commands::project;

        let root = std::env::temp_dir().join(format!(
            "repomeow-wiki-hook-ctx-{}-{}",
            std::process::id(),
            now_ts_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let root = std::path::PathBuf::from(crate::path_util::canonical_clean(&root));
        let main_dir = root.join("main").to_string_lossy().to_string();
        let data_dir = root.join("data");
        std::fs::create_dir_all(&main_dir).unwrap();
        {
            let repo = git2::Repository::init(&main_dir).unwrap();
            std::fs::write(Path::new(&main_dir).join("README.md"), "hello").unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new("README.md")).unwrap();
            index.write().unwrap();
            let tree_oid = index.write_tree().unwrap();
            let tree = repo.find_tree(tree_oid).unwrap();
            let sig = git2::Signature::now("test", "test@example.com").unwrap();
            repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
                .unwrap();
        }

        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        let proj = project::add(&conn, &clean_str(&main_dir), "主项目", "").unwrap();

        let wt_path = root.join("wt-linked").to_string_lossy().to_string();
        let status = std::process::Command::new("git")
            .args([
                "-C", &proj.path, "worktree", "add", &wt_path, "-b", "wt-test",
            ])
            .output()
            .expect("run git worktree add");
        assert!(status.status.success(), "{:?}", status.stderr);
        let wt_clean = clean_str(&wt_path);

        // 为 worktree 写一份已完成的 Wiki meta,验证按 work_dir 目录读取标题
        let wiki_dir = crate::commands::wiki::wiki_dir_at(&data_dir, &wt_clean);
        std::fs::create_dir_all(&wiki_dir).unwrap();
        let meta = crate::commands::wiki::WikiMeta {
            version: 1,
            project_path: wt_clean.clone(),
            status: "completed".into(),
            outline: vec![
                crate::commands::wiki::WikiOutlinePage {
                    id: "p1".into(),
                    file: "01-overview.md".into(),
                    title: "概览".into(),
                    description: String::new(),
                    section: None,
                    importance: String::new(),
                    relevant_files: Vec::new(),
                    related_pages: Vec::new(),
                },
                crate::commands::wiki::WikiOutlinePage {
                    id: "p2".into(),
                    file: "02-arch.md".into(),
                    title: "架构设计".into(),
                    description: String::new(),
                    section: None,
                    importance: String::new(),
                    relevant_files: Vec::new(),
                    related_pages: Vec::new(),
                },
            ],
            ..Default::default()
        };
        std::fs::write(
            wiki_dir.join("meta.json"),
            serde_json::to_vec_pretty(&meta).unwrap(),
        )
        .unwrap();

        let ids = vec!["p2".to_string(), "p1".to_string(), "missing".to_string()];
        let ctx =
            build_wiki_update_context(&conn, &data_dir, &wt_clean, Some(&wt_clean), &ids).unwrap();
        assert_eq!(ctx.project_id, proj.id);
        assert_eq!(ctx.project_name, "主项目");
        assert_eq!(ctx.project_path, clean_str(&proj.path));
        assert_eq!(ctx.work_dir.as_deref(), Some(wt_clean.as_str()));
        assert_eq!(ctx.branch.as_deref(), Some("wt-test"));
        assert_eq!(ctx.stage, "wiki_update");
        assert_eq!(ctx.trigger_source, "manual");
        assert_eq!(ctx.wiki_updated_pages, vec!["架构设计", "概览", "missing"]);
        assert!(ctx.changed_files.is_empty());

        // work_dir 缺省/空白时回退到触发更新的项目路径
        let fallback =
            build_wiki_update_context(&conn, &data_dir, &wt_clean, Some("  "), &ids).unwrap();
        assert_eq!(fallback.work_dir.as_deref(), Some(wt_clean.as_str()));

        // 未登记路径返回 project_not_found
        let other_dir = root.join("unregistered");
        std::fs::create_dir_all(&other_dir).unwrap();
        let err =
            build_wiki_update_context(&conn, &data_dir, &other_dir.to_string_lossy(), None, &ids)
                .unwrap_err();
        assert_eq!(err.code(), "project_not_found");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn base_cwd_prefers_trigger_work_dir_and_falls_back_to_project() {
        let ctx = HookTriggerContext {
            project_path: "/repo/main".into(),
            work_dir: Some("/repo/worktrees/feat/".into()),
            ..HookTriggerContext::default()
        };
        assert_eq!(base_cwd_for_hook(&ctx), clean_str("/repo/worktrees/feat"));
        let no_wt = HookTriggerContext {
            work_dir: Some("  ".into()),
            ..ctx
        };
        assert_eq!(base_cwd_for_hook(&no_wt), clean_str("/repo/main"));
    }

    #[test]
    fn system_failure_notification_contains_hook_exit_and_tail_detail() {
        let (zh_title, zh_body) = hook_failure_notification_text(
            "zh-CN",
            "RepoMeow",
            "lint",
            "推送前",
            Some(2),
            "error: lint failed",
        );
        assert!(zh_title.contains("RepoMeow"));
        assert!(zh_body.contains("lint"));
        assert!(zh_body.contains("退出码：2"));
        assert!(zh_body.contains("lint failed"));
        let (en_title, en_body) =
            hook_failure_notification_text("en-US", "RepoMeow", "build", "commit", None, "boom");
        assert_eq!(en_title, "⚠️ RepoMeow Hook failed");
        assert!(en_body.contains("Exit code: -"));
    }

    #[cfg(unix)]
    #[test]
    fn cross_module_command_env_and_template_run_in_real_shell() {
        use crate::commands::hook::actions;
        use crate::commands::script;
        use crate::models::ProjectHookInput;

        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "repomeow-hook-e2e-{}-{}",
            std::process::id(),
            now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = clean_str(&dir.to_string_lossy());
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"demo","scripts":{"greet":"printf 'script-ran'"}}"#,
        )
        .unwrap();
        let project = crate::commands::project::add(&conn, &dir_str, "demo", "").unwrap();
        let custom =
            script::create_command(&conn, project.id, "echo-custom", "echo custom-out", "", "")
                .unwrap();

        // 1. 自定义命令 + 模板参数 + shell 环境变量前缀在真实 sh 下执行
        let input = ProjectHookInput {
            stage: "code_update".into(),
            kind: "customCommand".into(),
            target_key: custom.id.to_string(),
            label: String::new(),
            args: "--stage {{STAGE}} --branch {{BRANCH}}".into(),
            ..ProjectHookInput::default()
        };
        let saved = store::create_hook(&conn, project.id, &input, None).unwrap();
        assert_eq!(saved.label, "echo-custom");
        // args 拼接后为 `echo custom-out --stage code_update --branch feature/hook-test`
        let ctx = HookTriggerContext {
            project_id: project.id,
            project_name: project.name.clone(),
            project_path: dir_str.clone(),
            work_dir: Some(dir_str.clone()),
            branch: Some("feature/hook-test".into()),
            trigger_source: "manual".into(),
            stage: "code_update".into(),
            ..HookTriggerContext::default()
        };
        let args_rendered = actions::render_template(&saved.args, &ctx);
        let (cmd, cwd) =
            actions::resolve_command_action_with_conn(&conn, &dir_str, &saved, &args_rendered)
                .unwrap();
        let wrapped = wrap_command_with_env(&cmd, &actions::build_hook_env(&ctx), None);
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&wrapped)
            .current_dir(&cwd)
            .output()
            .unwrap();
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("custom-out"), "stdout: {stdout}");
        assert!(stdout.contains("--stage code_update"), "stdout: {stdout}");
        assert!(
            stdout.contains("--branch feature/hook-test"),
            "stdout: {stdout}"
        );

        // 2. packageScript 解析命令可在真实 sh 中运行
        let pkg_input = ProjectHookInput {
            stage: "wiki_update".into(),
            kind: "packageScript".into(),
            target_key: ".\ngreet".into(),
            ..ProjectHookInput::default()
        };
        let pkg_hook = store::create_hook(&conn, project.id, &pkg_input, None).unwrap();
        let (pkg_cmd, pkg_cwd) =
            actions::resolve_command_action_with_conn(&conn, &dir_str, &pkg_hook, "").unwrap();
        let pkg_out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&pkg_cmd)
            .current_dir(&pkg_cwd)
            .output()
            .unwrap();
        assert!(pkg_out.status.success());
        assert!(String::from_utf8_lossy(&pkg_out.stdout).contains("script-ran"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
