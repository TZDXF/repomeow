//! 通知渠道单测:签名、请求体、响应判定、存储与消息内容。
//! 真实 webhook 投递不在单测范围(需要飞书群凭据),由设置页「测试发送」验证。

use super::*;
use crate::db;

fn test_conn() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    conn
}

fn channel_input(id: &str, url: &str) -> NotifyChannelInput {
    NotifyChannelInput {
        id: id.to_string(),
        name: format!("channel-{id}"),
        kind: KIND_FEISHU.to_string(),
        webhook_url: url.to_string(),
        secret: String::new(),
        clear_secret: false,
        enabled: true,
        events: vec![
            EVENT_GIT_UPDATE.to_string(),
            EVENT_WIKI_UPDATE.to_string(),
            EVENT_APP_UPDATE.to_string(),
            EVENT_REPORT.to_string(),
        ],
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

// ── 飞书签名 ───────────────────────────────────────────────────────────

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
    // 同一密钥不同时间戳必须不同(时间戳参与密钥构造)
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
    };
    let unsigned = feishu::build_payload("", 1700000000, &message);
    assert_eq!(unsigned["msg_type"], "interactive");
    assert_eq!(unsigned["card"]["schema"], "2.0");
    assert_eq!(unsigned["card"]["header"]["title"]["content"], "标题");
    assert_eq!(unsigned["card"]["body"]["elements"][0]["content"], "正文");
    assert!(unsigned.get("sign").is_none());
    assert!(unsigned.get("timestamp").is_none());

    // 卡片 2.0 的 update_multi 必须为 true:false 会被飞书以业务码 11246 拒绝
    // (真实群实测 `ErrMsg: update_multi is false`,HTTP 仍 200,表现为全部投递失败)
    assert_eq!(unsigned["card"]["config"]["update_multi"], true);

    let signed = feishu::build_payload("abc123", 1700000000, &message);
    assert_eq!(signed["timestamp"], "1700000000");
    assert_eq!(signed["sign"], feishu::sign(1700000000, "abc123"));
}

/// F8(真机验收阻塞缺陷)的钉:卡片 2.0 的 `config.update_multi` 必须为 true。
/// 传 false 时飞书自定义机器人返回 HTTP 200 + 业务码 11246
/// (`ErrMsg: update_multi is false;`),test / git_update / report 三种事件共用
/// 同一个 `build_payload`,会一起变成 100% 投递失败。
#[test]
fn payload_update_multi_must_be_true() {
    let message = NotifyMessage {
        title: "标题".into(),
        template: "blue".into(),
        markdown: "正文".into(),
    };
    let payload = feishu::build_payload("", 1, &message);
    assert_eq!(
        payload["card"]["config"]["update_multi"], true,
        "update_multi=false 会被飞书以业务码 11246 拒绝"
    );
}

#[test]
fn payload_truncates_overlong_markdown_by_chars() {
    let message = NotifyMessage {
        title: "t".into(),
        template: "blue".into(),
        markdown: "字".repeat(feishu::MAX_MARKDOWN_CHARS + 50),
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
fn parse_response_accepts_success_and_rejects_business_error() {
    let ok = feishu::parse_response(200, r#"{"code":0,"msg":"success","data":{}}"#);
    assert!(ok.ok);
    assert_eq!(ok.http_status, Some(200));
    assert_eq!(ok.detail, "success");

    // 旧版响应只有 StatusCode 字段
    let legacy = feishu::parse_response(200, r#"{"StatusCode":0,"StatusMessage":"success"}"#);
    assert!(legacy.ok);

    // 签名校验失败:HTTP 200 但业务码非 0,必须判失败
    let sign_fail = feishu::parse_response(
        200,
        r#"{"code":19021,"msg":"sign match fail or timestamp is not within one hour from current time"}"#,
    );
    assert!(!sign_fail.ok);
    assert!(sign_fail.detail.contains("19021"));
    assert!(sign_fail.detail.contains("sign match fail"));

    // HTTP 非 2xx(网关/限流)
    let http_fail = feishu::parse_response(429, "too many requests");
    assert!(!http_fail.ok);
    assert_eq!(http_fail.http_status, Some(429));
    assert!(http_fail.detail.contains("429"));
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

#[tokio::test]
async fn send_message_posts_signed_card_and_parses_success() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (head, body) = read_http_request(&mut stream);
        let response = r#"{"code":0,"msg":"success","data":{}}"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response.len(),
            response
        );
        (head, body)
    });

    let channel = NotifyChannel {
        id: "c-local".into(),
        name: "本地回环".into(),
        kind: KIND_FEISHU.into(),
        webhook_url: format!(
            "http://127.0.0.1:{}/open-apis/bot/v2/hook/local",
            addr.port()
        ),
        secret: "local-secret".into(),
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
    assert!(head
        .to_ascii_lowercase()
        .contains("content-type: application/json"));
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["msg_type"], "interactive");
    assert_eq!(
        payload["card"]["header"]["title"]["content"],
        "📦 RepoMeow 代码更新"
    );
    // 开启签名校验时请求体必须带 timestamp/sign,且签名与算法一致
    let timestamp = payload["timestamp"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert_eq!(payload["sign"], feishu::sign(timestamp, "local-secret"));
}

#[tokio::test]
async fn send_message_reports_feishu_business_error() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut stream);
        let response = r#"{"code":19024,"msg":"Key Words Not Found"}"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response.len(),
            response
        );
    });
    let channel = NotifyChannel {
        id: "c-local".into(),
        name: "本地回环".into(),
        kind: KIND_FEISHU.into(),
        webhook_url: format!("http://127.0.0.1:{}/hook/local-token", addr.port()),
        secret: String::new(),
        enabled: true,
        events: vec![],
    };
    let message = test_message("zh-CN", "本地回环");
    let result = send_message(&channel, &message).await;
    assert!(!result.ok);
    assert!(result.detail.contains("19024"), "{}", result.detail);
    // 详情里不能出现 webhook token
    assert!(!result.detail.contains("local-token"));
    server.join().unwrap();
}

// ── URL 校验与凭据脱敏 ─────────────────────────────────────────────────

#[test]
fn validate_webhook_url_accepts_http_and_rejects_other_schemes() {
    assert!(validate_webhook_url("https://open.feishu.cn/open-apis/bot/v2/hook/abc").is_ok());
    assert!(validate_webhook_url("http://127.0.0.1:8080/hook").is_ok());
    // scheme 大小写不敏感:前端按小写比较,后端必须同样接受,否则前端通过、保存失败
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

#[test]
fn scrub_removes_webhook_url_and_token_from_detail() {
    let channel = NotifyChannel {
        id: "c1".into(),
        name: "飞书".into(),
        kind: KIND_FEISHU.into(),
        webhook_url: "https://open.feishu.cn/open-apis/bot/v2/hook/secret-token-1234".into(),
        secret: "s".into(),
        enabled: true,
        events: vec![],
    };
    let detail = scrub(
        "request failed for https://open.feishu.cn/open-apis/bot/v2/hook/secret-token-1234",
        &channel,
    );
    assert!(!detail.contains("secret-token-1234"));
    assert!(detail.contains("<webhook>"));
}

// ── 存储 ───────────────────────────────────────────────────────────────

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
    // 视图里密钥脱敏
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
    // 整表保存时未提交的渠道被删除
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

    // 重复 id / 不支持的渠道类型 / 缺 id 都拒绝
    assert!(write_channels(
        &mut conn,
        &[channel_input("x", url), channel_input("x", url)]
    )
    .is_err());
    let mut unsupported = channel_input("k", url);
    unsupported.kind = "slack".into();
    assert!(write_channels(&mut conn, &[unsupported]).is_err());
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
        ]),
        vec![
            EVENT_GIT_UPDATE,
            EVENT_WIKI_UPDATE,
            EVENT_APP_UPDATE,
            EVENT_REPORT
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
    let channel = NotifyChannel {
        id: "c1".into(),
        name: "飞书".into(),
        kind: KIND_FEISHU.into(),
        webhook_url: "https://open.feishu.cn/open-apis/bot/v2/hook/abc".into(),
        secret: String::new(),
        enabled: true,
        events: vec![],
    };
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
            true
        ),
        Some(false)
    );
    // 未登记项目(临时 worktree)、无 HEAD、HEAD 未变:一律不派发
    assert_eq!(
        crate::commands::git::plan_git_update_notice(false, true, true, true),
        None
    );
    assert_eq!(
        crate::commands::git::plan_git_update_notice(true, true, false, true),
        None
    );
    assert_eq!(
        crate::commands::git::plan_git_update_notice(true, true, true, false),
        None
    );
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
/// 播种若挂在「第一次 HEAD 变化」上,每个项目的第一次真实更新会被当成播种吞掉。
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

    // 模拟用户首次使用路径:观察(A)→ 播种;拉取到 B → 比较(第一次更新就推)
    let mut baseline: Option<String> = None;
    let observed = "sha-a";
    assert_eq!(
        decide_git_update(baseline.as_deref(), observed),
        GitUpdateDecision::Seed
    );
    baseline = Some(observed.to_string());
    // 同一 HEAD 的重复观察不推
    assert_eq!(
        decide_git_update(baseline.as_deref(), observed),
        GitUpdateDecision::Unchanged
    );
    // 第一次真实更新:有基线 → 进入差集比较,不再被播种吞掉
    assert_eq!(
        decide_git_update(baseline.as_deref(), "sha-b"),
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
    // 路径归一化:尾部分隔符视为同一仓库
    assert_eq!(
        load_pushed_head(&conn, &format!("{path}/")),
        Some("sha-2".into())
    );
    // 不同仓库互不影响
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

/// 核心缺陷 F1/F2 的复验:只有「基线 → 当前 HEAD」沿同一历史线前进才有新增提交;
/// 切换分支(HEAD 移动但没有新增)与同一 HEAD 都不算代码更新。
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

    // 同一提交 → 没有新增提交
    assert!(since(&b, &b).is_none());
    // 前进一个提交 → 只报新增的那一个
    let found = since(&a, &b).expect("前进应有新增提交");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject, "c2");
    assert_eq!(found[0].author, "Test");

    // 从 a 分出 feature,再提交 c3,然后 checkout 到 feature
    let a_commit = repo.find_commit(a).unwrap();
    repo.branch("feature", &a_commit, false).unwrap();
    repo.set_head("refs/heads/feature").unwrap();
    repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
        .unwrap();
    let c = commit_file(&repo, "c.txt", "c3");

    // 主干 b 不是 feature 的祖先 → 视为切分支,不推送
    assert!(since(&b, &c).is_none());
    // 同一线上 a → c 仍有新增提交(切分支后基线会推进到 c,后续照常推送)
    let found = since(&a, &c).expect("同一历史线应有新增提交");
    assert_eq!(found[0].subject, "c3");

    // 非 git 目录 / 解析不了的版本号 → None(不推送,也不报错)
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
