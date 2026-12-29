//! CLI 报告 / Hook 无头 / 调度无头子进程集成测试。
//! 所有测试使用临时 REPOMEOW_DATA_DIR、临时 Git 仓库和 127.0.0.1 随机端口 mock server。

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct TestEnv {
    root: PathBuf,
    repo: PathBuf,
}

impl TestEnv {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "repomeow-cli-p-{tag}-{}-{}",
            std::process::id(),
            chrono::Local::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
        ));
        let root = base.join("data");
        let repo = base.join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&repo).unwrap();
        run_ok(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(&repo)
                .output()
                .unwrap(),
        );
        fs::write(repo.join("README.md"), "hello\n").unwrap();
        run_ok(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Tester",
                    "-c",
                    "user.email=tester@example.com",
                    "add",
                    "README.md",
                ])
                .current_dir(&repo)
                .output()
                .unwrap(),
        );
        let today = today();
        run_ok(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Tester",
                    "-c",
                    "user.email=tester@example.com",
                    "commit",
                    "-q",
                    "--date",
                    &format!("{today}T12:00:00"),
                    "-m",
                    "feat: initial report commit",
                ])
                .current_dir(&repo)
                .output()
                .unwrap(),
        );
        Self { root, repo }
    }

    fn repo_str(&self) -> &str {
        self.repo.to_str().unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
            .args(args)
            .env("REPOMEOW_DATA_DIR", &self.root)
            .stdin(Stdio::null())
            .output()
            .expect("spawn repomeow-cli")
    }

    fn run_stdin(&self, args: &[&str], input: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
            .args(args)
            .env("REPOMEOW_DATA_DIR", &self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn repomeow-cli");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn ok_json(&self, args: &[&str]) -> serde_json::Value {
        parse_ok(self.run(args))
    }

    fn add_project(&self) -> i64 {
        let p = self.repo_str().to_string();
        let v = self.ok_json(&["project", "add", "-p", &p]);
        v["id"].as_i64().expect("project id")
    }

    fn db_count(&self, sql: &str) -> i64 {
        let conn = rusqlite::Connection::open(self.root.join("projects.db")).unwrap();
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        if let Some(parent) = self.root.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn run_ok(out: Output) {
    assert!(
        out.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn parse_ok(out: Output) -> serde_json::Value {
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("stdout JSON")
}

fn err_code(out: &Output) -> (i32, String) {
    let code = out.status.code().unwrap_or(-1);
    assert!(
        out.stdout.is_empty(),
        "失败时 stdout 应为空: {:?}",
        out.stdout
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    let json_line = stderr
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .expect("stderr contains JSON error");
    let v: serde_json::Value = serde_json::from_str(json_line).expect("stderr JSON");
    (code, v["code"].as_str().unwrap_or_default().to_string())
}

struct MockHttp {
    url: String,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockHttp {
    fn start(response_body: String, content_type: &str) -> Self {
        let content_type = content_type.to_string();
        Self::start_with_callback(move |_| (response_body.clone(), content_type.clone(), 200))
    }

    fn start_with_callback<F>(f: F) -> Self
    where
        F: Fn(&str) -> (String, String, u16) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_t = hits.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_t.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 4096];
                        loop {
                            match stream.read(&mut chunk) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&chunk[..n]);
                                    if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                                        let headers =
                                            String::from_utf8_lossy(&buf[..pos]).to_string();
                                        let content_len = headers
                                            .lines()
                                            .find_map(|line| {
                                                let (k, v) = line.split_once(':')?;
                                                if k.eq_ignore_ascii_case("content-length") {
                                                    v.trim().parse::<usize>().ok()
                                                } else {
                                                    None
                                                }
                                            })
                                            .unwrap_or(0);
                                        if buf.len() >= pos + 4 + content_len {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        let body = String::from_utf8_lossy(&buf).to_string();
                        hits_t.fetch_add(1, Ordering::SeqCst);
                        let (resp_body, ct, status) = f(&body);
                        let reason = if status == 200 { "OK" } else { "Error" };
                        let response = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(15));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{addr}/v1"),
            hits,
            stop,
            handle: Some(handle),
        }
    }

    fn completions_url(&self) -> String {
        self.url.clone()
    }

    fn origin(&self) -> String {
        self.url.trim_end_matches("/v1").to_string()
    }
}

impl Drop for MockHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn openai_body(text: &str) -> String {
    serde_json::json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "created": 1700000000,
        "model": "mock-model",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 20, "total_tokens": 30}
    })
    .to_string()
}

fn configure_ai(env: &TestEnv, base_url: &str) {
    fs::write(
        env.root.join("settings.json"),
        serde_json::json!({
            "aiBaseUrl": base_url,
            "aiApiKey": "test-key",
            "aiModel": "mock-model",
            "language": "zh-CN"
        })
        .to_string(),
    )
    .unwrap();
}

// Hook inlineCommand 在 Windows 走 cmd /C、在 Unix 走 sh -c,命令语法需按平台区分。
#[cfg(not(windows))]
fn shell_path(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(windows)]
fn shell_path(path: &Path) -> String {
    // CI 临时目录无空格与特殊字符,避免多余引号触发 cmd /C 引号保留规则。
    path.to_string_lossy().replace('/', "\\")
}

fn append_line_cmd(text: &str, path: &Path) -> String {
    #[cfg(windows)]
    {
        format!("echo {text}>> {}", shell_path(path))
    }
    #[cfg(not(windows))]
    {
        format!("echo {text} >> {}", shell_path(path))
    }
}

fn append_stage_env_cmd(path: &Path) -> String {
    #[cfg(windows)]
    {
        format!("echo %REPOMEOW_HOOK_STAGE%>> {}", shell_path(path))
    }
    #[cfg(not(windows))]
    {
        format!("printf '%s' \"$REPOMEOW_HOOK_STAGE\" >> {}", shell_path(path))
    }
}

fn touch_cmd(path: &Path) -> String {
    #[cfg(windows)]
    {
        format!("type nul> {}", shell_path(path))
    }
    #[cfg(not(windows))]
    {
        format!("touch {}", shell_path(path))
    }
}

#[test]
fn report_hooks_parity_full_output_history_pages_and_export() {
    let env = TestEnv::new("report");
    env.add_project();
    let long_body = format!("{}-END", "a".repeat(12_000));
    let mock = MockHttp::start(openai_body(&long_body), "application/json");
    configure_ai(&env, &mock.completions_url());

    let blocked_marker = env.root.join("blocked.txt");
    let after_marker = env.root.join("after.txt");
    let bad_hook_cmd = if cfg!(windows) {
        format!("echo bad>> {} & exit 7", shell_path(&blocked_marker))
    } else {
        format!("echo bad >> {}; exit 7", shell_path(&blocked_marker))
    };
    let bad_hook = env.ok_json(&[
        "hook",
        "save",
        "-p",
        env.repo_str(),
        "--stage",
        "before_report",
        "--kind",
        "inlineCommand",
        "--target-key",
        &bad_hook_cmd,
    ]);
    let bad_id = bad_hook["id"].as_i64().unwrap();
    env.ok_json(&[
        "hook",
        "save",
        "-p",
        env.repo_str(),
        "--stage",
        "report_after",
        "--kind",
        "inlineCommand",
        "--target-key",
        &append_stage_env_cmd(&after_marker),
    ]);

    let from = today();
    let to = today();
    // 默认与 GUI 一致:失败的 before_report 拦截生成且不落库
    let out = env.run(&[
        "report",
        "generate",
        "-p",
        env.repo_str(),
        "--period-type",
        "daily",
        "--date-from",
        &from,
        "--date-to",
        &to,
    ]);
    let (code, err) = err_code(&out);
    assert_eq!(code, 1);
    assert_eq!(err, "hook_stage_blocked");
    assert_eq!(env.db_count("SELECT COUNT(*) FROM report_history"), 0);
    assert!(blocked_marker.exists());
    assert!(!after_marker.exists());
    assert_eq!(mock.hits.load(Ordering::SeqCst), 0);

    // --no-hooks 显式跳过门禁并生成完整正文
    let v = env.ok_json(&[
        "report",
        "generate",
        "-p",
        env.repo_str(),
        "--period-type",
        "daily",
        "--date-from",
        &from,
        "--date-to",
        &to,
        "--no-hooks",
    ]);
    assert_eq!(v["result"].as_str().unwrap(), long_body);
    assert_eq!(v["resultTruncated"], false);
    assert_eq!(env.db_count("SELECT COUNT(*) FROM report_history"), 1);
    assert!(!after_marker.exists());

    // hook update 局部 patch:只改 target-key,其它字段保留
    let updated_hook = env.ok_json(&[
        "hook",
        "update",
        "--id",
        &bad_id.to_string(),
        "--target-key",
        &append_line_cmd("ok", &blocked_marker),
    ]);
    assert_eq!(updated_hook["stage"], "before_report");
    assert_eq!(updated_hook["enabled"], true);
    let (code, ecode) = err_code(&env.run(&["hook", "update", "--id", &bad_id.to_string()]));
    assert_eq!((code, ecode.as_str()), (2, "invalid_arguments"));
}

#[test]
fn report_default_hooks_after_no_hooks_and_pagination_export() {
    let env = TestEnv::new("pages");
    let pid = env.add_project();
    let long_body = "b".repeat(10_500);
    let mock = MockHttp::start(openai_body(&long_body), "application/json");
    configure_ai(&env, &mock.completions_url());
    let before_marker = env.root.join("before-ok.txt");
    let after_marker = env.root.join("after-ok.txt");
    env.ok_json(&[
        "hook",
        "save",
        "-p",
        env.repo_str(),
        "--stage",
        "before_report",
        "--kind",
        "inlineCommand",
        "--target-key",
        &append_line_cmd("before", &before_marker),
    ]);
    env.ok_json(&[
        "hook",
        "save",
        "-p",
        env.repo_str(),
        "--stage",
        "report_after",
        "--kind",
        "inlineCommand",
        "--target-key",
        &append_stage_env_cmd(&after_marker),
    ]);
    let dry = env.ok_json(&[
        "report",
        "generate",
        "-p",
        env.repo_str(),
        "--period-type",
        "daily",
        "--dry-run",
    ]);
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["expectedReportCount"], 1);
    assert_eq!(dry["groups"][0]["commitCount"], 1);
    assert_eq!(mock.hits.load(Ordering::SeqCst), 0);

    let v = env.ok_json(&[
        "report",
        "generate",
        "-p",
        env.repo_str(),
        "--period-type",
        "daily",
    ]);
    assert_eq!(v["result"].as_str().unwrap().len(), long_body.len());
    assert_eq!(v["resultTruncated"], false);
    assert!(fs::read_to_string(&before_marker)
        .unwrap()
        .contains("before"));
    let after_text = fs::read_to_string(&after_marker).unwrap();
    assert!(
        after_text.contains("report_after"),
        "after_text={after_text:?}"
    );

    let preview = env.ok_json(&[
        "report",
        "generate",
        "-p",
        env.repo_str(),
        "--period-type",
        "daily",
        "--preview",
    ]);
    assert_eq!(preview["resultTruncated"], true);
    assert_eq!(preview["result"].as_str().unwrap().len(), 4096);

    // authors 只读查询
    let authors = env.ok_json(&["report", "authors", "-p", env.repo_str()]);
    assert_eq!(authors["projectId"], pid);
    assert_eq!(authors["authors"][0]["name"], "Tester");

    // 再插入足够历史验证 project reports --offset 与 history-list 分页
    {
        let conn = rusqlite::Connection::open(env.root.join("projects.db")).unwrap();
        for i in 0..60 {
            conn.execute(
                "INSERT INTO report_history (project_ids, date_from, date_to, range_label, author_mode, language, period_type, result, created_at) VALUES (?1, '2026-01-01', '2026-01-01', '2026-01-01', 'all', 'zh-CN', 'daily', ?2, ?3)",
                rusqlite::params![format!("[{pid}]"), format!("older-{i}"), 500_000 + i],
            )
            .unwrap();
        }
    }
    let oldest_id: i64 = {
        let conn = rusqlite::Connection::open(env.root.join("projects.db")).unwrap();
        conn.query_row(
            "SELECT id FROM report_history WHERE result = 'older-0'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let page1 = env.ok_json(&["project", "reports", "--limit", "50"]);
    assert_eq!(page1["reports"].as_array().unwrap().len(), 50);
    let page2 = env.ok_json(&["project", "reports", "--limit", "200", "--offset", "50"]);
    let reports2 = page2["reports"].as_array().unwrap();
    assert!(reports2.len() >= 10);
    assert!(reports2.iter().any(|r| r["id"] == oldest_id));
    let detail = env.ok_json(&["report", "history-get", "--id", &oldest_id.to_string()]);
    assert_eq!(detail["result"], "older-0");

    let hl = env.ok_json(&[
        "report",
        "history-list",
        "--project-id",
        &pid.to_string(),
        "--period-type",
        "daily",
        "--limit",
        "5",
        "--offset",
        "5",
    ]);
    assert!(hl["total"].as_i64().unwrap() >= 62);
    assert_eq!(hl["reports"].as_array().unwrap().len(), 5);
    assert!(hl["reports"][0].get("result").is_none());
    let (code, ecode) = err_code(&env.run(&["report", "history-list", "--limit", "501"]));
    assert_eq!((code, ecode.as_str()), (2, "invalid_arguments"));

    // history-update 共享核心 + desktopNotified + --file 8MiB 限制
    let upd = env.ok_json(&[
        "report",
        "history-update",
        "--id",
        &oldest_id.to_string(),
        "--content",
        "edited-body",
    ]);
    assert_eq!(upd["updated"], true);
    assert_eq!(upd["desktopNotified"], false);
    let sparse = env.root.join("sparse.md");
    fs::File::create(&sparse)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    let (code, ecode) = err_code(&env.run(&[
        "report",
        "history-update",
        "--id",
        &oldest_id.to_string(),
        "--file",
        sparse.to_str().unwrap(),
    ]));
    assert_eq!((code, ecode.as_str()), (2, "invalid_arguments"));

    // 导出 Markdown:单文件与多 id 目录、防覆盖
    let out_md = env.root.join("single.md");
    let ex = env.ok_json(&[
        "report",
        "history-export",
        "--id",
        &oldest_id.to_string(),
        "--file",
        out_md.to_str().unwrap(),
    ]);
    assert_eq!(ex["count"], 1);
    assert!(fs::read_to_string(&out_md).unwrap().contains("edited-body"));
    let (code, ecode) = err_code(&env.run(&[
        "report",
        "history-export",
        "--id",
        &oldest_id.to_string(),
        "--file",
        out_md.to_str().unwrap(),
    ]));
    assert_eq!((code, ecode.as_str()), (1, "file_exists"));

    let dir = env.root.join("exports");
    let ex2 = env.ok_json(&[
        "report",
        "history-export",
        "--id",
        &oldest_id.to_string(),
        "--id",
        &page1["reports"][0]["id"].as_i64().unwrap().to_string(),
        "--file",
        dir.to_str().unwrap(),
    ]);
    assert_eq!(ex2["files"].as_array().unwrap().len(), 2);
}

#[test]
fn hook_headless_never_spawns_desktop_and_b_commands_work() {
    let env = TestEnv::new("hook-headless");
    env.add_project();
    let repo = env.repo_str().to_string();
    fs::write(
        env.repo.join("package.json"),
        r#"{"name":"demo","scripts":{"test":"echo test"}}"#,
    )
    .unwrap();
    fs::write(
        env.repo.join("compose.yml"),
        "services:\n  web:\n    image: nginx\n",
    )
    .unwrap();
    fs::write(
        env.repo.join("pom.xml"),
        "<project><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    )
    .unwrap();
    let assets = env.ok_json(&["project", "assets", "-p", &repo]);
    assert!(!assets["npm"].as_array().unwrap().is_empty());
    assert!(!assets["compose"].as_array().unwrap().is_empty());
    assert!(!assets["java"].as_array().unwrap().is_empty());
    let npm_only = env.ok_json(&["project", "assets", "-p", &repo, "--kind", "npm"]);
    assert!(npm_only.get("npm").is_some() && npm_only.get("compose").is_none());

    let f1 = env.root.join("h1");
    let f3 = env.root.join("h3");
    let h1 = env.ok_json(&[
        "hook",
        "save",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--kind",
        "inlineCommand",
        "--target-key",
        &touch_cmd(&f1),
    ])["id"]
        .as_i64()
        .unwrap();
    let h2 = env.ok_json(&[
        "hook",
        "save",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--kind",
        "inlineCommand",
        "--target-key",
        "exit 9",
    ])["id"]
        .as_i64()
        .unwrap();
    let h3 = env.ok_json(&[
        "hook",
        "save",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--kind",
        "inlineCommand",
        "--target-key",
        &touch_cmd(&f3),
    ])["id"]
        .as_i64()
        .unwrap();

    // 部分 id 排序报 invalid_arguments(2),全量排序成功
    let (code, ecode) = err_code(&env.run(&[
        "hook",
        "reorder",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--ids",
        &h1.to_string(),
    ]));
    assert_eq!((code, ecode.as_str()), (2, "invalid_arguments"));
    env.ok_json(&[
        "hook",
        "reorder",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--ids",
        &format!("{h3},{h2},{h1}"),
    ]);

    let out = env.run(&[
        "hook",
        "run",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--headless",
    ]);
    let (code, ecode) = err_code(&out);
    assert_eq!((code, ecode.as_str()), (1, "hook_run_failed"));
    assert!(f3.exists(), "排在第一个的 h3 应已执行");
    assert!(!f1.exists(), "失败即停,h1 不应执行");
    assert!(
        !env.root.join("ipc").exists(),
        "--headless 不应发起任何桌面 IPC 或拉起桌面"
    );

    // --headless --no-wait 参数冲突退出 2
    let (code, ecode) = err_code(&env.run(&[
        "hook",
        "run",
        "-p",
        &repo,
        "--stage",
        "before_push",
        "--headless",
        "--no-wait",
    ]));
    assert_eq!((code, ecode.as_str()), (2, "invalid_arguments"));

    let cleared = env.ok_json(&["hook", "clear-runs", "-p", &repo, "--stage", "before_push"]);
    assert_eq!(cleared["deleted"], 3);
    assert_eq!(
        env.ok_json(&["hook", "runs", "-p", &repo, "--stage", "before_push"])["runs"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // webhook 动作也可无头执行
    let webhook = MockHttp::start("ok".into(), "text/plain");
    let wh = env.ok_json(&[
        "hook",
        "save",
        "-p",
        &repo,
        "--stage",
        "push",
        "--kind",
        "webhook",
        "--target-key",
        &webhook.origin(),
    ]);
    let wh_out = env.ok_json(&[
        "hook",
        "run",
        "--hook-id",
        &wh["id"].as_i64().unwrap().to_string(),
        "--headless",
    ]);
    assert_eq!(wh_out["failed"], 0);
    assert_eq!(webhook.hits.load(Ordering::SeqCst), 1);
}

#[test]
fn schedule_atomic_crud_and_headless_schedule_run() {
    let env = TestEnv::new("schedule");
    let pid = env.add_project();
    let mock = MockHttp::start(openai_body("scheduled report body"), "application/json");
    configure_ai(&env, &mock.completions_url());
    let s1 = serde_json::json!({
        "id": "s1", "name": "S1", "enabled": true, "reportType": "daily",
        "projectIds": [pid], "timeOfDay": "09:00", "previousDay": false, "authorMode": "all"
    })
    .to_string();
    let s2 = serde_json::json!({
        "id": "s2", "name": "S2", "enabled": true, "reportType": "daily",
        "projectIds": [pid], "timeOfDay": "10:00", "previousDay": false, "authorMode": "all"
    })
    .to_string();
    let v1 = env.ok_json(&["report", "schedule-set", "--content", &s1]);
    assert_eq!(v1["id"], "s1");
    env.ok_json(&["report", "schedule-set", "--content", &s2]);

    let mut s1_patch: serde_json::Value = serde_json::from_str(&s1).unwrap();
    s1_patch["enabled"] = serde_json::json!(false);
    let patched = parse_ok(env.run_stdin(
        &["report", "schedule-set", "--stdin"],
        &s1_patch.to_string(),
    ));
    assert_eq!(patched["enabled"], false);
    let list = env.ok_json(&["report", "schedules"]);
    assert_eq!(list["schedules"].as_array().unwrap().len(), 2);

    // 参数非法退出 2 且不改动已有调度
    let bad = serde_json::json!({"id":"s1", "projectIds":[pid], "timeOfDay":"25:00"}).to_string();
    let (code, ecode) = err_code(&env.run(&["report", "schedule-set", "--content", &bad]));
    assert_eq!((code, ecode.as_str()), (2, "invalid_arguments"));
    assert_eq!(
        env.ok_json(&["report", "schedules"])["schedules"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // 立即执行不拉 GUI、执行报告 Hook、落库并返回完成结果
    let marker = env.root.join("sched-before.txt");
    env.ok_json(&[
        "hook",
        "save",
        "-p",
        env.repo_str(),
        "--stage",
        "before_report",
        "--kind",
        "inlineCommand",
        "--target-key",
        &append_line_cmd("sched", &marker),
    ]);
    let run = env.ok_json(&["report", "schedule-run", "--id", "s1", "--wait"]);
    assert_eq!(run["started"], true);
    assert_eq!(run["completed"], true);
    assert_eq!(run["historyIds"].as_array().unwrap().len(), 1);
    assert!(marker.exists());
    assert_eq!(mock.hits.load(Ordering::SeqCst), 1);
    assert!(env.root.join("cli-revisions.json").exists());

    // 删除不存在默认 schedule_not_found(1),--if-exists 幂等;删除 s1 不动 s2
    let (code, ecode) = err_code(&env.run(&["report", "schedule-delete", "--id", "nope"]));
    assert_eq!((code, ecode.as_str()), (1, "schedule_not_found"));
    let idem = env.ok_json(&["report", "schedule-delete", "--id", "nope", "--if-exists"]);
    assert_eq!(idem["deleted"], false);
    assert_eq!(
        env.ok_json(&["report", "schedule-delete", "--id", "s1"])["deleted"],
        true
    );
    let rest = env.ok_json(&["report", "schedules"]);
    assert_eq!(rest["schedules"].as_array().unwrap().len(), 1);
    assert_eq!(rest["schedules"][0]["id"], "s2");
}
