//! `report history-create` / `history-update` 报告通知投递的子进程集成测试。
//! 全部使用临时 `REPOMEOW_DATA_DIR` 与 `127.0.0.1` 随机端口 mock HTTP server，绝不触碰真实数据根或外网渠道。

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct TestEnv {
    base: PathBuf,
    root: PathBuf,
    repo: PathBuf,
    project_name: String,
}

impl TestEnv {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "repomeow-report-notify-{tag}-{}-{}",
            std::process::id(),
            chrono::Local::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
        ));
        let root = base.join("data");
        let repo = base.join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&repo).unwrap();
        let git = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .output()
            .expect("run git init");
        assert!(git.status.success());
        let env = Self {
            base,
            root,
            repo,
            project_name: format!("demo-{tag}"),
        };
        let out = env.run(&[
            "project",
            "add",
            "-p",
            env.repo.to_str().unwrap(),
            "--name",
            &env.project_name,
        ]);
        assert!(
            out.status.success(),
            "project add failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        env
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
            .args(args)
            .env("REPOMEOW_DATA_DIR", &self.root)
            .stdin(Stdio::null())
            .output()
            .expect("spawn repomeow-cli")
    }

    fn ok_json(&self, args: &[&str]) -> serde_json::Value {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("stdout must be JSON")
    }

    fn create_report(&self, extra: &[&str]) -> serde_json::Value {
        let mut args = vec![
            "report",
            "history-create",
            "-p",
            self.repo.to_str().unwrap(),
            "--period-type",
            "daily",
            "--date-from",
            "2026-03-02",
            "--date-to",
            "2026-03-02",
        ];
        args.extend_from_slice(extra);
        self.ok_json(&args)
    }

    fn add_channel(
        &self,
        id: &str,
        webhook_url: &str,
        secret: &str,
        enabled: bool,
        events: &[&str],
    ) {
        let conn = rusqlite::Connection::open(self.root.join("projects.db")).unwrap();
        conn.execute(
            "INSERT INTO notify_channels (id, name, kind, webhook_url, secret, options, enabled, events, created_at, updated_at)
             VALUES (?1, ?2, 'generic', ?3, ?4, '{}', ?5, ?6, 1, 1)",
            rusqlite::params![
                id,
                format!("channel-{id}"),
                webhook_url,
                secret,
                i64::from(enabled),
                serde_json::to_string(events).unwrap(),
            ],
        )
        .unwrap();
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

struct Hit {
    path: String,
    head: String,
    body: String,
}

struct MockServer {
    base_url: String,
    hits: Arc<Mutex<Vec<Hit>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(Mutex::new(Vec::<Hit>::new()));
        let hits_thread = Arc::clone(&hits);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 4096];
                        loop {
                            match stream.read(&mut chunk) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&chunk[..n]);
                                    if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                                        let head =
                                            String::from_utf8_lossy(&buf[..pos]).into_owned();
                                        let content_len = head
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
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        let (head, body) = text
                            .split_once("\r\n\r\n")
                            .map(|(h, b)| (h.to_string(), b.to_string()))
                            .unwrap_or_else(|| (text.clone(), String::new()));
                        let path = head
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/")
                            .to_string();
                        hits_thread.lock().unwrap().push(Hit {
                            path: path.clone(),
                            head: head.clone(),
                            body: body.clone(),
                        });
                        let (status, resp_body) = handler(&path, &body);
                        let reason = if status == 200 { "OK" } else { "Error" };
                        let response = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            hits,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn hit_count(&self) -> usize {
        self.hits.lock().unwrap().len()
    }

    fn wait_for_hits(&self, n: usize, timeout: Duration) {
        let start = Instant::now();
        while self.hit_count() < n {
            assert!(
                start.elapsed() < timeout,
                "mock server did not receive {n} requests in {timeout:?} (got {})",
                self.hit_count()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn snapshot(&self) -> Vec<(String, String, String)> {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .map(|hit| (hit.path.clone(), hit.head.clone(), hit.body.clone()))
            .collect()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn assert_no_secret(text: &str, secrets: &[&str]) {
    for secret in secrets {
        assert!(!text.contains(secret), "输出泄露凭据 {secret}: {text}");
    }
}

fn assert_notify(value: &serde_json::Value, attempted: u64, sent: u64, failed: u64) {
    assert_eq!(value["attempted"], attempted, "notify={value}");
    assert_eq!(value["sent"], sent, "notify={value}");
    assert_eq!(value["failed"], failed, "notify={value}");
}

#[test]
fn history_create_notifies_subscribed_channel_and_records_log() {
    let server = MockServer::start(|_, _| (200, r#"{"ok":true}"#.to_string()));
    let env = TestEnv::new("ok");
    let token = "WEBHOOKTOKEN9876";
    let secret = "BearerSecretABCDEF";
    env.add_channel(
        "c-ok",
        &server.url(&format!("/hook/{token}")),
        secret,
        true,
        &["report"],
    );

    let body_marker = "CLI 写入日报正文 MARKER_OK_001";
    let out = env.run(&[
        "report",
        "history-create",
        "-p",
        env.repo.to_str().unwrap(),
        "--period-type",
        "daily",
        "--date-from",
        "2026-03-02",
        "--date-to",
        "2026-03-02",
        "--content",
        body_marker,
    ]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_no_secret(&stdout, &[token, secret]);
    assert_no_secret(&stderr, &[token, secret]);
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(value["historyId"].as_i64().unwrap() > 0);
    assert_eq!(value["rangeLabel"], "2026-03-02");
    assert_notify(&value["notify"], 1, 1, 0);

    let hits = server.snapshot();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, format!("/hook/{token}"));
    assert!(hits[0].1.starts_with("POST "));
    let expected_auth = format!("Authorization: Bearer {secret}");
    assert!(
        hits[0]
            .1
            .to_ascii_lowercase()
            .contains(&expected_auth.to_ascii_lowercase()),
        "缺少 Bearer 头: {}",
        hits[0].1
    );
    let payload: serde_json::Value = serde_json::from_str(&hits[0].2).unwrap();
    assert_eq!(payload["event"], "report");
    assert!(payload["title"].as_str().unwrap().contains("日报"));
    let markdown = payload["markdown"].as_str().unwrap();
    assert!(markdown.contains(body_marker));
    assert!(markdown.contains("2026-03-02"));
    assert!(markdown.contains(&env.project_name));

    let log = env.ok_json(&["notify", "log", "--limit", "10"]);
    let items = log.as_array().or_else(|| log["logs"].as_array()).unwrap();
    let entry = items
        .iter()
        .find(|item| item["event"] == "report")
        .expect("notify_log 应有 report 投递记录");
    assert_eq!(entry["ok"], true);
    assert_eq!(entry["channelId"], "c-ok");
}

#[test]
fn history_create_no_notify_skips_http_and_saves_report() {
    let server = MockServer::start(|_, _| (200, r#"{"ok":true}"#.to_string()));
    let env = TestEnv::new("nonotify");
    env.add_channel(
        "c-ok",
        &server.url("/hook/NO_NOTIFY_TOKEN"),
        "",
        true,
        &["report"],
    );
    let value = env.create_report(&["--content", "静默导入正文", "--no-notify"]);
    assert_notify(&value["notify"], 0, 0, 0);
    let detail = env.ok_json(&[
        "report",
        "history-get",
        "--id",
        value["historyId"].as_i64().unwrap().to_string().as_str(),
    ]);
    assert_eq!(detail["result"], "静默导入正文");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(server.hit_count(), 0);
}

#[test]
fn unsubscribed_and_disabled_channels_receive_nothing() {
    let server = MockServer::start(|_, _| (200, r#"{"ok":true}"#.to_string()));
    let env = TestEnv::new("filter");
    env.add_channel("c-git", &server.url("/git-only"), "", true, &["git_update"]);
    env.add_channel("c-off", &server.url("/disabled"), "", false, &["report"]);

    let value = env.create_report(&["--content", "过滤渠道测试正文"]);
    assert_notify(&value["notify"], 0, 0, 0);
    assert!(value.get("message").is_none());
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(server.hit_count(), 0);

    // 完全没有任何订阅渠道时同样正常写库退出 0
    let conn = rusqlite::Connection::open(env.root.join("projects.db")).unwrap();
    conn.execute("DELETE FROM notify_channels", []).unwrap();
    drop(conn);
    let empty = env.create_report(&["--content", "无渠道测试正文"]);
    assert_notify(&empty["notify"], 0, 0, 0);
}

#[test]
fn failing_webhook_keeps_report_and_exit_zero_without_leaking_credentials() {
    let token = "DEADBEEFTOKEN99";
    let secret = "SuperSecretKey12345";
    let server = MockServer::start(move |path, _| {
        if path.starts_with("/fail/") {
            (
                500,
                format!("{{\"message\":\"upstream echo {token} and {secret}\"}}"),
            )
        } else {
            (200, r#"{"ok":true}"#.to_string())
        }
    });
    let env = TestEnv::new("fail");
    env.add_channel(
        "c-bad",
        &server.url(&format!("/fail/{token}")),
        secret,
        true,
        &["report"],
    );

    let out = env.run(&[
        "report",
        "history-create",
        "-p",
        env.repo.to_str().unwrap(),
        "--period-type",
        "weekly",
        "--date-from",
        "2026-03-02",
        "--date-to",
        "2026-03-08",
        "--content",
        "失败也要保留周报 MARKER_FAIL",
    ]);
    assert!(out.status.success(), "投递失败仍应退出 0");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_no_secret(&stdout, &[token, secret]);
    assert_no_secret(&stderr, &[token, secret]);
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_notify(&value["notify"], 1, 0, 1);
    assert!(value["message"].as_str().is_some_and(|m| !m.is_empty()));

    let detail = env.ok_json(&[
        "report",
        "history-get",
        "--id",
        value["historyId"].as_i64().unwrap().to_string().as_str(),
    ]);
    assert_eq!(detail["result"], "失败也要保留周报 MARKER_FAIL");
    assert_eq!(detail["periodType"], "weekly");

    let log = env.ok_json(&["notify", "log", "--limit", "10"]);
    let log_text = serde_json::to_string(&log).unwrap();
    assert_no_secret(&log_text, &[token, secret]);
    let items = log.as_array().or_else(|| log["logs"].as_array()).unwrap();
    let entry = items
        .iter()
        .find(|item| item["event"] == "report")
        .expect("失败也应写入 notify_log");
    assert_eq!(entry["ok"], false);
}

#[test]
fn history_update_only_notifies_with_explicit_flag() {
    let server = MockServer::start(|_, _| (200, r#"{"ok":true}"#.to_string()));
    let env = TestEnv::new("update");
    env.add_channel(
        "c-ok",
        &server.url("/hook/UPDATE_TOKEN_123"),
        "",
        true,
        &["report"],
    );

    let created = env.create_report(&["--content", "初稿正文", "--no-notify"]);
    let id_str = created["historyId"].as_i64().unwrap().to_string();
    assert_eq!(server.hit_count(), 0);

    let silent = env.ok_json(&[
        "report",
        "history-update",
        "--id",
        &id_str,
        "--content",
        "第一次纠错 UPDATED_SILENT",
    ]);
    assert_eq!(silent["updated"], true);
    assert_notify(&silent["notify"], 0, 0, 0);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(server.hit_count(), 0);

    let pushed = env.ok_json(&[
        "report",
        "history-update",
        "--id",
        &id_str,
        "--notify",
        "--content",
        "改完重推 UPDATED_PUSHED",
    ]);
    assert_eq!(pushed["updated"], true);
    assert_notify(&pushed["notify"], 1, 1, 0);
    let hits = server.snapshot();
    assert_eq!(hits.len(), 1);
    let payload: serde_json::Value = serde_json::from_str(&hits[0].2).unwrap();
    assert!(payload["markdown"]
        .as_str()
        .unwrap()
        .contains("改完重推 UPDATED_PUSHED"));
    assert!(!payload["markdown"]
        .as_str()
        .unwrap()
        .contains("UPDATED_SILENT\n"));
}

#[test]
fn slow_webhook_delivery_does_not_hold_global_write_lock() {
    let server = MockServer::start(|_, _| {
        std::thread::sleep(Duration::from_millis(1500));
        (200, r#"{"ok":true}"#.to_string())
    });
    let env = TestEnv::new("lock");
    env.add_channel("c-slow", &server.url("/slow"), "", true, &["report"]);

    let handle = {
        let root = env.root.clone();
        let repo = env.repo.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let out = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
                .args([
                    "report",
                    "history-create",
                    "-p",
                    repo.to_str().unwrap(),
                    "--period-type",
                    "daily",
                    "--content",
                    "慢 webhook 锁测试",
                ])
                .env("REPOMEOW_DATA_DIR", root)
                .stdin(Stdio::null())
                .output()
                .expect("spawn history-create");
            (start.elapsed(), out)
        })
    };

    // 等 mock server 已收到 HTTP 请求但仍在 sleep 1.5s 不响应,此时立刻并发跑另一个写命令。
    server.wait_for_hits(1, Duration::from_secs(5));
    let probe_start = Instant::now();
    let probe = env.run(&["tag", "create", "--name", "lock-probe"]);
    let probe_elapsed = probe_start.elapsed();
    assert!(
        probe.status.success(),
        "tag create failed: {}",
        String::from_utf8_lossy(&probe.stderr)
    );
    assert!(
        probe_elapsed < Duration::from_millis(1200),
        "并发写命令被慢 webhook 卡住: {probe_elapsed:?} (应远小于 1.5s HTTP 耗时)"
    );

    let (create_elapsed, create_out) = handle.join().unwrap();
    assert!(
        create_out.status.success(),
        "history-create failed: {}",
        String::from_utf8_lossy(&create_out.stderr)
    );
    assert!(
        create_elapsed >= Duration::from_millis(1500),
        "history-create 应等待投递完成再退出,实际耗时 {create_elapsed:?}"
    );
    let value: serde_json::Value = serde_json::from_slice(&create_out.stdout).unwrap();
    assert_notify(&value["notify"], 1, 1, 0);
    assert_eq!(server.hit_count(), 1);
}
