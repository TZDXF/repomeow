//! CLI 子进程集成测试:settings / jdk / toolchain 组。
//! 所有进程均强制设置独立临时 REPOMEOW_DATA_DIR,绝不触碰真实 ~/.repomeow。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

fn temp_root(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "repomeow-cli-e2e-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
        .args(args)
        .env("REPOMEOW_DATA_DIR", root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn repomeow-cli")
}

fn run_cli_with_stdin(root: &Path, args: &[&str], stdin_text: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
        .args(args)
        .env("REPOMEOW_DATA_DIR", root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn repomeow-cli");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_text.as_bytes())
        .unwrap();
    child.wait_with_output().expect("wait repomeow-cli")
}

#[test]
fn settings_roundtrip_is_isolated_and_preserves_unknown_disk_keys() {
    let root = temp_root("roundtrip");
    let _guard = TempDirGuard(root.clone());

    // 预置 plugin-store 风格的扁平 JSON(含非白名单键)验证合并不丢其它键
    fs::write(
        root.join("settings.json"),
        r#"{"language":"zh-CN","customOpenWith":"[]","wikiAutoUpdate":"false"}"#,
    )
    .unwrap();

    let out = run_cli(
        &root,
        &[
            "settings",
            "set",
            "--patch",
            r#"{"language":"en-US","wikiAutoUpdate":true,"aiConcurrency":4,"jdkSettings":{"jdkList":[{"id":"j21","name":"JDK 21","path":"/opt/jdk-21"}],"defaultJdkId":"j21","projectJdkMap":{"7":"j21"}}}"#,
        ],
    );
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    let written: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(written["language"], "en-US");
    assert_eq!(written["wikiAutoUpdate"], true);
    assert_eq!(written["aiConcurrency"], 4);

    // 磁盘文件落在临时 REPOMEOW_DATA_DIR/settings.json,格式与前端既有字符串 bool 约定一致
    let raw_text = fs::read_to_string(root.join("settings.json")).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&raw_text).unwrap();
    assert_eq!(raw["language"], "en-US");
    assert_eq!(raw["wikiAutoUpdate"], "true");
    assert_eq!(raw["aiConcurrency"], "4");
    assert_eq!(raw["customOpenWith"], "[]");

    let revisions: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("cli-revisions.json")).unwrap())
            .unwrap();
    assert!(revisions.get("settings").is_some());

    let get = run_cli(
        &root,
        &[
            "settings",
            "get",
            "--keys",
            "language,wikiAutoUpdate,jdkSettings",
        ],
    );
    assert!(get.status.success());
    let got: serde_json::Value = serde_json::from_slice(&get.stdout).unwrap();
    let keys: Vec<&str> = got
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys.len(), 3);
    assert_eq!(got["language"], "en-US");
    assert_eq!(got["jdkSettings"]["defaultJdkId"], "j21");
}

#[test]
fn invalid_patch_is_all_or_nothing_exit_2_and_stdin_works() {
    let root = temp_root("invalid");
    let _guard = TempDirGuard(root.clone());

    for bad_args in [
        vec![
            "settings",
            "set",
            "--patch",
            r#"{"language":"en-US","bogusKey":true}"#,
        ],
        vec![
            "settings",
            "set",
            "--patch",
            r#"{"language":"en-US","wikiAutoUpdate":"yes"}"#,
        ],
        vec!["settings", "get", "--keys", "apiKey"],
    ] {
        let out = run_cli(&root, &bad_args);
        assert_eq!(out.status.code(), Some(2), "{bad_args:?}");
        assert!(out.stdout.is_empty());
        let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(err["code"], "invalid_arguments");
        assert!(!root.join("settings.json").exists());
    }

    // stdin 超限也在拿锁前失败
    let huge = format!(
        "{{\"language\":\"en-US\",\"pad\":\"{}\"}}",
        "x".repeat(70 * 1024)
    );
    let too_big = run_cli_with_stdin(&root, &["settings", "set", "--stdin"], &huge);
    assert_eq!(too_big.status.code(), Some(2));

    let ok = run_cli_with_stdin(
        &root,
        &["settings", "set", "--stdin"],
        "\u{feff}{\"terminal\":\"powershell\",\"developerMode\":true}",
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(value["terminal"], "powershell");
    assert_eq!(value["developerMode"], true);
}

#[test]
fn concurrent_file_reads_never_observe_torn_settings_json() {
    let root = temp_root("torn");
    let _guard = TempDirGuard(root.clone());
    assert!(run_cli(
        &root,
        &["settings", "set", "--patch", r#"{"language":"zh-CN"}"#]
    )
    .status
    .success());
    let settings_path = root.join("settings.json");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_reader = stop.clone();
    let reader = std::thread::spawn(move || {
        while !stop_reader.load(Ordering::Relaxed) {
            let bytes = fs::read(&settings_path).unwrap();
            let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(parsed.get("language").is_some());
        }
    });
    for i in 0..12 {
        let patch = format!(
            r#"{{"language":"{}","aiConcurrency":{}}}"#,
            if i % 2 == 0 { "en-US" } else { "zh-CN" },
            (i % 5) + 1
        );
        let out = run_cli(&root, &["settings", "set", "--patch", &patch]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    stop.store(true, Ordering::Relaxed);
    reader.join().unwrap();
}

#[test]
fn jdk_list_and_toolchain_readonly_commands_return_valid_json() {
    let root = temp_root("probes");
    let _guard = TempDirGuard(root.clone());
    assert!(run_cli(
        &root,
        &["settings", "set", "--patch", r#"{"jdkSettings":{"jdkList":[{"id":"custom-1","name":"My JDK","path":"/nonexistent/custom-jdk"}],"defaultJdkId":"custom-1"}}"#],
    )
    .status
    .success());

    let jdk_list = run_cli(&root, &["jdk", "list"]);
    assert!(
        jdk_list.status.success(),
        "{}",
        String::from_utf8_lossy(&jdk_list.stderr)
    );
    let jdk_json: serde_json::Value = serde_json::from_slice(&jdk_list.stdout).unwrap();
    assert_eq!(jdk_json["defaultJdkId"], "custom-1");
    assert_eq!(jdk_json["configured"][0]["id"], "custom-1");
    assert!(jdk_json["detected"].is_array());
    assert!(jdk_json["items"].is_array());

    let jdk_flag = run_cli(&root, &["jdk", "list", "--detected"]);
    assert!(jdk_flag.status.success());
    let flag_json: serde_json::Value = serde_json::from_slice(&jdk_flag.stdout).unwrap();
    assert!(flag_json["detected"].is_array());

    let toolchain = run_cli(&root, &["toolchain", "list"]);
    assert!(
        toolchain.status.success(),
        "{}",
        String::from_utf8_lossy(&toolchain.stderr)
    );
    let tc_json: serde_json::Value = serde_json::from_slice(&toolchain.stdout).unwrap();
    assert!(tc_json["tools"].is_array());
    assert!(tc_json["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == "rustc" || t["id"] == "node" || t["id"] == "git"));

    let bad_tool = run_cli(
        &root,
        &["toolchain", "check-update", "--tool", "not-a-tool"],
    );
    assert_eq!(bad_tool.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bad_tool.stderr).unwrap()["code"],
        "invalid_arguments"
    );
}
