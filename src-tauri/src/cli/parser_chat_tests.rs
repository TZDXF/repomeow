//! `chat` 子命令 parser、锁策略与 write_domains 契约单测。

use clap::Parser;

use super::{failure_exit_code, lock_policy, util::ToolFailure, ChatCommands, Cli, Commands};

#[test]
fn chat_send_requires_exactly_one_message_source() {
    let base = ["repomeow", "chat", "send", "-p", "/tmp/chat-parser-project"];

    assert!(Cli::try_parse_from(base).is_err(), "缺消息来源应报错");

    for extra in [
        &["--message", "hi", "--content", "body"][..],
        &["--message", "hi", "--stdin"][..],
        &["--content", "body", "--stdin"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        assert!(
            Cli::try_parse_from(args).is_err(),
            "互斥来源未拦截: {extra:?}"
        );
    }

    for extra in [
        &["--message", "hi"][..],
        &["--content", "body"][..],
        &["--stdin"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        let cli = Cli::try_parse_from(args).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Chat(ChatCommands::Send {
                jsonl: false,
                timeout_secs: 300,
                auto_approve: false,
                ..
            })
        ));
    }
}

#[test]
fn chat_send_flags_parse_allow_tools_and_lock_policy() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "chat",
        "send",
        "--project",
        "/tmp/chat-parser-project",
        "--content",
        "hi",
        "--session-id",
        "session_01",
        "--model",
        "mock/mock-model",
        "--thinking",
        "high",
        "--jsonl",
        "--timeout-secs",
        "12",
        "--allow-tools",
        "bash,write",
        "--allow-tools",
        "edit",
    ])
    .unwrap();
    assert_eq!(
        lock_policy::lock_mode_for_command(&cli.command),
        lock_policy::LockMode::ShortTransactionOnly
    );
    let Commands::Chat(ChatCommands::Send {
        allow_tools,
        auto_approve,
        jsonl,
        timeout_secs,
        ..
    }) = cli.command
    else {
        panic!("expected chat send");
    };
    assert_eq!(allow_tools, vec!["bash", "write", "edit"]);
    assert!(!auto_approve);
    assert!(jsonl);
    assert_eq!(timeout_secs, 12);
}

#[test]
fn chat_session_management_subcommands_parse() {
    assert!(Cli::try_parse_from([
        "repomeow",
        "chat",
        "session-list",
        "-p",
        "/tmp/proj",
        "--limit",
        "10"
    ])
    .is_ok());
    assert!(
        Cli::try_parse_from(["repomeow", "chat", "session-get", "--session-id", "abc"]).is_ok()
    );
    let cli = Cli::try_parse_from([
        "repomeow",
        "chat",
        "session-delete",
        "--session-id",
        "abc",
        "--project",
        "/tmp/proj",
    ])
    .unwrap();
    assert_eq!(
        lock_policy::lock_mode_for_command(&cli.command),
        lock_policy::LockMode::Exclusive
    );

    // 路径穿越形式的 session-id 能通过 clap 字符串解析,但在运行核心被 invalid_arguments 拦截;
    // 这里直接验证业务错误码与退出码契约。
    let err = ToolFailure::new("chat_session_not_found", "missing");
    assert_eq!(failure_exit_code(&err), 1);
    let arg_err = ToolFailure::new("invalid_arguments", "bad session id");
    assert_eq!(failure_exit_code(&arg_err), 2);
}
