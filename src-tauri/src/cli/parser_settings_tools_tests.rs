use clap::Parser;

use super::{Cli, Commands};

#[test]
fn settings_set_requires_exactly_one_patch_source() {
    assert!(Cli::try_parse_from(["repomeow", "settings", "set"]).is_err());
    assert!(
        Cli::try_parse_from(["repomeow", "settings", "set", "--patch", "{}", "--stdin"]).is_err()
    );
    assert!(Cli::try_parse_from([
        "repomeow",
        "settings",
        "set",
        "--patch",
        "{}",
        "--patch-file",
        "p.json"
    ])
    .is_err());

    let cli = Cli::try_parse_from([
        "repomeow",
        "settings",
        "set",
        "--patch",
        r#"{"language":"en-US"}"#,
    ])
    .unwrap();
    assert!(matches!(cli.command, Commands::Settings(_)));

    let get = Cli::try_parse_from([
        "repomeow",
        "settings",
        "get",
        "--keys",
        "language,jdkSettings",
    ])
    .unwrap();
    match get.command {
        Commands::Settings(super::settings_tool::SettingsCommands::Get { keys }) => {
            assert_eq!(keys, vec!["language", "jdkSettings"]);
        }
        _ => panic!("expected settings get"),
    }
}

#[test]
fn toolchain_and_jdk_flags_parse() {
    let list = Cli::try_parse_from(["repomeow", "toolchain", "list", "--check-update"]).unwrap();
    assert!(matches!(list.command, Commands::Toolchain(_)));

    let update =
        Cli::try_parse_from(["repomeow", "toolchain", "check-update", "--tool", "rustc"]).unwrap();
    assert!(matches!(update.command, Commands::Toolchain(_)));

    assert!(Cli::try_parse_from(["repomeow", "jdk", "remote", "--vendor", "bogus"]).is_err());
    let remote = Cli::try_parse_from(["repomeow", "jdk", "remote", "--vendor", "zulu"]).unwrap();
    assert!(matches!(remote.command, Commands::Jdk(_)));
    let jdk_list = Cli::try_parse_from(["repomeow", "jdk", "list", "--detected"]).unwrap();
    assert!(matches!(jdk_list.command, Commands::Jdk(_)));
}

#[test]
fn settings_write_domains_only_set_writes_settings_domain() {
    let set = Cli::try_parse_from(["repomeow", "settings", "set", "--stdin"]).unwrap();
    assert_eq!(super::write_domains(&set.command), &["settings"]);
    let get = Cli::try_parse_from(["repomeow", "settings", "get"]).unwrap();
    assert!(super::write_domains(&get.command).is_empty());
    let tool = Cli::try_parse_from(["repomeow", "toolchain", "list"]).unwrap();
    assert!(super::write_domains(&tool.command).is_empty());
    let jdk = Cli::try_parse_from(["repomeow", "jdk", "list"]).unwrap();
    assert!(super::write_domains(&jdk.command).is_empty());
}
