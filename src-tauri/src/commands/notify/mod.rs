//! 通知渠道的配置、投递与发送记录。
//!
//! - 渠道与订阅事件存 `notify_channels`,投递记录存 `notify_log`(仅保留最近若干条)
//! - 事件订阅:
//!   - `git_update`:「跟踪更新」在后台检查中快进拉取成功、且基线到 HEAD 有新增提交时触发
//!     (手动 pull / 本地提交 / 切分支 / 合并只推进基线,不推送)
//!   - `wiki_update`:Wiki 自动增量更新完成且确有页面更新时触发
//!   - `app_update`:应用自身检测到新版本时推送该版本更新日志(同版本只推一次)
//!   - `report`:定时日报/周报或 CLI 手动写入(`history-create`)落库后触发;`test` 为设置页的测试发送
//! - 投递失败只写记录与 stderr,不影响报告生成与 Git 检查主流程
//! - webhook 地址、签名密钥与 body 内的 token 都是凭据:不出现在错误串与投递记录里
//!   (见 `scrub`)
//!
//! 本模块只负责「取渠道 → build_request → 发 HTTP → parse_response → 脱敏 → 落库」;
//! 每种渠道的请求形状与成功判据在各自的子模块里(纯函数,便于单测):
//! - `feishu`(飞书自定义机器人)
//! - `webhook_bots`(企业微信 / 钉钉 / Slack / Discord / 自定义 Webhook)
//! - `relay`(Server酱 / PushPlus / WxPusher / Qmsg酱)
//! - `push_services`(Telegram / Bark / ntfy / Gotify)
//! - `onebot`(OneBot v11 自建实现)

mod dispatch_core;
mod feishu;
mod onebot;
mod push_services;
mod relay;
mod webhook_bots;

#[cfg(test)]
mod tests;

pub(crate) use dispatch_core::{dispatch_for_db, notify_report_for_db};

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
/// 可订阅的事件，按展示顺序排列
pub(crate) const EVENTS: [&str; 4] = [
    EVENT_GIT_UPDATE,
    EVENT_WIKI_UPDATE,
    EVENT_APP_UPDATE,
    EVENT_REPORT,
];
/// 投递记录保留条数
const MAX_LOG_ROWS: usize = 200;
/// webhook 投递超时:后台通知不能长时间挂住调度/检查循环
const SEND_TIMEOUT_SECS: u64 = 15;
/// 新版本去重状态在 `notify_state` 的 key,值为最后推送过的版本号
const APP_UPDATE_STATE_KEY: &str = "app_update";
/// Wiki 更新消息里最多列出的页面标题数
const WIKI_UPDATE_PAGE_PREVIEW: usize = 8;
/// 投递失败时写进 detail 的响应体摘要长度上限
pub(crate) const MAX_BODY_SUMMARY_CHARS: usize = 200;
/// 正文截断提示(中英双语:通知正文的语言由调度侧决定,这里不额外传 language)
pub(crate) const TRUNCATION_SUFFIX: &str =
    "\n\n…(内容过长已截断，完整内容请在 RepoMeow 内查看)\n…(truncated, open RepoMeow for the full content)";

// ── 渠道类型 ───────────────────────────────────────────────────────────

/// 通知渠道类型。新增渠道时只需在此枚举 + `ALL` 清单 + `as_str` 增加一项,
/// 编译器会提示 `build_request` / `parse_response` / 校验 / 上限表未覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ChannelKind {
    /// 飞书自定义机器人
    Feishu,
    /// 企业微信群机器人
    Wecom,
    /// 钉钉自定义机器人
    Dingtalk,
    /// 微信(第三方中继:Server酱 / PushPlus / WxPusher)
    Wechat,
    /// QQ(自建 OneBot v11 / Qmsg酱中继)
    Qq,
    /// Telegram Bot
    Telegram,
    /// Slack Incoming Webhook
    Slack,
    /// Discord Webhook
    Discord,
    /// Bark(iOS)
    Bark,
    /// ntfy
    Ntfy,
    /// Gotify
    Gotify,
    /// 自定义 Webhook(通用兜底)
    Generic,
}

impl ChannelKind {
    /// 全部合法 kind(白名单与「覆盖完整性」单测共用)
    pub(crate) const ALL: [ChannelKind; 12] = [
        ChannelKind::Feishu,
        ChannelKind::Wecom,
        ChannelKind::Dingtalk,
        ChannelKind::Wechat,
        ChannelKind::Qq,
        ChannelKind::Telegram,
        ChannelKind::Slack,
        ChannelKind::Discord,
        ChannelKind::Bark,
        ChannelKind::Ntfy,
        ChannelKind::Gotify,
        ChannelKind::Generic,
    ];

    /// 存库与视图使用的字符串标识(与迁移 013 的默认值 `feishu` 一致)
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ChannelKind::Feishu => "feishu",
            ChannelKind::Wecom => "wecom",
            ChannelKind::Dingtalk => "dingtalk",
            ChannelKind::Wechat => "wechat",
            ChannelKind::Qq => "qq",
            ChannelKind::Telegram => "telegram",
            ChannelKind::Slack => "slack",
            ChannelKind::Discord => "discord",
            ChannelKind::Bark => "bark",
            ChannelKind::Ntfy => "ntfy",
            ChannelKind::Gotify => "gotify",
            ChannelKind::Generic => "generic",
        }
    }

    /// 由字符串解析(大小写不敏感);未知 kind 返回 None,由调用方报 invalid
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == normalized)
    }

    /// 该 kind 是否必须由用户填写 webhook 地址
    /// (固定端点的中继/推送服务只需要凭据,webhook 归一为空串)
    pub(crate) fn webhook_required(self) -> bool {
        matches!(
            self,
            ChannelKind::Feishu
                | ChannelKind::Wecom
                | ChannelKind::Dingtalk
                | ChannelKind::Slack
                | ChannelKind::Discord
                | ChannelKind::Generic
        )
    }

    /// 该 kind 的 `options` 白名单 key
    pub(crate) fn option_keys(self) -> &'static [&'static str] {
        match self {
            ChannelKind::Wechat => &["provider", "uids"],
            ChannelKind::Qq => &["provider", "targetType", "targetId"],
            ChannelKind::Telegram => &["chatId"],
            ChannelKind::Ntfy => &["server", "topic"],
            ChannelKind::Gotify => &["server"],
            _ => &[],
        }
    }
}

// ── 类型 ───────────────────────────────────────────────────────────────

/// 渠道完整配置(含密钥,仅后端使用)
#[derive(Debug, Clone)]
pub(crate) struct NotifyChannel {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub webhook_url: String,
    pub secret: String,
    /// 非敏感配置(provider / targetId / topic / server / chatId 等)
    pub options: HashMap<String, String>,
    pub enabled: bool,
    pub events: Vec<String>,
}

impl NotifyChannel {
    /// 解析 kind;存库值只来自 `write_channels` 的白名单,未知值按不可投递处理
    pub(crate) fn kind(&self) -> Option<ChannelKind> {
        ChannelKind::parse(&self.kind)
    }

    pub(crate) fn option(&self, key: &str) -> &str {
        self.options.get(key).map(String::as_str).unwrap_or("")
    }
}

/// 返回给前端的渠道视图:密钥只给「是否已设置」与末 4 位预览,
/// 处理方式与 `git_accounts` 的 token 一致。`options` 不是凭据,完整回显。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyChannelView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub webhook_url: String,
    pub secret_set: bool,
    pub secret_preview: String,
    pub options: HashMap<String, String>,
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
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub clear_secret: bool,
    #[serde(default)]
    pub options: HashMap<String, String>,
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
    /// 排障详情(已脱敏),成功时为 "success" 或渠道返回的 msg
    pub detail: String,
}

/// 「按需推送一次」类事件(如应用新版本)的返回:同版本已推过时 `sent = false`
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifySentResult {
    pub sent: bool,
}

/// 一条待投递的消息(标题 + 卡片标题色 + Markdown 正文 + 事件名)
#[derive(Debug, Clone)]
pub(crate) struct NotifyMessage {
    pub title: String,
    pub template: String,
    pub markdown: String,
    /// 投递事件名(`generic` 渠道会把它放进请求体的 `event` 字段)
    pub event: String,
}

/// 请求体形态:JSON / 表单(urlencoded) / 纯文本
#[derive(Debug, Clone)]
pub(crate) enum RequestBody {
    Json(Value),
    Form(String),
    Text(String),
}

/// 渠道无关的请求描述:`mod.rs` 只管把它变成一次 HTTP 调用
#[derive(Debug, Clone)]
pub(crate) struct BuiltRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: RequestBody,
}

fn default_kind() -> String {
    ChannelKind::Feishu.as_str().to_string()
}

fn default_enabled() -> bool {
    true
}

// ── 存储 ───────────────────────────────────────────────────────────────

const CHANNEL_COLS: &str =
    "id, name, kind, webhook_url, secret, options, enabled, events, created_at, updated_at";

fn map_channel_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(NotifyChannel, i64, i64)> {
    let events_json: String = row.get(7)?;
    let options_json: String = row.get(5)?;
    Ok((
        NotifyChannel {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            webhook_url: row.get(3)?,
            secret: row.get(4)?,
            options: serde_json::from_str(&options_json).unwrap_or_default(),
            enabled: row.get::<_, i64>(6)? != 0,
            events: {
                let raw: Vec<String> = serde_json::from_str(&events_json).unwrap_or_default();
                normalize_events(&raw)
            },
        },
        row.get(8)?,
        row.get(9)?,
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
        options: channel.options,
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

/// 单条渠道的归一化结果(校验通过后写库用)
struct ValidatedChannel {
    kind: ChannelKind,
    webhook_url: String,
    options: HashMap<String, String>,
    secret: String,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::coded(ErrorCode::NotifyChannelInvalid, message)
}

/// `options` 归一:只保留该 kind 的白名单 key,值 trim;
/// `provider` / `targetType` 大小写归一,`uids` 按逗号/空白分隔去重,server 去掉尾部分隔符。
pub(crate) fn normalize_options(
    kind: ChannelKind,
    raw: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    for key in kind.option_keys() {
        let Some(value) = raw.get(*key) else {
            continue;
        };
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = match *key {
            "provider" | "targetType" => trimmed.to_ascii_lowercase(),
            "uids" => normalize_uids(trimmed),
            "server" => trimmed.trim_end_matches('/').to_string(),
            _ => trimmed.to_string(),
        };
        if !normalized.is_empty() {
            out.insert((*key).to_string(), normalized);
        }
    }
    out
}

/// WxPusher 的 uids:逗号/分号/空白分隔,去重(保持首次出现顺序)
fn normalize_uids(value: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for piece in value.split([',', ';', ' ', '\t', '\n', '\r']) {
        let uid = piece.trim();
        if !uid.is_empty() && !seen.contains(&uid) {
            seen.push(uid);
        }
    }
    seen.join(",")
}

fn is_digits(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit())
}

/// 按 kind 分派校验与归一。
///
/// 规则与前端 `src/lib/notify.ts::validateChannel` 一一对应:
/// - 需要用户 URL 的 kind 走 `validate_webhook_url`;固定端点的 kind 忽略用户填的地址(存空串)
/// - 必填 options 缺失 / 取值非法一律 `NotifyChannelInvalid`
/// - 必填凭据(中继与推送服务)在「本次填写为空且没有已存密钥」时报错
fn validate_channel(
    input: &NotifyChannelInput,
    effective_secret: &str,
) -> AppResult<ValidatedChannel> {
    let raw_kind = input.kind.trim();
    let kind = ChannelKind::parse(raw_kind).ok_or_else(|| {
        invalid(format!(
            "unsupported kind: {}",
            raw_kind.chars().take(32).collect::<String>()
        ))
    })?;
    let options = normalize_options(kind, &input.options);
    let webhook = input.webhook_url.trim().to_string();
    let provider = options.get("provider").map(String::as_str).unwrap_or("");

    // webhook:固定端点的 kind 一律归一为空(用户填了也不投递到那里,避免误配)
    let webhook_url = if kind == ChannelKind::Qq {
        if provider == "onebot" {
            validate_webhook_url(&webhook)?;
            webhook
        } else {
            String::new()
        }
    } else if kind.webhook_required() {
        validate_webhook_url(&webhook)?;
        webhook
    } else {
        String::new()
    };

    match kind {
        ChannelKind::Wechat => {
            if !relay::wechat::PROVIDERS.contains(&provider) {
                return Err(invalid(
                    "wechat provider must be one of serverchan/pushplus/wxpusher",
                ));
            }
            if provider == "wxpusher"
                && options
                    .get("uids")
                    .map(String::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                return Err(invalid(
                    "wechat provider wxpusher requires at least one uid",
                ));
            }
            // 三种中继都靠 SendKey/token 投递,没有凭据必然失败
            if effective_secret.trim().is_empty() {
                return Err(invalid("credential is required for kind wechat"));
            }
        }
        ChannelKind::Qq => {
            if !onebot::PROVIDERS.contains(&provider) {
                return Err(invalid("qq provider must be one of onebot/qmsg"));
            }
            let target_type = options.get("targetType").map(String::as_str).unwrap_or("");
            let target_id = options.get("targetId").map(String::as_str).unwrap_or("");
            if provider == "onebot" {
                if !onebot::TARGET_TYPES.contains(&target_type) {
                    return Err(invalid("qq targetType must be group or private"));
                }
                // OneBot 的群号/QQ 号必须为数字;qmsg 的 targetId 可空(= 默认接收者)
                if !is_digits(target_id) {
                    return Err(invalid("qq targetId must be a number"));
                }
            } else {
                if !target_id.is_empty() && !is_digits(target_id) {
                    return Err(invalid("qq targetId must be a number"));
                }
                // Qmsg酱用 key 投递;OneBot 的 access token 可选(自建常不开鉴权)
                if effective_secret.trim().is_empty() {
                    return Err(invalid("credential is required for qq provider qmsg"));
                }
            }
        }
        ChannelKind::Telegram => {
            if options
                .get("chatId")
                .map(String::as_str)
                .unwrap_or("")
                .is_empty()
            {
                return Err(invalid("telegram chatId is required"));
            }
        }
        ChannelKind::Ntfy => {
            if options
                .get("topic")
                .map(String::as_str)
                .unwrap_or("")
                .is_empty()
            {
                return Err(invalid("ntfy topic is required"));
            }
            if let Some(server) = options.get("server") {
                validate_webhook_url(server)?;
            }
        }
        ChannelKind::Gotify => {
            let server = options.get("server").map(String::as_str).unwrap_or("");
            if server.is_empty() {
                return Err(invalid("gotify server is required"));
            }
            validate_webhook_url(server)?;
        }
        _ => {}
    }

    // 必填凭据:Bark / Telegram / Gotify 没有凭据就无法投递(留空=保留原密钥时
    // effective_secret 非空)。微信与 QQ 的凭据要求在各自分支里判定。
    let secret_required = matches!(
        kind,
        ChannelKind::Bark | ChannelKind::Telegram | ChannelKind::Gotify
    );
    if secret_required && effective_secret.trim().is_empty() {
        return Err(invalid(format!(
            "credential is required for kind {}",
            kind.as_str()
        )));
    }

    Ok(ValidatedChannel {
        kind,
        webhook_url,
        options,
        secret: effective_secret.trim().to_string(),
    })
}

/// 全量覆盖写入渠道配置(设置页整表保存)。
///
/// 密钥语义与 `update_account` 一致:`secret` 为空表示保留原密钥,
/// `clear_secret` 为 true 表示显式清除。
///
/// 不变量(服务端强制,不只靠前端):**kind 变了就不继承旧凭据**。
/// 不同渠道的凭据互不相容(飞书签名密钥当成 telegram bot token 只会在投递时报鉴权失败),
/// 所以「留空=保留」只在同一 kind 内生效。
pub(crate) fn write_channels(
    conn: &mut Connection,
    inputs: &[NotifyChannelInput],
) -> AppResult<()> {
    let tx = conn.transaction()?;
    persist_channels(&tx, inputs, true)?;
    tx.commit()?;
    Ok(())
}

/// CLI 在同一个写事务内读取原值、合并补丁并仅写入目标行。
pub(crate) fn persist_channels(
    conn: &rusqlite::Transaction<'_>,
    inputs: &[NotifyChannelInput],
    replace_all: bool,
) -> AppResult<()> {
    let mut seen: HashSet<String> = HashSet::new();
    for input in inputs {
        let id = input.id.trim();
        if id.is_empty() {
            return Err(invalid("missing id"));
        }
        if !seen.insert(id.to_string()) {
            return Err(invalid(format!("duplicate id: {id}")));
        }
    }

    // 校验需要「已存密钥」判断留空语义,先读一次
    let existing: HashMap<String, (String, String)> = list_channels(conn)?
        .into_iter()
        .map(|(channel, _, _)| (channel.id, (channel.kind, channel.secret)))
        .collect();

    // 先校验全部条目,避免写一半再报错
    let mut validated: Vec<(&NotifyChannelInput, ValidatedChannel)> = Vec::new();
    for input in inputs {
        let id = input.id.trim();
        let kind = ChannelKind::parse(input.kind.trim());
        // 只有「同 kind 且未清除」才允许继承已存凭据
        let inheritable = match (kind, existing.get(id)) {
            (Some(kind), Some((stored_kind, _))) => {
                ChannelKind::parse(stored_kind) == Some(kind) && !input.clear_secret
            }
            _ => false,
        };
        let effective_secret = if input.clear_secret {
            String::new()
        } else if input.secret.trim().is_empty() {
            if inheritable {
                existing
                    .get(id)
                    .map(|(_, secret)| secret.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            }
        } else {
            input.secret.trim().to_string()
        };
        validated.push((input, validate_channel(input, &effective_secret)?));
    }

    if replace_all {
        for id in existing.keys().filter(|id| !seen.contains(*id)) {
            conn.execute("DELETE FROM notify_channels WHERE id = ?1", params![id])?;
        }
    }

    let now = crate::time_util::now_ts();
    for (input, entry) in validated {
        let id = input.id.trim().to_string();
        let name = if input.name.trim().is_empty() {
            entry.kind.as_str().to_string()
        } else {
            input.name.trim().to_string()
        };
        let events = normalize_events(&input.events);
        let events_json = serde_json::to_string(&events).unwrap_or_else(|_| "[]".to_string());
        let options_json =
            serde_json::to_string(&entry.options).unwrap_or_else(|_| "{}".to_string());
        let kind = entry.kind.as_str();
        if existing.contains_key(&id) {
            conn.execute(
                "UPDATE notify_channels SET name = ?1, kind = ?2, webhook_url = ?3, secret = ?4,
                     options = ?5, enabled = ?6, events = ?7, updated_at = ?8 WHERE id = ?9",
                params![
                    name,
                    kind,
                    entry.webhook_url,
                    entry.secret,
                    options_json,
                    i64::from(input.enabled),
                    events_json,
                    now,
                    id
                ],
            )?;
        } else {
            conn.execute(
                "INSERT INTO notify_channels (id, name, kind, webhook_url, secret, options, enabled,
                     events, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    id,
                    name,
                    kind,
                    entry.webhook_url,
                    entry.secret,
                    options_json,
                    i64::from(input.enabled),
                    events_json,
                    now,
                    now
                ],
            )?;
        }
    }
    Ok(())
}

/// 只保留已知事件类型并去重(顺序按常量表)
///
/// 前端新增的事件类型必须出现在这里:漏加会在保存渠道时被静默过滤掉,
/// 表现为「设置页勾选了但永远收不到」。
pub(crate) fn normalize_events(events: &[String]) -> Vec<String> {
    EVENTS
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
    list_channel_views(&conn)
}

fn list_channel_views(conn: &Connection) -> AppResult<Vec<NotifyChannelView>> {
    Ok(list_channels(conn)?
        .into_iter()
        .map(|(channel, created_at, updated_at)| channel_view(channel, created_at, updated_at))
        .collect())
}

/// 单渠道增量 upsert 纯函数:Immediate 事务内只写目标 id,绝不删除其它渠道。
/// 已有渠道禁止原地改 kind / 中继 provider(与 CLI 安全口径一致);webhook 留空且已有值时
/// 继承原 webhook,凭据留空由 `persist_channels` 继承同 kind 已存密钥。
pub(crate) fn upsert_channel_row(
    conn: &mut Connection,
    input: &NotifyChannelInput,
) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut merged = input.clone();
    if let Some(existing) = get_channel(&tx, input.id.trim())? {
        let old_kind = ChannelKind::parse(&existing.kind);
        let new_kind = ChannelKind::parse(&merged.kind);
        if old_kind != new_kind {
            return Err(invalid("切换渠道类型请新建渠道"));
        }
        if let Some(kind) = new_kind {
            let old_options = normalize_options(kind, &existing.options);
            let new_options = normalize_options(kind, &merged.options);
            if old_options.get("provider") != new_options.get("provider") {
                return Err(invalid("切换中继服务请新建渠道"));
            }
        }
        if merged.webhook_url.trim().is_empty() {
            merged.webhook_url = existing.webhook_url;
        }
    }
    persist_channels(&tx, std::slice::from_ref(&merged), false)?;
    tx.commit()?;
    Ok(())
}

/// 单渠道局部字段 patch(目前支持 enabled / events):事务内先读数据库当前行再改传入字段,
/// 绝不拿 GUI 内存里的旧 options 覆盖整行,也不触碰其它渠道。
pub(crate) fn patch_channel_row(
    conn: &mut Connection,
    id: &str,
    enabled: Option<bool>,
    events: Option<Vec<String>>,
) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing = get_channel(&tx, id.trim())?
        .ok_or_else(|| AppError::coded(ErrorCode::NotifyChannelNotFound, id.to_string()))?;
    if events
        .as_ref()
        .is_some_and(|list| normalize_events(list).is_empty())
    {
        return Err(invalid("至少订阅一个事件"));
    }
    let merged = NotifyChannelInput {
        id: existing.id.clone(),
        name: existing.name.clone(),
        kind: existing.kind.clone(),
        webhook_url: existing.webhook_url.clone(),
        secret: String::new(),
        clear_secret: false,
        options: existing.options.clone(),
        enabled: enabled.unwrap_or(existing.enabled),
        events: events.unwrap_or_else(|| existing.events.clone()),
    };
    persist_channels(&tx, std::slice::from_ref(&merged), false)?;
    tx.commit()?;
    Ok(())
}

/// 按 id 单渠道删除:Immediate 事务内只 `DELETE WHERE id = ?`,绝不碰其它行。
pub(crate) fn delete_channel_row(conn: &mut Connection, id: &str) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute("DELETE FROM notify_channels WHERE id = ?1", params![id])? == 0 {
        return Err(AppError::coded(
            ErrorCode::NotifyChannelNotFound,
            id.to_string(),
        ));
    }
    tx.commit()?;
    Ok(())
}

/// 编辑弹窗保存:按 id 增量 upsert(不整表覆盖,不删并发新增的其它渠道)。
#[tauri::command]
pub fn upsert_notify_channel(
    db: State<'_, Db>,
    channel: NotifyChannelInput,
) -> AppResult<Vec<NotifyChannelView>> {
    let mut conn = db.0.lock().unwrap();
    upsert_channel_row(&mut conn, &channel)?;
    list_channel_views(&conn)
}

/// 增量更新单个渠道的启停/订阅事件;只改传入字段,行内其余配置与凭据保持数据库当前值。
#[tauri::command]
pub fn patch_notify_channel(
    db: State<'_, Db>,
    id: String,
    enabled: Option<bool>,
    events: Option<Vec<String>>,
) -> AppResult<Vec<NotifyChannelView>> {
    let mut conn = db.0.lock().unwrap();
    patch_channel_row(&mut conn, &id, enabled, events)?;
    list_channel_views(&conn)
}

/// 按 id 删除单个渠道,返回最新渠道列表。
#[tauri::command]
pub fn delete_notify_channel_by_id(
    db: State<'_, Db>,
    id: String,
) -> AppResult<Vec<NotifyChannelView>> {
    let mut conn = db.0.lock().unwrap();
    delete_channel_row(&mut conn, &id)?;
    list_channel_views(&conn)
}

/// 测试发送:用已保存的渠道配置发一条测试消息,结果写投递记录。
#[tauri::command]
pub async fn test_notify_channel(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> AppResult<NotifySendResult> {
    let language = crate::scheduler::load_language(&crate::workday::data_dir(&app));
    test_channel(&db, id, &language).await
}

pub(crate) async fn test_channel(
    db: &Db,
    id: String,
    language: &str,
) -> AppResult<NotifySendResult> {
    let channel = {
        let conn = db.0.lock().unwrap();
        get_channel(&conn, &id)?
            .ok_or_else(|| AppError::coded(ErrorCode::NotifyChannelNotFound, id.clone()))?
    };
    let message = test_message(language, &channel.name);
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

/// 长 token 的中间部分打码:>=20 位、同时含字母与数字的连续串只保留末 4 位。
///
/// 服务端可能把 token 回显在 `msg` 里(如 PushPlus / WxPusher 的鉴权失败文案),
/// 而完整 secret 替换只覆盖「一字不差」的情况,截断/拼接过的回显要靠这条兜底。
fn mask_long_tokens(text: &str) -> String {
    fn flush(run: &mut String, out: &mut String) {
        let chars: Vec<char> = run.chars().collect();
        let has_alpha = chars.iter().any(|ch| ch.is_ascii_alphabetic());
        let has_digit = chars.iter().any(|ch| ch.is_ascii_digit());
        if chars.len() >= 20 && has_alpha && has_digit {
            let tail: String = chars[chars.len() - 4..].iter().collect();
            out.push_str("***");
            out.push_str(&tail);
        } else {
            out.push_str(run);
        }
        run.clear();
    }
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            run.push(ch);
        } else {
            flush(&mut run, &mut out);
            out.push(ch);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// 把凭据从对外文本里抹掉(reqwest 的错误串会包含 URL,服务端会把 token 回显在 msg 里)
pub(crate) fn scrub(text: &str, channel: &NotifyChannel) -> String {
    let mut out = text.to_string();
    let webhook = channel.webhook_url.trim();
    if !webhook.is_empty() {
        out = out.replace(webhook, "<webhook>");
        // URL 末段 token(部分错误串只带路径,不带 scheme)
        if let Some(token) = webhook.trim_end_matches('/').rsplit('/').next() {
            if token.len() >= 4 {
                out = out.replace(token, "***");
            }
        }
    }
    let secret = channel.secret.trim();
    if !secret.is_empty() {
        out = out.replace(secret, "***");
    }
    mask_long_tokens(&out)
}

/// 把渠道无关的请求描述变成一次 HTTP 调用,再按 kind 解析响应
pub(crate) async fn send_message(
    channel: &NotifyChannel,
    message: &NotifyMessage,
) -> NotifySendResult {
    let built = match build_request(channel, message) {
        Ok(built) => built,
        Err(error) => {
            return NotifySendResult {
                ok: false,
                http_status: None,
                detail: scrub(&format!("build request failed: {error}"), channel),
            }
        }
    };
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
    // method 目前恒为 POST,仍按描述发请求,新增 GET 类渠道时无需改这里
    let method =
        reqwest::Method::from_bytes(built.method.as_bytes()).unwrap_or(reqwest::Method::POST);
    let mut request = client.request(method, &built.url);
    for (name, value) in &built.headers {
        request = request.header(*name, value);
    }
    request = match &built.body {
        RequestBody::Json(value) => request.json(value),
        RequestBody::Form(body) => request
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body.clone()),
        RequestBody::Text(body) => request
            .header(reqwest::header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(body.clone()),
    };
    match request.send().await {
        Ok(response) => {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            let mut result = parse_response(channel, status, &body);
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

/// 按 kind 取请求构造函数(唯一的 kind 分派点,不在这里写请求细节)
pub(crate) fn build_request(
    channel: &NotifyChannel,
    message: &NotifyMessage,
) -> AppResult<BuiltRequest> {
    let kind = channel
        .kind()
        .ok_or_else(|| invalid(format!("unsupported kind: {}", channel.kind)))?;
    Ok(match kind {
        ChannelKind::Feishu => json_request(
            channel.webhook_url.trim().to_string(),
            feishu::build_payload(&channel.secret, crate::time_util::now_ts(), message),
        ),
        ChannelKind::Wecom => webhook_bots::wecom::build_request(channel, message),
        ChannelKind::Dingtalk => webhook_bots::dingtalk::build_request(channel, message)?,
        ChannelKind::Slack => webhook_bots::slack::build_request(channel, message),
        ChannelKind::Discord => webhook_bots::discord::build_request(channel, message),
        ChannelKind::Generic => webhook_bots::generic::build_request(channel, message),
        ChannelKind::Wechat => relay::wechat::build_request(channel, message)?,
        ChannelKind::Qq => onebot::build_request(channel, message)?,
        ChannelKind::Telegram => push_services::telegram::build_request(channel, message)?,
        ChannelKind::Bark => push_services::bark::build_request(channel, message)?,
        ChannelKind::Ntfy => push_services::ntfy::build_request(channel, message)?,
        ChannelKind::Gotify => push_services::gotify::build_request(channel, message)?,
    })
}

/// 按 kind 解析响应(业务码非 0 但 HTTP 2xx 必须判失败)
pub(crate) fn parse_response(
    channel: &NotifyChannel,
    http_status: u16,
    body: &str,
) -> NotifySendResult {
    match channel.kind() {
        Some(ChannelKind::Feishu) => feishu::parse_response(http_status, body),
        Some(ChannelKind::Wecom) => webhook_bots::wecom::parse_response(http_status, body),
        Some(ChannelKind::Dingtalk) => webhook_bots::dingtalk::parse_response(http_status, body),
        Some(ChannelKind::Slack) => webhook_bots::slack::parse_response(http_status, body),
        Some(ChannelKind::Discord) => webhook_bots::discord::parse_response(http_status, body),
        Some(ChannelKind::Generic) => webhook_bots::generic::parse_response(http_status, body),
        Some(ChannelKind::Wechat) => relay::wechat::parse_response(channel, http_status, body),
        Some(ChannelKind::Qq) => onebot::parse_response(channel, http_status, body),
        Some(ChannelKind::Telegram) => push_services::telegram::parse_response(http_status, body),
        Some(ChannelKind::Bark) => push_services::bark::parse_response(http_status, body),
        Some(ChannelKind::Ntfy) => push_services::ntfy::parse_response(http_status, body),
        Some(ChannelKind::Gotify) => push_services::gotify::parse_response(http_status, body),
        None => NotifySendResult {
            ok: false,
            http_status: Some(i64::from(http_status)),
            detail: format!("unsupported channel kind: {}", channel.kind),
        },
    }
}

/// 正文长度上限的计量方式。
///
/// 渠道的体积限制分两类:按字符计数(Telegram / Discord / Slack)与按 UTF-8 字节
/// 计数(企业微信 / ntfy / 钉钉)。中文 UTF-8 是 3 字节/字,把字节限制当字符限制用
/// 会让「1500 字以上的中文日报」必被服务端拒绝(缺陷 F2)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkdownLimit {
    /// 按字符数限制
    Chars(usize),
    /// 按 UTF-8 字节数限制
    Bytes(usize),
}

impl MarkdownLimit {
    /// 上限总量(单位由变体决定)
    pub(crate) fn total(self) -> usize {
        match self {
            MarkdownLimit::Chars(total) | MarkdownLimit::Bytes(total) => total,
        }
    }

    /// 按本限制的计量方式测量文本
    pub(crate) fn measure(self, text: &str) -> usize {
        match self {
            MarkdownLimit::Chars(_) => text.chars().count(),
            MarkdownLimit::Bytes(_) => text.len(),
        }
    }
}

/// 每种 kind 的正文长度上限(含截断提示语本身),按渠道官方限制留余量
pub(crate) fn markdown_limit(kind: ChannelKind) -> MarkdownLimit {
    match kind {
        ChannelKind::Feishu => MarkdownLimit::Chars(feishu::MAX_MARKDOWN_CHARS),
        // 企业微信 markdown content 上限 4096 字节
        ChannelKind::Wecom => MarkdownLimit::Bytes(4096),
        // 钉钉 markdown text 按字节计;官方上限待核实,取保守 18000 字节
        ChannelKind::Dingtalk => MarkdownLimit::Bytes(18000),
        ChannelKind::Wechat => MarkdownLimit::Chars(8000),
        ChannelKind::Qq => MarkdownLimit::Chars(2000),
        // Telegram text 上限 4096 字符,留出与标题拼接的余量
        ChannelKind::Telegram => MarkdownLimit::Chars(4000),
        ChannelKind::Slack => MarkdownLimit::Chars(39000),
        // Discord content 上限 2000 字符
        ChannelKind::Discord => MarkdownLimit::Chars(2000),
        ChannelKind::Bark => MarkdownLimit::Chars(3000),
        // ntfy 默认 message-size-limit 为 4096 字节
        ChannelKind::Ntfy => MarkdownLimit::Bytes(4096),
        ChannelKind::Gotify => MarkdownLimit::Chars(8000),
        ChannelKind::Generic => MarkdownLimit::Chars(8000),
    }
}

/// 按上限截断并在字符边界收尾,同时附中英双语提示语。
///
/// 截断提示语**计入**上限(`reserved` 是同一消息里标题等其它内容已占用的额度),
/// 避免「截断后仍然超限」:旧实现按字符截断 4000 字的中文正文是 12000 字节,
/// 超过企业微信 4096 字节上限。
pub(crate) fn truncate_markdown(text: &str, limit: MarkdownLimit, reserved: usize) -> String {
    let total = limit.total();
    if limit.measure(text) + reserved <= total {
        return text.to_string();
    }
    let suffix = limit.measure(TRUNCATION_SUFFIX);
    let budget = total.saturating_sub(suffix.saturating_add(reserved));
    let mut truncated = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        // 按字节计量时用字符宽度累加:永远落在 UTF-8 字符边界上,不会切碎多字节字符
        let width = match limit {
            MarkdownLimit::Chars(_) => 1,
            MarkdownLimit::Bytes(_) => ch.len_utf8(),
        };
        if used + width > budget {
            break;
        }
        used += width;
        truncated.push(ch);
    }
    truncated.push_str(TRUNCATION_SUFFIX);
    truncated
}

/// 按 kind 取上限后截断(不预留标题额度)
pub(crate) fn truncate_for(kind: ChannelKind, text: &str) -> String {
    truncate_markdown(text, markdown_limit(kind), 0)
}

// ── 请求/响应通用工具(各 kind 子模块复用) ────────────────────────────

/// 构造 JSON POST 请求
pub(crate) fn json_request(url: String, body: Value) -> BuiltRequest {
    BuiltRequest {
        method: "POST",
        url,
        headers: Vec::new(),
        body: RequestBody::Json(body),
    }
}

/// 构造纯文本 POST 请求(ntfy)
pub(crate) fn text_request(
    url: String,
    headers: Vec<(&'static str, String)>,
    body: String,
) -> BuiltRequest {
    BuiltRequest {
        method: "POST",
        url,
        headers,
        body: RequestBody::Text(body),
    }
}

/// 构造 urlencoded 表单 POST 请求(Server酱 / Qmsg酱)
pub(crate) fn form_request(url: String, pairs: &[(&str, &str)]) -> BuiltRequest {
    BuiltRequest {
        method: "POST",
        url,
        headers: Vec::new(),
        body: RequestBody::Form(form_encode(pairs)),
    }
}

/// 百分号编码:保留 RFC 3986 的 unreserved 字符,其余按 UTF-8 字节转 `%XX`。
/// 钉钉加签必须与 Java `URLEncoder` 之外的「标准百分号编码」一致(空格 → `%20`),
/// 这里不做 `+` 替换。
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// URL 路径段编码:unreserved 之外保留 `:`(Telegram bot token 形如 `123:abc`)
pub(crate) fn path_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// urlencoded 表单体:key/value 都做百分号编码,空格编码为 `%20`(服务端解码等价)
fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// 解析响应体 JSON(非 JSON 返回 None)
pub(crate) fn parse_json(body: &str) -> Option<Value> {
    serde_json::from_str(body.trim()).ok()
}

/// HTTP 状态是否成功
pub(crate) fn http_ok(http_status: u16) -> bool {
    (200..300).contains(&http_status)
}

/// 从 JSON 里按候选 key 取整型业务码
pub(crate) fn json_code(value: Option<&Value>, keys: &[&str]) -> Option<i64> {
    let value = value?;
    keys.iter().find_map(|key| match value.get(*key) {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(text)) => text.trim().parse::<i64>().ok(),
        _ => None,
    })
}

/// 从 JSON 里按候选 key 取业务文案
pub(crate) fn json_message<'a>(value: Option<&'a Value>, keys: &[&str]) -> &'a str {
    let Some(value) = value else {
        return "";
    };
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .unwrap_or("")
}

/// 统一的投递结果:成功时 detail 为 "success" 或渠道 msg,失败时带业务码与文案
pub(crate) fn deliver_result(
    http_status: u16,
    ok: bool,
    code: Option<i64>,
    message: &str,
    body: &str,
) -> NotifySendResult {
    let detail = if ok {
        if message.is_empty() || message == "success" || message == "ok" {
            "success".to_string()
        } else {
            message.to_string()
        }
    } else if let Some(code) = code {
        let message = if message.is_empty() { "-" } else { message };
        format!("code={code} msg={message}")
    } else if body.trim().is_empty() {
        format!("http {http_status}")
    } else {
        let summary: String = body.trim().chars().take(MAX_BODY_SUMMARY_CHARS).collect();
        format!("http {http_status} body={summary}")
    };
    NotifySendResult {
        ok,
        http_status: Some(i64::from(http_status)),
        detail,
    }
}

/// 「HTTP 2xx + 业务码等于期望值(无业务码视为兼容)」的通用判定
pub(crate) fn business_result(
    http_status: u16,
    body: &str,
    code_keys: &[&str],
    message_keys: &[&str],
    expected_code: i64,
) -> NotifySendResult {
    let parsed = parse_json(body);
    let code = json_code(parsed.as_ref(), code_keys);
    let message = json_message(parsed.as_ref(), message_keys).to_string();
    let ok = http_ok(http_status) && code.is_none_or(|found| found == expected_code);
    deliver_result(http_status, ok, code, &message, body)
}

// ── 事件分发 ───────────────────────────────────────────────────────────

#[derive(Default)]
pub(crate) struct DeliverySummary {
    pub sent: usize,
    pub failed: usize,
}

/// 事件分发:取启用且订阅了该事件的渠道逐个投递,并写投递记录。
/// 无渠道/全部失败都不算错误(通知是旁路,不能反过来打断主流程)。
pub(crate) async fn dispatch(
    app: &AppHandle,
    event: &str,
    message: NotifyMessage,
) -> AppResult<DeliverySummary> {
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
    Ok(DeliverySummary {
        sent,
        failed: channels.len() - sent,
    })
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
                 If you can see it, the channel credentials are configured correctly."
            ),
            event: EVENT_TEST.into(),
        }
    } else {
        NotifyMessage {
            title: "RepoMeow · 通知测试".into(),
            template: "grey".into(),
            markdown: format!(
                "这是 RepoMeow 为渠道 **{channel_name}** 发送的测试消息。\n\n\
                 看到这条消息说明渠道凭据配置正确。"
            ),
            event: EVENT_TEST.into(),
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
        event: EVENT_GIT_UPDATE.into(),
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
        event: EVENT_WIKI_UPDATE.into(),
    }
}

/// 应用自身新版本消息:旧→新版本号 + 该版本更新日志
///
/// 更新日志的长度不在这里截:统一由投递侧的按渠道截断处理(飞书走
/// `feishu::truncate_markdown`,其余渠道走 `truncate_for` 的字符/字节上限)。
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
        event: EVENT_APP_UPDATE.into(),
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
        event: EVENT_REPORT.into(),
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

/// 项目级「Wiki 更新通知」开关。与 `wiki_auto_update` 相互独立:那个决定要不要
/// 自动更新,这个只决定要不要推送。
///
/// 查不到项目行(未登记路径 / 已归档 / 查询出错)时按**关闭**处理:通知默认关闭
/// (TZD-236),没有可显示的开关就没有理由替用户打开。git 侧的
/// `GitCheckTarget::notify_git_update` 对未登记路径本来也是 false,这里与它对齐。
pub(crate) fn project_wiki_notify_enabled(db: &Db, project_path: &str) -> bool {
    let clean = crate::path_util::clean_str(project_path);
    let conn = db.0.lock().unwrap();
    conn.query_row(
        "SELECT notify_wiki_update FROM projects WHERE archived_at IS NULL AND path = ?1",
        rusqlite::params![clean],
        |row| row.get::<_, bool>(0),
    )
    .unwrap_or(false)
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
        Ok(summary) => summary.sent > 0,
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
) -> AppResult<DeliverySummary> {
    let data_dir = crate::workday::data_dir(app);
    let language = crate::scheduler::load_language(&data_dir);
    let message = report_message(&language, schedule_name, range_label, project_names, result);
    dispatch(app, EVENT_REPORT, message).await
}
