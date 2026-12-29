//! `chat` CLI 分组适配层:参数校验、stdin 上限读取、JSON/NDJSON 输出与核心函数桥接。
//! 无头 agent 回合与工具审批核心在 `crate::commands::chat::headless`。

use std::io::Write;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::commands::chat::headless::{self, HeadlessChatOptions};
use crate::commands::chat::{
    delete_session_row, find_session_projects, list_session_summaries, load_session_context,
    query_session_snapshot,
};
use crate::path_util::clean_str;

use super::util::{open_db, read_stdin_limited, repomeow_data_root, ToolFailure};

/// `chat send --stdin` 标准输入上限(1 MiB)。
pub(crate) const CHAT_STDIN_MAX_BYTES: usize = 1024 * 1024;

fn invalid_session_id(message: String) -> ToolFailure {
    ToolFailure::new("invalid_arguments", message)
}

fn session_not_found(session_id: &str) -> ToolFailure {
    ToolFailure::new(
        "chat_session_not_found",
        format!("未找到 chat 会话: {session_id}"),
    )
}

/// 解析目标会话所属项目路径:指定 `-p` 时校验归属,未指定时按 session_id 唯一定位。
fn resolve_session_project(
    conn: &rusqlite::Connection,
    project_directory: Option<&str>,
    session_id: &str,
) -> Result<String, ToolFailure> {
    if let Some(directory) = project_directory {
        let path = clean_str(directory);
        let exists = query_session_snapshot(conn, &path, session_id)
            .map_err(|error| ToolFailure::from_app("查询 chat 会话失败", error))?
            .is_some();
        if exists {
            return Ok(path);
        }
        return Err(session_not_found(session_id));
    }
    let projects = find_session_projects(conn, session_id)
        .map_err(|error| ToolFailure::from_app("查询 chat 会话失败", error))?;
    match projects.len() {
        0 => Err(session_not_found(session_id)),
        1 => Ok(projects[0].clone()),
        _ => Err(ToolFailure::new(
            "chat_session_ambiguous",
            format!("多个项目下存在相同 session-id({session_id}),请用 -p 指定项目目录"),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn chat_send_impl(
    project_directory: String,
    message: String,
    session_id: Option<String>,
    model: Option<String>,
    thinking: Option<String>,
    jsonl: bool,
    timeout_secs: u64,
    auto_approve: bool,
    allow_tools: Vec<String>,
) -> Result<Value, ToolFailure> {
    if message.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "消息内容不能为空或纯空白",
        ));
    }
    if timeout_secs == 0 {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--timeout-secs 必须大于 0",
        ));
    }
    if let Some(id) = session_id.as_deref() {
        headless::validate_session_id(id).map_err(invalid_session_id)?;
    }
    headless::HeadlessToolPolicy::validate_allow_tools(&allow_tools)?;

    let data_root = repomeow_data_root()?;
    let db = open_db(&data_root)?;
    let options = HeadlessChatOptions {
        project_path: project_directory,
        message,
        session_id,
        model,
        thinking,
        auto_approve,
        allow_tools,
        timeout_secs,
    };

    if jsonl {
        // 逐行写 NDJSON 并立即 flush;任何日志绝不写 stdout。致命错误由 run_cli 走 stderr JSON + 非 0 退出。
        let sink: Arc<dyn Fn(Value) + Send + Sync> = Arc::new(|value: Value| {
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "{value}");
            let _ = stdout.flush();
        });
        headless::run_headless_chat(&db, &data_root, options, Some(sink)).await?;
        // `run_cli` 对 jsonl 模式跳过末尾 `println!`。
        Ok(Value::Null)
    } else {
        let output = headless::run_headless_chat(&db, &data_root, options, None).await?;
        serde_json::to_value(&output).map_err(|error| {
            ToolFailure::new("json_error", "序列化 chat 结果失败").with_detail(error.to_string())
        })
    }
}

pub(super) fn chat_session_list_impl(
    project_directory: String,
    limit: Option<usize>,
) -> Result<Value, ToolFailure> {
    let limit = limit.unwrap_or(headless::DEFAULT_SESSION_LIST_LIMIT);
    if limit == 0 || limit > headless::MAX_SESSION_LIST_LIMIT {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!(
                "--limit 取值须在 1..={} 之间",
                headless::MAX_SESSION_LIST_LIMIT
            ),
        ));
    }
    let path = clean_str(&project_directory);
    let data_root = repomeow_data_root()?;
    let db = open_db(&data_root)?;
    let sessions = list_session_summaries(&db, &path, limit)
        .map_err(|error| ToolFailure::from_app("查询 chat 会话列表失败", error))?;
    Ok(json!({
        "projectPath": path,
        "sessions": sessions,
    }))
}

pub(super) fn chat_session_get_impl(
    project_directory: Option<String>,
    session_id: String,
) -> Result<Value, ToolFailure> {
    headless::validate_session_id(&session_id).map_err(invalid_session_id)?;
    let data_root = repomeow_data_root()?;
    let db = open_db(&data_root)?;
    let conn =
        db.0.lock()
            .map_err(|_| ToolFailure::new("db_error", "数据库锁异常").with_detail("poisoned"))?;
    let project_path = resolve_session_project(&conn, project_directory.as_deref(), &session_id)?;
    let snapshot = query_session_snapshot(&conn, &project_path, &session_id)
        .map_err(|error| ToolFailure::from_app("读取 chat 会话失败", error))?
        .ok_or_else(|| session_not_found(&session_id))?;
    let context = load_session_context(&conn, &project_path, &session_id)
        .map_err(|error| ToolFailure::from_app("读取 chat 会话上下文失败", error))?;
    drop(conn);

    let context_value = context
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| {
            ToolFailure::new("json_error", "序列化会话上下文失败").with_detail(error.to_string())
        })?;
    let agent_messages = context_value
        .as_ref()
        .and_then(|value| value.get("messages"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let messages = snapshot
        .state
        .get("messages")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let message_count = messages.as_array().map_or(0, Vec::len);
    let tool_runs = snapshot
        .state
        .get("toolRuns")
        .cloned()
        .unwrap_or_else(|| json!({}));

    Ok(json!({
        "sessionId": snapshot.entry.id,
        "projectPath": project_path,
        "title": snapshot.entry.title,
        "updatedAt": snapshot.entry.updated_at,
        "messageCount": message_count,
        "messages": messages,
        "toolRuns": tool_runs,
        "state": snapshot.state,
        "agentMessages": agent_messages,
    }))
}

pub(super) fn chat_session_delete_impl(
    project_directory: Option<String>,
    session_id: String,
) -> Result<Value, ToolFailure> {
    headless::validate_session_id(&session_id).map_err(invalid_session_id)?;
    let data_root = repomeow_data_root()?;
    let db = open_db(&data_root)?;
    let project_path = {
        let conn = db
            .0
            .lock()
            .map_err(|_| ToolFailure::new("db_error", "数据库锁异常").with_detail("poisoned"))?;
        resolve_session_project(&conn, project_directory.as_deref(), &session_id)?
    };
    let deleted = delete_session_row(&db, &project_path, &session_id)
        .map_err(|error| ToolFailure::from_app("删除 chat 会话失败", error))?;
    if !deleted {
        return Err(session_not_found(&session_id));
    }
    Ok(json!({
        "deleted": true,
        "sessionId": session_id,
        "projectPath": project_path,
    }))
}

/// 供 `run_cli` 在拿任何锁之前预读 `--stdin` 消息(1 MiB 上限,自动去 BOM)。
pub(crate) fn load_chat_stdin_message() -> Result<String, ToolFailure> {
    read_stdin_limited(CHAT_STDIN_MAX_BYTES)
}
