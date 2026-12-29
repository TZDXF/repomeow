use super::*;

#[test]
fn report_generate_new_flags_and_defaults() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "generate",
        "-p",
        "/tmp/p",
        "--period-type",
        "daily",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::Generate {
        no_hooks,
        preview,
        preview_max_bytes,
        dry_run,
        ..
    }) = cli.command
    else {
        panic!("expected report generate");
    };
    assert!(!no_hooks);
    assert!(!preview);
    assert_eq!(preview_max_bytes, None);
    assert!(!dry_run);

    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "generate",
        "-p",
        "/tmp/p",
        "--period-type",
        "weekly",
        "--no-hooks",
        "--preview-max-bytes",
        "1024",
        "--dry-run",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::Generate {
        no_hooks,
        preview_max_bytes,
        dry_run,
        ..
    }) = cli.command
    else {
        panic!("expected report generate");
    };
    assert!(no_hooks && dry_run);
    assert_eq!(preview_max_bytes, Some(1024));
}

#[test]
fn schedule_set_requires_exactly_one_source() {
    assert!(Cli::try_parse_from(["repomeow", "report", "schedule-set"]).is_err());
    assert!(Cli::try_parse_from([
        "repomeow",
        "report",
        "schedule-set",
        "--content",
        "{}",
        "--stdin"
    ])
    .is_err());
    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "schedule-set",
        "--content",
        "{\"id\":\"s1\"}",
    ])
    .unwrap();
    assert_eq!(write_domains(&cli.command), &["report", "ai"]);
    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "schedule-delete",
        "--id",
        "s1",
        "--if-exists",
    ])
    .unwrap();
    assert_eq!(write_domains(&cli.command), &["report", "ai"]);
}

#[test]
fn hook_new_variants_and_headless_flags_parse() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "hook",
        "run",
        "-p",
        "/tmp/p",
        "--stage",
        "before_report",
        "--headless",
    ])
    .unwrap();
    let Commands::Hook(HookCommands::Run { headless, .. }) = &cli.command else {
        panic!("expected hook run");
    };
    assert!(headless);
    assert!(write_domains(&cli.command).is_empty());

    let cli = Cli::try_parse_from([
        "repomeow", "hook", "reorder", "-p", "/tmp/p", "--stage", "commit", "--ids", "3,1,2",
    ])
    .unwrap();
    let Commands::Hook(HookCommands::Reorder { ids, .. }) = &cli.command else {
        panic!("expected hook reorder");
    };
    assert_eq!(ids, &vec![3, 1, 2]);
    assert_eq!(write_domains(&cli.command), &["script"]);

    assert!(Cli::try_parse_from(["repomeow", "hook", "update", "--id", "1",]).is_ok());
}

#[test]
fn project_assets_and_history_read_are_not_write_domains() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "project",
        "assets",
        "-p",
        "/tmp/p",
        "--kind",
        "npm,compose",
    ])
    .unwrap();
    assert!(write_domains(&cli.command).is_empty());
    let cli =
        Cli::try_parse_from(["repomeow", "report", "history-list", "--limit", "500"]).unwrap();
    assert!(write_domains(&cli.command).is_empty());
    assert_eq!(
        failure_exit_code(&ToolFailure::new("invalid_arguments", "bad")),
        2
    );
}
