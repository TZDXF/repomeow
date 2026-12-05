//! OneBot v11 自建实现(NapCat / Lagrange / go-cqhttp 等)与 Qmsg酱中继的 QQ 投递。
//!
//! QQ 官方机器人开放平台需要企业/个人开发者审核并接入事件回调网关,不适合桌面端
//! 直推;这里走「用户自建的 OneBot v11 HTTP 接口」或「Qmsg酱中继」,不承诺官方支持。

use serde_json::json;

use super::{
    deliver_result, form_request, http_ok, invalid, json_code, json_message, json_request,
    parse_json, path_encode, truncate_for, BuiltRequest, ChannelKind, NotifyChannel, NotifyMessage,
    NotifySendResult,
};

pub(crate) const PROVIDERS: [&str; 2] = ["onebot", "qmsg"];
pub(crate) const TARGET_TYPES: [&str; 2] = ["group", "private"];

fn credential(channel: &NotifyChannel) -> Result<&str, crate::error::AppError> {
    let secret = channel.secret.trim();
    if secret.is_empty() {
        return Err(invalid("missing credential"));
    }
    Ok(secret)
}

/// 按 `options.provider` 构造 QQ 投递请求
pub(crate) fn build_request(
    channel: &NotifyChannel,
    message: &NotifyMessage,
) -> Result<BuiltRequest, crate::error::AppError> {
    let text = truncate_for(ChannelKind::Qq, &message.markdown);
    match channel.option("provider") {
        // OneBot v11:`{root}/send_group_msg` 或 `{root}/send_private_msg`
        "onebot" => {
            let (endpoint, id_field) = match channel.option("targetType") {
                "group" => ("send_group_msg", "group_id"),
                "private" => ("send_private_msg", "user_id"),
                other => return Err(invalid(format!("unknown qq targetType: {other}"))),
            };
            let root = channel.webhook_url.trim().trim_end_matches('/');
            let target_id = channel.option("targetId");
            if target_id.is_empty() {
                return Err(invalid("qq targetId is required"));
            }
            // OneBot v11 的群号/QQ 号按数字发送(数值溢出时退回字符串)
            let target = match target_id.parse::<i64>() {
                Ok(number) => json!(number),
                Err(_) => json!(target_id),
            };
            let mut body = serde_json::Map::new();
            body.insert(id_field.to_string(), target);
            body.insert("message".to_string(), json!(text));
            let mut request = json_request(
                format!("{root}/{endpoint}"),
                serde_json::Value::Object(body),
            );
            // OneBot 的 access token 可选:自建实现没开鉴权时留空
            if !channel.secret.trim().is_empty() {
                request
                    .headers
                    .push(("Authorization", format!("Bearer {}", channel.secret.trim())));
            }
            Ok(request)
        }
        // Qmsg酱:form(msg, qq),key 在路径里;qq 留空 = 默认接收者
        "qmsg" => {
            let target = channel.option("targetId");
            let mut pairs: Vec<(&str, &str)> = vec![("msg", text.as_str())];
            if !target.is_empty() {
                pairs.push(("qq", target));
            }
            Ok(form_request(
                format!(
                    "https://qmsg.zendee.cn/send/{}",
                    path_encode(credential(channel)?)
                ),
                &pairs,
            ))
        }
        other => Err(invalid(format!("unknown qq provider: {other}"))),
    }
}

/// 按 provider 解析响应(HTTP 200 + 业务码非 0 必须判失败)
pub(crate) fn parse_response(
    channel: &NotifyChannel,
    http_status: u16,
    body: &str,
) -> NotifySendResult {
    match channel.option("provider") {
        // OneBot v11:HTTP 2xx + retcode == 0(部分实现只给 status="ok")
        "onebot" => {
            let parsed = parse_json(body);
            let retcode = json_code(parsed.as_ref(), &["retcode"]);
            let status = json_message(parsed.as_ref(), &["status"]);
            let wording = json_message(parsed.as_ref(), &["wording", "msg", "message"]);
            let ok = http_ok(http_status)
                && match retcode {
                    Some(code) => code == 0,
                    None => status == "ok",
                };
            deliver_result(http_status, ok, retcode, wording, body)
        }
        // Qmsg酱:success == true(新版)或 code == 0
        "qmsg" => {
            let parsed = parse_json(body);
            let success = parsed
                .as_ref()
                .and_then(|value| value.get("success"))
                .and_then(serde_json::Value::as_bool);
            let code = json_code(parsed.as_ref(), &["code"]);
            let message = json_message(parsed.as_ref(), &["reason", "msg", "errmsg"]);
            let ok = http_ok(http_status)
                && match success {
                    Some(flag) => flag || code == Some(0),
                    None => code.is_none_or(|found| found == 0),
                };
            deliver_result(http_status, ok, code, message, body)
        }
        other => NotifySendResult {
            ok: false,
            http_status: Some(i64::from(http_status)),
            detail: format!("unknown qq provider: {other}"),
        },
    }
}
