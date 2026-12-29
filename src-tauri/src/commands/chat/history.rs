//! 对话历史:SQLite 同时保存前端时间线和可续聊的 Agent 消息(包括工具结果/压缩摘要)。
use rusqlite::{params, Connection, OptionalExtension};

use super::*;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatHistoryEntry {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatHistorySnapshot {
    pub(crate) entry: ChatHistoryEntry,
    pub(crate) state: Value,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatHistory {
    pub(crate) entries: Vec<ChatHistoryEntry>,
    pub(crate) active: Option<ChatHistorySnapshot>,
}

/// 会话列表摘要(CLI `chat session-list` 与持久化查询共用;`updatedAt` 与 GUI 同为 Unix 秒)。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionSummary {
    pub session_id: String,
    pub title: String,
    pub created_at: Option<i64>,
    pub updated_at: i64,
    pub message_count: usize,
    pub active: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedContext {
    #[serde(deserialize_with = "deserialize_messages")]
    pub(crate) messages: Vec<AgentMessage>,
    pub(crate) context_tokens: i64,
    pub(crate) breakdown: Option<ChatContextBreakdown>,
    pub(crate) last_compaction_ts: i64,
}

// TypedMessage 的内部 role tag 与载荷自身的 role 字段重叠,不能直接用
// AgentMessage 的 untagged 反序列化(会退化为 Custom,被 LLM 转换器过滤掉)。
// 按 role 直接还原具体载荷,工具结果与 provider reasoning 元数据均原样保留。
fn deserialize_messages<'de, D>(deserializer: D) -> Result<Vec<AgentMessage>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<Value>::deserialize(deserializer)?
        .into_iter()
        .map(|value| {
            let message = match value.get("role").and_then(Value::as_str) {
                Some("user") => serde_json::from_value(value).map(TypedMessage::User),
                Some("assistant") => serde_json::from_value(value).map(TypedMessage::Assistant),
                Some("toolResult") => serde_json::from_value(value).map(TypedMessage::ToolResult),
                Some("system") => serde_json::from_value(value).map(TypedMessage::System),
                _ => {
                    return value
                        .as_object()
                        .cloned()
                        .map(AgentMessage::Custom)
                        .ok_or_else(|| serde::de::Error::custom("invalid chat history message"))
                }
            }
            .map_err(serde::de::Error::custom)?;
            Ok(AgentMessage::Message(message))
        })
        .collect()
}

fn json_error(error: serde_json::Error) -> AppError {
    AppError::coded(ErrorCode::IoError, error.to_string())
}

fn ensure_idle(path: &str) -> AppResult<Option<ChatSession>> {
    let session = chat_sessions().lock().unwrap().get(path).cloned();
    if session
        .as_ref()
        .is_some_and(|s| s.busy.load(Ordering::SeqCst))
    {
        return Err(AppError::coded(ErrorCode::AiRequestFailed, "chat_busy"));
    }
    Ok(session)
}

fn read_snapshot(conn: &Connection, path: &str, id: &str) -> AppResult<ChatHistorySnapshot> {
    let (title, updated_at, state): (String, i64, String) = conn.query_row(
        "SELECT title, updated_at, state FROM chat_history WHERE project_path = ?1 AND id = ?2",
        params![path, id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(ChatHistorySnapshot {
        entry: ChatHistoryEntry {
            id: id.into(),
            title,
            updated_at,
        },
        state: serde_json::from_str(&state).map_err(json_error)?,
    })
}

fn set_active(conn: &Connection, path: &str, id: Option<&str>) -> AppResult<()> {
    conn.execute(
        "INSERT INTO chat_active_sessions(project_path, session_id) VALUES (?1, ?2)
         ON CONFLICT(project_path) DO UPDATE SET session_id = excluded.session_id",
        params![path, id],
    )?;
    Ok(())
}

pub(super) fn clear_active(db: &Db, path: &str) -> AppResult<()> {
    set_active(&db.0.lock().unwrap(), &clean_str(path), None)
}

/// 恢复时不依赖 AI 配置;真正发送时才构建 Agent 并装入所选历史上下文。
pub(super) fn restore_active_context(db: &Db, path: &str, session: &ChatSession) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    let raw: Option<String> = conn
        .query_row(
            "SELECT h.context FROM chat_history h JOIN chat_active_sessions a
         ON a.project_path = h.project_path AND a.session_id = h.id WHERE h.project_path = ?1",
            [path],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(raw) = raw {
        let context: SavedContext = serde_json::from_str(&raw).map_err(json_error)?;
        session.agent.set_messages(context.messages);
        *session.context_tokens.lock().unwrap() = context.context_tokens;
        *session.breakdown.lock().unwrap() = context.breakdown;
        *session.last_compaction_ts.lock().unwrap() = context.last_compaction_ts;
    }
    Ok(())
}

#[tauri::command]
pub fn chat_history_get(db: State<'_, Db>, project_path: String) -> AppResult<ChatHistory> {
    get_history(&db, &project_path)
}

pub(super) fn get_history(db: &Db, project_path: &str) -> AppResult<ChatHistory> {
    let path = clean_str(project_path);
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, title, updated_at FROM chat_history WHERE project_path = ?1 ORDER BY updated_at DESC, id DESC",
    )?;
    let entries = stmt
        .query_map([&path], |row| {
            Ok(ChatHistoryEntry {
                id: row.get(0)?,
                title: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let id: Option<String> = conn
        .query_row(
            "SELECT session_id FROM chat_active_sessions WHERE project_path = ?1",
            [&path],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let active = id.map(|id| read_snapshot(&conn, &path, &id)).transpose()?;
    Ok(ChatHistory { entries, active })
}

#[tauri::command]
pub fn chat_history_save(
    db: State<'_, Db>,
    project_path: String,
    session_id: String,
    title: String,
    state: Value,
) -> AppResult<ChatHistoryEntry> {
    save_history(&db, &project_path, session_id, title, state)
}

fn save_history(
    db: &Db,
    project_path: &str,
    session_id: String,
    title: String,
    state: Value,
) -> AppResult<ChatHistoryEntry> {
    let path = clean_str(project_path);
    let session = ensure_idle(&path)?;
    let context = session.map(|s| SavedContext {
        messages: s.agent.messages(),
        context_tokens: *s.context_tokens.lock().unwrap(),
        breakdown: *s.breakdown.lock().unwrap(),
        last_compaction_ts: *s.last_compaction_ts.lock().unwrap(),
    });
    let context = context
        .map(|c| serde_json::to_string(&c))
        .transpose()
        .map_err(json_error)?;
    let state = serde_json::to_string(&state).map_err(json_error)?;
    let entry = ChatHistoryEntry {
        id: session_id,
        title,
        updated_at: crate::time_util::now_ts(),
    };
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    // Agent 尚未重建时保留原上下文,避免查看历史后直接切换/新建导致上下文被抹掉。
    tx.execute(
        "INSERT INTO chat_history(project_path, id, title, updated_at, state, context)
         VALUES (?1, ?2, ?3, ?4, ?5, COALESCE(?6, ?7))
         ON CONFLICT(project_path, id) DO UPDATE SET title = excluded.title,
         updated_at = excluded.updated_at, state = excluded.state,
         context = COALESCE(?6, chat_history.context)",
        params![
            path,
            entry.id,
            entry.title,
            entry.updated_at,
            state,
            context,
            serde_json::to_string(&SavedContext::default()).map_err(json_error)?
        ],
    )?;
    set_active(&tx, &path, Some(&entry.id))?;
    tx.commit()?;
    Ok(entry)
}

#[tauri::command]
pub fn chat_history_select(
    db: State<'_, Db>,
    project_path: String,
    session_id: String,
) -> AppResult<ChatHistorySnapshot> {
    select_history(&db, &project_path, &session_id)
}

fn select_history(db: &Db, project_path: &str, session_id: &str) -> AppResult<ChatHistorySnapshot> {
    let path = clean_str(project_path);
    ensure_idle(&path)?;
    let conn = db.0.lock().unwrap();
    let snapshot = read_snapshot(&conn, &path, session_id)?;
    // 先确认历史存在且可反序列化,再切换,失败时原会话保持不变。
    set_active(&conn, &path, Some(session_id))?;
    chat_sessions().lock().unwrap().remove(&path);
    Ok(snapshot)
}

#[tauri::command]
pub fn chat_history_delete(
    db: State<'_, Db>,
    project_path: String,
    session_id: String,
) -> AppResult<()> {
    delete_history(&db, &project_path, &session_id)
}

fn delete_history(db: &Db, project_path: &str, session_id: &str) -> AppResult<()> {
    let path = clean_str(project_path);
    let deleting_active = {
        let conn = db.0.lock().unwrap();
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_active_sessions
             WHERE project_path = ?1 AND session_id = ?2)",
            params![path, session_id],
            |row| row.get(0),
        )?
    };
    // 删除非当前历史不打断正在回答的当前会话。
    if deleting_active {
        ensure_idle(&path)?;
    }
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    let deleting_active: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM chat_active_sessions
         WHERE project_path = ?1 AND session_id = ?2)",
        params![path, session_id],
        |row| row.get(0),
    )?;
    tx.execute(
        "DELETE FROM chat_history WHERE project_path = ?1 AND id = ?2",
        params![path, session_id],
    )?;
    if deleting_active {
        set_active(&tx, &path, None)?;
    }
    tx.commit()?;
    if deleting_active {
        chat_sessions().lock().unwrap().remove(&path);
    }
    Ok(())
}

// ── 无头 CLI 纯数据库读写核心(不依赖进程内 CHAT_SESSIONS / AppHandle) ──

/// 查询单个会话(含 GUI 时间线 `state`);不存在返回 Ok(None)。
pub(crate) fn query_session_snapshot(
    conn: &Connection,
    project_path: &str,
    session_id: &str,
) -> AppResult<Option<ChatHistorySnapshot>> {
    let row: Option<(String, i64, String)> = conn
        .query_row(
            "SELECT title, updated_at, state FROM chat_history WHERE project_path = ?1 AND id = ?2",
            params![clean_str(project_path), session_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    row.map(|(title, updated_at, state)| {
        Ok(ChatHistorySnapshot {
            entry: ChatHistoryEntry {
                id: session_id.to_string(),
                title,
                updated_at,
            },
            state: serde_json::from_str(&state).map_err(json_error)?,
        })
    })
    .transpose()
}

/// 读取可续聊的 Agent 上下文(`context` 列,经 GUI 同一 `deserialize_messages` 还原)。
pub(crate) fn load_session_context(
    conn: &Connection,
    project_path: &str,
    session_id: &str,
) -> AppResult<Option<SavedContext>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT context FROM chat_history WHERE project_path = ?1 AND id = ?2",
            params![clean_str(project_path), session_id],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|text| serde_json::from_str(&text).map_err(json_error))
        .transpose()
}

/// 列出项目下会话摘要(按更新时间倒序,与 GUI `get_history` 排序一致)。
pub(crate) fn list_session_summaries(
    db: &Db,
    project_path: &str,
    limit: usize,
) -> AppResult<Vec<ChatSessionSummary>> {
    let path = clean_str(project_path);
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT h.id, h.title, h.updated_at, h.state,
                EXISTS(SELECT 1 FROM chat_active_sessions a
                       WHERE a.project_path = h.project_path AND a.session_id = h.id)
         FROM chat_history h WHERE h.project_path = ?1
         ORDER BY h.updated_at DESC, h.id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![path, limit.min(i64::MAX as usize) as i64], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, bool>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (session_id, title, updated_at, state_raw, active) = row?;
        let state: Value = serde_json::from_str(&state_raw).unwrap_or(Value::Null);
        let messages = state.get("messages").and_then(Value::as_array);
        let message_count = messages.map_or(0, Vec::len);
        let created_at = messages
            .and_then(|list| list.first())
            .and_then(|first| first.get("createdAt"))
            .and_then(Value::as_i64);
        out.push(ChatSessionSummary {
            session_id,
            title,
            created_at,
            updated_at,
            message_count,
            active,
        });
    }
    Ok(out)
}

/// 按 session_id 查找所属项目路径(用于 `session-get` / `session-delete` 未传 `-p` 时定位)。
pub(crate) fn find_session_projects(conn: &Connection, session_id: &str) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT project_path FROM chat_history WHERE id = ?1 ORDER BY project_path",
    )?;
    let rows = stmt.query_map([session_id], |row| row.get::<_, String>(0))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

/// 原子写入单个会话的 GUI 时间线与 Agent 上下文(同事务更新活动会话指针,与 GUI `save_history` 同表同 schema)。
pub(crate) fn upsert_session_snapshot(
    db: &Db,
    project_path: &str,
    session_id: &str,
    title: &str,
    state: &Value,
    context: &SavedContext,
) -> AppResult<ChatHistoryEntry> {
    let path = clean_str(project_path);
    let state_raw = serde_json::to_string(state).map_err(json_error)?;
    let context_raw = serde_json::to_string(context).map_err(json_error)?;
    let entry = ChatHistoryEntry {
        id: session_id.to_string(),
        title: title.to_string(),
        updated_at: crate::time_util::now_ts(),
    };
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO chat_history(project_path, id, title, updated_at, state, context)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(project_path, id) DO UPDATE SET title = excluded.title,
         updated_at = excluded.updated_at, state = excluded.state,
         context = excluded.context",
        params![
            path,
            entry.id,
            entry.title,
            entry.updated_at,
            state_raw,
            context_raw
        ],
    )?;
    set_active(&tx, &path, Some(&entry.id))?;
    tx.commit()?;
    Ok(entry)
}

/// 原子删除单个会话;若删除的是该项目活动会话则清空活动指针(与 GUI `delete_history` 语义一致)。
/// 返回是否确有删除。
pub(crate) fn delete_session_row(db: &Db, project_path: &str, session_id: &str) -> AppResult<bool> {
    let path = clean_str(project_path);
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    let changed = tx.execute(
        "DELETE FROM chat_history WHERE project_path = ?1 AND id = ?2",
        params![path, session_id],
    )?;
    if changed == 0 {
        tx.commit()?;
        return Ok(false);
    }
    tx.execute(
        "UPDATE chat_active_sessions SET session_id = NULL WHERE project_path = ?1 AND session_id = ?2",
        params![path, session_id],
    )?;
    tx.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn database() -> Db {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        Db(Mutex::new(conn))
    }

    #[test]
    fn history_survives_new_session_and_is_project_scoped() {
        let db = database();
        let path = "C:/chat-history-tests/project";
        let state = json!({ "messages": [{"role": "user", "content": "hello"}] });
        save_history(&db, path, "one".into(), "hello".into(), state.clone()).unwrap();
        let history = get_history(&db, path).unwrap();
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.active.unwrap().state, state);
        assert!(get_history(&db, "C:/chat-history-tests/other")
            .unwrap()
            .entries
            .is_empty());
        clear_active(&db, path).unwrap();
        let history = get_history(&db, path).unwrap();
        assert!(history.active.is_none());
        assert_eq!(history.entries.len(), 1);
        assert_eq!(select_history(&db, path, "one").unwrap().state, state);
        assert_eq!(
            get_history(&db, path).unwrap().active.unwrap().entry.id,
            "one"
        );
        assert!(select_history(&db, path, "missing").is_err());
        assert_eq!(
            get_history(&db, path).unwrap().active.unwrap().entry.id,
            "one"
        );
    }

    #[test]
    fn deleting_history_preserves_non_active_selection_and_clears_last_active() {
        let db = database();
        let path = "C:/chat-history-tests/delete";
        save_history(&db, path, "one".into(), "first".into(), json!({})).unwrap();
        save_history(&db, path, "two".into(), "second".into(), json!({})).unwrap();
        select_history(&db, path, "one").unwrap();

        delete_history(&db, path, "two").unwrap();
        let history = get_history(&db, path).unwrap();
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].id, "one");
        assert_eq!(history.active.unwrap().entry.id, "one");

        delete_history(&db, path, "one").unwrap();
        let history = get_history(&db, path).unwrap();
        assert!(history.entries.is_empty());
        assert!(history.active.is_none());
    }

    #[test]
    fn deleting_history_is_project_scoped() {
        let db = database();
        let path = "C:/chat-history-tests/delete-scope";
        let other = "C:/chat-history-tests/delete-other";
        save_history(&db, path, "shared".into(), "first".into(), json!({})).unwrap();
        save_history(&db, other, "shared".into(), "other".into(), json!({})).unwrap();

        delete_history(&db, path, "shared").unwrap();
        assert!(get_history(&db, path).unwrap().entries.is_empty());
        let remaining = get_history(&db, other).unwrap();
        assert_eq!(remaining.entries.len(), 1);
        assert_eq!(remaining.active.unwrap().entry.id, "shared");
    }

    #[test]
    fn saving_loaded_history_without_agent_preserves_tool_and_compaction_context() {
        let db = database();
        let path = "C:/chat-history-tests/context";
        save_history(&db, path, "one".into(), "first".into(), json!({})).unwrap();
        let tool_result = serde_json::from_value(json!({
            "role": "toolResult", "toolCallId": "read-1", "toolName": "read_file",
            "content": [{"type": "text", "text": "file contents"}], "isError": false, "timestamp": 1,
        })).unwrap();
        let assistant = serde_json::from_value(json!({
            "role": "assistant", "api": "openai-completions", "provider": "test", "model": "test",
            "content": [{"type": "thinking", "thinking": "reasoning", "thinkingSignature": "opaque-signature"}],
            "usage": {}, "stopReason": "stop", "timestamp": 1,
        })).unwrap();
        let summary = serde_json::from_value(json!({
            "role": "compactionSummary", "summary": "keep this summary", "timestamp": 2,
        }))
        .unwrap();
        let context = SavedContext {
            messages: vec![
                AgentMessage::user_text("original", 1),
                AgentMessage::Message(TypedMessage::Assistant(assistant)),
                AgentMessage::Message(TypedMessage::ToolResult(tool_result)),
                AgentMessage::Custom(summary),
            ],
            context_tokens: 123,
            last_compaction_ts: 2,
            breakdown: Some(ChatContextBreakdown {
                system_prompt: 1,
                tools: 2,
                messages: 120,
            }),
        };
        let raw = serde_json::to_string(&context).unwrap();
        db.0.lock()
            .unwrap()
            .execute(
                "UPDATE chat_history SET context = ?1 WHERE project_path = ?2",
                params![raw, clean_str(path)],
            )
            .unwrap();
        save_history(
            &db,
            path,
            "one".into(),
            "first".into(),
            json!({"messages": []}),
        )
        .unwrap();
        let saved: String =
            db.0.lock()
                .unwrap()
                .query_row(
                    "SELECT context FROM chat_history WHERE project_path = ?1",
                    [clean_str(path)],
                    |r| r.get(0),
                )
                .unwrap();
        let restored: SavedContext = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.messages, context.messages);
        assert_eq!(restored.context_tokens, 123);
        assert_eq!(restored.last_compaction_ts, 2);
        assert_eq!(restored.breakdown.unwrap().tools, 2);
        assert_eq!(get_history(&db, path).unwrap().entries.len(), 1);
    }
}
