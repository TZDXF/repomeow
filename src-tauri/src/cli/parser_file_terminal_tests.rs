//! file / pin / terminal / service 参数互斥、条件必填与写域契约测试。

use clap::Parser;

use super::{write_domains, Cli, Commands, FileCommands, PinCommands, ServiceCommands};

#[test]
fn file_save_requires_exactly_one_content_source() {
    let base = [
        "repomeow",
        "file",
        "save",
        "-p",
        "/tmp/project",
        "--path",
        "a.txt",
    ];
    assert!(
        Cli::try_parse_from(base).is_err(),
        "content source required"
    );

    for extra in [
        &["--content", "hello"][..],
        &["--content-file", "in.txt"][..],
        &["--stdin"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        let cli = Cli::try_parse_from(args).unwrap();
        assert!(matches!(
            cli.command,
            Commands::File(FileCommands::Save { .. })
        ));
    }

    for extra in [
        &["--content", "a", "--content-file", "f"][..],
        &["--content", "a", "--stdin"][..],
        &["--content-file", "f", "--stdin"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        assert!(Cli::try_parse_from(args).is_err(), "conflict: {extra:?}");
    }
}

#[test]
fn file_save_expected_sources_conflict_and_write_domains_unchanged() {
    let base = [
        "repomeow",
        "file",
        "save",
        "-p",
        "/tmp/project",
        "--path",
        "a.txt",
        "--content",
        "next",
    ];
    for expected in [
        &["--expected-content", "prev"][..],
        &["--expected-file", "prev.txt"][..],
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(expected);
        let cli = Cli::try_parse_from(args).unwrap();
        assert_eq!(write_domains(&cli.command), &["file", "script", "wiki"]);
    }

    let mut both = base.to_vec();
    both.extend_from_slice(&["--expected-content", "prev", "--expected-file", "prev.txt"]);
    assert!(Cli::try_parse_from(both).is_err());

    // 只有 expected 没有内容源仍报错
    assert!(Cli::try_parse_from([
        "repomeow",
        "file",
        "save",
        "-p",
        "/tmp/project",
        "--path",
        "a.txt",
        "--expected-content",
        "prev",
    ])
    .is_err());
}

#[test]
fn pin_set_runtime_precheck_returns_invalid_arguments_only_when_pinning() {
    let root = std::env::temp_dir().join(format!(
        "repomeow-pin-precheck-{}",
        crate::time_util::now_ts_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();

    for (label, command) in [
        (None, None),
        (Some("dev"), None),
        (None, Some("pnpm dev")),
        (Some("  "), Some("pnpm dev")),
    ] {
        let err = super::pin_tool::set_pin_impl(
            "/tmp/nonexistent-project",
            "packageScript",
            ".\ndev",
            true,
            label,
            command,
            None,
            Some(&root),
        )
        .unwrap_err();
        assert_eq!(err.code, "invalid_arguments");
    }

    // --pinned false 不触发 label/command 前置必填检查(会因项目未登记返回 project_not_found)
    let err = super::pin_tool::set_pin_impl(
        "/tmp/nonexistent-project",
        "packageScript",
        ".\ndev",
        false,
        None,
        None,
        None,
        Some(&root),
    )
    .unwrap_err();
    assert_eq!(err.code, "project_not_found");

    // clap 仍允许 pin set 不传 label/command(由前置检查给出明确 flag 提示)
    let cli = Cli::try_parse_from([
        "repomeow",
        "pin",
        "set",
        "-p",
        "/tmp/p",
        "--kind",
        "packageScript",
        "--target-key",
        "k",
        "--pinned",
        "true",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Pin(PinCommands::Set { .. })
    ));
    assert_eq!(write_domains(&cli.command), &["pin"]);

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn service_resize_bounds_and_rename_alias_parse() {
    for (cols, rows) in [("0", "24"), ("24", "0"), ("1001", "24"), ("24", "1001")] {
        assert!(Cli::try_parse_from([
            "repomeow", "service", "resize", "--id", "1", "--cols", cols, "--rows", rows,
        ])
        .is_err());
    }
    for (cols, rows) in [("1", "1"), ("1000", "1000"), ("120", "40")] {
        let cli = Cli::try_parse_from([
            "repomeow", "service", "resize", "--id", "9", "--cols", cols, "--rows", rows,
        ])
        .unwrap();
        assert!(write_domains(&cli.command).is_empty());
        assert!(matches!(
            cli.command,
            Commands::Service(ServiceCommands::Resize { id: 9, .. })
        ));
    }

    let cli = Cli::try_parse_from([
        "repomeow",
        "service",
        "rename",
        "--id",
        "5",
        "--label",
        "dev-server",
    ])
    .unwrap();
    assert!(write_domains(&cli.command).is_empty());
    assert!(matches!(
        cli.command,
        Commands::Service(ServiceCommands::Rename { id: 5, ref name }) if name == "dev-server"
    ));
}

#[test]
fn terminal_create_shell_accepts_optional_project_and_shell() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "terminal",
        "create",
        "shell",
        "--shell",
        "powershell",
        "--name",
        "ops",
    ])
    .unwrap();
    assert!(write_domains(&cli.command).is_empty());
    assert!(matches!(
        cli.command,
        Commands::Terminal(super::TerminalCommands::Create { .. })
    ));

    assert!(
        Cli::try_parse_from(["repomeow", "terminal", "create", "shell", "-p", "/tmp/repo"]).is_ok()
    );
}
