//! 飞书自定义机器人(webhook)消息构造与签名。
//!
//! 纯函数,便于单测;HTTP 投递在 `commands::notify` 里做。
//! 协议参考:飞书开放平台「自定义机器人使用指南」—— POST `msg_type: interactive`
//! 卡片消息;开启「签名校验」时把 `timestamp + "\n" + 密钥` 作为密钥对空串做
//! HmacSHA256 再 Base64,随请求体的 `timestamp` / `sign` 一起发送。

use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

use super::{NotifyMessage, NotifySendResult};

/// 卡片正文长度上限(字符数)。飞书单条消息有体积上限,报告正文过长时截断,
/// 并提示完整内容在 RepoMeow 内查看,避免投递整体失败。
pub(crate) const MAX_MARKDOWN_CHARS: usize = 3500;
/// 投递失败时写进 detail 的响应体摘要长度上限
const MAX_BODY_SUMMARY_CHARS: usize = 200;

/// 飞书签名校验:`Base64(HmacSHA256(key = timestamp + "\n" + secret, data = ""))`。
pub(crate) fn sign(timestamp: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp}\n{secret}");
    let mut mac = match Hmac::<Sha256>::new_from_slice(string_to_sign.as_bytes()) {
        Ok(mac) => mac,
        // Hmac 接受任意长度密钥,构造失败仅可能是实现异常;回退空签名让请求体
        // 保持结构完整,失败原因由飞书响应体(log detail)暴露
        Err(_) => return String::new(),
    };
    mac.update(b"");
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// 正文超长截断(按字符而非字节,避免切碎 UTF-8)。
pub(crate) fn truncate_markdown(text: &str) -> String {
    let total = text.chars().count();
    if total <= MAX_MARKDOWN_CHARS {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(MAX_MARKDOWN_CHARS).collect();
    truncated.push_str("\n\n…(内容过长已截断，完整内容请在 RepoMeow 内查看)");
    truncated
}

/// 构造 webhook 请求体。`secret` 非空时附加 `timestamp` / `sign` 两个签名字段。
pub(crate) fn build_payload(secret: &str, timestamp: i64, message: &NotifyMessage) -> Value {
    let mut payload = json!({
        "msg_type": "interactive",
        "card": {
            "schema": "2.0",
            // 卡片 2.0 的 update_multi 必须为 true:自定义机器人 webhook 传 false 会被
            // 飞书以业务码 11246 拒绝(`ErrMsg: update_multi is false`),HTTP 仍为 200,
            // 表现为「所有通知 100% 投递失败」。这里显式写 true 以固定意图,
            // 由 `payload_update_multi_must_be_true` 单测钉住。
            "config": { "update_multi": true },
            "header": {
                "title": { "tag": "plain_text", "content": message.title },
                "template": message.template,
            },
            "body": {
                "direction": "vertical",
                "elements": [
                    { "tag": "markdown", "content": truncate_markdown(&message.markdown) }
                ],
            },
        },
    });
    if !secret.is_empty() {
        if let Value::Object(map) = &mut payload {
            map.insert("timestamp".into(), Value::String(timestamp.to_string()));
            map.insert("sign".into(), Value::String(sign(timestamp, secret)));
        }
    }
    payload
}

/// 解析 webhook 响应。
///
/// 成功判据:HTTP 2xx 且业务码为 0(`code` 为新版字段,`StatusCode` / `status_code`
/// 为兼容存量逻辑的冗余字段)。业务码非 0(如 19021 签名校验失败、19024 关键词
/// 不匹配)或 HTTP 非 2xx 一律按失败处理,并把业务码与 msg 写进 detail 供排障。
pub(crate) fn parse_response(http_status: u16, body: &str) -> NotifySendResult {
    let body = body.trim();
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let code = parsed.as_ref().and_then(|value| {
        ["code", "StatusCode", "status_code"]
            .iter()
            .find_map(|key| value.get(*key).and_then(Value::as_i64))
    });
    let message = parsed
        .as_ref()
        .and_then(|value| {
            ["msg", "StatusMessage", "message"]
                .iter()
                .find_map(|key| value.get(*key).and_then(Value::as_str))
        })
        .unwrap_or_default();
    let http_ok = (200..300).contains(&http_status);
    let ok = http_ok && matches!(code, None | Some(0));
    let detail = if ok {
        if message.is_empty() || message == "success" {
            "success".to_string()
        } else {
            message.to_string()
        }
    } else if let Some(code) = code {
        format!("code={code} msg={message}")
    } else if body.is_empty() {
        format!("http {http_status}")
    } else {
        let summary: String = body.chars().take(MAX_BODY_SUMMARY_CHARS).collect();
        format!("http {http_status} body={summary}")
    };
    NotifySendResult {
        ok,
        http_status: Some(i64::from(http_status)),
        detail,
    }
}
