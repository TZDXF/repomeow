//! 通知渠道(飞书自定义机器人 webhook)的配置、投递与发送记录。
//!
//! - 渠道与订阅事件存 `notify_channels`,投递记录存 `notify_log`(仅保留最近若干条)
//! - 事件订阅:
//!   - `git_update`:「跟踪更新」在后台检查中快进拉取成功、且基线到 HEAD 有新增提交时触发
//!     (手动 pull / 本地提交 / 切分支 / 合并只推进基线,不推送)
//!   - `wiki_update`:Wiki 自动增量更新完成且确有页面更新时触发
//!   - `app_update`:应用自身检测到新版本时推送该版本更新日志(同版本只推一次)
//!   - `report`:定时日报/周报落库后触发;`test` 为设置页的测试发送
//! - 投递失败只写记录与 stderr,不影响报告生成与 Git 检查主流程
//! - webhook 地址与签名密钥都是凭据:不出现在错误串与投递记录里(见 `scrub`)

mod feishu;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::GitCommitInfo;

/// 项目代码更新事件(仅限「跟踪更新」在后台拉取到的更新)
pub(crate) const EVENT_GIT_UPDATE: &str = "git_update";
/// Wiki 自动增量更新完成事件
pub(crate) const EVENT_WIKI_UPDATE: &str = "wiki_update";
/// 应用自身新版本事件(附带该版本更新日志)
pub(crate) const EVENT_APP_UPDATE: &str = "app_update";
/// 日报/周报生成事件
pub(crate) const EVENT_REPORT: &str = "report";
/// 设置页测试发送(不参与订阅匹配)
const EVENT_TEST: &str = "test";
/// 渠道类型:飞书自定义机器人。后续扩展新渠道时在此枚举
const KIND_FEISHU: &str = "feishu";
/// 投递记录保留条数
const MAX_LOG_ROWS: usize = 200;
/// webhook 投递超时:后台通知不能长时间挂住调度/检查循环
const SEND_TIMEOUT_SECS: u64 = 15;
/// 新版本去重状态在 `notify_state` 的 key,值为最后推送过的版本号
const APP_UPDATE_STATE_KEY: &str = "app_update";
/// Wiki 更新消息里最多列出的页面标题数
const WIKI_UPDATE_PAGE_PREVIEW: usize = 8;

// ── 类型 ───────────────────────────────────────────────────────────────

/// 渠道完整配置(含密钥,仅后端使用)
#[derive(Debug, Clone)]
pub(crate) struct NotifyChannel {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub webhook_url: String,
    pub secret: String,
    pub enabled: bool,
    pub events: Vec<String>,
}

/// 返回给前端的渠道视图:密钥只给「是否已设置」与末 4 位预览,
/// 处理方式与 `git_accounts` 的 token 一致。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyChannelView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub webhook_url: String,
    pub secret_set: bool,
    pub secret_preview: String,
    pub enabled: bool,
    pub events: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 前端提交的渠道配置。`secret` 为空表示保留原有密钥,`clearSecret` 为 true 时清空。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyChannelInput {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    pub webhook_url: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub clear_secret: bool,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub events: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyLogItem {
    pub id: i64,
    pub channel_id: String,
    pub channel_name: String,
    pub event: String,
    pub ok: bool,
    pub http_status: Option<i64>,
    pub detail: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifySendResult {
    pub ok: bool,
    pub http_status: Option<i64>,
    /// 排障详情(已脱敏),成功时为 "success" 或飞书返回的 msg
    pub detail: String,
}

/// 「按需推送一次」类事件(如应用新版本)的返回:同版本已推过时 `sent = false`
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifySentResult {
    pub sent: bool,
}

/// 一条待投递的消息(标题 + 卡片标题色 + Markdown 正文)
#[derive(Debug, Clone)]
pub(crate) struct NotifyMessage {
    pub title: String,
    pub template: String,
    pub markdown: String,
}

fn default_kind() -> String {
    KIND_FEISHU.to_string()
}

fn default_enabled() -> bool {
    true
}

// ── 存储 ───────────────────────────────────────────────────────────────

const CHANNEL_COLS: &str =
    "id, name, kind, webhook_url, secret, enabled, events, created_at, updated_at";

fn map_channel_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(NotifyChannel, i64, i64)> {
    let events_json: String = row.get(6)?;
    Ok((
        NotifyChannel {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            webhook_url: row.get(3)?,
            secret: row.get(4)?,
            enabled: row.get::<_, i64>(5)? != 0,
            events: serde_json::from_str(&events_json).unwrap_or_default(),
        },
        row.get(7)?,
        row.get(8)?,
    ))
}

/// 读取全部渠道(含密钥),按创建顺序
pub(crate) fn list_channels(conn: &Connection) -> AppResult<Vec<(NotifyChannel, i64, i64)>> {
    let sql = format!("SELECT {CHANNEL_COLS} FROM notify_channels ORDER BY created_at, id");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], map_channel_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// 读取单个渠道;不存在返回 None
pub(crate) fn get_channel(conn: &Connection, id: &str) -> AppResult<Option<NotifyChannel>> {
    let sql = format!("SELECT {CHANNEL_COLS} FROM notify_channels WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id], map_channel_row)
        .optional()?
        .map(|(channel, _, _)| channel))
}

/// 渠道视图:密钥脱敏(仅末 4 位)
fn channel_view(channel: NotifyChannel, created_at: i64, updated_at: i64) -> NotifyChannelView {
    let chars: Vec<char> = channel.secret.chars().collect();
    let preview = if chars.is_empty() {
        String::new()
    } else {
        let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
        format!("****{tail}")
    };
    NotifyChannelView {
        id: channel.id,
        name: channel.name,
        kind: channel.kind,
        webhook_url: channel.webhook_url,
        secret_set: !chars.is_empty(),
        secret_preview: preview,
        enabled: channel.enabled,
        events: channel.events,
        created_at,
        updated_at,
    }
}

/// 渠道 webhook 地址校验:必须是 http(s) URL,且带非空 host。
/// 只接受 http(s),拒绝 file:// 等协议,避免通知模块变成任意请求出口。
pub(crate) fn validate_webhook_url(url: &str) -> AppResult<()> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Err(AppError::coded(
            ErrorCode::NotifyChannelInvalid,
            "empty url",
        ));
    }
    // scheme 按大小写不敏感匹配(browsers/其它工具常把 scheme 大写):与前端
    // `isValidWebhookUrl` 的规则保持一致,避免前端通过、后端拒绝。
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        Some(&trimmed["https://".len()..])
    } else if lower.starts_with("http://") {
        Some(&trimmed["http://".len()..])
    } else {
        None
    };
    let Some(rest) = rest else {
        return Err(AppError::coded(
            ErrorCode::NotifyChannelInvalid,
            trimmed.chars().take(32).collect::<String>(),
        ));
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() {
        return Err(AppError::coded(
            ErrorCode::NotifyChannelInvalid,
            trimmed.chars().take(32).collect::<String>(),
        ));
    }
    Ok(())
}

/// 全量覆盖写入渠道配置(设置页整表保存)。
///
/// 密钥语义与 `update_account` 一致:`secret` 为空表示保留原密钥,
/// `clear_secret` 为 true 表示显式清除。
pub(crate) fn write_channels(
    conn: &mut Connection,
    inputs: &[NotifyChannelInput],
) -> AppResult<()> {
    // 先校验全部条目,避免写一半再报错
    let mut seen: HashSet<String> = HashSet::new();
    for input in inputs {
        let id = input.id.trim();
        if id.is_empty() {
            return Err(AppError::coded(
                ErrorCode::NotifyChannelInvalid,
                "missing id",
            ));
        }
        if !seen.insert(id.to_string()) {
            return Err(AppError::coded(
                ErrorCode::NotifyChannelInvalid,
                format!("duplicate id: {id}"),
            ));
        }
        validate_webhook_url(&input.webhook_url)?;
        if input.kind.trim() != KIND_FEISHU {
            return Err(AppError::coded(
                ErrorCode::NotifyChannelInvalid,
                format!("unsupported kind: {}", input.kind.trim()),
            ));
        }
    }

    let existing: HashMap<String, String> = list_channels(conn)?
        .into_iter()
        .map(|(channel, _, _)| (channel.id, channel.secret))
        .collect();

    let tx = conn.transaction()?;
    let stale: Vec<String> = {
        let mut stmt = tx.prepare("SELECT id FROM notify_channels")?;
        let ids = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.into_iter().filter(|id| !seen.contains(id)).collect()
    };
    for id in stale {
        tx.execute("DELETE FROM notify_channels WHERE id = ?1", params![id])?;
    }

    let now = crate::time_util::now_ts();
    for input in inputs {
        let id = input.id.trim().to_string();
        let secret = if input.clear_secret {
            String::new()
        } else {
            let trimmed = input.secret.trim();
            if trimmed.is_empty() {
                existing.get(&id).cloned().unwrap_or_default()
            } else {
                trimmed.to_string()
            }
        };
        let name = if input.name.trim().is_empty() {
            KIND_FEISHU.to_string()
        } else {
            input.name.trim().to_string()
        };
        let events = normalize_events(&input.events);
        let events_json = serde_json::to_string(&events).unwrap_or_else(|_| "[]".to_string());
        let webhook_url = input.webhook_url.trim().to_string();
        if existing.contains_key(&id) {
            tx.execute(
                "UPDATE notify_channels SET name = ?1, kind = ?2, webhook_url = ?3, secret = ?4,
                     enabled = ?5, events = ?6, updated_at = ?7 WHERE id = ?8",
                params![
                    name,
                    KIND_FEISHU,
                    webhook_url,
                    secret,
                    i64::from(input.enabled),
                    events_json,
                    now,
                    id
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO notify_channels (id, name, kind, webhook_url, secret, enabled, events,
                     created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    name,
                    KIND_FEISHU,
                    webhook_url,
                    secret,
                    i64::from(input.enabled),
                    events_json,
                    now,
                    now
                ],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// 只保留已知事件类型并去重(顺序按常量表)
///
/// 前端新增的事件类型必须出现在这里:漏加会在保存渠道时被静默过滤掉,
/// 表现为「设置页勾选了但永远收不到」。
pub(crate) fn normalize_events(events: &[String]) -> Vec<String> {
    [
        EVENT_GIT_UPDATE,
        EVENT_WIKI_UPDATE,
        EVENT_APP_UPDATE,
        EVENT_REPORT,
    ]
    .into_iter()
    .filter(|known| events.iter().any(|event| event == known))
    .map(str::to_string)
    .collect()
}

pub(crate) fn insert_log(
    conn: &Connection,
    channel: &NotifyChannel,
    event: &str,
    result: &NotifySendResult,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO notify_log (channel_id, channel_name, event, ok, http_status, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            channel.id,
            channel.name,
            event,
            i64::from(result.ok),
            result.http_status,
            result.detail,
            crate::time_util::now_ts()
        ],
    )?;
    // 只保留最近 MAX_LOG_ROWS 条
    conn.execute(
        "DELETE FROM notify_log WHERE id NOT IN (
             SELECT id FROM notify_log ORDER BY id DESC LIMIT ?1
         )",
        params![MAX_LOG_ROWS as i64],
    )?;
    Ok(())
}

pub(crate) fn list_log(conn: &Connection, limit: usize) -> AppResult<Vec<NotifyLogItem>> {
    let limit = limit.clamp(1, MAX_LOG_ROWS) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, channel_id, channel_name, event, ok, http_status, detail, created_at
         FROM notify_log ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = stmt
        .query_map(params![limit], |row| {
            Ok(NotifyLogItem {
                id: row.get(0)?,
                channel_id: row.get(1)?,
                channel_name: row.get(2)?,
                event: row.get(3)?,
                ok: row.get::<_, i64>(4)? != 0,
                http_status: row.get(5)?,
                detail: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

// ── 命令 ───────────────────────────────────────────────────────────────

#[tauri::command]
pub fn list_notify_channels(db: State<'_, Db>) -> AppResult<Vec<NotifyChannelView>> {
    let conn = db.0.lock().unwrap();
    Ok(list_channels(&conn)?
        .into_iter()
        .map(|(channel, created_at, updated_at)| channel_view(channel, created_at, updated_at))
        .collect())
}

#[tauri::command]
pub fn save_notify_channels(
    db: State<'_, Db>,
    channels: Vec<NotifyChannelInput>,
) -> AppResult<Vec<NotifyChannelView>> {
    let mut conn = db.0.lock().unwrap();
    write_channels(&mut conn, &channels)?;
    Ok(list_channels(&conn)?
        .into_iter()
        .map(|(channel, created_at, updated_at)| channel_view(channel, created_at, updated_at))
        .collect())
}

/// 测试发送:用已保存的渠道配置发一条测试消息,结果写投递记录。
#[tauri::command]
pub async fn test_notify_channel(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> AppResult<NotifySendResult> {
    let channel = {
        let conn = db.0.lock().unwrap();
        get_channel(&conn, &id)?
            .ok_or_else(|| AppError::coded(ErrorCode::NotifyChannelNotFound, id.clone()))?
    };
    let language = crate::scheduler::load_language(&crate::workday::data_dir(&app));
    let message = test_message(&language, &channel.name);
    let result = send_message(&channel, &message).await;
    let conn = db.0.lock().unwrap();
    if let Err(error) = insert_log(&conn, &channel, EVENT_TEST, &result) {
        eprintln!("[notify] 测试发送记录写入失败: {error}");
    }
    drop(conn);
    if !result.ok {
        return Err(AppError::coded(
            ErrorCode::NotifySendFailed,
            result.detail.clone(),
        ));
    }
    Ok(result)
}

#[tauri::command]
pub fn list_notify_log(db: State<'_, Db>, limit: Option<usize>) -> AppResult<Vec<NotifyLogItem>> {
    let conn = db.0.lock().unwrap();
    list_log(&conn, limit.unwrap_or(20))
}

// ── 投递 ───────────────────────────────────────────────────────────────

/// 把凭据从对外文本里抹掉(reqwest 的错误串会包含 URL)
pub(crate) fn scrub(text: &str, channel: &NotifyChannel) -> String {
    let mut out = text.replace(&channel.webhook_url, "<webhook>");
    if let Some(token) = channel.webhook_url.trim_end_matches('/').rsplit('/').next() {
        if token.len() >= 8 {
            out = out.replace(token, "***");
        }
    }
    out
}

/// 构造 webhook 请求并投递(飞书自定义机器人)
pub(crate) async fn send_message(
    channel: &NotifyChannel,
    message: &NotifyMessage,
) -> NotifySendResult {
    if channel.kind != KIND_FEISHU {
        return NotifySendResult {
            ok: false,
            http_status: None,
            detail: format!("unsupported channel kind: {}", channel.kind),
        };
    }
    let payload = feishu::build_payload(&channel.secret, crate::time_util::now_ts(), message);
    let client = match reqwest::Client::builder()
        .user_agent("repomeow")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(SEND_TIMEOUT_SECS))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return NotifySendResult {
                ok: false,
                http_status: None,
                detail: scrub(&format!("build http client failed: {error}"), channel),
            }
        }
    };
    match client
        .post(&channel.webhook_url)
        .json(&payload)
        .send()
        .await
    {
        Ok(response) => {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            let mut result = feishu::parse_response(status, &body);
            result.detail = scrub(&result.detail, channel);
            result
        }
        Err(error) => NotifySendResult {
            ok: false,
            http_status: None,
            detail: scrub(&format!("request failed: {error}"), channel),
        },
    }
}

/// 事件分发:取启用且订阅了该事件的渠道逐个投递,并写投递记录。
/// 无渠道/全部失败都不算错误(通知是旁路,不能反过来打断主流程)。
pub(crate) async fn dispatch(
    app: &AppHandle,
    event: &str,
    message: NotifyMessage,
) -> AppResult<usize> {
    let channels: Vec<NotifyChannel> = {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        list_channels(&conn)?
            .into_iter()
            .map(|(channel, _, _)| channel)
            .filter(|channel| channel.enabled && channel.events.iter().any(|item| item == event))
            .collect()
    };
    let mut sent = 0;
    for channel in &channels {
        let result = send_message(channel, &message).await;
        if result.ok {
            sent += 1;
        } else {
            eprintln!(
                "[notify] 渠道「{}」投递失败({event}): {}",
                channel.name, result.detail
            );
        }
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        if let Err(error) = insert_log(&conn, channel, event, &result) {
            eprintln!("[notify] 投递记录写入失败: {error}");
        }
    }
    Ok(sent)
}

// ── 消息内容 ───────────────────────────────────────────────────────────

fn is_en(language: &str) -> bool {
    language == "en-US"
}

pub(crate) fn test_message(language: &str, channel_name: &str) -> NotifyMessage {
    if is_en(language) {
        NotifyMessage {
            title: "RepoMeow · test notification".into(),
            template: "grey".into(),
            markdown: format!(
                "This is a test message from RepoMeow for channel **{channel_name}**.\n\n\
                 If you can see it, the webhook and signature are configured correctly."
            ),
        }
    } else {
        NotifyMessage {
            title: "RepoMeow · 通知测试".into(),
            template: "grey".into(),
            markdown: format!(
                "这是 RepoMeow 为渠道 **{channel_name}** 发送的测试消息。\n\n\
                 看到这条消息说明 webhook 与签名配置正确。"
            ),
        }
    }
}

/// 项目代码更新消息:分支 / HEAD + 本次新增提交列表
pub(crate) fn git_update_message(
    language: &str,
    project_name: &str,
    branch: &str,
    head: &str,
    commits: &[GitCommitInfo],
) -> NotifyMessage {
    let short_head: String = head.chars().take(8).collect();
    let branch = if branch.is_empty() { "-" } else { branch };
    let mut lines: Vec<String> = Vec::new();
    if is_en(language) {
        lines.push(format!("**Branch** `{branch}` · **HEAD** `{short_head}`"));
        lines.push(String::new());
        lines.push("**New commits**".to_string());
    } else {
        lines.push(format!("**分支** `{branch}` · **HEAD** `{short_head}`"));
        lines.push(String::new());
        lines.push("**新增提交**".to_string());
    }
    for commit in commits.iter().take(5) {
        let short_hash: String = commit.hash.chars().take(8).collect();
        lines.push(format!(
            "- `{short_hash}` {} — {} ({})",
            commit.subject, commit.author, commit.date
        ));
    }
    NotifyMessage {
        title: if is_en(language) {
            format!("📦 {project_name} code updated")
        } else {
            format!("📦 {project_name} 代码更新")
        },
        template: "green".into(),
        markdown: lines.join("\n"),
    }
}

/// Wiki 自动增量更新完成消息:项目名 + 更新页数 + 前若干页标题
pub(crate) fn wiki_update_message(
    language: &str,
    project_name: &str,
    pages: &[String],
) -> NotifyMessage {
    let count = pages.len();
    let mut lines: Vec<String> = Vec::new();
    if is_en(language) {
        lines.push(format!("**Pages updated** {count}"));
    } else {
        lines.push(format!("**更新页数** {count}"));
    }
    lines.push(String::new());
    let preview = pages.len().min(WIKI_UPDATE_PAGE_PREVIEW);
    for page in pages.iter().take(preview) {
        lines.push(format!("- {page}"));
    }
    if count > preview {
        if is_en(language) {
            lines.push(format!("- …and {} more", count - preview));
        } else {
            lines.push(format!("- ……另有 {} 页", count - preview));
        }
    }
    NotifyMessage {
        title: if is_en(language) {
            format!("📚 {project_name} wiki updated")
        } else {
            format!("📚 {project_name} Wiki 已更新")
        },
        template: "turquoise".into(),
        markdown: lines.join("\n"),
    }
}

/// 应用自身新版本消息:旧→新版本号 + 该版本更新日志
///
/// 更新日志的长度截断统一由 `feishu::truncate_markdown` 做,这里不再自己截。
pub(crate) fn app_update_message(
    language: &str,
    version: &str,
    current_version: &str,
    notes: &str,
) -> NotifyMessage {
    let from = if current_version.trim().is_empty() {
        "-"
    } else {
        current_version.trim()
    };
    let notes = notes.trim();
    let mut lines: Vec<String> = Vec::new();
    if is_en(language) {
        lines.push(format!("**Version** {from} → {version}"));
        lines.push(String::new());
        if !notes.is_empty() {
            lines.push("**Release notes**".to_string());
            lines.push(String::new());
            lines.push(notes.to_string());
        }
    } else {
        lines.push(format!("**版本** {from} → {version}"));
        lines.push(String::new());
        if !notes.is_empty() {
            lines.push("**更新日志**".to_string());
            lines.push(String::new());
            lines.push(notes.to_string());
        }
    }
    if notes.is_empty() {
        if is_en(language) {
            lines.push("This release has no release notes.".to_string());
        } else {
            lines.push("该版本未提供更新日志。".to_string());
        }
    }
    NotifyMessage {
        title: if is_en(language) {
            format!("🚀 RepoMeow {version} released")
        } else {
            format!("🚀 RepoMeow {version} 已发布")
        },
        template: "violet".into(),
        markdown: lines.join("\n"),
    }
}

/// 日报/周报消息:任务名 + 覆盖区间 + 项目 + 报告正文
pub(crate) fn report_message(
    language: &str,
    schedule_name: &str,
    range_label: &str,
    project_names: &[String],
    result: &str,
) -> NotifyMessage {
    let projects = project_names.join("、");
    let mut lines: Vec<String> = Vec::new();
    if is_en(language) {
        lines.push(format!("**Range** {range_label}"));
        if !projects.is_empty() {
            lines.push(format!("**Projects** {projects}"));
        }
    } else {
        lines.push(format!("**区间** {range_label}"));
        if !projects.is_empty() {
            lines.push(format!("**项目** {projects}"));
        }
    }
    lines.push(String::new());
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push(result.trim().to_string());
    NotifyMessage {
        title: format!("📝 {schedule_name}"),
        template: "blue".into(),
        markdown: lines.join("\n"),
    }
}

// ── 代码更新事件 ───────────────────────────────────────────────────────

/// 项目 HEAD 基线的 key(`notify_state` 表),按归一化路径隔离。
fn pushed_head_key(path: &str) -> String {
    format!("head:{}", crate::path_util::clean_str(path))
}

/// 读取 `notify_state` 里的一个键值。
///
/// 读失败(如旧库缺 `notify_state` 表)按「没有记录」处理并记日志:通知是旁路功能,
/// 不能让一次 schema 意外把它变成永久静默失效。
fn load_state(conn: &Connection, key: &str) -> Option<String> {
    match conn
        .query_row(
            "SELECT value FROM notify_state WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(error) => {
            eprintln!("[notify] 读取通知状态失败({key}),按无记录处理: {error}");
            None
        }
    }
}

fn store_state(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO notify_state (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, crate::time_util::now_ts()],
    )?;
    Ok(())
}

/// 读取上次已推送(或上次观察)的 HEAD
pub(crate) fn load_pushed_head(conn: &Connection, path: &str) -> Option<String> {
    load_state(conn, &pushed_head_key(path))
}

/// 记录当前 HEAD 为基线(无新提交时也推进,避免下一次把同一批提交当成新增)
pub(crate) fn store_pushed_head(conn: &Connection, path: &str, head: &str) -> AppResult<()> {
    store_state(conn, &pushed_head_key(path), head)
}

/// 代码更新通知的决策(纯函数,不依赖 AppHandle,便于钉住「播种 vs 推送」顺序)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitUpdateDecision {
    /// 没有基线:只记录当前 HEAD 作为基线,不推送(存量提交不算更新)
    Seed,
    /// 基线就是当前 HEAD:没有变化
    Unchanged,
    /// 有基线且不同:需要比较「基线 → 当前 HEAD」的差集,差集非空才推送
    Compare,
}

/// 决策顺序:先看有没有基线,再看是否同一 HEAD。
/// 播种必须发生在「首次观察」而不是「首次 HEAD 变化」,否则每个项目的第一次
/// 真实更新会被当成播种吞掉(见 F4):观察入口(`emit_project_changed`)每次都会
/// 调用 `seed_head_baseline`,所以这里正常路径只会返回 Unchanged / Compare。
pub(crate) fn decide_git_update(previous: Option<&str>, head: &str) -> GitUpdateDecision {
    match previous {
        None => GitUpdateDecision::Seed,
        Some(previous) if previous == head => GitUpdateDecision::Unchanged,
        Some(_) => GitUpdateDecision::Compare,
    }
}

/// 无条件把基线对齐到当前 HEAD(首次观察且基线落后时用来吃掉「关闭期间不可辨区间」)
pub(crate) fn store_head_baseline(app: &AppHandle, path: &str, head: &str) {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    if let Err(error) = store_pushed_head(&conn, path, head) {
        eprintln!("[notify] 对齐 HEAD 基线失败({path}): {error}");
    }
}

/// 读取某路径当前持久化的 HEAD 基线(给 `status_monitor` 判断基线是否落后)
pub(crate) fn load_pushed_head_for(app: &AppHandle, path: &str) -> Option<String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    load_pushed_head(&conn, path)
}

/// 每次 Git 检查都调用:没有基线就以当前 HEAD 播种(与是否有 HEAD 变化无关)。
///
/// 这样「项目被观察过一次」就有基线,第一次真实更新(拉取/本地提交)能正常差集推送;
/// 应用重启后首次观察同样只播种不推送,避免把存量提交误报成更新。
pub(crate) fn seed_head_baseline(app: &AppHandle, path: &str, head: &str) {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    if load_pushed_head(&conn, path).is_some() {
        return;
    }
    if let Err(error) = store_pushed_head(&conn, path, head) {
        eprintln!("[notify] 播种 HEAD 基线失败({path}): {error}");
    }
}

/// 观察到一次 HEAD 变化后的动作(纯函数,便于钉住推送策略,不依赖 AppHandle)。
/// 动作语义:`AdvanceBaseline` = 只推进基线(用户自己的操作 / 首次观察时基线落后)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitUpdateAction {
    /// 首次观察:只播种基线
    Seed,
    /// 同一 HEAD:什么也不做
    None,
    /// 用户自己操作(手动 pull/本地提交/切分支/合并)或首次观察时基线落后:只推进基线,不推送
    AdvanceBaseline,
    /// 「跟踪更新」在后台拉取成功:推进基线并推送新增提交
    PushAndAdvance,
}

/// 推送策略:`allow_push` 必须由调用方按「本次是不是跟踪更新在已观察过的项目上
/// 拉取成功带来的变化」算好——不能退化成看项目 `auto_pull` 开关(开关开着但本次
/// 没拉取到东西时同样不推),也不能只看 `head_changed`。
pub(crate) fn plan_git_update(
    previous: Option<&str>,
    head: &str,
    allow_push: bool,
) -> GitUpdateAction {
    match decide_git_update(previous, head) {
        GitUpdateDecision::Seed => GitUpdateAction::Seed,
        GitUpdateDecision::Unchanged => GitUpdateAction::None,
        GitUpdateDecision::Compare if !allow_push => GitUpdateAction::AdvanceBaseline,
        GitUpdateDecision::Compare => GitUpdateAction::PushAndAdvance,
    }
}

/// Git 检查发现 HEAD 变化后派发代码更新通知(异步,不阻塞检查循环)。
///
/// 「代码更新」的判定不看 `head_changed`(那个标志给前端做「首见即刷新」,重启后
/// 首次观察、切分支也会为真),而是与持久化的「上次已推送 HEAD」比较:
/// - 没有基线(首次观察 / 重启后首次观察)→ 只播种基线,不推送;
/// - `allow_push == false`(手动 pull / 本地提交 / 切分支 / 合并)→ 只推进基线,不推送;
/// - `allow_push == true`(跟踪更新在后台快进拉取成功)且基线是当前 HEAD 的祖先 →
///   推送新增提交差集;
/// - 切分支、强推改写历史(基线不是祖先)→ 不推送;无新增提交同样不推。
///
/// 无论是否推送,都推进基线到当前 HEAD:否则切分支后基线永远停在旧分支,
/// 新分支上真实的新提交会一直被判成「非后代」而永远不推。
pub(crate) fn spawn_git_update(
    app: &AppHandle,
    name: &str,
    path: &str,
    branch: Option<&str>,
    head: &str,
    allow_push: bool,
) {
    // 同步读写 SQLite 基线(短促,不跨 await)
    let previous = {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        load_pushed_head(&conn, path)
    };
    match plan_git_update(previous.as_deref(), head, allow_push) {
        // 首次观察播种;用户自己操作带来的变化只推进基线——两者都不推送
        GitUpdateAction::Seed | GitUpdateAction::AdvanceBaseline => {
            let db = app.state::<Db>();
            let conn = db.0.lock().unwrap();
            if let Err(error) = store_pushed_head(&conn, path, head) {
                eprintln!("[notify] 推进 HEAD 基线失败({path}): {error}");
            }
            return;
        }
        GitUpdateAction::None => return,
        GitUpdateAction::PushAndAdvance => {}
    }
    let Some(previous) = previous else {
        return;
    };

    let app = app.clone();
    let name = name.to_string();
    let path = path.to_string();
    let branch = branch.unwrap_or_default().to_string();
    let head = head.to_string();
    let data_dir = crate::workday::data_dir(&app);
    tauri::async_runtime::spawn(async move {
        // 只取「基线 → 当前 HEAD」之间的新增提交;切分支/改写历史返回 None
        let diff = tokio::task::spawn_blocking({
            let path = path.clone();
            let previous = previous.clone();
            let head = head.clone();
            move || crate::commands::git::run_git_log_since_head(&path, &previous, &head, 5)
        })
        .await
        .ok();
        let commits = match diff {
            Some(Ok(Some(commits))) if !commits.is_empty() => Some(commits),
            Some(Ok(Some(_))) => None,
            Some(Ok(None)) => {
                eprintln!("[notify] {path}: HEAD {head} 不是基线的后代(切分支或改写历史),跳过推送");
                None
            }
            Some(Err(error)) => {
                eprintln!("[notify] {path}: 读取新增提交失败: {error}");
                None
            }
            None => {
                eprintln!("[notify] {path}: 读取新增提交的任务异常退出,跳过推送");
                None
            }
        };
        if let Some(commits) = commits {
            let language = crate::scheduler::load_language(&data_dir);
            let message = git_update_message(&language, &name, &branch, &head, &commits);
            if let Err(error) = dispatch(&app, EVENT_GIT_UPDATE, message).await {
                eprintln!("[notify] 代码更新通知派发失败: {error}");
            }
        }
        // 推进基线(推送成功与否都推进,避免同一批提交反复尝试)
        if let Some(db) = app.try_state::<Db>() {
            let conn = db.0.lock().unwrap();
            if let Err(error) = store_pushed_head(&conn, &path, &head) {
                eprintln!("[notify] 写入 HEAD 基线失败({path}): {error}");
            }
        }
    });
}

/// 新版本是否需要推送(纯函数):同版本已推过就跳过
pub(crate) fn should_push_app_update(previous: Option<&str>, version: &str) -> bool {
    previous != Some(version)
}

/// 版本号去重的落库规则:只在**真的投出去**时才记录版本号。
///
/// 0 个渠道命中(存量渠道默认不订阅 `app_update`)或全部渠道失败时都不落状态,
/// 否则用户随后开启订阅就再也收不到当前版本的通知。代价是渠道全挂时每次检查
/// 都会重试一次——通知本就是旁路,失败会写入 `notify_log`,可接受。
fn record_app_update_version(conn: &Connection, version: &str, sent: bool) -> AppResult<()> {
    if !sent {
        return Ok(());
    }
    store_state(conn, APP_UPDATE_STATE_KEY, version)
}

/// Wiki 自动增量更新完成后派发通知(无更新页调用方不应调用,这里再兜一次底)
pub(crate) async fn notify_wiki_update(app: &AppHandle, project_name: &str, pages: &[String]) {
    if pages.is_empty() {
        return;
    }
    let data_dir = crate::workday::data_dir(app);
    let language = crate::scheduler::load_language(&data_dir);
    let message = wiki_update_message(&language, project_name, pages);
    if let Err(error) = dispatch(app, EVENT_WIKI_UPDATE, message).await {
        eprintln!("[notify] Wiki 更新通知派发失败: {error}");
    }
}

/// 应用自身检测到新版本时推送该版本的更新日志(前后端唯一入口)。
///
/// 去重靠 `notify_state` 的 `app_update` 键(值为最后推送过的版本号):每小时静默检查、
/// 手动检查与重启都不会重复推送同一版本。
#[tauri::command]
pub async fn notify_app_update(
    app: AppHandle,
    db: State<'_, Db>,
    version: String,
    current_version: String,
    notes: String,
) -> AppResult<NotifySentResult> {
    let version = version.trim().to_string();
    // 版本号为空时不推:无法去重,也可能只是前端拿到了不完整数据
    if version.is_empty() {
        return Ok(NotifySentResult { sent: false });
    }
    {
        let conn = db.0.lock().unwrap();
        if !should_push_app_update(load_state(&conn, APP_UPDATE_STATE_KEY).as_deref(), &version) {
            return Ok(NotifySentResult { sent: false });
        }
    }
    let data_dir = crate::workday::data_dir(&app);
    let language = crate::scheduler::load_language(&data_dir);
    let message = app_update_message(&language, &version, &current_version, &notes);
    let sent = match dispatch(&app, EVENT_APP_UPDATE, message).await {
        Ok(sent) => sent > 0,
        Err(error) => {
            eprintln!("[notify] 新版本通知派发失败: {error}");
            false
        }
    };
    // 只在真的投递成功时记下版本号(见 `record_app_update_version` 的权衡说明)
    {
        let conn = db.0.lock().unwrap();
        if let Err(error) = record_app_update_version(&conn, &version, sent) {
            eprintln!("[notify] 记录已推送版本失败: {error}");
        }
    }
    Ok(NotifySentResult { sent })
}

/// 定时报告生成后派发日报/周报通知(在 scheduler 里 await,写清投递记录)
pub(crate) async fn notify_report(
    app: &AppHandle,
    schedule_name: &str,
    range_label: &str,
    project_names: &[String],
    result: &str,
) {
    let data_dir = crate::workday::data_dir(app);
    let language = crate::scheduler::load_language(&data_dir);
    let message = report_message(&language, schedule_name, range_label, project_names, result);
    if let Err(error) = dispatch(app, EVENT_REPORT, message).await {
        eprintln!("[notify] 报告通知派发失败: {error}");
    }
}
