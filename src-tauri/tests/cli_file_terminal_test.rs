//! `repomeow-cli` 子进程集成测试:file save 乐观锁/stdin 上限、pin 条件必填、service 参数错误码。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct TestEnv {
    root: PathBuf,
    project: PathBuf,
}

impl TestEnv {
    fn new(label: &str) -> Self {
        let unique = format!(
            "repomeow-cli-it-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(unique);
        let data = base.join("data");
        let project = base.join("project");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        let project = project.canonicalize().unwrap();
        let env = Self {
            root: base,
            project,
        };
        let out = env.run(
            &["project", "add", "-p", &env.project_str(), "--name", "demo"],
            b"",
        );
        assert!(
            out.status.success(),
            "project add failed: {:?}",
            stderr_json(&out)
        );
        env
    }

    fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    fn project_str(&self) -> String {
        self.project.to_string_lossy().into_owned()
    }

    fn run(&self, args: &[&str], stdin: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
            .args(args)
            .env("REPOMEOW_DATA_DIR", self.data_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn repomeow-cli");
        if !stdin.is_empty() {
            child.stdin.take().unwrap().write_all(stdin).unwrap();
        } else {
            drop(child.stdin.take());
        }
        child.wait_with_output().expect("wait repomeow-cli")
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn stderr_json(out: &Output) -> serde_json::Value {
    let raw = String::from_utf8_lossy(&out.stderr);
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("invalid stderr JSON ({e}): {raw}"))
}

fn assert_error(out: &Output, code: &str, exit: i32) -> serde_json::Value {
    assert_eq!(
        out.status.code(),
        Some(exit),
        "expected exit {exit} for {code}, stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty(), "failure must not write stdout");
    let value = stderr_json(out);
    assert_eq!(value["code"], code, "stderr: {value}");
    value
}

fn save_args(env: &TestEnv, rel: &str, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "file".to_string(),
        "save".to_string(),
        "-p".to_string(),
        env.project_str(),
        "--path".to_string(),
        rel.to_string(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    args
}

fn run_save(env: &TestEnv, rel: &str, extra: &[&str], stdin: &[u8]) -> Output {
    let args = save_args(env, rel, extra);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    env.run(&refs, stdin)
}

#[test]
fn file_save_stdin_boundary_and_bom_behavior() {
    let env = TestEnv::new("stdin-limit");
    let exact = vec![b'a'; 512 * 1024];
    let out = run_save(&env, "exact.bin", &["--stdin"], &exact);
    assert!(out.status.success(), "{:?}", stderr_json(&out));
    assert_eq!(
        std::fs::metadata(env.project.join("exact.bin"))
            .unwrap()
            .len(),
        512 * 1024
    );

    let over = vec![b'b'; 512 * 1024 + 1];
    assert_error(
        &run_save(&env, "exact.bin", &["--stdin"], &over),
        "invalid_arguments",
        2,
    );
    assert_eq!(
        std::fs::read(env.project.join("exact.bin")).unwrap(),
        exact,
        "over-limit stdin must not touch original file"
    );

    // 底座 read_stdin_limited 会剥离一个 UTF-8 BOM(已在 --help 与 notes 注明)
    let out = run_save(&env, "bom.txt", &["--stdin"], b"\xef\xbb\xbfhello");
    assert!(out.status.success());
    assert_eq!(
        std::fs::read_to_string(env.project.join("bom.txt")).unwrap(),
        "hello"
    );
}

#[test]
fn file_save_source_exclusion_and_content_file_limit() {
    let env = TestEnv::new("source-conflict");
    let file_path = env.project.join("source.txt");
    std::fs::write(&file_path, "from-file").unwrap();
    let file_arg = file_path.to_string_lossy().into_owned();

    for pair in [
        vec!["--content", "a", "--content-file", file_arg.as_str()],
        vec!["--content", "a", "--stdin"],
        vec!["--content-file", file_arg.as_str(), "--stdin"],
    ] {
        assert_error(
            &run_save(&env, "target.txt", &pair, b"stdin"),
            "invalid_arguments",
            2,
        );
    }
    assert_error(
        &run_save(&env, "target.txt", &[], b""),
        "invalid_arguments",
        2,
    );
    assert!(!env.project.join("target.txt").exists());

    // --content-file 超限 / 目录 / 非 UTF-8 都在预读阶段报 invalid_arguments(2)
    let big_path = env.root.join("big.txt");
    std::fs::write(&big_path, vec![b'x'; 512 * 1024 + 1]).unwrap();
    std::fs::write(&file_path, "original").unwrap();
    assert_error(
        &run_save(
            &env,
            "source.txt",
            &["--content-file", &big_path.to_string_lossy()],
            b"",
        ),
        "invalid_arguments",
        2,
    );
    assert_eq!(std::fs::read_to_string(&file_path).unwrap(), "original");

    assert_error(
        &run_save(
            &env,
            "source.txt",
            &["--content-file", &env.project_str()],
            b"",
        ),
        "invalid_arguments",
        2,
    );
    let bad_utf8 = env.root.join("bad.bin");
    std::fs::write(&bad_utf8, [0xff, 0xfe]).unwrap();
    assert_error(
        &run_save(
            &env,
            "source.txt",
            &["--content-file", &bad_utf8.to_string_lossy()],
            b"",
        ),
        "invalid_arguments",
        2,
    );

    assert!(
        run_save(&env, "source.txt", &["--content-file", &file_arg], b"")
            .status
            .success()
    );
}

#[test]
fn file_save_optimistic_lock_success_and_conflict() {
    let env = TestEnv::new("expected");
    let target = env.project.join("note.txt");
    std::fs::write(&target, "original").unwrap();

    let out = run_save(
        &env,
        "note.txt",
        &["--content", "v2", "--expected-content", "original"],
        b"",
    );
    assert!(out.status.success(), "{:?}", stderr_json(&out));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "v2");

    // 期望不匹配:save_source_changed 业务错误退出 1,原文件不变
    assert_error(
        &run_save(
            &env,
            "note.txt",
            &["--content", "v3", "--expected-content", "original"],
            b"",
        ),
        "save_source_changed",
        1,
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "v2");

    let expected_file = env.root.join("expected.txt");
    std::fs::write(&expected_file, "v2").unwrap();
    assert!(run_save(
        &env,
        "note.txt",
        &[
            "--stdin",
            "--expected-file",
            &expected_file.to_string_lossy()
        ],
        b"v3",
    )
    .status
    .success());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "v3");

    std::fs::write(&expected_file, "stale").unwrap();
    assert_error(
        &run_save(
            &env,
            "note.txt",
            &[
                "--content",
                "v4",
                "--expected-file",
                &expected_file.to_string_lossy(),
            ],
            b"",
        ),
        "save_source_changed",
        1,
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "v3");

    assert_error(
        &run_save(
            &env,
            "note.txt",
            &[
                "--content",
                "v4",
                "--expected-content",
                "v3",
                "--expected-file",
                &expected_file.to_string_lossy(),
            ],
            b"",
        ),
        "invalid_arguments",
        2,
    );

    let big_expected = env.root.join("big-expected.txt");
    std::fs::write(&big_expected, vec![b'v'; 512 * 1024 + 1]).unwrap();
    assert_error(
        &run_save(
            &env,
            "note.txt",
            &[
                "--content",
                "v4",
                "--expected-file",
                &big_expected.to_string_lossy(),
            ],
            b"",
        ),
        "invalid_arguments",
        2,
    );
}

#[test]
fn pin_set_precheck_and_unpin_compatibility() {
    let env = TestEnv::new("pin");
    let proj = env.project_str();
    let base = [
        "pin",
        "set",
        "-p",
        proj.as_str(),
        "--kind",
        "packageScript",
        "--target-key",
        ".\ndev",
    ];

    for extra in [
        vec![],
        vec!["--label", "dev"],
        vec!["--command", "pnpm dev"],
        vec!["--label", " ", "--command", "pnpm dev"],
    ] {
        let mut args = base.to_vec();
        args.push("--pinned");
        args.push("true");
        args.extend(extra);
        let value = assert_error(&env.run(&args, b""), "invalid_arguments", 2);
        assert!(value["message"].as_str().unwrap().contains("--label"));
        assert!(value["message"].as_str().unwrap().contains("--command"));
    }

    let mut ok_args = base.to_vec();
    ok_args.extend([
        "--pinned",
        "true",
        "--label",
        "dev",
        "--command",
        "pnpm dev",
    ]);
    assert!(env.run(&ok_args, b"").status.success());

    let mut off_args = base.to_vec();
    off_args.extend(["--pinned", "false"]);
    assert!(env.run(&off_args, b"").status.success());
}

#[test]
fn service_resize_rename_input_error_contracts() {
    let env = TestEnv::new("service");
    assert_error(
        &env.run(
            &[
                "service", "resize", "--id", "999999", "--cols", "0", "--rows", "24",
            ],
            b"",
        ),
        "invalid_arguments",
        2,
    );
    assert_error(
        &env.run(
            &[
                "service", "resize", "--id", "999999", "--cols", "80", "--rows", "1001",
            ],
            b"",
        ),
        "invalid_arguments",
        2,
    );
    assert_error(
        &env.run(
            &[
                "service", "resize", "--id", "999999", "--cols", "80", "--rows", "24",
            ],
            b"",
        ),
        "service_not_found",
        1,
    );
    assert_error(
        &env.run(
            &["service", "rename", "--id", "999999", "--name", "   "],
            b"",
        ),
        "invalid_arguments",
        2,
    );
    assert_error(
        &env.run(
            &["service", "rename", "--id", "999999", "--name", "dev"],
            b"",
        ),
        "service_not_found",
        1,
    );
    assert_error(
        &env.run(&["service", "input", "--id", "999999", "--text", "hi"], b""),
        "service_not_found",
        1,
    );

    let help = env.run(&["file", "save", "--help"], b"");
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    for flag in ["--stdin", "--expected-content", "--expected-file"] {
        assert!(text.contains(flag), "--help missing {flag}:\n{text}");
    }
}
