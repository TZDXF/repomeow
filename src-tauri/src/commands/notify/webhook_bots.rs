//! Webhook 机器人渠道:企业微信群机器人 / 钉钉自定义机器人 / Slack / Discord /
//! 自定义 Webhook。
//!
//! 纯函数:只负责「渠道 + 消息 → 请求」与「状态码 + 响应体 → 投递结果」,
//! HTTP 投递在 `super::send_message` 里。

use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;

use super::{
    business_result, deliver_result, http_ok, json_message, json_request, parse_json,
    percent_encode, truncate_for, BuiltRequest, ChannelKind, NotifyChannel, NotifyMessage,
    NotifySendResult,
};

// ── 企业微信群机器人 ────────────────────────────────────────────────────

pub(crate) mod wecom {
    use super::*;

    /// `{"msgtype":"markdown","markdown":{"content":…}}`
    /// 文档:企业微信「群机器人配置说明」,content 上限 4096 字节。
    pub(crate) fn build_request(channel: &NotifyChannel, message: &NotifyMessage) -> BuiltRequest {
        let content = truncate_for(ChannelKind::Wecom, &message.markdown);
        json_request(
            channel.webhook_url.trim().to_string(),
            json!({ "msgtype": "markdown", "markdown": { "content": content } }),
        )
    }

    /// 成功判据:HTTP 2xx + `errcode == 0`(业务失败时 HTTP 仍为 200)
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        business_result(http_status, body, &["errcode"], &["errmsg"], 0)
    }
}

// ── 钉钉自定义机器人 ────────────────────────────────────────────────────

pub(crate) mod dingtalk {
    use super::*;

    /// 钉钉加签:`Base64(HmacSHA256(key = secret, data = "{timestamp}\n{secret}"))`
    /// 再做标准百分号编码(空格 → `%20`,`/` `+` `=` 全部转义)。
    ///
    /// 注意与飞书加签的区别:飞书把 `timestamp\ntimestamp 密钥` 整串当 HMAC 的 key、
    /// data 为空;钉钉反过来,密钥是 key,`"{timestamp}\n{secret}"` 是 data。
    pub(crate) fn sign(timestamp: i64, secret: &str) -> String {
        let string_to_sign = format!("{timestamp}\n{secret}");
        let mut mac = match Hmac::<Sha256>::new_from_slice(secret.as_bytes()) {
            Ok(mac) => mac,
            // Hmac 接受任意长度密钥,构造失败仅可能是实现异常
            Err(_) => return String::new(),
        };
        mac.update(string_to_sign.as_bytes());
        percent_encode(
            &base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes()),
        )
    }

    /// 把 `timestamp` / `sign` 附到 webhook 地址上(原地址已带 query 时用 `&`)
    pub(crate) fn signed_url(webhook_url: &str, timestamp: i64, secret: &str) -> String {
        let separator = if webhook_url.contains('?') { '&' } else { '?' };
        format!(
            "{webhook_url}{separator}timestamp={timestamp}&sign={}",
            sign(timestamp, secret)
        )
    }

    /// `{"msgtype":"markdown","markdown":{"title","text"}}`;开启「加签」时 URL 附加签名
    ///
    /// 加签时间戳必须是**毫秒**(钉钉官方算法),与飞书用的秒级时间戳不同。
    pub(crate) fn build_request(
        channel: &NotifyChannel,
        message: &NotifyMessage,
    ) -> Result<BuiltRequest, crate::error::AppError> {
        let url = channel.webhook_url.trim();
        let text = truncate_for(ChannelKind::Dingtalk, &message.markdown);
        let url = if channel.secret.trim().is_empty() {
            url.to_string()
        } else {
            signed_url(url, crate::time_util::now_ms(), channel.secret.trim())
        };
        Ok(json_request(
            url,
            json!({
                "msgtype": "markdown",
                "markdown": { "title": message.title, "text": text },
            }),
        ))
    }

    /// 成功判据:HTTP 2xx + `errcode == 0`;加签失败返回 `{"errcode":310000,...}`
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        business_result(http_status, body, &["errcode"], &["errmsg"], 0)
    }
}

// ── Slack Incoming Webhook ──────────────────────────────────────────────

pub(crate) mod slack {
    use super::*;

    /// `{"text": …}`;用顶层 text 字段(block 的 text 上限 3000,顶层更宽松)
    pub(crate) fn build_request(channel: &NotifyChannel, message: &NotifyMessage) -> BuiltRequest {
        let text = truncate_for(ChannelKind::Slack, &message.markdown);
        json_request(
            channel.webhook_url.trim().to_string(),
            json!({ "text": text }),
        )
    }

    /// 成功判据:HTTP 2xx 且响应体为 `ok`(部分代理会去掉响应体,空体按 2xx 通过)
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        let body_trimmed = body.trim();
        let ok = http_ok(http_status) && (body_trimmed.is_empty() || body_trimmed == "ok");
        deliver_result(http_status, ok, None, "", body)
    }
}

// ── Discord Webhook ────────────────────────────────────────────────────

pub(crate) mod discord {
    use super::*;

    /// `{"content": …}`;Discord 单条 content 上限 2000 字符
    pub(crate) fn build_request(channel: &NotifyChannel, message: &NotifyMessage) -> BuiltRequest {
        let content = truncate_for(ChannelKind::Discord, &message.markdown);
        json_request(
            channel.webhook_url.trim().to_string(),
            json!({ "content": content }),
        )
    }

    /// 成功判据:HTTP 200 / 204(204 无响应体)
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        deliver_result(http_status, http_ok(http_status), None, "", body)
    }
}

// ── 自定义 Webhook(通用兜底) ──────────────────────────────────────────

pub(crate) mod generic {
    use super::*;

    /// `{"event","title","markdown","at"}`;`secret` 非空时带 `Authorization: Bearer`
    ///
    /// `at` 为 @ 提醒目标的预留字段,当前没有 @ 语义,固定发空串,
    /// 自建服务可以按需忽略(见 `docs/notify-channels.md`)。
    pub(crate) fn build_request(channel: &NotifyChannel, message: &NotifyMessage) -> BuiltRequest {
        let markdown = truncate_for(ChannelKind::Generic, &message.markdown);
        let mut request = json_request(
            channel.webhook_url.trim().to_string(),
            json!({
                "event": message.event,
                "title": message.title,
                "markdown": markdown,
                "at": "",
            }),
        );
        let secret = channel.secret.trim();
        if !secret.is_empty() {
            request
                .headers
                .push(("Authorization", format!("Bearer {secret}")));
        }
        request
    }

    /// 成功判据:HTTP 2xx(自定义服务不约定响应体)
    pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
        let parsed = parse_json(body);
        let message = json_message(parsed.as_ref(), &["message", "msg"]);
        deliver_result(http_status, http_ok(http_status), None, message, body)
    }
}
