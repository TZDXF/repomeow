//! CLI `hook` 分组:项目阶段 Hook 查询、配置管理与手动触发执行。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::Subcommand;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::commands::hook::store;
use crate::models::{ProjectHook, ProjectHookInput, ProjectHookRun};
use crate::path_util::clean_str;
use crate::terminal_ipc::TerminalIpcRequest;

use super::terminal_tool::execute_via_desktop;
use super::util::{data_root_or_default, open_db, ToolFailure};

const DEFAULT_RUN_TIMEOUT_SECS: i64 = 900;
const MAX_RUNS_LIMIT: i64 = 500;
const POLL_INTERVAL: Duration = Duration::from_millis(500);

// Save 子命令字段较多导致变体尺寸差较大;枚举仅 CLI 启动时构造一次,无需装箱破坏 clap 扁平参数展开。
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub(super) enum HookCommands {
    /// 列出支持的 Hook 阶段与动作类型
    Stages,
    /// 列出项目 Hook 配置(纯数据库读取)
    List {
        /// 项目目录(与 --project-id 二选一;支持 worktree 路径)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// 仅列出指定阶段的 Hook
        #[arg(long)]
        stage: Option<String>,
    },
    /// 查询 Hook 运行历史(纯数据库读取)
    Runs {
        /// 项目目录(与 --project-id 二选一)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// 仅列出指定阶段的运行记录
        #[arg(long)]
        stage: Option<String>,
        /// 返回条数上限(1-500,默认 50)
        #[arg(long, default_value_t = 50)]
        limit: i64,
        /// 仅列出指定批次 batch_id 的运行记录
        #[arg(long)]
        batch_id: Option<String>,
    },
    /// 创建或更新 Hook 配置(传 --id 更新,未传字段保留原值)
    Save {
        /// Hook id(传入则更新已有配置)
        #[arg(long)]
        id: Option<i64>,
        /// 项目目录(创建时与 --project-id 二选一;更新时可省略)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(创建时与 --project-directory 二选一;更新时可省略)
        #[arg(long)]
        project_id: Option<i64>,
        /// 阶段(创建必填,见 hook stages)
        #[arg(long)]
        stage: Option<String>,
        /// 动作类型(创建必填): packageScript/customCommand/inlineCommand/dockerCompose/webhook/aiPrompt
        #[arg(long)]
        kind: Option<String>,
        /// 目标标识(npm script 名、自定义命令 id、compose 服务等)
        #[arg(long)]
        target_key: Option<String>,
        /// 展示标签(为空时按目标自动推导)
        #[arg(long)]
        label: Option<String>,
        /// 追加命令参数(允许以 -- 开头的参数,如 --args --watch)
        #[arg(long, allow_hyphen_values = true)]
        args: Option<String>,
        /// 动作配置 JSON 字符串(webhook/dockerCompose/aiPrompt 等使用)
        #[arg(long)]
        action_config: Option<String>,
        /// 项目内相对工作目录
        #[arg(long)]
        working_dir: Option<String>,
        /// 超时秒数(默认 600,0 表示不限时)
        #[arg(long)]
        timeout_secs: Option<i64>,
        /// 等待模式: exit(等待退出,默认) / spawn(启动即完成)
        #[arg(long)]
        wait_mode: Option<String>,
        /// 失败策略: continue(继续后续,默认) / stop(停止本批后续)
        #[arg(long)]
        on_failure: Option<String>,
        /// 分支过滤(glob)
        #[arg(long)]
        branch_filter: Option<String>,
        /// 路径过滤规则
        #[arg(long)]
        path_filter: Option<String>,
        /// 触发来源过滤(默认 all)
        #[arg(long)]
        source_filter: Option<String>,
        /// 工作目录模式(默认 project)
        #[arg(long)]
        cwd_mode: Option<String>,
        /// 是否启用(--enabled true 或 --enabled false,未传保留原值)
        #[arg(long, num_args = 1, value_parser = clap::builder::BoolishValueParser::new())]
        enabled: Option<bool>,
        /// 失败时是否通知(--notify-on-failure true 或 false)
        #[arg(long, num_args = 1, value_parser = clap::builder::BoolishValueParser::new())]
        notify_on_failure: Option<bool>,
    },
    /// 删除指定 Hook
    Delete {
        /// Hook id
        #[arg(long)]
        id: i64,
    },
    /// 启用或禁用指定 Hook
    SetEnabled {
        /// Hook id
        #[arg(long)]
        id: i64,
        /// true 启用 / false 禁用
        #[arg(long, num_args = 1, value_parser = clap::builder::BoolishValueParser::new())]
        enabled: bool,
    },
    /// 触发执行 Hook(默认等待全部结束;失败退出码非 0,执行依赖桌面进程)
    Run {
        /// 项目目录(与 --project-id 二选一;指定 --hook-id 时可省略)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// 阶段(与 --hook-id 至少给一个)
        #[arg(long)]
        stage: Option<String>,
        /// 只运行指定 Hook id(忽略 enabled 与过滤条件)
        #[arg(long)]
        hook_id: Option<i64>,
        /// 执行所在 worktree 目录(默认主工作区)
        #[arg(long, value_parser = crate::path_util::absolute_project_path)]
        work_dir: Option<String>,
        /// 只触发不等待结果,立即返回 batchId
        #[arg(long)]
        no_wait: bool,
        /// 等待超时秒数(必须 > 0,默认 900)
        #[arg(long, default_value_t = DEFAULT_RUN_TIMEOUT_SECS)]
        timeout_secs: i64,
    },
    /// 从另一个项目复制 Hook 配置
    Copy {
        /// 源项目 id
        #[arg(long)]
        source_project_id: i64,
        /// 目标项目 id
        #[arg(long)]
        target_project_id: i64,
        /// 仅复制指定阶段
        #[arg(long)]
        stage: Option<String>,
        /// 复制前清空目标项目对应阶段的现有 Hook
        #[arg(long)]
        replace: bool,
    },
    /// 导出项目 Hook 配置为标准 JSON 文档
    Export {
        /// 项目目录(与 --project-id 二选一)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
    },
    /// 从 JSON 字符串或文件导入项目 Hook 配置
    Import {
        /// 项目目录(与 --project-id 二选一)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// Hook 导出 JSON 字符串(与 --file 二选一)
        #[arg(long)]
        json: Option<String>,
        /// Hook 导出 JSON 文件路径(与 --json 二选一)
        #[arg(long)]
        file: Option<PathBuf>,
        /// 导入前删除 JSON 中出现阶段的现有 Hook
        #[arg(long)]
        replace: bool,
    },
}

#[derive(Debug, Default)]
pub(super) struct HookSavePatch {
    pub stage: Option<String>,
    pub kind: Option<String>,
    pub target_key: Option<String>,
    pub label: Option<String>,
    pub args: Option<String>,
    pub action_config: Option<String>,
    pub working_dir: Option<String>,
    pub timeout_secs: Option<i64>,
    pub wait_mode: Option<String>,
    pub on_failure: Option<String>,
    pub branch_filter: Option<String>,
    pub path_filter: Option<String>,
    pub source_filter: Option<String>,
    pub cwd_mode: Option<String>,
    pub enabled: Option<bool>,
    pub notify_on_failure: Option<bool>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct HookBatchSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
    pub all_finished: bool,
}

fn validate_stage(stage: &str) -> Result<(), ToolFailure> {
    if store::STAGES.contains(&stage) {
        Ok(())
    } else {
        Err(
            ToolFailure::new("hook_stage_unknown", format!("不支持的 Hook 阶段: {stage}"))
                .with_detail(format!("可选阶段: {}", store::STAGES.join(", "))),
        )
    }
}

fn validate_kind(kind: &str) -> Result<(), ToolFailure> {
    if store::KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(
            ToolFailure::new("hook_kind_unknown", format!("不支持的 Hook 类型: {kind}"))
                .with_detail(format!("可选类型: {}", store::KINDS.join(", "))),
        )
    }
}

fn pick(value: &Option<String>, current: String) -> String {
    value.clone().unwrap_or(current)
}

/// 合并 save 参数:更新时以现有 Hook 为基础覆盖已传字段;创建时必填 stage/kind 并套用默认值。
pub(super) fn build_hook_input(
    existing: Option<&ProjectHook>,
    patch: &HookSavePatch,
) -> Result<ProjectHookInput, ToolFailure> {
    if let Some(stage) = patch.stage.as_deref() {
        validate_stage(stage)?;
    }
    if let Some(kind) = patch.kind.as_deref() {
        validate_kind(kind)?;
    }
    if let Some(timeout) = patch.timeout_secs {
        if timeout < 0 {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "--timeout-secs 不能为负数(0 表示不限时)",
            ));
        }
    }

    let mut input = match existing {
        Some(hook) => ProjectHookInput::from_hook(hook),
        None => {
            let stage = patch.stage.clone().ok_or_else(|| {
                ToolFailure::new("invalid_arguments", "创建 Hook 必须指定 --stage")
            })?;
            let kind = patch.kind.clone().ok_or_else(|| {
                ToolFailure::new("invalid_arguments", "创建 Hook 必须指定 --kind")
            })?;
            ProjectHookInput {
                stage,
                kind,
                ..ProjectHookInput::default()
            }
        }
    };

    if let Some(stage) = &patch.stage {
        input.stage = stage.clone();
    }
    if let Some(kind) = &patch.kind {
        input.kind = kind.clone();
    }
    input.target_key = pick(&patch.target_key, input.target_key);
    input.label = pick(&patch.label, input.label);
    input.args = pick(&patch.args, input.args);
    input.action_config = pick(&patch.action_config, input.action_config);
    input.working_dir = pick(&patch.working_dir, input.working_dir);
    input.timeout_secs = patch.timeout_secs.unwrap_or(input.timeout_secs);
    input.wait_mode = pick(&patch.wait_mode, input.wait_mode);
    input.on_failure = pick(&patch.on_failure, input.on_failure);
    input.branch_filter = pick(&patch.branch_filter, input.branch_filter);
    input.path_filter = pick(&patch.path_filter, input.path_filter);
    input.source_filter = pick(&patch.source_filter, input.source_filter);
    input.cwd_mode = pick(&patch.cwd_mode, input.cwd_mode);
    input.enabled = patch.enabled.unwrap_or(input.enabled);
    input.notify_on_failure = patch.notify_on_failure.unwrap_or(input.notify_on_failure);
    Ok(input)
}

/// 校验 --project-directory / --project-id 互斥关系。
pub(super) fn validate_project_selector(
    project_id: Option<i64>,
    project_directory: Option<&str>,
) -> Result<(), ToolFailure> {
    if project_id.is_some() && project_directory.is_some() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--project-directory 与 --project-id 不能同时使用",
        ));
    }
    if let Some(id) = project_id {
        if id <= 0 {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "--project-id 必须是正整数",
            ));
        }
    }
    if let Some(directory) = project_directory {
        if clean_str(directory).is_empty() {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "--project-directory 不能为空",
            ));
        }
    }
    Ok(())
}

fn project_not_found(detail: impl Into<String>) -> ToolFailure {
    ToolFailure::new("project_not_found", "该项目未在 RepoMeow 登记或已归档").with_detail(detail)
}

fn db_error(message: &str, error: rusqlite::Error) -> ToolFailure {
    ToolFailure::new("db_query_failed", message).with_detail(error.to_string())
}

/// 在数据库中解析项目目标,返回 (project_id, 主工作区 clean 路径)。
fn resolve_project_target(
    conn: &Connection,
    project_id: Option<i64>,
    project_directory: Option<&str>,
    required: bool,
) -> Result<Option<(i64, String)>, ToolFailure> {
    validate_project_selector(project_id, project_directory)?;
    if let Some(directory) = project_directory {
        let directory = clean_str(directory);
        let resolved = store::resolve_project_for_path(conn, &directory)
            .map(|(id, _, main_path)| (id, main_path));
        return match resolved {
            Some(target) => Ok(Some(target)),
            None => Err(project_not_found(directory)),
        };
    }
    if let Some(id) = project_id {
        let path: Option<String> = conn
            .query_row(
                "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| db_error("查询项目失败", e))?;
        return match path {
            Some(path) => Ok(Some((id, path))),
            None => Err(project_not_found(format!("project_id={id}"))),
        };
    }
    if required {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "请指定 --project-directory 或 --project-id",
        ));
    }
    Ok(None)
}

fn read_hook_row_id_project(conn: &Connection, id: i64) -> Result<Option<i64>, ToolFailure> {
    conn.query_row(
        "SELECT project_id FROM project_hooks WHERE id = ?1",
        [id],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| db_error("查询 Hook 失败", e))
}

fn is_terminal_status(status: &str) -> bool {
    !matches!(status, "queued" | "running")
}

pub(super) fn summarize_runs(runs: &[ProjectHookRun]) -> HookBatchSummary {
    let mut summary = HookBatchSummary {
        total: runs.len(),
        succeeded: 0,
        failed: 0,
        skipped: 0,
        all_finished: true,
    };
    for run in runs {
        match run.status.as_str() {
            "succeeded" => summary.succeeded += 1,
            "failed" | "timeout" => summary.failed += 1,
            "skipped" => summary.skipped += 1,
            _ => {}
        }
        if !is_terminal_status(&run.status) {
            summary.all_finished = false;
        }
    }
    summary
}

fn batch_summary_value(
    batch_id: &str,
    project_id: i64,
    summary: &HookBatchSummary,
    runs: &[ProjectHookRun],
) -> Value {
    json!({
        "batchId": batch_id,
        "projectId": project_id,
        "total": summary.total,
        "succeeded": summary.succeeded,
        "failed": summary.failed,
        "skipped": summary.skipped,
        "runs": runs,
    })
}

fn read_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectHookRun> {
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
        session_id: row.get::<_, Option<i64>>(10)?.map(|value| value as u64),
        error_message: row.get(11)?,
        output_summary: row.get(12)?,
        started_at: row.get(13)?,
        finished_at: row.get(14)?,
        duration_ms: row.get(15)?,
    })
}

const RUN_SELECT_COLUMNS: &str =
    "id, batch_id, hook_id, project_id, stage, label, kind, status, trigger_source, \
     exit_code, session_id, error_message, output_summary, started_at, finished_at, duration_ms";

fn query_project_runs(
    conn: &Connection,
    project_id: i64,
    stage: Option<&str>,
    batch_id: Option<&str>,
    limit: i64,
) -> Result<Vec<ProjectHookRun>, ToolFailure> {
    let sql = format!(
        "SELECT {RUN_SELECT_COLUMNS} FROM project_hook_runs \
         WHERE project_id = ?1 \
           AND (?2 IS NULL OR stage = ?2) \
           AND (?3 IS NULL OR batch_id = ?3) \
         ORDER BY id DESC LIMIT ?4"
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| db_error("查询 Hook 运行记录失败", e))?;
    let rows = stmt
        .query_map(params![project_id, stage, batch_id, limit], read_run_row)
        .map_err(|e| db_error("查询 Hook 运行记录失败", e))?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| db_error("读取 Hook 运行记录失败", e))
}

fn query_batch_runs(conn: &Connection, batch_id: &str) -> Result<Vec<ProjectHookRun>, ToolFailure> {
    let sql = format!(
        "SELECT {RUN_SELECT_COLUMNS} FROM project_hook_runs WHERE batch_id = ?1 ORDER BY id ASC"
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| db_error("查询批次 Hook 运行记录失败", e))?;
    let rows = stmt
        .query_map([batch_id], read_run_row)
        .map_err(|e| db_error("查询批次 Hook 运行记录失败", e))?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| db_error("读取批次 Hook 运行记录失败", e))
}

fn load_batch_runs(
    data_root: Option<PathBuf>,
    batch_id: String,
) -> Result<Vec<ProjectHookRun>, ToolFailure> {
    let root = data_root_or_default(data_root.as_deref())?;
    let db = open_db(&root)?;
    let conn = db.0.lock().unwrap();
    query_batch_runs(&conn, &batch_id)
}

fn map_app_err(message: &str, error: crate::error::AppError) -> ToolFailure {
    ToolFailure::from_app(message, error)
}

pub(super) async fn execute(command: HookCommands) -> Result<Value, ToolFailure> {
    match command {
        HookCommands::Stages => {
            let stages: Vec<Value> = store::STAGES
                .iter()
                .map(|stage| json!({ "name": stage, "blocking": store::is_pre_stage(stage) }))
                .collect();
            Ok(json!({ "stages": stages, "kinds": store::KINDS }))
        }
        HookCommands::List {
            project_directory,
            project_id,
            stage,
        } => {
            if let Some(stage) = stage.as_deref() {
                validate_stage(stage)?;
            }
            super::blocking_tool("查询 Hook 配置任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (pid, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let hooks = match stage.as_deref() {
                    Some(stage) => store::list_stage_hooks(&conn, pid, stage),
                    None => store::list_hooks(&conn, pid),
                }
                .map_err(|e| map_app_err("查询 Hook 配置失败", e))?;
                Ok(json!({ "hooks": hooks }))
            })
            .await
        }
        HookCommands::Runs {
            project_directory,
            project_id,
            stage,
            limit,
            batch_id,
        } => {
            if !(1..=MAX_RUNS_LIMIT).contains(&limit) {
                return Err(ToolFailure::new(
                    "invalid_arguments",
                    "--limit 必须在 1 到 500 之间",
                ));
            }
            if let Some(stage) = stage.as_deref() {
                validate_stage(stage)?;
            }
            super::blocking_tool("查询 Hook 运行记录任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (pid, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let runs =
                    query_project_runs(&conn, pid, stage.as_deref(), batch_id.as_deref(), limit)?;
                Ok(json!({ "runs": runs }))
            })
            .await
        }
        HookCommands::Save {
            id,
            project_directory,
            project_id,
            stage,
            kind,
            target_key,
            label,
            args,
            action_config,
            working_dir,
            timeout_secs,
            wait_mode,
            on_failure,
            branch_filter,
            path_filter,
            source_filter,
            cwd_mode,
            enabled,
            notify_on_failure,
        } => {
            let patch = HookSavePatch {
                stage,
                kind,
                target_key,
                label,
                args,
                action_config,
                working_dir,
                timeout_secs,
                wait_mode,
                on_failure,
                branch_filter,
                path_filter,
                source_filter,
                cwd_mode,
                enabled,
                notify_on_failure,
            };
            super::blocking_tool("保存 Hook 配置任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (target_project_id, existing) = match id {
                    Some(hook_id) => {
                        let hook_project_id = read_hook_row_id_project(&conn, hook_id)?
                            .ok_or_else(|| {
                                ToolFailure::new("hook_not_found", format!("Hook {hook_id} 不存在"))
                            })?;
                        if let Some((selector_id, _)) = resolve_project_target(
                            &conn,
                            project_id,
                            project_directory.as_deref(),
                            false,
                        )? {
                            if selector_id != hook_project_id {
                                return Err(ToolFailure::new(
                                    "invalid_arguments",
                                    "指定项目与原 Hook 所属项目不一致",
                                ));
                            }
                        }
                        let hook = store::list_hooks(&conn, hook_project_id)
                            .map_err(|e| map_app_err("查询 Hook 配置失败", e))?
                            .into_iter()
                            .find(|hook| hook.id == hook_id);
                        (hook_project_id, hook)
                    }
                    None => {
                        let (pid, _) = resolve_project_target(
                            &conn,
                            project_id,
                            project_directory.as_deref(),
                            true,
                        )?
                        .expect("required project target");
                        (pid, None)
                    }
                };
                let input = build_hook_input(existing.as_ref(), &patch)?;
                let saved = store::save_hook(&conn, id, target_project_id, &input, None)
                    .map_err(|e| map_app_err("保存 Hook 配置失败", e))?;
                Ok(json!(saved))
            })
            .await
        }
        HookCommands::Delete { id } => {
            super::blocking_tool("删除 Hook 任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                store::delete_hook(&conn, id).map_err(|e| map_app_err("删除 Hook 失败", e))?;
                Ok(json!({ "deleted": true, "id": id }))
            })
            .await
        }
        HookCommands::SetEnabled { id, enabled } => {
            super::blocking_tool("设置 Hook 启停任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                store::set_hook_enabled(&conn, id, enabled)
                    .map_err(|e| map_app_err("设置 Hook 启停失败", e))?;
                Ok(json!({ "id": id, "enabled": enabled }))
            })
            .await
        }
        HookCommands::Run {
            project_directory,
            project_id,
            stage,
            hook_id,
            work_dir,
            no_wait,
            timeout_secs,
        } => {
            run_hooks(
                RunHooksOptions {
                    project_directory,
                    project_id,
                    stage,
                    hook_id,
                    work_dir,
                    no_wait,
                    timeout_secs,
                },
                None,
            )
            .await
        }
        HookCommands::Copy {
            source_project_id,
            target_project_id,
            stage,
            replace,
        } => {
            if let Some(stage) = stage.as_deref() {
                validate_stage(stage)?;
            }
            super::blocking_tool("复制 Hook 任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let result = store::copy_hooks(
                    &conn,
                    source_project_id,
                    target_project_id,
                    stage.as_deref(),
                    replace,
                )
                .map_err(|e| map_app_err("复制 Hook 配置失败", e))?;
                Ok(json!(result))
            })
            .await
        }
        HookCommands::Export {
            project_directory,
            project_id,
        } => {
            super::blocking_tool("导出 Hook 任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (pid, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let raw = store::export_hooks_json(&conn, pid)
                    .map_err(|e| map_app_err("导出 Hook 配置失败", e))?;
                serde_json::from_str::<Value>(&raw).map_err(|e| {
                    ToolFailure::new("hook_export_invalid_json", "导出的 Hook JSON 格式无效")
                        .with_detail(e.to_string())
                })
            })
            .await
        }
        HookCommands::Import {
            project_directory,
            project_id,
            json,
            file,
            replace,
        } => {
            super::blocking_tool("导入 Hook 任务失败", move || {
                let raw = match (json, file) {
                    (Some(_), Some(_)) => {
                        return Err(ToolFailure::new(
                            "invalid_arguments",
                            "--json 与 --file 不能同时使用",
                        ));
                    }
                    (Some(raw), None) => raw,
                    (None, Some(path)) => std::fs::read_to_string(&path).map_err(|e| {
                        ToolFailure::new("hook_import_read_failed", "读取 Hook 导入文件失败")
                            .with_detail(format!("{}: {e}", path.display()))
                    })?,
                    (None, None) => {
                        return Err(ToolFailure::new(
                            "invalid_arguments",
                            "请指定 --json 或 --file",
                        ));
                    }
                };
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (pid, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let result = store::import_hooks_json(&conn, pid, &raw, replace)
                    .map_err(|e| map_app_err("导入 Hook 配置失败", e))?;
                Ok(json!(result))
            })
            .await
        }
    }
}

struct RunHooksOptions {
    project_directory: Option<String>,
    project_id: Option<i64>,
    stage: Option<String>,
    hook_id: Option<i64>,
    work_dir: Option<String>,
    no_wait: bool,
    timeout_secs: i64,
}

async fn run_hooks(
    options: RunHooksOptions,
    data_root: Option<PathBuf>,
) -> Result<Value, ToolFailure> {
    if options.timeout_secs <= 0 {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--timeout-secs 必须大于 0",
        ));
    }
    if options.stage.is_none() && options.hook_id.is_none() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--stage 与 --hook-id 至少指定一个",
        ));
    }
    if let Some(stage) = options.stage.as_deref() {
        validate_stage(stage)?;
    }

    let root_for_resolve = data_root_or_default(data_root.as_deref())?;
    let (pid, main_path, resolved_stage) = {
        let db = open_db(&root_for_resolve)?;
        let conn = db.0.lock().unwrap();
        if let Some(hook_id) = options.hook_id {
            let row: Option<(i64, String)> = conn
                .query_row(
                    "SELECT project_id, stage FROM project_hooks WHERE id = ?1",
                    [hook_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|e| db_error("查询 Hook 失败", e))?;
            let (hook_project_id, hook_stage) = row.ok_or_else(|| {
                ToolFailure::new("hook_not_found", format!("Hook {hook_id} 不存在"))
            })?;
            if let Some((selector_id, _)) = resolve_project_target(
                &conn,
                options.project_id,
                options.project_directory.as_deref(),
                false,
            )? {
                if selector_id != hook_project_id {
                    return Err(ToolFailure::new(
                        "invalid_arguments",
                        "指定 Hook 不属于所选项目",
                    ));
                }
            } else {
                // 确认主项目存在且未归档,并取得主路径
                resolve_project_target(&conn, Some(hook_project_id), None, true)?;
            }
            let main_path: String = conn
                .query_row(
                    "SELECT path FROM projects WHERE id = ?1",
                    [hook_project_id],
                    |row| row.get(0),
                )
                .map_err(|e| db_error("查询项目路径失败", e))?;
            (
                hook_project_id,
                main_path,
                options.stage.unwrap_or(hook_stage),
            )
        } else {
            let (pid, main_path) = resolve_project_target(
                &conn,
                options.project_id,
                options.project_directory.as_deref(),
                true,
            )?
            .expect("required project target");
            let stage = options.stage.unwrap_or_default();
            (pid, main_path, stage)
        }
    };

    let request = TerminalIpcRequest::RunHooks {
        project_directory: clean_str(&main_path),
        stage: resolved_stage,
        hook_id: options.hook_id,
        work_dir: options.work_dir.as_deref().map(clean_str),
    };
    let response = execute_via_desktop(request).await?;
    let batch_id = response
        .get("batchId")
        .or_else(|| response.get("batch_id"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ToolFailure::new("hook_ipc_invalid_response", "桌面应用未返回有效的 batchId")
                .with_detail(response.to_string())
        })?
        .to_string();
    let expected_total = response.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;

    if options.no_wait {
        return Ok(json!({
            "batchId": batch_id,
            "projectId": pid,
            "total": expected_total,
            "waiting": false,
        }));
    }

    if expected_total == 0 {
        let summary = summarize_runs(&[]);
        return Ok(batch_summary_value(&batch_id, pid, &summary, &[]));
    }

    let timeout = Duration::from_secs(options.timeout_secs as u64);
    let started = Instant::now();
    loop {
        let query_batch = batch_id.clone();
        let query_root = data_root.clone();
        let runs = tokio::task::spawn_blocking(move || load_batch_runs(query_root, query_batch))
            .await
            .map_err(|e| {
                ToolFailure::new("task_failed", "查询 Hook 运行状态任务失败")
                    .with_detail(e.to_string())
            })??;
        let summary = summarize_runs(&runs);
        if summary.all_finished && runs.len() >= expected_total {
            let value = batch_summary_value(&batch_id, pid, &summary, &runs);
            if summary.failed > 0 {
                let detail = serde_json::to_string(&value).unwrap_or_default();
                return Err(ToolFailure::new(
                    "hook_run_failed",
                    format!("{}/{} 个 Hook 执行失败", summary.failed, summary.total),
                )
                .with_detail(detail));
            }
            return Ok(value);
        }
        if started.elapsed() >= timeout {
            let value = batch_summary_value(&batch_id, pid, &summary, &runs);
            let detail = serde_json::to_string(&value).unwrap_or_default();
            return Err(ToolFailure::new(
                "hook_wait_timeout",
                format!("等待 Hook 执行超时({} 秒)", options.timeout_secs),
            )
            .with_detail(detail));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn hook_save_accepts_hyphen_prefixed_args_value() {
        use clap::Parser;
        let cli = super::super::Cli::try_parse_from([
            "repomeow",
            "hook",
            "save",
            "--project-id",
            "1",
            "--stage",
            "before_push",
            "--kind",
            "packageScript",
            "--target-key",
            ".\nbuild",
            "--args",
            "--watch --mode production",
        ])
        .unwrap();
        let super::super::Commands::Hook(HookCommands::Save { args, .. }) = cli.command else {
            panic!("expected hook save");
        };
        assert_eq!(args.as_deref(), Some("--watch --mode production"));
    }
    use super::*;
    use rusqlite::Connection;

    fn sample_hook() -> ProjectHook {
        ProjectHook {
            id: 7,
            project_id: 3,
            stage: "code_update".into(),
            kind: "packageScript".into(),
            target_key: "build".into(),
            label: "构建".into(),
            args: "--mode prod".into(),
            action_config: "{\"timeout\":1}".into(),
            working_dir: "packages/web".into(),
            enabled: true,
            timeout_secs: 300,
            wait_mode: "exit".into(),
            on_failure: "abort".into(),
            branch_filter: "main".into(),
            path_filter: "src/**".into(),
            source_filter: "manual".into(),
            cwd_mode: "worktree".into(),
            notify_on_failure: true,
            sort_order: 0,
            created_at: 1,
            updated_at: 2,
        }
    }

    fn sample_run(status: &str) -> ProjectHookRun {
        ProjectHookRun {
            id: 1,
            batch_id: "b1".into(),
            hook_id: Some(1),
            project_id: 1,
            stage: "code_update".into(),
            label: "build".into(),
            kind: "packageScript".into(),
            status: status.into(),
            trigger_source: "manual".into(),
            exit_code: None,
            session_id: None,
            error_message: String::new(),
            output_summary: String::new(),
            started_at: 1,
            finished_at: None,
            duration_ms: None,
        }
    }

    #[test]
    fn project_selector_rejects_conflict_and_invalid_values() {
        assert!(validate_project_selector(None, None).is_ok());
        assert!(validate_project_selector(Some(1), None).is_ok());
        assert!(validate_project_selector(None, Some("D:/repo")).is_ok());
        let conflict = validate_project_selector(Some(1), Some("D:/repo")).unwrap_err();
        assert_eq!(conflict.code, "invalid_arguments");
        assert!(validate_project_selector(Some(0), None).is_err());
        assert!(validate_project_selector(None, Some("   ")).is_err());
    }

    #[test]
    fn build_input_for_create_requires_stage_and_kind() {
        let missing_stage = build_hook_input(None, &HookSavePatch::default()).unwrap_err();
        assert_eq!(missing_stage.code, "invalid_arguments");
        let patch = HookSavePatch {
            stage: Some("commit".into()),
            ..Default::default()
        };
        let missing_kind = build_hook_input(None, &patch).unwrap_err();
        assert_eq!(missing_kind.code, "invalid_arguments");

        let full = HookSavePatch {
            stage: Some("commit".into()),
            kind: Some("inlineCommand".into()),
            target_key: Some("echo ok".into()),
            enabled: Some(false),
            timeout_secs: Some(120),
            ..Default::default()
        };
        let input = build_hook_input(None, &full).unwrap();
        assert_eq!(input.stage, "commit");
        assert_eq!(input.kind, "inlineCommand");
        assert!(!input.enabled);
        assert_eq!(input.timeout_secs, 120);
        assert_eq!(input.wait_mode, "exit");
        assert_eq!(input.source_filter, "all");
        assert!(input.notify_on_failure);
    }

    #[test]
    fn build_input_for_update_preserves_unspecified_fields() {
        let existing = sample_hook();
        let patch = HookSavePatch {
            label: Some("新标签".into()),
            enabled: Some(false),
            notify_on_failure: Some(false),
            ..Default::default()
        };
        let input = build_hook_input(Some(&existing), &patch).unwrap();
        assert_eq!(input.label, "新标签");
        assert!(!input.enabled);
        assert!(!input.notify_on_failure);
        assert_eq!(input.stage, "code_update");
        assert_eq!(input.kind, "packageScript");
        assert_eq!(input.target_key, "build");
        assert_eq!(input.args, "--mode prod");
        assert_eq!(input.action_config, "{\"timeout\":1}");
        assert_eq!(input.working_dir, "packages/web");
        assert_eq!(input.timeout_secs, 300);
        assert_eq!(input.on_failure, "abort");
        assert_eq!(input.branch_filter, "main");
        assert_eq!(input.path_filter, "src/**");
        assert_eq!(input.source_filter, "manual");
        assert_eq!(input.cwd_mode, "worktree");
    }

    #[test]
    fn build_input_rejects_unknown_stage_kind_and_timeout() {
        let stage_err = build_hook_input(
            None,
            &HookSavePatch {
                stage: Some("not_a_stage".into()),
                kind: Some("packageScript".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(stage_err.code, "hook_stage_unknown");

        let kind_err = build_hook_input(
            None,
            &HookSavePatch {
                stage: Some("commit".into()),
                kind: Some("not_a_kind".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(kind_err.code, "hook_kind_unknown");

        let timeout_err = build_hook_input(
            Some(&sample_hook()),
            &HookSavePatch {
                timeout_secs: Some(-1),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(timeout_err.code, "invalid_arguments");
    }

    #[test]
    fn summarize_runs_counts_statuses_and_terminal_state() {
        let running = vec![
            sample_run("succeeded"),
            sample_run("running"),
            sample_run("failed"),
        ];
        let summary = summarize_runs(&running);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.failed, 1);
        assert!(!summary.all_finished);

        let done = vec![
            sample_run("succeeded"),
            sample_run("timeout"),
            sample_run("failed"),
            sample_run("skipped"),
        ];
        let summary = summarize_runs(&done);
        assert_eq!(
            summary,
            HookBatchSummary {
                total: 4,
                succeeded: 1,
                failed: 2,
                skipped: 1,
                all_finished: true,
            }
        );
        assert_eq!(summarize_runs(&[]).total, 0);
        assert!(summarize_runs(&[]).all_finished);
    }

    #[test]
    fn failure_tool_failure_serializes_detail_summary() {
        let runs = vec![sample_run("failed")];
        let summary = summarize_runs(&runs);
        let value = batch_summary_value("batch-9", 3, &summary, &runs);
        let failure = ToolFailure::new("hook_run_failed", "1/1 个 Hook 执行失败")
            .with_detail(serde_json::to_string(&value).unwrap_or_default());
        assert_eq!(failure.code, "hook_run_failed");
        let json = failure.to_json();
        assert_eq!(json["code"], json!("hook_run_failed"));
        let detail: Value = serde_json::from_str(json["detail"].as_str().unwrap()).unwrap();
        assert_eq!(detail["failed"], json!(1));
        assert_eq!(detail["batchId"], json!("batch-9"));
    }

    #[test]
    fn clap_parses_hook_bool_options_and_run_defaults() {
        use clap::Parser;
        let cli = super::super::Cli::try_parse_from([
            "repomeow",
            "hook",
            "save",
            "--project-id",
            "2",
            "--stage",
            "commit",
            "--kind",
            "inlineCommand",
            "--target-key",
            "pnpm lint",
            "--enabled",
            "false",
            "--notify-on-failure",
            "true",
        ])
        .unwrap();
        assert!(super::super::is_cli_head("hook"));
        assert!(matches!(
            cli.command,
            super::super::Commands::Hook(HookCommands::Save {
                project_id: Some(2),
                enabled: Some(false),
                notify_on_failure: Some(true),
                ..
            })
        ));

        assert!(super::super::Cli::try_parse_from([
            "repomeow",
            "hook",
            "set-enabled",
            "--id",
            "1",
            "--enabled"
        ])
        .is_err());

        let cli = super::super::Cli::try_parse_from([
            "repomeow",
            "hook",
            "run",
            "--project-id",
            "2",
            "--stage",
            "push",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            super::super::Commands::Hook(HookCommands::Run {
                timeout_secs: 900,
                no_wait: false,
                ..
            })
        ));
    }

    #[test]
    fn query_project_runs_filters_stage_and_batch_with_limit() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project_hook_runs (
                id INTEGER PRIMARY KEY, batch_id TEXT NOT NULL, hook_id INTEGER,
                project_id INTEGER NOT NULL, stage TEXT NOT NULL, label TEXT NOT NULL,
                kind TEXT NOT NULL, status TEXT NOT NULL, trigger_source TEXT NOT NULL,
                exit_code INTEGER, session_id INTEGER, error_message TEXT NOT NULL,
                output_summary TEXT NOT NULL, started_at INTEGER NOT NULL,
                finished_at INTEGER, duration_ms INTEGER
            );
            INSERT INTO project_hook_runs VALUES
                (1, 'b1', 1, 1, 'commit', 'a', 'packageScript', 'succeeded', 'manual', 0, NULL, '', '', 10, 11, 100),
                (2, 'b1', 2, 1, 'commit', 'b', 'packageScript', 'failed', 'manual', 1, NULL, '', '', 12, 13, 100),
                (3, 'b2', 3, 1, 'push', 'c', 'packageScript', 'skipped', 'manual', NULL, NULL, '', '', 14, 15, 100);",
        )
        .unwrap();
        let batch = query_batch_runs(&conn, "b1").unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(summarize_runs(&batch).failed, 1);

        let filtered = query_project_runs(&conn, 1, Some("commit"), Some("b1"), 1).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].batch_id, "b1");
    }
}
