//! 独立 parser / 锁策略 / 退出码契约单测,避免与其他 Worker 改动 tests.rs 冲突。

use clap::Parser;

use super::{failure_exit_code, lock_policy, Cli, Commands, NotifyCommands, ReportCommands};
use crate::cli::util::ToolFailure;

#[test]
fn report_body_requires_exactly_one_source() {
    let base = [
        "repomeow",
        "report",
        "history-create",
        "-p",
        "/tmp/project",
        "--period-type",
        "daily",
    ];
    assert!(Cli::try_parse_from(base).is_err(), "body group is required");

    for extra in [
        &["--content", "body", "--stdin"][..],
        &["--content", "body", "--file", "a.md"][..],
        &["--file", "a.md", "--stdin"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        assert!(
            Cli::try_parse_from(args).is_err(),
            "sources conflict: {extra:?}"
        );
    }

    for extra in [
        &["--content", "body"][..],
        &["--stdin"][..],
        &["--file", "a.md"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        let cli = Cli::try_parse_from(args).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Report(ReportCommands::HistoryCreate { .. })
        ));
    }

    assert!(Cli::try_parse_from(["repomeow", "report", "history-update", "--id", "3"]).is_err());
    assert!(Cli::try_parse_from([
        "repomeow",
        "report",
        "history-update",
        "--id",
        "3",
        "--content",
        "ok",
        "--stdin"
    ])
    .is_err());
}

#[test]
fn notify_stdin_conflicts_and_limit_bounds_are_enforced_by_clap() {
    assert!(Cli::try_parse_from([
        "repomeow",
        "notify",
        "add",
        "--kind",
        "telegram",
        "--events",
        "report",
        "--stdin",
        "--webhook-url",
        "https://example.test/hook"
    ])
    .is_err());

    let cli =
        Cli::try_parse_from(["repomeow", "notify", "update", "--id", "c1", "--stdin"]).unwrap();
    let Commands::Notify(command) = cli.command else {
        panic!("expected notify command");
    };
    // clap 解析阶段不读 stdin,只有 load_input 才消费。
    assert!(matches!(command, NotifyCommands::Update { .. }));

    assert!(Cli::try_parse_from(["repomeow", "notify", "log", "--limit", "0"]).is_err());
    assert!(Cli::try_parse_from(["repomeow", "notify", "log", "--limit", "201"]).is_err());
    assert!(Cli::try_parse_from(["repomeow", "notify", "add", "--kind", "telegram"]).is_err());
}

#[test]
fn invalid_arguments_exit_code_is_two_for_parse_and_runtime_failures() {
    let (code, output) =
        super::format_parse_error(Cli::try_parse_from(["repomeow", "project", "add"]).unwrap_err());
    assert_eq!(code, 2);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&output).unwrap()["code"],
        "invalid_arguments"
    );
    assert_eq!(
        failure_exit_code(&ToolFailure::new("invalid_arguments", "blank body")),
        2
    );
    assert_eq!(
        failure_exit_code(&ToolFailure::new("notify_channel_invalid", "bad channel")),
        1
    );
}

#[test]
fn slow_ai_commands_map_to_short_transaction_only_lock_mode() {
    let wiki = Cli::try_parse_from(["repomeow", "wiki", "generate", "-p", "/tmp/project"]).unwrap();
    assert_eq!(
        lock_policy::lock_mode_for_command(&wiki.command),
        lock_policy::LockMode::ShortTransactionOnly
    );
    let tag = Cli::try_parse_from(["repomeow", "tag", "create", "--name", "t"]).unwrap();
    assert_eq!(
        lock_policy::lock_mode_for_command(&tag.command),
        lock_policy::LockMode::Exclusive
    );
}
