use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::*;
use crate::error::{AppError, AppResult, ErrorCode};

// ── GitHub CLI(gh)虚拟账号 ─────────────────────────────────
// 不落库、不出现在设置页账号列表;前端在「账号仓库」下拉中并入,
// 仓库列表与克隆都复用 github REST/token 链路,token 取自 `gh auth token`。
//
// 桌面应用从 Finder / Dock 启动时继承的 PATH 通常只有
// `/usr/bin:/bin:/usr/sbin:/sbin`,看不到 Homebrew(Apple Silicon `/opt/homebrew/bin`、
// Intel `/usr/local/bin`)装的 gh。因此 gh 一律按「候选绝对路径 → PATH」解析,
// 并强制用绝对路径启动,不依赖 GUI 进程的 PATH。

/// 虚拟账号 id(DB 自增 id 从 1 开始,0 不会与真实账号冲突)
pub const GH_CLI_ACCOUNT_ID: i64 = 0;

/// 状态取值:前端按此分支渲染可读状态,不再把三种失败压成空列表
pub const GH_STATE_AVAILABLE: &str = "available";
/// 未安装:候选路径与 PATH 都没找到 gh 可执行文件
pub const GH_STATE_NOT_FOUND: &str = "not_found";
/// 已安装但未登录(或 token 已失效,需重新 `gh auth login`)
pub const GH_STATE_LOGGED_OUT: &str = "logged_out";
/// 已找到 gh 但调用失败(退出码非零、输出不是预期 JSON 等)
pub const GH_STATE_FAILED: &str = "failed";
/// 探测超过等待上限:瞬时故障,既不是「未安装」也不是「调用失败」,
/// 前端据此展示「探测超时」并允许重试/沿用上次成功结果。
pub const GH_STATE_TIMEOUT: &str = "timeout";

/// `gh --version` / `gh auth token` 属本地命令,超时短一些
const LOCAL_TIMEOUT: Duration = Duration::from_secs(10);
/// `gh api ...` 要走网络,给宽一些但仍必须有界(GUI 线程不能无限等子进程)
const NETWORK_TIMEOUT: Duration = Duration::from_secs(20);

/// `gh auth status` 会联网校验 token(Windows 上偶发超过 10s),按网络命令给时限
const AUTH_STATUS_TIMEOUT: Duration = NETWORK_TIMEOUT;
/// 超时属瞬时故障,探测时多给一次机会:一次慢返回不足以判定 gh 不可用
const AUTH_STATUS_ATTEMPTS: u32 = 2;

/// gh 探测结果:设置页展示 gh 识别来源(路径/版本)与登录账号/组织,
/// 「添加项目 → 账号仓库」据此给出「未安装 / 未登录 / 调用失败」的可读状态。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GhCliStatus {
    /// GH_STATE_AVAILABLE / not_found / logged_out / failed
    pub state: String,
    /// 实际使用的 gh 绝对路径(找到时非空)
    pub gh_path: String,
    /// `gh --version` 首行(取到时非空)
    pub version: String,
    /// `gh api user` 的 login
    pub login: String,
    /// `gh api user` 的 name(可能为空,gh 允许未设置)
    pub name: String,
    /// 当前登录账号所属组织(login 列表)
    pub organizations: Vec<String>,
    /// 组织列表单独拉取失败的原因(组织拉取失败不影响整体 available)
    pub organizations_error: String,
    /// `gh auth token` 的脱敏预览(末 4 位),成功时非空
    pub token_preview: String,
    /// 失败时的错误码(`gh_cli_not_found` / `gh_cli_not_logged_in` / ...),成功为空
    pub error_code: String,
    /// 失败时的技术细节(stderr 尾部 / 解析错误),不含 token
    pub error_message: String,
    /// 本次结果是否来自缓存(未在本次调用里成功执行 gh)
    pub cached: bool,
    /// 最近一次探测超时/失败,结果沿用上次成功状态
    pub stale: bool,
    /// stale=true 时最近一次探测失败的原因(超时/调用失败细节)
    pub stale_reason: String,
    /// 本次结果对应的真实探测时间(epoch 毫秒;缓存命中保留首次探测时间)
    pub probed_at_ms: u64,
}

impl GhCliStatus {
    pub(super) fn failure(state: &str, code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            state: state.to_string(),
            gh_path: String::new(),
            version: String::new(),
            login: String::new(),
            name: String::new(),
            organizations: Vec::new(),
            organizations_error: String::new(),
            token_preview: String::new(),
            error_code: code.as_str().to_string(),
            error_message: detail.into(),
            cached: false,
            stale: false,
            stale_reason: String::new(),
            probed_at_ms: 0,
        }
    }
}

/// macOS 上 gh 的候选绝对路径(不含 `~/.local/bin`,那需要 HOME 展开)
#[cfg(target_os = "macos")]
const MAC_GH_CANDIDATE_DIRS: [&str; 5] = [
    // Homebrew:Apple Silicon / Intel 两种前缀
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    // Nix:单用户安装与 multiuser 默认 profile
    "/nix/var/nix/profiles/default/bin",
    // MacPorts(Intel 机器的另一套包管理器)
    "/opt/local/bin",
];

/// gh 的候选绝对路径(统一入口:新增安装位置只改这里)
#[cfg(target_os = "macos")]
pub(super) fn gh_candidate_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = MAC_GH_CANDIDATE_DIRS
        .iter()
        .map(|dir| PathBuf::from(dir).join("gh"))
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(PathBuf::from(&home).join(".local").join("bin").join("gh"));
        // Nix 单用户安装落在 ~/.nix-profile,与 HOME 相关所以不能进上面的常量
        paths.push(
            PathBuf::from(&home)
                .join(".nix-profile")
                .join("bin")
                .join("gh"),
        );
    }
    paths
}

#[cfg(windows)]
pub(super) fn gh_candidate_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(dir) = std::env::var_os(key) {
            paths.push(PathBuf::from(dir).join("GitHub CLI").join("gh.exe"));
        }
    }
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        paths.push(
            PathBuf::from(dir)
                .join("Programs")
                .join("GitHub CLI")
                .join("gh.exe"),
        );
    }
    paths
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn gh_candidate_paths() -> Vec<PathBuf> {
    ["/usr/bin/gh", "/usr/local/bin/gh", "/snap/bin/gh"]
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(windows)]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// PATH 上的 gh(按平台可执行名逐个目录查)。仅在候选绝对路径都没命中时使用,
/// 让从终端启动(或已被工具链注入登录 shell PATH)的场景仍能找到 gh。
///
/// macOS 上先叠加登录 shell 的真实 PATH(`macos_child_path`,与工具链检测同一套候选
/// 目录):GUI 冷启动继承的 PATH 只有 `/usr/bin:/bin:/usr/sbin:/sbin`,不叠加的话
/// nix / MacPorts / nvm 等写进 `.zshrc` 的目录全看不到。非 macOS 保持只看继承 PATH。
fn gh_on_path() -> Option<PathBuf> {
    let inherited = std::env::var_os("PATH")?;
    let inherited = inherited.to_string_lossy().into_owned();
    // GUI 冷启动继承的 PATH 可能没有用户 shell 里配的目录,叠加登录 shell 的结果。
    #[cfg(target_os = "macos")]
    let shell_path = shell_path_for_gh();
    #[cfg(not(target_os = "macos"))]
    let shell_path: Option<String> = None;
    gh_on_path_with(&merge_gh_search_path(&inherited, shell_path.as_deref()))
}

/// 取登录 shell 的 PATH(单独成一个函数,让「接线有没有被删」这件事能被用例钉住:
/// 直接把 `None` 写在 `gh_on_path` 里时,删掉这行只是让搜索面变小,测试不会红)。
#[cfg(target_os = "macos")]
pub(super) fn shell_path_for_gh() -> Option<String> {
    crate::commands::toolchain::macos_child_path()
}

/// 把「登录 shell PATH」与「进程继承 PATH」合成一次查找用的 PATH 值。
///
/// 顺序是**登录 shell 在前**、继承 PATH 在后:前者是用户在终端里能用的真实集合,
/// 后者是 GUI 进程碰巧拿到的(可能更小)。两者不一定互相包含,所以都要保留。
/// 任一侧为空时只返回另一侧(空串表示「这一侧没有」,不是「PATH 为空」)。
pub(super) fn merge_gh_search_path(inherited: &str, shell_path: Option<&str>) -> String {
    // 分隔符必须交给 `join_paths`:Windows 的 PATH 用 `;` 而不是 `:`,
    // 手写 `format!("{a}:{b}")` 在 Windows 上会把整串当成一个目录。
    // 两侧都是「已分隔的 PATH 值」,所以先 split 成目录再按顺序合并。
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push_value = |value: &str| {
        for dir in std::env::split_paths(value) {
            if dir.as_os_str().is_empty() || dirs.contains(&dir) {
                continue;
            }
            dirs.push(dir);
        }
    };
    if let Some(shell) = shell_path.filter(|value| !value.is_empty()) {
        push_value(shell);
    }
    if !inherited.is_empty() {
        push_value(inherited);
    }
    join_search_dirs(&dirs, inherited)
}

/// 把去重后的目录集合拼回一份 PATH 值;拼失败时退回**原样继承的 PATH**。
///
/// 单独成函数是为了让兜底方向可被用例钉住(否则它在 `merge_gh_search_path`
/// 里是一条不可达分支:输入全部来自 `split_paths`,而它按分隔符切分,不可能
/// 产出含分隔符的 path 段)。用一条含分隔符的 `PathBuf` 就能直接走到 `Err`。
pub(super) fn join_search_dirs(joined: &[PathBuf], inherited: &str) -> String {
    std::env::join_paths(joined)
        .map(|value| value.to_string_lossy().into_owned())
        // **兜底方向是渐退,不是清空**:`unwrap_or_default()` 会返回 `""`,
        // 即「PATH 被判成空」→ 搜索面归零、完全找不到 gh;而正确的保守降级是
        // 返回 `inherited`(「不叠加登录 shell PATH」)= 与改动前行为一致,
        // 工具仍可用。失败方向从「工具彻底不可用」变成「退回旧行为」。
        .unwrap_or_else(|_| inherited.to_string())
}

/// 在一份 PATH 值里找 gh(纯函数,便于用临时目录测出「真的会按名字逐个目录查」)。
pub(super) fn gh_on_path_with(path_value: &str) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["gh.exe", "gh.cmd", "gh.bat"]
    } else {
        &["gh"]
    };
    std::env::split_paths(path_value)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| {
            names
                .iter()
                .map(|name| dir.join(name))
                .find(|candidate| is_executable_file(candidate))
        })
}

/// 解析 gh 可执行文件:候选绝对路径优先,其次 PATH
pub(super) fn resolve_gh_binary() -> Option<PathBuf> {
    gh_candidate_paths()
        .into_iter()
        .find(|candidate| is_executable_file(candidate))
        .or_else(gh_on_path)
}

pub(super) fn cli_command(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    // GUI 应用无法应答交互式提示
    cmd.env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// 一次 gh 调用的原始结果:退出码与 stdout / stderr 分别保留,
/// 便于把「退出码非零」「输出解析失败」区分开(不再统一当成「没有数据」)。
pub(super) struct GhOutput {
    pub(super) success: bool,
    code: Option<i32>,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// gh 调用的失败分类
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GhError {
    /// 进程启动/等待失败(权限、系统错误)
    Spawn(String),
    /// 超过等待上限被主动杀掉(瞬时故障,与「调用失败」分开报)
    Timeout {
        args: String,
        timeout: Duration,
        retries: u32,
    },
    /// 已安装但未登录(或 token 失效,需重新 gh auth login)
    NotLoggedIn(String),
    /// 退出码非零
    Exit {
        args: String,
        code: Option<i32>,
        stderr: String,
    },
    /// 退出码为 0,但输出不是预期 JSON(与「调用失败」区分开)
    InvalidOutput { args: String, detail: String },
    /// 调用成功但凭据不完整(`gh auth token` 返回空值等)
    Incomplete(String),
}

impl GhError {
    pub(super) fn code(&self) -> ErrorCode {
        match self {
            Self::Spawn(_) => ErrorCode::GhCliSpawnFailed,
            Self::Timeout { .. } => ErrorCode::GhCliTimeout,
            Self::NotLoggedIn(_) => ErrorCode::GhCliNotLoggedIn,
            Self::Exit { .. } => ErrorCode::GhCliCommandFailed,
            Self::InvalidOutput { .. } => ErrorCode::GhCliOutputParseFailed,
            Self::Incomplete(_) => ErrorCode::GhCliIncompleteCredentials,
        }
    }

    pub(super) fn detail(&self) -> String {
        match self {
            Self::Spawn(detail) | Self::NotLoggedIn(detail) | Self::Incomplete(detail) => {
                detail.clone()
            }
            Self::Timeout {
                args,
                timeout,
                retries,
            } => {
                let mut detail = format!("gh {args} 超过 {}s 未返回", timeout.as_secs());
                if *retries > 0 {
                    detail.push_str(&format!("(已重试 {retries} 次)"));
                }
                detail
            }
            Self::Exit { args, code, stderr } => {
                let code = code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "signal".to_string());
                format!("gh {args} -> exit={code} stderr={stderr}")
            }
            Self::InvalidOutput { args, detail } => format!("gh {args}: {detail}"),
        }
    }

    pub(super) fn state(&self) -> &'static str {
        match self {
            // 超时是瞬时故障,单独一种状态:不能报成未安装/调用失败
            Self::Timeout { .. } => GH_STATE_TIMEOUT,
            // 未登录与「凭据不完整」都意味着用户需要重新 `gh auth login`
            Self::NotLoggedIn(_) | Self::Incomplete(_) => GH_STATE_LOGGED_OUT,
            _ => GH_STATE_FAILED,
        }
    }

    pub(super) fn to_app_error(&self) -> AppError {
        AppError::coded(self.code(), self.detail())
    }
}

/// gh 的 stderr 是否表示「未登录 / 凭据已失效」(而不是真正的调用失败)
pub(super) fn looks_not_logged_in(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    const MARKERS: [&str; 6] = [
        "not logged in",
        "not logged into",
        "no oauth token",
        "authentication required",
        "bad credentials",
        "http 401",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

fn tail(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let out: String = chars[chars.len().saturating_sub(max_chars)..]
        .iter()
        .collect();
    out.replace(['\r', '\n'], " ").trim().to_string()
}

/// 读取管道内容(必须在独立线程读,否则子进程写满管道会与 try_wait 轮询互锁)
fn read_stream(mut stream: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stream.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    })
}

fn join_stream(handle: Option<std::thread::JoinHandle<String>>) -> String {
    handle
        .map(|handle| handle.join().unwrap_or_default())
        .unwrap_or_default()
}

/// gh 和 glab 共用的有界进程执行器，超时终止子进程。
pub(super) fn run_cli_raw(
    mut command: Command,
    args: &[&str],
    timeout: Duration,
) -> Result<GhOutput, GhError> {
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| GhError::Spawn(error.to_string()))?;
    let stdout = child.stdout.take().map(read_stream);
    let stderr = child.stderr.take().map(read_stream);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(GhError::Timeout {
                        args: args.join(" "),
                        timeout,
                        retries: 0,
                    });
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(error) => return Err(GhError::Spawn(error.to_string())),
        }
    };
    Ok(GhOutput {
        success: status.success(),
        code: status.code(),
        stdout: join_stream(stdout).trim().to_string(),
        stderr: join_stream(stderr).trim().to_string(),
    })
}

/// 执行 gh 并要求退出码为 0,返回去空白后的 stdout;失败按五类错误返回
pub(super) fn run_gh_stdout(
    bin: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<String, GhError> {
    let out = run_cli_raw(cli_command(bin), args, timeout)?;
    if !out.success {
        let stderr = tail(&out.stderr, 400);
        return Err(if looks_not_logged_in(&out.stderr) {
            GhError::NotLoggedIn(stderr)
        } else {
            GhError::Exit {
                args: args.join(" "),
                code: out.code,
                stderr,
            }
        });
    }
    Ok(out.stdout)
}

/// 执行 gh 并在**超时**时重试:gh auth status 会联网校验 token,
/// 一次慢返回不足以判定 gh 不可用;非超时错误(未登录 / 退出码非零 /
/// 输出解析失败)立即返回,不重试(重试也不会变好)。
pub(super) fn run_gh_stdout_with_retry(
    bin: &Path,
    args: &[&str],
    timeout: Duration,
    attempts: u32,
) -> Result<String, GhError> {
    let attempts = attempts.max(1);
    let mut attempt = 1;
    loop {
        match run_gh_stdout(bin, args, timeout) {
            Ok(output) => return Ok(output),
            Err(GhError::Timeout {
                args: timeout_args,
                timeout: timeout_value,
                ..
            }) => {
                if attempt >= attempts {
                    return Err(GhError::Timeout {
                        args: timeout_args,
                        timeout: timeout_value,
                        retries: attempt - 1,
                    });
                }
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// `gh --version` 首行(形如 `gh version 2.105.0 (2026-11-17)`)
pub(super) fn version_line(output: &str) -> String {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_string()
}

/// 解析 `gh api user` 的 JSON:返回 (login, name);login 缺失视为输出不可用
pub(super) fn parse_gh_user(json: &str) -> Result<(String, String), String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("JSON 解析失败: {error}"))?;
    let login = value
        .get("login")
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if login.is_empty() {
        return Err("JSON 中缺少 login 字段".to_string());
    }
    let name = value
        .get("name")
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok((login, name))
}

/// 解析 `gh api user/orgs` 的 JSON 数组:取每个组织的 login
pub(super) fn parse_org_logins(json: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| format!("JSON 解析失败: {error}"))?;
    let items = value
        .as_array()
        .ok_or_else(|| "JSON 不是数组".to_string())?;
    Ok(items
        .iter()
        .filter_map(|item| item.get("login").and_then(|login| login.as_str()))
        .map(str::trim)
        .filter(|login| !login.is_empty())
        .map(str::to_string)
        .collect())
}

/// 已登录时补齐账号与凭据:login / name / token / 组织。
/// 供状态探测与账号行复用,避免两套 gh 调用逻辑。
fn resolve_identity(bin: &Path) -> Result<(String, String, String, Vec<String>, String), GhError> {
    let user_json = run_gh_stdout(bin, &["api", "user"], NETWORK_TIMEOUT)?;
    let (login, name) = parse_gh_user(&user_json).map_err(|detail| GhError::InvalidOutput {
        args: "api user".to_string(),
        detail,
    })?;
    let token = run_gh_stdout(bin, &["auth", "token"], LOCAL_TIMEOUT)?
        .trim()
        .to_string();
    if token.is_empty() {
        return Err(GhError::Incomplete("gh auth token 返回空值".to_string()));
    }
    let (organizations, organizations_error) =
        match run_gh_stdout(bin, &["api", "user/orgs?per_page=100"], NETWORK_TIMEOUT) {
            Ok(json) => match parse_org_logins(&json) {
                Ok(orgs) => (orgs, String::new()),
                Err(detail) => (Vec::new(), detail),
            },
            Err(error) => (Vec::new(), error.detail()),
        };
    Ok((login, name, token, organizations, organizations_error))
}

/// 「找不到 gh」时给用户看的候选位置说明。
///
/// 必须按平台分支——原先把 macOS 路径写死在所有平台上,Windows 用户会看到
/// `/opt/homebrew/bin` 这种根本不存在的目录,失去排障价值。
/// 文案生成抽成按 `GhPlatform` 参数分支的纯函数,让三种平台的措辞都能在本机
/// (macOS)被测到——用 `cfg!` 实现时本机只能跑自己那一支,另外两支要到 CI
/// 对应平台才暴露,曾让「Windows 也念 macOS 路径」这个缺陷一路绿灯。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GhPlatform {
    Windows,
    Macos,
    Linux,
}

/// 当前构建目标对应的平台(仅用于本函数;测试直接传枚举)
fn current_gh_platform() -> GhPlatform {
    if cfg!(windows) {
        GhPlatform::Windows
    } else if cfg!(target_os = "macos") {
        GhPlatform::Macos
    } else {
        GhPlatform::Linux
    }
}

pub(super) fn gh_not_found_detail_for(platform: GhPlatform) -> String {
    match platform {
        GhPlatform::Windows => {
            "未在 %ProgramFiles%\\GitHub CLI、%LOCALAPPDATA%\\Programs\\GitHub CLI 及 PATH \
             中找到 gh(安装方式:winget install GitHub.cli)"
                .to_string()
        }
        GhPlatform::Macos => {
            "未在 /opt/homebrew/bin、/usr/local/bin、/usr/bin、/nix/var/nix/profiles/default/bin、\
             /opt/local/bin、~/.nix-profile/bin、~/.local/bin 及 PATH 中找到 gh \
             (安装方式:brew install gh)"
                .to_string()
        }
        GhPlatform::Linux => "未在 /usr/bin、/usr/local/bin、/snap/bin 及 PATH 中找到 gh \
             (安装方式:参考发行版包管理器或 https://cli.github.com)"
            .to_string(),
    }
}

pub(super) fn gh_not_found_detail() -> String {
    gh_not_found_detail_for(current_gh_platform())
}

/// CLI `account cli-status` 专用:绕过会话缓存直接探测(不读写 GUI 缓存),
/// 外层 10 秒超时避免子进程联网校验卡住 CLI。
pub(crate) async fn probe_gh_status_for_cli() -> GhCliStatus {
    match tokio::time::timeout(
        Duration::from_secs(10),
        tokio::task::spawn_blocking(probe_gh_status),
    )
    .await
    {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => GhCliStatus::failure(
            GH_STATE_FAILED,
            ErrorCode::GhCliDetectFailed,
            error.to_string(),
        ),
        Err(_) => GhCliStatus::failure(
            GH_STATE_TIMEOUT,
            ErrorCode::GhCliTimeout,
            "gh status probe timed out after 10s",
        ),
    }
}

/// 探测 gh CLI 完整状态(阻塞实现,进程调用放 blocking 线程)
pub(super) fn probe_gh_status() -> GhCliStatus {
    let Some(bin) = resolve_gh_binary() else {
        return GhCliStatus::failure(
            GH_STATE_NOT_FOUND,
            ErrorCode::GhCliNotFound,
            gh_not_found_detail(),
        );
    };
    let gh_path = bin.display().to_string();
    let version = match run_gh_stdout(&bin, &["--version"], LOCAL_TIMEOUT) {
        Ok(output) => version_line(&output),
        Err(error) => {
            let mut status = GhCliStatus::failure(error.state(), error.code(), error.detail());
            status.gh_path = gh_path;
            return status;
        }
    };
    // 先用 gh auth status 区分「未登录」与「调用失败」,失败时不误报为空仓库列表;
    // 这条命令要联网校验 token,偶发慢返回时重试一次再判超时
    if let Err(error) = run_gh_stdout_with_retry(
        &bin,
        &["auth", "status"],
        AUTH_STATUS_TIMEOUT,
        AUTH_STATUS_ATTEMPTS,
    ) {
        let mut status = GhCliStatus::failure(error.state(), error.code(), error.detail());
        status.gh_path = gh_path;
        status.version = version;
        return status;
    }
    match resolve_identity(&bin) {
        Ok((login, name, token, organizations, organizations_error)) => GhCliStatus {
            state: GH_STATE_AVAILABLE.to_string(),
            gh_path,
            version,
            login,
            name,
            organizations,
            organizations_error,
            token_preview: token_preview(&token),
            error_code: String::new(),
            error_message: String::new(),
            cached: false,
            stale: false,
            stale_reason: String::new(),
            // 真实探测时间由缓存层落上,这里不填(直接调用探测为内部路径)
            probed_at_ms: 0,
        },
        Err(error) => {
            let mut status = GhCliStatus::failure(error.state(), error.code(), error.detail());
            status.gh_path = gh_path;
            status.version = version;
            status
        }
    }
}

// ── 探测结果缓存(会话内共用一份) ─────────────────────────────
// 「添加项目 → 账号仓库」与「设置 → 账号绑定」共用同一份缓存:重新打开弹窗/
// 重新进入设置页不重复调用 gh。偶发慢返回(超时)时沿用上次成功结果,而不是把
// 正常可用的 gh 显示成「调用失败 / 未检测到 gh」。

/// 可用结果缓存时长:账号/组织变动由手动「重新探测」覆盖
const SUCCESS_TTL: Duration = Duration::from_secs(300);
/// 明确不可用(未安装/未登录)的缓存时长:用户按提示修好后可手动刷新
const NEGATIVE_TTL: Duration = Duration::from_secs(60);
/// 超时/调用失败属瞬时故障:短缓存只用于节流自动重试
const TRANSIENT_TTL: Duration = Duration::from_secs(20);

/// 瞬时故障态(超时 / 调用失败):这类结果不能覆盖上次成功状态
pub(super) fn is_transient_state(state: &str) -> bool {
    matches!(state, GH_STATE_TIMEOUT | GH_STATE_FAILED)
}

fn epoch_millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// 把上次成功状态转成「沿用」形态:标记 stale 并附上本次失败原因
fn stale_available(last_available: &GhCliStatus, reason: &str) -> GhCliStatus {
    let mut served = last_available.clone();
    served.cached = true;
    served.stale = true;
    served.stale_reason = reason.trim().to_string();
    served
}

#[derive(Debug, Clone)]
struct CacheEntry {
    status: GhCliStatus,
    at: SystemTime,
}

/// gh 状态缓存。时间由调用方注入(便于用假时钟断言失效条件),不做 I/O。
#[derive(Debug)]
pub(super) struct GhStatusCache {
    /// 最近一次探测结果(含瞬时故障),用于 TTL 内直接下发与节流重试
    last: Option<CacheEntry>,
    /// 最近一次可用结果:瞬时故障时回退到它
    last_available: Option<GhCliStatus>,
}

impl GhStatusCache {
    pub(super) const fn new() -> Self {
        Self {
            last: None,
            last_available: None,
        }
    }

    fn ttl_for(state: &str) -> Duration {
        match state {
            GH_STATE_AVAILABLE => SUCCESS_TTL,
            GH_STATE_NOT_FOUND | GH_STATE_LOGGED_OUT => NEGATIVE_TTL,
            _ => TRANSIENT_TTL,
        }
    }

    /// 缓存命中时返回可直接下发的副本(cached=true);返回 None 表示需要真正探测。
    /// `force`(手动「重新探测」)跳过 TTL,但仍走单飞与「沿用上次成功」规则。
    pub(super) fn lookup(&self, now: SystemTime, force: bool) -> Option<GhCliStatus> {
        if force {
            return None;
        }
        let entry = self.last.as_ref()?;
        if now.duration_since(entry.at).unwrap_or_default() >= Self::ttl_for(&entry.status.state) {
            return None;
        }
        Some(self.serve(&entry.status))
    }

    /// 把一条缓存结果转成「可下发」形态:瞬时故障且有上次成功结果时回退到成功结果
    fn serve(&self, status: &GhCliStatus) -> GhCliStatus {
        if is_transient_state(&status.state) {
            if let Some(last_available) = self.last_available.as_ref() {
                return stale_available(last_available, &status.error_message);
            }
        }
        let mut served = status.clone();
        served.cached = true;
        served.stale = false;
        served.stale_reason = String::new();
        served
    }

    /// 记录一次真实探测结果,并返回本次应下发给前端的结果
    pub(super) fn absorb(&mut self, now: SystemTime, mut probed: GhCliStatus) -> GhCliStatus {
        probed.probed_at_ms = epoch_millis(now);
        probed.cached = false;
        probed.stale = false;
        probed.stale_reason = String::new();
        let transient = is_transient_state(&probed.state);
        // 瞬时故障不覆盖可用基线:沿用上次成功结果,只把原因附上
        let served = if transient {
            match self.last_available.as_ref() {
                Some(last_available) => stale_available(last_available, &probed.error_message),
                None => probed.clone(),
            }
        } else {
            probed.clone()
        };
        if probed.state == GH_STATE_AVAILABLE {
            self.last_available = Some(probed.clone());
        } else if !transient {
            // 未安装 / 未登录是权威结论:清掉成功基线,避免后来的超时把过期账号复活
            self.last_available = None;
        }
        self.last = Some(CacheEntry {
            status: probed,
            at: now,
        });
        served
    }
}

/// 进程内共享缓存(会话内唯一数据源)
static GH_STATUS_CACHE: std::sync::Mutex<GhStatusCache> =
    std::sync::Mutex::new(GhStatusCache::new());
/// 探测单飞:设置页与「添加项目」弹窗同时进入时只跑一次探测
static GH_PROBE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn cache_lookup(now: SystemTime, force: bool) -> Option<GhCliStatus> {
    GH_STATUS_CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .lookup(now, force)
}

fn cache_absorb(now: SystemTime, probed: GhCliStatus) -> GhCliStatus {
    GH_STATUS_CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .absorb(now, probed)
}

/// 探测 gh CLI 状态(带会话内缓存与单飞):永不靠「空列表」表示失败,
/// 失败/超时信息随状态一起返回;超时且存在上次成功结果时沿用后者。
async fn gh_status_cached(force: bool) -> AppResult<GhCliStatus> {
    // 单飞:并发调用者排队等同一份结果,后来者读到刚写入的缓存
    let _gate = GH_PROBE_GATE.lock().await;
    if let Some(served) = cache_lookup(SystemTime::now(), force) {
        return Ok(served);
    }
    let probed = tokio::task::spawn_blocking(probe_gh_status)
        .await
        .map_err(|error| AppError::coded(ErrorCode::GhCliDetectFailed, error.to_string()))?;
    Ok(cache_absorb(SystemTime::now(), probed))
}

/// 探测 gh CLI 状态。`force=true`(手动「重新探测」)绕过缓存 TTL。
/// 返回结果带 cached / stale / staleReason / probedAtMs,便于前端区分
/// 「缓存命中」「沿用上次成功」「探测超时」,不把超时报成未安装或调用失败。
#[tauri::command]
pub async fn get_gh_cli_status(force: Option<bool>) -> AppResult<GhCliStatus> {
    gh_status_cached(force.unwrap_or(false)).await
}

/// 探测 gh CLI 是否可用(已安装且已登录),可用时返回虚拟账号供前端并入账号下拉。
/// 不可用返回 Ok(None);可读状态由 `get_gh_cli_status` 提供,不在此处靠空值表达。
#[tauri::command]
pub async fn get_gh_cli_account() -> AppResult<Option<GitAccount>> {
    tokio::task::spawn_blocking(|| match gh_cli_account_row() {
        Ok(row) => Ok(Some(row_to_account(&row))),
        Err(_) => Ok(None),
    })
    .await
    .map_err(|error| AppError::coded(ErrorCode::GhCliDetectFailed, error.to_string()))?
}

/// 已登录 gh 的 (login, token);供虚拟账号行与 git_clone 凭据复用
fn gh_cli_credentials_impl() -> Result<(String, String), GhError> {
    let bin = resolve_gh_binary().ok_or_else(|| GhError::Spawn(gh_not_found_detail()))?;
    // 先确认已登录,再取 token:未登录时 gh 的 stderr 带有可识别的提示
    run_gh_stdout_with_retry(
        &bin,
        &["auth", "status"],
        AUTH_STATUS_TIMEOUT,
        AUTH_STATUS_ATTEMPTS,
    )?;
    let login = run_gh_stdout(&bin, &["api", "user"], NETWORK_TIMEOUT).and_then(|json| {
        parse_gh_user(&json)
            .map(|(login, _)| login)
            .map_err(|detail| GhError::InvalidOutput {
                args: "api user".to_string(),
                detail,
            })
    })?;
    let token = run_gh_stdout(&bin, &["auth", "token"], LOCAL_TIMEOUT)?
        .trim()
        .to_string();
    if token.is_empty() {
        return Err(GhError::Incomplete("gh auth token 返回空值".to_string()));
    }
    Ok((login, token))
}

/// gh 凭据(AppResult 形态,git_clone 用)
pub(super) fn gh_cli_credentials() -> AppResult<(String, String)> {
    gh_cli_credentials_impl().map_err(|error| error.to_app_error())
}

/// 用 gh 凭据合成一行 github 账号,供 REST 拉取链路复用
pub(super) fn gh_cli_account_row() -> AppResult<AccountRow> {
    let (username, token) = gh_cli_credentials()?;
    Ok(AccountRow {
        id: GH_CLI_ACCOUNT_ID,
        provider: "github".to_string(),
        label: "GitHub CLI".to_string(),
        base_url: "https://github.com".to_string(),
        username,
        token,
        token_invalid: false,
        created_at: 0,
        updated_at: 0,
    })
}

/// 供 git_clone 使用:取 gh CLI 的 (provider, username, token)
pub(crate) async fn gh_cli_git_credentials() -> AppResult<(String, String, String)> {
    tokio::task::spawn_blocking(|| {
        let (username, token) = gh_cli_credentials()?;
        Ok(("github".to_string(), username, token))
    })
    .await
    .map_err(|error| AppError::coded(ErrorCode::GhCliCredentialsFailed, error.to_string()))?
}
