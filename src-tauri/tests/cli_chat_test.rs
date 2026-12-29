//! `repomeow-cli chat` 子进程集成测试。
//!
//! 全部使用独立 temp 目录作为 `REPOMEOW_DATA_DIR` / 项目目录,模型请求打到
//! `127.0.0.1` 随机端口的本地 OpenAI 兼容 SSE mock 服务,绝不触碰真实 `~/.repomeow`
//! 或外部网络;每个用例起真实 `repomeow-cli` 子进程验证 stdout JSON/NDJSON、stderr
//! 错误码、退出码与 SQLite 落库结果。

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "repomeow-cli-chat-{tag}-{}-{nanos_val}",
            std::process::id(),
            nanos_val = nanos()
        ));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    hang_mode: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(replies: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let replies = Arc::new(Mutex::new(VecDeque::from(replies)));
        let stop = Arc::new(AtomicBool::new(false));
        let hang_mode = Arc::new(AtomicBool::new(false));
        let handle = {
            let requests = requests.clone();
            let replies = replies.clone();
            let stop = stop.clone();
            let hang_mode = hang_mode.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream.set_nonblocking(false).ok();
                            if let Some(body) = read_http_json(&mut stream) {
                                requests.lock().unwrap().push(body);
                                if hang_mode.load(Ordering::Relaxed) {
                                    let started = std::time::Instant::now();
                                    while !stop.load(Ordering::Relaxed)
                                        && started.elapsed() < Duration::from_secs(20)
                                    {
                                        std::thread::sleep(Duration::from_millis(50));
                                    }
                                    continue;
                                }
                                let sse = replies
                                    .lock()
                                    .unwrap()
                                    .pop_front()
                                    .unwrap_or_else(|| text_sse("unexpected extra mock call"));
                                let response = format!(
                                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{}",
                                    sse.len(),
                                    sse
                                );
                                let _ = stream.write_all(response.as_bytes());
                                let _ = stream.flush();
                            }
                        }
                        Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })
        };
        Self {
            base_url: format!("http://{addr}/v1"),
            requests,
            stop,
            hang_mode,
            handle: Some(handle),
        }
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }

    fn set_hang_mode(&self, hang: bool) {
        self.hang_mode.store(hang, Ordering::Relaxed);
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
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_http_json(stream: &mut TcpStream) -> Option<Value> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buffer, b"\r\n\r\n") {
            break pos + 4;
        }
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > 8 * 1024 * 1024 {
            return None;
        }
    };
    let headers = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let content_length = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let total = header_end + content_length;
    while buffer.len() < total {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    serde_json::from_slice(&buffer[header_end..total]).ok()
}

fn sse_frame(value: &Value) -> String {
    format!("data: {}\n\n", value)
}

fn finish_sse_chunk(reason: &str) -> Value {
    json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion.chunk",
        "created": 1700000000,
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {}, "finish_reason": reason}],
        "usage": {"prompt_tokens": 30, "completion_tokens": 9, "total_tokens": 39}
    })
}

fn text_sse(text: &str) -> String {
    let first = json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion.chunk",
        "created": 1700000000,
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {"role": "assistant", "content": ""}, "finish_reason": null}]
    });
    let mid = json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion.chunk",
        "created": 1700000000,
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": null}]
    });
    format!(
        "{}{}{}data: [DONE]\n\n",
        sse_frame(&first),
        sse_frame(&mid),
        sse_frame(&finish_sse_chunk("stop"))
    )
}

fn tool_call_sse(call_id: &str, name: &str, args: Value) -> String {
    let args_str = args.to_string();
    let first = json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion.chunk",
        "created": 1700000000,
        "model": "mock-model",
        "choices": [{"index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{"index": 0, "id": call_id, "type": "function", "function": {"name": name, "arguments": args_str}}]
        }, "finish_reason": null}]
    });
    format!(
        "{}data: [DONE]\n\n",
        sse_frame(&first) + &sse_frame(&finish_sse_chunk("tool_calls"))
    )
}

fn write_ai_config(data_dir: &Path, server: &MockServer) {
    std::fs::create_dir_all(data_dir).unwrap();
    let config = json!({
        "version": 1,
        "providers": {
            "mock": {
                "name": "Mock Provider",
                "baseUrl": server.base_url,
                "apiKey": "sk-test-fake-key",
                "api": "openai-completions",
                "models": [{
                    "id": "mock-model",
                    "name": "Mock Model",
                    "reasoning": true,
                    "contextWindow": 32768,
                    "maxTokens": 4096
                }]
            }
        },
        "defaultModel": {"providerId": "mock", "modelId": "mock-model"},
        "chat": {"providerId": "mock", "modelId": "mock-model", "thinking": "off"}
    });
    std::fs::write(
        data_dir.join("ai-config.json"),
        serde_json::to_string_pretty(&config).unwrap(),
    )
    .unwrap();
}

fn command(data_dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"));
    cmd.env("REPOMEOW_DATA_DIR", data_dir)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("all_proxy")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn run(data_dir: &Path, args: &[&str]) -> Output {
    command(data_dir, args)
        .output()
        .expect("spawn repomeow-cli")
}

fn run_stdin(data_dir: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = command(data_dir, args)
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn repomeow-cli");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input)
        .expect("write child stdin");
    child.wait_with_output().expect("wait child")
}

fn stderr_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stderr).unwrap_or_else(|error| {
        panic!(
            "stderr is not valid JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

struct Env {
    _root: TempDir,
    data_dir: PathBuf,
    project_dir: PathBuf,
}

impl Env {
    fn new(tag: &str) -> Self {
        let root = TempDir::new(tag);
        let data_dir = root.path.join("data");
        let project_dir = root.path.join("project");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&project_dir).unwrap();
        Self {
            _root: root,
            data_dir,
            project_dir,
        }
    }

    fn project_arg(&self) -> &str {
        self.project_dir.to_str().unwrap()
    }
}

#[test]
fn chat_jsonl_roundtrip_session_crud_and_traversal_guard() {
    let env = Env::new("jsonl-crud");
    let server = MockServer::start(vec![text_sse("你好，CLI 助手回复！")]);
    write_ai_config(&env.data_dir, &server);

    let output = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "你好",
            "--jsonl",
        ],
    );
    assert!(
        output.status.success(),
        "expected exit 0, stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout.clone()).unwrap();
    let events: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("each NDJSON line is valid JSON"))
        .collect();
    assert!(
        events.len() >= 3,
        "expected session_start + deltas + done: {events:?}"
    );
    for event in &events {
        assert!(event.get("type").is_some(), "event missing type: {event}");
    }
    assert_eq!(events.first().unwrap()["type"], "session_start");
    assert_eq!(events.last().unwrap()["type"], "done");
    assert_eq!(events.last().unwrap()["status"], "ok");
    assert_eq!(events.last().unwrap()["message"], "你好，CLI 助手回复！");
    let session_id = events.last().unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!session_id.is_empty());
    assert_eq!(events.first().unwrap()["sessionId"], session_id);

    // session-list 列出刚创建的会话(按 GUI 字段 title / updatedAt 与 messageCount)。
    let listed = run(
        &env.data_dir,
        &["chat", "session-list", "-p", env.project_arg()],
    );
    assert!(listed.status.success());
    let list_json: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let sessions = list_json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["sessionId"], session_id);
    assert_eq!(sessions[0]["title"], "你好");
    assert!(sessions[0]["messageCount"].as_u64().unwrap() >= 2);

    // session-get 返回 GUI state.messages 与完整 agentMessages。
    let got = run(
        &env.data_dir,
        &[
            "chat",
            "session-get",
            "--session-id",
            &session_id,
            "-p",
            env.project_arg(),
        ],
    );
    assert!(got.status.success(), "stderr={:?}", got.stderr);
    let got_json: Value = serde_json::from_slice(&got.stdout).unwrap();
    assert_eq!(got_json["sessionId"], session_id);
    let agent_messages = got_json["agentMessages"].as_array().unwrap();
    // Agent::new 与 GUI 一致会播种首条 system 消息;随后是 user 与 assistant。
    assert_eq!(
        agent_messages.len(),
        3,
        "agent_messages={agent_messages:#?}"
    );
    assert_eq!(agent_messages[0]["role"], "system");
    assert_eq!(agent_messages[1]["role"], "user");
    assert_eq!(agent_messages[2]["role"], "assistant");
    assert!(got_json["messages"].as_array().unwrap().len() >= 2);

    // 直接读 SQLite chat_history,确认与 GUI 同表同 schema 落盘。
    let conn = rusqlite::Connection::open(env.data_dir.join("projects.db")).unwrap();
    let state_raw: String = conn
        .query_row(
            "SELECT state FROM chat_history WHERE id = ?1",
            [&session_id],
            |row| row.get(0),
        )
        .unwrap();
    let state_json: Value = serde_json::from_str(&state_raw).unwrap();
    assert_eq!(state_json["messages"][0]["role"], "user");
    drop(conn);

    // 路径穿越 / 非法 session-id 拒绝(exit 2, invalid_arguments),不影响已有会话与外部文件。
    for bad_id in ["../../evil", "..", "a/b", "a\\b", "a.b"] {
        let bad = run(
            &env.data_dir,
            &["chat", "session-delete", "--session-id", bad_id],
        );
        assert_eq!(
            bad.status.code(),
            Some(2),
            "session-id {bad_id:?} should be rejected with exit 2, stderr={}",
            String::from_utf8_lossy(&bad.stderr)
        );
        assert!(bad.stdout.is_empty(), "参数错误 stdout 必须为空");
        assert_eq!(stderr_json(&bad)["code"], "invalid_arguments");

        let bad_send = run(
            &env.data_dir,
            &[
                "chat",
                "send",
                "-p",
                env.project_arg(),
                "--message",
                "hi",
                "--session-id",
                bad_id,
            ],
        );
        assert_eq!(bad_send.status.code(), Some(2));
        assert_eq!(stderr_json(&bad_send)["code"], "invalid_arguments");
    }
    assert_eq!(server.request_count(), 1, "参数拒绝不应触发 LLM 调用");

    // 不存在的会话删除 / 查询返回 chat_session_not_found(exit 1)。
    let missing = run(
        &env.data_dir,
        &["chat", "session-get", "--session-id", "missing_session"],
    );
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    assert_eq!(stderr_json(&missing)["code"], "chat_session_not_found");

    // 不带 -p 删除也能定位会话;删除后 session-get 报不存在,第二次删除仍报 chat_session_not_found。
    let deleted = run(
        &env.data_dir,
        &["chat", "session-delete", "--session-id", &session_id],
    );
    assert!(deleted.status.success(), "stderr={:?}", deleted.stderr);
    let deleted_json: Value = serde_json::from_slice(&deleted.stdout).unwrap();
    assert_eq!(deleted_json["deleted"], true);

    let after_delete = run(
        &env.data_dir,
        &["chat", "session-get", "--session-id", &session_id],
    );
    assert_eq!(after_delete.status.code(), Some(1));
    assert_eq!(stderr_json(&after_delete)["code"], "chat_session_not_found");
    let delete_again = run(
        &env.data_dir,
        &["chat", "session-delete", "--session-id", &session_id],
    );
    assert_eq!(delete_again.status.code(), Some(1));
    assert_eq!(stderr_json(&delete_again)["code"], "chat_session_not_found");
}

#[test]
fn chat_second_turn_loads_sqlite_history_and_stdin_and_blank_validation() {
    let env = Env::new("history-continue");
    let server = MockServer::start(vec![
        text_sse("第一轮回复内容"),
        text_sse("第二轮回复内容"),
        text_sse("stdin 收到回复"),
    ]);
    write_ai_config(&env.data_dir, &server);

    let first = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "第一句用户问题",
        ],
    );
    assert!(first.status.success(), "stderr={:?}", first.stderr);
    // 不加 --jsonl:stdout 整体必须是单个合法 JSON 对象。
    let first_json: Value = serde_json::from_slice(&first.stdout).expect("stdout single JSON");
    assert_eq!(first_json["message"], "第一轮回复内容");
    assert_eq!(first_json["status"], "ok");
    let session_id = first_json["sessionId"].as_str().unwrap().to_string();

    // 全新子进程按 --session-id 续聊:第二次请求 messages 必须带第一轮用户与助手历史。
    let second = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "第二句用户问题",
            "--session-id",
            &session_id,
            "--model",
            "mock:mock-model",
            "--thinking",
            "low",
        ],
    );
    assert!(second.status.success(), "stderr={:?}", second.stderr);
    let second_json: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(second_json["message"], "第二轮回复内容");
    assert_eq!(second_json["sessionId"], session_id);

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let second_body = serde_json::to_string(&requests[1]).unwrap();
    assert!(
        second_body.contains("第一句用户问题"),
        "缺首轮 user: {second_body}"
    );
    assert!(
        second_body.contains("第一轮回复内容"),
        "缺首轮 assistant: {second_body}"
    );
    assert!(
        second_body.contains("第二句用户问题"),
        "缺第二轮 user: {second_body}"
    );

    // --stdin 读取消息(上限内 UTF-8,去换行由模型上下文包含即可)。
    let third = run_stdin(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--stdin",
            "--session-id",
            &session_id,
        ],
        "来自标准输入的第三句\u{feff}尾巴\n".as_bytes(),
    );
    assert!(third.status.success(), "stderr={:?}", third.stderr);
    let third_json: Value = serde_json::from_slice(&third.stdout).unwrap();
    assert_eq!(third_json["message"], "stdin 收到回复");
    let third_body = serde_json::to_string(&server.requests()[2]).unwrap();
    assert!(third_body.contains("来自标准输入的第三句"));

    // 空白消息与超大 stdin 都在调模型前拒绝:exit 2 + invalid_arguments,stdout 为空。
    let blank = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "   \n\t",
        ],
    );
    assert_eq!(blank.status.code(), Some(2));
    assert!(blank.stdout.is_empty());
    assert_eq!(stderr_json(&blank)["code"], "invalid_arguments");

    let oversized = run_stdin(
        &env.data_dir,
        &["chat", "send", "-p", env.project_arg(), "--stdin"],
        &vec![b'x'; 1024 * 1024 + 10],
    );
    assert_eq!(oversized.status.code(), Some(2));
    assert!(oversized.stdout.is_empty());
    assert_eq!(stderr_json(&oversized)["code"], "invalid_arguments");
    assert_eq!(server.request_count(), 3, "参数错误绝不能调用模型");

    // 非法 --thinking / --model 参数分别给清晰错误。
    let bad_thinking = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "hi",
            "--thinking",
            "extreme",
        ],
    );
    assert_eq!(bad_thinking.status.code(), Some(2));
    assert_eq!(stderr_json(&bad_thinking)["code"], "invalid_arguments");

    let bad_model = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "hi",
            "--model",
            "mock/no-such-model",
        ],
    );
    assert_eq!(bad_model.status.code(), Some(1));
    assert!(bad_model.stdout.is_empty());
    assert!(!stderr_json(&bad_model)["code"].as_str().unwrap().is_empty());
    assert_eq!(server.request_count(), 3);

    // 同一 session 只对应一行会话记录,messageCount 随续聊增长。
    let listed = run(
        &env.data_dir,
        &["chat", "session-list", "-p", env.project_arg()],
    );
    let list_json: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let sessions = list_json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["sessionId"], session_id);
    assert_eq!(sessions[0]["messageCount"].as_u64().unwrap(), 6);
}

#[test]
fn chat_default_blocks_side_effect_tools_and_explicit_authorization_executes() {
    let env = Env::new("approval-guard");
    let server = MockServer::start(vec![
        // 第 1 次:默认模式请求 write(应拦截,不进入第二次 LLM)
        tool_call_sse(
            "call_write_1",
            "write",
            json!({"path": "forbidden.txt", "content": "secret"}),
        ),
        // 第 2 次:默认模式请求 bash(应拦截,不执行)
        tool_call_sse(
            "call_bash_1",
            "bash",
            json!({"command": "echo owned > bash_forbidden.txt"}),
        ),
        // 第 3、4 次:显式 --auto-approve 下请求 write,执行成功后进入下一轮文本回复
        tool_call_sse(
            "call_write_2",
            "write",
            json!({"path": "allowed.txt", "content": "approved body"}),
        ),
        text_sse("已按要求写入文件"),
    ]);
    write_ai_config(&env.data_dir, &server);

    let write_blocked = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "帮我写文件",
        ],
    );
    assert!(
        write_blocked.status.success(),
        "stderr={:?}",
        write_blocked.stderr
    );
    let blocked_json: Value = serde_json::from_slice(&write_blocked.stdout).unwrap();
    assert_eq!(blocked_json["status"], "approval_required");
    assert_eq!(blocked_json["finishReason"], "tool_approval_required");
    assert_eq!(
        blocked_json["pendingToolCalls"].as_array().unwrap().len(),
        1
    );
    assert_eq!(blocked_json["pendingToolCalls"][0]["name"], "write");
    assert!(
        !env.project_dir.join("forbidden.txt").exists(),
        "未授权写文件被执行了!"
    );

    let bash_blocked = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "帮我跑命令",
        ],
    );
    assert!(bash_blocked.status.success());
    let bash_json: Value = serde_json::from_slice(&bash_blocked.stdout).unwrap();
    assert_eq!(bash_json["status"], "approval_required");
    assert_eq!(bash_json["pendingToolCalls"][0]["name"], "bash");
    assert!(
        !env.project_dir.join("bash_forbidden.txt").exists(),
        "未授权 shell 被执行了!"
    );

    // 被拦截工具在 GUI 时间线 toolRuns 中标记为失败(ok=false)而非永久 running。
    let blocked_session = bash_json["sessionId"].as_str().unwrap();
    let got = run(
        &env.data_dir,
        &["chat", "session-get", "--session-id", blocked_session],
    );
    let got_json: Value = serde_json::from_slice(&got.stdout).unwrap();
    assert_eq!(got_json["toolRuns"]["call_bash_1"]["ok"], false);

    // 单次拦截即终止循环(未消耗额外 LLM 请求),现在前两次请求已用完,队列还剩 2 条给 --auto-approve。
    assert_eq!(server.request_count(), 2);

    let approved = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "授权写文件",
            "--auto-approve",
        ],
    );
    assert!(approved.status.success(), "stderr={:?}", approved.stderr);
    let approved_json: Value = serde_json::from_slice(&approved.stdout).unwrap();
    assert_eq!(approved_json["status"], "ok");
    assert_eq!(approved_json["message"], "已按要求写入文件");
    assert_eq!(approved_json["toolCallCount"], 1);
    assert_eq!(
        std::fs::read_to_string(env.project_dir.join("allowed.txt")).unwrap(),
        "approved body"
    );
}

#[test]
fn chat_default_readonly_tool_runs_and_confined_to_project_root() {
    let env = Env::new("readonly-tool");
    std::fs::write(env.project_dir.join("notes.txt"), "项目里的测试秘密笔记").unwrap();
    let outside_secret = env._root.path.join("outside-secret.txt");
    std::fs::write(&outside_secret, "根目录外的机密文件").unwrap();

    let server = MockServer::start(vec![
        tool_call_sse("call_read_1", "read", json!({"path": "notes.txt"})),
        text_sse("读到了笔记内容"),
    ]);
    write_ai_config(&env.data_dir, &server);

    let output = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "读一下 notes.txt",
        ],
    );
    assert!(output.status.success(), "stderr={:?}", output.stderr);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["status"], "ok");
    assert_eq!(value["message"], "读到了笔记内容");
    assert_eq!(value["toolCallCount"], 1);
    assert_eq!(server.request_count(), 2);
    let second_request = serde_json::to_string(&server.requests()[1]).unwrap();
    assert!(
        second_request.contains("项目里的测试秘密笔记"),
        "只读工具结果未进入上下文"
    );

    // 校验沙箱工具集确实不含根外路径读取:用 read 请求 ../outside-secret.txt,
    // RestrictedEnv 会拒绝根外读取并把错误结果回传模型(第 2 个模型响应直接给固定收尾)。
    let escape_server = MockServer::start(vec![
        tool_call_sse(
            "call_read_escape",
            "read",
            json!({"path": "../outside-secret.txt"}),
        ),
        text_sse("读取结束"),
    ]);
    write_ai_config(&env.data_dir, &escape_server);
    let escape = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "读外部文件",
        ],
    );
    assert!(escape.status.success(), "stderr={:?}", escape.stderr);
    let escape_value: Value = serde_json::from_slice(&escape.stdout).unwrap();
    assert_eq!(escape_value["status"], "ok");
    let escape_second = serde_json::to_string(&escape_server.requests()[1]).unwrap();
    assert!(
        !escape_second.contains("根目录外的机密文件"),
        "项目根外文件内容泄露进了上下文!"
    );
}

#[test]
fn chat_timeout_cancels_turn_and_jsonl_keeps_stdout_as_pure_events() {
    let env = Env::new("timeout");
    let server = MockServer::start(Vec::new());
    server.set_hang_mode(true);
    write_ai_config(&env.data_dir, &server);

    let output = run(
        &env.data_dir,
        &[
            "chat",
            "send",
            "-p",
            env.project_arg(),
            "--message",
            "请回复",
            "--timeout-secs",
            "1",
            "--jsonl",
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout={:?} stderr={:?}",
        output.stdout,
        output.stderr
    );
    assert_eq!(stderr_json(&output)["code"], "chat_timeout");
    // --jsonl 失败时 stdout 只能是已发出的合法 NDJSON 事件(无 done),stderr 为错误 JSON。
    let stdout = String::from_utf8(output.stdout).unwrap();
    for line in stdout.lines() {
        let value: Value = serde_json::from_str(line).expect("partial stdout line is still NDJSON");
        assert!(value.get("type").is_some());
    }
    if let Some(last) = stdout.lines().last() {
        let value: Value = serde_json::from_str(last).unwrap();
        assert_ne!(value["type"], "done");
    }
}
