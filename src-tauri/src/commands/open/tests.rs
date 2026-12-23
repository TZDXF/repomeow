use super::editor::*;
use super::shell::*;
use super::terminal::*;
use super::*;
use crate::db;
use rusqlite::Connection;
use std::collections::HashMap;

#[cfg(windows)]
fn cmd_tools() -> ShellTools<'static> {
    ShellTools {
        bash: None,
        ps: "powershell",
    }
}

#[test]
fn settings_roundtrip() {
    let conn = Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    assert_eq!(db::get_setting(&conn, "k").unwrap(), None);
    db::set_setting(&conn, "k", "v1").unwrap();
    db::set_setting(&conn, "k", "v2").unwrap();
    assert_eq!(db::get_setting(&conn, "k").unwrap().as_deref(), Some("v2"));
}

#[test]
fn editor_kind_deserialize() {
    // 枚举序列化 id 必须与登记表中的前端 id 一致
    for (kind, id, _) in EDITOR_CLI_TABLE.iter().chain(DEEP_LINK_EDITOR_TABLE.iter()) {
        let json = format!("\"{id}\"");
        let parsed: EditorKind = serde_json::from_str(&json).unwrap();
        assert_eq!(&parsed, kind);
    }
    let kind: EditorKind = serde_json::from_str("\"explorer\"").unwrap();
    assert!(matches!(kind, EditorKind::Explorer));
    let kind: EditorKind = serde_json::from_str("\"claude\"").unwrap();
    assert!(matches!(kind, EditorKind::Claude));
    let kind: EditorKind = serde_json::from_str("\"terminal\"").unwrap();
    assert!(matches!(kind, EditorKind::Terminal));
    assert!(serde_json::from_str::<EditorKind>("\"word\"").is_err());
}

#[test]
fn deep_link_editor_urls_are_percent_encoded() {
    // clean_str 在 Windows 下把分隔符归一为 `\`,非 Windows 保留 `/`
    let expected_chatgpt = if cfg!(windows) {
        "codex://threads/new?path=%5CUsers%5Cme%5Cmy%20repo"
    } else {
        "codex://threads/new?path=%2FUsers%2Fme%2Fmy%20repo"
    };
    assert_eq!(
        deep_link_url(EditorKind::Chatgpt, "/Users/me/my repo").as_deref(),
        Some(expected_chatgpt)
    );
    assert_eq!(
        deep_link_url(EditorKind::Zcode, r#"C:\work\项目 & 测试"#).as_deref(),
        Some(
            "zcode://workspace/open?path=C%3A%5Cwork%5C%E9%A1%B9%E7%9B%AE%20%26%20%E6%B5%8B%E8%AF%95"
        )
    );
    assert_eq!(deep_link_url(EditorKind::Vscode, "/tmp"), None);
    assert_eq!(deep_link_editor_scheme(EditorKind::Chatgpt), Some("codex"));
    assert_eq!(deep_link_editor_scheme(EditorKind::Zcode), Some("zcode"));
    // 深链类应用不走 PATH CLI 表,避免 cli_command 被误当编辑器 CLI 拼接行号参数
    assert_eq!(cli_command(EditorKind::Chatgpt), None);
    assert_eq!(cli_command(EditorKind::Zcode), None);
}

#[test]
fn exe_path_from_command_line_parses_variants() {
    assert_eq!(
        exe_path_from_command_line(r#""C:\Program Files\ZCode\ZCode.exe" --open-workspace "%1""#),
        Some(std::path::PathBuf::from(
            r"C:\Program Files\ZCode\ZCode.exe"
        ))
    );
    assert_eq!(
        exe_path_from_command_line(r#"C:\Tools\ChatGPT.EXE "%1""#),
        Some(std::path::PathBuf::from(r"C:\Tools\ChatGPT.EXE"))
    );
    assert_eq!(exe_path_from_command_line("no-exe-here"), None);
}

#[test]
fn cli_command_lookup() {
    assert_eq!(cli_command(EditorKind::Vscode), Some("code"));
    assert_eq!(cli_command(EditorKind::Sublime), Some("subl"));
    assert_eq!(cli_command(EditorKind::Rustrover), Some("rustrover"));
    assert_eq!(cli_command(EditorKind::Xcode), Some("xed"));
    assert_eq!(cli_command(EditorKind::Kiro), Some("kiro"));
    assert_eq!(cli_command(EditorKind::Devin), Some("devin-desktop"));
    assert_eq!(cli_command(EditorKind::Claude), None);
    assert_eq!(cli_command(EditorKind::Explorer), None);
    assert_eq!(cli_command(EditorKind::Terminal), None);
}

#[test]
fn editor_open_args_line_syntax_per_kind() {
    // VSCode 系:-g file:line
    assert_eq!(
        editor_open_args(EditorKind::Vscode, r"D:\p\f.ts", Some(12)),
        vec!["-g".to_string(), r"D:\p\f.ts:12".to_string()]
    );
    assert_eq!(
        editor_open_args(EditorKind::Kiro, "/p/f.ts", Some(3)),
        vec!["-g".to_string(), "/p/f.ts:3".to_string()]
    );
    assert_eq!(
        editor_open_args(EditorKind::Devin, "/p/f.ts", Some(3)),
        vec!["-g".to_string(), "/p/f.ts:3".to_string()]
    );
    assert_eq!(
        editor_open_args(EditorKind::Cursor, "/p/f.ts", Some(3)),
        vec!["-g".to_string(), "/p/f.ts:3".to_string()]
    );
    // Zed / Sublime:file:line
    assert_eq!(
        editor_open_args(EditorKind::Zed, "/p/f.ts", Some(3)),
        vec!["/p/f.ts:3".to_string()]
    );
    // JetBrains 系:--line n file
    assert_eq!(
        editor_open_args(EditorKind::Idea, "/p/f.ts", Some(3)),
        vec!["--line".to_string(), "3".to_string(), "/p/f.ts".to_string()]
    );
    assert_eq!(
        editor_open_args(EditorKind::Xcode, "/p/f.swift", Some(3)),
        vec![
            "--line".to_string(),
            "3".to_string(),
            "/p/f.swift".to_string()
        ]
    );
    // 无行号 / 行号 0:仅传路径
    assert_eq!(
        editor_open_args(EditorKind::Vscode, "/p/f.ts", None),
        vec!["/p/f.ts".to_string()]
    );
    assert_eq!(
        editor_open_args(EditorKind::Vscode, "/p/f.ts", Some(0)),
        vec!["/p/f.ts".to_string()]
    );
}

#[test]
fn custom_open_command_substitutes_placeholders() {
    let command = render_custom_open_command("my-editor --goto {path}:{line}", Some(42));
    if cfg!(windows) {
        assert_eq!(command, "my-editor --goto \"%REPOMEOW_OPEN_PATH%\":42");
    } else {
        assert_eq!(command, "my-editor --goto \"$REPOMEOW_OPEN_PATH\":42");
    }
}

#[test]
fn custom_open_command_appends_missing_path_and_blanks_missing_line() {
    let command = render_custom_open_command("my-editor --line={line}", None);
    if cfg!(windows) {
        assert_eq!(command, "my-editor --line= \"%REPOMEOW_OPEN_PATH%\"");
    } else {
        assert_eq!(command, "my-editor --line= \"$REPOMEOW_OPEN_PATH\"");
    }
}

#[cfg(windows)]
#[test]
fn bare_code_command_keeps_appended_path_in_raw_cmdline() {
    let rendered = render_custom_open_command("code", None);
    assert_eq!(rendered, "code \"%REPOMEOW_OPEN_PATH%\"");
    assert_eq!(
        custom_open_cmdline(&rendered),
        "/C code \"%REPOMEOW_OPEN_PATH%\""
    );
}

#[test]
fn command_on_path_does_not_panic() {
    let _available = command_on_path("definitely-not-a-real-editor-cli");
}

/// 回归测试:终端必须通过 隐藏外层 cmd + start 启动。
/// 直接 CREATE_NEW_CONSOLE 起 cmd 时,Rust 会把父进程的标准句柄透传给子进程,
/// 命令输出写到父进程的 dev 终端/管道,新窗口里什么都看不到;
/// start 拉起的进程才会拿到全新控制台的输入/输出句柄。
/// 同时 `&&` 必须位于 cmd /K 的引号串内,避免在外层被顶层切分。
#[cfg(windows)]
#[test]
fn start_cmdline_with_command() {
    let s = build_start_cmdline(
        r"D:\code\foo",
        "Project: my-app",
        Some("npm run dev"),
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert_eq!(
        s,
        r#"/C start "Project: my-app" cmd /K "cd /d "D:\code\foo" && npm run dev""#
    );
}

#[cfg(windows)]
#[test]
fn start_cmdline_without_command() {
    let s = build_start_cmdline(
        r"D:\code\foo bar",
        "Terminal",
        None,
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert_eq!(s, r#"/C start "Terminal" cmd /K "cd /d "D:\code\foo bar"""#);
}

#[cfg(windows)]
#[test]
fn start_cmdline_sanitizes_display_text_but_keeps_command() {
    // path / title 中的引号与 cmd 元字符必须剥掉,避免打乱引号配对
    let s = build_start_cmdline(
        r#"D:\weird"path"#,
        r#"a&b"c"#,
        Some("echo hi"),
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert_eq!(
        s,
        r#"/C start "abc" cmd /K "cd /d "D:\weirdpath" && echo hi""#
    );
    // 用户命令原样透传,允许 shell 操作符
    let s = build_start_cmdline(
        r"D:\p",
        "t",
        Some("cargo build && cargo run"),
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert!(s.ends_with("&& cargo build && cargo run\""));
}

#[cfg(windows)]
#[test]
fn wt_args_without_command() {
    let args = build_wt_args(
        r"D:\code\foo bar",
        "Terminal",
        None,
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert_eq!(args, ["--title", "Terminal", "-d", r"D:\code\foo bar"]);
}

#[cfg(windows)]
#[test]
fn wt_args_with_command_keeps_window() {
    // 带命令时必须套 cmd /k,保证跑完窗口保留
    let args = build_wt_args(
        r"D:\code\foo",
        "Project: my-app",
        Some("npm run dev"),
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert_eq!(
        args,
        [
            "--title",
            "Project: my-app",
            "-d",
            r"D:\code\foo",
            "cmd",
            "/k",
            "npm run dev"
        ]
    );
}

#[cfg(windows)]
#[test]
fn wt_args_sanitizes_display_text_but_keeps_command() {
    let args = build_wt_args(
        r#"D:\weird"path"#,
        r#"a&b"c"#,
        Some("cargo build && cargo run"),
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert_eq!(args[1], "abc");
    assert_eq!(args[3], r"D:\weirdpath");
    assert_eq!(args[6], "cargo build && cargo run");
}

#[cfg(windows)]
#[test]
fn wt_args_powershell_uses_encoded_command() {
    let args = build_wt_args(
        r"D:\code\foo",
        "t",
        Some("npm run dev"),
        ShellKind::PowerShell,
        cmd_tools(),
    );
    assert_eq!(args[4], "powershell");
    assert_eq!(args[5], "-NoExit");
    assert_eq!(args[6], "-EncodedCommand");
    assert_eq!(args[7], encode_powershell_command("npm run dev"));
    // 不带命令时仅开交互式 powershell
    let args = build_wt_args(r"D:\p", "t", None, ShellKind::PowerShell, cmd_tools());
    assert_eq!(args.len(), 5);
    assert_eq!(args[4], "powershell");
}

#[cfg(windows)]
#[test]
fn wt_args_gitbash_encodes_command_to_hide_semicolons_from_wt() {
    use base64::Engine as _;
    let bash = r"C:\Program Files\Git\bin\bash.exe";
    let tools = ShellTools {
        bash: Some(bash),
        ps: "powershell",
    };
    let args = build_wt_args(
        r"D:\code\foo",
        "t",
        Some("npm run dev"),
        ShellKind::GitBash,
        tools,
    );
    assert_eq!(args[4..8], [bash, "--login", "-i", "-c"]);
    // wt 可见的命令行中不允许出现 `;` 与内层双引号(wt 会把 `;` 当子命令
    // 分隔符拆成多个标签页,且其分词器不识别 `\"` 转义)
    let c_arg = &args[8];
    assert!(!c_arg.contains(';'));
    assert!(!c_arg.contains('"'));
    // 负载是 base64 编码的「用户命令 + 保活 exec bash」,由 bash 解码执行
    let b64 = c_arg
        .strip_prefix("source <(echo ")
        .and_then(|s| s.strip_suffix(" | base64 -d)"))
        .unwrap();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    assert_eq!(
        String::from_utf8(decoded).unwrap(),
        "npm run dev; exec bash"
    );
    // 不带命令时仅开交互式 bash,无需编码
    let args = build_wt_args(r"D:\p", "t", None, ShellKind::GitBash, tools);
    assert_eq!(args[4..], [bash, "--login", "-i"]);
}

#[cfg(windows)]
#[test]
fn start_cmdline_powershell_uses_start_d_and_encoded_command() {
    let s = build_start_cmdline(
        r"D:\code\foo",
        "t",
        Some("npm run dev"),
        ShellKind::PowerShell,
        cmd_tools(),
    );
    let expected = format!(
        r#"/C start "t" /D "D:\code\foo" powershell -NoExit -EncodedCommand {}"#,
        encode_powershell_command("npm run dev")
    );
    assert_eq!(s, expected);
    let s = build_start_cmdline(r"D:\p", "t", None, ShellKind::PowerShell, cmd_tools());
    assert_eq!(s, r#"/C start "t" /D "D:\p" powershell -NoExit"#);
}

#[cfg(windows)]
#[test]
fn start_cmdline_gitbash_wraps_command_in_quoted_c_payload() {
    let bash = r"C:\Program Files\Git\bin\bash.exe";
    let s = build_start_cmdline(
        r"D:\code\foo",
        "t",
        Some("npm run dev & echo done"),
        ShellKind::GitBash,
        ShellTools {
            bash: Some(bash),
            ps: "powershell",
        },
    );
    // -c 负载整体包双引号,外层 cmd 不会切分引号内的 & 元字符
    assert_eq!(
        s,
        format!(
            r#"/C start "t" /D "D:\code\foo" "C:\Program Files\Git\bin\bash.exe" --login -i -c "{}""#,
            encode_bash_command("npm run dev & echo done")
        )
    );
}

#[cfg(windows)]
#[test]
fn powershell_encoded_command_roundtrips_utf16le() {
    use base64::Engine as _;
    let encoded = encode_powershell_command("echo 'hi' && echo done");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap();
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let script = String::from_utf16(&units).unwrap();
    // 开头回显原命令(单引号翻倍转义),分号后是原命令
    assert_eq!(
        script,
        "Write-Host 'echo ''hi'' && echo done'; echo 'hi' && echo done"
    );
}

#[test]
fn terminal_capabilities_serialize_with_frontend_contract() {
    let capabilities = build_terminal_capabilities(true, false, true, false, true);
    assert_eq!(
        serde_json::to_value(capabilities).unwrap(),
        serde_json::json!({
            "isWindows": true,
            "windowsTerminal": false,
            "shells": {
                "cmd": true,
                "powershell": false,
                "gitbash": true,
            },
        })
    );
}

#[test]
fn non_windows_terminal_capabilities_are_all_false() {
    // 即使探测输入为 true，平台不支持时也不向前端暴露任何 Windows 能力。
    let capabilities = build_terminal_capabilities(false, true, true, true, true);
    assert_eq!(
        serde_json::to_value(capabilities).unwrap(),
        serde_json::json!({
            "isWindows": false,
            "windowsTerminal": false,
            "shells": {
                "cmd": false,
                "powershell": false,
                "gitbash": false,
            },
        })
    );
}

#[test]
fn unavailable_requested_shell_falls_back_to_cmd() {
    assert_eq!(
        fallback_to_cmd_if_unavailable(ShellKind::PowerShell, false),
        ShellKind::Cmd
    );
    assert_eq!(
        fallback_to_cmd_if_unavailable(ShellKind::GitBash, false),
        ShellKind::Cmd
    );
    assert_eq!(
        fallback_to_cmd_if_unavailable(ShellKind::PowerShell, true),
        ShellKind::PowerShell
    );
    assert_eq!(
        fallback_to_cmd_if_unavailable(ShellKind::GitBash, true),
        ShellKind::GitBash
    );
    // Cmd 没有其他可回退的解释器，即使探测异常也保持 Cmd。
    assert_eq!(
        fallback_to_cmd_if_unavailable(ShellKind::Cmd, false),
        ShellKind::Cmd
    );
}

#[test]
fn generic_winget_wt_link_is_not_treated_as_windows_terminal() {
    assert!(is_winget_link(
        r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links\wt.exe"
    ));
    assert!(!is_winget_link(
        r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\wt.exe"
    ));
    assert!(!is_winget_link(r"C:\tools\scoop\shims\wt.exe"));
}

#[cfg(windows)]
#[test]
fn powershell_selection_prefers_pwsh_and_requires_an_available_binary() {
    assert_eq!(select_powershell(true, true), Some("pwsh"));
    assert_eq!(select_powershell(true, false), Some("pwsh"));
    assert_eq!(select_powershell(false, true), Some("powershell"));
    assert_eq!(select_powershell(false, false), None);
}

#[test]
fn shell_kind_from_setting_falls_back_to_cmd() {
    assert_eq!(
        ShellKind::from_setting(Some("powershell".into())),
        ShellKind::PowerShell
    );
    assert_eq!(
        ShellKind::from_setting(Some("gitbash".into())),
        ShellKind::GitBash
    );
    assert_eq!(ShellKind::from_setting(Some("cmd".into())), ShellKind::Cmd);
    assert_eq!(ShellKind::from_setting(None), ShellKind::Cmd);
    assert_eq!(ShellKind::from_setting(Some("zsh".into())), ShellKind::Cmd);
}

#[cfg(windows)]
#[test]
fn shell_kind_separator_per_shell() {
    assert_eq!(ShellKind::Cmd.separator(), " & ");
    assert_eq!(ShellKind::PowerShell.separator(), "; ");
    assert_eq!(ShellKind::GitBash.separator(), "; ");
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn flatten_multiline_keeps_single_line_borrowed() {
    let c = flatten_multiline(Some("npm run dev"), " & ").unwrap();
    assert_eq!(c, "npm run dev");
    assert!(matches!(c, std::borrow::Cow::Borrowed(_)));
    assert!(flatten_multiline(None, " & ").is_none());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn flatten_multiline_joins_lines_sequentially() {
    // 逐行 trim、丢弃空行,用顺序分隔符连接(前一条失败不阻断后续)
    let c = flatten_multiline(Some("  cargo build\n\n  cargo run  "), " & ").unwrap();
    assert_eq!(c, "cargo build & cargo run");
    // \r\n 同样处理;sh 语义用 `; `
    let c = flatten_multiline(Some("echo a\r\necho b"), "; ").unwrap();
    assert_eq!(c, "echo a; echo b");
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn flatten_multiline_merges_backslash_continuations() {
    // bash 风格续行(docs 常见写法)合并成一条逻辑行
    let c = flatten_multiline(
        Some("docker run -d \\\n  --name app \\\n  -p 8080:8080 nginx"),
        " & ",
    )
    .unwrap();
    assert_eq!(c, "docker run -d --name app -p 8080:8080 nginx");
    // 多组续行 + 独立命令混合,逻辑行间仍用顺序分隔符
    let c = flatten_multiline(Some("echo a \\\n  b\necho c"), " & ").unwrap();
    assert_eq!(c, "echo a b & echo c");
    // 续行中间的空行被忽略;行尾悬空续行不会残留 `\`
    let c = flatten_multiline(Some("echo a \\\n\n  b \\\n"), "; ").unwrap();
    assert_eq!(c, "echo a b");
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn flatten_multiline_keeps_trailing_backslash_paths() {
    // 保守规则:`\` 前不是空白时视为路径行尾,不当续行合并
    let c = flatten_multiline(Some("set P=C:\\tools\\\necho hi"), " & ").unwrap();
    assert_eq!(c, "set P=C:\\tools\\ & echo hi");
    // `\` 紧贴参数(无空白)同样不合并
    let c = flatten_multiline(Some("curl https://a.com/x\\\n  -H ok"), "; ").unwrap();
    assert_eq!(c, "curl https://a.com/x\\; -H ok");
}

#[cfg(windows)]
#[test]
fn start_cmdline_flattens_multiline_command() {
    let s = build_start_cmdline(
        r"D:\p",
        "t",
        flatten_multiline(Some("echo a\necho b"), " & ").as_deref(),
        ShellKind::Cmd,
        cmd_tools(),
    );
    assert!(s.ends_with("&& echo a & echo b\""));
}

#[cfg(windows)]
#[test]
fn find_wt_does_not_panic() {
    let _wt = find_wt();
}

#[cfg(windows)]
#[test]
fn terminal_launchers_receive_configured_environment() {
    use std::ffi::OsStr;

    // 两种启动器都必须拿到更新后的环境，并通过 Command 传递，不能拼进 shell 命令。
    for program in ["wt.exe", "cmd"] {
        let command = configured_terminal_command(program, &|command| {
            command.env("PATH", r"C:\new uv\bin;C:\tools & sdk");
            command.env("UV_INSTALL_DIR", r"C:\new uv\bin");
        });
        assert_eq!(command.get_program(), OsStr::new(program));
        let env: std::collections::BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            env.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new(r"C:\new uv\bin;C:\tools & sdk")))
        );
        assert_eq!(
            env.get(OsStr::new("UV_INSTALL_DIR")),
            Some(&Some(OsStr::new(r"C:\new uv\bin")))
        );
        assert_eq!(command.get_args().count(), 0);
    }
}

#[test]
fn open_path_validation_blocks_executables_and_traversal() {
    use super::path::validate_open_path;
    use crate::time_util::now_ts_nanos;

    // 普通数据文件/目录放行,返回归一化路径
    let dir = std::env::temp_dir().join(format!("repomeow-open-path-{}", now_ts_nanos()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("readme.md");
    std::fs::write(&file, "hi").unwrap();
    assert_eq!(
        validate_open_path(&file.to_string_lossy()).unwrap(),
        clean_str_for_test(&file.to_string_lossy())
    );
    assert_eq!(
        validate_open_path(dir.to_str().unwrap()).unwrap(),
        clean_str_for_test(dir.to_str().unwrap())
    );

    // 可执行/脚本类扩展名拒绝(大小写不敏感)
    for name in [
        "a.exe", "a.EXE", "a.bat", "a.ps1", "a.js", "a.vbs", "a.lnk", "a.hta",
    ] {
        let p = dir.join(name).to_string_lossy().to_string();
        assert!(validate_open_path(&p).is_err(), "{name} 应被拒绝");
    }
    // 无扩展名与数据类扩展名放行
    assert!(validate_open_path(dir.join("Makefile").to_str().unwrap()).is_ok());
    assert!(validate_open_path(dir.join("a.tar.gz").to_str().unwrap()).is_ok());

    // `..` 穿越与设备路径拒绝
    assert!(validate_open_path("C:/repo/../secret.txt").is_err());
    assert!(validate_open_path("C:/repo/../../etc/passwd").is_err());
    assert!(validate_open_path(r"\\.\PhysicalDrive0").is_err());
    assert!(validate_open_path(r"\\?\C:\Windows\System32\cmd.exe").is_err());
    assert!(validate_open_path("").is_err());
}

/// 本组 macOS 相关用例的平台盲区(队长要求写清,免得下一个人以为是遗漏):
///
/// 这些用例是 `#[test]` 无 `cfg` 门控,而 `BLOCKED_MACOS_EXTENSIONS` 的门控是
/// `#[cfg(any(target_os = "macos", test))]` —— **`test` cfg 恒真**,所以在
/// Windows 的 `--lib --tests` 那一遍里 macOS 黑名单同样会被编进来,这些用例
/// 在 Windows 上跑也会「通过」。也就是说:**它们通过不等于「Windows lib 也拦了
/// 这些扩展名」**。
///
/// 平台无泄漏的证据不是这些用例,而是「把生产 `path.rs` 原文的
/// `target_os = "macos"` 替换成 `"linux"` 后实跑」(等价 Windows lib),
/// 实测 `x.scpt` / `x.terminal` / `something.app` 全部仍放行、
/// `setup.exe` / `build.jar` 仍拒绝。这条路用的是**生产文件原文**,
/// 不存在「手抄一份表抄错」的风险。
///
/// #6 固定回归:macOS 的 `.app` 是**目录**,旧的 `if !path.is_dir()` 豁免会让它
/// 绕过黑名单 —— 双击一个 `.app` 就是执行里面的可执行文件,与放行 `.exe` 等价。
/// 这条用例用真实目录(macOS 上 `.app` 本来就是目录)钉住「目录也查扩展名」。
#[test]
fn open_path_validation_blocks_macos_app_bundles() {
    use super::path::validate_open_path;
    use crate::time_util::now_ts_nanos;

    let root = std::env::temp_dir().join(format!("repomeow-open-bundle-{}", now_ts_nanos()));
    std::fs::create_dir_all(&root).unwrap();

    // 真实形态:目录 + 危险扩展名 → 必须拒绝
    for name in [
        "Installer.app",
        "Evil.APP",
        "Run.workflow",
        "Run.command",
        "x.pkg",
    ] {
        let bundle = root.join(name);
        std::fs::create_dir_all(&bundle).unwrap();
        let p = bundle.to_string_lossy().to_string();
        assert!(
            validate_open_path(&p).is_err(),
            "{name} 是目录形态的可执行程序包,必须拒绝;实际放行了"
        );
    }

    // 对照:同样含点的普通目录必须继续放行,不能因为堵绕过而误伤
    for name in ["docs.v2", "src.app.backup", "a.tar.gz.d", "node_modules"] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_string_lossy().to_string();
        assert!(
            validate_open_path(&p).is_ok(),
            "{name} 是普通目录,不该被拒绝"
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}

/// 文件形态的脚本 / 配置类风险目标:`.scpt` / `.applescript` / `.terminal` / `.pkg`。
///
/// 它们**不是 bundle**,所以从来没走 `is_dir()` 豁免分支 —— 没被拦住纯粹是因为
/// 不在黑名单里。但**威胁模型并不等价**(2026-12 非锁屏真机实测):
/// - **放行即执行**:`.terminal` 是 plist,Terminal.app 按 `CommandString`
///   执行 shell 命令(`RunCommandAsShell=false` 才执行);
/// - **有条件执行**:`.scpt` / `.applescript` 双击默认**只打开编辑器不执行**,
///   需用户在 Script Editor 开启「打开时运行」偏好;`.pkg` 需 Installer 人工确认。
///
/// 两类都仍然必须拦 —— 判据是「**可能执行就不放行**」,不是「已实测双击必执行」。
/// 这里钉住的是「一个都不能漏」,而不是「它们行为一样」。
#[test]
fn open_path_validation_blocks_script_and_terminal_settings_files() {
    use super::path::validate_open_path;
    use crate::time_util::now_ts_nanos;

    let root = std::env::temp_dir().join(format!("repomeow-open-script-{}", now_ts_nanos()));
    std::fs::create_dir_all(&root).unwrap();

    // 真实形态:普通文件 + 危险扩展名 → 必须拒绝(大小写不敏感)
    // 刻意混了两类:`.terminal` 放行即执行,`.scpt`/`.applescript`/`.pkg` 有条件执行。
    // 拦的理由是「可能执行就不放行」,与它们双击是否立即执行无关。
    for name in [
        "x.scpt", "x.SCPT", "x.Terminal", "x.terminal", "x.applescript", "x.pkg",
    ] {
        let file = root.join(name);
        std::fs::write(&file, "plist-or-script").unwrap();
        let p = file.to_string_lossy().to_string();
        assert!(
            validate_open_path(&p).is_err(),
            "{name} 属可能执行的脚本/配置类型,必须拒绝;实际放行了"
        );
    }

    // 边界:名字里含 `.app` 但**末段扩展名不是** → 放行(不能因为 substring 命中就拒)
    let boundary = root.join("weird.app.txt");
    std::fs::write(&boundary, "text").unwrap();
    assert!(
        validate_open_path(&boundary.to_string_lossy()).is_ok(),
        "weird.app.txt 的扩展名是 .txt,不该被拒"
    );

    // 边界:无扩展名与点开头的隐藏文件 → 放行
    let no_ext = root.join("Makefile");
    std::fs::write(&no_ext, "x").unwrap();
    assert!(validate_open_path(&no_ext.to_string_lossy()).is_ok());
    let hidden_file = root.join(".hidden");
    std::fs::write(&hidden_file, "x").unwrap();
    assert!(
        validate_open_path(&hidden_file.to_string_lossy()).is_ok(),
        ".hidden 的扩展名按 Path::extension 为 None,不该被拒"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// 边界:`.app`(只有点开头的隐藏目录)与 `x.app.`(尾随点)在 LaunchServices 里
/// 是**普通文件夹**(`mdls` 实测 `kMDItemContentType = "public.folder"`),不是
/// application bundle —— 所以判定放行是**正确行为**,不是漏洞。
///
/// `Path::extension()` 的真实语义(实测):`.app` → `None`(点开头不算扩展名);
/// `x.app.` → `Some("")`(空扩展名,不在任何黑名单)。两者都不可能命中,
/// 因此天然放行。
///
/// 钉住这条的理由是可维护性:任何人看到「`.app` 被放行」都会怀疑是漏洞,
/// 而正确答案是放行才对(拦了反而会误拒正常的隐藏目录)。
#[test]
fn dotted_app_name_and_trailing_dot_are_not_bundles() {
    use super::path::is_blocked_open_target;
    use std::path::Path;

    for path in ["/a/.app", "/a/x.app."] {
        assert!(
            !is_blocked_open_target(Path::new(path)),
            "{path} 在 macOS 上是 public.folder(非 bundle),必须放行"
        );
    }
    // 对照:真正的 bundle 与尾随点无关的正常形态仍要拒绝 / 仍要放行
    assert!(is_blocked_open_target(Path::new("/a/x.app")));
    assert!(!is_blocked_open_target(Path::new("/a/charts.app/2024")));
    assert!(!is_blocked_open_target(Path::new("/a/weird.app.txt")));
}

/// 反证:`.app` 若是**文件**(或旧逻辑的 is_dir 豁免分支)就会漏过。
/// 这里直接钉住判定函数本身,保证「目录豁免」不可能再悄悄回来。
#[test]
fn blocked_target_check_does_not_exempt_directories() {
    use super::path::is_blocked_open_target;
    let p = std::path::Path::new("/Applications/Installer.app");
    assert!(
        is_blocked_open_target(p),
        "判定函数对 .app 路径必须返回 true(不论它在磁盘上是否存在、是否目录)"
    );
    assert!(!is_blocked_open_target(std::path::Path::new(
        "/tmp/readme.md"
    )));
    assert!(!is_blocked_open_target(std::path::Path::new(
        "/tmp/docs.v2"
    )));
    // 文件形态的同类风险同样要命中
    for dangerous in ["/a/x.scpt", "/a/x.terminal", "/a/x.SCPT", "/a/x.APP"] {
        assert!(
            is_blocked_open_target(std::path::Path::new(dangerous)),
            "{dangerous} 必须判定为危险目标"
        );
    }
    // 「名字里含 .app 但末段扩展名不是」不能被命中
    assert!(!is_blocked_open_target(std::path::Path::new(
        "/a/weird.app.txt"
    )));
}

fn clean_str_for_test(s: &str) -> String {
    crate::path_util::clean_str(s)
}

#[test]
fn system_open_rejects_unc_paths_before_filesystem_access() {
    for path in [
        r"\\server\share\file.txt",
        "//server/share/file.txt",
        r"\\?\UNC\server\share\file.txt",
        r"\\.\PhysicalDrive0",
    ] {
        assert!(super::path::validate_open_path(path).is_err(), "{path}");
    }
}

#[cfg(windows)]
#[test]
fn cmd_paths_reject_shell_metacharacters() {
    assert!(validate_cmd_path(r"C:\safe folder\project").is_ok());
    for path in [
        r"C:\a&whoami",
        r"C:\%PATH%",
        r"C:\a!b",
        "C:\\a\"&whoami",
        "C:\\a\nwhoami",
    ] {
        assert!(validate_cmd_path(path).is_err(), "{path}");
    }
}

// ── macOS 应用目录枚举(TZD-169 第 3 项)───────────────────────────────

// ── 探测缓存失效(TZD-169 B2)────────────────────────────────────────
// 旧版本(纯 PATH 探测)写过 `editors_available`,老用户升级后若沿用旧缓存,
// 新的「应用目录优先」口径永远不生效 —— 界面照旧整排空。这里用假探测函数
// 覆盖「旧缓存存在 → 新探测生效 → 新缓存落库」的完整路径。

#[tokio::test]
async fn legacy_editor_cache_is_invalidated_and_reprobed() {
    let conn = Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    // 旧版本留下的结果(把 vscode 判成未安装,正是升级后仍看不到修复的成因)
    db::set_setting(
        &conn,
        "editors_available",
        r#"{"vscode":false,"cursor":false}"#,
    )
    .unwrap();
    // v2 没有 Xcode;若不 invalidate,非 macOS 会把缺失键当作可用而错误展示 Xcode。
    db::set_setting(&conn, "editors_available_v2", r#"{"vscode":true}"#).unwrap();

    let database = std::sync::Arc::new(db::Db(std::sync::Mutex::new(conn)));
    let probe_db = database.clone();
    let map = detect_editors_with(&database, move || {
        assert!(probe_db.0.try_lock().is_ok(), "探测不得持有数据库锁");
        let mut map = HashMap::new();
        map.insert("vscode".to_string(), true);
        map
    })
    .await
    .unwrap();
    let conn = database.0.lock().unwrap();
    // 新探测生效:不再返回旧缓存里的 false
    assert_eq!(map.get("vscode"), Some(&true));
    // 旧键被清掉,新键写的是新口径的结果
    assert_eq!(db::get_setting(&conn, "editors_available").unwrap(), None);
    assert_eq!(
        db::get_setting(&conn, "editors_available_v2").unwrap(),
        None
    );
    assert_eq!(
        db::get_setting(&conn, EDITORS_SETTING_KEY)
            .unwrap()
            .as_deref(),
        Some(r#"{"vscode":true}"#)
    );
}

fn full_false_editor_map() -> HashMap<String, bool> {
    let mut map = HashMap::new();
    for (_, id, _) in EDITOR_CLI_TABLE.iter().chain(DEEP_LINK_EDITOR_TABLE.iter()) {
        map.insert(id.to_string(), false);
    }
    map.insert("claude".to_string(), false);
    map
}

#[tokio::test]
async fn partial_editor_cache_is_reprobed_instead_of_reused() {
    // 复刻真实事故:同版本号下早先只探测了部分 kind(只有 chatgpt/zcode,缺 kiro/devin/claude),
    // 前端把缺键当可用导致未安装应用出现在列表里。缺键缓存必须触发重探并覆盖写回。
    let conn = Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    let partial = r#"{"chatgpt":true,"zcode":true,"vscode":false}"#;
    db::set_setting(&conn, EDITORS_SETTING_KEY, partial)
        .unwrap();
    let database = db::Db(std::sync::Mutex::new(conn));
    let map = detect_editors_with(&database, || {
        let mut m = full_false_editor_map();
        m.insert("vscode".to_string(), true);
        m
    })
    .await
    .unwrap();
    assert_eq!(map.get("vscode"), Some(&true));
    assert_eq!(map.get("chatgpt"), Some(&false));
    assert_eq!(map.get("kiro"), Some(&false));
    assert_eq!(map.get("claude"), Some(&false));
}

#[tokio::test]
async fn new_editor_cache_is_reused_without_reprobing() {
    let conn = Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    let mut full = full_false_editor_map();
    full.insert("zed".to_string(), true);
    db::set_setting(
        &conn,
        EDITORS_SETTING_KEY,
        &serde_json::to_string(&full).unwrap(),
    )
    .unwrap();
    let database = db::Db(std::sync::Mutex::new(conn));
    let map = detect_editors_with(&database, || panic!("命中完整缓存时不应再探测"))
        .await
        .unwrap();
    assert_eq!(map.get("zed"), Some(&true));

    // 缓存损坏时回落到真实探测并覆盖写回
    db::set_setting(&database.0.lock().unwrap(), EDITORS_SETTING_KEY, "not json").unwrap();
    let map = detect_editors_with(&database, || {
        let mut map = HashMap::new();
        map.insert("cursor".to_string(), true);
        map
    })
    .await
    .unwrap();
    let conn = database.0.lock().unwrap();
    assert_eq!(map.get("cursor"), Some(&true));
    assert_eq!(
        db::get_setting(&conn, EDITORS_SETTING_KEY)
            .unwrap()
            .as_deref(),
        Some(r#"{"cursor":true}"#)
    );
}

#[cfg(target_os = "macos")]
mod macos_apps_tests {
    use super::super::editor::*;
    use super::super::macos_apps::*;
    use crate::models::EditorKind;
    use std::path::{Path, PathBuf};

    fn make_bundle(root: &Path, name: &str, identifier: Option<&str>) -> PathBuf {
        let bundle = root.join(name);
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        let plist = match identifier {
            Some(id) => format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string></dict></plist>"
            ),
            None => "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict/></plist>".to_string(),
        };
        std::fs::write(bundle.join("Contents").join("Info.plist"), plist).unwrap();
        bundle
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "repomeow-open-apps-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn detect_prefers_app_dir_over_path_and_apple_script() {
        let root = temp_root("detect");
        let dir = root.join("Applications");
        std::fs::create_dir_all(&dir).unwrap();
        make_bundle(&dir, "Visual Studio Code.app", None);
        make_bundle(&dir, "IntelliJ IDEA Ultimate.app", None);
        // 缺少 bundle 的目录不能算「已安装」
        std::fs::create_dir_all(dir.join("Goland.app")).unwrap();

        let map = detect_editors_macos(Some(&dir.to_string_lossy()));
        assert_eq!(map.get("vscode"), Some(&true));
        assert_eq!(map.get("idea"), Some(&true));
        // 只有空壳目录 → 应用目录未命中;PATH 上也没有 goland;AppleScript 在测试机上
        // 不一定有 Goland,因此只断言「不是靠空壳目录判为可用」
        assert_eq!(map.get("goland"), Some(&false));
        // 未安装的编辑器一律 false,不会因为枚举出错而变成 true
        assert_eq!(map.get("rustrover"), Some(&false));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn detect_excludes_own_app_bundle() {
        let root = temp_root("own");
        let dir = root.join("Applications");
        std::fs::create_dir_all(&dir).unwrap();
        let own = make_bundle(&dir, "RepoMeow.app", Some("com.repomeow.app"));
        // 自身应用不应出现在候选里(否则「打开方式」会把自身当编辑器)
        let bundles = collect_app_bundles(std::slice::from_ref(&dir));
        assert!(!bundles.contains(&own));
        assert!(bundles.is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn detect_merges_bundles_from_multiple_dirs_without_duplicates() {
        let root = temp_root("merge-detect");
        let app_dir = root.join("Applications");
        let user_dir = root.join("UserApplications");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&user_dir).unwrap();
        // 同一份安装出现在两个目录(用户目录是 /Applications 的副本/软链场景)
        make_bundle(&app_dir, "Cursor.app", Some("com.todesktop.cursor"));
        make_bundle(&user_dir, "Cursor.app", Some("com.todesktop.cursor"));
        make_bundle(&user_dir, "Zed.app", Some("dev.zed.zed"));

        let bundles = collect_app_bundles(&[app_dir.clone(), user_dir.clone()]);
        assert_eq!(bundles.len(), 2, "{bundles:?}");
        let cursor = bundle_for_kind(EditorKind::Cursor, &bundles).unwrap();
        // 命中先出现的目录(/Applications 优先)
        assert_eq!(cursor, app_dir.join("Cursor.app"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn applescript_output_parsing_strips_trailing_slash() {
        // `POSIX path of (path to application ...)` 的输出带尾斜杠
        assert_eq!(
            parse_applescript_bundle_path("/Applications/Visual Studio Code.app/\n"),
            Some(PathBuf::from("/Applications/Visual Studio Code.app"))
        );
        // 多行输出里取第一条绝对路径(忽略警告/空行)
        assert_eq!(
            parse_applescript_bundle_path("warning: x\n\n/Volumes/Work/Apps/Zed.app/"),
            Some(PathBuf::from("/Volumes/Work/Apps/Zed.app"))
        );
        // 没有路径(报错文本)→ None
        assert_eq!(
            parse_applescript_bundle_path("execution error: -1728"),
            None
        );
    }
}
