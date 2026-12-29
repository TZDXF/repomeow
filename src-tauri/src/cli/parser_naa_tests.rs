use super::{failure_exit_code, write_domains, AccountCommands, Cli, Commands};
use crate::cli::util::ToolFailure;
use clap::Parser;

#[test]
fn account_token_sources_conflict_and_add_requires_one() {
    // 两两互斥:--token / --token-stdin / --token-file 任意两个同传都由 clap 拒绝(退出码 2)
    assert!(Cli::try_parse_from([
        "repomeow",
        "account",
        "add",
        "--provider",
        "github",
        "--label",
        "a",
        "--token",
        "x",
        "--token-stdin",
    ])
    .is_err());
    assert!(Cli::try_parse_from([
        "repomeow",
        "account",
        "add",
        "--provider",
        "github",
        "--label",
        "a",
        "--token-file",
        "a.txt",
        "--token-stdin",
    ])
    .is_err());
    assert!(Cli::try_parse_from([
        "repomeow",
        "account",
        "update",
        "--id",
        "1",
        "--label",
        "a",
        "--token",
        "x",
        "--token-file",
        "a.txt",
    ])
    .is_err());

    // add 未提供任何 token:preload 阶段报 invalid_arguments(退出 2)
    let mut add = match Cli::try_parse_from([
        "repomeow",
        "account",
        "add",
        "--provider",
        "github",
        "--label",
        "a",
    ])
    .unwrap()
    .command
    {
        Commands::Account(cmd) => cmd,
        _ => panic!("expected account"),
    };
    let failure = add.load_token().unwrap_err();
    assert_eq!(failure.code, "invalid_arguments");
    assert_eq!(failure_exit_code(&failure), 2);

    // update 不提供 token 保持原 token(None)
    let mut update = match Cli::try_parse_from([
        "repomeow", "account", "update", "--id", "3", "--label", "renamed",
    ])
    .unwrap()
    .command
    {
        Commands::Account(cmd) => cmd,
        _ => panic!("expected account update"),
    };
    update.load_token().unwrap();
    match update {
        AccountCommands::Update { token, .. } => assert!(token.is_none()),
        _ => panic!("expected update"),
    }
}

#[test]
fn account_token_file_and_trimming_rules() {
    let dir = std::env::temp_dir().join(format!(
        "repomeow-naa-token-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let token_path = dir.join("token.txt");
    std::fs::write(&token_path, "\u{feff}  ghp_sample_token_1234 \r\n").unwrap();
    let mut update = match Cli::try_parse_from([
        "repomeow",
        "account",
        "update",
        "--id",
        "1",
        "--label",
        "l",
        "--token-file",
        token_path.to_str().unwrap(),
    ])
    .unwrap()
    .command
    {
        Commands::Account(cmd) => cmd,
        _ => unreachable!(),
    };
    update.load_token().unwrap();
    assert!(matches!(
        update,
        AccountCommands::Update { token: Some(ref t), .. } if t == "ghp_sample_token_1234"
    ));

    // 空 token 文件报错
    std::fs::write(&token_path, "  \r\n").unwrap();
    assert!(crate::cli::account_tool::token_from_file(token_path.to_str().unwrap()).is_err());
    // 非 UTF-8 报错
    std::fs::write(&token_path, [0xff, 0xfe, 0x00]).unwrap();
    assert!(crate::cli::account_tool::token_from_file(token_path.to_str().unwrap()).is_err());
    // 超过 16 KiB 报错
    std::fs::write(&token_path, vec![b'a'; 16 * 1024 + 1]).unwrap();
    let failure =
        crate::cli::account_tool::token_from_file(token_path.to_str().unwrap()).unwrap_err();
    assert_eq!(failure_exit_code(&failure), 2);
    // 目录拒绝
    assert!(crate::cli::account_tool::token_from_file(dir.to_str().unwrap()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_new_command_parsers_and_write_domains() {
    assert!(Cli::try_parse_from(["repomeow", "ai", "provider-set", "--content", "{}"]).is_ok());
    assert!(Cli::try_parse_from([
        "repomeow", "ai", "provider-set", "--id", "p1", "--content", "{}",
    ])
    .is_ok());
    assert!(Cli::try_parse_from([
        "repomeow",
        "ai",
        "provider-set",
        "--file",
        "a.json",
        "--content",
        "{}",
    ])
    .is_err());
    assert!(Cli::try_parse_from(["repomeow", "ai", "provider-set",]).is_err());

    // --model 单独传被 clap 拒绝;搭配 --provider 合法
    let bare_model = Cli::try_parse_from(["repomeow", "ai", "test", "--model", "m1"]).unwrap_err();
    assert_eq!(bare_model.exit_code(), 2);
    assert!(Cli::try_parse_from([
        "repomeow",
        "ai",
        "test",
        "--provider",
        "deepseek",
        "--model",
        "m1",
    ])
    .is_ok());

    assert!(Cli::try_parse_from([
        "repomeow",
        "account",
        "repos",
        "--account",
        "1",
        "--owner",
        "org",
        "--limit",
        "20",
        "--page",
        "2",
    ])
    .is_ok());
    assert!(Cli::try_parse_from([
        "repomeow",
        "account",
        "repos",
        "--account",
        "1",
        "--limit",
        "0",
    ])
    .is_err());
    assert!(
        Cli::try_parse_from(["repomeow", "account", "cli-status", "--provider", "gh",]).is_ok()
    );
    assert!(
        Cli::try_parse_from(["repomeow", "account", "cli-status", "--provider", "invalid",])
            .is_err()
    );

    let provider_set = Cli::try_parse_from([
        "repomeow",
        "ai",
        "provider-set",
        "--content",
        "{\"baseUrl\":\"https://x/v1\"}",
    ])
    .unwrap()
    .command;
    assert_eq!(write_domains(&provider_set), &["ai"]);
    let provider_del = Cli::try_parse_from(["repomeow", "ai", "provider-delete", "--id", "x"])
        .unwrap()
        .command;
    assert_eq!(write_domains(&provider_del), &["ai"]);
    let import_cc = Cli::try_parse_from(["repomeow", "ai", "import-cc-switch", "--path", "/tmp/x"])
        .unwrap()
        .command;
    assert_eq!(write_domains(&import_cc), &["ai"]);

    let models = Cli::try_parse_from(["repomeow", "ai", "models", "--provider", "x"])
        .unwrap()
        .command;
    assert!(write_domains(&models).is_empty());
    let test = Cli::try_parse_from(["repomeow", "ai", "test"])
        .unwrap()
        .command;
    assert!(write_domains(&test).is_empty());

    assert_eq!(
        failure_exit_code(&ToolFailure::new("ai_config_conflict", "conflict")),
        1
    );
    assert_eq!(
        failure_exit_code(&ToolFailure::new("ai_provider_not_found", "missing")),
        1
    );
}

#[test]
fn ai_test_runtime_rejects_model_without_provider_and_unknown_provider() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = std::env::temp_dir().join(format!(
        "repomeow-naa-ai-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let failure = runtime
        .block_on(super::ai_tool::ai_test_impl(None, Some("m1"), Some(&dir)))
        .unwrap_err();
    assert_eq!(failure.code, "invalid_arguments");
    assert_eq!(failure_exit_code(&failure), 2);

    let missing = runtime
        .block_on(super::ai_tool::ai_test_impl(
            Some("missing-provider"),
            Some("m1"),
            Some(&dir),
        ))
        .unwrap_err();
    assert_eq!(missing.code, "ai_provider_not_found");
    assert_eq!(failure_exit_code(&missing), 1);

    let models_missing = runtime
        .block_on(super::ai_tool::ai_models_impl(
            Some("missing-provider"),
            Some(&dir),
        ))
        .unwrap_err();
    assert_eq!(models_missing.code, "ai_provider_not_found");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn account_repos_owner_filter_and_pagination_mapping() {
    let repo = |owner: &str, name: &str, branch: &str| crate::commands::account::RemoteRepo {
        repo_id: name.into(),
        owner: owner.into(),
        name: name.into(),
        full_name: format!("{owner}/{name}"),
        description: String::new(),
        html_url: format!("https://example.com/{owner}/{name}"),
        http_clone_url: format!("https://example.com/{owner}/{name}.git"),
        ssh_clone_url: format!("git@example.com:{owner}/{name}.git"),
        default_branch: branch.into(),
        is_private: true,
        updated_at: "2026-01-01T00:00:00Z".into(),
    };
    let repos = vec![
        repo("Acme", "r1", "main"),
        repo("other", "r2", "dev"),
        repo("acme", "r3", "main"),
        repo("ACME", "r4", "trunk"),
    ];
    let (total, page1) =
        crate::commands::account::filter_and_paginate_repos(repos.clone(), Some("acme"), 1, 2);
    assert_eq!(total, 3);
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0].full_name, "Acme/r1");
    assert_eq!(page1[1].default_branch, "main");
    let (total2, page2) =
        crate::commands::account::filter_and_paginate_repos(repos, Some("ACME"), 2, 2);
    assert_eq!(total2, 3);
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0].full_name, "ACME/r4");
    let serialized = serde_json::to_value(&page1[0]).unwrap();
    assert_eq!(serialized["httpCloneUrl"], "https://example.com/Acme/r1.git");
    assert_eq!(serialized["sshCloneUrl"], "git@example.com:Acme/r1.git");
    assert_eq!(serialized["isPrivate"], true);
    assert!(serialized.get("token").is_none());
}
