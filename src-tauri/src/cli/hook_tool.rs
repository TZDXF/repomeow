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
    /// 创建 Hook 配置(仅创建,不做按 id 更新;局部编辑请用 hook update,启停用 set-enabled)
    Save {
        /// 项目目录(与 --project-id 二选一)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// 阶段(必填,见 hook stages)
        #[arg(long)]
        stage: Option<String>,
        /// 动作类型(必填): packageScript/customCommand/inlineCommand/dockerCompose/webhook/aiPrompt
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
        /// 创建时是否启用(--enabled true 或 false,默认 true)
        #[arg(long, num_args = 1, value_parser = clap::builder::BoolishValueParser::new())]
        enabled: Option<bool>,
    },
    /// 局部更新指定 Hook(未传字段保留原值;至少传一个字段)
    Update {
        /// Hook id
        #[arg(long)]
        id: i64,
        /// 新阶段(见 hook stages)
        #[arg(long)]
        stage: Option<String>,
        /// 新动作类型
        #[arg(long)]
        kind: Option<String>,
        /// 新目标标识
        #[arg(long)]
        target_key: Option<String>,
        /// 新展示标签(传空字符串则按目标重新推导)
        #[arg(long)]
        label: Option<String>,
        /// 新追加参数(传空字符串清空,允许以 -- 开头)
        #[arg(long, allow_hyphen_values = true)]
        args: Option<String>,
        /// 新动作配置 JSON 字符串(传 "{}" 或空字符串清空)
        #[arg(long)]
        action_config: Option<String>,
        /// 新项目内相对工作目录(传空字符串清空)
        #[arg(long)]
        working_dir: Option<String>,
        /// 启用状态(--enabled true 或 false)
        #[arg(long, num_args = 1, value_parser = clap::builder::BoolishValueParser::new())]
        enabled: Option<bool>,
    },
    /// 按指定顺序重排项目某阶段的全部 Hook(必须无遗漏、无重复地列出该阶段所有 id)
    Reorder {
        /// 项目目录(与 --project-id 二选一)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// 阶段
        #[arg(long)]
        stage: String,
        /// 该阶段全部 Hook id 按目标顺序给出(逗号分隔或重复传)
        #[arg(long, required = true, value_delimiter = ',')]
        ids: Vec<i64>,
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
    /// 触发执行 Hook(默认等待全部结束;失败退出码非 0。默认经桌面执行,桌面未运行会拉起 GUI;CI/无头必须显式加 --headless)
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
        /// 只运行指定 Hook id(忽略 enabled)
        #[arg(long)]
        hook_id: Option<i64>,
        /// 执行所在 worktree 目录(默认主工作区)
        #[arg(long, value_parser = crate::path_util::absolute_project_path)]
        work_dir: Option<String>,
        /// 只触发不等待结果,立即返回 batchId。注意:仅桌面模式有效,不能阻止拉起桌面 GUI;与 --headless 互斥(退出码 2)
        #[arg(long)]
        no_wait: bool,
        /// 等待超时秒数(必须 > 0,默认 900;仅桌面模式轮询生效)
        #[arg(long, default_value_t = DEFAULT_RUN_TIMEOUT_SECS)]
        timeout_secs: i64,
        /// 无头本地执行:全程不调用 execute_via_desktop、绝不拉起桌面。支持全部 6 类动作(packageScript/customCommand/inlineCommand/dockerCompose 在本地非 PTY shell 子进程运行,无终端 Tab 与 sessionId;webhook 走 HTTP;aiPrompt 按数据目录配置调 AI)。串行失败即停,失败退出 1 并在 stderr detail 带汇总 JSON
        #[arg(long)]
        headless: bool,
    },
    /// 清理项目(可选阶段)的 Hook 运行历史,返回删除条数
    ClearRuns {
        /// 项目目录(与 --project-id 二选一)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 项目 id(与 --project-directory 二选一)
        #[arg(long)]
        project_id: Option<i64>,
        /// 仅清理指定阶段;省略则清理该项目全部阶段
        #[arg(long)]
        stage: Option<String>,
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
    pub enabled: Option<bool>,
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

/// 构造创建参数:必填 stage/kind,其余可选字段使用默认值。
pub(super) fn build_hook_input(patch: &HookSavePatch) -> Result<ProjectHookInput, ToolFailure> {
    let stage = patch
        .stage
        .clone()
        .ok_or_else(|| ToolFailure::new("invalid_arguments", "创建 Hook 必须指定 --stage"))?;
    let kind = patch
        .kind
        .clone()
        .ok_or_else(|| ToolFailure::new("invalid_arguments", "创建 Hook 必须指定 --kind"))?;
    validate_stage(&stage)?;
    validate_kind(&kind)?;
    Ok(ProjectHookInput {
        stage,
        kind,
        target_key: patch.target_key.clone().unwrap_or_default(),
        label: patch.label.clone().unwrap_or_default(),
        args: patch.args.clone().unwrap_or_default(),
        action_config: patch.action_config.clone().unwrap_or_default(),
        working_dir: patch.working_dir.clone().unwrap_or_default(),
        enabled: patch.enabled.unwrap_or(true),
    })
}

fn build_updated_hook_input(
    existing: &ProjectHook,
    patch: &HookSavePatch,
) -> Result<ProjectHookInput, ToolFailure> {
    let has_change = patch.stage.is_some()
        || patch.kind.is_some()
        || patch.target_key.is_some()
        || patch.label.is_some()
        || patch.args.is_some()
        || patch.action_config.is_some()
        || patch.working_dir.is_some()
        || patch.enabled.is_some();
    if !has_change {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "hook update 至少指定一个要更新的字段",
        ));
    }
    if let Some(stage) = &patch.stage {
        validate_stage(stage)?;
    }
    if let Some(kind) = &patch.kind {
        validate_kind(kind)?;
    }
    Ok(ProjectHookInput {
        stage: patch
            .stage
            .clone()
            .unwrap_or_else(|| existing.stage.clone()),
        kind: patch.kind.clone().unwrap_or_else(|| existing.kind.clone()),
        target_key: patch
            .target_key
            .clone()
            .unwrap_or_else(|| existing.target_key.clone()),
        label: patch
            .label
            .clone()
            .unwrap_or_else(|| existing.label.clone()),
        args: patch.args.clone().unwrap_or_else(|| existing.args.clone()),
        action_config: patch
            .action_config
            .clone()
            .unwrap_or_else(|| existing.action_config.clone()),
        working_dir: patch
            .working_dir
            .clone()
            .unwrap_or_else(|| existing.working_dir.clone()),
        enabled: patch.enabled.unwrap_or(existing.enabled),
    })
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
            project_directory,
            project_id,
            stage,
            kind,
            target_key,
            label,
            args,
            action_config,
            working_dir,
            enabled,
        } => {
            let patch = HookSavePatch {
                stage,
                kind,
                target_key,
                label,
                args,
                action_config,
                working_dir,
                enabled,
            };
            super::blocking_tool("创建 Hook 任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let input = build_hook_input(&patch)?;
                let (project_id, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let created = store::create_hook(&conn, project_id, &input, None)
                    .map_err(|e| map_app_err("创建 Hook 配置失败", e))?;
                Ok(json!(created))
            })
            .await
        }
        HookCommands::Update {
            id,
            stage,
            kind,
            target_key,
            label,
            args,
            action_config,
            working_dir,
            enabled,
        } => {
            let patch = HookSavePatch {
                stage,
                kind,
                target_key,
                label,
                args,
                action_config,
                working_dir,
                enabled,
            };
            super::blocking_tool("更新 Hook 任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let existing = store::get_hook_by_id(&conn, id)
                    .map_err(|e| map_app_err("查询 Hook 失败", e))?
                    .ok_or_else(|| {
                        ToolFailure::new("hook_not_found", format!("Hook {id} 不存在"))
                    })?;
                let input = build_updated_hook_input(&existing, &patch)?;
                let updated = store::update_hook(&conn, id, &input)
                    .map_err(|e| map_app_err("更新 Hook 配置失败", e))?
                    .ok_or_else(|| {
                        ToolFailure::new("hook_not_found", format!("Hook {id} 不存在"))
                    })?;
                Ok(json!(updated))
            })
            .await
        }
        HookCommands::Reorder {
            project_directory,
            project_id,
            stage,
            ids,
        } => {
            validate_stage(&stage)?;
            if ids.is_empty() || ids.iter().any(|id| *id <= 0) {
                return Err(ToolFailure::new(
                    "invalid_arguments",
                    "--ids 必须给出正整数 id 列表",
                ));
            }
            super::blocking_tool("排序 Hook 任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (pid, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let existing = store::list_stage_hooks(&conn, pid, &stage)
                    .map_err(|e| map_app_err("查询阶段 Hook 失败", e))?;
                let expected: std::collections::HashSet<i64> =
                    existing.iter().map(|h| h.id).collect();
                let got: std::collections::HashSet<i64> = ids.iter().copied().collect();
                if got.len() != ids.len() || got != expected || existing.len() != ids.len() {
                    return Err(ToolFailure::new(
                        "invalid_arguments",
                        "--ids 必须无重复、无遗漏地包含该项目该阶段的全部 Hook id",
                    ));
                }
                store::reorder_hooks(&conn, pid, &stage, &ids)
                    .map_err(|e| map_app_err("重排 Hook 失败", e))?;
                Ok(json!({ "reordered": true, "projectId": pid, "stage": stage, "ids": ids }))
            })
            .await
        }
        HookCommands::ClearRuns {
            project_directory,
            project_id,
            stage,
        } => {
            if let Some(stage) = stage.as_deref() {
                validate_stage(stage)?;
            }
            super::blocking_tool("清理 Hook 历史任务失败", move || {
                let root = data_root_or_default(None)?;
                let db = open_db(&root)?;
                let conn = db.0.lock().unwrap();
                let (pid, _) =
                    resolve_project_target(&conn, project_id, project_directory.as_deref(), true)?
                        .expect("required project target");
                let deleted = store::clear_hook_runs_filtered(&conn, pid, stage.as_deref())
                    .map_err(|e| map_app_err("清理 Hook 运行历史失败", e))?;
                Ok(json!({ "projectId": pid, "stage": stage, "deleted": deleted }))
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
            headless,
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
                    headless,
                },
                None,
            )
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
    headless: bool,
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
    if options.headless && options.no_wait {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--headless 不支持 --no-wait(无头进程退出前必须等子进程收尾);请去掉 --no-wait",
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

    if options.headless {
        // 无头路径绝不调用 execute_via_desktop(不会 spawn 桌面),直接在当前 CLI 进程执行。
        let root = data_root_or_default(data_root.as_deref())?;
        let db = open_db(&root)?;
        let outcome = crate::commands::hook::runner::run_manual_hooks_headless(
            &db,
            &root,
            pid,
            &resolved_stage,
            options.hook_id,
            options.work_dir.as_deref().map(clean_str),
        )
        .await
        .map_err(|e| map_app_err("无头执行 Hook 失败", e))?;
        let runs = load_batch_runs(Some(root), outcome.batch_id.clone())?;
        let summary = summarize_runs(&runs);
        let mut value = batch_summary_value(&outcome.batch_id, pid, &summary, &runs);
        value["stage"] = json!(outcome.stage);
        value["headless"] = json!(true);
        if summary.failed > 0 {
            let detail = serde_json::to_string(&value).unwrap_or_default();
            return Err(ToolFailure::new(
                "hook_run_failed",
                format!(
                    "{}/{} 个 Hook 执行失败(无头)",
                    summary.failed, summary.total
                ),
            )
            .with_detail(detail));
        }
        return Ok(value);
    }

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
        let missing_stage = build_hook_input(&HookSavePatch::default()).unwrap_err();
        assert_eq!(missing_stage.code, "invalid_arguments");
        let patch = HookSavePatch {
            stage: Some("commit".into()),
            ..Default::default()
        };
        let missing_kind = build_hook_input(&patch).unwrap_err();
        assert_eq!(missing_kind.code, "invalid_arguments");

        let full = HookSavePatch {
            stage: Some("commit".into()),
            kind: Some("inlineCommand".into()),
            target_key: Some("echo ok".into()),
            enabled: Some(false),
            ..Default::default()
        };
        let input = build_hook_input(&full).unwrap();
        assert_eq!(input.stage, "commit");
        assert_eq!(input.kind, "inlineCommand");
        assert_eq!(input.target_key, "echo ok");
        assert!(!input.enabled);
    }

    #[test]
    fn build_input_rejects_unknown_stage_and_kind() {
        let stage_err = build_hook_input(&HookSavePatch {
            stage: Some("not_a_stage".into()),
            kind: Some("packageScript".into()),
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!(stage_err.code, "hook_stage_unknown");

        let kind_err = build_hook_input(&HookSavePatch {
            stage: Some("commit".into()),
            kind: Some("not_a_kind".into()),
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!(kind_err.code, "hook_kind_unknown");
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
    fn clap_rejects_removed_edit_policy_filter_and_notify_flags() {
        use clap::Parser;
        for extra in [
            vec!["--id", "7"],
            vec!["--on-failure", "continue"],
            vec!["--timeout-secs", "30"],
            vec!["--wait-mode", "spawn"],
            vec!["--branch-filter", "main"],
            vec!["--path-filter", "src/**"],
            vec!["--source-filter", "manual"],
            vec!["--cwd-mode", "worktree"],
            vec!["--notify-on-failure", "true"],
        ] {
            let mut args = vec![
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
            ];
            args.extend(extra);
            assert!(super::super::Cli::try_parse_from(args).is_err());
        }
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
        ])
        .unwrap();
        assert!(super::super::is_cli_head("hook"));
        assert!(matches!(
            cli.command,
            super::super::Commands::Hook(HookCommands::Save {
                project_id: Some(2),
                enabled: Some(false),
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
