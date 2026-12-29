use clap::Parser;

use super::resource_tool::{McpCommands, ResourceCommands, SkillCommands};
use super::{lock_policy::LockMode, Cli, Commands};

#[test]
fn resource_project_write_subcommands_keep_flat_read_and_require_revision() {
    let read = Cli::try_parse_from([
        "repomeow",
        "resource",
        "project",
        "-d",
        "/tmp/demo",
        "--kind",
        "skills",
    ])
    .unwrap();
    assert!(matches!(
        read.command,
        Commands::Resource(ResourceCommands::Project { action: None, .. })
    ));

    let write = Cli::try_parse_from([
        "repomeow",
        "resource",
        "project",
        "assign",
        "-d",
        "/tmp/demo",
        "--id",
        "sk_1",
        "--kind",
        "skills",
        "--agents",
        "claude,codex",
        "--revision",
        "abc",
    ])
    .unwrap();
    let Commands::Resource(ResourceCommands::Project {
        directory,
        action: Some(_),
        ..
    }) = write.command
    else {
        panic!("expected project assign");
    };
    // clap 的 absolute_project_path 在 Windows 会把 /tmp/demo 解析到当前盘符（如 D:\\tmp\\demo）。
    let expected_dir = crate::path_util::absolute_project_path("/tmp/demo").unwrap();
    assert_eq!(directory.as_deref(), Some(expected_dir.as_str()));

    let missing_rev = Cli::try_parse_from([
        "repomeow",
        "resource",
        "project",
        "remove",
        "-d",
        "/tmp/demo",
        "--id",
        "sk_1",
        "--kind",
        "skills",
    ]);
    assert!(missing_rev.is_err());
}

#[test]
fn skill_import_requires_exactly_one_source_and_is_short_transaction() {
    for args in [
        vec!["repomeow", "resource", "skill", "import"],
        vec![
            "repomeow",
            "resource",
            "skill",
            "import",
            "--folder",
            "/a",
            "--url",
            "https://example.com/a",
        ],
    ] {
        assert!(Cli::try_parse_from(args).is_err());
    }
    let cli = Cli::try_parse_from([
        "repomeow",
        "resource",
        "skill",
        "import",
        "--url",
        "https://example.com/a.git",
        "--group",
        "dev",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Resource(ResourceCommands::Skill(SkillCommands::Import { .. }))
    ));
    assert_eq!(
        super::lock_policy::lock_mode_for_command(&cli.command),
        LockMode::ShortTransactionOnly
    );
}

#[test]
fn mcp_write_inputs_are_mutually_exclusive_and_stdin_flag_parses() {
    assert!(Cli::try_parse_from(["repomeow", "resource", "mcp", "create"]).is_err());
    assert!(Cli::try_parse_from([
        "repomeow",
        "resource",
        "mcp",
        "create",
        "--stdin",
        "--file",
        "/tmp/a.json"
    ])
    .is_err());
    let ok = Cli::try_parse_from([
        "repomeow", "resource", "mcp", "update", "--id", "m1", "--stdin",
    ])
    .unwrap();
    assert!(matches!(
        ok.command,
        Commands::Resource(ResourceCommands::Mcp(McpCommands::Update { .. }))
    ));
}

#[test]
fn cli_group_and_global_writes_parse() {
    for head in ["install-skill", "path-status"] {
        assert!(Cli::try_parse_from(["repomeow", "cli", head]).is_ok());
    }
    assert!(Cli::try_parse_from(["repomeow", "cli", "set-path"]).is_err());
    assert!(Cli::try_parse_from(["repomeow", "cli", "set-path", "--enabled", "false"]).is_ok());
    assert!(Cli::try_parse_from([
        "repomeow",
        "resource",
        "global",
        "unassign",
        "--agent",
        "claude",
        "--kind",
        "mcp",
        "--resource",
        "m1",
        "--revision",
        "r1"
    ])
    .is_ok());
    assert!(super::is_cli_head("cli"));
}
