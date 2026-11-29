use super::*;

#[test]
fn token_preview_masks_all_but_last4() {
    assert_eq!(token_preview("ghp_abcdef123456"), "****3456");
    assert_eq!(token_preview("abc"), "****");
}

#[test]
fn resolve_base_url_rules() {
    assert_eq!(
        resolve_base_url("github", None).unwrap(),
        "https://github.com"
    );
    assert_eq!(
        resolve_base_url("gitee", None).unwrap(),
        "https://gitee.com"
    );
    // gitlab: 去尾斜杠,允许 http 内网地址
    assert_eq!(
        resolve_base_url("gitlab", Some("https://gitlab.example.com/")).unwrap(),
        "https://gitlab.example.com"
    );
    assert_eq!(
        resolve_base_url("gitlab", Some("http://192.168.1.10:8080")).unwrap(),
        "http://192.168.1.10:8080"
    );
    assert!(resolve_base_url("gitlab", Some("")).is_err());
    assert!(resolve_base_url("gitlab", Some("gitlab.example.com")).is_err());
}

#[test]
fn db_roundtrip() {
    let conn = Connection::open_in_memory().unwrap();
    crate::db::migrations::run(&conn).unwrap();
    let ts = now();
    conn.execute(
        "INSERT INTO git_accounts (provider, label, base_url, username, token, created_at, updated_at)
         VALUES ('github', '工作', 'https://github.com', 'octo', 'ghp_secret1234', ?1, ?1)",
        params![ts],
    )
    .unwrap();
    let row = get_account_row(&conn, 1).unwrap();
    assert_eq!(row.username, "octo");
    let account = row_to_account(&row);
    assert_eq!(account.token_preview, "****1234");
    assert_eq!(account.provider, "github");
    // 迁移新增列默认未失效
    assert!(!account.token_invalid);

    let (provider, username, token) = get_credentials(&conn, 1).unwrap();
    assert_eq!(
        (provider.as_str(), username.as_str(), token.as_str()),
        ("github", "octo", "ghp_secret1234")
    );

    assert!(get_account_row(&conn, 999).is_err());
}

// ── gh CLI 状态探测 ────────────────────────────────────────────

#[test]
fn gh_not_logged_in_is_detected_from_stderr() {
    // gh 未登录时的真实 stderr(含提示语与换行),要能区分于普通调用失败
    let stderr = "You are not logged into any GitHub hosts. To log in, run: gh auth login";
    assert!(gh::looks_not_logged_in(stderr));
    assert!(gh::looks_not_logged_in(
        "error: HTTP 401: Bad credentials (https://api.github.com/graphql)"
    ));
    // 普通失败(命令不存在参数、网络错误)不能被误判成未登录
    assert!(!gh::looks_not_logged_in(
        "unknown command \"repos\" for \"gh\""
    ));
    assert!(!gh::looks_not_logged_in(
        "error connecting to api.github.com: dial tcp: i/o timeout"
    ));
}

#[test]
fn gh_errors_map_to_distinct_codes_and_states() {
    use crate::error::ErrorCode;
    let exit = gh::GhError::Exit {
        args: "auth token".into(),
        code: Some(1),
        stderr: "boom".into(),
    };
    assert_eq!(exit.code(), ErrorCode::GhCliCommandFailed);
    assert_eq!(exit.state(), gh::GH_STATE_FAILED);
    // message 带退出码与 stderr 尾部,便于用户/日志定位
    assert_eq!(exit.detail(), "gh auth token -> exit=1 stderr=boom");

    let parse = gh::GhError::InvalidOutput {
        args: "api user".into(),
        detail: "JSON 解析失败: expected value".into(),
    };
    assert_eq!(parse.code(), ErrorCode::GhCliOutputParseFailed);
    assert_eq!(parse.state(), gh::GH_STATE_FAILED);

    let not_logged_in = gh::GhError::NotLoggedIn("not logged in".into());
    assert_eq!(not_logged_in.code(), ErrorCode::GhCliNotLoggedIn);
    assert_eq!(not_logged_in.state(), gh::GH_STATE_LOGGED_OUT);

    let spawn = gh::GhError::Spawn("permission denied".into());
    assert_eq!(spawn.code(), ErrorCode::GhCliSpawnFailed);
    assert_eq!(spawn.state(), gh::GH_STATE_FAILED);

    // 凭据不完整(gh auth token 返回空值):与「未登录」同属要让用户重新 gh auth login 的态,
    // 错误码保留 gh_cli_incomplete_credentials(前端 i18n 已有该码)
    let incomplete = gh::GhError::Incomplete("gh auth token 返回空值".into());
    assert_eq!(incomplete.code(), ErrorCode::GhCliIncompleteCredentials);
    assert_eq!(incomplete.state(), gh::GH_STATE_LOGGED_OUT);
    assert_eq!(incomplete.detail(), "gh auth token 返回空值");
}

#[test]
fn gh_status_failure_carries_code_and_detail() {
    let status = gh::GhCliStatus::failure(
        gh::GH_STATE_NOT_FOUND,
        crate::error::ErrorCode::GhCliNotFound,
        "/opt/homebrew/bin/gh 不存在",
    );
    assert_ne!(status.state, gh::GH_STATE_AVAILABLE);
    assert_eq!(status.state, gh::GH_STATE_NOT_FOUND);
    assert_eq!(status.error_code, "gh_cli_not_found");
    // error_message 是排障用的候选路径,不能丢
    assert!(status.error_message.contains("/opt/homebrew/bin/gh"));
    // 未找到时其它字段保持空:前端不会误以为拿到了账号信息
    assert!(status.login.is_empty() && status.gh_path.is_empty() && status.version.is_empty());
}

#[test]
fn gh_version_line_takes_first_non_empty_line() {
    assert_eq!(
        gh::version_line("\ngh version 2.105.0 (2026-11-17)\nhttps://github.com/cli/cli"),
        "gh version 2.105.0 (2026-11-17)"
    );
    assert_eq!(gh::version_line(""), "");
}

#[test]
fn gh_user_and_org_json_parsing_is_strict() {
    let (login, name) = gh::parse_gh_user(r#"{"login":"TZDXF","name":"张迪","id":1}"#).unwrap();
    assert_eq!((login.as_str(), name.as_str()), ("TZDXF", "张迪"));
    // name 未设置时为空串,不算失败(gh 允许用户不填 name)
    let (login, name) = gh::parse_gh_user(r#"{"login":"octo"}"#).unwrap();
    assert_eq!((login.as_str(), name.as_str()), ("octo", ""));
    // 缺 login 或非 JSON:必须报解析错误,而不是当成「没有账号」
    assert!(gh::parse_gh_user(r#"{"id":1}"#).is_err());
    assert!(gh::parse_gh_user("not json").is_err());

    let orgs =
        gh::parse_org_logins(r#"[{"login":"acme"},{"login":"other"},{"login":""}]"#).unwrap();
    assert_eq!(orgs, vec!["acme".to_string(), "other".to_string()]);
    assert_eq!(gh::parse_org_logins("[]").unwrap(), Vec::<String>::new());
    // 不是数组(如 GitHub 返回错误对象)必须报解析错误
    assert!(gh::parse_org_logins(r#"{"message":"Bad credentials"}"#).is_err());
}
