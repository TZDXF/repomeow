use super::*;

#[test]
fn history_create_no_notify_flag_defaults_false_and_parses() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "history-create",
        "-p",
        "/tmp/p",
        "--period-type",
        "daily",
        "--content",
        "body",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::HistoryCreate { no_notify, .. }) = cli.command else {
        panic!("expected report history-create");
    };
    assert!(!no_notify, "默认应发送报告通知");

    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "history-create",
        "-p",
        "/tmp/p",
        "--period-type",
        "weekly",
        "--no-notify",
        "--content",
        "body",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::HistoryCreate { no_notify, .. }) = cli.command else {
        panic!("expected report history-create");
    };
    assert!(no_notify);
}

#[test]
fn history_update_notify_flag_defaults_false_and_parses() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "history-update",
        "--id",
        "7",
        "--content",
        "body",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::HistoryUpdate { id, notify, .. }) = cli.command else {
        panic!("expected report history-update");
    };
    assert_eq!(id, 7);
    assert!(!notify, "history-update 默认不重发推送");

    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "history-update",
        "--id",
        "7",
        "--notify",
        "--content",
        "body",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::HistoryUpdate { notify, .. }) = cli.command else {
        panic!("expected report history-update");
    };
    assert!(notify);
}
