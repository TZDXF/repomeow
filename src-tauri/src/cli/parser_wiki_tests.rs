use clap::Parser;

use super::{lock_policy, Cli, Commands, WikiCommands};

#[test]
fn wiki_regenerate_page_parses_and_uses_short_transaction_lock() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "regenerate-page",
        "-p",
        "/tmp/wiki-proj",
        "--page-id",
        "overview",
    ])
    .unwrap();
    assert_eq!(
        lock_policy::lock_mode_for_command(&cli.command),
        lock_policy::LockMode::ShortTransactionOnly
    );
    match cli.command {
        Commands::Wiki(WikiCommands::RegeneratePage {
            project_directory,
            page_id,
            language,
        }) => {
            assert!(project_directory.ends_with("wiki-proj"));
            assert_eq!(page_id, "overview");
            assert_eq!(language, None);
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "regenerate-page",
        "--project-directory",
        "/tmp/wiki-proj",
        "--page-id",
        "arch",
        "--language",
        "en-US",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::RegeneratePage {
            language: Some(ref lang),
            ..
        }) if lang == "en-US"
    ));

    assert!(Cli::try_parse_from([
        "repomeow",
        "wiki",
        "regenerate-page",
        "-p",
        "/tmp/wiki-proj"
    ])
    .is_err());
}

#[test]
fn wiki_read_parses_offset_and_max_bytes_defaults() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "read",
        "-p",
        "/tmp/wiki-proj",
        "--page-id",
        "overview",
    ])
    .unwrap();
    match cli.command {
        Commands::Wiki(WikiCommands::Read {
            offset_bytes,
            max_bytes,
            ..
        }) => {
            assert_eq!(offset_bytes, 0);
            assert_eq!(max_bytes, 24 * 1024);
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "read",
        "-p",
        "/tmp/wiki-proj",
        "--page-id",
        "overview",
        "--offset-bytes",
        "12",
        "--max-bytes",
        "262144",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::Read {
            offset_bytes: 12,
            max_bytes: 262144,
            ..
        })
    ));
}

#[test]
fn wiki_config_set_defaults_to_patch_and_supports_reset() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "config-set",
        "-p",
        "/tmp/wiki-proj",
        "--concurrency",
        "3",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::ConfigSet {
            concurrency: Some(3),
            reset_unspecified: false,
            ..
        })
    ));

    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "config-set",
        "-p",
        "/tmp/wiki-proj",
        "--reset-unspecified",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::ConfigSet {
            reset_unspecified: true,
            ..
        })
    ));
}

#[test]
fn wiki_update_supports_fallback_regenerate_flag() {
    let cli = Cli::try_parse_from(["repomeow", "wiki", "update", "-p", "/tmp/wiki-proj"]).unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::Update {
            fallback_regenerate: false,
            ..
        })
    ));

    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "update",
        "-p",
        "/tmp/wiki-proj",
        "--fallback-regenerate",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::Update {
            fallback_regenerate: true,
            ..
        })
    ));
}
