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

/// 候选路径必须覆盖 nix(系统级 + 单用户)与 MacPorts ——
/// 这三种安装方式在 macOS 上都很常见,GUI 冷启动继承的 PATH 里没有它们。
#[cfg(target_os = "macos")]
#[test]
fn macos_gh_candidates_cover_nix_and_macports() {
    let paths = gh::gh_candidate_paths();
    let joined: Vec<String> = paths
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    // 系统级 nix profile:多用户安装
    assert!(
        joined
            .iter()
            .any(|value| value == "/nix/var/nix/profiles/default/bin/gh"),
        "缺系统级 nix: {joined:?}"
    );
    // MacPorts
    assert!(
        joined.iter().any(|value| value == "/opt/local/bin/gh"),
        "缺 MacPorts: {joined:?}"
    );
    // 单用户 nix:在 HOME 下,所以必须随 HOME 展开
    if let Some(home) = std::env::var_os("HOME") {
        let expected = std::path::PathBuf::from(home)
            .join(".nix-profile")
            .join("bin")
            .join("gh");
        assert!(
            paths.iter().any(|path| path == &expected),
            "缺 ~/.nix-profile/bin/gh: {joined:?}"
        );
    }
    // 既有位置不能被这次改动挤掉
    for kept in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"] {
        assert!(
            joined.iter().any(|value| value == kept),
            "丢了原有的 {kept}: {joined:?}"
        );
    }
}

/// 「找不到 gh」的说明必须按平台给,不能把 macOS 路径念给 Windows 用户听。
///
/// 三条平台文案在本机全部可断言(参数化而非 `cfg!`):
/// 用 `cfg!` 时本机只跑自己那一支,「Windows 分支写成 macOS 路径」这种缺陷
/// 在 macOS runner 上是绿的,要等 CI 的 Windows job 才红。
///
/// **串台用「平台两两交叉矩阵」判,不靠逐个方向想到哪补到哪**:
/// 每个平台分支都被断言不含另外两个平台的特征指纹。写成矩阵是因为
/// 逐个补时「Linux 里冒出 winget」「Windows 里冒出 snap」这类方向
/// 要别人提醒才想得到——我补 macOS 那条反方向就是被提醒后才补的。
#[test]
fn gh_not_found_detail_is_platform_specific() {
    let windows = gh::gh_not_found_detail_for(gh::GhPlatform::Windows);
    let macos = gh::gh_not_found_detail_for(gh::GhPlatform::Macos);
    let linux = gh::gh_not_found_detail_for(gh::GhPlatform::Linux);

    // 各平台「该有」的指纹:路径样式与安装方式
    let win_fp = ["%ProgramFiles%", "%LOCALAPPDATA%", "winget"];
    let mac_fp = ["/opt/homebrew", "/opt/local/bin", "brew install"];
    let lin_fp = ["/snap/bin", "https://cli.github.com"];

    // 交叉矩阵:任一份文案里出现别的平台指纹 = 串台,必须为空
    let matrix: [(&str, &str, &[&str]); 6] = [
        ("Windows", &windows, &mac_fp),
        ("Windows", &windows, &lin_fp),
        ("macOS", &macos, &win_fp),
        ("macOS", &macos, &lin_fp),
        ("Linux", &linux, &win_fp),
        ("Linux", &linux, &mac_fp),
    ];
    for (platform, text, foreign) in matrix {
        for fp in foreign {
            assert!(
                !text.contains(fp),
                "{platform} 文案出现外部平台特征 {fp:?}(串台): {text}"
            );
        }
    }

    // 正向:每个平台自己该有的指纹必须都在(否则「按平台分支」就是假的)
    for fp in win_fp {
        assert!(
            windows.contains(fp),
            "Windows 文案缺自己的特征 {fp:?}: {windows}"
        );
    }
    for fp in mac_fp {
        assert!(macos.contains(fp), "macOS 文案缺自己的特征 {fp:?}: {macos}");
    }
    for fp in lin_fp {
        assert!(linux.contains(fp), "Linux 文案缺自己的特征 {fp:?}: {linux}");
    }

    // 三份文案必须互不相同
    assert_ne!(windows, macos);
    assert_ne!(macos, linux);
    assert_ne!(windows, linux);
    // 当前构建拿到的就是本平台那份
    assert_eq!(
        gh::gh_not_found_detail(),
        gh::gh_not_found_detail_for(match () {
            _ if cfg!(windows) => gh::GhPlatform::Windows,
            _ if cfg!(target_os = "macos") => gh::GhPlatform::Macos,
            _ => gh::GhPlatform::Linux,
        })
    );
}

/// 合并顺序:登录 shell PATH 在前、继承 PATH 在后,两侧目录都保留。
#[test]
fn gh_search_path_puts_shell_before_inherited() {
    // 用 join_paths 构造期望值,避免把 `:` 写死(Windows 的分隔符是 `;`)
    let expect = |parts: &[&str]| {
        std::env::join_paths(parts.iter().map(std::path::Path::new))
            .expect("join_paths")
            .to_string_lossy()
            .into_owned()
    };
    let inherited = expect(&["/usr/bin", "/bin"]);
    assert_eq!(
        gh::merge_gh_search_path(&inherited, Some("/opt/homebrew/bin")),
        expect(&["/opt/homebrew/bin", "/usr/bin", "/bin"])
    );
    // 登录 shell 探测失败(None)时只留继承 PATH,不能变成空串把搜索面清空
    assert_eq!(gh::merge_gh_search_path(&inherited, None), inherited);
    // 登录 shell 返回空串视同没拿到
    assert_eq!(gh::merge_gh_search_path("/usr/bin", Some("")), "/usr/bin");
    // 继承 PATH 为空时用登录 shell 的
    assert_eq!(
        gh::merge_gh_search_path("", Some("/opt/local/bin")),
        "/opt/local/bin"
    );
    // 重复目录只留首次出现(登录 shell 与继承 PATH 常有交集)
    assert_eq!(
        gh::merge_gh_search_path(&inherited, Some("/usr/bin")),
        expect(&["/usr/bin", "/bin"])
    );
}

/// 拼 PATH 失败时的兜底方向必须是**退回继承 PATH**,不能是空串。
///
/// `merge_gh_search_path` 里这条分支不可达(输入全来自 `split_paths`,而它
/// 按分隔符切分,不可能产出含分隔符的 path 段)。但「不可达」不等于「方向可以随便写」:
/// 一旦可达,`unwrap_or_default()` 会让整份 PATH 变成 `""` —— 搜索面归零、
/// 完全找不到 gh;而 `unwrap_or_else(|_| inherited)` 只是「不叠加登录 shell PATH」,
/// 与改动前行为一致,工具仍可用。
///
/// 这里用一个**平台各自会拒的** `PathBuf` 直接构造 `Err`(`split_paths` 走不到这种值,
/// 所以此用例反过来也钉住了「正常路径上 `join_paths` 不会因输入而 `Err`」)。
///
/// 两平台拒的东西**不同**,这也是 CI 的 Windows job 抓出来的一处:
/// Unix 上 `join_paths` 拒含 `:` 的段;Windows 上拒含 `"`(双引号)的段,
/// 而 `;` 只是分隔符、不拒。我第一版按 Unix 语义写死 `;`,clippy 绿但在
/// Windows 上这条用例的前置断言直接红(run `47770199499`)。
#[test]
fn gh_search_path_join_failure_falls_back_to_inherited_path() {
    #[cfg(windows)]
    let poisoned = vec![std::path::PathBuf::from("/opt/brew\"bin")];
    #[cfg(not(windows))]
    let poisoned = vec![std::path::PathBuf::from("/opt/brew:bin")];
    assert!(
        std::env::join_paths(&poisoned).is_err(),
        "前置不成立:`join_paths` 本应对该平台会拒的 path 段返回 Err"
    );

    let inherited = {
        std::env::join_paths([std::path::Path::new("/usr/bin")])
            .expect("join_paths")
            .to_string_lossy()
            .into_owned()
    };
    let fallback = gh::join_search_dirs(&poisoned, &inherited);
    assert_eq!(
        fallback, inherited,
        "拼失败时必须退回继承 PATH(空串会让搜索面归零、完全找不到 gh)"
    );
    assert!(
        !fallback.is_empty(),
        "兜底结果不能是空串:登录 shell PATH 叠加失败不该把 gh 彻底搞没"
    );
}

/// 真的会按可执行名逐个目录查(而不是只看第一个目录 / 只看 PATH 整串)。
#[test]
fn gh_on_path_with_finds_binary_in_any_directory() {
    let dir = std::env::temp_dir().join(format!("repomeow-gh-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建立临时目录");
    let bin = dir.join(if cfg!(windows) { "gh.exe" } else { "gh" });
    std::fs::write(&bin, b"stub").expect("写 stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&bin).expect("metadata").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin, perms).expect("chmod");
    }
    // 分隔符必须走 join_paths(Windows 是 `;`),手写 `:` 在 Windows 上会整串当成一个目录
    let value = std::env::join_paths([std::path::Path::new("/definitely/not/here"), &dir])
        .expect("join_paths")
        .to_string_lossy()
        .into_owned();
    assert_eq!(gh::gh_on_path_with(&value), Some(bin.clone()));
    // 不在这份 PATH 里时必须返回 None(否则「找到」是假的)
    assert_eq!(gh::gh_on_path_with("/definitely/not/here"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 钉住**接线**本身:gh 的 PATH 查找必须真的走登录 shell 那份 PATH。
///
/// 反证过:`gh_on_path` 里把 `shell_path_for_gh()` 换成 `None` 时,上面三条纯函数用例
/// 全绿——因为「合成规则对」「按目录查对」都不代表「有人把登录 shell 传进来」。
/// 这正是 #68 系统级接线那类缺口,所以这条断言直接比对两侧的取值。
#[cfg(target_os = "macos")]
#[test]
fn gh_search_path_is_wired_to_login_shell_probe() {
    assert_eq!(
        gh::shell_path_for_gh(),
        crate::commands::toolchain::macos_child_path(),
        "gh 的 PATH 查找必须用登录 shell 探测结果,不能写死 None"
    );
}

// ── gh 状态:超时语义与会话内缓存 ────────────────────────────────

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 假时钟:缓存逻辑不取真实时间,靠注入的时刻断言「何时失效」
fn at(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

fn gh_available_stub(login: &str) -> gh::GhCliStatus {
    let mut status = gh::GhCliStatus::failure(
        gh::GH_STATE_AVAILABLE,
        crate::error::ErrorCode::GhCliDetectFailed,
        "",
    );
    status.gh_path = "/opt/homebrew/bin/gh".to_string();
    status.version = "gh version 2.105.0 (2026-11-17)".to_string();
    status.login = login.to_string();
    status.token_preview = "****3456".to_string();
    status.error_code = String::new();
    status
}

fn gh_failure_stub(state: &str, detail: &str) -> gh::GhCliStatus {
    use crate::error::ErrorCode;
    let code = match state {
        gh::GH_STATE_TIMEOUT => ErrorCode::GhCliTimeout,
        gh::GH_STATE_LOGGED_OUT => ErrorCode::GhCliNotLoggedIn,
        _ => ErrorCode::GhCliNotFound,
    };
    let mut status = gh::GhCliStatus::failure(state, code, detail);
    status.gh_path = "/opt/homebrew/bin/gh".to_string();
    status.version = "gh version 2.105.0 (2026-11-17)".to_string();
    status
}

/// 超时必须自成一态:既不能报成「未安装 gh」,也不能报成「gh 调用失败」。
#[test]
fn gh_timeout_has_its_own_state_and_code() {
    use crate::error::ErrorCode;
    let timeout = gh::GhError::Timeout {
        args: "auth status".into(),
        timeout: Duration::from_secs(20),
        retries: 1,
    };
    assert_eq!(timeout.code(), ErrorCode::GhCliTimeout);
    assert_eq!(timeout.code().as_str(), "gh_cli_timeout");
    assert_eq!(timeout.state(), gh::GH_STATE_TIMEOUT);
    // 与「未安装」「调用失败」是三种不同状态(前端据此给不同提示与重试入口)
    assert_ne!(timeout.state(), gh::GH_STATE_NOT_FOUND);
    assert_ne!(timeout.state(), gh::GH_STATE_FAILED);
    let detail = timeout.detail();
    assert!(detail.contains("auth status"), "{detail}");
    assert!(detail.contains("超过"), "{detail}");
    assert!(detail.contains("已重试 1 次"), "{detail}");

    // 只启动失败(权限/系统错误)仍是 failed,不被超时吞掉
    let spawn = gh::GhError::Spawn("permission denied".into());
    assert_eq!(spawn.state(), gh::GH_STATE_FAILED);
    assert_eq!(spawn.code(), ErrorCode::GhCliSpawnFailed);
}

/// TTL 内直接读缓存:重新打开「添加项目」弹窗 / 重新进设置页不会再跑一次 gh
#[test]
fn gh_cache_serves_without_new_probe_within_ttl() {
    let mut cache = gh::GhStatusCache::new();
    let probed = cache.absorb(at(1_000), gh_available_stub("TZDXF"));
    assert!(!probed.cached, "刚探测出的结果不能标成缓存命中");
    assert!(!probed.stale);

    let served = cache
        .lookup(at(1_000 + 60_000), false)
        .expect("可用结果 5 分钟内必须命中缓存");
    assert!(served.cached);
    assert!(!served.stale);
    assert_eq!(served.login, "TZDXF");
    // 缓存副本保留首次探测时间,前端可展示「上次探测于 …」
    assert_eq!(served.probed_at_ms, 1_000);
    assert_eq!(served.state, gh::GH_STATE_AVAILABLE);
}

/// 失效条件:可用 5 分钟、未安装/未登录 60 秒、超时/失败 20 秒(只用节流重试)
#[test]
fn gh_cache_expires_by_state_specific_ttl() {
    let mut cache = gh::GhStatusCache::new();
    cache.absorb(at(0), gh_available_stub("TZDXF"));
    assert!(cache.lookup(at(299_999), false).is_some());
    assert!(
        cache.lookup(at(300_000), false).is_none(),
        "可用结果 5 分钟后必须重新探测"
    );

    let mut cache = gh::GhStatusCache::new();
    cache.absorb(at(0), gh_failure_stub(gh::GH_STATE_NOT_FOUND, "未找到 gh"));
    assert!(cache.lookup(at(59_999), false).is_some());
    assert!(cache.lookup(at(60_000), false).is_none());

    let mut cache = gh::GhStatusCache::new();
    cache.absorb(
        at(0),
        gh_failure_stub(gh::GH_STATE_TIMEOUT, "超过 20s 未返回"),
    );
    assert!(cache.lookup(at(19_999), false).is_some());
    assert!(cache.lookup(at(20_000), false).is_none());
}

/// 手动「重新探测」跳过 TTL(否则用户按提示修好 gh 后还得等缓存过期)
#[test]
fn gh_cache_force_skips_ttl() {
    let mut cache = gh::GhStatusCache::new();
    cache.absorb(at(0), gh_available_stub("TZDXF"));
    assert!(cache.lookup(at(1_000), false).is_some());
    assert!(
        cache.lookup(at(1_000), true).is_none(),
        "force 必须绕过 TTL 重新探测"
    );
}

/// 核心回归:一次超时不能把可用的 gh 报成「调用失败 / 未检测到」,
/// 而是沿用上次成功状态,并说明本次探测失败的原因
#[test]
fn gh_cache_timeout_reuses_last_success_instead_of_reporting_failure() {
    let mut cache = gh::GhStatusCache::new();
    cache.absorb(at(1_000), gh_available_stub("TZDXF"));
    let served = cache.absorb(
        at(400_000),
        gh_failure_stub(
            gh::GH_STATE_TIMEOUT,
            "gh auth status 超过 20s 未返回(已重试 1 次)",
        ),
    );
    assert_eq!(served.state, gh::GH_STATE_AVAILABLE, "超时不得覆盖可用状态");
    assert_eq!(served.login, "TZDXF");
    assert!(served.stale, "必须标记为沿用上次成功结果");
    assert!(
        served.stale_reason.contains("超过 20s 未返回"),
        "{}",
        served.stale_reason
    );
    // 沿用的是上次成功探测的时间,不是这次超时的时刻
    assert_eq!(served.probed_at_ms, 1_000);
    assert!(served.stale_reason.contains("已重试"), "重试次数要带进细节");

    // 紧接着再进页面:仍然给可用的上次结果(不能突然变成失败态)
    let again = cache.lookup(at(405_000), false).expect("20 秒内应命中缓存");
    assert_eq!(again.state, gh::GH_STATE_AVAILABLE);
    assert!(again.stale);
    assert_eq!(again.login, "TZDXF");
}

/// 从未成功探测过时,超时就如实报「超时」——不是判成「未安装」
#[test]
fn gh_cache_timeout_without_history_is_reported_as_timeout() {
    let mut cache = gh::GhStatusCache::new();
    let served = cache.absorb(
        at(1_000),
        gh_failure_stub(gh::GH_STATE_TIMEOUT, "gh --version 超过 10s 未返回"),
    );
    assert_eq!(served.state, gh::GH_STATE_TIMEOUT);
    assert!(!served.stale, "没有可沿用的成功结果,不能假装是缓存复用");
    assert_eq!(served.error_code, "gh_cli_timeout");
    assert_eq!(served.probed_at_ms, 1_000);
}

/// 用户真的登出 / 卸载后,后续超时不能把过期账号复活
#[test]
fn gh_cache_authoritative_logout_clears_reused_success() {
    let mut cache = gh::GhStatusCache::new();
    cache.absorb(at(1_000), gh_available_stub("TZDXF"));
    cache.absorb(
        at(2_000),
        gh_failure_stub(
            gh::GH_STATE_LOGGED_OUT,
            "You are not logged into any GitHub hosts.",
        ),
    );
    let served = cache.absorb(
        at(3_000),
        gh_failure_stub(gh::GH_STATE_TIMEOUT, "超过 20s 未返回"),
    );
    assert_eq!(served.state, gh::GH_STATE_TIMEOUT);
    assert!(!served.stale);
    assert!(served.login.is_empty());
}

/// 探测时间由 absorb 落上(前端用它展示「上次探测于 …」)
#[test]
fn gh_cache_records_real_probe_time() {
    let mut cache = gh::GhStatusCache::new();
    let served = cache.absorb(at(1_700_000_000_000), gh_available_stub("TZDXF"));
    assert_eq!(served.probed_at_ms, 1_700_000_000_000);
}

/// 超时后 20 秒内不再自动重打 gh(只读缓存),过了窗口才允许再探
#[test]
fn gh_cache_throttles_automatic_retry_after_transient() {
    let mut cache = gh::GhStatusCache::new();
    cache.absorb(at(1_000), gh_available_stub("TZDXF"));
    cache.absorb(
        at(2_000),
        gh_failure_stub(gh::GH_STATE_TIMEOUT, "超过 20s 未返回"),
    );
    assert!(cache.lookup(at(2_000 + 19_999), false).is_some());
    assert!(
        cache.lookup(at(2_000 + 20_000), false).is_none(),
        "节流窗口到期后应重新探测"
    );
    // 手动刷新随时可用
    assert!(cache.lookup(at(2_001), true).is_none());
}

/// 超时只在「重试次数用尽」后上报,并且真的重试了(用时是两次等满时限)
#[cfg(unix)]
#[test]
fn gh_retry_helper_retries_timeout_once() {
    let started = std::time::Instant::now();
    let error = gh::run_gh_stdout_with_retry(
        std::path::Path::new("/bin/sh"),
        &["-c", "sleep 5"],
        Duration::from_millis(300),
        2,
    )
    .expect_err("超时必须返回 Timeout 而不是 Ok");
    match error {
        gh::GhError::Timeout { retries, .. } => assert_eq!(retries, 1, "应记录重试次数"),
        other => panic!("超时应映射为 GhError::Timeout,实际 {other:?}"),
    }
    assert!(
        started.elapsed() >= Duration::from_millis(560),
        "两次尝试都必须等满时限才放弃(耗时 {:?})",
        started.elapsed()
    );
}

/// 非超时错误不重试(重试也不会变好,只会拖慢报错)
#[cfg(unix)]
#[test]
fn gh_retry_helper_does_not_retry_real_failures() {
    let started = std::time::Instant::now();
    let error = gh::run_gh_stdout_with_retry(
        std::path::Path::new("/bin/sh"),
        &["-c", "echo boom >&2; exit 3"],
        Duration::from_secs(5),
        3,
    )
    .expect_err("退出码非零必须报错");
    match error {
        gh::GhError::Exit { code, stderr, .. } => {
            assert_eq!(code, Some(3));
            assert!(stderr.contains("boom"), "{stderr}");
        }
        other => panic!("非超时错误应保持 Exit,实际 {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "退出码非零不得重试(耗时 {:?})",
        started.elapsed()
    );
}
