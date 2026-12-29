//! CLI 子进程级回归:通知大小写/脱敏/400 失败回显、账号 token 来源校验、
//! AI 配置 hash CAS、单厂商原子写删、CC Switch --path 导入与指定 provider models/test。
//! 全程使用临时 `REPOMEOW_DATA_DIR` 与独立假 HOME,网络仅访问 127.0.0.1 本地 mock server。

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};

struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn new_dir(tag: &str) -> TestDir {
    let path = std::env::temp_dir().join(format!(
        "repomeow-naa-it-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(path.join("fake-home")).unwrap();
    TestDir(path)
}

fn run_with(dir: &Path, args: &[&str], stdin: Option<&[u8]>, extra_env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"));
    cmd.args(args)
        .env("REPOMEOW_DATA_DIR", dir)
        .env("HOME", dir.join("fake-home"))
        .env_remove("XDG_CONFIG_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().expect("spawn repomeow-cli");
    if let Some(bytes) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(bytes)
            .expect("write stdin");
    }
    drop(child.stdin.take());
    child.wait_with_output().expect("wait repomeow-cli")
}

fn run_ok(dir: &Path, args: &[&str]) -> Value {
    let out = run_with(dir, args, None, &[]);
    assert!(
        out.status.success(),
        "command {:?} failed: stdout={} stderr={}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout not JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn run_err(dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> (i32, Value) {
    run_err_with(dir, args, stdin, &[])
}

fn run_err_with(
    dir: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> (i32, Value) {
    let out = run_with(dir, args, stdin, extra_env);
    assert!(
        !out.status.success(),
        "expected failure for {:?}, got stdout={}",
        args,
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        out.stdout.is_empty(),
        "失败时 stdout 必须为空: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let text = String::from_utf8(out.stderr).expect("stderr utf8");
    let value: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad stderr json ({e}): {text}"));
    (out.status.code().unwrap_or(-1), value)
}

fn read_http_request(stream: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let mut content_length = 0usize;
    loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(header_end) = find_subslice(&buf, b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
            for line in headers.lines() {
                if let Some(rest) = line.strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap_or(0);
                }
            }
            while buf.len() < header_end + 4 + content_length {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            break;
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

struct MockServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl MockServer {
    /// responder 返回 (status, content_type, body)。
    fn start<F>(responder: F) -> Self
    where
        F: Fn(&str) -> (u16, &'static str, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let responder = Arc::new(responder);
        let join = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let raw = read_http_request(&mut stream);
                        recorded.lock().unwrap().push(raw.clone());
                        let (status, content_type, body) = responder(&raw);
                        let reason = if status == 200 { "OK" } else { "Bad Request" };
                        let response = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            requests,
            stop,
            join: Some(join),
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn notify_provider_case_server_visibility_and_switch_guard() {
    let dir = new_dir("notify");
    let created = run_ok(
        &dir.0,
        &[
            "notify",
            "add",
            "--kind",
            "qq",
            "--events",
            "report",
            "--option",
            "provider=OneBot",
            "--option",
            "targetType=Group",
            "--option",
            "targetId=12345",
            "--webhook-url",
            "http://127.0.0.1:18081/onebot",
        ],
    );
    assert_eq!(created["options"]["provider"], "onebot");
    assert_eq!(created["options"]["targetType"], "group");
    let id = created["id"].as_str().unwrap().to_string();

    // update 同 provider 不同大小写 + 尾随空白不应被拒
    run_ok(
        &dir.0,
        &[
            "notify",
            "update",
            "--id",
            &id,
            "--name",
            "Renamed",
            "--option",
            "provider=OneBot  ",
        ],
    );

    // 真切换 provider 被拒且提示新建渠道
    let (code, failure) = run_err(
        &dir.0,
        &[
            "notify",
            "update",
            "--id",
            &id,
            "--option",
            "provider=ServerChan",
        ],
        None,
    );
    assert_eq!(code, 1);
    assert_eq!(failure["code"], "notify_channel_invalid");
    assert!(failure["detail"].as_str().unwrap().contains("新建渠道"));

    // ServerChan 大小写归一:微信 serverchan 渠道以 `ServerChan` 回写同名 provider 不误判为切换
    let mut wx_child = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
        .args([
            "notify", "add", "--kind", "wechat", "--events", "report",
            "--option", "provider=serverchan", "--stdin",
        ])
        .env("REPOMEOW_DATA_DIR", &dir.0)
        .env("HOME", dir.0.join("fake-home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wx_child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"secret\":\"sendkey-test-123\"}")
        .unwrap();
    drop(wx_child.stdin.take());
    let wx_out = wx_child.wait_with_output().unwrap();
    assert!(wx_out.status.success(), "{}", String::from_utf8_lossy(&wx_out.stderr));
    let wx: Value = serde_json::from_slice(&wx_out.stdout).unwrap();
    let wx_id = wx["id"].as_str().unwrap();
    let wx_updated = run_ok(
        &dir.0,
        &[
            "notify", "update", "--id", wx_id, "--option", "provider=  ServerChan  ",
        ],
    );
    assert_eq!(wx_updated["options"]["provider"], "serverchan");
}

#[test]
fn notify_gotify_server_and_secret_visibility() {
    let dir = new_dir("gotify");
    let mut child = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
        .args([
            "notify",
            "add",
            "--kind",
            "gotify",
            "--events",
            "report",
            "--option",
            "server=http://127.0.0.1:18081/gotify/",
            "--stdin",
        ])
        .env("REPOMEOW_DATA_DIR", &dir.0)
        .env("HOME", dir.0.join("fake-home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"secret\":\"gotify-short-key-7\"}")
        .unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        created["options"]["server"],
        "http://127.0.0.1:18081/gotify"
    );

    let list = run_ok(&dir.0, &["notify", "list"]);
    let list_text = list.to_string();
    assert!(list_text.contains("http://127.0.0.1:18081/gotify"));
    assert!(!list_text.contains("***"));
    assert!(!list_text.contains("gotify-short-key-7"));
    assert!(!list_text.contains("\"webhookUrl\""));
}

#[test]
fn notify_test_400_scrubs_stderr_and_notify_log() {
    let secret = "shortSign99";
    let webhook_seg = "abcd1234";
    let body = format!("{{\"code\":1,\"msg\":\"rejected secret={secret} tok={webhook_seg}\"}}");
    let mock = MockServer::start(move |_| (400, "application/json", body.clone()));

    let dir = new_dir("notify-400");
    let webhook = format!("{}/hook/{}", mock.url(), webhook_seg);
    let mut child = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"))
        .args(["notify", "add", "--kind", "feishu", "--events", "report", "--stdin"])
        .env("REPOMEOW_DATA_DIR", &dir.0)
        .env("HOME", dir.0.join("fake-home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(json!({ "webhookUrl": webhook, "secret": secret }).to_string().as_bytes())
        .unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = created["id"].as_str().unwrap();

    let (code, failure) = run_err(&dir.0, &["notify", "test", "--id", id], None);
    assert_eq!(code, 1, "投递失败为业务错误退出 1: {failure}");
    assert_eq!(failure["code"], "notify_send_failed");
    let message = failure["message"].as_str().unwrap_or_default();
    let detail = failure["detail"].as_str().unwrap_or_default();
    assert!(!detail.is_empty());
    assert!(
        !detail.contains("code=NotifySendFailed"),
        "detail 不应二次包裹: {detail}"
    );
    assert!(
        !detail.contains("message="),
        "detail 不应带内部格式: {detail}"
    );
    assert!(!message.contains(secret) && !detail.contains(secret));
    assert!(!message.contains(webhook_seg) && !detail.contains(webhook_seg));
    assert!(!detail.contains(&webhook));

    let log = run_ok(&dir.0, &["notify", "log", "--limit", "10"]);
    let logs = log["logs"].as_array().unwrap();
    assert!(!logs.is_empty(), "失败应写入投递日志");
    assert_eq!(logs[0]["ok"], false);
    let log_text = log.to_string();
    assert!(
        !log_text.contains(secret),
        "notify log 泄露 secret: {log_text}"
    );
    assert!(
        !log_text.contains(webhook_seg),
        "notify log 泄露 webhook token: {log_text}"
    );
}

#[test]
fn account_token_stdin_file_limits_and_cli_status() {
    let dir = new_dir("account");
    // 超限 stdin(> 16 KiB)在拿锁/联网前拒绝 -> 退出码 2
    let big_stdin = vec![b'a'; 16 * 1024 + 1];
    let (code, failure) = run_err(
        &dir.0,
        &[
            "account",
            "add",
            "--provider",
            "github",
            "--label",
            "a",
            "--token-stdin",
        ],
        Some(&big_stdin),
    );
    assert_eq!(code, 2);
    assert_eq!(failure["code"], "invalid_arguments");

    // 纯空白 stdin -> 退出码 2
    let (code, failure) = run_err(
        &dir.0,
        &[
            "account",
            "add",
            "--provider",
            "github",
            "--label",
            "a",
            "--token-stdin",
        ],
        Some(b"  \r\n"),
    );
    assert_eq!(code, 2);
    assert_eq!(failure["code"], "invalid_arguments");

    // 缺 token 的 add -> 退出码 2
    let (code, _) = run_err(
        &dir.0,
        &["account", "add", "--provider", "github", "--label", "a"],
        None,
    );
    assert_eq!(code, 2);

    // token-file 目录/非 UTF-8/超限均退出码 2 且不联网
    let sub_dir = dir.0.join("adir");
    fs::create_dir_all(&sub_dir).unwrap();
    let (code, _) = run_err(
        &dir.0,
        &[
            "account",
            "add",
            "--provider",
            "github",
            "--label",
            "a",
            "--token-file",
            sub_dir.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(code, 2);

    let bad_utf8 = dir.0.join("bad.bin");
    fs::write(&bad_utf8, [0xff, 0xfe]).unwrap();
    let (code, _) = run_err(
        &dir.0,
        &[
            "account",
            "add",
            "--provider",
            "github",
            "--label",
            "a",
            "--token-file",
            bad_utf8.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(code, 2);

    // update 不带 token 保持原 token -> 走到数据库查无此账号(account_not_found,退出 1)
    let (code, failure) = run_err(
        &dir.0,
        &["account", "update", "--id", "999999", "--label", "x"],
        None,
    );
    assert_eq!(code, 1, "{failure}");
    assert_eq!(failure["code"], "account_not_found");

    // account repos 对不存在账号直接 account_not_found(不请求 GitHub)
    let (code, failure) = run_err(&dir.0, &["account", "repos", "--account", "999999"], None);
    assert_eq!(code, 1);
    assert_eq!(failure["code"], "account_not_found");

    // cli-status 只读虚拟开关与 glab 状态(用空 PATH 隔离真实 glab)
    fs::write(
        dir.0.join("settings.json"),
        r#"{"enableGhCli":"true","enableGlabCli":"false"}"#,
    )
    .unwrap();
    let empty_bin = dir.0.join("empty-bin");
    fs::create_dir_all(&empty_bin).unwrap();
    let (code, status) = {
        let out = run_with(
            &dir.0,
            &["account", "cli-status", "--provider", "glab"],
            None,
            &[("PATH", empty_bin.to_str().unwrap())],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        (0, serde_json::from_slice::<Value>(&out.stdout).unwrap())
    };
    assert_eq!(code, 0);
    assert_eq!(status["glab"]["installed"], false);
    assert_eq!(status["glab"]["loggedIn"], false);
    assert_eq!(status["virtualAccounts"]["enableGhCli"], true);
    assert_eq!(status["virtualAccounts"]["enableGlabCli"], false);
    assert!(status.get("gh").is_none(), "--provider glab 只返回 glab");
}

#[test]
fn ai_config_cas_provider_crud_and_cc_switch_import() {
    let dir = new_dir("ai-cas");
    let initial = run_ok(&dir.0, &["ai", "config-get"]);
    let initial_hash = initial["configHash"].as_str().unwrap().to_string();
    assert!(initial_hash.starts_with("sha256:"));

    run_ok(
        &dir.0,
        &[
            "ai", "provider-set", "--id", "p1", "--content",
            "{\"baseUrl\":\"http://127.0.0.1:19101/v1\",\"apiKey\":\"k1\",\"models\":[{\"id\":\"m1\"}]}",
        ],
    );
    run_with(
        &dir.0,
        &["ai", "provider-set", "--stdin"],
        Some(b"{\"id\":\"p2\",\"baseUrl\":\"http://127.0.0.1:19102/v1\",\"apiKey\":\"k2\",\"models\":[{\"id\":\"m2\"}]}"),
        &[],
    );
    let after_two = run_ok(&dir.0, &["ai", "config-get"]);
    assert!(after_two["providers"].get("p1").is_some());
    assert!(after_two["providers"].get("p2").is_some());

    // 不带 id 的 provider-set -> invalid_arguments 退出 2
    let (code, failure) = run_err(
        &dir.0,
        &[
            "ai",
            "provider-set",
            "--content",
            "{\"baseUrl\":\"http://127.0.0.1:1/v1\"}",
        ],
        None,
    );
    assert_eq!(code, 2);
    assert_eq!(failure["code"], "invalid_arguments");

    // 模拟外部(CLI/其他进程)先改了配置:当前 hash 已变为 after_two hash
    let hash_now = after_two["configHash"].as_str().unwrap();
    assert_ne!(hash_now, initial_hash);

    // 用旧 initial_hash 全量保存试图覆盖 -> 退出码 1、code=ai_config_conflict、不覆盖 p1/p2
    let mut overwrite_cfg: Value = after_two.clone();
    overwrite_cfg.as_object_mut().unwrap().remove("configHash");
    overwrite_cfg["providers"]["p3"] = json!({
        "name": "P3", "baseUrl": "http://127.0.0.1:19103/v1", "apiKey": "k3",
        "api": "openai-completions", "models": []
    });
    let cfg_file = dir.0.join("candidate.json");
    fs::write(
        &cfg_file,
        serde_json::to_string_pretty(&overwrite_cfg).unwrap(),
    )
    .unwrap();

    let (code, failure) = run_err(
        &dir.0,
        &[
            "ai",
            "config-save",
            "--file",
            cfg_file.to_str().unwrap(),
            "--expected-hash",
            &initial_hash,
        ],
        None,
    );
    assert_eq!(code, 1, "CAS 冲突必须是退出码 1 而非 2: {failure}");
    assert_eq!(failure["code"], "ai_config_conflict");
    let still = run_ok(&dir.0, &["ai", "config-get"]);
    assert!(still["providers"].get("p1").is_some());
    assert!(still["providers"].get("p2").is_some());
    assert!(still["providers"].get("p3").is_none());

    // 正确 expected-hash 写入成功
    let saved = run_ok(
        &dir.0,
        &[
            "ai",
            "config-save",
            "--file",
            cfg_file.to_str().unwrap(),
            "--expected-hash",
            hash_now,
        ],
    );
    assert_eq!(saved["saved"], true);

    // provider-delete 不丢其它 provider
    run_ok(&dir.0, &["ai", "provider-delete", "--id", "p1"]);
    let (code, failure) = run_err(&dir.0, &["ai", "provider-delete", "--id", "p1"], None);
    assert_eq!(code, 1);
    assert_eq!(failure["code"], "ai_provider_not_found");
    let after_del = run_ok(&dir.0, &["ai", "config-get"]);
    assert!(after_del["providers"].get("p1").is_none());
    assert!(after_del["providers"].get("p2").is_some());
    assert!(after_del["providers"].get("p3").is_some());

    // CC Switch --path 正式导入与 --dry-run 不丢非 CC provider
    let cc_file = dir.0.join("cc-config.json");
    fs::write(
        &cc_file,
        json!({
            "apps": {
                "hermes": {
                    "current": "ccA",
                    "providers": {
                        "ccA": { "name": "CC A", "settingsConfig": { "base_url": "http://127.0.0.1:19201/v1", "api_key": "cc-a-key" } },
                        "p2": { "name": "CC P2", "settingsConfig": { "base_url": "http://127.0.0.1:19202/v1", "api_key": "cc-p2-key" } }
                    }
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let dry = run_ok(
        &dir.0,
        &[
            "ai",
            "import-cc-switch",
            "--path",
            cc_file.to_str().unwrap(),
            "--dry-run",
        ],
    );
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["imported"], json!(["ccA"]));
    assert_eq!(dry["skipped"], json!(["p2"]));
    let after_dry = run_ok(&dir.0, &["ai", "config-get"]);
    assert!(after_dry["providers"].get("ccA").is_none());

    let imported = run_ok(
        &dir.0,
        &[
            "ai",
            "import-cc-switch",
            "--path",
            cc_file.to_str().unwrap(),
        ],
    );
    assert_eq!(imported["imported"], json!(["ccA"]));
    assert_eq!(imported["skipped"], json!(["p2"]));
    let after_import = run_ok(&dir.0, &["ai", "config-get"]);
    assert_eq!(after_import["providers"]["p2"]["apiKey"], "k2");
    assert_eq!(after_import["providers"]["p3"]["apiKey"], "k3");
    assert_eq!(after_import["providers"]["ccA"]["apiKey"], "cc-a-key");

    let over = run_ok(
        &dir.0,
        &[
            "ai",
            "import-cc-switch",
            "--path",
            cc_file.to_str().unwrap(),
            "--overwrite",
        ],
    );
    assert_eq!(over["overwritten"], json!(["ccA", "p2"]));
    let after_over = run_ok(&dir.0, &["ai", "config-get"]);
    assert_eq!(after_over["providers"]["p2"]["apiKey"], "cc-p2-key");
}

#[test]
fn ai_models_and_test_specific_provider_do_not_modify_config() {
    let mock = MockServer::start(|req| {
        if req.starts_with("GET ") && req.contains("/v1/models") {
            (
                200,
                "application/json",
                json!({"data":[{"id":"m-alpha"},{"id":"m-beta"}]}).to_string(),
            )
        } else if req.starts_with("POST ") && req.contains("/v1/chat/completions") {
            (
                200,
                "application/json",
                json!({
                    "id": "chat-1", "object": "chat.completion", "created": 1, "model": "m-beta",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 2, "completion_tokens": 1, "total_tokens": 3}
                })
                .to_string(),
            )
        } else {
            (
                400,
                "application/json",
                "{\"error\":\"unexpected path\"}".to_string(),
            )
        }
    });

    let dir = new_dir("ai-provider-probe");
    let base_url = format!("{}/v1", mock.url());
    run_ok(
        &dir.0,
        &[
            "ai",
            "provider-set",
            "--id",
            "targetp",
            "--content",
            &json!({
                "baseUrl": base_url, "apiKey": "sk-target-key", "api": "openai-completions",
                "models": [{"id": "m-alpha"}, {"id": "m-beta"}]
            })
            .to_string(),
        ],
    );
    // 故意放一个不可达默认 provider:验证 --provider 确实走指定厂商而非默认
    run_ok(
        &dir.0,
        &[
            "ai", "provider-set", "--id", "unreachableDefault", "--content",
            "{\"baseUrl\":\"http://127.0.0.1:1/v1\",\"apiKey\":\"sk-other\",\"models\":[{\"id\":\"other-m\"}]}",
        ],
    );
    let mut cfg = run_ok(&dir.0, &["ai", "config-get"]);
    cfg.as_object_mut().unwrap().remove("configHash");
    cfg["defaultModel"] = json!({"providerId": "unreachableDefault", "modelId": "other-m"});
    let cfg_file = dir.0.join("with-default.json");
    fs::write(&cfg_file, cfg.to_string()).unwrap();
    run_ok(
        &dir.0,
        &["ai", "config-save", "--file", cfg_file.to_str().unwrap()],
    );

    let config_path = dir.0.join("ai-config.json");
    let before_bytes = fs::read(&config_path).unwrap();
    let before_mtime = fs::metadata(&config_path).unwrap().modified().unwrap();

    let models = run_ok(&dir.0, &["ai", "models", "--provider", "targetp"]);
    assert_eq!(models["models"], json!(["m-alpha", "m-beta"]));

    let tested = run_ok(
        &dir.0,
        &["ai", "test", "--provider", "targetp", "--model", "m-beta"],
    );
    assert_eq!(tested["ok"], true);
    assert_eq!(tested["model"], "m-beta");

    assert_eq!(
        fs::read(&config_path).unwrap(),
        before_bytes,
        "探测不得修改配置内容"
    );
    assert_eq!(
        fs::metadata(&config_path).unwrap().modified().unwrap(),
        before_mtime,
        "探测不得改变配置文件 mtime"
    );

    let reqs = mock.requests.lock().unwrap();
    assert!(reqs
        .iter()
        .any(|r| r.starts_with("GET ") && r.contains("/v1/models")));
    let chat_req = reqs
        .iter()
        .find(|r| r.starts_with("POST ") && r.contains("/chat/completions"))
        .expect("mock 收到 chat/completions 请求");
    assert!(
        chat_req.contains("\"model\":\"m-beta\""),
        "请求应发往指定 model: {chat_req}"
    );
    drop(reqs);

    let (code, failure) = run_err(&dir.0, &["ai", "models", "--provider", "missing-p"], None);
    assert_eq!(code, 1);
    assert_eq!(failure["code"], "ai_provider_not_found");

    let (code, failure) = run_err(&dir.0, &["ai", "test", "--model", "m1"], None);
    assert_eq!(code, 2);
    assert_eq!(failure["code"], "invalid_arguments");
}
