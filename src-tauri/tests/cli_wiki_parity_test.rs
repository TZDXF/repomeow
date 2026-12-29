//! `wiki` CLI 子进程回归:全部使用独立临时 `REPOMEOW_DATA_DIR` 与 127.0.0.1 随机端口
//! mock OpenAI 兼容 SSE 服务,绝不触碰真实 `~/.repomeow` 或外网模型。

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

struct TestEnv {
    data_root: PathBuf,
    project: PathBuf,
}

impl TestEnv {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "repomeow-wiki-parity-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let data_root = base.join("data");
        let project = base.join("project");
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&project).unwrap();
        Self { data_root, project }
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"));
        cmd.args(args)
            .env("REPOMEOW_DATA_DIR", &self.data_root)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.output().expect("spawn repomeow-cli")
    }

    fn run_ok(&self, args: &[&str]) -> Value {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "command {args:?} failed: status={:?}\nstdout={}\nstderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("stdout must be valid JSON")
    }

    fn run_err(&self, args: &[&str], expected_exit: i32) -> Value {
        let out = self.run(args);
        assert_eq!(
            out.status.code(),
            Some(expected_exit),
            "command {args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "failed CLI must keep stdout empty");
        serde_json::from_slice(&out.stderr).expect("stderr must be valid JSON")
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        if let Some(base) = self.data_root.parent() {
            let _ = fs::remove_dir_all(base);
        }
    }
}

fn seed_ai_catalog(data_root: &Path, base_url: &str) {
    let value = json!({
        "version": 1,
        "providers": {
            "mock": {
                "name": "Mock LLM",
                "baseUrl": base_url,
                "apiKey": "sk-local-mock",
                "api": "openai-completions",
                "models": [{
                    "id": "mock-model",
                    "name": "Mock Model",
                    "contextWindow": 128000,
                    "maxTokens": 8192,
                    "reasoning": false
                }]
            }
        },
        "defaultModel": { "providerId": "mock", "modelId": "mock-model" }
    });
    fs::write(
        data_root.join("ai-config.json"),
        serde_json::to_string_pretty(&value).unwrap(),
    )
    .unwrap();
}

/// 计算与后端 `wiki_dir_in` 一致的目录(`<basename>-<fnv1a64 低32位 hex>`)。
fn wiki_dir_of(data_root: &Path, project: &Path) -> PathBuf {
    // 与后端 clean_str 一致：Windows 归一为反斜杠，Unix 保留正斜杠，均去尾部分隔符。
    let clean = if cfg!(windows) {
        project
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_string()
    } else {
        project.to_string_lossy().trim_end_matches('/').to_string()
    };
    let base = clean.rsplit(['\\', '/']).next().unwrap_or("root");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in clean.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    data_root
        .join("wiki")
        .join(format!("{base}-{:08x}", hash as u32))
}

fn page_md(title: &str, body: &str, sources: &[&str]) -> String {
    format!(
        "# {title}\n\n{body}\n\n<!-- sources\n{}\n-->\n",
        sources.join("\n")
    )
}

fn seed_completed_wiki(env: &TestEnv) -> (PathBuf, String, String) {
    for rel in ["README.md", "src/a.rs", "src/b.rs", "src/c.rs"] {
        let path = env.project.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            format!("// fixture content for {rel}\npub fn sample() {{}}\n"),
        )
        .unwrap();
    }
    let overview_md = page_md(
        "Overview",
        "Original overview body.",
        &["README.md:1", "src/a.rs:1", "src/b.rs:1"],
    );
    let detail_md = page_md(
        "Detail",
        "Original detail body stays untouched.",
        &["README.md:1", "src/b.rs:1", "src/c.rs:1"],
    );
    let dir = wiki_dir_of(&env.data_root, &env.project);
    fs::create_dir_all(dir.join("pages")).unwrap();
    fs::write(dir.join("pages/01-overview.md"), &overview_md).unwrap();
    fs::write(dir.join("pages/02-detail.md"), &detail_md).unwrap();
    let meta = json!({
        "version": 1,
        "projectPath": env.project.to_string_lossy(),
        "generatedAt": "2026-01-01T00:00:00Z",
        "model": "mock/mock-model",
        "language": "zh-CN",
        "status": "completed",
        "generator": "builtin",
        "outline": [
            {
                "id": "overview",
                "file": "01-overview.md",
                "title": "Overview",
                "description": "Project overview",
                "importance": "high",
                "relevantFiles": ["README.md", "src/a.rs", "src/b.rs"],
                "relatedPages": ["detail"]
            },
            {
                "id": "detail",
                "file": "02-detail.md",
                "title": "Detail",
                "description": "Details",
                "importance": "medium",
                "relevantFiles": ["README.md", "src/b.rs", "src/c.rs"],
                "relatedPages": []
            }
        ]
    });
    fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap(),
    )
    .unwrap();
    (dir, overview_md, detail_md)
}

fn read_http_body(stream: &mut TcpStream) -> String {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf = [0u8; 8192];
    let mut received = Vec::new();
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => received.extend_from_slice(&buf[..n]),
        }
        if let Some(pos) = received.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&received[..pos]).to_ascii_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (_, val) = line.split_once("content-length:")?;
                    val.trim().parse::<usize>().ok()
                })
                .unwrap_or(0);
            while received.len() < pos + 4 + content_length {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => received.extend_from_slice(&buf[..n]),
                }
            }
            break;
        }
    }
    let body_start = received
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
        .unwrap_or(received.len());
    String::from_utf8_lossy(&received[body_start..]).into_owned()
}

fn sse_text(text: &str) -> String {
    let chunk1 = json!({
        "id": "chatcmpl-1",
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": null}]
    });
    let chunk2 = json!({
        "id": "chatcmpl-1",
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]
    });
    let data = format!("data: {chunk1}\n\ndata: {chunk2}\n\ndata: [DONE]\n\n");
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{data}",
        data.len()
    )
}

fn sse_write_tool_call(path: &str, content: &str) -> String {
    let args = json!({ "path": path, "content": content }).to_string();
    let chunk1 = json!({
        "id": "chatcmpl-tool",
        "model": "mock-model",
        "choices": [{
            "index": 0,
            "delta": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "index": 0,
                    "id": "call_write_1",
                    "type": "function",
                    "function": { "name": "write", "arguments": args }
                }]
            },
            "finish_reason": null
        }]
    });
    let chunk2 = json!({
        "id": "chatcmpl-tool",
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]
    });
    let data = format!("data: {chunk1}\n\ndata: {chunk2}\n\ndata: [DONE]\n\n");
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{data}",
        data.len()
    )
}

fn http_json_string_field(messages: &[Value]) -> Vec<&str> {
    let mut out = Vec::new();
    for msg in messages {
        if let Some(text) = msg.get("content").and_then(Value::as_str) {
            out.push(text);
        }
        if let Some(parts) = msg.get("content").and_then(Value::as_array) {
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    out.push(text);
                }
            }
        }
    }
    out
}

struct MockLlmServer {
    base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockLlmServer {
    /// `valid_page` 为首次写入的页面内容;`write_invalid`=true 时注入校验不通过的页面内容。
    fn start(valid_page: String, invalid_page: String, always_fail: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).ok();
                        let body = read_http_body(&mut stream);
                        let request: Value = serde_json::from_str(&body).unwrap_or_default();
                        let messages: Vec<Value> = request
                            .get("messages")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let tool_messages = messages
                            .iter()
                            .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
                            .count();
                        let texts = http_json_string_field(&messages);
                        let draft_path = texts
                            .iter()
                            .find_map(|text| {
                                text.split_once(
                                    "Writable draft path (the only path you may modify):\n",
                                )
                                .map(|(_, rest)| rest.lines().next().unwrap_or("").to_string())
                            })
                            .filter(|p| !p.is_empty());

                        let should_write = if always_fail {
                            tool_messages < 2
                        } else {
                            tool_messages == 0
                        };
                        let response = match (draft_path, should_write) {
                            (Some(path), true) => {
                                let content = if always_fail {
                                    &invalid_page
                                } else {
                                    &valid_page
                                };
                                sse_write_tool_call(&path, content)
                            }
                            _ => sse_text("Done."),
                        };
                        if stream.write_all(response.as_bytes()).is_ok() {
                            let _ = stream.flush();
                        }
                        drop(stream);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://{addr}/v1"),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockLlmServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn wiki_config_set_patch_and_validation_exit_codes() {
    let env = TestEnv::new("config");
    seed_ai_catalog(&env.data_root, "http://127.0.0.1:1/v1");
    let project = env.project.to_string_lossy().into_owned();

    let first = env.run_ok(&[
        "wiki",
        "config-set",
        "-p",
        &project,
        "--model",
        "mock/mock-model",
        "--thinking",
        "high",
        "--concurrency",
        "5",
    ]);
    assert_eq!(first["config"]["model"], json!("mock/mock-model"));
    assert_eq!(first["config"]["thinking"], json!("high"));
    assert_eq!(first["config"]["concurrency"], json!(5));

    let patched = env.run_ok(&["wiki", "config-set", "-p", &project, "--concurrency", "2"]);
    assert_eq!(patched["config"]["model"], json!("mock/mock-model"));
    assert_eq!(patched["config"]["thinking"], json!("high"));
    assert_eq!(patched["config"]["concurrency"], json!(2));

    let got = env.run_ok(&["wiki", "config-get", "-p", &project]);
    assert_eq!(got["exists"], json!(true));
    assert_eq!(got["config"], patched["config"]);

    for bad_concurrency in ["0", "9", "99"] {
        let err = env.run_err(
            &[
                "wiki",
                "config-set",
                "-p",
                &project,
                "--concurrency",
                bad_concurrency,
            ],
            2,
        );
        assert_eq!(err["code"], json!("invalid_arguments"));
    }
    let bad_thinking = env.run_err(
        &["wiki", "config-set", "-p", &project, "--thinking", "ultra"],
        2,
    );
    assert_eq!(bad_thinking["code"], json!("invalid_arguments"));
    let bad_model = env.run_err(
        &["wiki", "config-set", "-p", &project, "--model", "mock/nope"],
        2,
    );
    assert_eq!(bad_model["code"], json!("invalid_arguments"));

    // 失败校验不落盘
    let still = env.run_ok(&["wiki", "config-get", "-p", &project]);
    assert_eq!(still["config"]["concurrency"], json!(2));

    let reset = env.run_ok(&[
        "wiki",
        "config-set",
        "-p",
        &project,
        "--concurrency",
        "3",
        "--reset-unspecified",
    ]);
    assert_eq!(reset["config"]["model"], Value::Null);
    assert_eq!(reset["config"]["thinking"], Value::Null);
    assert_eq!(reset["config"]["concurrency"], json!(3));
}

#[test]
fn wiki_read_offset_and_max_bytes_subprocess() {
    let env = TestEnv::new("read");
    let (dir, _, _) = seed_completed_wiki(&env);
    let body = "# Overview\n\n中文多字节分页正文🚀验证。".repeat(80);
    fs::write(dir.join("pages/01-overview.md"), &body).unwrap();
    let project = env.project.to_string_lossy().into_owned();

    let pages = env.run_ok(&["wiki", "pages", "-p", &project]);
    assert!(pages["stale"].is_boolean());
    assert!(pages["pages"][0].get("stale").is_none());

    let mut assembled = String::new();
    let mut offset = 0usize;
    loop {
        let chunk = env.run_ok(&[
            "wiki",
            "read",
            "-p",
            &project,
            "--page-id",
            "overview",
            "--offset-bytes",
            &offset.to_string(),
            "--max-bytes",
            "23",
        ]);
        assembled.push_str(chunk["content"].as_str().unwrap());
        if !chunk["truncated"].as_bool().unwrap() {
            assert_eq!(chunk["nextOffsetBytes"], Value::Null);
            break;
        }
        offset = chunk["nextOffsetBytes"].as_u64().unwrap() as usize;
    }
    assert_eq!(assembled, body);

    let over = env.run_ok(&[
        "wiki",
        "read",
        "-p",
        &project,
        "--page-id",
        "overview",
        "--offset-bytes",
        &(body.len() + 100).to_string(),
    ]);
    assert_eq!(over["content"], json!(""));
    assert_eq!(over["truncated"], json!(false));
    assert_eq!(over["nextOffsetBytes"], Value::Null);

    for max in ["0", "262145"] {
        let err = env.run_err(
            &[
                "wiki",
                "read",
                "-p",
                &project,
                "--page-id",
                "overview",
                "--max-bytes",
                max,
            ],
            2,
        );
        assert_eq!(err["code"], json!("invalid_arguments"));
    }
}

#[test]
fn wiki_regenerate_page_rewrites_only_target_via_mock_llm() {
    let env = TestEnv::new("regen-ok");
    let (dir, _old_overview, detail_md) = seed_completed_wiki(&env);
    let new_page = page_md(
        "Overview",
        "Regenerated overview body from local mock LLM.",
        &["README.md:1", "src/a.rs:1", "src/b.rs:1"],
    );
    let server = MockLlmServer::start(new_page, String::new(), false);
    seed_ai_catalog(&env.data_root, &server.base_url);
    // config.json 带模型、思考、并发与额外字段,验证重生成不丢配置
    fs::write(
        dir.join("config.json"),
        serde_json::to_string_pretty(&json!({
            "version": 1,
            "model": "mock/mock-model",
            "thinking": "off",
            "concurrency": 4,
            "customExtra": "keep-me"
        }))
        .unwrap(),
    )
    .unwrap();
    // 界面语言 en-US,未传 --language 时应跟随 settings.json
    fs::write(
        env.data_root.join("settings.json"),
        json!({ "language": "en-US" }).to_string(),
    )
    .unwrap();

    let project = env.project.to_string_lossy().into_owned();
    let result = env.run_ok(&[
        "wiki",
        "regenerate-page",
        "-p",
        &project,
        "--page-id",
        "overview",
    ]);
    assert_eq!(result["pageId"], json!("overview"));
    assert_eq!(result["title"], json!("Overview"));
    assert_eq!(result["updated"], json!(true));
    assert_eq!(result["language"], json!("en-US"));
    assert_eq!(result["model"], json!("mock-model"));

    let new_overview = fs::read_to_string(dir.join("pages/01-overview.md")).unwrap();
    assert!(new_overview.contains("Regenerated overview body from local mock LLM."));
    assert_eq!(
        fs::read_to_string(dir.join("pages/02-detail.md")).unwrap(),
        detail_md,
        "其它页面不得被改动"
    );
    let config_after: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
    assert_eq!(config_after["model"], json!("mock/mock-model"));
    assert_eq!(config_after["thinking"], json!("off"));
    assert_eq!(config_after["concurrency"], json!(4));
    assert_eq!(config_after["customExtra"], json!("keep-me"));

    // 不存在的 page-id 明确报错且不改文件
    let missing = env.run_err(
        &[
            "wiki",
            "regenerate-page",
            "-p",
            &project,
            "--page-id",
            "does-not-exist",
        ],
        1,
    );
    assert_eq!(missing["code"], json!("wiki_page_not_found"));
}

#[test]
fn wiki_regenerate_page_failure_keeps_existing_page() {
    let env = TestEnv::new("regen-fail");
    let (dir, old_overview, detail_md) = seed_completed_wiki(&env);
    // 非法页面:sources 只有 1 条(要求 3-10 条),首次与修复重试均失败
    let invalid_page = page_md("Overview", "Broken body", &["README.md:1"]);
    let server = MockLlmServer::start(String::new(), invalid_page, true);
    seed_ai_catalog(&env.data_root, &server.base_url);
    fs::write(
        dir.join("config.json"),
        json!({ "version": 1, "model": "mock/mock-model" }).to_string(),
    )
    .unwrap();

    let project = env.project.to_string_lossy().into_owned();
    let out = env.run(&[
        "wiki",
        "regenerate-page",
        "-p",
        &project,
        "--page-id",
        "overview",
    ]);
    assert!(!out.status.success(), "非法页面应失败退出");
    assert_eq!(
        fs::read_to_string(dir.join("pages/01-overview.md")).unwrap(),
        old_overview,
        "失败时不得破坏原页面"
    );
    assert_eq!(
        fs::read_to_string(dir.join("pages/02-detail.md")).unwrap(),
        detail_md
    );
    let leftovers: Vec<_> = fs::read_dir(dir.join("pages"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".staging_"))
        .collect();
    assert!(leftovers.is_empty(), "暂存文件应被清理: {leftovers:?}");
}

#[test]
fn wiki_update_runs_wiki_update_hooks_headless_locally_and_supports_no_hooks() {
    let env = TestEnv::new("wiki-update-hooks");
    let (dir, _overview, _detail) = seed_completed_wiki(&env);
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&env.project)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.local"]);
    git(&["config", "user.name", "Test"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "initial"]);
    let base_sha = git(&["rev-parse", "HEAD"]);
    let mut meta: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
    meta["headSha"] = json!(base_sha);
    fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap(),
    )
    .unwrap();

    let project = env.project.to_string_lossy().into_owned();
    env.run_ok(&["project", "add", "-p", &project]);

    let updated_page = page_md(
        "Overview",
        "Updated overview body via local mock LLM.",
        &["README.md:1", "src/a.rs:1", "src/b.rs:1"],
    );
    let server = MockLlmServer::start(updated_page, String::new(), false);
    seed_ai_catalog(&env.data_root, &server.base_url);
    fs::write(
        dir.join("config.json"),
        serde_json::to_string_pretty(&json!({
            "version": 1,
            "model": "mock/mock-model",
            "thinking": "off",
            "concurrency": 2
        }))
        .unwrap(),
    )
    .unwrap();

    let marker = env.data_root.parent().unwrap().join("wiki-hook-marker.txt");
    let hook_cmd = format!("echo wiki-hook-ran > {}", marker.display());
    env.run_ok(&[
        "hook",
        "save",
        "-p",
        &project,
        "--stage",
        "wiki_update",
        "--kind",
        "inlineCommand",
        "--target-key",
        &hook_cmd,
    ]);

    // 第一次:改动 src/a.rs 触发 overview 更新;Hook 在 CLI 本地无头执行,不依赖桌面 IPC
    fs::write(
        env.project.join("src/a.rs"),
        "// changed for hook 1\npub fn a1() {}\n",
    )
    .unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "change a1"]);
    let result1 = env.run_ok(&["wiki", "update", "-p", &project]);
    assert_eq!(result1["updated"], json!(true));
    assert!(
        result1["updatedPageIds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "overview"),
        "overview should be updated: {result1}"
    );
    assert_eq!(
        fs::read_to_string(&marker).unwrap().trim(),
        "wiki-hook-ran",
        "wiki_update inlineCommand hook must execute locally"
    );

    // 第二次:加 --no-hooks 显式跳过 Hook,即使页面再次更新也不生成 marker
    fs::remove_file(&marker).unwrap();
    fs::write(
        env.project.join("src/a.rs"),
        "// changed for no-hooks\npub fn a2() {}\n",
    )
    .unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "change a2"]);
    let result2 = env.run_ok(&["wiki", "update", "-p", &project, "--no-hooks"]);
    assert_eq!(result2["updated"], json!(true));
    assert!(!marker.exists(), "--no-hooks must skip wiki_update hooks");
}
