//! 服务 runner:一个被隐藏拉起的短生命周期父进程。
//!
//! CLI/桌面进程只负责 ensure(注册表 + 拉起 runner)后退出;runner 负责:
//! 1. 打开 append-only 日志并写开始标记;
//! 2. 用 PTY 拉起用户命令,读取端把原始输出持续追加到日志(GUI 用 xterm 附加);
//! 3. 轮询输入队列文件,把 GUI/CLI 的按键写入 PTY 主端;
//! 4. 把子进程 pid / 退出码写回注册表(按 generation 校验,旧 runner 不覆盖新状态);
//! 5. 子进程退出后自身退出。
//!
//! runner 通过 CLI 内部参数 `__service-runner <spec.json>` 启动,不初始化 Tauri,
//! 因此 CLI 完全独立于桌面主窗口。

use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult, ErrorCode};

use super::registry;

pub const RUNNER_ARG: &str = "__service-runner";

const PTY_ROWS: u16 = 30;
const PTY_COLS: u16 = 120;
/// 输入/尺寸轮询间隔;30ms 对键盘回显足够快,又不会频繁读文件。
const POLL_INTERVAL: Duration = Duration::from_millis(30);

#[derive(Debug, Serialize, Deserialize)]
struct RunnerSpec {
    data_root: String,
    id: u64,
    generation: u64,
    command: String,
    cwd: String,
    shell: Option<String>,
}

/// 拉起一个脱离当前进程的隐藏 runner,返回 runner pid。
pub(super) fn spawn_detached(
    data_root: &Path,
    id: u64,
    generation: u64,
    command: &str,
    cwd: &str,
    shell: Option<&str>,
) -> AppResult<u32> {
    let runs = registry::runs_dir(data_root);
    fs::create_dir_all(&runs)?;
    let spec = RunnerSpec {
        data_root: data_root.to_string_lossy().into_owned(),
        id,
        generation,
        command: command.to_string(),
        cwd: cwd.to_string(),
        shell: shell.map(str::to_string),
    };
    let spec_path = runs.join(format!(
        "{id}-{generation}-{}.json",
        crate::time_util::now_ts_nanos()
    ));
    let body = serde_json::to_vec(&spec).map_err(|error| {
        AppError::coded(
            ErrorCode::ServiceSpawnFailed,
            format!("序列化 runner 参数失败: {error}"),
        )
    })?;
    crate::data_sync::atomic_write(&spec_path, &body)?;

    let exe = std::env::current_exe().map_err(|error| {
        AppError::coded(
            ErrorCode::ServiceSpawnFailed,
            format!("无法定位 RepoMeow 可执行文件: {error}"),
        )
    })?;
    match spawn_detached_process(&exe, &spec_path) {
        Ok(pid) => Ok(pid),
        Err(error) => {
            let _ = fs::remove_file(&spec_path);
            Err(AppError::coded(
                ErrorCode::ServiceSpawnFailed,
                format!("{}: {error}", exe.display()),
            ))
        }
    }
}

/// Windows 下用 CreateProcessW(bInheritHandles=FALSE) 拉起 runner。
///
/// 不能用 std::process::Command:Windows 上它固定 bInheritHandles=TRUE,
/// 会把 CLI 继承到的 stdout/stderr 管道句柄继续传给 runner。调用方
/// (PowerShell / Node spawn)虽然看到 CLI 已退出,却要等 runner 里命令结束、
/// 管道关闭后才收到 close,表现为服务 up 卡住整个命令时长。
#[cfg(windows)]
fn spawn_detached_process(exe: &Path, spec_path: &Path) -> std::io::Result<u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, PROCESS_INFORMATION,
        STARTUPINFOW,
    };

    let command_line = format!(
        r#""{}" {} "{}""#,
        exe.display(),
        RUNNER_ARG,
        spec_path.display()
    );
    let mut wide: Vec<u16> = std::ffi::OsStr::new(&command_line).encode_wide().collect();
    wide.push(0);
    unsafe {
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let created = CreateProcessW(
            std::ptr::null(),
            wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
            std::ptr::null(),
            std::ptr::null(),
            &startup,
            &mut process,
        );
        if created == 0 {
            return Err(std::io::Error::last_os_error());
        }
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        Ok(process.dwProcessId)
    }
}

#[cfg(not(windows))]
fn spawn_detached_process(exe: &Path, spec_path: &Path) -> std::io::Result<u32> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(exe);
    command
        .arg(RUNNER_ARG)
        .arg(spec_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // 独立进程组:CLI 退出/终端关闭不会给 runner 发 SIGHUP,便于整组 kill
    command.process_group(0);
    Ok(command.spawn()?.id())
}

fn log_marker(data_root: &Path, id: u64, text: &str) {
    registry::append_log(
        data_root,
        id,
        &format!(
            "\n[repomeow] ---- {text} at {} ----\n",
            registry::log_marker_at(crate::time_util::now_ts())
        ),
    );
}

/// 构造 PTY 子命令。PTY 下 shell 会按 TTY 语义自行回显/行编辑,
/// 因此不需要像管道模式那样加静默读取参数。
fn build_shell_command(shell: Option<&str>, command: &str, cwd: &str) -> CommandBuilder {
    #[cfg(windows)]
    let mut cmd = match shell.unwrap_or("cmd") {
        "powershell" => {
            let exe = crate::commands::open::find_powershell().unwrap_or("powershell");
            let mut cmd = CommandBuilder::new(exe);
            cmd.args([
                "-NoLogo",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
            ]);
            cmd.arg(command);
            cmd
        }
        "gitbash" => {
            let exe = crate::commands::open::find_git_bash().unwrap_or_else(|| "bash".to_string());
            let mut cmd = CommandBuilder::new(exe);
            cmd.arg("-lc");
            cmd.arg(command);
            cmd
        }
        _ => {
            let mut cmd = CommandBuilder::new("cmd");
            cmd.args(["/D", "/S", "/C"]);
            cmd.arg(command);
            cmd
        }
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let exe = match shell.unwrap_or("sh") {
            "sh" | "default" | "" => std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()),
            other => other.to_string(),
        };
        let mut cmd = CommandBuilder::new(exe);
        cmd.arg("-lc");
        cmd.arg(command);
        cmd
    };
    cmd.cwd(cwd);
    cmd.env("TERM", "xterm-256color");
    cmd
}

/// PTY 输出查询拦截:shell(PSReadLine / cmd 等)会向终端发光标位置查询
/// `ESC[6n` 并短超时等待应答。若交由 GUI xterm 应答,一次“文件轮询 + IPC”的
/// 延迟就可能超过等待窗口;因此在 runner 内即刻应答,并把查询本体从转发流剥离。
/// 同理拦截焦点上报开关 `ESC[?1004h/l`:ConPTY 不识别 xterm 回传的焦点事件,
/// 会当作键入文本显示。
struct QueryReader {
    inner: Box<dyn Read + Send>,
    /// 光标查询应答队列的发送端,由专职线程写入 PTY 输入端
    answers: mpsc::Sender<Vec<u8>>,
    /// ESC 序列累积缓冲(空 = 普通转发态)
    seq: Vec<u8>,
    /// 已决待转发字节
    ready: VecDeque<u8>,
}

impl QueryReader {
    fn new(inner: Box<dyn Read + Send>, writer: Arc<Mutex<Box<dyn Write + Send>>>) -> Self {
        Self {
            inner,
            answers: spawn_answer_writer(writer),
            seq: Vec::new(),
            ready: VecDeque::new(),
        }
    }

    /// DEC 私有模式开关(ESC[?params h/l)是否包含焦点上报(1004)
    fn is_focus_report_toggle(seq: &[u8]) -> bool {
        let Some(rest) = seq.strip_prefix(b"\x1b[?") else {
            return false;
        };
        let params = rest.strip_suffix(b"h").or_else(|| rest.strip_suffix(b"l"));
        let Some(params) = params else {
            return false;
        };
        std::str::from_utf8(params)
            .map(|s| s.split(';').any(|p| p == "1004"))
            .unwrap_or(false)
    }

    /// seq 已完整(或放弃匹配):查询即答应答、焦点上报开关丢弃,其余原样放行
    fn resolve_seq(&mut self) {
        if self.seq == b"\x1b[6n" {
            let _ = self.answers.send(b"\x1b[1;1R".to_vec());
        } else if Self::is_focus_report_toggle(&self.seq) {
            // 丢弃开关本身即可阻止 xterm 发送焦点事件
        } else {
            let seq = std::mem::take(&mut self.seq);
            self.ready.extend(&seq);
            return;
        }
        self.seq.clear();
    }

    fn push(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.seq.is_empty() && b != 0x1b {
                self.ready.push_back(b);
                continue;
            }
            self.seq.push(b);
            match self.seq.len() {
                1 => {}
                2 if b == b'[' => {}
                _ if (0x40..=0x7e).contains(&b) => self.resolve_seq(),
                _ if self.seq.len() >= 32 => self.resolve_seq(),
                _ => {}
            }
        }
    }
}

impl Read for QueryReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.ready.is_empty() {
                let mut buf = [0u8; 4096];
                match self.inner.read(&mut buf)? {
                    0 => {
                        if !self.seq.is_empty() {
                            let seq = std::mem::take(&mut self.seq);
                            self.ready.extend(&seq);
                        }
                        if self.ready.is_empty() {
                            return Ok(0);
                        }
                    }
                    n => self.push(&buf[..n]),
                }
                continue;
            }
            let n = self.ready.len().min(out.len());
            let taken: Vec<u8> = self.ready.drain(..n).collect();
            out[..n].copy_from_slice(&taken);
            return Ok(n);
        }
    }
}

/// 光标查询应答写入线程:从队列取应答写入 PTY 输入端,写失败(会话已结束)静默忽略。
fn answer_writer_loop(rx: mpsc::Receiver<Vec<u8>>, writer: Arc<Mutex<Box<dyn Write + Send>>>) {
    for answer in rx {
        if let Ok(mut guard) = writer.lock() {
            let _ = guard.write_all(&answer);
            let _ = guard.flush();
        }
    }
}

fn spawn_answer_writer(writer: Arc<Mutex<Box<dyn Write + Send>>>) -> mpsc::Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || answer_writer_loop(rx, writer));
    tx
}

fn wait_current(data_root: &Path, id: u64, generation: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if super::service_is_current(data_root, id, generation) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn spawn_failed(data_root: &Path, id: u64, generation: u64, message: &str) -> i32 {
    log_marker(data_root, id, &format!("spawn failed: {message}"));
    let _ = super::mark_spawn_failed(data_root, id, generation);
    1
}

/// 读取新增的输入字节并写入 PTY 主端。
fn pump_input(input_path: &Path, offset: &mut u64, writer: &Arc<Mutex<Box<dyn Write + Send>>>) {
    let Ok(mut file) = fs::File::open(input_path) else {
        return;
    };
    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return;
    }
    let mut writer = match writer.lock() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let mut buf = [0u8; 4096];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => {
                if writer.write_all(&buf[..read]).is_err() {
                    break;
                }
                *offset += read as u64;
            }
            Err(_) => break,
        }
    }
    let _ = writer.flush();
}

fn apply_size(
    size_path: &Path,
    last: &mut (u16, u16),
    master: &mut Option<Box<dyn MasterPty + Send>>,
) {
    let Ok(text) = fs::read_to_string(size_path) else {
        return;
    };
    let mut parts = text.split_whitespace();
    let (Some(cols), Some(rows)) = (parts.next(), parts.next()) else {
        return;
    };
    let (Ok(cols), Ok(rows)) = (cols.parse::<u16>(), rows.parse::<u16>()) else {
        return;
    };
    let cols = cols.clamp(20, 500);
    let rows = rows.clamp(5, 200);
    if (*last) == (cols, rows) {
        return;
    }
    if let Some(master) = master.as_ref() {
        if master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .is_ok()
        {
            *last = (cols, rows);
        }
    }
}

/// 隐藏 runner 入口(由 CLI 最前面按 `__service-runner` 分发)。
pub(crate) fn run(spec_path: &str) -> i32 {
    let path = PathBuf::from(spec_path);
    let raw = match fs::read(&path) {
        Ok(raw) => raw,
        Err(_) => return 1,
    };
    let _ = fs::remove_file(&path);
    let spec: RunnerSpec = match serde_json::from_slice(&raw) {
        Ok(spec) => spec,
        Err(_) => return 1,
    };
    let data_root = PathBuf::from(&spec.data_root);
    // 拉起 runner 时调用方仍持有注册表写锁,新状态可能尚未落盘;短暂重试,
    // 避免 runner 读到旧 generation 后误判“服务已被替换”直接退出。
    if !wait_current(&data_root, spec.id, spec.generation) {
        return 1;
    }
    let log_path = registry::log_file_path(&data_root, spec.id);
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let log = match fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(file) => file,
        Err(_) => return 1,
    };
    let reader_log = match log.try_clone() {
        Ok(file) => file,
        Err(error) => {
            return spawn_failed(
                &data_root,
                spec.id,
                spec.generation,
                &format!("clone log handle: {error}"),
            )
        }
    };
    drop(log);
    log_marker(
        &data_root,
        spec.id,
        &format!(
            "service started (id {}, generation {})",
            spec.id, spec.generation
        ),
    );
    // 输入队列先建好,确保 GUI 看到 Running 后写入不会丢。
    let input_path = registry::input_file_path(&data_root, spec.id, spec.generation);
    if let Some(parent) = input_path.parent() {
        fs::create_dir_all(parent).ok();
    }
    fs::write(&input_path, b"").ok();
    let size_path = registry::size_file_path(&data_root, spec.id, spec.generation);

    let command = build_shell_command(spec.shell.as_deref(), &spec.command, &spec.cwd);
    let pair = match native_pty_system().openpty(PtySize {
        rows: PTY_ROWS,
        cols: PTY_COLS,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(pair) => pair,
        Err(error) => {
            return spawn_failed(
                &data_root,
                spec.id,
                spec.generation,
                &format!("openpty: {error}"),
            )
        }
    };
    let writer = match pair.master.take_writer() {
        Ok(writer) => Arc::new(Mutex::new(writer)),
        Err(error) => {
            return spawn_failed(
                &data_root,
                spec.id,
                spec.generation,
                &format!("take PTY writer: {error}"),
            )
        }
    };
    let mut reader = match pair.master.try_clone_reader() {
        Ok(reader) => QueryReader::new(reader, writer.clone()),
        Err(error) => {
            return spawn_failed(
                &data_root,
                spec.id,
                spec.generation,
                &format!("clone PTY reader: {error}"),
            )
        }
    };
    let mut master: Option<Box<dyn MasterPty + Send>> = Some(pair.master);
    let mut child = match pair.slave.spawn_command(command) {
        Ok(child) => child,
        Err(error) => {
            return spawn_failed(
                &data_root,
                spec.id,
                spec.generation,
                &format!("spawn PTY command: {error}"),
            )
        }
    };
    drop(pair.slave);
    let Some(pid) = child.process_id() else {
        return spawn_failed(&data_root, spec.id, spec.generation, "PTY child has no pid");
    };
    if !matches!(
        super::mark_running(&data_root, spec.id, spec.generation, pid),
        Ok(true)
    ) {
        super::process::kill_service_tree(None, Some(pid));
        return 1;
    }

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut log = reader_log;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(read) => {
                    if log.write_all(&buf[..read]).is_err() {
                        break;
                    }
                    let _ = log.flush();
                }
                Err(_) => break,
            }
        }
        let _ = done_tx.send(());
    });

    let mut input_offset = 0u64;
    let mut last_size = (0u16, 0u16);
    let exit_code = loop {
        pump_input(&input_path, &mut input_offset, &writer);
        apply_size(&size_path, &mut last_size, &mut master);
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.exit_code() as i32),
            Ok(None) => {}
            Err(_) => break None,
        }
        std::thread::sleep(POLL_INTERVAL);
    };
    // 关闭主端让 ConPTY 排空最后一屏,reader 读到 EOF 后退出。
    master.take();
    let _ = done_rx.recv_timeout(Duration::from_secs(2));
    let _ = super::mark_finished(&data_root, spec.id, spec.generation, exit_code);
    let code_text = exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "signal".to_string());
    log_marker(
        &data_root,
        spec.id,
        &format!(
            "service exited with code {code_text} (id {}, generation {})",
            spec.id, spec.generation
        ),
    );
    0
}
