//! 中继渠道:微信(Server酱 Turbo / PushPlus / WxPusher)与 QQ(OneBot v11 / Qmsg酱)。
//!
//! 微信与 QQ 都没有面向个人的官方开放推送接口,所以这里的实现一律是
//! 「第三方中继」或「自建 OneBot」——不包装成官方 API(见 `docs/notify-channels.md`)。

use serde_json::json;

use super::{
    business_result, form_request, invalid, json_request, path_encode, truncate_for, BuiltRequest,
    ChannelKind, NotifyChannel, NotifyMessage, NotifySendResult,
};

fn credential(channel: &NotifyChannel) -> Result<&str, crate::error::AppError> {
    let secret = channel.secret.trim();
    if secret.is_empty() {
        return Err(invalid("missing credential"));
    }
    Ok(secret)
}

// ── 微信(中继) ────────────────────────────────────────────────────────

pub(crate) mod wechat {
    use super::*;

    pub(crate) const PROVIDERS: [&str; 3] = ["serverchan", "pushplus", "wxpusher"];

    /// 按 `options.provider` 构造请求(数据会经过对应第三方服务)
    pub(crate) fn build_request(
        channel: &NotifyChannel,
        message: &NotifyMessage,
    ) -> Result<BuiltRequest, crate::error::AppError> {
        let secret = credential(channel)?;
        let markdown = truncate_for(ChannelKind::Wechat, &message.markdown);
        Ok(match channel.option("provider") {
            // Server酱 Turbo:form(title, desp),SendKey 在路径里
            "serverchan" => form_request(
                format!("https://sctapi.ftqq.com/{}.send", path_encode(secret)),
                &[
                    ("title", message.title.as_str()),
                    ("desp", markdown.as_str()),
                ],
            ),
            // PushPlus:JSON(token, title, content, template=markdown)
            "pushplus" => json_request(
                "https://www.pushplus.plus/send".to_string(),
                json!({
                    "token": secret,
                    "title": message.title,
                    "content": markdown,
                    "template": "markdown",
                }),
            ),
            // WxPusher:JSON(appToken, content, summary, contentType=3(markdown), uids)
            "wxpusher" => {
                let uids: Vec<&str> = channel
                    .option("uids")
                    .split(',')
                    .map(str::trim)
                    .filter(|uid| !uid.is_empty())
                    .collect();
                if uids.is_empty() {
                    return Err(invalid(
                        "wechat provider wxpusher requires at least one uid",
                    ));
                }
                json_request(
                    "https://wxpusher.zjiecode.com/api/send/message".to_string(),
                    json!({
                        "appToken": secret,
                        "content": markdown,
                        "summary": message.title,
                        "contentType": 3,
                        "uids": uids,
                    }),
                )
            }
            other => return Err(invalid(format!("unknown wechat provider: {other}"))),
        })
    }

    pub(crate) fn parse_response(
        channel: &NotifyChannel,
        http_status: u16,
        body: &str,
    ) -> NotifySendResult {
        match channel.option("provider") {
            // Server酱:code == 0 成功(errno 是旧版字段)
            "serverchan" => business_result(
                http_status,
                body,
                &["code", "errno"],
                &["message", "errmsg"],
                0,
            ),
            // PushPlus:code == 200 成功
            "pushplus" => business_result(http_status, body, &["code"], &["msg"], 200),
            // WxPusher:code == 1000 成功
            "wxpusher" => business_result(http_status, body, &["code"], &["msg"], 1000),
            other => NotifySendResult {
                ok: false,
                http_status: Some(i64::from(http_status)),
                detail: format!("unknown wechat provider: {other}"),
            },
        }
    }
}
