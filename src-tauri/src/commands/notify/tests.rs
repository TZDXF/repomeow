//! 通知渠道单测:签名、请求体、响应判定、options 归一、存储与消息内容。
//! 真实第三方投递不在单测范围(需要真实凭据),由设置页「测试发送」验证;
//! 新增渠道里 wecom / dingtalk / onebot 用本地回环服务器钉住真实 HTTP 请求形态。

use std::collections::HashMap;

use super::*;
use crate::db;

fn test_conn() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    conn
}

fn message() -> NotifyMessage {
    NotifyMessage {
        title: "RepoMeow · 通知测试".into(),
        template: "grey".into(),
        markdown: "正文 **markdown**".into(),
        event: EVENT_TEST.into(),
    }
}

/// 飞书渠道的输入(旧用例沿用)
fn channel_input(id: &str, url: &str) -> NotifyChannelInput {
    NotifyChannelInput {
        id: id.to_string(),
        name: format!("channel-{id}"),
        kind: ChannelKind::Feishu.as_str().to_string(),
        webhook_url: url.to_string(),
        secret: String::new(),
        clear_secret: false,
        options: HashMap::new(),
        enabled: true,
        events: vec![
            EVENT_GIT_UPDATE.to_string(),
            EVENT_WIKI_UPDATE.to_string(),
            EVENT_APP_UPDATE.to_string(),
            EVENT_REPORT.to_string(),
        ],
    }
}

/// 每个 kind 的最小合法配置:(webhook 地址, 密钥, options)
fn minimal_config(kind: ChannelKind) -> (String, String, HashMap<String, String>) {
    let mut options: HashMap<String, String> = HashMap::new();
    let (webhook, secret): (String, String) = match kind {
        ChannelKind::Feishu => (
            "https://open.feishu.cn/open-apis/bot/v2/hook/abc".into(),
            String::new(),
        ),
        ChannelKind::Wecom => (
            "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into(),
            String::new(),
        ),
        ChannelKind::Dingtalk => (
            "https://oapi.dingtalk.com/robot/send?access_token=abc".into(),
            String::new(),
        ),
        ChannelKind::Wechat => {
            options.insert("provider".into(), "pushplus".into());
            (String::new(), "pushplus-token-1234".into())
        }
        ChannelKind::Qq => {
            options.insert("provider".into(), "onebot".into());
            options.insert("targetType".into(), "group".into());
            options.insert("targetId".into(), "123456".into());
            ("http://127.0.0.1:3000".into(), String::new())
        }
        ChannelKind::Telegram => {
            options.insert("chatId".into(), "@repomeow".into());
            (String::new(), "12345:bot-token".into())
        }
        ChannelKind::Slack => (
            "https://hooks.slack.com/services/T000/B000/xxxx".into(),
            String::new(),
        ),
        ChannelKind::Discord => (
            "https://discord.com/api/webhooks/1/token-abc".into(),
            String::new(),
        ),
        ChannelKind::Bark => (String::new(), "device-key-1234".into()),
        ChannelKind::Ntfy => {
            options.insert("topic".into(), "repomeow".into());
            (String::new(), String::new())
        }
        ChannelKind::Gotify => {
            options.insert("server".into(), "https://gotify.example.com".into());
            (String::new(), "gotify-token-1234".into())
        }
        ChannelKind::Generic => ("https://example.com/hook".into(), String::new()),
    };
    (webhook, secret, options)
}

fn minimal_input(kind: ChannelKind, id: &str) -> NotifyChannelInput {
    let (webhook_url, secret, options) = minimal_config(kind);
    NotifyChannelInput {
        id: id.into(),
        name: kind.as_str().into(),
        kind: kind.as_str().into(),
        webhook_url,
        secret,
        clear_secret: false,
        options,
        enabled: true,
        events: vec![
            EVENT_GIT_UPDATE.into(),
            EVENT_WIKI_UPDATE.into(),
            EVENT_APP_UPDATE.into(),
            EVENT_REPORT.into(),
        ],
    }
}

/// 由输入直接构造渠道(绕过校验,只用于投递侧单测;options 已按白名单归一)
fn minimal_channel(kind: ChannelKind) -> NotifyChannel {
    let input = minimal_input(kind, "c1");
    NotifyChannel {
        id: input.id,
        name: input.name,
        kind: kind.as_str().into(),
        webhook_url: input.webhook_url.trim().to_string(),
        secret: input.secret,
        options: normalize_options(kind, &input.options),
        enabled: true,
        events: vec![EVENT_GIT_UPDATE.into()],
    }
}

/// 每个 kind 的「业务成功」响应体(HTTP 200)
fn success_body(kind: ChannelKind) -> &'static str {
    match kind {
        ChannelKind::Feishu => r#"{"code":0,"msg":"success","data":{}}"#,
        ChannelKind::Wecom => r#"{"errcode":0,"errmsg":"ok"}"#,
        ChannelKind::Dingtalk => r#"{"errcode":0,"errmsg":"ok"}"#,
        ChannelKind::Wechat => r#"{"code":200,"msg":"ok"}"#,
        ChannelKind::Qq => r#"{"retcode":0,"status":"ok","data":{}}"#,
        ChannelKind::Telegram => r#"{"ok":true,"result":{}}"#,
        ChannelKind::Slack => "ok",
        ChannelKind::Discord => "",
        ChannelKind::Bark => r#"{"code":200,"message":"success"}"#,
        ChannelKind::Ntfy => r#"{"id":"abc","time":1700000000}"#,
        ChannelKind::Gotify => r#"{"id":1,"appid":1}"#,
        ChannelKind::Generic => "",
    }
}

/// 每个 kind 的「业务失败」响应体(HTTP 200 但业务码非 0)
fn business_failure(kind: ChannelKind) -> &'static str {
    match kind {
        ChannelKind::Feishu => r#"{"code":19024,"msg":"Key Words Not Found"}"#,
        ChannelKind::Wecom => r#"{"errcode":93000,"errmsg":"invalid webhook url"}"#,
        ChannelKind::Dingtalk => r#"{"errcode":310000,"errmsg":"sign not match"}"#,
        ChannelKind::Wechat => r#"{"code":500,"msg":"token error"}"#,
        ChannelKind::Qq => r#"{"retcode":100,"status":"failed","wording":"bad target"}"#,
        ChannelKind::Telegram => r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
        ChannelKind::Slack => "invalid_payload",
        ChannelKind::Discord => "",
        ChannelKind::Bark => r#"{"code":400,"message":"failed to send"}"#,
        ChannelKind::Ntfy => r#"{"code":40001,"error":"authorization required"}"#,
        ChannelKind::Gotify => {
            r#"{"error":"unauthorized","errorCode":401,"errorDescription":"bad token"}"#
        }
        ChannelKind::Generic => "",
    }
}

/// 业务失败时 detail 里必须出现的原始码/文案片段
fn failure_marker(kind: ChannelKind) -> &'static str {
    match kind {
        ChannelKind::Feishu => "19024",
        ChannelKind::Wecom => "93000",
        ChannelKind::Dingtalk => "310000",
        ChannelKind::Wechat => "500",
        ChannelKind::Qq => "100",
        ChannelKind::Telegram => "401",
        ChannelKind::Slack => "invalid_payload",
        ChannelKind::Discord => "429",
        ChannelKind::Bark => "400",
        ChannelKind::Ntfy => "40001",
        ChannelKind::Gotify => "401",
        ChannelKind::Generic => "429",
    }
}

fn commit(hash: &str, subject: &str) -> GitCommitInfo {
    GitCommitInfo {
        hash: hash.to_string(),
        author: "Alice".to_string(),
        date: "2026-12-03 09:00".to_string(),
        subject: subject.to_string(),
    }
}

// ── kind 枚举 ──────────────────────────────────────────────────────────

#[test]
fn kind_enum_covers_all_and_parses_case_insensitively() {
    let mut seen: Vec<&str> = Vec::new();
    for kind in ChannelKind::ALL {
        assert_eq!(
            ChannelKind::parse(kind.as_str()),
            Some(kind),
            "{} 必须能被 parse 回自身",
            kind.as_str()
        );
        assert_eq!(
            ChannelKind::parse(&kind.as_str().to_ascii_uppercase()),
            Some(kind)
        );
        assert_eq!(
            ChannelKind::parse(&format!("  {}  ", kind.as_str())),
            Some(kind)
        );
        assert!(!seen.contains(&kind.as_str()), "kind 清单不得重复");
        seen.push(kind.as_str());
    }
    assert_eq!(seen.len(), 12);
    assert_eq!(ChannelKind::parse("slack"), Some(ChannelKind::Slack));
    assert_eq!(ChannelKind::parse("unknown"), None);
    assert_eq!(ChannelKind::parse(""), None);
    // webhook 语义与凭据语义的表驱动断言(前端描述符与此一致)
    let webhook_kinds = [
        ChannelKind::Feishu,
        ChannelKind::Wecom,
        ChannelKind::Dingtalk,
        ChannelKind::Slack,
        ChannelKind::Discord,
        ChannelKind::Generic,
    ];
    for kind in ChannelKind::ALL {
        assert_eq!(kind.webhook_required(), webhook_kinds.contains(&kind));
    }
}

// ── 飞书(本轮未改动,断言保持原样) ───────────────────────────────────

#[test]
fn sign_matches_feishu_documented_algorithm() {
    // 期望值由飞书文档算法独立计算:
    // Base64(HmacSHA256(key = "{timestamp}\n{secret}", data = ""))
    assert_eq!(
        feishu::sign(1599360473, "test-secret"),
        "wSds2BzzFIIGf/WrhUO+NI1q/9j+FRJd3JNHKAq0NZY="
    );
    assert_eq!(
        feishu::sign(1700000000, "abc123"),
        "J0suvZQ7pBIXibHw5hyQvuZiXVa3ct5lilLN472FoLk="
    );
    assert_ne!(
        feishu::sign(1700000000, "abc123"),
        feishu::sign(1700000001, "abc123")
    );
}

#[test]
fn payload_is_interactive_card_with_signature_only_when_secret_set() {
    let message = NotifyMessage {
        title: "标题".into(),
        template: "blue".into(),
        markdown: "正文".into(),
        event: EVENT_TEST.into(),
    };
    let unsigned = feishu::build_payload("", 1700000000, &message);
    assert_eq!(unsigned["msg_type"], "interactive");
    assert_eq!(unsigned["card"]["schema"], "2.0");
    assert_eq!(unsigned["card"]["header"]["title"]["content"], "标题");
    assert_eq!(unsigned["card"]["body"]["elements"][0]["content"], "正文");
    assert!(unsigned.get("sign").is_none());
    assert!(unsigned.get("timestamp").is_none());
    assert_eq!(unsigned["card"]["config"]["update_multi"], true);

    let signed = feishu::build_payload("abc123", 1700000000, &message);
    assert_eq!(signed["timestamp"], "1700000000");
    assert_eq!(signed["sign"], feishu::sign(1700000000, "abc123"));
}

/// 飞书真实截断路径的回归钉:卡片正文超长时必须被 `feishu::truncate_markdown`
/// 截到 3500 字符并补上提示语(通用 `truncate_for` 不参与飞书投递,不能靠它兜底)。
#[test]
fn payload_truncates_overlong_markdown_by_chars() {
    let message = NotifyMessage {
        title: "t".into(),
        template: "blue".into(),
        markdown: "字".repeat(feishu::MAX_MARKDOWN_CHARS + 50),
        event: EVENT_TEST.into(),
    };
    let payload = feishu::build_payload("", 1, &message);
    let content = payload["card"]["body"]["elements"][0]["content"]
        .as_str()
        .unwrap();
    assert!(content.chars().count() > feishu::MAX_MARKDOWN_CHARS);
    assert!(content.ends_with("完整内容请在 RepoMeow 内查看)"));
    assert!(content.starts_with(&"字".repeat(100)));
}

#[test]
fn payload_update_multi_must_be_true() {
    let message = NotifyMessage {
        title: "标题".into(),
        template: "blue".into(),
        markdown: "正文".into(),
        event: EVENT_TEST.into(),
    };
    let payload = feishu::build_payload("", 1, &message);
    assert_eq!(
        payload["card"]["config"]["update_multi"], true,
        "update_multi=false 会被飞书以业务码 11246 拒绝"
    );
}

#[test]
fn feishu_request_shape_is_unchanged() {
    let channel = minimal_channel(ChannelKind::Feishu);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.method, "POST");
    assert_eq!(built.url, channel.webhook_url);
    let RequestBody::Json(payload) = built.body else {
        panic!("飞书必须是 JSON 请求体");
    };
    assert_eq!(payload["msg_type"], "interactive");
    assert_eq!(payload["card"]["schema"], "2.0");
    // 无密钥时不附加签名
    assert!(payload.get("sign").is_none());
}

#[test]
fn parse_response_accepts_success_and_rejects_business_error() {
    let ok = feishu::parse_response(200, r#"{"code":0,"msg":"success","data":{}}"#);
    assert!(ok.ok);
    assert_eq!(ok.http_status, Some(200));
    assert_eq!(ok.detail, "success");

    let legacy = feishu::parse_response(200, r#"{"StatusCode":0,"StatusMessage":"success"}"#);
    assert!(legacy.ok);

    let sign_fail = feishu::parse_response(
        200,
        r#"{"code":19021,"msg":"sign match fail or timestamp is not within one hour from current time"}"#,
    );
    assert!(!sign_fail.ok);
    assert!(sign_fail.detail.contains("19021"));
    assert!(sign_fail.detail.contains("sign match fail"));

    let http_fail = feishu::parse_response(429, "too many requests");
    assert!(!http_fail.ok);
    assert_eq!(http_fail.http_status, Some(429));
    assert!(http_fail.detail.contains("429"));
}

// ── 钉钉加签(与飞书算法不同) ─────────────────────────────────────────

#[test]
fn dingtalk_sign_matches_independently_computed_golden_vectors() {
    // 黄金向量由 Python 标准库独立计算(与 Rust 实现无共享代码):
    //   string_to_sign = f"{timestamp}\n{secret}"
    //   sign = quote(base64(hmac_sha256(key=secret, data=string_to_sign)), safe="")
    // Python:
    //   hmac.new(secret.encode(), f"{ts}\n{secret}".encode(), hashlib.sha256).digest()
    //   -> base64.b64encode(...).decode() -> urllib.parse.quote(..., safe="")
    assert_eq!(
        webhook_bots::dingtalk::sign(1700000000000, "SECtestsecret"),
        "7LVwF0dAF3%2F%2BMRRulbpE4y72Ogzykc6bS2nG4I99T4s%3D"
    );
    assert_eq!(
        webhook_bots::dingtalk::sign(1600000000000, "abc123"),
        "Km3jbDFsdMpNYEfrcXwtCrlfEvt8nTe%2FL9GCGBCZPKo%3D"
    );
    // 同一密钥不同时间戳必须不同
    assert_ne!(
        webhook_bots::dingtalk::sign(1700000000000, "abc123"),
        webhook_bots::dingtalk::sign(1700000001000, "abc123")
    );
}

#[test]
fn dingtalk_signed_url_appends_query_and_encodes_sign() {
    let url = webhook_bots::dingtalk::signed_url(
        "https://oapi.dingtalk.com/robot/send?access_token=abc",
        1700000000000,
        "SECtestsecret",
    );
    assert!(url.starts_with("https://oapi.dingtalk.com/robot/send?access_token=abc&timestamp="));
    assert!(url.contains("&sign=7LVwF0dAF3%2F%2BMRRulbpE4y72Ogzykc6bS2nG4I99T4s%3D"));
    // sign 里的 `/` `+` `=` 必须被百分号编码:出现裸的这三个字符即编码失败
    let sign_part = url.split("&sign=").nth(1).unwrap();
    assert!(!sign_part.contains('/'), "{sign_part}");
    assert!(!sign_part.contains('+'), "{sign_part}");
    assert!(!sign_part.contains('='), "{sign_part}");

    // 原地址没有 query 时用 `?`
    let plain =
        webhook_bots::dingtalk::signed_url("https://oapi.dingtalk.com/robot/send", 1, "secret");
    assert!(plain.contains("?timestamp=1&sign="));
}

#[test]
fn dingtalk_request_attaches_only_timestamp_and_sign_in_url() {
    let mut channel = minimal_channel(ChannelKind::Dingtalk);
    assert!(channel.secret.is_empty());
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, channel.webhook_url, "无密钥时 URL 必须原样");
    let RequestBody::Json(payload) = built.body else {
        panic!("钉钉必须是 JSON 请求体");
    };
    assert_eq!(payload["msgtype"], "markdown");
    assert_eq!(payload["markdown"]["title"], "RepoMeow · 通知测试");
    assert_eq!(payload["markdown"]["text"], "正文 **markdown**");
    assert!(
        payload.get("sign").is_none(),
        "钉钉签名在 URL 上,不在请求体"
    );

    channel.secret = "SECtestsecret".into();
    let built = build_request(&channel, &message()).unwrap();
    assert!(built.url.contains("timestamp="));
    assert!(built.url.contains("sign="));
}

#[test]
fn percent_encode_is_strict_rfc3986() {
    assert_eq!(percent_encode("a b"), "a%20b");
    assert_eq!(percent_encode("+/="), "%2B%2F%3D");
    assert_eq!(percent_encode("~-_.!*'()"), "~-_.%21%2A%27%28%29");
    assert_eq!(percent_encode("中文"), "%E4%B8%AD%E6%96%87");
    // 路径段保留 `:`(Telegram bot token 形如 123:abc)
    assert_eq!(path_encode("123:abc"), "123:abc");
    assert_eq!(path_encode("a/b"), "a%2Fb");
}

// ── 各渠道请求形状 ─────────────────────────────────────────────────────

fn request_json(channel: &NotifyChannel) -> serde_json::Value {
    match build_request(channel, &message()).unwrap().body {
        RequestBody::Json(value) => value,
        other => panic!("期望 JSON 请求体,实际 {other:?}"),
    }
}

fn request_body_string(channel: &NotifyChannel) -> String {
    match build_request(channel, &message()).unwrap().body {
        RequestBody::Form(body) | RequestBody::Text(body) => body,
        other => panic!("期望表单/文本请求体,实际 {other:?}"),
    }
}

#[test]
fn wecom_request_is_markdown_message() {
    let channel = minimal_channel(ChannelKind::Wecom);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, channel.webhook_url);
    let payload = request_json(&channel);
    assert_eq!(payload["msgtype"], "markdown");
    assert_eq!(payload["markdown"]["content"], "正文 **markdown**");
}

#[test]
fn slack_and_discord_use_their_own_body_field() {
    let slack = minimal_channel(ChannelKind::Slack);
    let payload = request_json(&slack);
    assert_eq!(payload["text"], "正文 **markdown**");
    assert!(payload.get("content").is_none());

    let discord = minimal_channel(ChannelKind::Discord);
    let payload = request_json(&discord);
    assert_eq!(payload["content"], "正文 **markdown**");
    assert!(payload.get("text").is_none());
}

#[test]
fn generic_request_carries_event_title_markdown_and_optional_bearer() {
    let mut channel = minimal_channel(ChannelKind::Generic);
    let built = build_request(&channel, &message()).unwrap();
    assert!(built.headers.is_empty());
    let payload = request_json(&channel);
    assert_eq!(payload["event"], EVENT_TEST);
    assert_eq!(payload["title"], "RepoMeow · 通知测试");
    assert_eq!(payload["markdown"], "正文 **markdown**");
    assert_eq!(payload["at"], "");

    channel.secret = "generic-token".into();
    let built = build_request(&channel, &message()).unwrap();
    let header = built
        .headers
        .iter()
        .find(|(name, _)| *name == "Authorization")
        .expect("有密钥时必须带 Authorization");
    assert_eq!(header.1, "Bearer generic-token");
}

#[test]
fn wechat_relays_build_expected_form_and_json() {
    let mut channel = minimal_channel(ChannelKind::Wechat);
    channel.secret = "SCT123456abc".into();
    channel
        .options
        .insert("provider".into(), "serverchan".into());
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://sctapi.ftqq.com/SCT123456abc.send");
    let body = request_body_string(&channel);
    assert!(body.contains("title="), "{body}");
    assert!(body.contains("desp="), "{body}");
    assert!(body.contains(super::percent_encode("正文 **markdown**").as_str()));

    channel.options.insert("provider".into(), "pushplus".into());
    channel.secret = "pushplus-token-1234".into();
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://www.pushplus.plus/send");
    let payload = request_json(&channel);
    assert_eq!(payload["token"], "pushplus-token-1234");
    assert_eq!(payload["template"], "markdown");
    assert_eq!(payload["title"], "RepoMeow · 通知测试");
    assert_eq!(payload["content"], "正文 **markdown**");

    channel.options.insert("provider".into(), "wxpusher".into());
    channel.secret = "AT_appToken_1234".into();
    channel.options.insert("uids".into(), "UID_a,UID_b".into());
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://wxpusher.zjiecode.com/api/send/message");
    let payload = request_json(&channel);
    assert_eq!(payload["appToken"], "AT_appToken_1234");
    assert_eq!(payload["contentType"], 3);
    assert_eq!(payload["summary"], "RepoMeow · 通知测试");
    assert_eq!(payload["uids"], serde_json::json!(["UID_a", "UID_b"]));
}

#[test]
fn onebot_uses_group_and_private_endpoints_with_numeric_target() {
    let mut channel = minimal_channel(ChannelKind::Qq);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "http://127.0.0.1:3000/send_group_msg");
    let payload = request_json(&channel);
    assert_eq!(payload["group_id"], serde_json::json!(123456));
    assert_eq!(payload["message"], "正文 **markdown**");
    assert!(
        built.headers.is_empty(),
        "未配 token 时不应带 Authorization"
    );

    // 私聊
    channel
        .options
        .insert("targetType".into(), "private".into());
    channel.options.insert("targetId".into(), "10001".into());
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "http://127.0.0.1:3000/send_private_msg");
    let payload = request_json(&channel);
    assert_eq!(payload["user_id"], serde_json::json!(10001));
    assert!(payload.get("group_id").is_none());

    // 自建实现开启 access token 时带 Bearer
    channel.secret = "onebot-token".into();
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(
        built
            .headers
            .iter()
            .find(|(name, _)| *name == "Authorization")
            .unwrap()
            .1,
        "Bearer onebot-token"
    );
    // 根地址尾部分隔符不会产生双斜杠
    channel.webhook_url = "http://127.0.0.1:3000/".into();
    assert_eq!(
        build_request(&channel, &message()).unwrap().url,
        "http://127.0.0.1:3000/send_private_msg"
    );
}

#[test]
fn qmsg_builds_form_with_optional_target() {
    let mut channel = minimal_channel(ChannelKind::Qq);
    channel.options.insert("provider".into(), "qmsg".into());
    channel.options.remove("targetType");
    channel.options.remove("targetId");
    channel.secret = "qmsg-key-1234".into();
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://qmsg.zendee.cn/send/qmsg-key-1234");
    let body = request_body_string(&channel);
    assert!(body.starts_with("msg="), "{body}");
    assert!(!body.contains("qq="), "targetId 为空时不带 qq 字段: {body}");

    channel.options.insert("targetId".into(), "10001".into());
    let body = request_body_string(&channel);
    assert!(body.contains("qq=10001"), "{body}");
}

#[test]
fn push_services_build_expected_requests() {
    // Telegram:token 在路径里,正文为纯文本(不带 parse_mode)
    let channel = minimal_channel(ChannelKind::Telegram);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(
        built.url,
        "https://api.telegram.org/bot12345:bot-token/sendMessage"
    );
    let payload = request_json(&channel);
    assert_eq!(payload["chat_id"], "@repomeow");
    assert!(payload["text"]
        .as_str()
        .unwrap()
        .contains("RepoMeow · 通知测试"));
    assert!(payload.get("parse_mode").is_none());

    // Bark:device key 在路径里,带 group
    let channel = minimal_channel(ChannelKind::Bark);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://api.day.app/device-key-1234");
    let payload = request_json(&channel);
    assert_eq!(payload["title"], "RepoMeow · 通知测试");
    assert_eq!(payload["body"], "正文 **markdown**");
    assert_eq!(payload["group"], "RepoMeow");

    // ntfy:默认官方服务 + Topic 路径 + ASCII Title 头 + Markdown 头
    let channel = minimal_channel(ChannelKind::Ntfy);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://ntfy.sh/repomeow");
    assert_eq!(
        built
            .headers
            .iter()
            .find(|(name, _)| *name == "Title")
            .unwrap()
            .1,
        "RepoMeow" // 非 ASCII 的 `·` 被过滤,尾部空格被 trim
    );
    assert_eq!(
        built
            .headers
            .iter()
            .find(|(name, _)| *name == "Markdown")
            .unwrap()
            .1,
        "yes"
    );
    assert!(request_body_string(&channel).contains("正文 **markdown**"));

    // ntfy:自建 server(尾部斜杠被归一)
    let mut custom = minimal_channel(ChannelKind::Ntfy);
    custom
        .options
        .insert("server".into(), "https://ntfy.example.com".into());
    assert_eq!(
        build_request(&custom, &message()).unwrap().url,
        "https://ntfy.example.com/repomeow"
    );

    // Gotify:server/message + X-Gotify-Key 头
    let channel = minimal_channel(ChannelKind::Gotify);
    let built = build_request(&channel, &message()).unwrap();
    assert_eq!(built.url, "https://gotify.example.com/message");
    assert_eq!(
        built
            .headers
            .iter()
            .find(|(name, _)| *name == "X-Gotify-Key")
            .unwrap()
            .1,
        "gotify-token-1234"
    );
    let payload = request_json(&channel);
    assert_eq!(payload["priority"], 5);
    assert_eq!(payload["message"], "正文 **markdown**");
}

#[test]
fn every_kind_builds_and_parses_a_minimal_channel() {
    for kind in ChannelKind::ALL {
        let channel = minimal_channel(kind);
        let built = build_request(&channel, &message())
            .unwrap_or_else(|error| panic!("{} build_request 失败: {error}", kind.as_str()));
        assert_eq!(built.method, "POST", "{} 必须用 POST", kind.as_str());
        assert!(
            built.url.starts_with("http://") || built.url.starts_with("https://"),
            "{} 的 URL 必须是 http(s): {}",
            kind.as_str(),
            built.url
        );
        let result = parse_response(&channel, 200, success_body(kind));
        assert!(
            result.ok,
            "{} 的成功响应应判成功: {}",
            kind.as_str(),
            result.detail
        );
    }
}

#[test]
fn every_kind_fails_when_business_code_is_non_zero() {
    for kind in ChannelKind::ALL {
        let channel = minimal_channel(kind);
        // Discord / Generic 没有业务码,用 HTTP 429 表达失败
        let (status, body) = if matches!(kind, ChannelKind::Discord | ChannelKind::Generic) {
            (429, business_failure(kind))
        } else {
            (200, business_failure(kind))
        };
        let result = parse_response(&channel, status, body);
        assert!(
            !result.ok,
            "{} 的业务失败必须判失败: {}",
            kind.as_str(),
            result.detail
        );
        assert!(
            result.detail.contains(failure_marker(kind)),
            "{} 的 detail 必须带原始码/文案: {}",
            kind.as_str(),
            result.detail
        );
    }
}

#[test]
fn truncation_limits_are_per_kind_and_bilingual() {
    // (kind, 上限计量方式);字节上限必须按字节量,否则中文正文会被服务端拒收
    let expected: [(ChannelKind, MarkdownLimit); 12] = [
        (ChannelKind::Feishu, MarkdownLimit::Chars(3500)),
        (ChannelKind::Wecom, MarkdownLimit::Bytes(4096)),
        (ChannelKind::Dingtalk, MarkdownLimit::Bytes(18000)),
        (ChannelKind::Wechat, MarkdownLimit::Chars(8000)),
        (ChannelKind::Qq, MarkdownLimit::Chars(2000)),
        (ChannelKind::Telegram, MarkdownLimit::Chars(4000)),
        (ChannelKind::Slack, MarkdownLimit::Chars(39000)),
        (ChannelKind::Discord, MarkdownLimit::Chars(2000)),
        (ChannelKind::Bark, MarkdownLimit::Chars(3000)),
        (ChannelKind::Ntfy, MarkdownLimit::Bytes(4096)),
        (ChannelKind::Gotify, MarkdownLimit::Chars(8000)),
        (ChannelKind::Generic, MarkdownLimit::Chars(8000)),
    ];
    assert_eq!(expected.len(), ChannelKind::ALL.len());
    for (kind, limit) in expected {
        assert_eq!(markdown_limit(kind), limit, "{} 上限不符", kind.as_str());
        let total = limit.total();
        // 中文长正文:字符数与字节数差 3 倍,正好暴露「按字符当字节」的缺陷
        let long = "字".repeat(total + 100);
        let truncated = truncate_for(kind, &long);
        assert!(
            truncated.ends_with(TRUNCATION_SUFFIX),
            "{} 截断提示不符: {}",
            kind.as_str(),
            truncated
        );
        // 截断提示语计入上限:输出总量(按该渠道的计量方式)不得超过上限
        assert!(
            limit.measure(&truncated) <= total,
            "{} 截断后仍超限: {} / {}",
            kind.as_str(),
            limit.measure(&truncated),
            total
        );
        // 未超长时原样返回
        assert_eq!(truncate_for(kind, "短正文"), "短正文");
    }
    // 截断提示必须中英双语
    assert!(TRUNCATION_SUFFIX.contains("已截断"));
    assert!(TRUNCATION_SUFFIX.contains("truncated"));
}

/// 缺陷 F2 的钉:企业微信 markdown content 上限 4096 **字节**。
/// 旧实现按 4000 字符截断,4000 个汉字是 12000 字节,长中文日报必被 40058 拒收。
#[test]
fn wecom_content_never_exceeds_4096_bytes_for_chinese_reports() {
    let mut channel = minimal_channel(ChannelKind::Wecom);
    channel.webhook_url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".into();
    for chars in [0usize, 100, 1300, 1365, 1366, 2000, 4000, 8000] {
        let message = NotifyMessage {
            title: "RepoMeow · 通知测试".into(),
            template: "grey".into(),
            markdown: "中".repeat(chars),
            event: EVENT_TEST.into(),
        };
        let RequestBody::Json(payload) = build_request(&channel, &message).unwrap().body else {
            panic!("企业微信必须是 JSON 请求体");
        };
        let content = payload["markdown"]["content"].as_str().unwrap();
        assert!(
            content.len() <= 4096,
            "{chars} 字中文的 content 是 {} 字节,超过企业微信 4096 字节上限",
            content.len()
        );
        // 没超限时一个字符都不能少
        if chars <= 1300 {
            assert_eq!(content, message.markdown, "{chars} 字不应被截断");
        }
    }
}

/// ntfy 的 message-size-limit 也是 4096 字节,且上限按**整条 body**(标题+正文)计
#[test]
fn ntfy_body_never_exceeds_4096_bytes_including_title() {
    let channel = minimal_channel(ChannelKind::Ntfy);
    for chars in [0usize, 1000, 1400, 2000, 4000, 8000] {
        let message = NotifyMessage {
            title: "📦 RepoMeow 代码更新".into(),
            template: "green".into(),
            markdown: "中".repeat(chars),
            event: EVENT_GIT_UPDATE.into(),
        };
        let RequestBody::Text(body) = build_request(&channel, &message).unwrap().body else {
            panic!("ntfy 必须是纯文本请求体");
        };
        assert!(
            body.len() <= 4096,
            "{chars} 字中文的 ntfy body 是 {} 字节",
            body.len()
        );
        assert!(body.starts_with(&message.title));
    }
}

/// Telegram 的 text 按字符计(上限 4096),标题与正文拼接后也必须在上限内
#[test]
fn telegram_text_stays_within_char_limit_including_title() {
    let channel = minimal_channel(ChannelKind::Telegram);
    let message = NotifyMessage {
        title: "RepoMeow · 通知测试".into(),
        template: "grey".into(),
        markdown: "字".repeat(6000),
        event: EVENT_TEST.into(),
    };
    let RequestBody::Json(payload) = build_request(&channel, &message).unwrap().body else {
        panic!("Telegram 必须是 JSON 请求体");
    };
    let text = payload["text"].as_str().unwrap();
    assert!(
        text.chars().count() <= 4000,
        "{} 字符",
        text.chars().count()
    );
    assert!(text.ends_with(TRUNCATION_SUFFIX));
}

/// 缺陷 F1 的钉:钉钉加签时间戳必须是**毫秒**,与飞书的秒级时间戳不同。
/// 只断言「URL 上有 timestamp」抓不到这个缺陷(秒级也能拼出合法 URL),
/// 所以这里断言量级:URL 里的 timestamp 与 now_ms() 相差 < 60s。
#[test]
fn dingtalk_signed_url_uses_millisecond_timestamp() {
    let mut channel = minimal_channel(ChannelKind::Dingtalk);
    channel.secret = "SECtestsecret".into();
    let before = crate::time_util::now_ms();
    let built = build_request(&channel, &message()).unwrap();
    let after = crate::time_util::now_ms();

    let timestamp: i64 = built
        .url
        .split("timestamp=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .and_then(|value| value.parse().ok())
        .expect("加签 URL 必须带 timestamp");
    assert!(
        (before..=after).contains(&timestamp),
        "timestamp={timestamp} 不在 [{before}, {after}] 区间:加签必须用毫秒时间戳"
    );
    assert!(timestamp > 1_000_000_000_000, "秒级时间戳 = 缺陷 F1");
    // 同一毫秒内若 before == after,签名必须与按该毫秒值独立计算的结果一致
    assert!(built.url.contains(&format!(
        "sign={}",
        webhook_bots::dingtalk::sign(timestamp, "SECtestsecret")
    )));
    // 飞书仍用秒级时间戳:不能被一起改成毫秒
    let mut feishu = minimal_channel(ChannelKind::Feishu);
    feishu.secret = "abc123".into();
    let RequestBody::Json(payload) = build_request(&feishu, &message()).unwrap().body else {
        panic!("飞书必须是 JSON 请求体");
    };
    let feishu_timestamp: i64 = payload["timestamp"].as_str().unwrap().parse().unwrap();
    assert!(
        feishu_timestamp < 100_000_000_000,
        "飞书签名时间戳必须仍是秒: {feishu_timestamp}"
    );
}

/// 交叉覆盖:四类事件 × 12 种渠道都必须能构造请求(新事件不能只在飞书上可用),
/// 且事件名要一路传到请求体(`generic` 的 `event` 字段)。
#[test]
fn every_event_works_on_every_kind() {
    let messages = [
        git_update_message(
            "zh-CN",
            "RepoMeow",
            "dev",
            "abcdef1234567890",
            &[commit("abcdef1234567890", "修复登录")],
        ),
        wiki_update_message(
            "zh-CN",
            "RepoMeow",
            &["总览".to_string(), "部署".to_string()],
        ),
        app_update_message("zh-CN", "0.2.26", "0.2.25", "## 修复\n- 修了 A"),
        report_message(
            "zh-CN",
            "日报定时任务",
            "2026-12-02",
            &["RepoMeow".to_string()],
            "## 今日完成",
        ),
    ];
    assert_eq!(
        messages
            .iter()
            .map(|m| m.event.as_str())
            .collect::<Vec<_>>(),
        vec![
            EVENT_GIT_UPDATE,
            EVENT_WIKI_UPDATE,
            EVENT_APP_UPDATE,
            EVENT_REPORT,
        ]
    );
    for kind in ChannelKind::ALL {
        let channel = minimal_channel(kind);
        for message in &messages {
            let built = build_request(&channel, message).unwrap_or_else(|error| {
                panic!(
                    "{} × {} 构造请求失败: {error}",
                    kind.as_str(),
                    message.event
                )
            });
            assert!(
                built.url.starts_with("http://") || built.url.starts_with("https://"),
                "{} × {} 的 URL 不是 http(s): {}",
                kind.as_str(),
                message.event,
                built.url
            );
        }
    }
    // 事件名不是摆设:generic 请求体里的 event 必须等于消息事件
    let generic = minimal_channel(ChannelKind::Generic);
    for message in &messages {
        let RequestBody::Json(payload) = build_request(&generic, message).unwrap().body else {
            panic!("generic 必须是 JSON 请求体");
        };
        assert_eq!(payload["event"], message.event.as_str());
    }
}

// ── options 归一 ───────────────────────────────────────────────────────

#[test]
fn normalize_options_keeps_whitelist_only_and_normalizes_values() {
    let mut raw: HashMap<String, String> = HashMap::new();
    raw.insert("provider".into(), " PushPlus ".into());
    raw.insert("uids".into(), " UID1 ,, UID2  UID1\n".into());
    raw.insert("endpoint".into(), "https://evil.example.com".into());
    raw.insert("unknown".into(), "x".into());
    let options = normalize_options(ChannelKind::Wechat, &raw);
    assert_eq!(
        options.get("provider").map(String::as_str),
        Some("pushplus")
    );
    assert_eq!(
        options.get("uids").map(String::as_str),
        Some("UID1,UID2"),
        "uids 需按逗号/空白分隔并去重"
    );
    assert!(!options.contains_key("endpoint"), "未白名单的 key 必须丢弃");
    assert!(!options.contains_key("unknown"));

    // 微信不接受 qq 的 key,反之亦然
    let qq_options = normalize_options(ChannelKind::Qq, &raw);
    assert_eq!(
        qq_options.get("provider").map(String::as_str),
        Some("pushplus"),
        "值只做大小写归一,取值合法性由校验负责"
    );
    assert!(!qq_options.contains_key("uids"));

    // server 去掉尾部分隔符
    let mut server: HashMap<String, String> = HashMap::new();
    server.insert("server".into(), " https://gotify.example.com/ ".into());
    server.insert("topic".into(), " repomeow ".into());
    let gotify = normalize_options(ChannelKind::Gotify, &server);
    assert_eq!(
        gotify.get("server").map(String::as_str),
        Some("https://gotify.example.com")
    );
    assert!(!gotify.contains_key("topic"));

    // 无 options 的 kind 一律清空
    assert!(normalize_options(ChannelKind::Slack, &raw).is_empty());
}

#[test]
fn options_roundtrip_through_storage_and_view() {
    let mut conn = test_conn();
    let mut input = minimal_input(ChannelKind::Wechat, "c-wechat");
    input.options.insert("provider".into(), " WxPusher ".into());
    input.options.insert("uids".into(), "UID1 UID2,UID1".into());
    input.options.insert("junk".into(), "dropped".into());
    write_channels(&mut conn, &[input]).unwrap();

    let stored = &list_channels(&conn).unwrap()[0].0;
    assert_eq!(stored.kind, "wechat");
    assert_eq!(stored.option("provider"), "wxpusher");
    assert_eq!(stored.option("uids"), "UID1,UID2");
    assert!(!stored.options.contains_key("junk"), "未知 key 不应落库");

    let (channel, created_at, updated_at) = list_channels(&conn).unwrap().remove(0);
    let view = channel_view(channel, created_at, updated_at);
    assert_eq!(
        view.options.get("provider").map(String::as_str),
        Some("wxpusher")
    );
    assert_eq!(
        view.options.get("uids").map(String::as_str),
        Some("UID1,UID2")
    );
}

// ── 校验 ───────────────────────────────────────────────────────────────

#[test]
fn every_valid_kind_saves_and_lists() {
    let mut conn = test_conn();
    let inputs: Vec<NotifyChannelInput> = ChannelKind::ALL
        .into_iter()
        .zip(0..)
        .map(|(kind, index)| minimal_input(kind, &format!("c{index}")))
        .collect();
    write_channels(&mut conn, &inputs).unwrap();
    let channels = list_channels(&conn).unwrap();
    assert_eq!(channels.len(), ChannelKind::ALL.len());
    let kinds: Vec<String> = channels
        .into_iter()
        .map(|(channel, _, _)| channel.kind)
        .collect();
    for kind in ChannelKind::ALL {
        assert!(
            kinds.contains(&kind.as_str().to_string()),
            "{} 应已保存",
            kind.as_str()
        );
    }
}

#[test]
fn unknown_kind_is_rejected_readably() {
    let mut conn = test_conn();
    let url = "https://open.feishu.cn/open-apis/bot/v2/hook/abc";
    let mut unknown = channel_input("c-unknown", url);
    unknown.kind = "unknown".into();
    let error = write_channels(&mut conn, &[unknown]).unwrap_err();
    assert!(error.is_code(ErrorCode::NotifyChannelInvalid));
    let message = format!("{error}");
    assert!(message.contains("unsupported kind: unknown"), "{message}");
    // 旧用例里「拒绝 slack」现在必须通过(slack 已是合法 kind)
    let mut slack = channel_input("c-slack", "https://hooks.slack.com/services/T/B/X");
    slack.kind = "slack".into();
    assert!(write_channels(&mut conn, &[slack]).is_ok());
}

#[test]
fn required_webhook_kinds_reject_empty_url() {
    let mut conn = test_conn();
    for kind in [
        ChannelKind::Feishu,
        ChannelKind::Wecom,
        ChannelKind::Dingtalk,
        ChannelKind::Slack,
        ChannelKind::Discord,
        ChannelKind::Generic,
    ] {
        for bad in ["", "file:///etc/passwd", "not-a-url"] {
            let mut input = minimal_input(kind, "c-bad");
            input.webhook_url = bad.into();
            let error = write_channels(&mut conn, &[input]).unwrap_err();
            assert!(error.is_code(ErrorCode::NotifyChannelInvalid));
        }
    }
}

#[test]
fn fixed_endpoint_kinds_ignore_user_webhook() {
    let mut conn = test_conn();
    // 用户在固定端点的渠道里填了地址:一律归一为空串,不会被投递到该地址
    for kind in [
        ChannelKind::Wechat,
        ChannelKind::Telegram,
        ChannelKind::Bark,
        ChannelKind::Ntfy,
        ChannelKind::Gotify,
    ] {
        let mut input = minimal_input(kind, &format!("c-{}", kind.as_str()));
        input.webhook_url = "https://example.com/should-be-ignored".into();
        write_channels(&mut conn, &[input]).unwrap();
    }
    for (channel, _, _) in list_channels(&conn).unwrap() {
        assert!(
            channel.webhook_url.is_empty(),
            "{} 的 webhook 必须存空串,实际 {}",
            channel.kind,
            channel.webhook_url
        );
    }
}

#[test]
fn required_options_are_enforced() {
    let mut conn = test_conn();
    let cases: Vec<NotifyChannelInput> = vec![
        {
            // wxpusher 必须有至少一个 uid
            let mut input = minimal_input(ChannelKind::Wechat, "c1");
            input.options.insert("provider".into(), "wxpusher".into());
            input.options.remove("uids");
            input
        },
        {
            // 微信 provider 取值必须在白名单里
            let mut input = minimal_input(ChannelKind::Wechat, "c2");
            input.options.insert("provider".into(), "wecom".into());
            input
        },
        {
            // telegram 缺 chatId
            let mut input = minimal_input(ChannelKind::Telegram, "c3");
            input.options.remove("chatId");
            input
        },
        {
            // ntfy 缺 topic
            let mut input = minimal_input(ChannelKind::Ntfy, "c4");
            input.options.remove("topic");
            input
        },
        {
            // gotify 缺 server
            let mut input = minimal_input(ChannelKind::Gotify, "c5");
            input.options.remove("server");
            input
        },
        {
            // qq 缺 targetId
            let mut input = minimal_input(ChannelKind::Qq, "c6");
            input.options.remove("targetId");
            input
        },
        {
            // qq 缺 targetType
            let mut input = minimal_input(ChannelKind::Qq, "c7");
            input.options.remove("targetType");
            input
        },
        {
            // qq provider 取值必须在白名单里
            let mut input = minimal_input(ChannelKind::Qq, "c8");
            input.options.insert("provider".into(), "official".into());
            input
        },
        {
            // onebot 必须填 webhook
            let mut input = minimal_input(ChannelKind::Qq, "c9");
            input.webhook_url = String::new();
            input
        },
    ];
    for input in cases {
        let error = write_channels(&mut conn, &[input]).unwrap_err();
        assert!(error.is_code(ErrorCode::NotifyChannelInvalid), "{error}");
    }
    // 一条都没写进去
    assert!(list_channels(&conn).unwrap().is_empty());
}

#[test]
fn qq_target_id_must_be_numeric() {
    let mut conn = test_conn();
    for (provider, target_id) in [("onebot", "abc123"), ("qmsg", "not-a-number")] {
        let mut input = minimal_input(ChannelKind::Qq, "c-qq");
        input.options.insert("provider".into(), provider.into());
        input.options.insert("targetId".into(), target_id.into());
        let error = write_channels(&mut conn, &[input]).unwrap_err();
        assert!(error.is_code(ErrorCode::NotifyChannelInvalid), "{error}");
    }
    // qmsg 的 targetId 可空(= 默认接收者)
    let mut input = minimal_input(ChannelKind::Qq, "c-qmsg");
    input.options.insert("provider".into(), "qmsg".into());
    input.options.remove("targetType");
    input.options.remove("targetId");
    input.secret = "qmsg-key".into();
    assert!(write_channels(&mut conn, &[input]).is_ok());
}

#[test]
fn required_credentials_are_enforced_but_retained_secret_counts() {
    let mut conn = test_conn();
    // 首次保存不给凭据 → 拒绝
    for kind in [
        ChannelKind::Wechat,
        ChannelKind::Telegram,
        ChannelKind::Bark,
        ChannelKind::Gotify,
    ] {
        let mut input = minimal_input(kind, "c-cred");
        input.secret = String::new();
        let error = write_channels(&mut conn, &[input]).unwrap_err();
        assert!(error.is_code(ErrorCode::NotifyChannelInvalid), "{error}");
    }
    // 给了凭据 → 通过;随后留空保存 = 保留原凭据(不报错)
    let mut input = minimal_input(ChannelKind::Bark, "c-bark");
    input.secret = "device-key".into();
    write_channels(&mut conn, &[input.clone()]).unwrap();
    input.secret = String::new();
    write_channels(&mut conn, &[input]).unwrap();
    assert_eq!(list_channels(&conn).unwrap()[0].0.secret, "device-key");
    // clearSecret 显式清除后,必须重新填写凭据才能保存
    let mut cleared = minimal_input(ChannelKind::Bark, "c-bark");
    cleared.clear_secret = true;
    assert!(write_channels(&mut conn, &[cleared]).is_err());
}

#[test]
fn write_and_list_channels_roundtrip_with_secret_preservation() {
    let mut conn = test_conn();
    let url = "https://open.feishu.cn/open-apis/bot/v2/hook/abc";
    let mut input = channel_input("c1", url);
    input.secret = "my-secret".into();
    write_channels(&mut conn, &[input]).unwrap();

    let channels = list_channels(&conn).unwrap();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].0.secret, "my-secret");
    assert_eq!(
        channels[0].0.events,
        vec![
            EVENT_GIT_UPDATE,
            EVENT_WIKI_UPDATE,
            EVENT_APP_UPDATE,
            EVENT_REPORT
        ]
    );
    assert!(channels[0].0.options.is_empty());
    let view = channel_view(channels[0].0.clone(), channels[0].1, channels[0].2);
    assert!(view.secret_set);
    assert_eq!(view.secret_preview, "****cret");
    assert!(!view.secret_preview.contains("my-secret"));

    // 再次保存时空 secret = 保留原密钥
    let update = channel_input("c1", url);
    write_channels(&mut conn, &[update]).unwrap();
    assert_eq!(list_channels(&conn).unwrap()[0].0.secret, "my-secret");

    // clearSecret = 显式清除
    let mut cleared = channel_input("c1", url);
    cleared.clear_secret = true;
    write_channels(&mut conn, &[cleared]).unwrap();
    assert_eq!(list_channels(&conn).unwrap()[0].0.secret, "");
}

#[test]
fn write_channels_validates_and_drops_removed_channels() {
    let mut conn = test_conn();
    let url = "https://open.feishu.cn/open-apis/bot/v2/hook/abc";
    write_channels(
        &mut conn,
        &[channel_input("c1", url), channel_input("c2", url)],
    )
    .unwrap();
    assert_eq!(list_channels(&conn).unwrap().len(), 2);
    write_channels(&mut conn, &[channel_input("c2", url)]).unwrap();
    let ids: Vec<String> = list_channels(&conn)
        .unwrap()
        .into_iter()
        .map(|(c, _, _)| c.id)
        .collect();
    assert_eq!(ids, vec!["c2".to_string()]);

    // 非法 webhook 整批拒绝,不写入任何条目
    let bad = [
        channel_input("c3", "file:///etc/passwd"),
        channel_input("c4", url),
    ];
    assert!(write_channels(&mut conn, &bad).is_err());
    assert!(list_channels(&conn)
        .unwrap()
        .into_iter()
        .all(|(c, _, _)| c.id != "c3" && c.id != "c4"));

    assert!(write_channels(
        &mut conn,
        &[channel_input("x", url), channel_input("x", url)]
    )
    .is_err());
    let mut no_id = channel_input("", url);
    no_id.id = String::new();
    assert!(write_channels(&mut conn, &[no_id]).is_err());
}

#[test]
fn normalize_events_keeps_known_values_in_stable_order() {
    assert_eq!(
        normalize_events(&[
            EVENT_REPORT.to_string(),
            "unknown".to_string(),
            EVENT_GIT_UPDATE.to_string(),
            EVENT_WIKI_UPDATE.to_string(),
            EVENT_APP_UPDATE.to_string(),
            EVENT_REPORT.to_string(),
            "hook_failure".to_string(),
        ]),
        vec![
            EVENT_GIT_UPDATE,
            EVENT_WIKI_UPDATE,
            EVENT_APP_UPDATE,
            EVENT_REPORT,
        ]
    );
    assert!(normalize_events(&[]).is_empty());
}

/// 新事件必须留在白名单里:漏加会让设置页勾选的新事件在保存时被静默过滤
#[test]
fn normalize_events_keeps_each_new_event_on_its_own() {
    for event in [EVENT_WIKI_UPDATE, EVENT_APP_UPDATE] {
        assert_eq!(
            normalize_events(&[event.to_string()]),
            vec![event.to_string()]
        );
    }
}

#[test]
fn notify_log_is_capped_and_ordered_desc() {
    let conn = test_conn();
    let channel = minimal_channel(ChannelKind::Feishu);
    let result = NotifySendResult {
        ok: true,
        http_status: Some(200),
        detail: "success".into(),
    };
    for _ in 0..(MAX_LOG_ROWS + 5) {
        insert_log(&conn, &channel, EVENT_TEST, &result).unwrap();
    }
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM notify_log", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, MAX_LOG_ROWS as i64);
    let log = list_log(&conn, 5).unwrap();
    assert_eq!(log.len(), 5);
    assert!(log[0].id > log[4].id);
    assert!(log[0].ok);
}

/// kind 变化时不继承旧凭据(服务端不变量,不只靠前端 clearSecret):
/// 把飞书渠道改成 telegram、secret 留空且未勾 clearSecret,旧签名密钥不能被当成 bot token。
#[test]
fn kind_change_never_inherits_old_secret() {
    let mut conn = test_conn();
    let mut feishu = channel_input("c1", "https://open.feishu.cn/open-apis/bot/v2/hook/abc");
    feishu.secret = "feishu-sign-secret".into();
    write_channels(&mut conn, &[feishu.clone()]).unwrap();
    assert_eq!(
        list_channels(&conn).unwrap()[0].0.secret,
        "feishu-sign-secret"
    );

    // 改成 telegram 且凭据留空:必须被拒绝(而不是悄悄沿用飞书密钥)
    let mut telegram = minimal_input(ChannelKind::Telegram, "c1");
    telegram.secret = String::new();
    telegram.clear_secret = false;
    let error = write_channels(&mut conn, &[telegram.clone()]).unwrap_err();
    assert!(error.is_code(ErrorCode::NotifyChannelInvalid), "{error}");
    // 失败不落库:仍是原来的飞书渠道
    let stored = &list_channels(&conn).unwrap()[0].0;
    assert_eq!(stored.kind, "feishu");
    assert_eq!(stored.secret, "feishu-sign-secret");

    // 同一 kind 内留空仍然保留原凭据(回归:这条语义不能被上面的修复破坏)
    let mut same_kind = channel_input("c1", "https://open.feishu.cn/open-apis/bot/v2/hook/abc");
    same_kind.secret = String::new();
    write_channels(&mut conn, &[same_kind]).unwrap();
    assert_eq!(
        list_channels(&conn).unwrap()[0].0.secret,
        "feishu-sign-secret"
    );

    // 改成 telegram 并显式填写新凭据:保存成功且存的是新凭据
    telegram.secret = "12345:bot-token".into();
    write_channels(&mut conn, &[telegram]).unwrap();
    let stored = &list_channels(&conn).unwrap()[0].0;
    assert_eq!(stored.kind, "telegram");
    assert_eq!(stored.secret, "12345:bot-token");
}

/// 微信三种中继的成功判据各不相同(serverchan code/errno=0、pushplus code=200、
/// wxpusher code=1000),逐 provider 各钉成功 + 业务失败一条。
#[test]
fn wechat_relay_providers_parse_success_and_failure() {
    let mut channel = minimal_channel(ChannelKind::Wechat);
    let cases = [
        (
            "serverchan",
            r#"{"code":0,"message":"","data":{}}"#,
            r#"{"code":40001,"message":"bad sendkey"}"#,
            "40001",
        ),
        (
            "pushplus",
            r#"{"code":200,"msg":"ok"}"#,
            r#"{"code":903,"msg":"token invalid"}"#,
            "903",
        ),
        (
            "wxpusher",
            r#"{"code":1000,"msg":"ok","data":[]}"#,
            r#"{"code":1001,"msg":"appToken invalid"}"#,
            "1001",
        ),
    ];
    for (provider, success, failure, marker) in cases {
        channel.options.insert("provider".into(), provider.into());
        channel.secret = format!("{provider}-secret");
        let ok = relay::wechat::parse_response(&channel, 200, success);
        assert!(ok.ok, "{provider} 成功响应应判成功: {}", ok.detail);
        let bad = relay::wechat::parse_response(&channel, 200, failure);
        assert!(!bad.ok, "{provider} 业务失败必须判失败");
        assert!(
            bad.detail.contains(marker),
            "{provider} 的 detail 必须带原始码: {}",
            bad.detail
        );
    }
}

/// QQ 两种接入方式的失败判据(OneBot retcode 非 0 / Qmsg success=false)
#[test]
fn qq_providers_parse_success_and_failure() {
    let mut channel = minimal_channel(ChannelKind::Qq);
    channel.options.insert("provider".into(), "onebot".into());
    assert!(onebot::parse_response(&channel, 200, r#"{"retcode":0,"status":"ok"}"#).ok);
    let bad = onebot::parse_response(&channel, 200, r#"{"retcode":1,"status":"failed"}"#);
    assert!(!bad.ok);
    assert!(bad.detail.contains("1"));

    channel.options.insert("provider".into(), "qmsg".into());
    channel.secret = "qmsg-key".into();
    assert!(onebot::parse_response(&channel, 200, r#"{"success":true}"#).ok);
    let bad = onebot::parse_response(&channel, 200, r#"{"success":false,"reason":"key error"}"#);
    assert!(!bad.ok);
    assert!(bad.detail.contains("key error"));
}

// ── 迁移 13 → 14 ───────────────────────────────────────────────────────

#[test]
fn migration_014_adds_options_to_existing_database() {
    // 用 001~013 的原始 SQL 造一个 user_version = 13 的完整旧库
    // (后续迁移会碰 report_history 等表,半个 schema 的老库不是真实升级路径)
    let conn = Connection::open_in_memory().unwrap();
    for sql in [
        include_str!("../../../migrations/001_init.sql"),
        include_str!("../../../migrations/002_favorite.sql"),
        include_str!("../../../migrations/003_pinned_commands.sql"),
        include_str!("../../../migrations/004_git_account_token_invalid.sql"),
        include_str!("../../../migrations/005_auto_pull.sql"),
        include_str!("../../../migrations/006_schedule_tag_ids.sql"),
        include_str!("../../../migrations/007_daily_previous_day.sql"),
        include_str!("../../../migrations/008_wiki_auto_update.sql"),
        include_str!("../../../migrations/009_ai_usage_log.sql"),
        include_str!("../../../migrations/010_ai_usage_cached_tokens.sql"),
        include_str!("../../../migrations/011_system_schedules.sql"),
        include_str!("../../../migrations/012_chat_history.sql"),
        include_str!("../../../migrations/013_notify_channels.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    conn.pragma_update(None, "user_version", 13).unwrap();
    conn.execute(
        "INSERT INTO notify_channels (id, name, kind, webhook_url, secret, enabled, events,
             created_at, updated_at) VALUES ('old', '飞书群', 'feishu', 'https://open.feishu.cn/x',
             'old-secret', 1, '[\"git_update\"]', 1, 2)",
        [],
    )
    .unwrap();

    // 迁移 014 = 通知渠道 options,015 = 报告作者维度;老库一路升到最新版本
    crate::db::migrations::run(&conn).expect("13 → 最新版本迁移应成功");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, crate::db::migrations::LATEST_VERSION);
    // 旧渠道数据不变,options 取默认 '{}'
    let (name, secret, options): (String, String, String) = conn
        .query_row(
            "SELECT name, secret, options FROM notify_channels WHERE id = 'old'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(name, "飞书群");
    assert_eq!(secret, "old-secret");
    assert_eq!(options, "{}");
    // 行为不变:飞书请求体仍然可构造
    let channel = minimal_channel(ChannelKind::Feishu);
    assert!(build_request(&channel, &message()).is_ok());
    // 幂等
    crate::db::migrations::run(&conn).expect("迁移必须幂等");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, crate::db::migrations::LATEST_VERSION);
}

// ── 脱敏 ───────────────────────────────────────────────────────────────

#[test]
fn scrub_removes_webhook_url_secret_and_long_tokens() {
    let channel = NotifyChannel {
        id: "c1".into(),
        name: "飞书".into(),
        kind: "feishu".into(),
        webhook_url: "https://open.feishu.cn/open-apis/bot/v2/hook/secret-token-1234".into(),
        secret: "sign-secret-9876".into(),
        options: HashMap::new(),
        enabled: true,
        events: vec![],
    };
    let detail = scrub(
        "request failed for https://open.feishu.cn/open-apis/bot/v2/hook/secret-token-1234 \
         with secret=sign-secret-9876 echo=APPToken_abcdef1234567890XY",
        &channel,
    );
    assert!(!detail.contains("secret-token-1234"));
    assert!(detail.contains("<webhook>"));
    assert!(!detail.contains("sign-secret-9876"));
    // 长 token 只保留末 4 位
    assert!(!detail.contains("APPToken_abcdef1234567890"));
    assert!(detail.contains("***"), "{detail}");
}

#[test]
fn body_token_echoed_by_server_never_reaches_detail() {
    // PushPlus 把 token 回显在 msg 里:HTTP 200 + code 非 0 时必须先脱敏再落库
    let token = "pushplus-token-abcdef123456";
    let mut channel = minimal_channel(ChannelKind::Wechat);
    channel.secret = token.into();
    channel.options.insert("provider".into(), "pushplus".into());
    let raw = relay::wechat::parse_response(
        &channel,
        200,
        r#"{"code":903,"msg":"token pushplus-token-abcdef123456 is invalid"}"#,
    );
    assert!(!raw.ok);
    assert!(raw.detail.contains("903"));
    assert!(raw.detail.contains(token), "假响应确实回显了 token");
    let scrubbed = scrub(&raw.detail, &channel);
    assert!(!scrubbed.contains(token), "{scrubbed}");
    // 只允许末 4 位以内残留
    assert!(
        !scrubbed.contains("pushplus-token-abcdef1234"),
        "{scrubbed}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_failure_detail_never_contains_credentials() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        // 服务端把 URL 里的 token 与密钥都回显出来
        let response = r#"{"errcode":93000,"errmsg":"invalid webhook url http://127.0.0.1/hook/leak-token-1234 secret=leak-secret-9876"}"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response.len(),
            response
        );
    });
    let channel = NotifyChannel {
        id: "c-leak".into(),
        name: "企业微信".into(),
        kind: "wecom".into(),
        webhook_url: format!("http://127.0.0.1:{}/hook/leak-token-1234", addr.port()),
        secret: "leak-secret-9876".into(),
        options: HashMap::new(),
        enabled: true,
        events: vec![],
    };
    let result = send_message(&channel, &message()).await;
    assert!(!result.ok);
    assert!(
        !result.detail.contains("leak-token-1234"),
        "{}",
        result.detail
    );
    assert!(
        !result.detail.contains("leak-secret-9876"),
        "{}",
        result.detail
    );
    server.join().unwrap();
}

// ── 真实 HTTP 投递(本地回环服务器,不出网) ─────────────────────────────

/// 读一个完整的 HTTP/1.1 请求(按 Content-Length 收完请求体),返回 (请求行+头, 体)
fn read_http_request(stream: &mut std::net::TcpStream) -> (String, String) {
    use std::io::Read;
    let mut raw: Vec<u8> = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..pos]).to_string();
            let content_length = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            let body_start = pos + 4;
            while raw.len() < body_start + content_length {
                let read = stream.read(&mut buf).unwrap_or(0);
                if read == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..read]);
            }
            return (
                head,
                String::from_utf8_lossy(&raw[body_start..]).to_string(),
            );
        }
        let read = stream.read(&mut buf).unwrap_or(0);
        if read == 0 {
            return (String::new(), String::new());
        }
        raw.extend_from_slice(&buf[..read]);
    }
}

/// 起一个只应答一次的本地回环服务器,返回 (地址, 收到请求的句柄)
fn spawn_loopback(
    response: &'static str,
) -> (
    std::net::SocketAddr,
    std::thread::JoinHandle<(String, String)>,
) {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response.len(),
            response
        );
        request
    });
    (addr, server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_posts_to_wecom_loopback() {
    let (addr, server) = spawn_loopback(r#"{"errcode":0,"errmsg":"ok"}"#);
    let channel = NotifyChannel {
        id: "c-wecom".into(),
        name: "企业微信".into(),
        kind: "wecom".into(),
        webhook_url: format!(
            "http://127.0.0.1:{}/cgi-bin/webhook/send?key=local",
            addr.port()
        ),
        secret: String::new(),
        options: HashMap::new(),
        enabled: true,
        events: vec![],
    };
    let result = send_message(&channel, &message()).await;
    assert!(result.ok, "{:?}", result.detail);
    let (head, body) = server.join().unwrap();
    assert!(
        head.starts_with("POST /cgi-bin/webhook/send?key=local HTTP/1.1"),
        "{head}"
    );
    assert!(head
        .to_ascii_lowercase()
        .contains("content-type: application/json"));
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["msgtype"], "markdown");
    assert_eq!(payload["markdown"]["content"], "正文 **markdown**");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_appends_dingtalk_sign_to_url() {
    let (addr, server) = spawn_loopback(r#"{"errcode":0,"errmsg":"ok"}"#);
    let channel = NotifyChannel {
        id: "c-dingtalk".into(),
        name: "钉钉".into(),
        kind: "dingtalk".into(),
        webhook_url: format!(
            "http://127.0.0.1:{}/robot/send?access_token=local",
            addr.port()
        ),
        secret: "SECtestsecret".into(),
        options: HashMap::new(),
        enabled: true,
        events: vec![],
    };
    let result = send_message(&channel, &message()).await;
    assert!(result.ok, "{:?}", result.detail);
    let (head, body) = server.join().unwrap();
    let request_line = head.lines().next().unwrap();
    assert!(
        request_line.contains("?access_token=local&timestamp="),
        "{request_line}"
    );
    // 真实 HTTP 路径也必须带**毫秒**时间戳:秒级在真实钉钉服务端会 100% 加签失败,
    // 而本地回环只看「URL 上有 timestamp」是抓不到的,所以这里判量级
    let timestamp: i64 = request_line
        .split("&timestamp=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .and_then(|value| value.parse().ok())
        .expect("请求行必须带 timestamp");
    assert!(
        timestamp > 1_000_000_000_000,
        "回环请求行上的 timestamp={timestamp} 不是毫秒"
    );
    assert!(
        timestamp <= crate::time_util::now_ms(),
        "timestamp={timestamp} 不能晚于当前毫秒时钟"
    );
    let sign = request_line
        .split("&sign=")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap();
    // 签名已百分号编码,且与独立黄金向量的算法一致(时间戳随机,校验结构)
    assert!(!sign.contains('/'));
    assert!(!sign.contains('+'));
    assert!(sign.ends_with("%3D"), "{sign}");
    // 签名必须与 URL 上的时间戳自洽(秒/毫秒混用会在这里对不上)
    assert_eq!(
        sign,
        webhook_bots::dingtalk::sign(timestamp, "SECtestsecret")
    );
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["msgtype"], "markdown");
    assert_eq!(payload["markdown"]["title"], "RepoMeow · 通知测试");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_posts_onebot_group_message() {
    let (addr, server) = spawn_loopback(r#"{"retcode":0,"status":"ok","data":{}}"#);
    let mut channel = minimal_channel(ChannelKind::Qq);
    channel.webhook_url = format!("http://127.0.0.1:{}", addr.port());
    let result = send_message(&channel, &message()).await;
    assert!(result.ok, "{:?}", result.detail);
    let (head, body) = server.join().unwrap();
    assert!(head.starts_with("POST /send_group_msg HTTP/1.1"), "{head}");
    assert!(!head.to_ascii_lowercase().contains("authorization"));
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["group_id"], serde_json::json!(123456));
    assert_eq!(payload["message"], "正文 **markdown**");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_surfaces_onebot_business_error() {
    let (addr, server) =
        spawn_loopback(r#"{"retcode":100,"status":"failed","wording":"bad target"}"#);
    let mut channel = minimal_channel(ChannelKind::Qq);
    channel.webhook_url = format!("http://127.0.0.1:{}", addr.port());
    let result = send_message(&channel, &message()).await;
    assert!(!result.ok);
    assert!(result.detail.contains("100"), "{}", result.detail);
    assert!(result.detail.contains("bad target"), "{}", result.detail);
    server.join().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_reports_feishu_business_error() {
    let (addr, server) = spawn_loopback(r#"{"code":19024,"msg":"Key Words Not Found"}"#);
    let channel = NotifyChannel {
        id: "c-local".into(),
        name: "本地回环".into(),
        kind: "feishu".into(),
        webhook_url: format!("http://127.0.0.1:{}/hook/local-token", addr.port()),
        secret: String::new(),
        options: HashMap::new(),
        enabled: true,
        events: vec![],
    };
    let result = send_message(&channel, &message()).await;
    assert!(!result.ok);
    assert!(result.detail.contains("19024"), "{}", result.detail);
    assert!(!result.detail.contains("local-token"));
    server.join().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_message_posts_signed_feishu_card_and_parses_success() {
    let (addr, server) = spawn_loopback(r#"{"code":0,"msg":"success","data":{}}"#);
    let channel = NotifyChannel {
        id: "c-local".into(),
        name: "本地回环".into(),
        kind: "feishu".into(),
        webhook_url: format!(
            "http://127.0.0.1:{}/open-apis/bot/v2/hook/local",
            addr.port()
        ),
        secret: "local-secret".into(),
        options: HashMap::new(),
        enabled: true,
        events: vec![EVENT_GIT_UPDATE.to_string()],
    };
    let message = git_update_message(
        "zh-CN",
        "RepoMeow",
        "dev",
        "abcdef1234567890",
        &[commit("abcdef1234567890", "新增通知渠道")],
    );
    let result = send_message(&channel, &message).await;
    assert!(result.ok, "投递应成功: {:?}", result.detail);
    assert_eq!(result.http_status, Some(200));

    let (head, body) = server.join().unwrap();
    assert!(
        head.starts_with("POST /open-apis/bot/v2/hook/local HTTP/1.1"),
        "{head}"
    );
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["msg_type"], "interactive");
    let timestamp = payload["timestamp"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert_eq!(payload["sign"], feishu::sign(timestamp, "local-secret"));
}

// ── URL 校验 ───────────────────────────────────────────────────────────

#[test]
fn validate_webhook_url_accepts_http_and_rejects_other_schemes() {
    assert!(validate_webhook_url("https://open.feishu.cn/open-apis/bot/v2/hook/abc").is_ok());
    assert!(validate_webhook_url("http://127.0.0.1:8080/hook").is_ok());
    assert!(validate_webhook_url("HTTPS://open.feishu.cn/open-apis/bot/v2/hook/abc").is_ok());
    assert!(validate_webhook_url("Http://127.0.0.1:8080/hook").is_ok());
    for bad in [
        "",
        "   ",
        "open.feishu.cn/open-apis/bot/v2/hook/abc",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "https://",
        "https://open feishu.cn/hook",
    ] {
        assert!(validate_webhook_url(bad).is_err(), "应拒绝 {bad:?}");
    }
}

// ── 消息内容 ───────────────────────────────────────────────────────────

#[test]
fn git_update_message_lists_branch_head_and_commits() {
    let commits = vec![
        commit("abcdef1234567890", "修复登录"),
        commit("0123456789", "补充测试"),
    ];
    let zh = git_update_message("zh-CN", "RepoMeow", "dev", "abcdef1234567890", &commits);
    assert_eq!(zh.title, "📦 RepoMeow 代码更新");
    assert_eq!(zh.template, "green");
    assert_eq!(zh.event, EVENT_GIT_UPDATE);
    assert!(zh.markdown.contains("**分支** `dev`"));
    assert!(zh.markdown.contains("**HEAD** `abcdef12`"));
    assert!(zh.markdown.contains("`abcdef12` 修复登录"));
    assert!(zh.markdown.contains("Alice"));

    let en = git_update_message(
        "en-US",
        "RepoMeow",
        "",
        "abcdef1234567890",
        &[commit("a", "fix")],
    );
    assert_eq!(en.title, "📦 RepoMeow code updated");
    assert!(en.markdown.contains("**Branch** `-`"));
    assert!(en.markdown.contains("**New commits**"));
}

#[test]
fn report_message_contains_range_projects_and_body() {
    let zh = report_message(
        "zh-CN",
        "日报定时任务",
        "2026-12-02",
        &["RepoMeow".to_string(), "Other".to_string()],
        "## 今日完成\n- 修复 A",
    );
    assert_eq!(zh.title, "📝 日报定时任务");
    assert_eq!(zh.template, "blue");
    assert_eq!(zh.event, EVENT_REPORT);
    assert!(zh.markdown.contains("**区间** 2026-12-02"));
    assert!(zh.markdown.contains("**项目** RepoMeow、Other"));
    assert!(zh.markdown.contains("## 今日完成"));

    let en = report_message("en-US", "Weekly", "12-01 ~ 12-07", &[], "done");
    assert!(en.markdown.contains("**Range** 12-01 ~ 12-07"));
    assert!(!en.markdown.contains("**Projects**"));
}

#[test]
fn test_message_is_bilingual() {
    assert!(test_message("zh-CN", "飞书群").title.contains("通知测试"));
    assert!(test_message("en-US", "Lark")
        .title
        .contains("test notification"));
}

#[test]
fn wiki_update_message_reports_count_and_titles() {
    let pages = vec![
        "总览".to_string(),
        "模块说明".to_string(),
        "部署".to_string(),
    ];
    let zh = wiki_update_message("zh-CN", "RepoMeow", &pages);
    assert_eq!(zh.title, "📚 RepoMeow Wiki 已更新");
    assert_eq!(zh.template, "turquoise");
    assert!(zh.markdown.contains("**更新页数** 3"));
    assert!(zh.markdown.contains("- 总览"));
    assert!(zh.markdown.contains("- 部署"));

    let en = wiki_update_message("en-US", "RepoMeow", &["Overview".to_string()]);
    assert_eq!(en.title, "📚 RepoMeow wiki updated");
    assert!(en.markdown.contains("**Pages updated** 1"));
    assert!(en.markdown.contains("- Overview"));
}

/// 标题很多时只列出前几条,其余折成一行概数,避免卡片正文被标题占满
#[test]
fn wiki_update_message_lists_only_a_preview_of_titles() {
    let pages: Vec<String> = (1..=(WIKI_UPDATE_PAGE_PREVIEW + 3))
        .map(|index| format!("页面{index}"))
        .collect();
    let zh = wiki_update_message("zh-CN", "RepoMeow", &pages);
    assert!(zh
        .markdown
        .contains(&format!("**更新页数** {}", pages.len())));
    assert!(!zh.markdown.contains(&format!("页面{}", pages.len())));
    assert!(zh.markdown.contains("- ……另有 3 页"));
}

#[test]
fn app_update_message_includes_versions_and_notes() {
    let zh = app_update_message("zh-CN", "0.2.26", "0.2.25", "## 修复\n- 修了 A");
    assert_eq!(zh.title, "🚀 RepoMeow 0.2.26 已发布");
    assert_eq!(zh.template, "violet");
    assert!(zh.markdown.contains("**版本** 0.2.25 → 0.2.26"));
    assert!(zh.markdown.contains("**更新日志**"));
    assert!(zh.markdown.contains("修了 A"));

    let en = app_update_message("en-US", "0.2.26", "0.2.25", "- fix A");
    assert_eq!(en.title, "🚀 RepoMeow 0.2.26 released");
    assert!(en.markdown.contains("**Version** 0.2.25 → 0.2.26"));
    assert!(en.markdown.contains("**Release notes**"));

    // 更新日志为空 / 旧版本号缺失时仍然推送版本信息
    let empty = app_update_message("zh-CN", "0.2.26", "", "  ");
    assert!(empty.markdown.contains("**版本** - → 0.2.26"));
    assert!(empty.markdown.contains("该版本未提供更新日志"));
}

/// 超长日志不在消息构造器里截:统一由 `feishu::truncate_markdown` 处理
#[test]
fn app_update_message_does_not_truncate_notes() {
    let notes = "字".repeat(feishu::MAX_MARKDOWN_CHARS + 100);
    let message = app_update_message("zh-CN", "0.2.26", "0.2.25", &notes);
    assert!(message.markdown.chars().count() > feishu::MAX_MARKDOWN_CHARS);
}

/// AC4 去重钉:同版本已推送过就不再推,新版本继续推
#[test]
fn should_push_app_update_dedupes_by_version() {
    assert!(should_push_app_update(None, "0.2.26"));
    assert!(!should_push_app_update(Some("0.2.26"), "0.2.26"));
    assert!(should_push_app_update(Some("0.2.25"), "0.2.26"));
}

/// 去重状态走 `notify_state`,重启后仍在(同版本不会重推)
#[test]
fn app_update_state_roundtrip_persists_version() {
    let conn = test_conn();
    assert_eq!(load_state(&conn, APP_UPDATE_STATE_KEY), None);
    store_state(&conn, APP_UPDATE_STATE_KEY, "0.2.26").unwrap();
    assert_eq!(
        load_state(&conn, APP_UPDATE_STATE_KEY),
        Some("0.2.26".to_string())
    );
    assert!(!should_push_app_update(
        load_state(&conn, APP_UPDATE_STATE_KEY).as_deref(),
        "0.2.26"
    ));
    store_state(&conn, APP_UPDATE_STATE_KEY, "0.2.27").unwrap();
    assert_eq!(
        load_state(&conn, APP_UPDATE_STATE_KEY),
        Some("0.2.27".to_string())
    );
    // 与 HEAD 基线互不影响
    assert_eq!(load_pushed_head(&conn, "/tmp/any-repo"), None);
}

/// AC1/AC2 策略钉:只有在允许推送(跟踪更新在已观察过的项目上拉取成功)时才推送
#[test]
fn plan_git_update_only_pushes_when_allowed() {
    // 首次观察只播种(与是否有变更无关)
    assert_eq!(plan_git_update(None, "sha-b", true), GitUpdateAction::Seed);
    // 同一 HEAD 什么都不做
    assert_eq!(
        plan_git_update(Some("sha-a"), "sha-a", false),
        GitUpdateAction::None
    );
    // 手动 pull / 本地提交 / 切分支 / 合并:只推进基线,不推送
    assert_eq!(
        plan_git_update(Some("sha-a"), "sha-b", false),
        GitUpdateAction::AdvanceBaseline
    );
    // 跟踪更新快进拉取成功:推送 + 推进基线
    assert_eq!(
        plan_git_update(Some("sha-a"), "sha-b", true),
        GitUpdateAction::PushAndAdvance
    );
}

/// AC1 的关键回归:手动拉取后推进基线,下一次后台拉取只推「此后新增」的提交
#[test]
fn manual_pull_advances_baseline_so_next_auto_pull_pushes_only_new_commits() {
    let conn = test_conn();
    let path = "/tmp/notify-manual-pull-repo";
    store_pushed_head(&conn, path, "sha-a").unwrap();

    // 用户手动 pull 到 sha-b:只推进基线,不推送
    assert_eq!(
        plan_git_update(load_pushed_head(&conn, path).as_deref(), "sha-b", false),
        GitUpdateAction::AdvanceBaseline
    );
    store_pushed_head(&conn, path, "sha-b").unwrap();

    // 后台跟踪更新再拉取到 sha-c:差集从 sha-b 开始,不会把用户自己拉的那段重复推
    assert_eq!(
        plan_git_update(load_pushed_head(&conn, path).as_deref(), "sha-c", true),
        GitUpdateAction::PushAndAdvance
    );
    assert_eq!(
        load_pushed_head(&conn, path),
        Some("sha-b".to_string()),
        "推送前的基线必须是用户手动拉取后的 HEAD"
    );
}

/// 观察 1 的回归钉:应用关闭期间用户自己拉过代码时,启动后不得把用户那段并进通知。
///
/// 关键点:`first_observation` 只是「本轮运行内首次 emit」,正常启动顺序里前端会先发
/// 一次 `fetchRemote: false` 的状态查询把它消费掉,所以抑制不能挂在「拉取那一轮是否
/// 首次观察」上;正确做法是首次观察时把落后于当前 HEAD 的基线静默对齐,之后跟踪
/// 拉取的差集自然从当前 HEAD 起算。两个启动顺序都靠同一条规则得到正确结果。
#[test]
fn first_observation_silently_realigns_a_stale_baseline() {
    use crate::commands::git::plan_baseline_realign;

    // 场景 A(正常启动顺序):前端查询以 HEAD=B 消费掉首次观察,此时基线 A 落后 →
    // 静默对齐到 B(不推送);3 秒后的跟踪拉取看到基线 B,只推 B..C
    assert!(
        plan_baseline_realign(true, true),
        "首次观察且基线落后:静默对齐基线"
    );
    assert_eq!(
        plan_git_update(Some("sha-b"), "sha-c", true),
        GitUpdateAction::PushAndAdvance
    );
    // 对齐发生在 spawn 之前:该轮即使 head_changed 也可能为真,spawn 看到的是 Unchanged
    assert_eq!(
        plan_git_update(Some("sha-b"), "sha-b", true),
        GitUpdateAction::None
    );

    // 场景 B(竞态下首轮拉取抢在前端查询之前):基线 A 落后 → 对齐到 C,只推进基线
    assert!(plan_baseline_realign(true, true));
    assert_eq!(
        plan_git_update(Some("sha-c"), "sha-c", true),
        GitUpdateAction::None
    );

    // 场景 C(关闭期间远端单纯新增、用户没动手):前端查询 HEAD 仍是 A、基线也是 A →
    // 不对齐;跟踪拉取照常推 A..C(不丢通知)
    assert!(!plan_baseline_realign(true, false));
    assert_eq!(
        plan_git_update(Some("sha-a"), "sha-c", true),
        GitUpdateAction::PushAndAdvance
    );

    // 非首次观察(同轮后续)永远不重新对齐,避免吞掉真实更新
    assert!(!plan_baseline_realign(false, true));
    // 无基线(None)不算落后,由 seed_head_baseline 播种
    assert!(!plan_baseline_realign(true, false));
}

/// AC1/AC2 接线钉:写操作入口(手动 pull / commit / checkout / merge / rebase)
/// 必须固定不允许推送,否则手动操作会又变成通知源。
///
/// 注意:不要写成 `assert!(!WRITE_PATH_ALLOW_PUSH)` / `assert_eq!(常量, false)`——
/// 那会撞 clippy 的 `assertions_on_constants` / `bool_assert_comparison`(被 `-D warnings`
/// 打成 error),直接用行为断言它必须是 false。
#[test]
fn write_path_never_allows_push() {
    // 写路径真的经过 `plan_git_update_notice`:head_changed 也不影响推送
    assert_eq!(
        crate::commands::git::plan_git_update_notice(
            true,
            crate::commands::git::WRITE_PATH_ALLOW_PUSH,
            true,
            true,
            true
        ),
        Some(false)
    );
    // 未登记项目(临时 worktree)、无 HEAD、HEAD 未变:一律不派发
    assert_eq!(
        crate::commands::git::plan_git_update_notice(false, true, true, true, true),
        None
    );
    assert_eq!(
        crate::commands::git::plan_git_update_notice(true, true, true, false, true),
        None
    );
    assert_eq!(
        crate::commands::git::plan_git_update_notice(true, true, true, true, false),
        None
    );
    // 项目关了「代码更新通知」:仍派发但降级为只推进基线,不能返回 None
    // (否则这段区间会留到重开通知时被一次性推出去)
    assert_eq!(
        crate::commands::git::plan_git_update_notice(true, true, false, true, true),
        Some(false)
    );
}

/// 项目级「Wiki 更新通知」开关:默认关闭,显式开启后才派发;
/// 未登记项目(CLI/临时路径)按关闭处理,与 git 侧未登记路径的 false 默认一致。
#[test]
fn wiki_notify_respects_project_flag() {
    let conn = test_conn();
    let dir = std::env::temp_dir().to_string_lossy().to_string();
    let p = crate::commands::project::add(&conn, &dir, "demo", "").unwrap();
    assert!(!p.notify_wiki_update, "新建项目默认不推送(TZD-236)");
    let id = p.id;
    let db = crate::db::Db(std::sync::Mutex::new(conn));

    assert!(!project_wiki_notify_enabled(&db, &dir));
    {
        let guard = db.0.lock().unwrap();
        crate::commands::project::set_notify_wiki_update(&guard, id, true).unwrap();
    }
    assert!(project_wiki_notify_enabled(&db, &dir));
    {
        let guard = db.0.lock().unwrap();
        crate::commands::project::set_notify_wiki_update(&guard, id, false).unwrap();
    }
    assert!(!project_wiki_notify_enabled(&db, &dir));
    // 未登记路径:通知默认关闭,没有可显示的开关就不替用户打开
    assert!(!project_wiki_notify_enabled(&db, "/no/such/project"));
}

/// AC4 去重规则:只在真投出去时记录版本号(否则用户后开订阅就收不到当前版本)
#[test]
fn app_update_version_is_recorded_only_when_sent() {
    let conn = test_conn();
    // 0 个渠道命中 / 全部失败 → 不落状态,下一次检查仍可推送
    record_app_update_version(&conn, "0.2.26", false).unwrap();
    assert_eq!(load_state(&conn, APP_UPDATE_STATE_KEY), None);
    assert!(should_push_app_update(
        load_state(&conn, APP_UPDATE_STATE_KEY).as_deref(),
        "0.2.26"
    ));
    // 真的投出去 → 落状态,同版本不再重推
    record_app_update_version(&conn, "0.2.26", true).unwrap();
    assert_eq!(
        load_state(&conn, APP_UPDATE_STATE_KEY),
        Some("0.2.26".to_string())
    );
    assert!(!should_push_app_update(
        load_state(&conn, APP_UPDATE_STATE_KEY).as_deref(),
        "0.2.26"
    ));
}

/// F4 的回归钉:决策顺序必须是「无基线 → 播种」「同 HEAD → 无变化」「有基线且不同 → 比较差集」。
#[test]
fn decide_git_update_seeds_first_and_compares_afterwards() {
    assert_eq!(decide_git_update(None, "sha-a"), GitUpdateDecision::Seed);
    assert_eq!(
        decide_git_update(Some("sha-a"), "sha-a"),
        GitUpdateDecision::Unchanged
    );
    assert_eq!(
        decide_git_update(Some("sha-a"), "sha-b"),
        GitUpdateDecision::Compare
    );
}

#[test]
fn pushed_head_baseline_persists_and_overwrites() {
    let conn = test_conn();
    let path = "/tmp/notify-baseline-repo";
    assert_eq!(load_pushed_head(&conn, path), None);
    store_pushed_head(&conn, path, "sha-1").unwrap();
    assert_eq!(load_pushed_head(&conn, path), Some("sha-1".into()));
    store_pushed_head(&conn, path, "sha-2").unwrap();
    assert_eq!(load_pushed_head(&conn, path), Some("sha-2".into()));
    assert_eq!(
        load_pushed_head(&conn, &format!("{path}/")),
        Some("sha-2".into())
    );
    assert_eq!(load_pushed_head(&conn, "/tmp/other-repo"), None);
}

fn temp_repo_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "repomeow-notify-test-{tag}-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 用 git2 直接提交文件,不依赖系统 git CLI
fn commit_file(repo: &git2::Repository, file: &str, message: &str) -> git2::Oid {
    let workdir = repo.workdir().unwrap().to_path_buf();
    std::fs::write(workdir.join(file), message).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new(file)).unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    let parents: Vec<git2::Commit> = match repo.head() {
        Ok(head) => vec![head.peel_to_commit().unwrap()],
        Err(_) => Vec::new(),
    };
    let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parent_refs)
        .unwrap()
}

/// 核心缺陷 F1/F2 的复验:只有「基线 → 当前 HEAD」沿同一历史线前进才有新增提交。
#[test]
fn since_head_only_reports_commits_on_the_same_history_line() {
    let dir = temp_repo_dir("since-head");
    let path = dir.to_str().unwrap().to_string();
    let repo = git2::Repository::init(&dir).unwrap();
    let a = commit_file(&repo, "a.txt", "c1");
    let b = commit_file(&repo, "b.txt", "c2");

    let since = |previous: &git2::Oid, current: &git2::Oid| {
        crate::commands::git::run_git_log_since_head(
            &path,
            &previous.to_string(),
            &current.to_string(),
            5,
        )
        .unwrap()
    };

    assert!(since(&b, &b).is_none());
    let found = since(&a, &b).expect("前进应有新增提交");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject, "c2");
    assert_eq!(found[0].author, "Test");

    let a_commit = repo.find_commit(a).unwrap();
    repo.branch("feature", &a_commit, false).unwrap();
    repo.set_head("refs/heads/feature").unwrap();
    repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
        .unwrap();
    let c = commit_file(&repo, "c.txt", "c3");

    assert!(since(&b, &c).is_none());
    let found = since(&a, &c).expect("同一历史线应有新增提交");
    assert_eq!(found[0].subject, "c3");

    let empty = temp_repo_dir("not-a-repo");
    assert!(crate::commands::git::run_git_log_since_head(
        empty.to_str().unwrap(),
        &a.to_string(),
        &b.to_string(),
        5
    )
    .unwrap()
    .is_none());
    assert!(
        crate::commands::git::run_git_log_since_head(&path, "not-a-sha", &b.to_string(), 5)
            .unwrap()
            .is_none()
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn get_channel_returns_none_for_unknown_id() {
    let conn = test_conn();
    assert!(get_channel(&conn, "nope").unwrap().is_none());
}

// ── 真实 webhook 连通测试(默认跳过,需凭据) ───────────────────────────────

/// 读取仓库根 `.env.test` / `.env.test.local` 里的 KEY=VALUE(仅这两个键),
/// 已存在的环境变量优先。让 `cargo test ... --ignored` 不必先手动 export。
fn load_live_credentials() -> (String, String) {
    let mut webhook = std::env::var(LIVE_WEBHOOK_ENV).unwrap_or_default();
    let mut secret = std::env::var(LIVE_SECRET_ENV).unwrap_or_default();
    // env!("CARGO_MANIFEST_DIR") = <repo>/src-tauri
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    for name in [".env.test.local", ".env.test"] {
        let Ok(text) = std::fs::read_to_string(root.join(name)) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches(['"', '\'']).to_string();
            match key.trim() {
                LIVE_WEBHOOK_ENV if webhook.is_empty() => webhook = value,
                LIVE_SECRET_ENV if secret.is_empty() => secret = value,
                _ => {}
            }
        }
    }
    (webhook.trim().to_string(), secret.trim().to_string())
}

/// 真发一条测试卡片到飞书群。默认 `#[ignore]`,避免无凭据的 `cargo test` 触网:
///
/// ```text
/// cd src-tauri
/// cargo test --locked --lib commands::notify::tests::live_feishu_send \
///   -- --ignored --nocapture
/// ```
///
/// 凭据从 `REPOMEOW_FEISHU_WEBHOOK` / `REPOMEOW_FEISHU_SECRET` 或仓库根 `.env.test`
/// (模板 `.env.test.example`)读取;未配置时用例直接 panic 并说明原因。
#[tokio::test]
#[ignore = "需要真实飞书 webhook 凭据,见 .env.test.example"]
async fn live_feishu_send() {
    let (webhook, secret) = load_live_credentials();
    assert!(
        !webhook.is_empty(),
        "缺少 {LIVE_WEBHOOK_ENV}:在仓库根建 .env.test(参考 .env.test.example)或导出环境变量"
    );
    let channel = NotifyChannel {
        id: "live".into(),
        name: "live".into(),
        kind: ChannelKind::Feishu.as_str().to_string(),
        webhook_url: webhook,
        secret,
        options: HashMap::new(),
        enabled: true,
        events: vec![EVENT_TEST.to_string()],
    };
    let message = test_message("zh-CN", "[live] 真实 webhook 连通测试");
    let result = send_message(&channel, &message).await;
    // 失败时 detail 已由 scrub 脱敏,可安全打印
    assert!(result.ok, "真实投递失败: {:?}", result);
    println!("live feishu send ok: {:?}", result);
}

const LIVE_WEBHOOK_ENV: &str = "REPOMEOW_FEISHU_WEBHOOK";
const LIVE_SECRET_ENV: &str = "REPOMEOW_FEISHU_SECRET";

// ── 单渠道增量写(防 GUI 整表覆盖删掉并发 CLI 新增渠道) ──────────────────

#[test]
fn incremental_upsert_patch_delete_never_touch_other_rows() {
    let mut conn = test_conn();
    let mut a = channel_input("c-a", "https://open.feishu.cn/open-apis/bot/v2/hook/aaa");
    a.secret = "sec-a-12345".into();
    let mut b = channel_input("cli-b", "https://open.feishu.cn/open-apis/bot/v2/hook/bbb");
    b.name = "CLI 新增 B".into();
    write_channels(&mut conn, &[a.clone(), b.clone()]).unwrap();

    // 1) upsert A:只更新 A,不删 B;留空 secret 保留原密钥,留空 webhook 继承原地址
    let mut edited_a = a.clone();
    edited_a.name = "A 改名".into();
    edited_a.webhook_url = String::new();
    upsert_channel_row(&mut conn, &edited_a).unwrap();
    let after_a = get_channel(&conn, "c-a").unwrap().unwrap();
    let after_b = get_channel(&conn, "cli-b").unwrap().unwrap();
    assert_eq!(after_a.name, "A 改名");
    assert_eq!(after_a.webhook_url, a.webhook_url);
    assert_eq!(after_a.secret, "sec-a-12345");
    assert_eq!(after_b.name, "CLI 新增 B");

    // 2) upsert 禁止原地改 kind 与 provider
    let mut switch_kind = edited_a.clone();
    switch_kind.kind = "wecom".into();
    assert!(upsert_channel_row(&mut conn, &switch_kind).is_err());

    let mut qq = channel_input("qq-1", "");
    qq.kind = "qq".into();
    qq.options.insert("provider".into(), "qmsg".into());
    qq.options.insert("targetId".into(), "123".into());
    qq.secret = "qmsg-key-123456".into();
    upsert_channel_row(&mut conn, &qq).unwrap();
    assert!(get_channel(&conn, "c-a").unwrap().is_some());
    assert!(get_channel(&conn, "cli-b").unwrap().is_some());
    let mut switch_provider = qq.clone();
    switch_provider
        .options
        .insert("provider".into(), "OneBot".into());
    switch_provider
        .options
        .insert("targetType".into(), "group".into());
    switch_provider.webhook_url = "http://127.0.0.1:3000/onebot".into();
    assert!(upsert_channel_row(&mut conn, &switch_provider).is_err());
    assert!(get_channel(&conn, "qq-1").unwrap().is_some());

    // 3) patch 先读数据库当前行再改 enabled:外部刚更新的 options 不被旧 GUI 快照覆盖
    conn.execute(
        "UPDATE notify_channels SET options = ?1 WHERE id = ?2",
        rusqlite::params![r#"{"chatId":"42"}"#, "c-a"],
    )
    .unwrap();
    // 注:c-a 是 feishu 不支持 chatId 白名单,persist 会按白名单过滤但保留启用状态切换
    patch_channel_row(&mut conn, "c-a", Some(false), None).unwrap();
    let patched = get_channel(&conn, "c-a").unwrap().unwrap();
    assert!(!patched.enabled);
    assert_eq!(patched.secret, "sec-a-12345");
    assert_eq!(patched.webhook_url, a.webhook_url);

    // 用 telegram 验证非敏感 options 保留
    let mut tg = channel_input("tg-1", "");
    tg.kind = "telegram".into();
    tg.secret = "123456:telegram-bot-secret".into();
    tg.options.insert("chatId".into(), "1001".into());
    upsert_channel_row(&mut conn, &tg).unwrap();
    conn.execute(
        "UPDATE notify_channels SET options = ?1 WHERE id = 'tg-1'",
        rusqlite::params![r#"{"chatId":"9999"}"#],
    )
    .unwrap();
    // 上面占位符只有 ?1,参数恰好一个
    patch_channel_row(&mut conn, "tg-1", Some(false), Some(vec!["report".into()])).unwrap();
    let tg_after = get_channel(&conn, "tg-1").unwrap().unwrap();
    assert_eq!(
        tg_after.option("chatId"),
        "9999",
        "patch 不得拿内存旧 options 覆盖数据库新值"
    );
    assert_eq!(tg_after.events, vec!["report".to_string()]);
    assert!(!tg_after.enabled);

    // patch 空 events 拒绝
    assert!(patch_channel_row(&mut conn, "tg-1", None, Some(vec![])).is_err());
    // 不存在的 id 返回 NotifyChannelNotFound
    assert!(patch_channel_row(&mut conn, "missing", Some(true), None)
        .unwrap_err()
        .is_code(ErrorCode::NotifyChannelNotFound));

    // 4) delete 只删指定 id
    delete_channel_row(&mut conn, "c-a").unwrap();
    assert!(get_channel(&conn, "c-a").unwrap().is_none());
    assert!(get_channel(&conn, "cli-b").unwrap().is_some());
    assert!(get_channel(&conn, "tg-1").unwrap().is_some());
    assert!(delete_channel_row(&mut conn, "c-a")
        .unwrap_err()
        .is_code(ErrorCode::NotifyChannelNotFound));
}

#[test]
fn short_webhook_token_fragment_is_scrubbed() {
    let channel = NotifyChannel {
        id: "short".into(),
        name: "短 token".into(),
        kind: ChannelKind::Generic.as_str().into(),
        webhook_url: "http://127.0.0.1:8080/hook/abcd1234".into(),
        secret: "s3cr3t9".into(),
        options: HashMap::new(),
        enabled: true,
        events: vec![EVENT_TEST.into()],
    };
    let cleaned = scrub("http 400 body=echo abcd1234 and s3cr3t9 failed", &channel);
    assert!(!cleaned.contains("abcd1234"), "{cleaned}");
    assert!(!cleaned.contains("s3cr3t9"), "{cleaned}");
}
