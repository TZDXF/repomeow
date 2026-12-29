use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::params;
use serde_json::json;

use crate::commands::wiki::wiki_dir_in;
use crate::db::Db;
use crate::path_util::{absolute_project_path, clean_str};

use super::ai_tool::*;
use super::file_tool::*;
use super::pin_tool::*;
use super::project_tool::*;
use super::report_tool::*;
use super::script_tool::*;
use super::tag_tool::*;
use super::util::*;
use super::wiki_tool::*;
use super::*;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!(
        "repomeow-cli-{tag}-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos(),
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn cli_head_detection_only_accepts_known_subcommands() {
    // 与 Commands 一一对应的 22 个顶层业务组(不含内部 __service-runner 与 help/version flag)。
    const HEADS: [&str; 22] = [
        "wiki",
        "project",
        "workspace",
        "report",
        "tag",
        "script",
        "hook",
        "notify",
        "pin",
        "hidden",
        "resource",
        "ai",
        "prompt",
        "account",
        "file",
        "terminal",
        "service",
        "cli",
        "settings",
        "toolchain",
        "jdk",
        "chat",
    ];
    for head in HEADS {
        assert!(is_cli_head(head), "should enter CLI mode: {head}");
    }
    // clap 实际顶层子命令集合与 is_cli_head 白名单双向一致
    let mut clap_heads: Vec<String> = <Cli as clap::CommandFactory>::command()
        .get_subcommands()
        .map(|sub| sub.get_name().to_string())
        .collect();
    clap_heads.sort();
    let mut expected_heads: Vec<String> = HEADS.iter().map(|s| (*s).to_string()).collect();
    expected_heads.sort();
    assert_eq!(
        clap_heads, expected_heads,
        "clap 顶层组与 22 组清单必须一致"
    );
    for other in [
        "status",
        "commit_code",
        "git",
        "docker",
        "help",
        "--mcp",
        "--autostart",
        "repomeow",
    ] {
        assert!(!is_cli_head(other), "should not enter CLI mode: {other}");
    }
}

#[test]
fn cli_parses_terminal_tab_commands() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "terminal",
        "create",
        "npm",
        "-p",
        "D:/repo",
        "--name",
        "dev",
        "--package",
        "apps/web",
    ])
    .unwrap();
    let Commands::Terminal(TerminalCommands::Create {
        command:
            TerminalCreateCommands::Npm {
                project_directory,
                name,
                package,
            },
    }) = cli.command
    else {
        panic!("expected terminal create npm");
    };
    assert_eq!(project_directory, absolute_project_path("D:/repo").unwrap());
    assert_eq!(name, "dev");
    assert_eq!(package, "apps/web");

    let cli = Cli::try_parse_from([
        "repomeow", "terminal", "create", "custom", "-p", "D:/repo", "--id", "3",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Terminal(TerminalCommands::Create {
            command: TerminalCreateCommands::Custom { id: 3, .. }
        })
    ));

    // 任意命令文本不再是 CLI 的合法入口。
    assert!(Cli::try_parse_from([
        "repomeow",
        "terminal",
        "create",
        "-p",
        "D:/repo",
        "--command",
        "pnpm dev",
    ])
    .is_err());

    assert!(Cli::try_parse_from([
        "repomeow",
        "terminal",
        "create",
        "docker",
        "-p",
        "D:/repo",
        "--file",
        "compose.yml",
    ])
    .is_err());

    let cli = Cli::try_parse_from([
        "repomeow", "terminal", "input", "--id", "7", "--text", "y", "--enter",
    ])
    .unwrap();
    let Commands::Terminal(TerminalCommands::Input {
        id, text, enter, ..
    }) = cli.command
    else {
        panic!("expected terminal input");
    };
    assert_eq!(id, 7);
    assert_eq!(text, "y");
    assert!(enter);

    for action in ["start", "stop", "restart"] {
        let cli = Cli::try_parse_from(["repomeow", "terminal", action, "--id", "7"]).unwrap();
        let Commands::Terminal(command) = cli.command else {
            panic!("expected terminal command");
        };
        match (action, command) {
            ("start", TerminalCommands::Start { id: 7, .. })
            | ("stop", TerminalCommands::Stop { id: 7, .. })
            | ("restart", TerminalCommands::Restart { id: 7, .. }) => {}
            _ => panic!("unexpected terminal action: {action}"),
        }
    }
}

#[test]
fn cli_parses_wiki_generate_and_update() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "wiki",
        "generate",
        "-p",
        "D:/repo",
        "--language",
        "en-US",
        "--concurrency",
        "4",
    ])
    .unwrap();
    let Commands::Wiki(WikiCommands::Generate {
        project_directory,
        language,
        concurrency,
    }) = cli.command
    else {
        panic!("expected wiki generate");
    };
    assert_eq!(project_directory, absolute_project_path("D:/repo").unwrap());
    assert_eq!(language.as_deref(), Some("en-US"));
    assert_eq!(concurrency, 4);

    let cli = Cli::try_parse_from(["repomeow", "wiki", "update", "-p", "D:/repo"]).unwrap();
    assert!(matches!(
        cli.command,
        Commands::Wiki(WikiCommands::Update { .. })
    ));
}

#[test]
fn wiki_generate_language_is_validated() {
    assert_eq!(wiki_language(None).unwrap(), "zh-CN");
    assert_eq!(wiki_language(Some("en-US".into())).unwrap(), "en-US");
    let error = wiki_language(Some("fr-FR".into())).unwrap_err();
    assert_eq!(error.code, "invalid_language");
}

#[test]
fn wiki_project_name_uses_registered_custom_name() {
    let data_root = temp_dir("wiki-project-name");
    seed_db(&data_root);
    let db = open_db(&data_root).unwrap();
    {
        let conn = db.0.lock().unwrap();
        conn.execute(
            "UPDATE projects SET name = '自定义项目名' WHERE path = ?1",
            [clean_str("D:/projects/demo")],
        )
        .unwrap();
    }
    assert_eq!(
        wiki_project_name(&db, "D:/projects/demo").unwrap(),
        "自定义项目名"
    );
    assert_eq!(
        wiki_project_name(&db, "D:/projects/unregistered").unwrap(),
        "unregistered"
    );

    drop(db);
    let _ = fs::remove_dir_all(data_root);
}

#[tokio::test]
async fn wiki_update_without_generated_wiki_is_a_noop() {
    let data_root = temp_dir("wiki-update-empty");
    let project = temp_dir("wiki-update-project");
    let result = update_wiki_impl(
        project.to_string_lossy().into_owned(),
        None,
        false,
        false,
        Some(&data_root),
    )
    .await
    .unwrap();
    assert_eq!(result["updated"], json!(false));
    assert_eq!(result["updatedPageCount"], json!(0));
    assert_eq!(result["updatedPageIds"], json!([]));

    let _ = fs::remove_dir_all(data_root);
    let _ = fs::remove_dir_all(project);
}

#[test]
fn cli_parses_report_generate_defaults() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "report",
        "generate",
        "-p",
        "D:/a,D:/b",
        "--period-type",
        "weekly",
    ])
    .unwrap();
    let Commands::Report(ReportCommands::Generate {
        project_directories,
        period_type,
        date_from,
        author_mode,
        ..
    }) = cli.command
    else {
        panic!("expected report generate");
    };
    assert_eq!(
        project_directories,
        vec![
            absolute_project_path("D:/a").unwrap(),
            absolute_project_path("D:/b").unwrap()
        ]
    );
    assert_eq!(period_type, "weekly");
    assert!(date_from.is_none());
    assert!(author_mode.is_none());
}

#[test]
fn cli_rejects_unknown_subcommand() {
    assert!(Cli::try_parse_from(["repomeow", "wiki", "frobnicate"]).is_err());
    assert!(Cli::try_parse_from(["repomeow", "unknown"]).is_err());
}
#[test]
fn wiki_directory_returns_completed_meta() {
    let data_root = temp_dir("wiki-completed");
    let project = temp_dir("wiki-project");
    let project_path = project.to_string_lossy().into_owned();
    let dir = wiki_dir_in(&data_root.join(WIKI_DIR_NAME), &project_path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(WIKI_META_FILE),
        r#"{"status":"completed","version":1,"outline":[]}"#,
    )
    .unwrap();

    let output = get_wiki_directory_impl(
        GetWikiDirectoryInput {
            project_directory: project_path,
        },
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(output.meta["status"], "completed");
    assert_eq!(PathBuf::from(output.meta_path), dir.join(WIKI_META_FILE));

    let _ = fs::remove_dir_all(data_root);
    let _ = fs::remove_dir_all(project);
}

#[test]
fn wiki_directory_rejects_missing_or_incomplete_meta() {
    let data_root = temp_dir("wiki-missing");
    let project_path = "D:/projects/missing".to_string();
    let missing = get_wiki_directory_impl(
        GetWikiDirectoryInput {
            project_directory: project_path.clone(),
        },
        Some(&data_root),
    )
    .unwrap_err();
    assert_eq!(missing.code, "wiki_not_generated");

    let dir = wiki_dir_in(&data_root.join(WIKI_DIR_NAME), &project_path);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(WIKI_META_FILE), r#"{"status":"generating"}"#).unwrap();
    let incomplete = get_wiki_directory_impl(
        GetWikiDirectoryInput {
            project_directory: project_path,
        },
        Some(&data_root),
    )
    .unwrap_err();
    assert_eq!(incomplete.code, "wiki_not_generated");

    let _ = fs::remove_dir_all(data_root);
}

fn seed_wiki(data_root: &Path, project_path: &str) {
    let dir = wiki_dir_in(&data_root.join(WIKI_DIR_NAME), project_path);
    fs::create_dir_all(dir.join("pages")).unwrap();
    fs::write(
        dir.join(WIKI_META_FILE),
        r#"{"status":"completed","version":1,"generatedAt":"2026-09-01 10:00","outline":[{"id":"overview","file":"01-overview.md","title":"总览","description":"项目总览","relevantFiles":["src/main.ts"]}]}"#,
    )
    .unwrap();
    fs::write(
        dir.join("pages").join("01-overview.md"),
        "# 总览\n\n这是内容。\n",
    )
    .unwrap();
}

#[test]
fn wiki_pages_list_and_read_page() {
    let data_root = temp_dir("wiki-pages");
    let project = temp_dir("wiki-pages-project");
    let project_path = project.to_string_lossy().into_owned();
    seed_wiki(&data_root, &project_path);

    let list = list_wiki_pages_impl(
        ProjectDirectoryInput {
            project_directory: project_path.clone(),
        },
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(list.pages.len(), 1);
    assert_eq!(list.pages[0]["id"], json!("overview"));
    assert!(!list.stale);

    let page = read_wiki_page_impl(
        ReadWikiPageInput {
            project_directory: project_path.clone(),
            page_id: "overview".into(),
        },
        0,
        WIKI_PAGE_MAX_BYTES,
        Some(&data_root),
    )
    .unwrap();
    assert!(page["content"].as_str().unwrap().contains("这是内容"));
    assert!(!page["truncated"].as_bool().unwrap());

    let missing = read_wiki_page_impl(
        ReadWikiPageInput {
            project_directory: project_path,
            page_id: "nope".into(),
        },
        0,
        WIKI_PAGE_MAX_BYTES,
        Some(&data_root),
    )
    .unwrap_err();
    assert_eq!(missing.code, "wiki_page_not_found");

    let _ = fs::remove_dir_all(data_root);
    let _ = fs::remove_dir_all(project);
}

#[test]
fn read_project_file_windows_lines_and_bounds() {
    let project = temp_dir("read-file");
    fs::write(project.join("a.txt"), "l1\nl2\nl3\nl4\nl5\n").unwrap();
    let root = project.to_string_lossy().into_owned();

    let page = read_project_file_impl(ReadProjectFileInput {
        project_directory: root.clone(),
        path: "a.txt".into(),
        offset_line: Some(2),
        max_lines: Some(2),
    })
    .unwrap();
    assert_eq!(page.start_line, 2);
    assert_eq!(page.end_line, 3);
    assert!(page.has_more);
    assert_eq!(page.content, "2: l2\n3: l3");

    let tail = read_project_file_impl(ReadProjectFileInput {
        project_directory: root.clone(),
        path: "a.txt".into(),
        offset_line: Some(4),
        max_lines: None,
    })
    .unwrap();
    assert!(!tail.has_more);
    assert_eq!(tail.end_line, 5);

    let out_of_range = read_project_file_impl(ReadProjectFileInput {
        project_directory: root.clone(),
        path: "a.txt".into(),
        offset_line: Some(99),
        max_lines: None,
    })
    .unwrap_err();
    assert_eq!(out_of_range.code, "offset_out_of_range");

    fs::write(project.join("bin.dat"), [0u8, 1, 2]).unwrap();
    let binary = read_project_file_impl(ReadProjectFileInput {
        project_directory: root.clone(),
        path: "bin.dat".into(),
        offset_line: None,
        max_lines: None,
    })
    .unwrap_err();
    assert_eq!(binary.code, "binary_file");

    let escape = read_project_file_impl(ReadProjectFileInput {
        project_directory: root,
        path: "../outside.txt".into(),
        offset_line: None,
        max_lines: None,
    })
    .unwrap_err();
    assert!(!escape.code.is_empty());

    let _ = fs::remove_dir_all(project);
}

fn seed_db(data_root: &Path) {
    let db = Db::open(&data_root.join(PROJECTS_DB_FILE)).unwrap();
    let conn = db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO projects (path, name, created_at, updated_at) VALUES (?1, ?2, 0, 0)",
        params![clean_str("D:/projects/demo"), "demo"],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO custom_commands (project_id, name, command) VALUES (1, 'dev', 'pnpm dev')",
        [],
    )
    .unwrap();
}

#[test]
fn project_scoped_tools_resolve_registered_projects() {
    let data_root = temp_dir("mcp-db");
    seed_db(&data_root);

    let commands = list_custom_commands_impl(
        ProjectDirectoryInput {
            project_directory: "D:/projects/demo".into(),
        },
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(commands["commands"][0]["name"], json!("dev"));

    let unknown = list_custom_commands_impl(
        ProjectDirectoryInput {
            project_directory: "D:/projects/ghost".into(),
        },
        Some(&data_root),
    )
    .unwrap_err();
    assert_eq!(unknown.code, "project_not_found");

    let reports = list_reports_impl(
        ListReportsInput {
            project_directory: None,
            limit: None,
        },
        Some(&data_root),
    )
    .unwrap();
    assert!(reports["reports"].as_array().unwrap().is_empty());

    let _ = fs::remove_dir_all(data_root);
}

#[tokio::test]
async fn generate_report_validates_before_touching_disk() {
    let bad_period = generate_report_impl(
        GenerateReportInput {
            project_directories: vec!["D:/projects/demo".into()],
            period_type: "monthly".into(),
            date_from: None,
            date_to: None,
            author_mode: None,
            authors: Vec::new(),
            split_by_author: false,
            language: None,
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(bad_period.code, "invalid_period_type");

    let no_projects = generate_report_impl(
        GenerateReportInput {
            project_directories: Vec::new(),
            period_type: "daily".into(),
            date_from: None,
            date_to: None,
            author_mode: None,
            authors: Vec::new(),
            split_by_author: false,
            language: None,
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(no_projects.code, "project_directories_required");

    let bad_author = generate_report_impl(
        GenerateReportInput {
            project_directories: vec!["D:/projects/demo".into()],
            period_type: "daily".into(),
            date_from: None,
            date_to: None,
            author_mode: Some("everyone".into()),
            authors: Vec::new(),
            split_by_author: false,
            language: None,
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(bad_author.code, "invalid_author_mode");

    let bad_language = generate_report_impl(
        GenerateReportInput {
            project_directories: vec!["D:/projects/demo".into()],
            period_type: "daily".into(),
            date_from: None,
            date_to: None,
            author_mode: None,
            authors: Vec::new(),
            split_by_author: false,
            language: Some("fr-FR".into()),
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(bad_language.code, "invalid_language");

    // custom 模式没给作者 → 同一个错误码,不允许静默降级成「所有人」
    let custom_without_authors = generate_report_impl(
        GenerateReportInput {
            project_directories: vec!["D:/projects/demo".into()],
            period_type: "daily".into(),
            date_from: None,
            date_to: None,
            author_mode: Some("custom".into()),
            authors: Vec::new(),
            split_by_author: true,
            language: None,
        },
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(custom_without_authors.code, "invalid_author_mode");
}

#[tokio::test]
async fn generate_report_accepts_custom_authors() {
    // 合法作者格式通过作者校验(不被 invalid_author_mode 拦下);
    // 用独立 data_root 避免依赖调用方的真实库状态
    let data_root = temp_dir("custom-authors");
    let err = generate_report_impl(
        GenerateReportInput {
            project_directories: vec!["D:/projects/demo".into()],
            period_type: "daily".into(),
            date_from: None,
            date_to: None,
            author_mode: Some("custom".into()),
            authors: vec!["Alice <alice@example.com>".into(), "bob@example.com".into()],
            split_by_author: true,
            language: None,
        },
        Some(&data_root),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "project_not_found");
    let _ = std::fs::remove_dir_all(data_root);
}

#[test]
fn text_truncation_keeps_utf8_boundary() {
    let (text, truncated) = truncate_text("hello", 10);
    assert!(!truncated);
    assert_eq!(text, "hello");
    let (text, truncated) = truncate_text("你好世界", 7);
    assert!(truncated);
    assert_eq!(text, "你好");
}

#[test]
fn cli_parse_failures_are_json() {
    let cases = [
        vec!["repomeow", "project", "add"],
        vec!["repomeow", "tag", "create"],
        vec![
            "repomeow",
            "project",
            "read-file",
            "-p",
            "D:/repo",
            "--path",
            "a.txt",
            "--max-lines",
            "invalid",
        ],
    ];
    for args in cases {
        let error = Cli::try_parse_from(args).unwrap_err();
        let expected_detail = error.to_string();
        let (exit_code, output) = format_parse_error(error);
        assert_eq!(exit_code, 2);
        let value: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(value["code"], "invalid_arguments");
        assert_eq!(value["message"], "CLI 参数无效");
        assert_eq!(value["detail"], expected_detail);
    }
}

#[test]
fn cli_help_and_version_remain_successful_text() {
    for args in [
        vec!["repomeow", "--help"],
        vec!["repomeow", "wiki", "--help"],
        vec!["repomeow", "--version"],
    ] {
        let error = Cli::try_parse_from(args).unwrap_err();
        let expected = error.to_string();
        let (exit_code, output) = format_parse_error(error);
        assert_eq!(exit_code, 0);
        assert_eq!(output, expected);
        assert!(!output.is_empty());
        assert!(serde_json::from_str::<serde_json::Value>(&output).is_err());
    }
}

// ── 新分组解析测试 ─────────────────────────────────────────────────────

#[test]
fn cli_parses_project_management_commands() {
    let cli = Cli::try_parse_from([
        "repomeow", "project", "add", "-p", "D:/repo", "--name", "demo",
    ])
    .unwrap();
    let Commands::Project(ProjectCommands::Add {
        project_directory,
        name,
        ..
    }) = cli.command
    else {
        panic!("expected project add");
    };
    assert_eq!(project_directory, absolute_project_path("D:/repo").unwrap());
    assert_eq!(name.as_deref(), Some("demo"));

    let cli = Cli::try_parse_from([
        "repomeow",
        "project",
        "set-auto-pull",
        "-p",
        "D:/repo",
        "--enabled",
        "true",
    ])
    .unwrap();
    let Commands::Project(ProjectCommands::SetAutoPull { enabled, .. }) = cli.command else {
        panic!("expected project set-auto-pull");
    };
    assert!(enabled);
}

#[test]
fn cli_parses_tag_script_pin_hidden_commands() {
    let cli = Cli::try_parse_from(["repomeow", "tag", "create", "--name", "后端"]).unwrap();
    assert!(matches!(
        cli.command,
        Commands::Tag(TagCommands::Create { .. })
    ));

    let cli = Cli::try_parse_from([
        "repomeow",
        "tag",
        "set-project",
        "-p",
        "D:/repo",
        "--tag-ids",
        "1,2",
    ])
    .unwrap();
    let Commands::Tag(TagCommands::SetProject { tag_ids, .. }) = cli.command else {
        panic!("expected tag set-project");
    };
    assert_eq!(tag_ids, vec![1, 2]);

    let cli = Cli::try_parse_from([
        "repomeow",
        "script",
        "create",
        "-p",
        "D:/repo",
        "--name",
        "dev",
        "--command",
        "pnpm dev",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Script(ScriptCommands::Create { .. })
    ));

    let cli = Cli::try_parse_from([
        "repomeow",
        "pin",
        "set",
        "-p",
        "D:/repo",
        "--kind",
        "customCommand",
        "--target-key",
        "1",
        "--pinned",
        "true",
    ])
    .unwrap();
    let Commands::Pin(PinCommands::Set { pinned, .. }) = cli.command else {
        panic!("expected pin set");
    };
    assert!(pinned);

    let cli = Cli::try_parse_from([
        "repomeow",
        "hidden",
        "set",
        "-p",
        "D:/repo",
        "--kind",
        "packageScript",
        "--target-key",
        "build",
        "--hidden",
        "false",
    ])
    .unwrap();
    let Commands::Hidden(HiddenCommands::Set { hidden, .. }) = cli.command else {
        panic!("expected hidden set");
    };
    assert!(!hidden);
}

#[test]
fn cli_parses_ai_account_file_commands() {
    let cli = Cli::try_parse_from([
        "repomeow",
        "ai",
        "usage-log",
        "--offset",
        "0",
        "--limit",
        "20",
        "--task-type",
        "report",
    ])
    .unwrap();
    let Commands::Ai(AiCommands::UsageLog { limit, .. }) = cli.command else {
        panic!("expected ai usage-log");
    };
    assert_eq!(limit, Some(20));

    let cli = Cli::try_parse_from([
        "repomeow",
        "account",
        "add",
        "--provider",
        "github",
        "--label",
        "work",
        "--token",
        "tok",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::Account(AccountCommands::Add { .. })
    ));

    let cli = Cli::try_parse_from([
        "repomeow",
        "file",
        "save",
        "-p",
        "D:/repo",
        "--path",
        "docs/a.md",
        "--content",
        "hi",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Commands::File(FileCommands::Save { .. })
    ));
}

// ── 新分组实现测试(临时数据目录)──────────────────────────────────────

/// 项目登记管理全生命周期:add → list/get → 开关 → archive/unarchive → delete。
#[test]
fn project_management_lifecycle() {
    let data_root = temp_dir("project-mgmt");
    let project = temp_dir("project-mgmt-repo");
    let dir = project.to_string_lossy().into_owned();

    let added = add_project_impl(&dir, None, None, Some(&data_root)).unwrap();
    let id = added["id"].as_i64().unwrap();
    assert!(id > 0);
    // 缺省名称取目录 basename
    assert_eq!(
        added["name"],
        json!(project.file_name().unwrap().to_string_lossy())
    );

    let listed = list_projects_impl(false, Some(&data_root)).unwrap();
    assert_eq!(listed["projects"].as_array().unwrap().len(), 1);

    let got = get_project_impl(
        ProjectDirectoryInput {
            project_directory: dir.clone(),
        },
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(got["id"], json!(id));

    let renamed =
        update_project_impl(&dir, Some("new-name".into()), None, Some(&data_root)).unwrap();
    assert_eq!(renamed["name"], json!("new-name"));

    let flag = set_project_flag_impl(&dir, "autoPull", true, Some(&data_root)).unwrap();
    assert_eq!(flag["enabled"], json!(true));

    // 归档后不再出现在未归档列表;get 仍可查到(含已归档)
    set_project_archived_impl(&dir, true, Some(&data_root)).unwrap();
    assert!(
        list_projects_impl(false, Some(&data_root)).unwrap()["projects"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        list_projects_impl(true, Some(&data_root)).unwrap()["projects"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    set_project_archived_impl(&dir, false, Some(&data_root)).unwrap();
    delete_project_impl(&dir, Some(&data_root)).unwrap();
    let missing = get_project_impl(
        ProjectDirectoryInput {
            project_directory: dir,
        },
        Some(&data_root),
    )
    .unwrap_err();
    assert_eq!(missing.code, "project_not_found");

    let _ = fs::remove_dir_all(data_root);
    let _ = fs::remove_dir_all(project);
}

/// 标签 + 项目绑定 + 自定义命令生命周期。
#[test]
fn tag_and_script_lifecycle() {
    let data_root = temp_dir("tag-script");
    let project = temp_dir("tag-script-repo");
    let dir = project.to_string_lossy().into_owned();
    add_project_impl(&dir, None, None, Some(&data_root)).unwrap();

    let tag = create_tag_impl("后端", Some("#ff0000"), Some(&data_root)).unwrap();
    let tag_id = tag["id"].as_i64().unwrap();
    assert_eq!(tag["name"], json!("后端"));

    let bound = set_project_tags_impl(&dir, vec![tag_id], Some(&data_root)).unwrap();
    assert_eq!(bound["tagIds"], json!([tag_id]));
    let got = get_project_impl(
        ProjectDirectoryInput {
            project_directory: dir.clone(),
        },
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(got["tags"][0]["name"], json!("后端"));

    let cmd = create_command_impl(&dir, "dev", "pnpm dev", None, None, Some(&data_root)).unwrap();
    let cmd_id = cmd["id"].as_i64().unwrap();
    let updated = update_command_impl(
        cmd_id,
        "dev2",
        "pnpm dev2",
        Some("开发"),
        None,
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(updated["name"], json!("dev2"));

    // pin 标记该命令,删除命令后 pin 同步移除
    set_pin_impl(
        &dir,
        "customCommand",
        &cmd_id.to_string(),
        true,
        Some("dev2"),
        Some("pnpm dev2"),
        None,
        Some(&data_root),
    )
    .unwrap();
    let pins = list_pins_impl(Some(&dir), Some(&data_root)).unwrap();
    assert_eq!(pins["pins"].as_array().unwrap().len(), 1);

    delete_command_impl(cmd_id, Some(&data_root)).unwrap();
    let pins = list_pins_impl(Some(&dir), Some(&data_root)).unwrap();
    assert!(pins["pins"].as_array().unwrap().is_empty());

    let hidden = set_hidden_impl(&dir, "packageScript", "build", true, Some(&data_root)).unwrap();
    assert_eq!(hidden["hidden"], json!(true));
    let listed = list_hidden_impl(&dir, Some(&data_root)).unwrap();
    assert_eq!(listed["hidden"].as_array().unwrap().len(), 1);

    delete_tag_impl(tag_id, Some(&data_root)).unwrap();
    assert!(list_tags_impl(Some(&data_root)).unwrap()["tags"]
        .as_array()
        .unwrap()
        .is_empty());

    let _ = fs::remove_dir_all(data_root);
    let _ = fs::remove_dir_all(project);
}

/// Wiki 配置读写与删除(临时数据目录,不动真实 wiki)。
#[test]
fn wiki_config_and_delete_lifecycle() {
    let data_root = temp_dir("wiki-mgmt");
    let project_path = "D:/projects/wiki-demo".to_string();

    let got = wiki_config_get_impl(&project_path, Some(&data_root)).unwrap();
    assert_eq!(got["exists"], json!(false));
    fs::write(
        data_root.join("ai-config.json"),
        r#"{"version":1,"providers":{"aether":{"baseUrl":"https://example.com/v1","apiKey":"sk-test","models":[{"id":"step-3.7-flash"}]}}}"#,
    )
    .unwrap();

    let set = wiki_config_set_impl(
        &project_path,
        Some("aether/step-3.7-flash".into()),
        Some("high".into()),
        Some(4),
        false,
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(set["config"]["model"], json!("aether/step-3.7-flash"));
    assert_eq!(set["config"]["concurrency"], json!(4));

    let got = wiki_config_get_impl(&project_path, Some(&data_root)).unwrap();
    assert_eq!(got["exists"], json!(true));
    assert_eq!(got["config"]["thinking"], json!("high"));

    let deleted = delete_wiki_impl(&project_path, Some(&data_root)).unwrap();
    assert_eq!(deleted["deleted"], json!(true));

    let _ = fs::remove_dir_all(data_root);
}

/// 提示词读写往返(临时数据目录)。
#[test]
fn prompts_roundtrip_via_files() {
    let data_root = temp_dir("prompts");
    let prompt_file = temp_dir("prompt-src").join("commit.md");
    fs::write(&prompt_file, "自定义提交提示词").unwrap();

    let set = prompts_set_impl(
        Some(prompt_file.to_string_lossy().as_ref()),
        None,
        None,
        false,
        Some(&data_root),
    )
    .unwrap();
    assert_eq!(set["commit"], json!("自定义提交提示词"));

    let got = prompts_get_impl(Some(&data_root)).unwrap();
    assert_eq!(got["commit"], json!("自定义提交提示词"));
    assert_eq!(got["report"], json!(""));

    // --clear 恢复未指定项默认(清空 commit)
    let cleared = prompts_set_impl(None, None, None, true, Some(&data_root)).unwrap();
    assert_eq!(cleared["commit"], json!(""));

    let default = prompts_default_impl().unwrap();
    assert!(default["commit"].as_str().unwrap().len() > 10);

    let _ = fs::remove_dir_all(data_root);
}

/// 系统调度读写(临时数据目录)。
#[test]
fn system_schedule_roundtrip() {
    let data_root = temp_dir("syssched");
    seed_db(&data_root);

    let saved = save_system_schedule_impl(false, 30, Some(&data_root)).unwrap();
    assert_eq!(saved["enabled"], json!(false));
    assert_eq!(saved["intervalMinutes"], json!(30));

    let listed = list_system_schedules_impl(Some(&data_root)).unwrap();
    assert_eq!(listed["schedules"][0]["enabled"], json!(false));

    let _ = fs::remove_dir_all(data_root);
}

/// 文件写入:拒绝越界路径与双内容源。
#[test]
fn save_file_rejects_traversal_and_dual_source() {
    let project = temp_dir("file-save");

    let traversal = save_file_impl(&project.to_string_lossy(), "../escape.txt", Some("x"), None);
    assert!(traversal.is_err());
    assert_eq!(traversal.unwrap_err().code, "invalid_file_path");

    let windows_absolute = save_file_impl(
        &project.to_string_lossy(),
        "C:/repomeow-cli-escape.txt",
        Some("x"),
        None,
    );
    assert_eq!(windows_absolute.unwrap_err().code, "invalid_file_path");

    let dual = save_file_impl(
        &project.to_string_lossy(),
        "a.txt",
        Some("x"),
        Some("other.txt"),
    );
    assert!(dual.is_err());

    let ok = save_file_impl(&project.to_string_lossy(), "a.txt", Some("内容"), None).unwrap();
    assert_eq!(ok["saved"], json!(true));
    assert_eq!(fs::read_to_string(project.join("a.txt")).unwrap(), "内容");

    let _ = fs::remove_dir_all(project);
}

#[test]
#[cfg(any(unix, windows))]
fn save_file_rejects_link_escape_and_symlink_targets() {
    let project = temp_dir("file-save-links");
    let outside = temp_dir("file-save-outside");
    #[cfg(unix)]
    use std::os::unix::fs::{symlink as symlink_file, symlink as symlink_dir};
    #[cfg(windows)]
    use std::os::windows::fs::{symlink_dir, symlink_file};

    // Windows 未启用开发者模式时,创建符号链接可能需要管理员权限。
    if let Err(error) = symlink_dir(&outside, project.join("outside-link")) {
        #[cfg(windows)]
        if error.raw_os_error() == Some(1314) {
            eprintln!("跳过符号链接测试:系统未授予创建符号链接权限");
            let _ = fs::remove_dir_all(project);
            let _ = fs::remove_dir_all(outside);
            return;
        }
        panic!("创建目录符号链接失败: {error}");
    }
    let escaped = save_file_impl(
        &project.to_string_lossy(),
        "outside-link/escaped.txt",
        Some("x"),
        None,
    );
    assert_eq!(escaped.unwrap_err().code, "invalid_file_path");
    assert!(!outside.join("escaped.txt").exists());

    let outside_file = outside.join("outside.txt");
    fs::write(&outside_file, "keep").unwrap();
    symlink_file(&outside_file, project.join("file-link")).unwrap();
    let linked_target = save_file_impl(
        &project.to_string_lossy(),
        "file-link",
        Some("overwrite"),
        None,
    );
    assert_eq!(linked_target.unwrap_err().code, "invalid_file_path");
    assert_eq!(fs::read_to_string(outside_file).unwrap(), "keep");

    let _ = fs::remove_dir_all(project);
    let _ = fs::remove_dir_all(outside);
}

#[test]
fn cli_project_identity_is_absolute_and_rejects_blank() {
    assert_eq!(clean_str("   "), "");
    assert!(Cli::try_parse_from(["repomeow", "project", "add", "-p", "   "]).is_err());
    let cli = Cli::try_parse_from(["repomeow", "project", "add", "-p", "."]).unwrap();
    let Commands::Project(ProjectCommands::Add {
        project_directory, ..
    }) = cli.command
    else {
        panic!()
    };
    assert_eq!(Path::new(&project_directory), env::current_dir().unwrap());
    assert_eq!(
        project_directory,
        absolute_project_path(&project_directory).unwrap()
    );
}

#[test]
fn cli_workspaces_and_visits_use_shared_database() {
    let root = temp_dir("workbench");
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let project_directory = project.to_string_lossy().to_string();
    add_project_impl(&project_directory, None, None, Some(&root)).unwrap();

    let saved = save_workspace_impl(
        None,
        "核心",
        std::slice::from_ref(&project_directory),
        Some(&root),
    )
    .unwrap();
    let id = saved["id"].as_str().unwrap().to_string();
    assert_eq!(saved["ids"], json!([1]));
    let listed = list_workspaces_impl(Some(&root)).unwrap();
    assert_eq!(listed["workspaces"][0]["name"], json!("核心"));

    {
        let db = open_db(&root).unwrap();
        let conn = db.0.lock().unwrap();
        crate::commands::workbench::record_visit(&conn, 1).unwrap();
    }
    let visits = list_project_visits_impl(Some(&root)).unwrap();
    assert_eq!(visits["visits"]["1"]["count"], json!(1));
    assert!(visits["visits"]["1"]["at"].as_i64().unwrap() > 0);

    let reparsed = Cli::try_parse_from([
        "repomeow",
        "workspace",
        "set",
        "--id",
        &id,
        "--name",
        "核心",
        "-p",
        &project_directory,
        "-p",
        &project_directory,
    ]);
    assert!(reparsed.is_ok());
    delete_workspace_impl(&id, Some(&root)).unwrap();
    assert_eq!(
        list_workspaces_impl(Some(&root)).unwrap()["workspaces"],
        json!([])
    );
    let _ = fs::remove_dir_all(root);
}
