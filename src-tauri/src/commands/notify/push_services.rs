//! 推送服务渠道:Telegram Bot / Bark(iOS) / ntfy / Gotify。
//!
//! 这几种都是「固定端点 + 凭据(或自建服务器地址)」,用户不需要找群机器人 webhook。

use serde_json::json;

use super::{
    business_result, deliver_result, http_ok, invalid, json_code, json_message, json_request,
    markdown_limit, parse_json, path_encode, text_request, truncate_for, truncate_markdown,
    BuiltRequest, ChannelKind, NotifyChannel, NotifyMessage, NotifySendResult,
};

fn credential(channel: &NotifyChannel) -> Result<&str, crate::error::AppError> {
    let secret = channel.secret.trim();
    if secret.is_empty() {
        return Err(invalid("missing credential"));
    }
    Ok(secret)
}

/// 「标题 + 空行 + 正文」拼成纯文本(不支持 Markdown 的渠道用)。
///
/// Telegram 的 `text` 与 ntfy 的 body 都是**整条消息**计入上限,所以标题与空行也占额度,
/// 截断时必须把它们预留出来,否则拼接后仍会超限。
fn plain_text(message: &NotifyMessage, kind: ChannelKind) -> String {
    let limit = markdown_limit(kind);
    let reserved = limit.measure(&message.title) + 2;
    format!(
        "{}\n\n{}",
        message.title,
        truncate_markdown(&message.markdown, limit, reserved)
    )
}

// ── Telegram Bot ───────────────────────────────────────────────────────

pub(crate) mod telegram {
    use super::*;

    /// `POST https://api.telegram.org/bot{token}/sendMessage`,`{chat_id, text}`
    ///
    /// 刻意**不带 `parse_mode`**:MarkdownV2 对 `_ * [ ] ( ) ~ \`` 等字符要求严格转义,
    /// 每次生成报告都可能触发 400;纯文本是这里唯一稳定的选择。
    pub(crate) fn build_request(
        channel: &NotifyChannel,
        message: &NotifyMessage,
    ) -> Result<BuiltRequest, crate::error::AppError> {
        let token = credential(channel)?;
        let chat_id = channel.option("chatId");
        if chat_id.is_empty() {
            return Err(invalid("telegram chatId is required"));
        }
        Ok(json_request(
            format!(
                "https://api.telegram.org/bot{}/sendMessage",
                path_encode(token)
            ),
            json!({ "chat_id": chat_id, "text": plain_text(message, ChannelKind::Telegram) }),
        ))
    }

    /// 成功判据:HTTP 2xx + `ok == true`;失败时 `error_code` / `description` 进 detail
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        let parsed = parse_json(body);
        let ok_flag = parsed
            .as_ref()
            .and_then(|value| value.get("ok"))
            .and_then(serde_json::Value::as_bool);
        let error_code = json_code(parsed.as_ref(), &["error_code"]);
        let description = json_message(parsed.as_ref(), &["description"]);
        let ok = http_ok(http_status) && ok_flag == Some(true);
        deliver_result(http_status, ok, error_code, description, body)
    }
}

// ── Bark(iOS) ──────────────────────────────────────────────────────────

pub(crate) mod bark {
    use super::*;

    /// `POST https://api.day.app/{deviceKey}`,`{title, body, group}`
    ///
    /// 自建 Bark 服务器不在本轮范围(需要用户自己部署),固定官方端点。
    pub(crate) fn build_request(
        channel: &NotifyChannel,
        message: &NotifyMessage,
    ) -> Result<BuiltRequest, crate::error::AppError> {
        let device_key = credential(channel)?;
        let body = truncate_for(ChannelKind::Bark, &message.markdown);
        Ok(json_request(
            format!("https://api.day.app/{}", path_encode(device_key)),
            json!({
                "title": message.title,
                "body": body,
                "group": "RepoMeow",
            }),
        ))
    }

    /// 成功判据:HTTP 2xx + `code == 200`
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        business_result(http_status, body, &["code"], &["message", "msg"], 200)
    }
}

// ── ntfy ───────────────────────────────────────────────────────────────

pub(crate) mod ntfy {
    use super::*;

    /// 自建 ntfy 的默认地址;官方公共服务
    pub(crate) const DEFAULT_SERVER: &str = "https://ntfy.sh";

    /// `POST {server}/{topic}`,纯文本 body + `Title`(ASCII)/`Markdown: yes` 头
    pub(crate) fn build_request(
        channel: &NotifyChannel,
        message: &NotifyMessage,
    ) -> Result<BuiltRequest, crate::error::AppError> {
        let topic = channel.option("topic");
        if topic.is_empty() {
            return Err(invalid("ntfy topic is required"));
        }
        let server = match channel.option("server") {
            "" => DEFAULT_SERVER.to_string(),
            custom => custom.trim_end_matches('/').to_string(),
        };
        Ok(text_request(
            format!("{server}/{}", path_encode(topic)),
            vec![
                // ntfy 的 Title 头只允许 ASCII(非 ASCII 会被服务端拒绝),过滤后兜底
                ("Title", ascii_title(&message.title)),
                ("Markdown", "yes".to_string()),
            ],
            plain_text(message, ChannelKind::Ntfy),
        ))
    }

    /// 成功判据:HTTP 2xx;失败时 ntfy 返回 `{code, http, error}`
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        business_result(http_status, body, &["code"], &["error"], 0)
    }

    /// 只保留可打印 ASCII;全部被过滤时退回 "RepoMeow"
    fn ascii_title(title: &str) -> String {
        let filtered: String = title
            .chars()
            .filter(|ch| ch.is_ascii_graphic() || *ch == ' ')
            .collect();
        let trimmed = filtered.trim();
        if trimmed.is_empty() {
            "RepoMeow".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

// ── Gotify ─────────────────────────────────────────────────────────────

pub(crate) mod gotify {
    use super::*;

    /// `POST {server}/message`,`X-Gotify-Key` 头 + `{title, message, priority}`
    pub(crate) fn build_request(
        channel: &NotifyChannel,
        message: &NotifyMessage,
    ) -> Result<BuiltRequest, crate::error::AppError> {
        let token = credential(channel)?;
        let server = channel.option("server");
        if server.is_empty() {
            return Err(invalid("gotify server is required"));
        }
        let mut request = json_request(
            format!("{}/message", server.trim_end_matches('/')),
            json!({
                "title": message.title,
                "message": truncate_for(ChannelKind::Gotify, &message.markdown),
                "priority": 5,
            }),
        );
        request.headers.push(("X-Gotify-Key", token.to_string()));
        Ok(request)
    }

    /// 成功判据:HTTP 2xx + 响应体带 `id`(失败时 `{error, errorCode, errorDescription}`)
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        let parsed = parse_json(body);
        let id = parsed
            .as_ref()
            .and_then(|value| value.get("id"))
            .and_then(serde_json::Value::as_i64);
        let error_code = json_code(parsed.as_ref(), &["errorCode"]);
        let error = json_message(parsed.as_ref(), &["errorDescription", "error"]);
        let ok = http_ok(http_status) && id.is_some();
        deliver_result(http_status, ok, error_code, error, body)
    }
}
