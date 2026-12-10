//! 项目内嵌终端:在项目目录内直接执行命令(npm scripts / docker compose / 自定义命令),
//! 输出经 `terminal://output` 事件流式推送前端(xterm 渲染),
//! 支持实时输出查看、stdin 写入、停止(Windows 整棵树 taskkill)与重启。
//! npm scripts / docker compose / 自定义命令等统一在应用内终端执行。
//!
//! 两种会话形态:
//! - 命令会话:在 PTY 内执行命令,结束后退出,支持 CLI 快捷键与交互提示;
//! - 常驻 Shell:在 PTY 内持续接收命令,提示符/回显/行编辑由 shell 自绘。
//!
//! 会话仅存内存:应用退出即清空,不做持久化。

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

use tauri::{AppHandle, Emitter, State};

#[cfg(windows)]
use crate::commands::open::hidden;
use crate::commands::open::{resolve_shell, resolve_shell_choice, ShellKind};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{TerminalSessionInfo, TerminalSessionStatus};
use crate::time_util::now_ts;

/// 命令会话哨兵:登录 Shell 的 rc 常带 `set -x` / 插件提示 / motd 回显,
/// 只有哨兵之后才是命令自身输出。哨兵带上本次会话的唯一 token,
/// 避免命令自己把同样文字打进输出时被误截。
#[cfg(target_os = "macos")]
const CMD_SENTINEL_PREFIX: &str = "REPOMEOW_CMD_OUT_";
/// 命令串与哨兵经环境变量传给登录 Shell(不拼进 `-ilc` 的命令文本,
/// 否则命令里的引号/`$`/反引号会被 shell 二次解析)。
/// 仅 macOS 命令会话使用,故挂平台门控(否则非 macOS lib 目标报 dead_code)。
#[cfg(target_os = "macos")]
const CMD_ENV_NAME: &str = "REPOMEOW_CMD_BODY";
#[cfg(target_os = "macos")]
const CMD_SENTINEL_ENV: &str = "REPOMEOW_CMD_SENTINEL";

/// 登录 Shell 路径:优先 `$SHELL`,未设置时用 macOS 默认的 zsh。
#[cfg(target_os = "macos")]
fn user_login_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("/bin/zsh"))
}

/// 本次命令会话的哨兵 token:进程内单调递增 + 纳秒,足以与命令输出撞不上。
#[cfg(target_os = "macos")]
fn sentinel_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// 登录 Shell 内执行的脚本:先关 xtrace,再打哨兵,最后把命令本体 `eval` 一遍。
/// 哨兵与命令本体都经环境变量传入,不拼进脚本文本 → 无需再做引号转义,
/// 也避免了 `sh -c` 与 `-ilc` 之间引号规则的差异。
///
/// 为什么第一步是 `set +x`:用户的 rc 里可能开了 `set -x`(p10k / oh-my-zsh /
/// 调试期常见)。那些 rc 在 `-c` 命令执行**之前**就已 source 完,所以这里的
/// `set +x` 一定跑在最后一条 rc 之后 —— 关掉之后,哨兵行与整个 `eval` 都不再被
/// trace,输出里不会残留 `+zsh:1> eval ...` 这种行。
/// 这件事必须在这里做,不能交给读取端按「以 `+` 开头」过滤:用户命令自己的输出
/// 完全可能以 `+` 开头(比如 `diff` 的 `+` 行),读取端没有依据把它和 trace 区分开。
#[cfg(target_os = "macos")]
fn macos_command_script() -> String {
    format!("set +x; printf '%s\\n' \"${{{CMD_SENTINEL_ENV}}}\"; eval \"${{{CMD_ENV_NAME}}}\"")
}

/// 会话元数据变更(启动/退出/停止/重启),payload 为 TerminalSessionInfo
pub const SESSION_CHANGED_EVENT: &str = "terminal://session-changed";
/// 会话输出增量,payload 为 { id, data }
pub const OUTPUT_EVENT: &str = "terminal://output";

/// 单会话输出回放缓冲上限(字符数):超出丢弃最旧部分
const MAX_OUTPUT_CHARS: usize = 400_000;
/// 会话总数上限:超出时淘汰最旧的已结束会话(运行中的不淘汰)
const MAX_SESSIONS: usize = 64;

/// 一次执行的可变参数(重启时从既有会话还原)
struct SessionSpec {
    command: String,
    cwd: String,
    java_home: Option<String>,
    /// 是否为手动新建的常驻 Shell;命令会话同样使用 PTY。
    interactive: bool,
    /// 手动新建终端时前端显式选择的 shell;None 表示按设置项解析(命令会话)
    shell: Option<ShellKind>,
}

struct SessionEntry {
    info: TerminalSessionInfo,
    /// 递增代数:重启后旧 reader/waiter 线程的迟到回调按代数不符丢弃,
    /// 避免旧进程退出事件把新会话误标为 stopped
    generation: u64,
    pid: u32,
    /// PTY 输入端(命令与常驻 Shell 共用)
    writer: Option<Arc<Mutex<Box<dyn Write + Send>>>>,
    /// PTY 主端(resize 用);进程退出后关闭以释放 ConPTY 句柄
    master: Option<Box<dyn MasterPty + Send>>,
    /// 重启所需的完整参数(java_home 不入 info,只在后端留存)
    spec: SessionSpec,
    /// 用户主动停止标记:waiter 据此把退出归类为 stopped 而非 exited
    stop_requested: bool,
    output: VecDeque<String>,
    output_chars: usize,
}

/// 内嵌终端会话注册表(lib.rs setup 中 manage,命令经 State<Arc<TerminalManager>> 取)
#[derive(Default)]
pub struct TerminalManager {
    sessions: Mutex<HashMap<u64, SessionEntry>>,
    /// 串行化命令创建、复用与重启,避免并发 IPC 新建重复 Tab 或交错替换同一进程
    run_lock: Mutex<()>,
    next_id: AtomicU64,
}

impl TerminalManager {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, SessionEntry>> {
        self.sessions.lock().unwrap()
    }

    /// 淘汰最旧的已结束会话,控制内存占用;运行中的会话永不淘汰
    fn prune(&self) {
        let mut sessions = self.lock();
        if sessions.len() <= MAX_SESSIONS {
            return;
        }
        let mut finished: Vec<(u64, i64)> = sessions
            .iter()
            .filter(|(_, e)| e.info.status != TerminalSessionStatus::Running)
            .map(|(id, e)| (*id, e.info.started_at))
            .collect();
        finished.sort_by_key(|(_, started)| *started);
        let excess = sessions.len() - MAX_SESSIONS;
        for (id, _) in finished.into_iter().take(excess) {
            sessions.remove(&id);
        }
    }
}

/// 命令与常驻 Shell 均使用 PTY 子进程,共用等待退出与进程树管理逻辑。
type SessionChild = Box<dyn portable_pty::Child + Send + Sync>;

/// 一次拉起的全部句柄:子进程 + PTY 输出流 + 输入端 + PTY 主端
struct Launched {
    child: SessionChild,
    readers: Vec<Box<dyn Read + Send>>,
    writer: Option<Arc<Mutex<Box<dyn Write + Send>>>>,
    master: Option<Box<dyn MasterPty + Send>>,
}

fn session_not_found(id: u64) -> AppError {
    AppError::coded(ErrorCode::TerminalSessionNotFound, id.to_string())
}

fn push_output(entry: &mut SessionEntry, chunk: String) {
    entry.output_chars += chunk.len();
    entry.output.push_back(chunk);
    while entry.output_chars > MAX_OUTPUT_CHARS {
        match entry.output.pop_front() {
            Some(front) => entry.output_chars -= front.len(),
            None => {
                entry.output_chars = 0;
                break;
            }
        }
    }
}

/// GBK 首/次字节范围(中文 Windows 下 cmd 内建命令与部分工具的原生输出编码)
fn is_gbk_lead(b: u8) -> bool {
    (0x81..=0xFE).contains(&b)
}
fn is_gbk_trail(b: u8) -> bool {
    (0x40..=0xFE).contains(&b) && b != 0x7F
}

/// 流式字节解码:优先 UTF-8(npm/docker 等现代工具);非法序列尝试按 GBK
/// 双字节消费(中文 Windows 的系统级错误文案);仍不匹配用替换字符逐字节跳过。
/// 尾部不完整的多字节序列(两种编码都可能被 read 切半)留存等待下一块。
#[derive(Default)]
struct StreamDecoder {
    carry: Vec<u8>,
}

impl StreamDecoder {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.carry.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.carry) {
                Ok(s) => {
                    out.push_str(s);
                    self.carry.clear();
                    break;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    // valid 之前必为合法 UTF-8(from_utf8 已校验)
                    out.push_str(std::str::from_utf8(&self.carry[..valid]).unwrap());
                    self.carry.drain(..valid);
                    match e.error_len() {
                        // 尾部不完整的多字节序列,等下一次 push
                        None => break,
                        Some(_) => {
                            if self.carry.len() >= 2
                                && is_gbk_lead(self.carry[0])
                                && is_gbk_trail(self.carry[1])
                            {
                                let (s, _, _) = encoding_rs::GBK.decode(&self.carry[..2]);
                                out.push_str(&s);
                                self.carry.drain(..2);
                            } else if self.carry.len() == 1 && is_gbk_lead(self.carry[0]) {
                                break; // GBK 第二字节尚未到达
                            } else {
                                out.push('\u{FFFD}');
                                self.carry.drain(..1);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// EOF 冲刷:残留字节按 UTF-8 有损解码(不完整序列落替换字符)
    fn flush(&mut self) -> String {
        if self.carry.is_empty() {
            return String::new();
        }
        let out = String::from_utf8_lossy(&self.carry).into_owned();
        self.carry.clear();
        out
    }
}

/// 构造一次性命令的 PTY 启动参数。与常驻 Shell 分离,命令执行完即退出。
///
/// macOS:登录 Shell(不读 rc 就无法用 nvm/fnm/volta 这类 shell 函数工具),
/// 命令串经环境变量传入并对它做 shell 引号转义(避免拼进 `-c` 时被二次解析),
/// 输出前插一条哨兵行,由 `CommandSentinelReader` 在读取端剥离
/// (rc 回显/motd/`set -x` 全部被哨兵挡在输出之外)。
///
/// Windows / Linux:保持原有实现不变(本轮只覆盖 macOS 命令会话)。
fn build_command_pty_command(
    shell: ShellKind,
    command: &str,
    cwd: &str,
) -> (CommandBuilder, Option<String>) {
    #[cfg(windows)]
    let mut cmd = match shell {
        ShellKind::Cmd => {
            let mut c = CommandBuilder::new("cmd");
            let flat = crate::commands::open::flatten_multiline(Some(command), shell.separator());
            let command = flat.as_deref().unwrap_or(command);
            // portable-pty 按 MSVC 规则把内嵌双引号转义为 \"，cmd 不识别这种转义。
            // 先用环境变量占位,让 cmd 在剥掉 /S /C 的外层引号后再还原,
            // 保留带空格的可执行路径、参数引号及原有 %VAR% 展开语义。
            let mut argument = command.replace('"', "%REPOMEOW_CMD_QUOTE%");
            // MSVC 规则还会翻倍被外层引号包裹的尾部反斜杠,同样延后还原。
            if argument.ends_with('\\') {
                argument.pop();
                argument.push_str("%REPOMEOW_CMD_BACKSLASH%");
            }
            c.args(["/D", "/S", "/C"]);
            c.arg(argument);
            c.env("REPOMEOW_CMD_QUOTE", "\"");
            c.env("REPOMEOW_CMD_BACKSLASH", "\\");
            c
        }
        ShellKind::PowerShell => {
            let ps = crate::commands::open::find_powershell().unwrap_or("powershell");
            let script =
                format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; {command}");
            let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            use base64::Engine as _;
            let b64 = base64::engine::general_purpose::STANDARD.encode(utf16);
            let mut c = CommandBuilder::new(ps);
            c.args(["-NoLogo", "-NoProfile", "-EncodedCommand", &b64]);
            c
        }
        ShellKind::GitBash => {
            let bash = crate::commands::open::find_git_bash().unwrap_or_else(|| "bash".into());
            use base64::Engine as _;
            let b64 = base64::engine::general_purpose::STANDARD.encode(command.as_bytes());
            let mut c = CommandBuilder::new(bash);
            c.arg("-c");
            c.arg(format!("source <(echo {b64} | base64 -d)"));
            c
        }
    };
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let mut cmd = {
        let _ = shell;
        let mut c = CommandBuilder::new("sh");
        c.arg("-c");
        c.arg(command);
        c
    };
    // macOS:登录 Shell 跑命令。`-ilc` = 交互式(读 rc,所以 nvm/fnm 等
    // shell hook 工具可用)+ 登录(读 profile,补全 PATH)+ 执行命令。
    // 命令经环境变量传递并用 printf %q 式转义,不拼进命令串。
    #[cfg(target_os = "macos")]
    let (cmd, sentinel) = {
        // macOS 固定走登录 Shell(不看 shell 设置:cmd/powershell/gitbash 都是
        // Windows 概念)。此处显式忽略,避免 unused 告警。
        let _ = shell;
        let sentinel = format!("{CMD_SENTINEL_PREFIX}{}", sentinel_token());
        // 命令原文**不摊平**、原样交给 `eval`:
        // 摊平(`flatten_multiline` 把换行换成 `; `)会把 heredoc、跨行的
        // 引号/续行弄坏(`cat <<EOF\nhello\nEOF` 变成 `cat <<EOF; hello; EOF`),
        // 而自定义命令是多行 textarea(`CommandEditor.vue`),旧 `sh -c` 路径
        // 是原样传原文的,摊平属于本轮新增的行为退化。
        // `eval` 里多行本来就成立,所以这里根本不需要摊平这一步。
        let script = macos_command_script();
        let mut c = CommandBuilder::new(user_login_shell());
        c.args(["-ilc", &script]);
        c.env(CMD_ENV_NAME, command);
        c.env(CMD_SENTINEL_ENV, &sentinel);
        c.cwd(cwd);
        c.env("TERM", "xterm-256color");
        (c, Some(sentinel))
    };
    #[cfg(not(target_os = "macos"))]
    let (cmd, sentinel) = {
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        (cmd, None)
    };
    (cmd, sentinel)
}

/// 交互式 shell 的 ConPTY 启动参数。伪终端下提示符/回显/行编辑由 shell 自绘
/// (pwsh 走 PSReadLine,cmd 走 conhost 行输入,bash 走 readline),
/// 不再需要管道模式的 `-Command -` 静默读法与前端逐行编辑。
fn build_interactive_pty_command(shell: ShellKind, cwd: &str) -> CommandBuilder {
    #[cfg(windows)]
    let mut cmd = match shell {
        ShellKind::Cmd => {
            let mut c = CommandBuilder::new("cmd");
            c.arg("/K");
            c
        }
        ShellKind::PowerShell => {
            let ps = crate::commands::open::find_powershell().unwrap_or("powershell");
            let mut c = CommandBuilder::new(ps);
            c.args(["-NoLogo", "-NoProfile"]);
            c
        }
        ShellKind::GitBash => {
            let bash = crate::commands::open::find_git_bash().unwrap_or_else(|| "bash".into());
            let mut c = CommandBuilder::new(bash);
            c.arg("-i");
            c
        }
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let _ = shell;
        let mut c = CommandBuilder::new("sh");
        c.arg("-i");
        c
    };
    cmd.cwd(cwd);
    cmd.env("TERM", "xterm-256color");
    cmd
}

fn spawn_err(e: impl std::fmt::Display) -> AppError {
    AppError::coded(ErrorCode::TerminalSpawnFailed, e.to_string())
}

/// 所有会话均通过 PTY 拉起,保证子进程检测到 TTY 并启用交互能力。
fn launch_session(app: &AppHandle, spec: &SessionSpec) -> AppResult<Launched> {
    let shell = spec.shell.unwrap_or_else(|| resolve_shell(app));
    let (cmd, sentinel) = build_session_pty_command(shell, spec);
    launch_pty_with_sentinel(cmd, sentinel)
}

/// 命令会话的哨兵剥离读取器(macOS 登录 Shell 专用)。
///
/// 问题是真实的:改用 `-ilc` 之后,用户的 `.zshrc` 会先执行自己那一套
/// (`set -x` 的 trace、插件提示、motd、`command_not_found_handler` 之类),
/// 这些都会出现在命令输出前面,用户看到的就是一堆与本次命令无关的噪音。
///
/// 做法:脚本先打一行带唯一 token 的哨兵,本读取器丢弃哨兵之前的所有字节,
/// 并只丢弃哨兵那一行本身;之后的内容原样放行。token 唯一,所以命令自己
/// 打印同样前缀也不会被误截(它必然出现在哨兵之后)。
struct CommandSentinelReader {
    inner: Box<dyn Read + Send>,
    sentinel: String,
    /// 还没遇到哨兵时为 false:此时读到的一切都丢弃
    armed: bool,
    /// 已通过但不能跨块放行的字节(哨兵行尾部 / 半读的 token)。
    /// 注意它不是「哨兵之前的所有字节」:已被排除的整行会即时丢弃(见 `read`),
    /// 这里只留最后一行未结束的尾巴,所以内存与 rc 噪音总量无关。
    pending: Vec<u8>,
    /// 累计读到的字节数(含已丢弃的前缀),只用于 16 KiB 兜底判定 ——
    /// 不能用 `pending.len()`,因为它现在会被即时裁剪,永远到不了阈值。
    seen: usize,
}

impl CommandSentinelReader {
    #[cfg(target_os = "macos")]
    fn new(inner: Box<dyn Read + Send>, sentinel: String) -> Self {
        Self {
            inner,
            sentinel,
            armed: false,
            pending: Vec::new(),
            seen: 0,
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[allow(dead_code)]
    fn new(inner: Box<dyn Read + Send>, sentinel: String) -> Self {
        Self {
            inner,
            sentinel,
            armed: false,
            pending: Vec::new(),
            seen: 0,
        }
    }

    /// 从累积字节里找哨兵行;找到则返回「该行之后」的偏移(含行尾换行)。
    ///
    /// **必须按整行相等匹配,不能用子串/滑窗匹配**。原因是有真实反例的:
    /// 用户的 rc 里开 `set -x`(p10k / oh-my-zsh / 调试期常见)时,shell 会把
    /// 每条命令的 trace 打到屏幕上,于是哨兵行**之前**先出现一行
    /// `+zsh:1> printf '%s\n' REPOMEOW_CMD_OUT_123-0` —— 串搜索会命中这行
    /// trace 里的 token,从那之后切,结果是把哨兵行本身和自己后面的 trace
    /// 一起漏给用户(既没剥离噪音,又把内部标识暴露出来)。
    /// 整行匹配时 trace 行以 `+` 开头、整行不等于 token,因此不会被误命中,
    /// 只有真正被 printf 打出来的那一行(整行恰等于 token)才命中。
    ///
    /// 只认同「已经读到行尾」的行:跨 read 被切两半的哨兵行要等下一块补齐。
    fn find_sentinel(&self) -> Option<usize> {
        let bytes = &self.pending;
        let sentinel = self.sentinel.as_bytes();
        if sentinel.is_empty() {
            return None;
        }
        let mut start = 0;
        while let Some(offset) = bytes[start..].iter().position(|b| *b == b'\n') {
            let end = start + offset;
            let mut line = &bytes[start..end];
            // `set -x` 的 trace 走到这里也不会命中;这里只容忍 Windows 风格 CRLF
            // (登录 Shell 输出是 LF,但 PTY 在某些转发路径上可能补 \r)
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            if line == sentinel {
                // 返回行尾换行之后:哨兵行连同换行整行丢弃,输出不以空行开头
                return Some(end + 1);
            }
            start = end + 1;
        }
        None
    }
}

impl Read for CommandSentinelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if !self.armed {
                // 未命中哨兵:继续读,累积到能判断为止;一次读满一个块,
                // 既避免无谓的多次小读,也保证跨块的哨兵能被拼起来
                let mut buf = [0u8; 8192];
                let n = match self.inner.read(&mut buf)? {
                    0 => {
                        // rc 直接把 shell 弄挂了 / 根本没产出:当成空输出,让会话正常结束
                        self.armed = true;
                        self.pending.clear();
                        return Ok(0);
                    }
                    n => n,
                };
                self.pending.extend_from_slice(&buf[..n]);
                self.seen += n;
                if let Some(after) = self.find_sentinel() {
                    self.armed = true;
                    // 哨兵行连同它的换行一起丢掉(整行匹配已经把行尾算进去了)
                    self.pending.drain(..after);
                } else if self.seen > 16 * 1024 {
                    // 兜底:哨兵迟迟不出现(脚本被用户 rc 覆盖 / rc 把 shell 弄挂)时,
                    // 不能永久丢弃后续字节,否则用户连命令的报错都看不到。
                    // 放弃「等哨兵」直接放行 pending(其中只剩最后一段未结束的行;
                    // 之前已判定不是哨兵的整行在下面被即时丢弃,不会在此涌出)。
                    self.armed = true;
                } else {
                    // 还没命中:把已读完的整行就地丢弃,只留最后一行未结束的尾巴。
                    // 这样 `pending` 的长度与 rc 噪音总量无关(重度 .zshrc 打几十 KB
                    // 也不会堆积),同时下一块仍然能和这半行拼起来。
                    // 连一个换行都没有时整块都是同一行的前缀,原样留着等下一块
                    if let Some(last_nl) = self.pending.iter().rposition(|b| *b == b'\n') {
                        self.pending.drain(..last_nl + 1);
                    }
                }
                continue;
            }
            if self.pending.is_empty() {
                // 已 armed:直接透传,零拷贝路径
                return self.inner.read(out);
            }
            let n = self.pending.len().min(out.len());
            out[..n].copy_from_slice(&self.pending[..n]);
            self.pending.drain(..n);
            return Ok(n);
        }
    }
}

/// 返回 (启动参数, 哨兵 token):哨兵只在 macOS 命令会话存在(读取端据此剥离 rc 回显)。
fn build_session_pty_command(
    shell: ShellKind,
    spec: &SessionSpec,
) -> (CommandBuilder, Option<String>) {
    let (mut cmd, sentinel) = if spec.interactive {
        (build_interactive_pty_command(shell, &spec.cwd), None)
    } else {
        build_command_pty_command(shell, &spec.command, &spec.cwd)
    };
    // Finder/Dock 启动的进程只有系统 PATH,用登录 shell 的 PATH 补全 PTY 环境。
    #[cfg(target_os = "macos")]
    if let Some(path) = crate::commands::toolchain::macos_child_path() {
        cmd.env("PATH", path);
    }
    // CommandBuilder 在 Windows 构造时已实时读取注册表环境;显式 JAVA_HOME 最后覆盖。
    if let Some(home) = spec
        .java_home
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.env("JAVA_HOME", home.replace('"', ""));
    }
    (cmd, sentinel)
}

/// 独立于 AppHandle 的 PTY 启动路径,便于对真实子进程交互做回归验证。
/// PTY 启动入口:`sentinel` 为 Some 时在读取链路前插一层哨兵剥离。
fn launch_pty_with_sentinel(cmd: CommandBuilder, sentinel: Option<String>) -> AppResult<Launched> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 30,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(spawn_err)?;
    let writer = Arc::new(Mutex::new(pair.master.take_writer().map_err(spawn_err)?));
    // 输出经查询拦截器转发:ESC[6n 即答应答并剥离,防止前端迟到应答被显示
    let reader = PtyQueryReader {
        inner: pair.master.try_clone_reader().map_err(spawn_err)?,
        answers: spawn_answer_writer(writer.clone()),
        seq: Vec::new(),
        ready: VecDeque::new(),
    };
    let reader: Box<dyn Read + Send> = match sentinel {
        Some(sentinel) => Box::new(CommandSentinelReader::new(Box::new(reader), sentinel)),
        None => Box::new(reader),
    };
    let child = pair.slave.spawn_command(cmd).map_err(spawn_err)?;
    // 从端句柄在 spawn 后立即释放,避免句柄占用影响子进程退出检测
    drop(pair.slave);
    Ok(Launched {
        child,
        readers: vec![reader],
        writer: Some(writer),
        master: Some(pair.master),
    })
}

/// 结束进程树:Windows 用 taskkill /T 连带子进程(npm 脚本常派生 node 子进程,
/// 只杀 shell 会留下孤儿);其他平台退回 kill 主进程
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = hidden(Command::new("taskkill"))
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").arg("-9").arg(pid.to_string()).output();
    }
}

/// 光标查询应答写入线程主体:从队列取应答写入 PTY 输入端,写失败(会话已结束)静默忽略。
/// 队列由读取线程持有发送端,读取线程结束(EOF)后发送端 drop、队列关闭,本线程排空后退出
fn answer_writer_loop(rx: mpsc::Receiver<Vec<u8>>, writer: Arc<Mutex<Box<dyn Write + Send>>>) {
    for answer in rx {
        if let Ok(mut guard) = writer.lock() {
            let _ = guard.write_all(&answer);
            let _ = guard.flush();
        }
    }
}

/// 启动应答写入专职线程,返回发送端(交给 PtyQueryReader 持有)。
/// 应答不能在输出读取线程里同步写:输入管道写满时写入会阻塞,读取线程一旦停摆,
/// ConPTY 输出失去排水 → conhost/子进程输出背压 → 子进程更不会读输入,三方互锁;
/// 专职线程被拖住只影响应答时延,不传导回输出排水
fn spawn_answer_writer(writer: Arc<Mutex<Box<dyn Write + Send>>>) -> mpsc::Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || answer_writer_loop(rx, writer));
    tx
}

/// PTY 输出查询拦截:shell(PSReadLine 等)会向终端发光标位置查询 `ESC[6n` 并
/// 短超时等待应答。若交由前端 xterm 应答,一个 IPC 往返的延迟即超过等待窗口,
/// 迟到的应答会被 shell 当作键入文本显示出来(表现为提示符后出现 `[1;1R`)。
/// 因此在后端即刻应答(经专职线程写入输入端,读取线程不做任何输入写),
/// 并把查询本体从转发流剥离(xterm 看不到就不会重复应答)。
/// 同理拦截焦点上报开关 `ESC[?1004h/l`:ConPTY 不识别 xterm 回传的焦点事件
/// (`ESC[I`/`ESC[O`),会当作键入文本显示在提示符后。
struct PtyQueryReader {
    inner: Box<dyn Read + Send>,
    /// 光标查询应答队列的发送端,由专职线程取出写入 PTY 输入端
    answers: mpsc::Sender<Vec<u8>>,
    /// ESC 序列累积缓冲(空 = 普通转发态);查询可能被 read 切开,需跨块拼接
    seq: Vec<u8>,
    /// 已决待转发字节
    ready: VecDeque<u8>,
}

impl PtyQueryReader {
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
            // 应答内容仅用于能力探测,shell 不依赖真实光标坐标;入队即返回,
            // 实际写入见 answer_writer_loop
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
                // ESC 单独出现:等下一字节判断是否 CSI
                1 => {}
                // ESC + '[':CSI 头,继续累积参数(注意 '[' 本身在终止字节范围内)
                2 if b == b'[' => {}
                // CSI 终止字节(0x40~0x7e)到达,序列完整
                _ if (0x40..=0x7e).contains(&b) => self.resolve_seq(),
                // ESC + 其他单字符(如 ESC 7):到达终止范围或长度兜底时放行
                // 异常长序列兜底放行,避免缓冲无限增长
                _ if self.seq.len() >= 32 => self.resolve_seq(),
                _ => {}
            }
        }
    }
}

impl Read for PtyQueryReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.ready.is_empty() {
                let mut buf = [0u8; 4096];
                match self.inner.read(&mut buf)? {
                    // 流结束:未决的暂存字节原样交出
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

fn spawn_reader(
    app: AppHandle,
    mgr: Arc<TerminalManager>,
    id: u64,
    generation: u64,
    mut reader: impl Read + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut decoder = StreamDecoder::default();
        let mut buf = [0u8; 8192];
        let push_chunk = |chunk: String| -> bool {
            if chunk.is_empty() {
                return true;
            }
            {
                let mut sessions = mgr.lock();
                let Some(entry) = sessions.get_mut(&id) else {
                    return false;
                };
                // 重启后的旧线程迟到输出:丢弃,避免污染新会话缓冲
                if entry.generation != generation {
                    return false;
                }
                push_output(entry, chunk.clone());
            }
            let _ = app.emit(OUTPUT_EVENT, serde_json::json!({ "id": id, "data": chunk }));
            true
        };
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if !push_chunk(decoder.push(&buf[..n])) {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        push_chunk(decoder.flush());
    });
}

fn spawn_waiter(
    app: AppHandle,
    mgr: Arc<TerminalManager>,
    id: u64,
    generation: u64,
    mut child: SessionChild,
) {
    std::thread::spawn(move || {
        let exit_code = child.wait().ok().map(|status| {
            if status.success() {
                0
            } else {
                status.exit_code() as i32
            }
        });
        finish_session(&mgr, id, generation, exit_code, |info| {
            let _ = app.emit(SESSION_CHANGED_EVENT, info);
        });
    });
}

/// 退出状态与事件在同一把锁内提交,避免旧退出事件在新一轮启动之后才广播。
fn finish_session(
    mgr: &TerminalManager,
    id: u64,
    generation: u64,
    exit_code: Option<i32>,
    emit: impl FnOnce(&TerminalSessionInfo),
) {
    let mut sessions = mgr.lock();
    let Some(entry) = sessions.get_mut(&id) else {
        return;
    };
    if entry.generation != generation {
        return; // 旧进程退出(restart 后),状态已由新代数接管
    }
    entry.writer = None;
    entry.master = None; // 关闭 PTY 主端,释放 ConPTY 句柄
    entry.info.finished_at = Some(now_ts());
    if entry.stop_requested {
        entry.info.status = TerminalSessionStatus::Stopped;
    } else {
        entry.info.exit_code = exit_code;
        entry.info.status = TerminalSessionStatus::Exited;
    }
    emit(&entry.info);
}

/// 登记新会话并接管子进程句柄(reader/waiter 线程 + 事件广播)
fn register_launch(
    app: &AppHandle,
    mgr: &Arc<TerminalManager>,
    generation: u64,
    info: TerminalSessionInfo,
    spec: SessionSpec,
    launched: Launched,
) -> TerminalSessionInfo {
    let id = info.id;
    let Launched {
        child,
        readers,
        writer,
        master,
    } = launched;
    let pid = child.process_id().unwrap_or(0);
    {
        let mut sessions = mgr.lock();
        sessions.insert(
            id,
            SessionEntry {
                info: info.clone(),
                generation,
                pid,
                writer,
                master,
                spec,
                stop_requested: false,
                output: VecDeque::new(),
                output_chars: 0,
            },
        );
        // 先广播启动,再启动 waiter,避免短命令的退出事件先于 running 到达。
        let _ = app.emit(SESSION_CHANGED_EVENT, &info);
    }
    for reader in readers {
        spawn_reader(app.clone(), mgr.clone(), id, generation, reader);
    }
    spawn_waiter(app.clone(), mgr.clone(), id, generation, child);
    info
}

/// 在项目内置终端执行命令。
/// cwd 缺省为项目根 path(monorepo 子包内执行 npm run 时传子目录);
/// java_home 非空时以进程环境注入 JAVA_HOME;kind/label 仅用于前端分组展示。
#[cfg_attr(target_os = "macos", tauri::command(async))]
#[cfg_attr(not(target_os = "macos"), tauri::command)]
// #[tauri::command] 参数名即前端 IPC 契约(项目/命令/工作目录/JAVA_HOME/分组),
// 前端「运行脚本」与「自定义命令」两条入口共用,合并成结构体会破坏调用方。
#[allow(clippy::too_many_arguments)]
pub fn run_command_session(
    app: AppHandle,
    manager: State<'_, Arc<TerminalManager>>,
    project_id: i64,
    project_name: String,
    path: String,
    command: String,
    cwd: Option<String>,
    java_home: Option<String>,
    kind: Option<String>,
    label: Option<String>,
) -> AppResult<TerminalSessionInfo> {
    run_command_session_impl(
        &app,
        manager.inner(),
        project_id,
        &project_name,
        &path,
        &command,
        cwd.as_deref(),
        java_home.as_deref(),
        kind.as_deref(),
        label.as_deref(),
    )
}

/// 同一工作目录的路径写法归一后比较;Windows 路径额外忽略 ASCII 大小写。
fn same_work_dir(a: &str, b: &str) -> bool {
    let a = crate::path_util::clean_str(a);
    let b = crate::path_util::clean_str(b);
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

/// npm/docker/自定义命令重复执行时复用原 Tab;若曾有多个,优先重启仍在运行的最新会话。
/// AI 的 create_terminal_tab 与 Java 命令保留显式新建语义,不参与复用。
fn reusable_command_session_id(
    manager: &Arc<TerminalManager>,
    project_id: i64,
    command: &str,
    cwd: &str,
    kind: Option<&str>,
) -> Option<u64> {
    let kind = kind?;
    if !matches!(kind, "npm" | "docker" | "custom") {
        return None;
    }
    manager
        .lock()
        .values()
        .filter(|entry| {
            !entry.info.interactive
                && entry.info.project_id == project_id
                && entry.info.kind == kind
                && entry.info.command == command
                && same_work_dir(&entry.info.cwd, cwd)
        })
        .max_by_key(|entry| {
            (
                entry.info.status == TerminalSessionStatus::Running,
                entry.info.started_at,
                entry.info.id,
            )
        })
        .map(|entry| entry.info.id)
}

/// 内嵌命令会话的创建入口:前端 IPC、CLI 与项目问答工具共用。
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_command_session_impl(
    app: &AppHandle,
    manager: &Arc<TerminalManager>,
    project_id: i64,
    project_name: &str,
    path: &str,
    command: &str,
    cwd: Option<&str>,
    java_home: Option<&str>,
    kind: Option<&str>,
    label: Option<&str>,
) -> AppResult<TerminalSessionInfo> {
    let work_dir = cwd.unwrap_or(path);
    if !std::path::Path::new(&work_dir).is_dir() {
        return Err(AppError::coded(ErrorCode::ScriptDirNotFound, work_dir));
    }
    let _run_guard = manager.run_lock.lock().unwrap();
    if let Some(id) = reusable_command_session_id(manager, project_id, command, work_dir, kind) {
        return restart_command_session_locked(app, manager, id);
    }
    let mgr = manager.clone();
    let id = mgr.next_id.fetch_add(1, Ordering::Relaxed) + 1;
    let spec = SessionSpec {
        command: command.to_string(),
        cwd: work_dir.to_string(),
        java_home: java_home.map(str::to_string),
        interactive: false,
        shell: None,
    };
    let launched = launch_session(app, &spec)?;
    let info = TerminalSessionInfo {
        id,
        project_id,
        project_name: project_name.to_string(),
        label: label
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| spec.command.clone()),
        kind: kind.unwrap_or("shell").to_string(),
        command: spec.command.clone(),
        interactive: false,
        cwd: spec.cwd.clone(),
        status: TerminalSessionStatus::Running,
        exit_code: None,
        started_at: now_ts(),
        finished_at: None,
    };
    let info = register_launch(app, &mgr, 0, info, spec, launched);
    mgr.prune();
    Ok(info)
}

/// 在当前项目(或选中的 worktree)目录手动打开可输入命令的 shell 会话。
/// shell 为前端显式选择的类型(cmd/powershell/gitbash),缺省按设置项;不可用时回退 cmd。
#[cfg_attr(target_os = "macos", tauri::command(async))]
#[cfg_attr(not(target_os = "macos"), tauri::command)]
pub fn create_shell_session(
    app: AppHandle,
    manager: State<'_, Arc<TerminalManager>>,
    project_id: i64,
    project_name: String,
    path: String,
    shell: Option<String>,
) -> AppResult<TerminalSessionInfo> {
    if !std::path::Path::new(&path).is_dir() {
        return Err(AppError::coded(ErrorCode::ScriptDirNotFound, path));
    }
    let mgr = manager.inner().clone();
    let id = mgr.next_id.fetch_add(1, Ordering::Relaxed) + 1;
    let shell_kind = match shell {
        Some(choice) => resolve_shell_choice(Some(choice)),
        None => resolve_shell(&app),
    };
    #[cfg(windows)]
    let label = shell_kind.label().to_string();
    #[cfg(not(windows))]
    let label = "Shell".to_string();
    let spec = SessionSpec {
        command: String::new(),
        cwd: path,
        java_home: None,
        interactive: true,
        shell: Some(shell_kind),
    };
    let launched = launch_session(&app, &spec)?;
    let info = TerminalSessionInfo {
        id,
        project_id,
        project_name,
        label: label.clone(),
        kind: "shell".into(),
        command: label,
        interactive: true,
        cwd: spec.cwd.clone(),
        status: TerminalSessionStatus::Running,
        exit_code: None,
        started_at: now_ts(),
        finished_at: None,
    };
    let info = register_launch(&app, &mgr, 0, info, spec, launched);
    mgr.prune();
    Ok(info)
}

/// 全部会话:运行中优先,其余按启动时间倒序
#[tauri::command]
pub fn list_command_sessions(manager: State<'_, Arc<TerminalManager>>) -> Vec<TerminalSessionInfo> {
    list_command_sessions_impl(manager.inner())
}

/// 全部会话:运行中优先,其余按启动时间倒序。
pub(crate) fn list_command_sessions_impl(
    manager: &Arc<TerminalManager>,
) -> Vec<TerminalSessionInfo> {
    let sessions = manager.lock();
    let mut list: Vec<TerminalSessionInfo> = sessions.values().map(|e| e.info.clone()).collect();
    list.sort_by(|a, b| {
        (b.status == TerminalSessionStatus::Running)
            .cmp(&(a.status == TerminalSessionStatus::Running))
            .then(b.started_at.cmp(&a.started_at))
    });
    list
}

/// 回放会话输出缓冲(前端打开详情页时一次性拉取,此后走事件增量)
#[tauri::command]
pub fn get_command_session_output(
    manager: State<'_, Arc<TerminalManager>>,
    id: u64,
) -> AppResult<String> {
    get_command_session_output_impl(manager.inner(), id)
}

/// 回放会话输出缓冲(前端打开详情页时一次性拉取,此后走事件增量)。
pub(crate) fn get_command_session_output_impl(
    manager: &Arc<TerminalManager>,
    id: u64,
) -> AppResult<String> {
    let sessions = manager.lock();
    let entry = sessions.get(&id).ok_or_else(|| session_not_found(id))?;
    Ok(entry.output.iter().map(String::as_str).collect())
}

/// 停止会话(整棵树);进程退出后 waiter 把状态归为 stopped
#[tauri::command]
pub fn stop_command_session(manager: State<'_, Arc<TerminalManager>>, id: u64) -> AppResult<()> {
    stop_command_session_impl(manager.inner(), id)
}

/// 停止会话(整棵树);进程退出后 waiter 把状态归为 stopped。
pub(crate) fn stop_command_session_impl(manager: &Arc<TerminalManager>, id: u64) -> AppResult<()> {
    let mut sessions = manager.lock();
    let entry = sessions.get_mut(&id).ok_or_else(|| session_not_found(id))?;
    if entry.info.status == TerminalSessionStatus::Running {
        entry.stop_requested = true;
        kill_tree(entry.pid);
    }
    Ok(())
}

/// 重启会话:运行中先整棵树停止,再以原参数重新拉起;会话 id 不变,
/// 输出缓冲清空,代数递增使旧线程迟到事件失效
#[cfg_attr(target_os = "macos", tauri::command(async))]
#[cfg_attr(not(target_os = "macos"), tauri::command)]
pub fn restart_command_session(
    app: AppHandle,
    manager: State<'_, Arc<TerminalManager>>,
    id: u64,
) -> AppResult<TerminalSessionInfo> {
    restart_command_session_impl(&app, manager.inner(), id)
}

/// 重启会话:运行中先整棵树停止,再以原参数重新拉起;会话 id 不变,
/// 输出缓冲清空,代数递增使旧线程迟到事件失效。前端 IPC 与项目问答工具共用。
pub(crate) fn restart_command_session_impl(
    app: &AppHandle,
    manager: &Arc<TerminalManager>,
    id: u64,
) -> AppResult<TerminalSessionInfo> {
    let _run_guard = manager.run_lock.lock().unwrap();
    restart_command_session_locked(app, manager, id)
}

/// 调用方持有 run_lock,整个停止与重新拉起过程不会与其他重启交错。
fn restart_command_session_locked(
    app: &AppHandle,
    manager: &Arc<TerminalManager>,
    id: u64,
) -> AppResult<TerminalSessionInfo> {
    let mgr = manager.clone();
    let spec = {
        let mut sessions = mgr.lock();
        let entry = sessions.get_mut(&id).ok_or_else(|| session_not_found(id))?;
        // 必须在停止旧进程之前失效旧 reader/waiter;新 PTY 拉起期间也不能发布旧停止状态。
        entry.generation += 1;
        if entry.info.status == TerminalSessionStatus::Running {
            entry.stop_requested = true;
            kill_tree(entry.pid);
        }
        entry.writer = None;
        entry.master = None;
        SessionSpec {
            command: entry.spec.command.clone(),
            cwd: entry.spec.cwd.clone(),
            java_home: entry.spec.java_home.clone(),
            interactive: entry.spec.interactive,
            shell: entry.spec.shell,
        }
    };
    let launched = match launch_session(app, &spec) {
        Ok(l) => l,
        Err(e) => {
            // 重启拉起失败:会话标记为启动失败,保留在列表里供用户查看/重试
            {
                let mut sessions = mgr.lock();
                let entry = sessions.get_mut(&id).ok_or_else(|| session_not_found(id))?;
                entry.info.status = TerminalSessionStatus::SpawnFailed;
                entry.info.finished_at = Some(now_ts());
                let _ = app.emit(SESSION_CHANGED_EVENT, &entry.info);
            }
            return Err(e);
        }
    };
    let Launched {
        child,
        readers,
        writer,
        master,
    } = launched;
    let (info, generation) = {
        let mut sessions = mgr.lock();
        let entry = sessions.get_mut(&id).ok_or_else(|| session_not_found(id))?;
        entry.pid = child.process_id().unwrap_or(0);
        entry.writer = writer;
        entry.master = master;
        entry.stop_requested = false;
        entry.output.clear();
        entry.output_chars = 0;
        entry.info.status = TerminalSessionStatus::Running;
        entry.info.exit_code = None;
        entry.info.started_at = now_ts();
        entry.info.finished_at = None;
        let _ = app.emit(SESSION_CHANGED_EVENT, &entry.info);
        (entry.info.clone(), entry.generation)
    };
    for reader in readers {
        spawn_reader(app.clone(), mgr.clone(), id, generation, reader);
    }
    spawn_waiter(app.clone(), mgr.clone(), id, generation, child);
    Ok(info)
}

/// PTY 输入统一换行:Enter、LF/CRLF 多行粘贴均映射为单个 CR。
/// 焦点上报不是键盘输入,不应写进 ConPTY 被显示成字面字符。
fn normalize_pty_input(data: &str) -> Option<String> {
    if data == "\x1b[I" || data == "\x1b[O" {
        return None;
    }
    Some(data.replace("\r\n", "\n").replace('\n', "\r"))
}

/// 向会话 PTY 输入端写入(xterm 键盘输入);会话已结束时静默忽略。
#[tauri::command]
pub fn write_command_session(
    manager: State<'_, Arc<TerminalManager>>,
    id: u64,
    data: String,
) -> AppResult<()> {
    write_command_session_impl(manager.inner(), id, &data)
}

/// 前端键盘输入与 CLI 输入共用的 PTY 写入入口。
pub(crate) fn write_command_session_impl(
    manager: &Arc<TerminalManager>,
    id: u64,
    data: &str,
) -> AppResult<()> {
    let writer = {
        let sessions = manager.lock();
        let entry = sessions.get(&id).ok_or_else(|| session_not_found(id))?;
        entry.writer.clone()
    };
    if let (Some(writer), Some(input)) = (writer, normalize_pty_input(data)) {
        let mut guard = writer.lock().unwrap();
        // 子进程已退出但 waiter 尚未清理句柄时写入会 EPIPE,按静默处理。
        let _ = guard.write_all(input.as_bytes());
        let _ = guard.flush();
    }
    Ok(())
}

/// 同步会话的 PTY 尺寸(前端 xterm fit 后调用)。
#[tauri::command]
pub fn resize_command_session(
    manager: State<'_, Arc<TerminalManager>>,
    id: u64,
    rows: u16,
    cols: u16,
) -> AppResult<()> {
    let sessions = manager.lock();
    let entry = sessions.get(&id).ok_or_else(|| session_not_found(id))?;
    if let Some(master) = &entry.master {
        let _ = master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }
    Ok(())
}

/// 从注册表移除会话(运行中的先停止);前端「清除已结束」逐条调用
#[tauri::command]
pub fn remove_command_session(manager: State<'_, Arc<TerminalManager>>, id: u64) -> AppResult<()> {
    let mut sessions = manager.lock();
    let Some(entry) = sessions.get_mut(&id) else {
        return Err(session_not_found(id));
    };
    if entry.info.status == TerminalSessionStatus::Running {
        entry.stop_requested = true;
        kill_tree(entry.pid);
    }
    sessions.remove(&id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command_entry(
        id: u64,
        kind: &str,
        status: TerminalSessionStatus,
        started_at: i64,
    ) -> SessionEntry {
        SessionEntry {
            info: TerminalSessionInfo {
                id,
                project_id: 1,
                project_name: "demo".into(),
                label: kind.into(),
                kind: kind.into(),
                command: "run demo".into(),
                interactive: false,
                cwd: "D:/repo".into(),
                status,
                exit_code: None,
                started_at,
                finished_at: None,
            },
            generation: 0,
            pid: 0,
            writer: None,
            master: None,
            spec: SessionSpec {
                command: "run demo".into(),
                cwd: "D:/repo".into(),
                java_home: None,
                interactive: false,
                shell: None,
            },
            stop_requested: false,
            output: VecDeque::new(),
            output_chars: 0,
        }
    }

    #[test]
    fn repeated_project_commands_reuse_matching_session() {
        let manager = Arc::new(TerminalManager::default());
        for (id, kind, status) in [
            (1, "npm", TerminalSessionStatus::Running),
            (2, "docker", TerminalSessionStatus::Exited),
            (3, "custom", TerminalSessionStatus::Stopped),
        ] {
            manager
                .lock()
                .insert(id, command_entry(id, kind, status, id as i64));
            assert_eq!(
                reusable_command_session_id(&manager, 1, "run demo", "D:/repo/", Some(kind)),
                Some(id),
                "{kind} 运行中与已结束会话都应复用"
            );
        }

        assert_eq!(
            reusable_command_session_id(&manager, 2, "run demo", "D:/repo", Some("npm")),
            None,
            "其他项目不复用"
        );
        assert_eq!(
            reusable_command_session_id(&manager, 1, "other", "D:/repo", Some("npm")),
            None,
            "其他命令不复用"
        );
        assert_eq!(
            reusable_command_session_id(&manager, 1, "run demo", "D:/elsewhere", Some("npm")),
            None,
            "其他工作目录不复用"
        );
        assert_eq!(
            reusable_command_session_id(&manager, 1, "run demo", "D:/repo", Some("java")),
            None,
            "Java 保留新建语义"
        );
        assert_eq!(
            reusable_command_session_id(&manager, 1, "run demo", "D:/repo", Some("ai")),
            None,
            "AI 保留新建语义"
        );
    }

    #[test]
    fn old_waiter_cannot_publish_stopped_during_restart_or_after_spawn_failure() {
        let manager = TerminalManager::default();
        let mut entry = command_entry(1, "npm", TerminalSessionStatus::Running, 1);
        // 旧进程已请求停止,新一代正在拉起,尚未重置 stop_requested。
        entry.stop_requested = true;
        entry.generation = 1;
        manager.lock().insert(1, entry);

        for status in [
            TerminalSessionStatus::Running,
            TerminalSessionStatus::SpawnFailed,
        ] {
            manager.lock().get_mut(&1).unwrap().info.status = status;
            finish_session(&manager, 1, 0, Some(1), |_| {
                panic!("旧进程不得广播停止事件");
            });
            let sessions = manager.lock();
            assert_eq!(sessions[&1].info.status, status);
            assert_eq!(sessions[&1].info.finished_at, None);
        }
    }

    #[test]
    fn current_waiter_commits_status_and_event_before_unlocking() {
        let manager = TerminalManager::default();
        manager.lock().insert(
            1,
            command_entry(1, "npm", TerminalSessionStatus::Running, 1),
        );
        let mut emitted = false;
        finish_session(&manager, 1, 0, Some(7), |info| {
            assert!(
                manager.sessions.try_lock().is_err(),
                "广播必须与状态更新保持原子顺序"
            );
            assert_eq!(info.status, TerminalSessionStatus::Exited);
            assert_eq!(info.exit_code, Some(7));
            assert!(info.finished_at.is_some());
            emitted = true;
        });
        assert!(emitted);

        manager.lock().get_mut(&1).unwrap().stop_requested = true;
        finish_session(&manager, 1, 0, Some(1), |info| {
            assert_eq!(info.status, TerminalSessionStatus::Stopped);
        });
    }

    #[test]
    fn reuse_prefers_latest_running_session() {
        let manager = Arc::new(TerminalManager::default());
        manager.lock().insert(
            1,
            command_entry(1, "npm", TerminalSessionStatus::Running, 10),
        );
        manager.lock().insert(
            2,
            command_entry(2, "npm", TerminalSessionStatus::Exited, 20),
        );
        // 运行中优先于启动时间
        assert_eq!(
            reusable_command_session_id(&manager, 1, "run demo", "D:/repo", Some("npm")),
            Some(1)
        );
        manager.lock().insert(
            3,
            command_entry(3, "npm", TerminalSessionStatus::Running, 30),
        );
        assert_eq!(
            reusable_command_session_id(&manager, 1, "run demo", "D:/repo", Some("npm")),
            Some(3)
        );
    }

    #[cfg(windows)]
    #[test]
    fn reuse_normalizes_windows_work_dir() {
        let manager = Arc::new(TerminalManager::default());
        manager.lock().insert(
            1,
            command_entry(1, "npm", TerminalSessionStatus::Running, 1),
        );
        assert_eq!(
            reusable_command_session_id(&manager, 1, "run demo", "d:\\repo\\", Some("npm")),
            Some(1)
        );
    }

    #[test]
    fn pty_input_normalizes_enter_and_paste_without_duplicate_lines() {
        assert_eq!(normalize_pty_input("o\r").as_deref(), Some("o\r"));
        assert_eq!(
            normalize_pty_input("a\nb\r\nc\r").as_deref(),
            Some("a\rb\rc\r")
        );
        assert_eq!(normalize_pty_input("\x03").as_deref(), Some("\x03"));
        assert_eq!(normalize_pty_input("\x1b[A").as_deref(), Some("\x1b[A"));
        assert_eq!(normalize_pty_input("\x1b[I"), None);
        assert_eq!(normalize_pty_input("\x1b[O"), None);
    }

    /// 使用真实 PTY 读写,同时验证命令退出后不会留下常驻 Shell。
    /// 哨兵不为空时与生产路径一样插一层剥离读取器,从而让测试覆盖
    /// 「rc 回显被真正丢掉」这件事,而不只是构建参数。
    fn exercise_pty_command_with_sentinel(
        cmd: CommandBuilder,
        sentinel: Option<String>,
        input: Option<(&str, &str)>,
    ) -> (String, i32) {
        let Launched {
            mut child,
            readers,
            writer,
            mut master,
        } = launch_pty_with_sentinel(cmd, sentinel).unwrap();
        let (tx, rx) = mpsc::channel();
        for mut reader in readers {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut output = Vec::new();
        let mut sent = false;
        let mut exit_code = None;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(chunk) => output.extend(chunk),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) if exit_code.is_some() => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if let Some((prompt, data)) = input {
                if !sent && String::from_utf8_lossy(&output).contains(prompt) {
                    let mut guard = writer.as_ref().unwrap().lock().unwrap();
                    guard
                        .write_all(normalize_pty_input(data).unwrap().as_bytes())
                        .unwrap();
                    guard.flush().unwrap();
                    sent = true;
                }
            }
            if exit_code.is_none() {
                if let Some(status) = child.try_wait().unwrap() {
                    exit_code = Some(status.exit_code() as i32);
                    // ConPTY 的最后一屏在关闭主端时排空,reader 继续收集到 EOF。
                    master.take();
                }
            }
        }
        let text = String::from_utf8_lossy(&output).into_owned();
        if exit_code.is_none() {
            // reader 也可能先于 try_wait 观察到退出;有界等待,失败时杀掉测试进程。
            while std::time::Instant::now() < deadline {
                if let Some(status) = child.try_wait().unwrap() {
                    exit_code = Some(status.exit_code() as i32);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if exit_code.is_none() {
                kill_tree(child.process_id().unwrap_or(0));
                let _ = child.wait();
            }
        }
        drop(master);
        assert!(input.is_none() || sent, "未收到输入提示: {text:?}");
        (
            text.clone(),
            exit_code.unwrap_or_else(|| panic!("命令未自动退出: {text:?}")),
        )
    }

    /// TZD-186 B 组 #3:macOS 命令会话必须走登录 Shell,且 rc 回显不能污染输出。
    ///
    /// 用 `ZDOTDIR` 造一个带噪音的 `.zprofile`(模拟用户 rc 里的 motd / set -x /
    /// 插件提示),再跑一条命令。断言两件事:
    /// 1) 输出里只有命令自己的结果,rc 噪音一条都不剩(哨兵真被读取端剥离);
    /// 2) 命令退出码与输出都正常(登录 Shell 没有因为 rc 而卡住或吞掉输出)。
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_command_session_strips_login_shell_rc_noise() {
        let profile_dir = std::env::temp_dir().join(format!(
            "repomeow-rc-noise-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&profile_dir).unwrap();
        // rc 噪音:越多越能证明哨兵把它们全吃掉了
        std::fs::write(
            profile_dir.join(".zprofile"),
            "echo RC_NOISE_MOTD\n\
             echo RC_NOISE_PLUGIN_LOADED\n\
             printf 'RC_NOISE_progress:[####      ]\\n'\n",
        )
        .unwrap();

        // 与上一条同理:显式 zsh + 生产同款的「哨兵 + eval 环境变量」,
        // 否则 CI runner 的 $SHELL 是 bash 时 .zprofile 根本不会被读到,
        // 这条用例会「因为没有噪音可剥离」而假通过。
        let sentinel = format!("{CMD_SENTINEL_PREFIX}{}", sentinel_token());
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.args(["-ilc", &macos_command_script()]);
        cmd.env(
            CMD_ENV_NAME,
            "printf 'REAL_OUTPUT:%s\\n' \"$((40+2))\"; exit 3",
        );
        cmd.env(CMD_SENTINEL_ENV, &sentinel);
        cmd.cwd(".");
        cmd.env("ZDOTDIR", &profile_dir);
        // 让哨兵剥离链路也在场(生产路径同款)
        let (output, exit_code) = exercise_pty_command_with_sentinel(cmd, Some(sentinel), None);

        let _ = std::fs::remove_dir_all(&profile_dir);

        assert_eq!(exit_code, 3, "命令退出码被登录 Shell 改写: {output:?}");
        assert!(
            output.contains("REAL_OUTPUT:42"),
            "命令输出丢失: {output:?}"
        );
        // 关键断言:rc 噪音必须一条都不剩
        for noise in [
            "RC_NOISE_MOTD",
            "RC_NOISE_PLUGIN_LOADED",
            "RC_NOISE_progress",
        ] {
            assert!(
                !output.contains(noise),
                "rc 回显未剥离,输出里仍能看到 {noise}: {output:?}"
            );
        }
    }

    /// TZD-186 B 组 P1 固定回归:rc 里开 `set -x` 时,剥离仍必须成立。
    ///
    /// 这条用例是质检用**真实 PTY 抓字节**复现出来的缺陷,补上是为了让
    /// 「测试有爪子」这件事真正覆盖到 `set -x` —— 上面那条 rc-noise 用例只喂了
    /// `echo` 噪音,恰好绕开了这一情形,所以旧实现下它绿而缺陷在。
    ///
    /// `set -x` 会让 shell 把每条命令的 trace 打到屏幕上,顺序是:
    /// ```
    /// +zsh:1> printf '%s\n' REPOMEOW_CMD_OUT_<pid>-<n>   ← trace 里先出现 token
    /// REPOMEOW_CMD_OUT_<pid>-<n>                          ← 真正的哨兵行
    /// +zsh:1> eval 'echo REAL_OUTPUT:42'                  ← 哨兵之后的 trace
    /// +(eval):1> echo REAL_OUTPUT:42
    /// REAL_OUTPUT:42
    /// ```
    /// 旧实现用子串滑窗找 token,于是命中在**第一行 trace** 里,从那之后切 ——
    /// 结果哨兵行本身和它后面的 trace 全漏给用户。整行锚定匹配才不会被 trace
    /// 行(整行不等于 token)误命中。
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_command_session_strips_rc_noise_even_with_xtrace() {
        let profile_dir = std::env::temp_dir().join(format!(
            "repomeow-rc-xtrace-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&profile_dir).unwrap();
        // rc 只开 trace,不产生别的噪音 —— 这样失败时只剩「trace 泄漏」一种解释
        std::fs::write(profile_dir.join(".zprofile"), "set -x\n").unwrap();

        let sentinel = format!("{CMD_SENTINEL_PREFIX}{}", sentinel_token());
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.args(["-ilc", &macos_command_script()]);
        cmd.env(CMD_ENV_NAME, "printf 'REAL_OUTPUT:%s\\n' \"$((40+2))\"");
        cmd.env(CMD_SENTINEL_ENV, &sentinel);
        cmd.cwd(".");
        cmd.env("ZDOTDIR", &profile_dir);
        let (output, exit_code) =
            exercise_pty_command_with_sentinel(cmd, Some(sentinel.clone()), None);

        let _ = std::fs::remove_dir_all(&profile_dir);

        assert_eq!(exit_code, 0, "`set -x` 下命令未正常结束: {output:?}");
        assert!(
            output.contains("REAL_OUTPUT:42"),
            "命令输出丢失: {output:?}"
        );
        // 核心断言一:哨兵 token(内部标识)绝不能出现在用户终端里
        assert!(
            !output.contains(CMD_SENTINEL_PREFIX),
            "哨兵行泄漏给用户了(token {} 出现在输出里): {output:?}",
            sentinel
        );
        // 核心断言二:哨兵之后的 trace 也不能漏
        assert!(
            !output.contains("+zsh:") && !output.contains("+(eval):"),
            "`set -x` 的 trace 未被剥离: {output:?}"
        );
    }

    /// 整行锚定匹配的单元级反例:质检给的那串真实 PTY 字节直接喂给读取器。
    /// 与上面那条的真实 PTY 用例互补 —— 一条钉「端到端」,一条钉「匹配策略」。
    #[cfg(target_os = "macos")]
    #[test]
    fn sentinel_reader_ignores_token_that_only_appears_inside_trace_line() {
        let sentinel = "REPOMEOW_CMD_OUT_123-0".to_string();
        // 顺序与真实 PTY 一致:trace 在先,哨兵行在后,然后才是命令输出
        // 前半段是 `set -x` 下真实存在的 trace(哨兵行之前);后半段是哨兵行
        // 之后的命令输出。生产脚本在同一步里已用 `set +x` 掐掉哨兵之后的 trace
        // (见 `macos_command_script`),所以这里不再构造哨兵后的 trace 行 ——
        // 读取端的职责只是「别被哨兵之前的 trace 里的 token 误命中」。
        let raw = format!(
            "+zsh:1> printf '%s\\n' {sentinel}\n\
             +zsh:1> set +x\n\
             {sentinel}\n\
             REAL_OUTPUT:42\n"
        );
        let mut reader =
            CommandSentinelReader::new(Box::new(std::io::Cursor::new(raw.into_bytes())), sentinel);
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(
            out, "REAL_OUTPUT:42\n",
            "读取器应只放行命令自身输出;实际放行: {out:?}"
        );
    }

    /// 多行命令必须原样执行:heredoc 在应用内嵌终端里也要成立。
    /// 摊平(`; ` 连接)会把 `cat <<EOF / hello / EOF` 变成
    /// `cat <<EOF; hello; EOF`,heredoc 直接坏掉 —— 这条用例钉住「不摊平」。
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_command_session_runs_multiline_heredoc() {
        let profile_dir = std::env::temp_dir().join(format!(
            "repomeow-rc-heredoc-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&profile_dir).unwrap();
        std::fs::write(profile_dir.join(".zprofile"), "").unwrap();

        let command = "cat <<EOF\nheredoc_line_one\nheredoc_line_two\nEOF";
        let sentinel = format!("{CMD_SENTINEL_PREFIX}{}", sentinel_token());
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.args(["-ilc", &macos_command_script()]);
        cmd.env(CMD_ENV_NAME, command);
        cmd.env(CMD_SENTINEL_ENV, &sentinel);
        cmd.cwd(".");
        cmd.env("ZDOTDIR", &profile_dir);
        let (output, exit_code) = exercise_pty_command_with_sentinel(cmd, Some(sentinel), None);

        let _ = std::fs::remove_dir_all(&profile_dir);

        assert_eq!(exit_code, 0, "多行命令执行失败: {output:?}");
        assert!(
            output.contains("heredoc_line_one") && output.contains("heredoc_line_two"),
            "heredoc 被摊平破坏(命令原文必须原样交给 eval): {output:?}"
        );
    }

    /// 反证:哨兵为 None(等同修复前的旧实现)时,rc 噪音会留在输出里。
    /// 这条用例保证上面那条断言真的能抓到问题,而不是恒真。
    #[cfg(target_os = "macos")]
    #[test]
    fn rc_noise_leaks_without_sentinel_reader() {
        let profile_dir = std::env::temp_dir().join(format!(
            "repomeow-rc-noise-ctl-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&profile_dir).unwrap();
        std::fs::write(profile_dir.join(".zprofile"), "echo RC_NOISE_MOTD_CTL\n").unwrap();

        // 走登录 Shell 但故意不给哨兵 → 读取端不剥离
        let script = "printf 'REAL_OUTPUT:%s\\n' \"$((1+1))\"";
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.args(["-ilc", script]);
        cmd.cwd(".");
        cmd.env("ZDOTDIR", &profile_dir);
        cmd.env("TERM", "xterm-256color");
        let (output, _code) = exercise_pty_command_with_sentinel(cmd, None, None);

        let _ = std::fs::remove_dir_all(&profile_dir);
        assert!(
            output.contains("RC_NOISE_MOTD_CTL"),
            "对照组应当看得到 rc 噪音(否则剥离测试没有意义): {output:?}"
        );
    }

    /// 登录 Shell 让 nvm 这类 shell 函数可用(修前的 `sh -c` 里它不存在)
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_command_session_can_use_shell_function_tools() {
        // `type nvm` 在 rc 未加载时失败;为了不依赖测试机的 nvm 是否安装,
        // 用一个只在 rc 里定义的 shell 函数代替,语义等价且可复现。
        let profile_dir = std::env::temp_dir().join(format!(
            "repomeow-rc-fn-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&profile_dir).unwrap();
        std::fs::write(
            profile_dir.join(".zprofile"),
            "repomeow_rc_only_tool() { printf 'RC_FN_AVAILABLE\\n'; }\n",
        )
        .unwrap();

        // 不直接用 build_command_pty_command:它按**进程** $SHELL 选壳,而本测试
        // 要注入自定义 ZDOTDIR;这里按生产同款的「哨兵 + eval 环境变量」约定
        // 手工构造 zsh 命令,断言「rc 里定义的 shell 函数可用」这件事本身。
        let sentinel = format!("{CMD_SENTINEL_PREFIX}{}", sentinel_token());
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.args(["-ilc", &macos_command_script()]);
        cmd.env(CMD_ENV_NAME, "repomeow_rc_only_tool");
        cmd.env(CMD_SENTINEL_ENV, &sentinel);
        cmd.cwd(".");
        cmd.env("ZDOTDIR", &profile_dir);
        let (output, exit_code) = exercise_pty_command_with_sentinel(cmd, Some(sentinel), None);
        let _ = std::fs::remove_dir_all(&profile_dir);

        assert_eq!(exit_code, 0, "登录 Shell 未执行到 rc 函数: {output:?}");
        assert!(
            output.contains("RC_FN_AVAILABLE"),
            "rc 里定义的 shell 函数不可用(说明走的不是登录 Shell): {output:?}"
        );
    }

    #[test]
    fn command_pty_accepts_input_and_preserves_exit_code() {
        #[cfg(windows)]
        let command = "set /p REPOMEOW_INPUT=READY_FOR_INPUT: & set REPOMEOW_INPUT & exit /b 7";
        #[cfg(not(windows))]
        let command = "printf READY_FOR_INPUT:; read REPOMEOW_INPUT; printf 'REPOMEOW_INPUT=%s\\n' \"$REPOMEOW_INPUT\"; exit 7";
        let (cmd, sentinel) = build_command_pty_command(ShellKind::Cmd, command, ".");
        let (output, exit_code) = exercise_pty_command_with_sentinel(
            cmd,
            sentinel,
            Some(("READY_FOR_INPUT:", "hello-pty\r")),
        );
        assert!(
            output.contains("REPOMEOW_INPUT=hello-pty"),
            "输入未被命令处理: {output:?}"
        );
        assert_eq!(exit_code, 7);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pty_sessions_find_commands_from_macos_login_shell_path() {
        use std::os::unix::fs::PermissionsExt;

        // 用子进程模拟 Finder 的 PATH,避免改动其他用例共享的环境和登录 shell 缓存。
        if std::env::var_os("REPOMEOW_TEST_PTY_LOGIN_PATH").is_none() {
            let profile_dir = std::env::temp_dir()
                .join(format!("repomeow-pty-login-path-{}", std::process::id()));
            std::fs::create_dir(&profile_dir).unwrap();
            std::fs::write(
                profile_dir.join(".zprofile"),
                "export PATH=\"$ZDOTDIR:$PATH\"\n",
            )
            .unwrap();
            let tool = profile_dir.join("repomeow-pty-path-test");
            std::fs::write(&tool, "#!/bin/sh\nprintf 'PTY_PATH_OK\\n'\n").unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
            let result = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "commands::terminal::tests::pty_sessions_find_commands_from_macos_login_shell_path",
                ])
                .env("REPOMEOW_TEST_PTY_LOGIN_PATH", "1")
                .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
                .env("SHELL", "/bin/zsh")
                .env("ZDOTDIR", &profile_dir)
                .output();
            std::fs::remove_dir_all(profile_dir).unwrap();
            let result = result.unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }

        for interactive in [false, true] {
            let spec = SessionSpec {
                command: "repomeow-pty-path-test".into(),
                cwd: ".".into(),
                java_home: None,
                interactive,
                shell: None,
            };
            let (mut cmd, sentinel) = build_session_pty_command(ShellKind::Cmd, &spec);
            cmd.env_remove("ENV");
            cmd.env("PS1", "REPOMEOW_PTY_PROMPT> ");
            let input =
                interactive.then_some(("REPOMEOW_PTY_PROMPT> ", "repomeow-pty-path-test; exit\r"));
            let (output, exit_code) = exercise_pty_command_with_sentinel(cmd, sentinel, input);
            assert_eq!(exit_code, 0, "{output:?}");
            assert!(output.contains("PTY_PATH_OK"), "{output:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn command_pty_cmd_preserves_quotes_variables_and_trailing_backslash() {
        let command = "echo \"quoted %REPOMEOW_TEST_VALUE%\"\necho C:\\test\\";
        let (mut cmd, sentinel) = build_command_pty_command(ShellKind::Cmd, command, ".");
        cmd.env("REPOMEOW_TEST_VALUE", "expanded value");
        let (output, exit_code) = exercise_pty_command_with_sentinel(cmd, sentinel, None);
        assert!(
            output.contains("\"quoted expanded value\""),
            "引号或变量展开错误: {output:?}"
        );
        assert!(
            output.contains("C:\\test\\\r\n"),
            "尾部反斜杠被改写: {output:?}"
        );
        assert_eq!(exit_code, 0);
    }

    #[cfg(windows)]
    #[test]
    fn command_pty_cmd_supports_quoted_executable_path() {
        let command = format!("\"{}\" /D /C exit 9", std::env::var("COMSPEC").unwrap());
        let (cmd, sentinel) = build_command_pty_command(ShellKind::Cmd, &command, ".");
        let (output, exit_code) = exercise_pty_command_with_sentinel(cmd, sentinel, None);
        assert_eq!(exit_code, 9, "带引号的可执行路径未正确执行: {output:?}");
    }

    #[cfg(windows)]
    #[test]
    fn command_pty_powershell_sees_console_and_accepts_input() {
        let command = "Write-Output ('TTY:' + (-not [Console]::IsInputRedirected) + ':' + (-not [Console]::IsOutputRedirected)); $value = Read-Host 'READY_FOR_INPUT:'; Write-Output ('INPUT_RECEIVED:' + $value); exit 6";
        let (cmd, sentinel) = build_command_pty_command(ShellKind::PowerShell, command, ".");
        let (output, exit_code) = exercise_pty_command_with_sentinel(
            cmd,
            sentinel,
            Some(("READY_FOR_INPUT:", "hello-pty\r")),
        );
        assert!(
            output.contains("TTY:True:True"),
            "子进程未检测到 TTY: {output:?}"
        );
        assert!(
            output.contains("INPUT_RECEIVED:hello-pty"),
            "输入未被命令处理: {output:?}"
        );
        assert_eq!(exit_code, 6);
    }

    #[cfg(windows)]
    #[test]
    fn command_pty_gitbash_sees_tty_and_accepts_input() {
        // Git Bash 是可选 Shell;没有安装时由生产路径回退到 cmd。
        if crate::commands::open::find_git_bash().is_none() {
            return;
        }
        let command = "test -t 0 && test -t 1 && printf 'TTY:yes\\n'; printf READY_FOR_INPUT:; IFS= read -r value; printf 'INPUT_RECEIVED:%s\\n' \"$value\"; exit 8";
        let (cmd, sentinel) = build_command_pty_command(ShellKind::GitBash, command, ".");
        let (output, exit_code) = exercise_pty_command_with_sentinel(
            cmd,
            sentinel,
            Some(("READY_FOR_INPUT:", "hello-pty\r")),
        );
        assert!(output.contains("TTY:yes"), "子进程未检测到 TTY: {output:?}");
        assert!(
            output.contains("INPUT_RECEIVED:hello-pty"),
            "输入未被命令处理: {output:?}"
        );
        assert_eq!(exit_code, 8);
    }

    /// 需要本机已安装 Node/pnpm 和前端依赖;不启动浏览器,只验证真实 Vite CLI 的 q 指令。
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn command_pty_vite_shortcut_smoke() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let (mut cmd, sentinel) = build_command_pty_command(
            ShellKind::Cmd,
            "pnpm exec vite --host 127.0.0.1 --port 0 --strictPort --clearScreen false",
            root.to_str().unwrap(),
        );
        cmd.env_remove("CI");
        let (output, exit_code) =
            exercise_pty_command_with_sentinel(cmd, sentinel, Some(("show help", "q\r")));
        assert!(output.contains("Local:"), "Vite 启动失败: {output:?}");
        assert_eq!(exit_code, 0, "Vite 快捷键退出失败: {output:?}");
    }

    #[test]
    fn decoder_utf8_split_multibyte() {
        let mut d = StreamDecoder::default();
        // "中" 的 UTF-8 是 E4 B8 AD,切成两块推送
        let first = d.push(&[0xE4, 0xB8]);
        assert_eq!(first, "", "不完整序列应留存等待");
        let second = d.push(&[0xAD]);
        assert_eq!(second, "中");
    }

    #[test]
    fn decoder_gbk_fallback() {
        let mut d = StreamDecoder::default();
        // "中文" 的 GBK 编码:D6 D0 CE C4(C4 C4 是"哪",曾因测试数据写错而恒失败)
        assert_eq!(d.push(&[0xD6, 0xD0, 0xCE, 0xC4]), "中文");
    }

    #[test]
    fn decoder_gbk_split_across_reads() {
        let mut d = StreamDecoder::default();
        assert_eq!(d.push(&[0xD6]), "", "GBK 首字节应等待第二字节");
        assert_eq!(d.push(&[0xD0]), "中");
    }

    #[test]
    fn decoder_mixed_ascii_gbk_and_invalid() {
        let mut d = StreamDecoder::default();
        // "ok: " + GBK "中" + 非法字节 0xFF
        assert_eq!(d.push(b"ok: \xD6\xD0\xFF"), "ok: 中\u{FFFD}");
    }

    #[test]
    fn decoder_utf8_content_not_misread_as_gbk() {
        let mut d = StreamDecoder::default();
        let s = "vite v5.0 就绪 ✓";
        assert_eq!(d.push(s.as_bytes()), s);
    }

    #[test]
    fn output_buffer_capped() {
        let mut entry = SessionEntry {
            info: TerminalSessionInfo {
                id: 1,
                project_id: 1,
                project_name: "p".into(),
                label: "l".into(),
                kind: "shell".into(),
                command: "c".into(),
                interactive: false,
                cwd: ".".into(),
                status: TerminalSessionStatus::Running,
                exit_code: None,
                started_at: 0,
                finished_at: None,
            },
            generation: 0,
            pid: 0,
            writer: None,
            master: None,
            spec: SessionSpec {
                command: "c".into(),
                cwd: ".".into(),
                java_home: None,
                interactive: false,
                shell: None,
            },
            stop_requested: false,
            output: VecDeque::new(),
            output_chars: 0,
        };
        for _ in 0..300 {
            push_output(&mut entry, "x".repeat(2000));
        }
        assert!(entry.output_chars <= MAX_OUTPUT_CHARS);
        assert!(!entry.output.is_empty());
    }

    /// 渲染行为诊断(手动):`cargo test -- --ignored pty_resize_diag --nocapture`。
    /// 模拟前端时序(spawn 后立刻 resize 到面板行数 → 执行真实命令),
    /// 转储原始输出流,用于核对 ConPTY 的重绘/清屏序列。
    #[test]
    #[ignore]
    fn pty_resize_diag() {
        // 临时目录放一个无依赖的 package.json,模拟 pnpm i 快速路径
        let tmp = std::env::temp_dir().join("repomeow-pty-diag");
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(
            tmp.join("package.json"),
            "{\"name\":\"diag\",\"private\":true}",
        )
        .unwrap();
        let tmp_str = tmp.to_string_lossy().to_string();

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let mut reader = PtyQueryReader {
            inner: pair.master.try_clone_reader().unwrap(),
            answers: spawn_answer_writer(writer.clone()),
            seq: Vec::new(),
            ready: VecDeque::new(),
        };
        let mut child = pair
            .slave
            .spawn_command(build_interactive_pty_command(
                ShellKind::PowerShell,
                &tmp_str,
            ))
            .unwrap();
        // spawn 后立刻 resize,与前端挂载时序一致
        let _ = pair.master.resize(PtySize {
            rows: 16,
            cols: 110,
            pixel_width: 0,
            pixel_height: 0,
        });
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let drain = |secs: u64, label: &str, output: &mut Vec<u8>| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
            while std::time::Instant::now() < deadline {
                if let Ok(chunk) = rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    output.extend_from_slice(&chunk);
                }
            }
            let text = String::from_utf8_lossy(output);
            eprintln!("=== {label} ===\n{}", text.escape_default());
        };
        let run = |cmd: &str, writer: &Arc<Mutex<Box<dyn Write + Send>>>| {
            if let Ok(mut guard) = writer.lock() {
                let _ = guard.write_all(cmd.as_bytes());
            }
        };
        let mut output = Vec::new();
        drain(3, "启动(resize 后)", &mut output);
        run("pnpm -v\r", &writer);
        drain(3, "pnpm -v", &mut output);
        run("1..40 | ForEach-Object { \"line-$_\" }\r", &writer);
        drain(4, "灌满 40 行(视口 16 行)", &mut output);
        run("echo step-x\r", &writer);
        drain(3, "满屏后执行命令", &mut output);
        let _ = child.kill();
    }

    /// 手动冒烟(需本机装有 pwsh):`cargo test -- --ignored pty_pwsh_smoke`。
    /// 经 ConPTY 真实拉起 PowerShell,验证 PtyQueryReader 自动应答光标查询后
    /// 提示符正常出现、命令可执行,且查询/应答不泄露到转发流。
    #[test]
    #[ignore]
    fn pty_pwsh_smoke() {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let mut reader = PtyQueryReader {
            inner: pair.master.try_clone_reader().unwrap(),
            answers: spawn_answer_writer(writer.clone()),
            seq: Vec::new(),
            ready: VecDeque::new(),
        };
        let mut child = pair
            .slave
            .spawn_command(build_interactive_pty_command(ShellKind::PowerShell, "."))
            .unwrap();
        // 读线程持续汇集输出,主线程带超时轮询检查
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut output: Vec<u8> = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut prompted = false;
        let mut done = false;
        while std::time::Instant::now() < deadline {
            if let Ok(chunk) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
                output.extend_from_slice(&chunk);
            }
            let text = String::from_utf8_lossy(&output);
            if !prompted && text.contains("PS ") {
                prompted = true;
                if let Ok(mut guard) = writer.lock() {
                    guard.write_all(b"echo pty-ok\r").unwrap();
                }
            }
            // 回显里也会出现 pty-ok,以第二个提示符(命令执行完毕)为准
            if prompted && text.matches("PS ").count() >= 2 && text.contains("pty-ok") {
                done = true;
                break;
            }
        }
        let _ = child.kill();
        let text = String::from_utf8_lossy(&output);
        assert!(prompted, "未收到 PowerShell 提示符: {text:?}");
        assert!(done, "未收到 echo 执行结果: {text:?}");
        // 查询/应答/焦点上报开关都不应出现在转发流(否则会被 shell 当作键入文本显示)
        assert!(!text.contains("[6n"), "光标查询未被剥离: {text:?}");
        assert!(!text.contains("[1;1R"), "应答泄露到转发流: {text:?}");
        assert!(!text.contains("1004"), "焦点上报开关未被剥离: {text:?}");
    }

    /// 拦截器核心行为:光标查询即答应答(入队)、焦点上报开关丢弃,其余序列原样透传
    /// 记录型 mock writer:应答线程写入内容进共享缓冲供断言
    struct RecordingWriter(Arc<Mutex<Vec<u8>>>);
    impl Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// 记录型 writer 与其收到的字节。
    type RecordingWriterPair = (Arc<Mutex<Box<dyn Write + Send>>>, Arc<Mutex<Vec<u8>>>);

    fn recording_writer() -> RecordingWriterPair {
        let recorded = Arc::new(Mutex::new(Vec::<u8>::new()));
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(Box::new(RecordingWriter(recorded.clone()))));
        (writer, recorded)
    }

    /// 拦截器核心行为:光标查询即答应答、焦点上报开关丢弃,其余序列原样透传
    #[test]
    fn pty_query_filter_answers_and_strips() {
        let (answers, answer_rx) = mpsc::channel();
        let mut filter = PtyQueryReader {
            inner: Box::new(std::io::Cursor::new(
                b"hi\x1b[6nthere\x1b[?1004h\x1b[?9001h!".to_vec(),
            )),
            answers,
            seq: Vec::new(),
            ready: VecDeque::new(),
        };
        let mut out = Vec::new();
        filter.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"hithere\x1b[?9001h!");
        assert_eq!(answer_rx.try_recv(), Ok(b"\x1b[1;1R".to_vec()));
        // 查询之后只有焦点开关被丢弃,不应再产生任何应答
        assert_eq!(
            answer_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty),
            "焦点上报开关不应触发应答"
        );
    }

    /// 查询序列被 read 切开时仍要能拼出并拦截(逐字节喂入)
    #[test]
    fn pty_query_filter_handles_split_sequences() {
        struct OneByteReader {
            data: Vec<u8>,
            pos: usize,
        }
        impl Read for OneByteReader {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if self.pos < self.data.len() {
                    out[0] = self.data[self.pos];
                    self.pos += 1;
                    Ok(1)
                } else {
                    Ok(0)
                }
            }
        }
        let (answers, answer_rx) = mpsc::channel();
        let mut filter = PtyQueryReader {
            inner: Box::new(OneByteReader {
                data: b"a\x1b[6nb\x1b[?1004hc".to_vec(),
                pos: 0,
            }),
            answers,
            seq: Vec::new(),
            ready: VecDeque::new(),
        };
        let mut out = Vec::new();
        filter.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abc");
        assert_eq!(answer_rx.try_recv(), Ok(b"\x1b[1;1R".to_vec()));
    }

    /// 应答写入线程:排空队列逐条写入输入端,队列关闭后退出
    #[test]
    fn answer_writer_loop_drains_then_exits() {
        let (writer, recorded) = recording_writer();
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let handle = std::thread::spawn(move || answer_writer_loop(rx, writer));
        tx.send(b"\x1b[1;1R".to_vec()).unwrap();
        drop(tx);
        handle.join().unwrap();
        assert_eq!(*recorded.lock().unwrap(), b"\x1b[1;1R");
    }

    /// 焦点上报开关识别:单参数/组合参数拦截,其余模式放行
    #[test]
    fn filter_focus_report_toggle() {
        assert!(PtyQueryReader::is_focus_report_toggle(b"\x1b[?1004h"));
        assert!(PtyQueryReader::is_focus_report_toggle(b"\x1b[?1004l"));
        assert!(PtyQueryReader::is_focus_report_toggle(b"\x1b[?2004;1004h"));
        assert!(!PtyQueryReader::is_focus_report_toggle(b"\x1b[?9001h"));
        assert!(!PtyQueryReader::is_focus_report_toggle(b"\x1b[?25h"));
        assert!(!PtyQueryReader::is_focus_report_toggle(b"\x1b[6n"));
    }
}
