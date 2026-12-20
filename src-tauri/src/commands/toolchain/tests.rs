use std::collections::HashSet;

use crate::error::ErrorCode;
use crate::models::{
    ToolchainCaps, ToolchainKind, ToolchainRemoteVersion, ToolchainStatus, ToolchainUpdateState,
    ToolchainVersion,
};

#[cfg(not(windows))]
use super::detect::fill_unix_nvm;
use super::detect::{hidden_on_platform, retain_for_platform, Platform, TOOLS};
use super::operation::{caps_for, resolve_op, sanitize_version};
// `parse_shell_path_output` 的可用条件是 `any(target_os = "macos", test)`:本文件只在
// `#[cfg(test)] mod tests` 里编译,故 lib-test 目标下各平台都有它,导入不挂平台门控
// (挂 `cfg(unix)` 会让 Windows 的 clippy 报 E0425)。
use super::process::parse_shell_path_output;
// `classify_source` 各平台都有,但用它的用例只在 Unix 语义下成立,导入随用例门控,
// 否则 Windows 上这条 import 无人使用(clippy -D warnings 会拦 unused import)。
#[cfg(unix)]
use super::process::classify_source;
use super::remote_latest::{
    dotnet_latest_sdk, evaluate, go_latest_from_dl, has_source, is_newer,
    node_latest_from_index, resolve_location, should_reuse, tag_for_test,
};
// `parse_brew_outdated` 只在 `not(windows)` 下编译(Windows 上 brew 通道恒为
// NoChannel),导入必须跟它同门控,否则 Windows 的 lib-test 目标会 E0432。
#[cfg(not(windows))]
use super::update_check::parse_brew_outdated;
use super::update_check::{
    parse_rustup_check, parse_uv_self_update_dry_run, parse_winget_list_row,
};
use super::version::{
    extract_semver, natural_version_cmp, parse_dotnet_sdks, parse_gh_auth_status,
    parse_nvm_available_table, parse_nvm_list, parse_remote_tokens, parse_token_versions,
    parse_uv_python_list, parse_uv_python_remote, parse_vp_env_list, parse_vp_remote,
    python_version_from_path,
};

fn ver(name: &str, current: bool) -> ToolchainVersion {
    ToolchainVersion {
        name: name.to_string(),
        current,
    }
}

fn remote(name: &str, tag: Option<&str>) -> ToolchainRemoteVersion {
    ToolchainRemoteVersion {
        name: name.to_string(),
        tag: tag.map(str::to_string),
    }
}

#[test]
fn extracts_semver_from_real_outputs() {
    assert_eq!(
        extract_semver("git version 2.44.0.windows.1").as_deref(),
        Some("2.44.0")
    );
    assert_eq!(
        extract_semver("rustc 1.77.0 (aedd173a2 2024-03-17)").as_deref(),
        Some("1.77.0")
    );
    assert_eq!(
        extract_semver("uv 0.5.11 (7e988cdcd 2024-12-16)").as_deref(),
        Some("0.5.11")
    );
    assert_eq!(
        extract_semver("rustup 1.27.1 (dd91c1e4b 2024-04-17)").as_deref(),
        Some("1.27.1")
    );
    assert_eq!(
        extract_semver("gh version 2.63.0 (2024-11-27)\nhttps://github.com").as_deref(),
        Some("2.63.0")
    );
    assert_eq!(extract_semver("fnm 1.38.1").as_deref(), Some("1.38.1"));
    assert_eq!(extract_semver("8.0.204").as_deref(), Some("8.0.204"));
    assert_eq!(extract_semver("no digits here"), None);
}

#[test]
fn parses_nvm_windows_list() {
    let nvm = parse_nvm_list(
        "    18.20.4\n  * 20.11.1 (Currently using 64-bit executable)\nNoVersionsInstalledYet?\n",
    );
    assert_eq!(nvm, vec![ver("18.20.4", false), ver("20.11.1", true)]);
}

#[test]
fn parses_fnm_list() {
    let fnm = parse_token_versions("* v18.20.4 default\n  v20.11.1\n  system\n");
    assert_eq!(fnm, vec![ver("18.20.4", true), ver("20.11.1", false)]);
}

#[test]
fn parses_vp_env_list_tolerantly() {
    let vp = parse_vp_env_list(
        "* v24.15.0\n\u{1b}[94m* v24.19.0 \u{1b}[2mcurrent\u{1b}[0m\u{1b}[39m\nnote: clean\n",
    );
    assert_eq!(vp, vec![ver("24.15.0", false), ver("24.19.0", true)]);
    assert!(parse_vp_env_list("no versions here").is_empty());
}

#[test]
fn parses_dotnet_sdk_list() {
    let dotnet = parse_dotnet_sdks(
        "8.0.204 [C:\\Program Files\\dotnet\\sdk]\n10.0.100 [C:\\Program Files\\dotnet\\sdk]\n",
    );
    assert_eq!(dotnet, vec![ver("8.0.204", false), ver("10.0.100", false)]);
}

#[cfg(not(windows))]
#[test]
fn unix_nvm_dir_versions_and_default_alias() {
    use crate::models::{ToolchainKind, ToolchainStatus};

    let dir = std::env::temp_dir().join(format!("repomeow-nvm-{}", std::process::id()));
    let versions = dir.join(".nvm").join("versions").join("node");
    std::fs::create_dir_all(versions.join("v18.20.4")).unwrap();
    std::fs::create_dir_all(versions.join("v20.11.1")).unwrap();
    std::fs::create_dir_all(dir.join(".nvm").join("alias")).unwrap();
    std::fs::write(dir.join(".nvm").join("alias").join("default"), "18").unwrap();
    let mut status = ToolchainStatus {
        id: "nvm".to_string(),
        kind: ToolchainKind::Node,
        found: false,
        version: None,
        path: None,
        source: None,
        versions: Vec::new(),
        account: None,
        hint: None,
        caps: ToolchainCaps {
            can_install: false,
            can_update: false,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
    };
    std::env::set_var("USERPROFILE", &dir);
    fill_unix_nvm(&mut status);
    std::env::remove_var("USERPROFILE");
    assert!(status.found);
    assert_eq!(status.versions[0], ver("18.20.4", true));
    assert_eq!(status.versions[1], ver("20.11.1", false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn version_param_is_sanitized() {
    assert!(sanitize_version("22").is_ok());
    assert!(sanitize_version("v22.11.0").is_ok());
    assert!(sanitize_version("stable-x86_64-pc-windows-msvc").is_ok());
    assert!(sanitize_version("lts/hydro").is_ok());
    assert!(sanitize_version("22 && rm -rf ~").is_err());
    assert!(sanitize_version("22; calc").is_err());
    assert!(sanitize_version("").is_err());
    let error = resolve_op("nvm", "use", Some("22 && calc"), None).unwrap_err();
    assert!(error.is_code(ErrorCode::ToolchainVersionInvalid));
}

#[test]
fn unknown_tool_or_op_is_unsupported() {
    let error = resolve_op("npm", "update", None, None).unwrap_err();
    assert!(error.is_code(ErrorCode::ToolchainOpUnsupported));
    let error = resolve_op("dotnet", "use", Some("8"), None).unwrap_err();
    assert!(error.is_code(ErrorCode::ToolchainOpUnsupported));
    let error = resolve_op("nvm", "use", None, None).unwrap_err();
    assert!(error.is_code(ErrorCode::ToolchainOpUnsupported));
}

#[cfg(windows)]
#[test]
fn resolves_windows_matrix() {
    assert_eq!(
        resolve_op("rustup", "install", None, None).unwrap(),
        "winget install --id Rustlang.Rustup -e"
    );
    assert_eq!(
        resolve_op("rustup", "update", None, None).unwrap(),
        "rustup update"
    );
    assert_eq!(
        resolve_op("rustup", "uninstall", None, None).unwrap(),
        "rustup self uninstall -y"
    );
    assert!(resolve_op("rustup", "use", Some("stable"), None).is_err());
    assert_eq!(
        resolve_op("cargo", "update", None, None).unwrap(),
        "rustup update"
    );
    assert!(resolve_op("rustc", "uninstall", None, None).is_err());
    assert_eq!(
        resolve_op("uv", "install", None, None).unwrap(),
        r#"powershell -ExecutionPolicy ByPass -c "irm https://astral.sh/uv/install.ps1 | iex""#
    );
    assert_eq!(
        resolve_op("uv", "update", None, Some("winget")).unwrap(),
        "winget upgrade --id astral-sh.uv -e"
    );
    assert_eq!(
        resolve_op("uv", "uninstall", None, Some("rustup")).unwrap(),
        "cargo uninstall uv"
    );
    assert_eq!(
        resolve_op("nvm", "use", Some("22.11.0"), None).unwrap(),
        "nvm use 22.11.0"
    );
    assert_eq!(
        resolve_op("fnm", "use", Some("20"), None).unwrap(),
        "fnm default 20"
    );
    assert_eq!(
        resolve_op("vp", "use", Some("lts/hydro"), None).unwrap(),
        "vp env default lts/hydro"
    );
    assert_eq!(
        resolve_op("git", "install", None, None).unwrap(),
        "winget install --id Git.Git -e"
    );
    assert_eq!(
        resolve_op("dotnet", "install", Some("10"), None).unwrap(),
        "winget install --id Microsoft.DotNet.SDK.10 -e"
    );
}

#[test]
fn caps_match_resolvable_ops() {
    let check = |id: &str, caps: ToolchainCaps, source: Option<&str>| {
        for (op, need_version) in [
            ("install", false),
            ("update", false),
            ("uninstall", false),
            ("use", true),
            ("install_version", true),
            ("uninstall_version", true),
        ] {
            let resolvable = resolve_op(id, op, need_version.then_some("22"), source).is_ok();
            let visible = match op {
                "install" => caps.can_install,
                "update" => caps.can_update,
                "uninstall" => caps.can_uninstall,
                _ => caps.can_switch,
            };
            assert!(!visible || resolvable, "{id} {op} 与能力声明不一致");
        }
    };
    check(
        "uv",
        caps_for("uv", true, Some("standalone"), false),
        Some("standalone"),
    );
    check("uv", caps_for("uv", false, None, false), None);
    check("rustup", caps_for("rustup", true, None, true), None);
    check(
        "nvm",
        caps_for("nvm", true, Some("standalone"), false),
        Some("standalone"),
    );
    check(
        "git",
        caps_for("git", true, Some("standalone"), false),
        Some("standalone"),
    );
}

#[test]
fn resolves_uv_python_version_ops() {
    assert_eq!(
        resolve_op("uv", "use", Some("3.12"), None).unwrap(),
        "uv python install 3.12 --default"
    );
    assert_eq!(
        resolve_op("uv", "install_version", Some("3.11.9"), None).unwrap(),
        "uv python install 3.11.9"
    );
    assert_eq!(
        resolve_op("uv", "uninstall_version", Some("3.10"), None).unwrap(),
        "uv python uninstall 3.10"
    );
}

#[test]
fn parses_uv_python_list_output() {
    let local = parse_uv_python_list(
        "cpython-3.12.7-windows-x86_64-none path\n\
         cpython-3.13.1t-windows-x86_64-none path\n\
         cpython-3.13.1-windows-x86_64-none path\n\
         pypy-3.9.19-windows-x86_64-none path\n",
    );
    assert_eq!(local, vec!["3.12.7", "3.13.1", "3.9.19"]);
    assert!(parse_uv_python_list("not-a-python-line").is_empty());
}

#[test]
fn parses_uv_python_remote_output() {
    let remote_versions = parse_uv_python_remote(
        "cpython-3.15.0a8-windows-x86_64-none <download available>\n\
         cpython-3.14.4+freethreaded-windows-x86_64-none <download available>\n\
         cpython-3.14.4-windows-x86_64-none <download available>\n\
         pypy-3.11.13-windows-x86_64-none <download available>\n",
    );
    assert_eq!(
        remote_versions
            .iter()
            .map(|version| version.name.as_str())
            .collect::<Vec<_>>(),
        vec!["3.15.0a8", "3.14.4", "3.11.13"]
    );
    assert!(parse_uv_python_remote("v22.11.0").is_empty());
}

#[test]
fn extracts_python_version_from_find_output() {
    assert_eq!(
        python_version_from_path(
            r"C:\Users\x\AppData\Roaming\uv\python\cpython-3.12.7-windows-x86_64-none\python.exe"
        )
        .as_deref(),
        Some("3.12.7")
    );
    // `uv python install --default` 会生成次版本号目录(cpython-3.13-…),
    // `uv python find` 可能解析到这里,只有两段版本号
    assert_eq!(
        python_version_from_path(
            r"C:\Users\x\AppData\Roaming\uv\python\cpython-3.13-windows-x86_64-none\python.exe"
        )
        .as_deref(),
        Some("3.13")
    );
    assert_eq!(
        python_version_from_path(r"C:\Users\x\AppData\Local\Programs\Python\Python312\python.exe")
            .as_deref(),
        Some("3.12")
    );
    assert_eq!(
        python_version_from_path("/usr/bin/python3.11").as_deref(),
        Some("3.11")
    );
}

#[test]
fn parses_nvm_available_table_output() {
    let nvm = parse_nvm_available_table(
        "| CURRENT | LTS | OLD STABLE | OLD UNSTABLE |\n\
         |---------|-----|------------|--------------|\n\
         | 26.7.0 | 24.19.0 | 0.12.18 | 0.11.16 |\n",
    );
    assert_eq!(nvm[0], remote("26.7.0", Some("CURRENT")));
    assert_eq!(nvm[1], remote("24.19.0", Some("LTS")));
    let changed_header = parse_nvm_available_table(
        "| CURRENT | LTS | OLD STABLE | OLD LTS |\n\
         | 22.11.0 | 20.18.1 | 18.20.5 | 16.20.2 |\n",
    );
    assert_eq!(changed_header[3], remote("16.20.2", Some("OLD LTS")));
    assert!(parse_nvm_available_table("no table here").is_empty());
}

#[test]
fn parses_vp_remote_with_lts_codenames() {
    let vp = parse_vp_remote("v26.7.0\nv24.19.0 (Krypton)\nnote: clean\n");
    assert_eq!(vp[0], remote("26.7.0", Some("Current")));
    assert_eq!(vp[1], remote("24.19.0", Some("LTS")));
}

#[test]
fn parses_remote_token_lists() {
    assert_eq!(
        parse_remote_tokens("v22.11.0\nv20.18.1\nlts\n"),
        vec!["22.11.0", "20.18.1"]
    );
}

#[test]
fn natural_version_ordering() {
    let mut versions = vec!["20.9.0", "22.11.0", "22.10.0", "3.12.7"];
    versions.sort_by(|a, b| natural_version_cmp(b, a));
    assert_eq!(versions, vec!["22.11.0", "22.10.0", "20.9.0", "3.12.7"]);
}

#[test]
fn parses_gh_auth_status_output() {
    assert_eq!(
        parse_gh_auth_status(
            "github.com\n  ✓ Logged in to github.com account octocat (keyring)\n  - Active account: true\n"
        )
        .as_deref(),
        Some("octocat")
    );
    assert_eq!(
        parse_gh_auth_status("You are not logged into any GitHub hosts."),
        None
    );
}

#[test]
fn registry_ids_are_unique() {
    let mut seen = HashSet::new();
    for spec in TOOLS {
        assert!(seen.insert(spec.id), "重复的工具 id: {}", spec.id);
    }
}

#[test]
fn powershell_detection_and_operations() {
    assert!(TOOLS.iter().any(|spec| spec.id == "pwsh"));
    assert_eq!(extract_semver("PowerShell 7.6.0").as_deref(), Some("7.6.0"));
    let missing = caps_for("pwsh", false, None, false);
    assert_eq!(missing.can_install, cfg!(windows));
    assert!(!missing.can_update && !missing.can_uninstall);
    let installed = caps_for("pwsh", true, Some("standalone"), false);
    assert!(!installed.can_install && !installed.can_switch && !installed.can_list_remote);
    assert_eq!(installed.can_update, cfg!(windows));
    assert_eq!(installed.can_uninstall, cfg!(windows));
    for (op, action) in [
        ("install", "install"),
        ("update", "upgrade"),
        ("uninstall", "uninstall"),
    ] {
        let result = resolve_op("pwsh", op, None, None);
        if cfg!(windows) {
            assert_eq!(
                result.unwrap(),
                format!("winget {action} --id Microsoft.PowerShell -e")
            );
        } else {
            assert!(result.is_err());
        }
    }
    assert!(resolve_op("pwsh", "use", Some("7.6.0"), None).is_err());
}

#[test]
fn go_detection_and_operations() {
    assert!(TOOLS.iter().any(|spec| spec.id == "go"));
    // `go version` 输出:go version go1.23.2 windows/amd64
    assert_eq!(
        extract_semver("go version go1.23.2 windows/amd64").as_deref(),
        Some("1.23.2")
    );
    let missing = caps_for("go", false, None, false);
    assert!(missing.can_install);
    assert!(!missing.can_update && !missing.can_uninstall);
    let installed = caps_for("go", true, Some("winget"), false);
    assert!(!installed.can_install && !installed.can_switch && !installed.can_list_remote);
    assert!(installed.can_update && installed.can_uninstall);
    for (op, action) in [
        ("install", "install"),
        ("update", "upgrade"),
        ("uninstall", "uninstall"),
    ] {
        let result = resolve_op("go", op, None, Some("winget"));
        if cfg!(windows) {
            assert_eq!(
                result.unwrap(),
                format!("winget {action} --id GoLang.Go -e")
            );
        } else if cfg!(target_os = "macos") || op == "install" {
            assert!(result.is_ok());
        } else {
            assert!(result.is_err());
        }
    }
    assert!(resolve_op("go", "use", Some("1.23.2"), None).is_err());
}
#[test]
fn parses_winget_list_rows() {
    // 含「可用」列(中文表头):可更新,目标版本取 ID 后第二个版本号
    let (state, latest) = parse_winget_list_row(
        "名称                            ID              版本        可用        源\n\
         -----------------------------------------------------------------------\n\
         Git version 2.51.0.2            Git.Git         2.51.0.2    2.52.0      winget\n",
        "Git.Git",
    );
    assert_eq!(state, ToolchainUpdateState::UpdateAvailable);
    assert_eq!(latest.as_deref(), Some("2.52.0"));

    // 无「可用」列(英文表头):已是最新
    let (state, latest) = parse_winget_list_row(
        "Name                ID                      Version Source\n\
         ------------------------------------------------------------\n\
         PowerShell 7.6.0.4  Microsoft.PowerShell    7.6.0.4 winget\n",
        "Microsoft.PowerShell",
    );
    assert_eq!(state, ToolchainUpdateState::UpToDate);
    assert_eq!(latest, None);

    // 无匹配数据行(未安装/查询异常):未知
    let (state, latest) = parse_winget_list_row("No installed package found", "Git.Git");
    assert_eq!(state, ToolchainUpdateState::Unknown);
    assert_eq!(latest, None);
}

#[test]
fn parses_rustup_check_output() {
    // rustup 1.29.x 真实输出:小写 + 冒号间距不一致
    let output = "stable-x86_64-pc-windows-msvc - up to date: 1.98.1 (48a229cea 2026-09-01)\n\
                  rustup - up to date : 1.29.1\n";
    assert_eq!(
        parse_rustup_check(output, "rustup"),
        (ToolchainUpdateState::UpToDate, None)
    );
    assert_eq!(
        parse_rustup_check(output, "rustc"),
        (ToolchainUpdateState::UpToDate, None)
    );

    // 旧版首字母大写格式兼容
    let output = "stable-x86_64-pc-windows-msvc - Up to date : 1.89.0\n\
                  rustup - Up to date : 1.28.2\n";
    assert_eq!(
        parse_rustup_check(output, "rustup"),
        (ToolchainUpdateState::UpToDate, None)
    );

    // 工具链可更新:rustc/cargo 提示更新,rustup 自身不受影响
    let output = "stable-x86_64-pc-windows-msvc - update available: 1.89.0 (2025-08-07) -> 1.90.0 (2025-09-18)\n\
                  rustup - up to date : 1.28.2\n";
    assert_eq!(
        parse_rustup_check(output, "cargo"),
        (
            ToolchainUpdateState::UpdateAvailable,
            Some("1.90.0".to_string())
        )
    );
    assert_eq!(
        parse_rustup_check(output, "rustup"),
        (ToolchainUpdateState::UpToDate, None)
    );

    // rustup 自身可更新
    let output = "rustup - update available: 1.28.2 -> 1.29.0\n";
    assert_eq!(
        parse_rustup_check(output, "rustup"),
        (
            ToolchainUpdateState::UpdateAvailable,
            Some("1.29.0".to_string())
        )
    );
    assert_eq!(
        parse_rustup_check(output, "rustc").0,
        ToolchainUpdateState::Unknown
    );
}
#[test]
fn parses_uv_self_update_dry_run() {
    // 已最新(uv 0.12.x 真实输出)
    assert_eq!(
        parse_uv_self_update_dry_run(
            "info: Checking for updates...\n\
             success: You're already on version v0.12.15 of uv (the latest version).\n"
        ),
        (ToolchainUpdateState::UpToDate, None)
    );

    // 可更新:目标版本取自 " to " 之后
    assert_eq!(
        parse_uv_self_update_dry_run(
            "info: Checking for updates...\n\
             success: Would update uv from v0.12.15 to v0.13.1\n"
        ),
        (
            ToolchainUpdateState::UpdateAvailable,
            Some("0.13.1".to_string())
        )
    );

    // 其余输出(报错/无法判定):未知
    assert_eq!(
        parse_uv_self_update_dry_run("error: network unreachable"),
        (ToolchainUpdateState::Unknown, None)
    );
}

// ---- TZD-157:macOS 登录 shell PATH 与平台过滤 ────────────────────────────

#[test]
fn parses_login_shell_path_output() {
    // 真实 zsh -ilc 输出:前面可能有 motd / 插件输出,只在标记之间取值
    assert_eq!(
        parse_shell_path_output(
            "Last login: Thu Nov 27\n\
             REPOMEOW_PATH_BEGIN:/opt/homebrew/bin:/usr/bin:/bin:REPOMEOW_PATH_END"
        )
        .as_deref(),
        Some("/opt/homebrew/bin:/usr/bin:/bin")
    );
    // 作业控制告警与 PATH 值无关,不影响解析
    assert_eq!(
        parse_shell_path_output(
            "zsh: no job control in this shell\n\
             REPOMEOW_PATH_BEGIN:/usr/local/bin:/usr/bin:REPOMEOW_PATH_END\n"
        )
        .as_deref(),
        Some("/usr/local/bin:/usr/bin")
    );
    // 标记缺失(shell 报错/被 rc 文件覆盖):回退到兜底逻辑
    assert_eq!(parse_shell_path_output("/usr/bin:/bin"), None);
    assert_eq!(parse_shell_path_output(""), None);
    // 空 PATH 不当地址有效值,直接判定失败
    assert_eq!(
        parse_shell_path_output("REPOMEOW_PATH_BEGIN:  :REPOMEOW_PATH_END"),
        None
    );
}

#[cfg(unix)]
#[test]
fn merges_path_values_without_duplicate_or_empty_entries() {
    let merged = super::process::merge_path_values(&[
        "/opt/homebrew/bin:/usr/bin::/usr/bin".to_string(),
        "/usr/bin:/bin".to_string(),
    ]);
    assert_eq!(
        merged,
        vec![
            std::path::PathBuf::from("/opt/homebrew/bin"),
            std::path::PathBuf::from("/usr/bin"),
            std::path::PathBuf::from("/bin"),
        ]
    );
    assert!(super::process::merge_path_values(&[]).is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn fallback_probe_dirs_cover_homebrew_and_version_managers() {
    // 临时 HOME:只有真实存在的目录才会进兜底列表,故先造出各管理器的 bin 目录
    let home = std::env::temp_dir().join(format!("repomeow-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    for sub in [
        ".cargo/bin",
        ".local/bin",
        ".volta/bin",
        ".fnm/aliases/default/bin",
        ".nvm/versions/node/v20.11.1/bin",
        ".nvm/versions/node/v22.11.0/bin",
    ] {
        std::fs::create_dir_all(home.join(sub)).unwrap();
    }
    std::fs::create_dir_all(home.join(".nvm").join("alias")).unwrap();
    std::fs::write(home.join(".nvm").join("alias").join("default"), "20\n").unwrap();

    let dirs = super::process::fallback_probe_dirs(Some(&home));
    for expected in [
        std::path::PathBuf::from("/opt/homebrew/bin"),
        std::path::PathBuf::from("/usr/local/bin"),
        home.join(".cargo").join("bin"),
        home.join(".local").join("bin"),
        home.join(".volta").join("bin"),
        home.join(".fnm")
            .join("aliases")
            .join("default")
            .join("bin"),
    ] {
        assert!(
            dirs.contains(&expected),
            "缺少兜底目录 {}",
            expected.display()
        );
    }
    // nvm 按 alias/default 指定的版本优先,其余版本按版本号从高到低;不再依赖恒空的 ~/.nvm/current
    let nvm_dirs: Vec<_> = dirs
        .iter()
        .filter(|dir| dir.to_string_lossy().contains(".nvm/versions/node"))
        .collect();
    assert_eq!(
        nvm_dirs,
        vec![
            &home.join(".nvm/versions/node/v20.11.1/bin"),
            &home.join(".nvm/versions/node/v22.11.0/bin"),
        ],
        "nvm 兜底目录顺序或内容不符"
    );
    for dir in &dirs {
        assert!(dir.is_dir(), "兜底目录不存在: {}", dir.display());
    }
    assert!(!dirs.contains(&home.join(".nvm").join("current").join("bin")));

    // 没有 HOME 时只保留存在的系统级目录,不 panic
    for dir in super::process::fallback_probe_dirs(None) {
        assert!(dir.is_dir(), "兜底目录不存在: {}", dir.display());
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[cfg(unix)]
#[test]
fn path_hits_in_requires_executable_file() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("repomeow-path-hits-{}", std::process::id()));
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let executable = bin.join("mytool");
    std::fs::write(&executable, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    // 无执行位的文件与目录同名命中都不算
    let plain = bin.join("notool");
    std::fs::write(&plain, "").unwrap();
    std::fs::create_dir_all(bin.join("dirtool")).unwrap();

    let hits = super::process::path_hits_in("mytool", std::slice::from_ref(&bin));
    assert_eq!(hits, vec![executable]);
    assert!(super::process::path_hits_in("notool", std::slice::from_ref(&bin)).is_empty());
    assert!(super::process::path_hits_in("dirtool", std::slice::from_ref(&bin)).is_empty());
    assert!(super::process::path_hits_in("ghost", std::slice::from_ref(&bin)).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn classifies_nvm_fnm_and_volta_install_sources() {
    use std::path::Path;
    for (path, expected) in [
        ("/Users/dev/.nvm/versions/node/v22.11.0/bin/node", "nvm"),
        ("/Users/dev/.fnm/node-versions/v22.11.0/bin/node", "fnm"),
        (
            "/Users/dev/Library/Application Support/fnm_multishells/1_18/bin/node",
            "fnm",
        ),
        ("/Users/dev/.volta/bin/node", "volta"),
        ("/opt/homebrew/bin/node", "brew"),
        ("/Users/dev/.cargo/bin/cargo", "rustup"),
        ("/usr/bin/git", "standalone"),
    ] {
        assert_eq!(classify_source(Path::new(path)), expected, "{path}");
    }
}

#[test]
fn node_is_a_detection_item_without_operations() {
    // Node 作为独立检测项(此前只有 nvm/fnm/vp 侧面体现,brew 版 node 无从检测)
    let node = TOOLS
        .iter()
        .find(|spec| spec.id == "node")
        .expect("TOOLS 缺少 node 检测项");
    assert_eq!(node.kind, ToolchainKind::Node);
    // node 不做装/卸:版本管理交给 nvm / fnm / vp,node::resolve 无 node 分支
    let caps = caps_for("node", true, Some("brew"), true);
    assert!(!caps.can_install && !caps.can_update && !caps.can_uninstall);
    assert!(!caps.can_switch && !caps.can_list_remote);
    assert_eq!(extract_semver("v26.13.1").as_deref(), Some("26.13.1"));
    assert_eq!(extract_semver("v22.11.0\n").as_deref(), Some("22.11.0"));
    for op in ["install", "update", "uninstall", "use"] {
        assert!(
            resolve_op("node", op, Some("22"), Some("brew")).is_err(),
            "node 不应支持 {op}"
        );
    }
}

/// TZD-188:Apple 自带的 `/usr/bin/git` 在「CLT / Xcode 都没装」时是个桩(执行才弹
/// 安装对话框),`found` 必须被接线改成 false 并挂上与 xcode 同一份 hint。
///
/// 反证口径:这里走的是真实接线函数 `downgrade_git_stub`(而不是只测
/// `xcode::git_stub_hint` 纯函数),所以删掉 `detect_toolchains_on` 里那一行调用、
/// 或者让 `detect_one` 之后又把 found 改回 true,本用例都会红。
///
/// 「完整 Xcode / 仅 CLT」两种状态在同一条用例里反向钉住:那台机器上 `/usr/bin/git`
/// 是真 git,`found` 必须保持 true(返修约束「不得误伤」)。
#[test]
fn git_stub_is_downgraded_only_when_command_line_tools_are_unusable() {
    use super::detect::downgrade_git_stub;
    use crate::models::ToolchainHint;

    let statuses_with =
        |git_path: &str, xcode_path: Option<&str>, xcode_hint: Option<ToolchainHint>| {
            let mut statuses = vec![
                ToolchainStatus {
                    id: "git".to_string(),
                    kind: ToolchainKind::Git,
                    found: true,
                    version: Some("2.54.0".to_string()),
                    path: Some(git_path.to_string()),
                    source: Some("standalone".to_string()),
                    versions: Vec::new(),
                    account: None,
                    hint: None,
                    caps: ToolchainCaps {
                        can_install: false,
                        can_update: true,
                        can_uninstall: true,
                        can_switch: false,
                        can_list_remote: false,
                    },
                },
                ToolchainStatus {
                    id: "xcode".to_string(),
                    kind: ToolchainKind::Apple,
                    // 与 `describe_hint` 同一口径:hint 有值时才可能 found
                    found: xcode_hint.is_some_and(|hint| {
                        matches!(
                            hint,
                            ToolchainHint::XcodeFull | ToolchainHint::CommandLineToolsOnly
                        )
                    }),
                    version: None,
                    path: xcode_path.map(str::to_string),
                    source: None,
                    versions: Vec::new(),
                    account: None,
                    hint: xcode_hint,
                    caps: ToolchainCaps {
                        can_install: false,
                        can_update: false,
                        can_uninstall: false,
                        can_switch: false,
                        can_list_remote: false,
                    },
                },
            ];
            downgrade_git_stub(&mut statuses);
            statuses
        };

    // ① 都没装:降级为不可用,并复用 XcodeMissing(前端就是同一组 xcodeHints 词条)
    let statuses = statuses_with("/usr/bin/git", None, Some(ToolchainHint::XcodeMissing));
    let git = statuses.iter().find(|s| s.id == "git").unwrap();
    assert!(!git.found, "CLT 都没装时 git 不该再报「已安装」");
    assert!(git.version.is_none(), "不可用时不该留着探出来的版本号");
    assert_eq!(git.hint, Some(ToolchainHint::XcodeMissing));
    // 路径仍保留:用户要看见「命中是 /usr/bin/git」才知道为什么不能用
    assert_eq!(git.path.as_deref(), Some("/usr/bin/git"));

    // ② 开发者目录陈旧(`DEVELOPER_DIR` 指向不存在路径的等价形态):同样不可用
    let statuses = statuses_with(
        "/usr/bin/git",
        Some("/nonexistent/xcode"),
        Some(ToolchainHint::XcodeDeveloperDirStale),
    );
    let git = statuses.iter().find(|s| s.id == "git").unwrap();
    assert!(!git.found);
    assert_eq!(git.hint, Some(ToolchainHint::XcodeDeveloperDirStale));

    // ③ 完整 Xcode / 仅 CLT:「不得误伤」,found / 版本 / 无 hint 全部保持
    for hint in [
        ToolchainHint::XcodeFull,
        ToolchainHint::CommandLineToolsOnly,
    ] {
        let statuses = statuses_with(
            "/usr/bin/git",
            Some("/Applications/Xcode.app/Contents/Developer"),
            Some(hint),
        );
        let git = statuses.iter().find(|s| s.id == "git").unwrap();
        assert!(git.found, "{hint:?} 下 /usr/bin/git 是真 git,不该被降级");
        assert_eq!(git.version.as_deref(), Some("2.54.0"));
        assert!(git.hint.is_none(), "{hint:?} 下不该给 git 挂降级说明");
        assert!(git.caps.can_update && git.caps.can_uninstall);
    }

    // ④ brew / 用户自装的 git 是真二进制:即使 CLT 都没装也照常可用
    for path in ["/opt/homebrew/bin/git", "/usr/local/bin/git"] {
        let statuses = statuses_with(path, None, Some(ToolchainHint::XcodeMissing));
        let git = statuses.iter().find(|s| s.id == "git").unwrap();
        assert!(git.found, "{path} 不是 Apple 自带的桩,不该降级");
        assert!(git.hint.is_none(), "{path} 不该带降级说明");
    }
}

/// 整条检测流水线的接线(不只是纯函数):注入 PATH 命中与 xcode 结论,
/// 验证 `git` 这一行最终落到的 **found / hint / caps 三处状态**。
///
/// 这是本 issue 的核心回退点。三个反证各自能红:
/// 1. 删掉 `detect_toolchains_with` 里 `downgrade_git_stub` 那行 → `found` 仍 true,红;
/// 2. 把降级挪到探版本之后 → 仍是 false,看不出区别;但把 caps 清零那段去掉 → caps 红;
/// 3. 把 `APPLE_SYSTEM_GIT` 改成 brew 路径 → ③ 的反向断言红。
///
/// 关键:真实 PATH 上的 git 位置逐机不同(macOS CI runner 是 `/usr/local/bin/git`),
/// 所以这里必须注入 —— 否则「命中是 Apple 自带的桩」这一支在 CI 上永远跑不到。
#[test]
fn detect_pipeline_downgrades_apple_stub_git_and_respects_tools_availability() {
    use crate::models::ToolchainHint;

    let xcode_status = |hint: Option<ToolchainHint>| ToolchainStatus {
        id: "xcode".to_string(),
        kind: ToolchainKind::Apple,
        found: hint.is_some_and(|hint| {
            matches!(
                hint,
                ToolchainHint::XcodeFull | ToolchainHint::CommandLineToolsOnly
            )
        }),
        version: None,
        path: None,
        source: None,
        versions: Vec::new(),
        account: None,
        hint,
        caps: ToolchainCaps {
            can_install: false,
            can_update: false,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
    };
    // 只让 git 有命中,其余工具一律「没装」:不执行任何真机的版本探测
    let only_git = |path: &str| {
        let path = path.to_string();
        move |id: &str| {
            if id == "git" {
                vec![std::path::PathBuf::from(path.clone())]
            } else {
                Vec::new()
            }
        }
    };
    // 版本探测也注入:既避免真跑 `/usr/bin/git`(那会弹系统对话框),又能断言
    // 「桩一次都没被执行」。probed 记录被探测过的 (id, 路径)。
    let probed = std::cell::RefCell::new(Vec::new());
    let probe = |spec: &super::detect::ToolSpec, exe: &std::path::Path| {
        probed
            .borrow_mut()
            .push((spec.id.to_string(), exe.to_string_lossy().into_owned()));
        Some("2.54.0".to_string())
    };

    // ① CLT 都没装 + Apple 自带的桩:行落到「不可用」,并复用同一份 hint
    let statuses = super::detect::detect_toolchains_with(
        Platform::Macos,
        only_git("/usr/bin/git"),
        probe,
        xcode_status(Some(ToolchainHint::XcodeMissing)),
    );
    let git = statuses.iter().find(|s| s.id == "git").unwrap();
    assert!(!git.found, "CLT 都没装时 git 不该报「已安装」");
    assert_eq!(git.hint, Some(ToolchainHint::XcodeMissing));
    assert!(git.version.is_none(), "不可用时不该留版本号");
    // **桩绝不能被执行**:扫描设置页时 `/usr/bin/git --version` 会弹「安装命令行
    // 开发者工具」的系统对话框,用户什么都没点却被弹窗打断
    assert!(
        probed.borrow().is_empty(),
        "桩 git 不该被探测,实际探测了 {:?}",
        probed.borrow()
    );
    // 「安装」**保留**(用户明确要求):降级后 found=false,`caps_for` 本身就给
    // can_install=true。更新/卸载/版本切换仍为 false —— standalone 来源不可管理,
    // 且卸载 app 自带的 git 本身无意义。
    assert!(
        git.caps.can_install,
        "不可用的 git 仍应保留「安装」入口(装完 CLT 后可再装 brew 版 git)"
    );
    assert!(
        !git.caps.can_update
            && !git.caps.can_uninstall
            && !git.caps.can_switch
            && !git.caps.can_list_remote,
        "不可用的 git 不该给更新/卸载/版本切换(caps={:?})",
        (
            git.caps.can_install,
            git.caps.can_update,
            git.caps.can_uninstall
        )
    );

    // ② 完整 Xcode / 仅 CLT:「不得误伤」——found=true、无 hint、版本被正常探测
    for hint in [
        ToolchainHint::XcodeFull,
        ToolchainHint::CommandLineToolsOnly,
    ] {
        let probed = std::cell::RefCell::new(Vec::new());
        let probe = |spec: &super::detect::ToolSpec, exe: &std::path::Path| {
            probed
                .borrow_mut()
                .push((spec.id.to_string(), exe.to_string_lossy().into_owned()));
            Some("2.54.0".to_string())
        };
        let statuses = super::detect::detect_toolchains_with(
            Platform::Macos,
            only_git("/usr/bin/git"),
            probe,
            xcode_status(Some(hint)),
        );
        let git = statuses.iter().find(|s| s.id == "git").unwrap();
        assert!(git.found, "{hint:?} 下 /usr/bin/git 是真 git,不该被降级");
        assert!(git.hint.is_none(), "{hint:?} 下不该给 git 挂降级说明");
        // 这时的 /usr/bin/git 是真 git:版本必须被探测到(与 ① 的「一次都没探」对照)
        assert_eq!(git.version.as_deref(), Some("2.54.0"));
        assert_eq!(
            probed.borrow().as_slice(),
            [("git".to_string(), "/usr/bin/git".to_string())],
            "{hint:?} 下 git 应被正常探测一次"
        );
        // macOS 上 standalone 来源不可管理(brew 才能更新/卸载),回到既有判定
        assert!(!git.caps.can_install, "{hint:?} 下 git 已装,不该有「安装」");
    }

    // ③ 命中不是 Apple 自带的桩(brew 版 git):即使 CLT 都没装也照常可用
    for path in ["/opt/homebrew/bin/git", "/usr/local/bin/git"] {
        let statuses = super::detect::detect_toolchains_with(
            Platform::Macos,
            only_git(path),
            |spec: &super::detect::ToolSpec, _exe: &std::path::Path| {
                (spec.id == "git").then(|| "2.54.0".to_string())
            },
            xcode_status(Some(ToolchainHint::XcodeMissing)),
        );
        let git = statuses.iter().find(|s| s.id == "git").unwrap();
        assert!(git.found, "{path} 是真二进制,CLT 都没装也不该被判为不可用");
        assert!(git.hint.is_none(), "{path} 不该带 xcode 的降级说明");
        // 已装就不该再给「安装」:这把「保留安装」限定在**不可用**那一支,
        // 防止改坏成「任何 git 都给安装」
        assert!(!git.caps.can_install, "{path} 已装,不该有「安装」");
    }
}

#[test]
fn macos_hides_uninstalled_dotnet_and_powershell() {
    // 未安装:macOS 整条不展示,macOS 已安装/其他平台保留
    assert!(hidden_on_platform(Platform::Macos, "dotnet", false));
    assert!(hidden_on_platform(Platform::Macos, "pwsh", false));
    assert!(!hidden_on_platform(Platform::Macos, "dotnet", true));
    assert!(!hidden_on_platform(Platform::Macos, "pwsh", true));
    assert!(!hidden_on_platform(Platform::Windows, "dotnet", false));
    assert!(!hidden_on_platform(Platform::Windows, "pwsh", false));
    assert!(!hidden_on_platform(Platform::Linux, "dotnet", false));
    assert!(!hidden_on_platform(Platform::Linux, "pwsh", false));
    // 其余工具在任何平台都不裁剪
    for id in ["node", "rustup", "cargo", "git", "gh", "glab", "uv", "go"] {
        assert!(!hidden_on_platform(Platform::Macos, id, false), "{id}");
    }
}

#[test]
fn platform_filter_drops_only_missing_desktop_tools() {
    let mut statuses = fake_statuses(&[("dotnet", false), ("pwsh", false), ("node", true)]);
    retain_for_platform(Platform::Macos, &mut statuses);
    assert_eq!(
        statuses.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        vec!["node"]
    );

    let mut statuses = fake_statuses(&[("dotnet", true), ("pwsh", false), ("node", false)]);
    retain_for_platform(Platform::Macos, &mut statuses);
    // 已安装的 .NET 照常展示(给出版本与能力),未安装的 pwsh 与未安装的 node 保留
    assert_eq!(
        statuses.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        vec!["dotnet", "node"]
    );

    let mut statuses = fake_statuses(&[("dotnet", false), ("pwsh", false), ("go", false)]);
    retain_for_platform(Platform::Windows, &mut statuses);
    assert_eq!(
        statuses.len(),
        3,
        "Windows 上未安装的工具仍显示「未检测到」"
    );
}

fn fake_statuses(entries: &[(&str, bool)]) -> Vec<ToolchainStatus> {
    entries
        .iter()
        .map(|(id, found)| ToolchainStatus {
            id: id.to_string(),
            kind: ToolchainKind::Node,
            found: *found,
            version: None,
            path: None,
            source: None,
            versions: Vec::new(),
            account: None,
            hint: None,
            caps: ToolchainCaps {
                can_install: false,
                can_update: false,
                can_uninstall: false,
                can_switch: false,
                can_list_remote: false,
            },
        })
        .collect()
}

// ---- TZD-157 复审 P1/P2:探针有界性与伪值拒绝 ─────────────────────────────

#[cfg(target_os = "macos")]
#[test]
fn shell_probe_is_bounded_when_rc_leaves_background_grandchildren() {
    use std::time::{Duration, Instant};

    // 复现质量工程师的 P1-1:rc 里留后台子孙进程,曾让读管道阶段无限等待
    let home = std::env::temp_dir().join(format!("repomeow-probe-bg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".zshrc"), "( sleep 30 ) &\n").unwrap();
    let started = Instant::now();
    let path = super::process::probe_login_shell_path_with_timeout(
        std::path::Path::new("/bin/zsh"),
        &[("ZDOTDIR", home.to_str().unwrap())],
        Duration::from_secs(2),
    );
    let elapsed = started.elapsed();
    let _ = std::fs::remove_dir_all(&home);
    // 探针把 PATH 写进文件、stdout/stderr 丢弃,没有管道可等:正常在秒级返回
    assert!(
        elapsed < Duration::from_secs(5),
        "登录 shell 探针被后台子孙拖住: {:?}",
        elapsed
    );
    // 真实 PATH 拿到时至少要有 /usr/bin 这类目录;拿不到则必须是明确的失败
    if let Some(path) = path {
        assert!(path.contains("/usr/bin"), "探针结果非真实 PATH: {path}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn shell_probe_ignores_stderr_echo_under_set_x() {
    use std::time::Duration;

    // P1-2:rc 里的 `set -x` 把 printf 命令回显到 stderr。旧实现把 stderr 拼进解析
    // 输入后 rfind 命中回显里的 `%s`,解析出伪值并抑制兜底目录;现在只认探针自己写的文件。
    let home = std::env::temp_dir().join(format!("repomeow-probe-x-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".zshrc"), "set -x\n").unwrap();
    let path = super::process::probe_login_shell_path_with_timeout(
        std::path::Path::new("/bin/zsh"),
        &[("ZDOTDIR", home.to_str().unwrap())],
        Duration::from_secs(5),
    );
    let _ = std::fs::remove_dir_all(&home);
    let path = path.expect("set -x 下仍应拿到真实 PATH(文件里只有 printf 的结果)");
    assert!(!path.contains("%s"), "set -x 回显污染进了 PATH: {path}");
    assert!(!path.contains("REPOMEOW_PATH"), "标记残留进了 PATH: {path}");
    assert!(path.contains("/usr/bin"), "PATH 不完整: {path}");
}

#[test]
fn rejects_fish_style_list_and_space_joined_paths() {
    // 用真实存在的临时目录做「有效路径」样本,断言不依赖 macOS 专有路径
    // (CI 的 Windows job 上 `/usr/bin` 不存在,那里的「有效」只能是本机真实目录)
    let real = std::env::temp_dir();
    let real_text = real.to_string_lossy().into_owned();
    let joined = std::env::join_paths([real.as_path(), real.as_path()])
        .unwrap()
        .to_string_lossy()
        .into_owned();

    // fish 的 $PATH 是列表:两种可能的形态都必须是「判失败」,不能给出伪值
    // 形态一:列表按元素展开,每行一个目录(新实现用 printf '%s\n' $PATH 后拼接,这是有效值)
    assert_eq!(
        super::process::shell_path_from_file(&format!("{real_text}\n{real_text}\n"), true)
            .as_deref(),
        Some(joined.as_str())
    );
    // 形态一之误用:仍用 "$PATH" 逐元素打印,产生多组标记串联 → 判失败
    assert_eq!(
        super::process::shell_path_from_file(
            "REPOMEOW_PATH_BEGIN:/usr/bin:REPOMEOW_PATH_END\n\
             REPOMEOW_PATH_BEGIN:/opt/homebrew/bin:REPOMEOW_PATH_END\n",
            false
        ),
        None
    );
    // 形态二:列表按空格粘连成一个含空格的伪目录 → 判失败(交给兜底目录)
    assert_eq!(
        super::process::shell_path_from_file(
            "REPOMEOW_PATH_BEGIN:/opt/homebrew/bin /usr/bin /bin:REPOMEOW_PATH_END",
            false
        ),
        None
    );
    assert!(!super::process::is_valid_shell_path(
        "/opt/homebrew/bin /usr/bin /bin"
    ));
}

#[test]
fn rejects_pseudo_paths_from_echo_and_relative_entries() {
    // 回显里的 `%s` 伪值:含格式串 → 判失败
    assert!(!super::process::is_valid_shell_path("%s"));
    // 文件里出现多组标记(列表被逐元素展开 / 回显重复)一律判失败,不取其中任意一段
    assert_eq!(
        super::process::parse_shell_path_output(
            "REPOMEOW_PATH_BEGIN:/usr/bin:REPOMEOW_PATH_END\n\
             +printf 'REPOMEOW_PATH_BEGIN:%s:REPOMEOW_PATH_END' ...\n"
        ),
        None
    );
    assert_eq!(
        super::process::parse_shell_path_output(
            "REPOMEOW_PATH_BEGIN:/usr/bin:REPOMEOW_PATH_END\n\
             REPOMEOW_PATH_BEGIN:/opt/homebrew/bin:REPOMEOW_PATH_END\n"
        ),
        None
    );
    // 相对路径不是合法 PATH 段
    assert!(!super::process::is_valid_shell_path("bin:/usr/bin"));
    // 空值与只有分隔符
    assert!(!super::process::is_valid_shell_path(""));
    assert!(!super::process::is_valid_shell_path("::"));
    // 绝对路径但不存在的目录不算有效(兜底目录才是给这种情形的)
    assert!(!super::process::is_valid_shell_path(
        "/repomeow-no-such-dir"
    ));
    // 真实存在的目录才认(与平台无关地用系统临时目录)
    let real = std::env::temp_dir();
    let real_text = real.to_string_lossy().into_owned();
    assert!(super::process::is_valid_shell_path(&real_text));
}

#[cfg(unix)]
#[test]
fn tool_probe_is_bounded_when_child_leaves_pipe_holding_grandchild() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    // 工具自己起后台子孙并立即退出:旧实现会在 wait_with_output 里等管道 EOF
    let dir = std::env::temp_dir().join(format!("repomeow-probe-tool-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("slow-tool");
    std::fs::write(&script, "#!/bin/sh\n( sleep 30 ) &\necho 1.0.0\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let started = Instant::now();
    let result = super::process::run_with_timeout_in(&script, &[], Duration::from_secs(2));
    let elapsed = started.elapsed();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        elapsed < Duration::from_secs(6),
        "工具探测被后台子孙拖住: {:?}",
        elapsed
    );
    // 管道被孙进程持有 → 超时后整组 kill,返回 None(调用方按「探测失败」处理)
    assert!(result.is_none() || result.as_ref().is_some_and(|(ok, _)| *ok));
}

#[cfg(unix)]
#[test]
fn run_with_timeout_still_reports_normal_tool_output() {
    use std::time::Duration;
    // 常规路径不能因为改成进程组 + 伴生线程读取而丢输出
    let (ok, output) = super::process::run_with_timeout_in(
        std::path::Path::new("/bin/sh"),
        &["-c", "echo 2.44.0; echo warn >&2"],
        Duration::from_secs(3),
    )
    .expect("普通子进程应正常返回");
    assert!(ok);
    assert!(output.contains("2.44.0"), "丢失 stdout: {output}");
    assert!(output.contains("warn"), "丢失 stderr: {output}");
}

#[cfg(target_os = "macos")]
#[test]
fn fish_branch_joins_list_path_from_probe_file() {
    use std::os::unix::fs::PermissionsExt;

    // 本机不必装 fish:用一个名为 fish 的 stub 复现「$PATH 是列表」的写文件行为
    let dir = std::env::temp_dir().join(format!("repomeow-fish-stub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stub = dir.join("fish");
    std::fs::write(
        &stub,
        "#!/bin/sh\nprintf '%s\\n' /opt/homebrew/bin /usr/bin /bin > \"$REPOMEOW_PATH_PROBE_FILE\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let path = super::process::probe_login_shell_path(&stub, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    // 列表形态拼回成冒号分隔的 PATH,且通过形态校验(不是伪值)
    assert_eq!(
        path.as_deref(),
        Some("/opt/homebrew/bin:/usr/bin:/bin"),
        "fish 分支未把列表拼回 PATH"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn fish_branch_without_writing_file_falls_back_to_none() {
    use std::os::unix::fs::PermissionsExt;

    // shell 什么都没写(等价于 fish 报错 / 命令失败)→ 必须明确判失败,走兜底目录
    let dir = std::env::temp_dir().join(format!("repomeow-fish-fail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stub = dir.join("fish");
    std::fs::write(&stub, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();

    let path = super::process::probe_login_shell_path(&stub, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(path, None, "空探针结果必须判失败");
}

// ---- TZD-195:#7 brew 作为工具链检测项(HOMEBREW_PREFIX 优先) ────────────────

#[test]
fn brew_is_registered_as_apple_toolchain_with_version_flag() {
    // 复用 `ToolchainKind::Apple`(与 xcode 同分组):不新增 kind,因此
    // `models.rs` / `src/lib/toolchain.ts` / 两处 i18n 的 `groups.*` 都无需同步。
    let brew = TOOLS
        .iter()
        .find(|spec| spec.id == "brew")
        .expect("TOOLS 缺少 brew 检测项");
    assert_eq!(brew.kind, ToolchainKind::Apple);
    // brew 的取版本方式是 `--version`(与 xcode 的 `xcode-select -p` 不同)
    assert_eq!(brew.version_args, ["--version"]);
    // `--version` 应能解析出真实版本:Homebrew 输出首行形如 "Homebrew 4.3.1"
    assert_eq!(extract_semver("Homebrew 4.3.1").as_deref(), Some("4.3.1"));
    assert_eq!(
        extract_semver("Homebrew 7.0.19\n/opt/homebrew/Library/...").as_deref(),
        Some("7.0.19")
    );
}

#[test]
fn brew_caps_expose_update_only() {
    // 只给「更新」:`brew update` 是用户在终端里自己会敲的那条。
    // 装/卸都不提供 —— 装 brew 是官方安装脚本的事,卸 brew 会连带卸掉用它装的全部工具。
    let installed = caps_for("brew", true, Some("brew"), false);
    assert!(installed.can_update);
    assert!(!installed.can_install && !installed.can_uninstall);
    assert!(!installed.can_switch && !installed.can_list_remote);
    // 未检出时不给更新入口(没有可执行文件可跑)
    let missing = caps_for("brew", false, None, false);
    assert!(!missing.can_update);
}

#[test]
fn brew_operation_is_update_only() {
    assert_eq!(
        resolve_op("brew", "update", None, None).unwrap(),
        "brew update"
    );
    for op in [
        "install",
        "uninstall",
        "use",
        "install_version",
        "uninstall_version",
    ] {
        assert!(
            resolve_op("brew", op, None, None).is_err(),
            "brew 不应支持 {op}"
        );
    }
}

#[test]
fn brew_static_candidates_cover_applesilicon_and_intel() {
    use std::path::{Path, PathBuf};

    // 静态 prefix 表是 brew 兜底的唯一来源,两支架构都要在。
    // 断言比 `Path` 而不是拼出的字符串:Windows 上 `Path::join` 用 `\`,
    // 拿字符串对比会在那条 job 上假红(判据 2 的路径语义,含断言侧)。
    let candidates = super::detect::static_brew_candidates(super::detect::HOMEBREW_STATIC_PREFIXES);
    assert_eq!(
        candidates,
        vec![
            Path::new("/opt/homebrew").join("bin").join("brew"),
            Path::new("/usr/local").join("bin").join("brew"),
        ] as Vec<PathBuf>
    );
}

#[test]
fn brew_hit_prefers_homebrew_prefix_over_static_and_path() {
    use std::path::PathBuf;

    let env = PathBuf::from("/Users/x/homebrew/bin/brew");
    let path_hit = PathBuf::from("/opt/homebrew/bin/brew");
    let statics = super::detect::static_brew_candidates(super::detect::HOMEBREW_STATIC_PREFIXES);

    // 环境变量给出的 prefix 排第一 —— 改过 prefix 的用户,静态路径可能只是旧安装残留
    let all = |_: &std::path::Path| true;
    assert_eq!(
        super::detect::brew_hit_with(
            Some(env.clone()),
            Some(path_hit.clone()),
            statics.clone(),
            all
        ),
        Some(env.clone())
    );

    // 环境变量指向的路径不存在:退回 PATH 命中
    let only_path = |candidate: &std::path::Path| candidate == path_hit;
    assert_eq!(
        super::detect::brew_hit_with(
            Some(env),
            Some(path_hit.clone()),
            statics.clone(),
            only_path
        ),
        Some(path_hit)
    );

    // 环境变量与 PATH 都没有:静态 prefix 兜底(此处只有 /opt/homebrew 存在)。
    // 判据用 `Path` 相等,不用字符串比较 —— Windows 的 `Path::join` 用 `\`,
    // 字符串比对会在那条 job 上假红(判据 2 含断言侧)。
    let static_hit = PathBuf::from("/opt/homebrew").join("bin").join("brew");
    let only_static = |candidate: &std::path::Path| candidate == static_hit;
    assert_eq!(
        super::detect::brew_hit_with(None, None, statics, only_static),
        Some(static_hit)
    );
}

/// PATH 那一跳**也必须**过存在性校验,不能靠上游 `cli_hits_on_path` 施舍。
///
/// 这条是评审指出的缺口:此前的实现是 `if path_hit.is_some() { return path_hit }`,
/// 与 doc 的「每一跳都要过这一关」矛盾 —— 现网无缺陷,但判据不由结构兜住。
/// 用「存在性一律为假」的 `exists` 直接喂一个 `path_hit` 即可钉住:
/// 若实现改回不过校验,本用例会返回那个路径而红。
#[test]
fn brew_hit_validates_path_hit_existence_too() {
    use std::path::PathBuf;

    // exists 恒为假:三跳都没有真文件,必须一路回落到 None
    let none = |_: &std::path::Path| false;
    assert_eq!(
        super::detect::brew_hit_with(
            None,
            Some(PathBuf::from("/nonexistent/brew")),
            Vec::new(),
            none
        ),
        None,
        "PATH 那一跳必须与另两跳同一判据:文件不存在就不能算命中"
    );

    // 三跳都有值时,存在性校验要能逐跳生效(只有 PATH 那个真实存在)
    let env = PathBuf::from("/Users/x/homebrew/bin/brew");
    let path_hit = PathBuf::from("/usr/local/bin/brew");
    let only_path = |candidate: &std::path::Path| candidate == path_hit;
    assert_eq!(
        super::detect::brew_hit_with(Some(env), Some(path_hit.clone()), Vec::new(), only_path),
        Some(path_hit),
        "env 不存在、PATH 存在时应命中 PATH"
    );
}

/// 生产接线:**`detect_toolchains_on` 必须把 brew 走 `tool_hits_on_path`**,
/// 而 `tool_hits_on_path("brew")` 必须真的分派到 `brew_hit`。
///
/// 为什么不在本进程里断言:`HOMEBREW_PREFIX` 为空时 `brew_hit()` 与本机
/// `cli_hits_on_path("brew")` **返回同一个路径**(都是 `/opt/homebrew/bin/brew`),
/// 于是「删掉分派」与「换掉接线」两种变异都看不出差别 —— 这是评审实测指出的:
/// 原来那条 e2e 删掉分派照样绿。
///
/// 所以本用例在**子进程**里设一个静态表之外的 `HOMEBREW_PREFIX`,让两套来源
/// 必然不同,再断言生产入口取到的是 env prefix:
/// - 变异 A(`detect_toolchains_on` 改成传 `cli_hits_on_path`)→ 取到 `/opt/homebrew/bin/brew` → 红
/// - 变异 B(`tool_hits_on_path` 删掉 brew 分支)→ 同样取到 `/opt/homebrew/bin/brew` → 红
#[cfg(unix)]
#[test]
fn production_entry_routes_brew_through_homebrew_prefix() {
    use std::os::unix::fs::PermissionsExt;

    const ENV_FLAG: &str = "REPOMEOW_TEST_BREW_PRODUCTION_ENTRY";

    if std::env::var_os(ENV_FLAG).is_none() {
        let dir = std::env::temp_dir().join(format!("repomeow-brew-entry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let brew = dir.join("bin").join("brew");
        std::fs::write(&brew, "#!/bin/sh\necho Homebrew 9.9.9\n").unwrap();
        std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();

        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "commands::toolchain::tests::production_entry_routes_brew_through_homebrew_prefix",
            ])
            .env(ENV_FLAG, "1")
            .env("HOMEBREW_PREFIX", &dir)
            .env("PATH", "")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "子进程用例失败: {stdout}{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }

    let prefix = std::path::PathBuf::from(
        std::env::var("HOMEBREW_PREFIX").expect("外层应传入 HOMEBREW_PREFIX"),
    );
    let expected = prefix.join("bin").join("brew");

    // 前提:两套来源在这台机器上确实不同,否则本用例失去判别力
    let path_only = super::process::cli_hits_on_path("brew");
    assert!(
        !path_only.contains(&expected),
        "前提不成立:PATH 那一跳也命中了 env prefix,用例无判别力: {path_only:?}"
    );

    // 接线 1:`tool_hits_on_path` 的 brew 分支
    assert_eq!(
        super::detect::tool_hits_on_path("brew"),
        vec![expected.clone()],
        "tool_hits_on_path 未把 brew 分派到 brew_hit"
    );
    // 接线 2:生产入口 `detect_toolchains_on` 必须用它
    let statuses = super::detect::detect_toolchains_on(Platform::Macos);
    let brew = statuses
        .iter()
        .find(|status| status.id == "brew")
        .expect("brew 检测项必须存在");
    assert_eq!(
        brew.path.as_deref(),
        Some(expected.to_string_lossy().as_ref()),
        "detect_toolchains_on 没把 brew 走 tool_hits_on_path"
    );
}

#[test]
fn brew_hit_returns_none_when_nothing_exists() {
    use std::path::PathBuf;

    // 三个来源都没有可执行文件:必须报「未检测到」,不能报出一个猜的路径
    let none = |_: &std::path::Path| false;
    let statics = super::detect::static_brew_candidates(super::detect::HOMEBREW_STATIC_PREFIXES);
    assert_eq!(
        super::detect::brew_hit_with(
            Some(PathBuf::from("/Users/x/homebrew/bin/brew")),
            None,
            statics,
            none
        ),
        None
    );
}

#[test]
fn brew_is_hidden_off_macos() {
    // 与 xcode 同口径:只在 macOS 上有意义,其他平台不论 found 整条剔除
    assert!(hidden_on_platform(Platform::Windows, "brew", true));
    assert!(hidden_on_platform(Platform::Linux, "brew", true));
    assert!(hidden_on_platform(Platform::Windows, "brew", false));
    assert!(hidden_on_platform(Platform::Linux, "brew", false));
    // macOS 上始终保留(未安装也要展示「未检测到」,否则用户看不到 brew 是否装了)
    assert!(!hidden_on_platform(Platform::Macos, "brew", false));
    assert!(!hidden_on_platform(Platform::Macos, "brew", true));
}

#[test]
fn brew_is_retained_on_macos_and_dropped_elsewhere() {
    // 整表裁剪的同口径验证:brew 与 xcode 一样,在非 macOS 上被剥掉
    let mut statuses = fake_statuses(&[("brew", false), ("xcode", false), ("node", true)]);
    retain_for_platform(Platform::Windows, &mut statuses);
    assert_eq!(
        statuses.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        vec!["node"]
    );

    let mut statuses = fake_statuses(&[("brew", false), ("xcode", false), ("node", true)]);
    retain_for_platform(Platform::Macos, &mut statuses);
    assert_eq!(
        statuses.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        vec!["brew", "xcode", "node"],
        "macOS 上 brew 未安装也要保留(展示「未检测到」)"
    );
}

#[cfg(unix)]
#[test]
fn brew_source_classification_uses_existing_brew_rules() {
    use std::path::Path;

    // `classify_source` 的既有 brew 识别三处 prefix 都要判成 brew,
    // 非 Homebrew 路径不能被误判(否则更新通道会走错)
    for path in [
        "/opt/homebrew/bin/brew",
        "/usr/local/Cellar/brew/4.3.1/bin/brew",
        "/home/linuxbrew/.linuxbrew/bin/brew",
    ] {
        assert_eq!(classify_source(Path::new(path)), "brew", "{path}");
    }
    // 非标准 prefix(`/Users/x/homebrew`)不在既有规则里 —— 这是已知边界,
    // 来源会报 standalone;固定断言下来,避免以后误以为是回归
    assert_eq!(
        classify_source(Path::new("/Users/x/homebrew/bin/brew")),
        "standalone"
    );
    assert_eq!(classify_source(Path::new("/usr/bin/brew")), "standalone");
    // brew 本体是**真文件**、不是符号链接(TZD-196 实测:`/opt/homebrew/bin/brew`
    // 是 `-rwxr-xr-x`,`Cellar` 里也没有 brew)。这条断言钉住「增量式而非替换式」:
    // 若有人把实现改成「只认 canonicalize 之后的 Cellar」,brew 会从 brew 变
    // standalone,本行即红(上一行的 `/opt/homebrew/bin/brew` 同样会红)。
    assert_eq!(
        classify_source(Path::new("/opt/homebrew/bin/brew")),
        "brew",
        "brew 本体是真文件,解析后仍是自身,必须仍判 brew"
    );

    // `/usr/local/bin/brew` 也是真文件(Homebrew 安装脚本建的),不是指向 Cellar
    // 的链接:即使真机上它存在,`canonicalize` 也只会解析到自身,不属于 Cellar。
    // 所以这条与注入式分支无关,可以固定断言。
    assert_eq!(
        classify_source(Path::new("/usr/local/bin/brew")),
        "standalone",
        "brew 本体是普通文件,不该被解析一跳判成 Cellar 内的 brew"
    );

    // `/usr/local/bin/git` **不能**固定成字符串层面的一个值:在 Intel 上是指向
    // `../Cellar/git/<ver>/bin/git` 的链接 → brew;在 Apple Silicon 上可能根本
    // 不存在(本机即如此)或指向别的落点 → standalone。两支都在下面用注入的
    // resolve 表达(见 `intel_form_relative_cellar_link_needs_canonicalize`)。
}

/// TZD-196 的核心用例:Intel 形态(`/usr/local/bin` 下指向 `../Cellar/...` 的
/// **相对**链接)必须判 `brew`,而这件事**只有规范化**才能成立。
///
/// 全部用临时目录 + 注入的 Cellar 根,与测试机是否装了 brew、是哪个架构无关
/// (不能在 arm64 上造 `/usr/local/bin/git`,那是改系统状态)。
///
/// 三个 resolve 实现形成一条**递增对照**,红点落在正确的一侧:
/// - `read_link` 原样(相对目标)→ `standalone`:证明「直接对 read_link 结果做
///   前缀判断」必然漏判,这也是不能用它的理由;
/// - `read_link` + join 父目录(不规范化)→ `standalone`:`.../bin/../Cellar/...`
///   仍不含绝对 Cellar 前缀,证明「读链接 + 拼回去」也不够;
/// - `canonicalize` → `brew`:只有它把 `..` 消掉。
#[cfg(unix)]
#[test]
fn intel_form_relative_cellar_link_needs_canonicalize() {
    use std::path::{Path, PathBuf};

    let root = std::env::temp_dir().join(format!("repomeow-brew-source-{}", std::process::id()));
    let cellar = root.join("Cellar");
    let bin = root.join("bin");
    std::fs::create_dir_all(cellar.join("git").join("1.0").join("bin")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    // brew 的真实布局:`<prefix>/bin/git` → `../Cellar/git/<ver>/bin/git`(相对)
    let real = cellar.join("git").join("1.0").join("bin").join("git");
    std::fs::write(&real, "").unwrap();
    let link = bin.join("git");
    std::os::unix::fs::symlink(
        Path::new("..")
            .join("Cellar")
            .join("git")
            .join("1.0")
            .join("bin")
            .join("git"),
        &link,
    )
    .unwrap();

    // 注入的 Cellar 根必须是**可直接比对**的绝对形式:macOS 上 `/tmp` 是
    // `/private/tmp` 的符号链接,而 `canonicalize` 会把目标解析成 `/private/tmp/…`,
    // 不先规范化根的话两边永远对不上（这是临时目录特有的形态,生产常量
    // `/opt/homebrew/Cellar`、`/usr/local/Cellar` 不含符号链接）。
    let cellars: Vec<PathBuf> = vec![std::fs::canonicalize(&cellar).unwrap()];
    // ① 真 canon:唯一能判出 brew 的实现
    assert_eq!(
        super::process::classify_source_with(&link, &cellars, |candidate| std::fs::canonicalize(
            candidate
        )
        .ok()),
        "brew",
        "Intel 形态的相对 Cellar 链接必须判 brew"
    );
    // ② read_link 原样:相对目标不含绝对 Cellar 前缀 → 漏判(反证)
    assert_eq!(
        super::process::classify_source_with(&link, &cellars, |candidate| {
            std::fs::read_link(candidate).ok()
        }),
        "standalone",
        "read_link 原样必须判不出 —— 这正是不能用它的理由"
    );
    // ③ read_link + join 父目录(仍不规范化):`bin/../Cellar` 不是以 Cellar 开头 → 仍漏判
    assert_eq!(
        super::process::classify_source_with(&link, &cellars, |candidate| {
            std::fs::read_link(candidate)
                .ok()
                .map(|target| candidate.parent().unwrap().join(target))
        }),
        "standalone",
        "读链接 + 拼父目录仍不足以落到绝对 Cellar"
    );
    // ④ 解析到非 Cellar(OrbStack 那种两跳)→ 仍 standalone,不许给可更新按钮
    let orbstack = root.join("OrbStack.app").join("xbin").join("git");
    std::fs::create_dir_all(orbstack.parent().unwrap()).unwrap();
    std::fs::write(&orbstack, "").unwrap();
    assert_eq!(
        super::process::classify_source_with(&link, &cellars, |_| Some(orbstack.clone())),
        "standalone",
        "解析到非 Cellar 目标不得判 brew"
    );
    // ⑤ 解析失败(断链):回落 standalone
    assert_eq!(
        super::process::classify_source_with(&link, &cellars, |_| None),
        "standalone",
        "目标不存在(断链)必须回落 standalone"
    );
    // ⑥ 反向:非相对链接、字符串就能命中的既有形态不被这条新增判据影响
    assert_eq!(
        super::process::classify_source_with(Path::new("/opt/homebrew/bin/gh"), &cellars, |_| None),
        "brew",
        "第一跳字符串就命中时不该依赖文件系统"
    );
    // ⑦ 断链的真机形态:绝对目标带 Cellar 字样但目标不存在,read_link 会误判成 brew,
    // canonicalize 必须回落 standalone(只测相对/绝对其中一支会漏掉另一支)
    let dangling = bin.join("gone");
    std::os::unix::fs::symlink(cellar.join("gone").join("git"), &dangling).unwrap();
    assert_eq!(
        super::process::classify_source_with(&dangling, &cellars, |candidate| {
            std::fs::canonicalize(candidate).ok()
        }),
        "standalone",
        "绝对目标的断链也必须回落 standalone"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// 薄包装真正的接线两件事:`canonicalize` 这个解析器,以及 `HOMEBREW_CELLAR_ROOTS`
/// 常量的字面值。两者缺一不可。
///
/// 为什么不能只测 `classify_source_with`(上一条用例的做法):它把 `Cellar 根`与
/// `resolve` 都注入,因此**钉不住生产形态本身**。实测把 `classify_source_with_cellars`
/// 里的解析器换成 `read_link`,上一条用例仍 67 passed 全绿 —— 红不红取决于被测代码,
/// 而这一层没被覆盖。
///
/// 本用例只注入 `Cellar 根`(走 `classify_source_with_cellars`,解析器就是生产那个),
/// 所以两个反证都能红:换成 `read_link` → ① 红;常量改错路径 / 少一项 → ② 红。
#[cfg(unix)]
#[test]
fn classify_source_wrapper_pins_canonicalize_and_real_cellars() {
    use std::path::{Path, PathBuf};

    // ① 常量:两个 macOS Cellar 根 + Linux 那条都在(改成错路径或删一项都会红)
    for cellar in [
        "/opt/homebrew/Cellar",
        "/usr/local/Cellar",
        "/home/linuxbrew/.linuxbrew/Cellar",
    ] {
        assert!(
            super::process::HOMEBREW_CELLAR_ROOTS.contains(&cellar),
            "HOMEBREW_CELLAR_ROOTS 缺少 {cellar}"
        );
    }

    // ② 解析器:Intel 形态(`<tmp>/bin/git` → `../Cellar/git/1.0/bin/git`,相对)
    //    在**生产解析器**下必须是 brew。换成 read_link 单跳会判 standalone → 红。
    let root = std::env::temp_dir().join(format!("repomeow-brew-wrapper-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let cellar = root.join("Cellar");
    let bin = root.join("bin");
    std::fs::create_dir_all(cellar.join("git").join("1.0").join("bin")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let real = cellar.join("git").join("1.0").join("bin").join("git");
    std::fs::write(&real, "").unwrap();
    let link = bin.join("git");
    std::os::unix::fs::symlink(
        Path::new("..")
            .join("Cellar")
            .join("git")
            .join("1.0")
            .join("bin")
            .join("git"),
        &link,
    )
    .unwrap();
    // macOS 上 `/tmp` → `/private/tmp`,根必须先规范化才能与被解析的目标对上
    let cellars: Vec<PathBuf> = vec![std::fs::canonicalize(&cellar).unwrap()];
    assert_eq!(
        super::process::classify_source_with_cellars(&link, &cellars),
        "brew",
        "生产解析器必须是 canonicalize(换 read_link 单跳会判 standalone)"
    );

    // ③ 断链(相对目标):目标不存在 → 回落 standalone,不得因解析失败而 panic 或误判
    let dangling = bin.join("rel-dangling");
    std::os::unix::fs::symlink(
        Path::new("..")
            .join("Cellar")
            .join("gone")
            .join("bin")
            .join("git"),
        &dangling,
    )
    .unwrap();
    assert_eq!(
        super::process::classify_source_with_cellars(&dangling, &cellars),
        "standalone",
        "断链必须回落 standalone"
    );

    // ④ 反向:brew 本体是真文件、不是链接 —— 字符串第一跳命中,不许因新增这一跳被判丢
    assert_eq!(
        super::process::classify_source(Path::new("/opt/homebrew/bin/brew")),
        "brew",
        "brew 本体是真文件,解析后仍自身,必须仍判 brew"
    );

    // ⑤ 薄包装**真的用了 `HOMEBREW_CELLAR_ROOTS` 常量**:本机/CI 的 macOS runner 装了
    //    brew 时,`/opt/homebrew/Cellar` 或 `/usr/local/Cellar` 真实存在;在临时目录下
    //    造一个指向该 Cellar 的链接,字符层判不出(是 `<tmp>/bin/x`),只有
    //    「薄包装 + 生产常量 + canonicalize」三者同时对才会判 brew。
    //    把薄包装改成传错根(变异 D,实测)本断言会红 —— 上面两条走的是
    //    `classify_source_with_cellars`,绕过薄包装,钉不住这一跳。
    let real_cellar = ["/opt/homebrew/Cellar", "/usr/local/Cellar"]
        .into_iter()
        .map(Path::new)
        .find(|candidate| candidate.is_dir());
    if let Some(real_cellar) = real_cellar {
        let probe = bin.join("probe-cellar");
        let _ = std::fs::remove_file(&probe);
        std::os::unix::fs::symlink(real_cellar, &probe).unwrap();
        assert_eq!(
            super::process::classify_source(&probe),
            "brew",
            "薄包装必须把 HOMEBREW_CELLAR_ROOTS 传给判据({})",
            real_cellar.display()
        );
        let _ = std::fs::remove_file(&probe);
    }

    let _ = std::fs::remove_dir_all(&root);
}

/// `HOMEBREW_PREFIX` 真的压过静态 `/opt/homebrew` 与 PATH —— 不是只在纯函数里成立。
///
/// 必须在子进程里跑:要设全局 `HOMEBREW_PREFIX` 并把 `PATH` 清空,两者都会污染
/// 同进程的其他用例(与 `process::probe_tests` 的 macOS PATH 用例同一套路)。
///
/// 这条用例的价值在于**本机的 `/opt/homebrew/bin/brew` 是真实存在的**:
/// 若实现里静态 prefix 排在 env 之前,断言会拿到 `/opt/homebrew/bin/brew` 而红。
/// 纯函数用例做不到这点——它把三个来源都当成参数,证明不了生产代码的取值顺序。
///
/// **它钉不住的东西(评审指出,已实测确认)**:把 `tool_hits_on_path` 的 brew 分派
/// 删掉、退回纯 PATH 查找,本用例**照样绿** —— env 那一跳先赢,而 PATH 那一跳在
/// 这台机器上也命中(见上,与进程 PATH 无关),两者分不开。
///
/// 钉住接线的是 `production_entry_routes_brew_through_homebrew_prefix`。
/// **注意不要用「注入 `hits`」的做法去补这一跳**:`detect_toolchains_with` 的注入
/// 会直接替换掉命中来源,因此绕过了 `tool_hits_on_path`,删掉分派照样绿 ——
/// 我在写那条用例时先试的正是注入,实测抓不住才改成子进程 e2e。
#[cfg(unix)]
#[test]
fn homebrew_prefix_wins_over_real_static_install() {
    use std::os::unix::fs::PermissionsExt;

    const ENV_FLAG: &str = "REPOMEOW_TEST_BREW_PREFIX_PRIORITY";

    if std::env::var_os(ENV_FLAG).is_none() {
        // 外层:造一个「非标准 prefix」的 brew(Shell 脚本即可),再以子进程跑本用例
        let dir = std::env::temp_dir().join(format!("repomeow-brew-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let brew = dir.join("bin").join("brew");
        std::fs::write(&brew, "#!/bin/sh\necho Homebrew 9.9.9\n").unwrap();
        std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();

        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "commands::toolchain::tests::homebrew_prefix_wins_over_real_static_install",
            ])
            .env(ENV_FLAG, "1")
            .env("HOMEBREW_PREFIX", &dir)
            // `PATH` 置空**不等于**「PATH 那一跳找不到 brew」:macOS 的
            // `probe_search_dirs()` 先取 `cached_login_shell_path()`,与进程 PATH 无关,
            // 所以这台的 `cli_hits_on_path("brew")` 仍返回 `/opt/homebrew/bin/brew`
            // (实测确认)。置空只是把「继承 PATH」这一半排除掉。
            .env("PATH", "")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "子进程用例失败: {stdout}{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }

    // 内层:真实环境里只设了 HOMEBREW_PREFIX 与空 PATH
    let prefix = std::env::var("HOMEBREW_PREFIX").expect("外层应传入 HOMEBREW_PREFIX");
    let hit = super::detect::brew_hit().expect("非标准 prefix 下的 brew 应能被检出");
    assert_eq!(
        hit,
        std::path::Path::new(&prefix).join("bin").join("brew"),
        "HOMEBREW_PREFIX 必须优先于静态 /opt/homebrew 与 PATH"
    );
    // 来源:非标准 prefix 会落到 standalone(既有 `classify_source` 的已知边界),
    // 不影响「能找到」这件事,固定断言下来避免以后误判为回归
    assert_eq!(classify_source(&hit), "standalone");
}

/// 真机证据:直接跑生产函数 `detect_toolchains_on`,把 brew 那一行的真实结果打出来。
/// 这个用例**不设任何断言**(本机装了 brew、CI runner 没装,断言必然随机器漂移),
/// 只用 `--nocapture` 观察;它就是「arm64 真机验证一次」这条验收的取证手段。
#[cfg(target_os = "macos")]
#[test]
fn reports_real_brew_detection_on_this_machine() {
    let statuses = super::detect::detect_toolchains_on(Platform::Macos);
    let brew = statuses
        .iter()
        .find(|status| status.id == "brew")
        .expect("macOS 上 brew 检测项必须存在(未安装也要保留一行)");
    eprintln!(
        "brew: found={} version={:?} path={:?} source={:?} can_update={}",
        brew.found, brew.version, brew.path, brew.source, brew.caps.can_update
    );
    let arch = std::process::Command::new("uname").arg("-m").output();
    eprintln!(
        "uname -m: {:?}",
        arch.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    );
    // found 与 path 的一致性:found 必须有路径,反之亦然(两处都由同一个 hit 派生)
    assert_eq!(brew.found, brew.path.is_some());
    // 更新能力必须跟着 found 走
    assert_eq!(brew.caps.can_update, brew.found);
}

// ---- 更新检测:「有更新 / 已最新 / 检测失败」三条路径都得钉住 -------------------
//
// 三条路径的判据是**三态彼此可分**,而不是「调用了某个函数」:远端结果作为参数
// 注入,所以这些用例与测试机装没装、有没有网无关。

#[test]
fn update_verdict_reports_available_up_to_date_and_failed() {
    use super::remote_latest::Verdict;

    // 有更新:远端 1.39.0 > 本地 1.38.0,且要带上目标版本(前端才能显示「当前 → 最新」)
    assert_eq!(
        evaluate(Some("1.38.0"), Some("1.39.0".to_string())),
        Verdict::Available(Some("1.39.0".to_string()))
    );
    // 已最新:同版本(写法差异不算更新,缺段按 0)
    assert_eq!(
        evaluate(Some("22.11"), Some("22.11.0".to_string())),
        Verdict::UpToDate
    );
    // 本地比远端新(用户手动拉过 main):不能说「有更新」
    assert_eq!(
        evaluate(Some("1.40.0"), Some("1.39.0".to_string())),
        Verdict::UpToDate
    );
    // 检测失败:远端查询没有结果 → Failed(不是「已最新」)
    assert_eq!(evaluate(Some("1.38.0"), None), Verdict::Failed);
    // 远端有结果但本地版本未知:无从比较,不猜结论
    assert_eq!(evaluate(None, Some("1.39.0".to_string())), Verdict::NoChannel);
}

#[test]
fn update_verdict_only_claims_updates_for_real_version_bumps() {
    // 预发布后缀不参与比较:同号正式版与 rc 视为同版本
    // (「最新版里不取预发布」由各来源的解析函数负责,见 node 索引用例)
    assert!(!is_newer("1.39.0-rc1", "1.39.0"));
    assert!(!is_newer("v1.2.3", "1.2.3"));
    assert!(is_newer("v1.2.4", "1.2.3"));
    // 大版本领先就是「有更新」,与 node/go 的版本线无关(是否值得升是用的事)
    assert!(is_newer("25.0.0", "22.11.0"));
    // 无法解析成数字的版本串不参与比较
    assert!(!is_newer("stable", "22.11.0"));
}

#[test]
fn node_index_skips_prereleases() {
    let body = r#"[
      {"version":"v27.0.0-alpha.0.2.0","date":"2026-11-25","lts":false},
      {"version":"v26.15.0","date":"2026-11-20","lts":"Krypton"},
      {"version":"v26.14.0","date":"2026-10-01","lts":"Krypton"}
    ]"#;
    assert_eq!(node_latest_from_index(body), Some("26.15.0".to_string()));
    assert_eq!(node_latest_from_index("not json"), None);
}

#[test]
fn go_download_index_needs_stable_flag() {
    let body = r#"[
      {"version":"go1.28.0-rc1","stable":false},
      {"version":"go1.27.5","stable":true}
    ]"#;
    assert_eq!(go_latest_from_dl(body), Some("1.27.5".to_string()));
}

#[test]
fn dotnet_release_index_picks_highest_sdk() {
    let body = r#"{"releases-index":[
      {"channel-version":"11.0","latest-sdk":"11.0.101"},
      {"channel-version":"10.0","latest-sdk":"10.0.405"},
      {"channel-version":"8.0","latest-sdk":"8.0.428"}
    ]}"#;
    assert_eq!(dotnet_latest_sdk(body), Some("11.0.101".to_string()));
}

#[test]
fn github_release_redirect_yields_tag_even_after_rename_hop() {
    // 正常一跳(绝对 Location)
    assert_eq!(
        tag_for_test("https://github.com/Schniz/fnm/releases/tag/v1.39.0"),
        Some("1.39.0".to_string())
    );
    // 改名仓库先 301 到规范名,再由下一跳给出 tag:相对 Location 也要能解析
    let canonical = resolve_location(
        "https://github.com/CoreyButler/nvm-windows/releases/latest",
        "https://github.com/nvm-windows/nvm/releases/latest",
    );
    assert_eq!(canonical, "https://github.com/nvm-windows/nvm/releases/latest");
    let relative = resolve_location(
        "https://github.com/nvm-windows/nvm/releases/latest",
        "/nvm-windows/nvm/releases/tag/v2.0.1",
    );
    assert_eq!(relative, "https://github.com/nvm-windows/nvm/releases/tag/v2.0.1");
    assert_eq!(tag_for_test(&relative), Some("2.0.1".to_string()));
    // 没有 tag 的跳转(有的仓库只跳 /releases 页)不得瞎猜
    assert_eq!(tag_for_test("https://github.com/git/git/releases"), None);
}

#[test]
fn remote_source_table_covers_page_items_and_keeps_known_gaps() {
    // 页面里每一行都该有结论来源:包管理器通道,或这里的远端元数据通道
    for tool in [
        "node", "go", "dotnet", "vp", "brew", "uv", "fnm", "nvm", "gh", "glab", "pwsh",
    ] {
        assert!(has_source(tool), "{tool} 缺远端版本来源");
    }
    // 明确没有远端通道的三类:git(CLT/发行版管理)、rustup 系(以 rustup check 为准)、
    // xcode(只能走 App Store 更新)—— 记为 unknown 而不是伪造结论
    for tool in ["git", "rustup", "rustc", "cargo", "xcode"] {
        assert!(!has_source(tool), "{tool} 不该有远端兜底通道");
    }
}

#[cfg(not(windows))]
#[test]
fn brew_outdated_verbose_parses_current_to_latest() {
    use super::remote_latest::Verdict;

    // 有更新时 brew 的退出码是 1(实测),输出不能因为「命令失败」被丢掉
    assert_eq!(
        parse_brew_outdated("go (1.27.4) < 1.27.5\n", false),
        Verdict::Available(Some("1.27.5".to_string()))
    );
    // rebuild 形态(`!=`)同样给出目标版本
    assert_eq!(
        parse_brew_outdated("wailbrew (0.15.0) != 0.15.3\n", false),
        Verdict::Available(Some("0.15.3".to_string()))
    );
    // cask 的逗号修订号只取前半段
    assert_eq!(
        parse_brew_outdated("dotnet-sdk (10.0.101) < 10.0.102,10.0.102\n", false),
        Verdict::Available(Some("10.0.102".to_string()))
    );
    // 无输出 + 成功 = 已是最新
    assert_eq!(parse_brew_outdated("", true), Verdict::UpToDate);
    assert_eq!(parse_brew_outdated("  \n", true), Verdict::UpToDate);
    // 无输出但命令失败(brew 起不来/超时)= 检测失败
    assert_eq!(parse_brew_outdated("", false), Verdict::Failed);
    // 有输出但只是 brew 的报错行 = 检测失败(不得当成「有更新」)
    assert_eq!(
        parse_brew_outdated("Error: No available formula with the name \"nope\".\n", false),
        Verdict::Failed
    );
}

// TZD-226 / D2(质量工程师复验):「重试」必须真的重查,不能被 30 秒的失败缓存挡住。
// 缓存复用规则是纯函数,所以这条判据可以脱离网络钉住:
//   - 失败结果 + 显式 refresh  => 不复用(必须发请求)
//   - 失败结果 + 普通刷新       => 30 秒内复用(避免面板来回切换时反复打远端)
//   - 失败结果超过 30 秒        => 无论是否 refresh 都重查
//   - 成功结果 30 分钟内        => 一直复用(远端版本不会秒变,refresh 也不重复打)
#[test]
fn failed_remote_result_is_not_reused_on_explicit_retry() {
    use std::time::Duration;

    // 刚失败、用户点「重试」:不复用缓存(= 会真的再查一次)
    assert!(!should_reuse(None, Duration::from_millis(0), true));
    // 刚失败、非显式刷新(面板重开):复用 30 秒内的失败结果
    assert!(should_reuse(None, Duration::from_millis(0), false));
    // 失败结果过了失败 TTL:即使不 refresh 也要重查
    assert!(!should_reuse(None, Duration::from_secs(31), false));
    // 成功结果:30 分钟内复用,refresh 也不额外打远端
    assert!(should_reuse(Some("1.39.0"), Duration::from_secs(29 * 60), true));
    assert!(should_reuse(Some("1.39.0"), Duration::from_secs(29 * 60), false));
    // 成功结果过期:重查
    assert!(!should_reuse(Some("1.39.0"), Duration::from_secs(31 * 60), false));
}

#[test]
fn glab_operations_use_the_gitlab_cli_package() {
    assert_eq!(resolve_op("glab", "login", None, None).unwrap(), "glab auth login");
    let install = resolve_op("glab", "install", None, None).unwrap();
    if cfg!(windows) {
        assert_eq!(install, "winget install --id GLab.GLab -e");
    } else if cfg!(target_os = "macos") {
        assert_eq!(install, "brew install glab");
        assert_eq!(
            resolve_op("glab", "update", None, Some("brew")).unwrap(),
            "brew upgrade glab"
        );
    } else {
        assert_eq!(install, "sudo apt-get install -y glab");
    }
    assert!(resolve_op("git", "login", None, None).is_err());
}
