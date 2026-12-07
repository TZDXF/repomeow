#[cfg(unix)]
use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::ExitStatus;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use std::sync::RwLock;

use crate::commands::open::hidden;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// 登录 shell 探测的超时上限:用户 rc 文件里有阻塞式交互时不能让检测卡死。
#[cfg(target_os = "macos")]
const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(5);

/// 登录 shell 探针结果的标记:输出被包在标记之间,避免 motd / 插件输出混进 PATH 解析。
#[cfg(any(target_os = "macos", test))]
const PATH_BEGIN: &str = "REPOMEOW_PATH_BEGIN:";
#[cfg(any(target_os = "macos", test))]
const PATH_END: &str = ":REPOMEOW_PATH_END";

/// 探针把 PATH 写进这个环境变量指向的临时文件:stdout/stderr 一律丢弃,
/// 既避开 rc 文件回显(`set -x`)污染解析,也让子进程退出后不存在「读管道到 EOF」
/// 的无界等待(后台孙进程持有管道不再影响返回时间)。
#[cfg(target_os = "macos")]
const PROBE_FILE_ENV: &str = "REPOMEOW_PATH_PROBE_FILE";

/// POSIX 系登录 shell(zsh / bash / sh):把 `$PATH` 写进临时文件。
#[cfg(target_os = "macos")]
const POSIX_PATH_COMMAND: &str =
    "printf 'REPOMEOW_PATH_BEGIN:%s:REPOMEOW_PATH_END' \"$PATH\" > \"$REPOMEOW_PATH_PROBE_FILE\"";

/// fish 的 `$PATH` 是列表,`printf '%s\n' $PATH` 一行一个元素,由 Rust 侧用 `:` 拼回 PATH;
/// 直接 `"$PATH"` 在 fish 下会按空格连接,会把多段粘连成一个含空格的伪目录。
#[cfg(target_os = "macos")]
const FISH_PATH_COMMAND: &str = "printf '%s\\n' $PATH > \"$REPOMEOW_PATH_PROBE_FILE\"";

/// 进程内缓存的登录 shell PATH。
/// - 外层 `None` 表示尚未探测,`Some(None)` 表示探测过但失败(失败也缓存,
///   否则一次探测失败会让 12 个工具各跑一遍登录 shell);
/// - 每次 `detect_toolchains` 开头由 `refresh_login_shell_path` 重解析一次,
///   让「重新检测」反映最新的 shell 配置;
/// - 探测子进程自身不读这份缓存,避免递归初始化。
#[cfg(target_os = "macos")]
static LOGIN_SHELL_PATH: RwLock<Option<Option<String>>> = RwLock::new(None);

/// 探测期的单次飞行锁:多个并发调用者(compose_ps_batch 的 4 路 tokio::spawn、
/// 同时起步的 git clone/fetch)只让第一个跑 `$SHELL -ilc`,其余等它写完缓存即可。
/// 值的意义是「当前没有探测在进行」,与 `LOGIN_SHELL_PATH` 的语义无关。
#[cfg(target_os = "macos")]
static LOGIN_SHELL_PROBE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn probe_command(exe: &Path) -> Command {
    let mut command = hidden(Command::new(exe));
    #[cfg(windows)]
    super::windows_env::apply(&mut command);
    // 版本探测与工具自身的子进程(node → npm 等)沿用同一套候选目录,
    // 否则「找到了却拿不到版本」。
    apply_child_path(&mut command);
    command
}

/// 子进程应当看到的 PATH 值(macOS 登录 Shell 的真实 PATH;其他平台恒为 None)。
///
/// 这是全仓唯一的取值点:工具链检测、docker、git 都从这里拿,不再各自拼候选目录。
/// macOS 从 Finder / Dock 启动的 GUI 进程只有最小 PATH(`/usr/bin:/bin:/usr/sbin:/sbin`),
/// Homebrew / OrbStack / Docker Desktop / Colima 的 docker、brew 版 git 都不在内。
///
/// 副作用(有界且只发生一次):首次调用会触发一次登录 Shell 探测(上限 5s),
/// 之后读进程内缓存。并发调用者由 `probe_login_shell_once` 的单次飞行锁收敛为一次;
/// 启动阶段由 `warm_startup` 预热,所以正常使用路径上这里只读缓存。
pub(crate) fn child_path_env() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos_child_path()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// 启动时预热登录 Shell 的 PATH(仅 macOS 有实际动作)。
///
/// 为什么不在 async fn 里首次探测:一次探测是阻塞的(上限 5s,常见 ~0.3s),
/// 而 docker `compose_ps_batch`(4 路并发 tokio::spawn)与 git clone/fetch 都在 async
/// 上下文里调用 `apply_child_path*`。在启动时用一个独立线程预热,首次进详情页 / 首次
/// clone 就不再承担这份阻塞。预热失败不影响任何功能(后续首次调用仍会自行探测)。
pub(crate) fn warm_startup() {
    #[cfg(target_os = "macos")]
    {
        std::thread::Builder::new()
            .name("login-shell-path-warm".to_string())
            .spawn(probe_login_shell_once)
            .ok();
    }
}

#[cfg(target_os = "macos")]
fn login_shell_probed() -> bool {
    LOGIN_SHELL_PATH
        .read()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

/// 单次飞行地完成登录 Shell 探测(仅 macOS)。
/// 已在探测中被其他线程持锁时,本线程等锁而不重复跑 shell;持锁期间再确认一次
/// 缓存是否已由前一个探测者写好,已写好就不再探。
#[cfg(target_os = "macos")]
fn probe_login_shell_once() {
    // 已经不缺值:直接返回(常见路径,连锁都不用抢)
    if login_shell_probed() {
        return;
    }
    let Ok(_guard) = LOGIN_SHELL_PROBE_LOCK.lock() else {
        // 锁中毒(某个探测线程 panic):仍探一次,不能让缓存永远空着
        run_login_shell_probe();
        return;
    };
    // 拿到锁后再看一眼:等锁期间前一个探测者可能已经写好
    if login_shell_probed() {
        return;
    }
    run_login_shell_probe();
}

#[cfg(target_os = "macos")]
fn run_login_shell_probe() {
    let value = login_shell_path();
    if let Ok(mut guard) = LOGIN_SHELL_PATH.write() {
        *guard = Some(value);
    }
}

/// 给同步子进程注入 PATH(仅 macOS 生效;Windows 的注册表刷新由各调用点自理,
/// 保持 docker / git 在 Windows 上的既有行为不变,见 `probe_command`)。
pub(crate) fn apply_child_path(command: &mut Command) {
    if let Some(path) = child_path_env() {
        command.env("PATH", path);
    }
}

/// `apply_child_path` 的 tokio 版(docker compose ps / git fetch / clone 用)。
///
/// **已知的有界阻塞**:若登录 shell 尚未探测完(缓存空),这里会等单次飞行锁
/// 而不是开新的探测——所以最多阻塞「那一次探底剩余时长」(≤ `LOGIN_SHELL_TIMEOUT`
/// 5s,实测 ~0.33s),且 N 个并发任务不会被放大成 N×5s。启动阶段已由
/// `warm_startup` 预热,常规路径上这里只读缓存、零阻塞。
pub(crate) fn apply_child_path_tokio(command: &mut tokio::process::Command) {
    if let Some(path) = child_path_env() {
        command.env("PATH", path);
    }
}

/// PATH 上的可执行文件命中(找不到返回空)。
/// 按 `windows` / `unix` 各给一份实现:两者的候选目录来源完全不同(Tauri 只支持
/// windows / linux / macos,后两者都是 `unix`,所以这份拆分覆盖全部构建目标),
/// 比「`not(windows)` 里再套 unix 专用 API」更容易核对条件编译的恒等式——
/// `is_executable_file` 依赖 `std::os::unix::fs::PermissionsExt`,只能是 `unix`。
#[cfg(windows)]
pub(super) fn cli_hits_on_path(cli: &str) -> Vec<PathBuf> {
    where_hits(cli)
}

#[cfg(unix)]
pub(super) fn cli_hits_on_path(cli: &str) -> Vec<PathBuf> {
    path_hits_in(cli, &probe_search_dirs())
}

/// Windows:where.exe 继承的 PATH 已由 windows_env 从注册表刷新。
#[cfg(windows)]
fn where_hits(cli: &str) -> Vec<PathBuf> {
    let probe = probe_command(Path::new("where.exe")).arg(cli).output();
    let out = match probe {
        Ok(out) if out.status.success() => out,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Unix:直接扫候选目录,不依赖 `which`(GUI 进程的最小 PATH 里未必有它,
/// 而且这里需要可测的纯路径匹配)。
#[cfg(unix)]
pub(super) fn path_hits_in(cli: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join(cli))
        .filter(|candidate| is_executable_file(candidate))
        .collect()
}

/// 「这个路径是不是一个可执行文件」。门控与 `cli_hits_on_path` 的 unix 分支一致
/// (它依赖 Unix 的权限位 API);跨模块被 brew 的 prefix 候选复用,不另写第二份判据。
#[cfg(unix)]
pub(super) fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    // metadata() 跟随符号链接:nvm/volta/fnm 的 bin 常是 symlink,不能按目录项本身判断
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// macOS 候选搜索目录:登录 shell 的真实 PATH 优先,其次进程继承的 PATH;
/// 只有登录 shell 探测失败时才补常见包管理器目录(兜底)。探测成功时不再额外扫描,
/// 保证结果与用户在终端里 `which` 得到的一致(不把「装了但没配进 PATH」的工具误报为可用)。
#[cfg(target_os = "macos")]
fn probe_search_dirs() -> Vec<PathBuf> {
    let shell_path = cached_login_shell_path();
    let mut values: Vec<String> = Vec::new();
    if let Some(shell_path) = &shell_path {
        values.push(shell_path.clone());
    }
    if let Some(inherited) = std::env::var_os("PATH") {
        values.push(inherited.to_string_lossy().into_owned());
    }
    let mut dirs = merge_path_values(&values);
    if shell_path.is_none() {
        for dir in fallback_probe_dirs(user_home_path().as_deref()) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

/// macOS 上给子进程用的 PATH:与工具链检测使用同一套候选目录。
#[cfg(target_os = "macos")]
pub(crate) fn macos_child_path() -> Option<String> {
    std::env::join_paths(probe_search_dirs())
        .ok()
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
}

/// 其他 Unix(Linux):保持原有语义,只看进程继承的 PATH(等价于原来的 `which`),
/// 不额外跑登录 shell,也不追加兜底目录,避免行为倒退。
#[cfg(all(unix, not(target_os = "macos")))]
fn probe_search_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .filter(|value| !value.is_empty())
        .map(|value| merge_path_values(&[value.to_string_lossy().into_owned()]))
        .unwrap_or_default()
}

/// 把若干个 PATH 值按先后展开成目录列表,空段丢弃,重复目录只留首次出现。
#[cfg(unix)]
pub(super) fn merge_path_values(values: &[String]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for value in values {
        for dir in std::env::split_paths(value) {
            if dir.as_os_str().is_empty() || dirs.contains(&dir) {
                continue;
            }
            dirs.push(dir);
        }
    }
    dirs
}

/// 登录 shell 探测失败时的兜底目录(macOS):Homebrew(Apple Silicon / Intel)与
/// cargo / uv / nvm / volta / fnm 的常见安装位置。
///
/// nvm 不再依赖 `NVM_SYMLINK_CURRENT`(`~/.nvm/current` 只有显式开启该选项才存在,
/// 默认恒空),改为按 `~/.nvm/versions/node/*/bin` 解析真实目录,优先 `alias/default`。
#[cfg(target_os = "macos")]
pub(super) fn fallback_probe_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/sbin"),
    ];
    if let Some(home) = home {
        for sub in [
            ".cargo/bin",
            ".local/bin",
            ".volta/bin",
            ".fnm/aliases/default/bin",
        ] {
            dirs.push(home.join(sub));
        }
        dirs.extend(nvm_node_bin_dirs(home));
    }
    // 只留真实存在的目录:兜底列表的路径是静态猜的,不存在的项进了候选也没有意义
    dirs.retain(|dir| dir.is_dir());
    dirs
}

/// nvm 已装版本的 bin 目录:先放 `alias/default` 对应的版本,再按版本号从高到低。
/// 只保留真实存在的目录(路径含空格不影响,交给下层 `path_hits_in` 拼接判断)。
#[cfg(target_os = "macos")]
fn nvm_node_bin_dirs(home: &Path) -> Vec<PathBuf> {
    use super::version::natural_version_cmp;

    let versions = home.join(".nvm").join("versions").join("node");
    let Ok(entries) = std::fs::read_dir(&versions) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            name.trim_start_matches('v')
                .starts_with(|character: char| character.is_ascii_digit())
        })
        .collect();
    names.sort_by(|a, b| natural_version_cmp(a.trim_start_matches('v'), b.trim_start_matches('v')));
    names.reverse();

    let alias = std::fs::read_to_string(home.join(".nvm").join("alias").join("default"))
        .unwrap_or_default()
        .trim()
        .trim_start_matches('v')
        .to_string();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if !alias.is_empty() {
        let matched = names
            .iter()
            .find(|name| name.trim_start_matches('v') == alias)
            .or_else(|| {
                names.iter().find(|name| {
                    name.trim_start_matches('v')
                        .starts_with(&format!("{alias}."))
                })
            });
        if let Some(name) = matched {
            dirs.push(versions.join(name).join("bin"));
        }
    }
    for name in &names {
        let dir = versions.join(name).join("bin");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.retain(|dir| dir.is_dir());
    dirs
}

/// 从登录 shell 写出的临时文件内容里取出 PATH 值;标记缺失或内容为空返回 None。
/// 生产环境只在 macOS 用(其他 Unix 不跑登录 shell),`test` 下各平台都编译以便单测覆盖解析逻辑。
#[cfg(any(target_os = "macos", test))]
pub(super) fn parse_shell_path_output(output: &str) -> Option<String> {
    // 出现多组标记说明写进来的不是「一条 printf 结果」:fish / nushell 把 `$PATH` 当列表
    // 逐元素展开就会这样,取其中任意一段都只是 PATH 的一部分,必须整体判失败。
    if output.matches(PATH_BEGIN).count() != 1 {
        return None;
    }
    let start = output.find(PATH_BEGIN)? + PATH_BEGIN.len();
    let rest = &output[start..];
    let end = rest.find(PATH_END)?;
    let value = rest[..end].trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// 探针文件内容 → PATH 值(fish 为一行一个元素的列表形态),再过形态校验。
#[cfg(any(target_os = "macos", test))]
pub(super) fn shell_path_from_file(content: &str, list_form: bool) -> Option<String> {
    let raw = if list_form {
        // 用平台 PATH 分隔符拼回(Unix 是 `:`,Windows 是 `;`),不写死冒号
        let lines: Vec<&str> = content
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        std::env::join_paths(lines)
            .ok()?
            .to_string_lossy()
            .into_owned()
    } else {
        parse_shell_path_output(content)?
    };
    is_valid_shell_path(&raw).then_some(raw)
}

/// PATH 形态校验:任何「伪值」都必须判失败,交给调用方走兜底目录。
/// 判失败的情形包括:空值、标记/格式串残留、`split_paths` 后为空、出现相对路径、
/// 或某个含空格的段落并不是真实目录(fish / nushell 把列表按空格连接会把多段
/// 粘连成一个含空格的伪目录)。同时要求至少一段是真实存在的目录。
#[cfg(any(target_os = "macos", test))]
pub(super) fn is_valid_shell_path(value: &str) -> bool {
    if value.contains(PATH_BEGIN) || value.contains(PATH_END) || value.contains("%s") {
        return false;
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(value).collect();
    if dirs.is_empty() {
        return false;
    }
    let mut existing = 0;
    for dir in &dirs {
        if !dir.is_absolute() {
            return false;
        }
        let text = dir.to_string_lossy();
        if text.contains('\n') || text.contains('\r') {
            return false;
        }
        let exists = dir.is_dir();
        if text.contains(' ') && !exists {
            return false;
        }
        if exists {
            existing += 1;
        }
    }
    existing > 0
}

/// 读缓存的登录 shell PATH;从未探测过则先单次飞行地探测一次。
#[cfg(target_os = "macos")]
fn cached_login_shell_path() -> Option<String> {
    if !login_shell_probed() {
        probe_login_shell_once();
    }
    LOGIN_SHELL_PATH
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .flatten()
}

/// 强制重新探测登录 shell 的真实 PATH(「重新检测」用,与缓存无关)。
/// macOS 从 Finder/Dock 启动时 GUI 进程只有最小 PATH(`/usr/bin:/bin:/usr/sbin:/sbin`),
/// Homebrew / cargo / nvm 等目录都不在内;探测失败(rc 报错、超时、shell 不存在、
/// 形态校验不过)缓存为 `None`,调用方退回继承的 PATH + 兜底目录。
#[cfg(target_os = "macos")]
pub(super) fn refresh_login_shell_path() {
    let value = login_shell_path();
    if let Ok(mut guard) = LOGIN_SHELL_PATH.write() {
        *guard = Some(value);
    }
}

#[cfg(target_os = "macos")]
fn login_shell_path() -> Option<String> {
    // 用户 SHELL 未设置时用系统默认的 zsh;bash/sh 走 POSIX 写法,fish 走列表写法
    let shell = std::env::var_os("SHELL")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/bin/zsh"));
    probe_login_shell_path(&shell, &[])
}

/// 按 shell 类型跑一次登录 shell 把 PATH 写进临时文件。
///
/// - **有界**:子进程放进独立进程组,`wait_for_exit` 只按超时轮询子进程自身是否退出;
///   超时整组 `KILL`(macOS 上只杀 shell 会留下持有管道的孙进程,而这里根本没有管道);
///   读完文件即返回,不依赖任何管道 EOF,rc 里 `( sleep 600 ) &` 这类后台子孙
///   不再让「重新检测」卡死。
/// - **只认探针自己写的值**:stdout/stderr 全部重定向丢弃,`set -x` / motd / 插件
///   回显都进不了文件,文件内容只可能来自那条 `printf`。再经 `shell_path_from_file`
///   的形态校验,伪值一律判失败走兜底。
/// - `extra_env` 只给测试注入 `ZDOTDIR` 等变量,不读不写全局进程环境。
#[cfg(target_os = "macos")]
pub(super) fn probe_login_shell_path(shell: &Path, extra_env: &[(&str, &str)]) -> Option<String> {
    probe_login_shell_path_with_timeout(shell, extra_env, LOGIN_SHELL_TIMEOUT)
}

/// 同上,超时可指定(单测用它把「卡死」场景压到 1s,不必等满 5s)。
#[cfg(target_os = "macos")]
pub(super) fn probe_login_shell_path_with_timeout(
    shell: &Path,
    extra_env: &[(&str, &str)],
    timeout: Duration,
) -> Option<String> {
    use std::os::unix::process::CommandExt;

    let list_form = shell
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase() == "fish")
        .unwrap_or(false);
    let file = probe_temp_file()?;
    let command = if list_form {
        FISH_PATH_COMMAND
    } else {
        POSIX_PATH_COMMAND
    };
    let mut command_builder = hidden(Command::new(shell));
    command_builder
        .args(["-ilc", command])
        .env(PROBE_FILE_ENV, &file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    for (key, value) in extra_env {
        command_builder.env(key, value);
    }
    let child = command_builder.spawn().ok();
    let outcome = child.and_then(|mut child| {
        let status = wait_for_exit(&mut child, timeout)?;
        status.success().then_some(())
    });
    let content = outcome.and_then(|()| std::fs::read_to_string(&file).ok());
    let _ = std::fs::remove_file(&file);
    content.and_then(|content| shell_path_from_file(&content, list_form))
}

/// 探针用的唯一临时文件路径(不预先创建,由 shell 重定向创建)。
#[cfg(target_os = "macos")]
fn probe_temp_file() -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    let name = format!(
        "repomeow-shell-path-{}-{}-{}",
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let dir = std::env::temp_dir();
    let path = dir.join(name);
    // 预先删掉同名残留,避免读到上一次的旧内容
    let _ = std::fs::remove_file(&path);
    Some(path)
}

/// 展示用路径:剥掉 canonicalize 带来的 `\\?\` 前缀。
pub(super) fn display_path(path: &Path) -> String {
    let value = path.to_string_lossy().into_owned();
    value.strip_prefix(r"\\?\").unwrap_or(&value).to_string()
}

/// Homebrew Cellar 根:解析后的目标**必须落在这里**才算「brew 装的东西」。
///
/// 三个都是 `/` 分隔的**数据**字面量(不是拼路径用的分隔符),比较走
/// `Path::starts_with`(按组件比对,不做字符串 `contains`),因此大小写与
/// 分隔符都交给 `Path` 语义,不手写分隔符(判据 2)。
///
/// 既有字符串规则认 `/opt/homebrew/` 整个前缀,这里只认 Cellar —— 因为解析到
/// `/opt/homebrew/bin/xxx` 说明那个 bin 本身就是安装位置,不是 brew 的链接;
/// 只有落到 Cellar 才证明这一跳是 brew 建的链接。
pub(super) const HOMEBREW_CELLAR_ROOTS: &[&str] = &[
    "/opt/homebrew/Cellar",
    "/usr/local/Cellar",
    "/home/linuxbrew/.linuxbrew/Cellar",
];

/// 按可执行文件路径推断安装来源。
///
/// **增量式**,不是替换式:先按下面的既有字符串规则判(brew 本体
/// `/opt/homebrew/bin/brew` 是真文件、不是链接,只认解析后的 Cellar 会把它
/// 从 `brew` 判成 `standalone`);字符串判不出(只有 `standalone` 这一支)时,
/// 再解析一次符号链接目标,目标**存在且落在 Cellar** 才判 `brew`。
///
/// 增量这一跳补的是 Intel 官方安装:`/usr/local/bin/git` 是指向
/// `../Cellar/git/<ver>/bin/git` 的**相对**链接,字符串里没有绝对 Cellar 前缀。
pub(super) fn classify_source(path: &Path) -> String {
    let cellars: Vec<PathBuf> = HOMEBREW_CELLAR_ROOTS.iter().map(PathBuf::from).collect();
    classify_source_with_cellars(path, &cellars)
}

/// 只注入 `Cellar 根`、解析器固定为生产实现(`canonicalize`)的形态。
///
/// 拆出这一层是为了**钉住薄包装选了哪个解析器**:`classify_source_with` 把
/// `Cellar 根`与`resolve` 两个轴都作为参数,单测全注入时钉不住「生产代码用的是
/// `canonicalize` 还是 `read_link`」—— 实测把本函数的解析器换成 `read_link` 后
/// 那条全注入用例仍然全绿。用例只注入临时 Cellar 根、解析器走本函数,就能与
/// 测试机装没装 brew 无关地钉住这一点。
pub(super) fn classify_source_with_cellars(path: &Path, cellars: &[PathBuf]) -> String {
    classify_source_with(path, cellars, |candidate| {
        std::fs::canonicalize(candidate).ok()
    })
}

/// `classify_source` 的可注入形态:`Cellar 根`与`解析一跳`都作为参数传入。
///
/// 解析器**必须是 `canonicalize` 语义**(绝对、消掉 `..`、目标不存在即失败):
/// - `read_link` 返回的是相对目标(`../Cellar/...`),直接做前缀判断会把本该判
///   `brew` 的链接判成 `standalone`;多跳(`Cellar/…/bin/go` → `../libexec/bin/go`)
///   也只有规范化才能落到 Cellar;
/// - 断链时 `read_link` 仍能返回目标字符串(绝对目标时还会带着 `Cellar` 字样),
///   直接 `contains` 会把悬空链接误判成可更新的 brew 项;`canonicalize` 对断链
///   返回 `Err`,天然满足「目标必须存在」这条。
pub(super) fn classify_source_with(
    path: &Path,
    cellars: &[PathBuf],
    resolve: impl Fn(&Path) -> Option<PathBuf>,
) -> String {
    let direct = classify_source_str(&path.to_string_lossy());
    // 只补「字符串判不出」这一支:既有各分支(nvm / fnm / volta / rustup / winget /
    // 字符串命中的 brew)一条都不动,避免修一个平台把另一个平台的判据改坏
    if direct != "standalone" {
        return direct;
    }
    if let Some(target) = resolve(path) {
        if cellars.iter().any(|cellar| target.starts_with(cellar)) {
            return "brew".to_string();
        }
    }
    direct
}

/// 既有字符串规则:纯 `contains`,不看文件系统(第一跳,增量式的「增量」之基)。
fn classify_source_str(raw: &str) -> String {
    let value = raw.to_lowercase();
    if value.contains("winget") {
        "winget".to_string()
    } else if value.contains(r"\.cargo") || value.contains("/.cargo") {
        "rustup".to_string()
    } else if value.contains("/opt/homebrew/")
        || value.contains("/usr/local/cellar")
        || value.contains("/home/linuxbrew")
        || value.contains("/.linuxbrew/")
    {
        "brew".to_string()
    } else if value.contains("/.nvm/") {
        "nvm".to_string()
    } else if value.contains("/.fnm/") || value.contains("/fnm_multishells/") {
        "fnm".to_string()
    } else if value.contains("/.volta/") {
        "volta".to_string()
    } else {
        "standalone".to_string()
    }
}

/// 带默认超时跑命令并合并 stdout+stderr。
pub(super) fn run_with_timeout(exe: &Path, args: &[&str]) -> Option<(bool, String)> {
    run_with_timeout_in(exe, args, PROBE_TIMEOUT)
}

/// 同上，允许为联网探测指定更长超时。
///
/// Unix:子进程进独立进程组,stdout/stderr 由伴生线程读到 EOF(不阻塞等待方),
/// 等待退出与收输出都受 `timeout` 约束;超时或收不到输出时整组 `KILL`。
/// 这样即使工具自己拉起持有管道的子孙进程,调用方也不会被拖住。
/// Windows:沿用原有管道实现(where.exe / winget 不拉起长驻子孙,未改以避风险)。
#[cfg(unix)]
pub(super) fn run_with_timeout_in(
    exe: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<(bool, String)> {
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc::channel;

    let mut child = probe_command(exe)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .ok()?;
    let pid = child.id();
    let (sender, receiver) = channel::<(u8, String)>();
    for (tag, pipe) in [
        (0u8, child.stdout.take().map(PipeReader::Stdout)),
        (1u8, child.stderr.take().map(PipeReader::Stderr)),
    ] {
        let sender = sender.clone();
        if let Some(pipe) = pipe {
            std::thread::spawn(move || {
                let mut buffer = String::new();
                let mut source = pipe.into_reader();
                let _ = source.read_to_string(&mut buffer);
                let _ = sender.send((tag, buffer));
            });
        }
    }
    drop(sender);

    let status = wait_for_exit(&mut child, timeout)?;

    // 收尾窗口单独限一个小值:子进程已退出且管道已关时,伴生线程早已读完,
    // recv 会立刻返回;只有「孙进程仍持有管道」才会走到超时分支(整组杀掉后放弃)。
    // 用 timeout 原值会让最坏耗时翻倍(超时 + 收尾各一份)。
    let deadline = Instant::now() + timeout.min(Duration::from_secs(2));
    let mut collected: [Option<String>; 2] = [None, None];
    for _ in 0..2 {
        let left = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(left.max(Duration::from_millis(10))) {
            Ok((tag, text)) => {
                if let Some(slot) = collected.get_mut(usize::from(tag)) {
                    *slot = Some(text);
                }
            }
            // 孙进程仍持有管道:整组杀掉断掉管道,再给一次机会收尾,拿不到就放弃
            Err(_) => {
                kill_group(pid);
                while let Ok((tag, text)) = receiver.recv_timeout(Duration::from_millis(200)) {
                    if let Some(slot) = collected.get_mut(usize::from(tag)) {
                        *slot = Some(text);
                    }
                }
                break;
            }
        }
    }
    let out = collected[0].take().unwrap_or_default();
    let err = collected[1].take().unwrap_or_default();
    Some((status.success(), format!("{out}{err}")))
}

#[cfg(windows)]
pub(super) fn run_with_timeout_in(
    exe: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<(bool, String)> {
    let child = probe_command(exe)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let output = wait_with_output_bounded(child, timeout)?;
    Some((output.status.success(), merged_output(&output)))
}

/// Unix 上前一步 spawn 的管道来源,只为把两种句柄塞进同一个读取闭包。
#[cfg(unix)]
enum PipeReader {
    Stdout(std::process::ChildStdout),
    Stderr(std::process::ChildStderr),
}

#[cfg(unix)]
impl PipeReader {
    fn into_reader(self) -> Box<dyn Read + Send> {
        match self {
            PipeReader::Stdout(pipe) => Box::new(pipe),
            PipeReader::Stderr(pipe) => Box::new(pipe),
        }
    }
}

/// 整组终止:负 PID 即进程组。macOS 上只杀 shell 会留下持有管道的孙进程,
/// 所以超时/收尾都按组杀;`/bin/kill` 不可用(极少数精简发行版)时退回 PATH 上的 `kill`。
#[cfg(unix)]
fn kill_group(pid: u32) {
    let group = format!("-{pid}");
    let Ok(killed) = Command::new("/bin/kill")
        .args(["-s", "KILL", "--", &group])
        .status()
    else {
        let _ = Command::new("kill").args(["-9", &group]).status();
        return;
    };
    if !killed.success() {
        let _ = Command::new("kill").args(["-9", &group]).status();
    }
}

/// 等到子进程退出,超时则整组杀掉并返回 None(不留僵尸进程)。
/// 只在 Unix 用:Windows 的 `run_with_timeout_in` 沿用原有管道实现。
#[cfg(unix)]
fn wait_for_exit(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {
                if Instant::now() > deadline {
                    kill_child_group(child);
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                kill_child_group(child);
                return None;
            }
        }
    }
}

/// Windows:等子进程退出后再收管道(与原有行为一致)。
#[cfg(windows)]
fn wait_with_output_bounded(mut child: Child, timeout: Duration) -> Option<std::process::Output> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
    child.wait_with_output().ok()
}

/// 终止子进程所在的整个进程组(Windows 分支不用,见 `wait_for_exit` 的平台说明)。
#[cfg(unix)]
fn kill_child_group(child: &mut Child) {
    kill_group(child.id());
}

#[cfg(windows)]
fn merged_output(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

pub(super) fn user_home_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(all(test, target_os = "macos"))]
mod probe_tests {
    //! 登录 Shell 探测的单次飞行语义:并发调用者只应让登录 Shell 跑一次。
    //!
    //! 用「计数脚本」代替真实 shell:脚本每次执行就往文件里追加一行,
    //! 于是「追加了几行」= 「真跑了几次探测」。本测试在子进程里跑,
    //! 避免污染其他用例共享的进程内缓存(与 terminal.rs 的 macOS PATH 用例同一套路)。

    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::Command;

    const ENV_FLAG: &str = "REPOMEOW_TEST_SHELL_PROBE_FANOUT";

    #[test]
    fn concurrent_callers_probe_the_login_shell_once() {
        if std::env::var_os(ENV_FLAG).is_none() {
            // 外层:准备假 shell + 计数文件,再以子进程精确跑本用例
            let dir =
                std::env::temp_dir().join(format!("repomeow-probe-fanout-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let counter = dir.join("runs.log");
            std::fs::write(&counter, "").unwrap();

            // 假 shell: 每次 -ilc 执行都记一行,然后按协议写出 PATH 探针文件。
            // 必须写得慢一点(200ms),否则并发窗口太窄、测不出重复探测。
            let shell = dir.join("fakeshell");
            let script = format!(
                "#!/bin/sh\n\
                 echo run >> '{counter}'\n\
                 sleep 0.2\n\
                 printf 'REPOMEOW_PATH_BEGIN:%s:REPOMEOW_PATH_END' \"$PATH\" > \"$REPOMEOW_PATH_PROBE_FILE\"\n",
                counter = counter.display()
            );
            std::fs::write(&shell, script).unwrap();
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();

            let result = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "commands::toolchain::process::probe_tests::concurrent_callers_probe_the_login_shell_once",
                ])
                .env(ENV_FLAG, "1")
                .env("REPOMEOW_TEST_SHELL", &shell)
                .env("REPOMEOW_TEST_COUNTER", &counter)
                // 最小 PATH:与 Finder/Dock 启动的 GUI 进程一致
                .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
                .env("SHELL", &shell)
                .output()
                .unwrap();

            let runs = std::fs::read_to_string(&counter).unwrap_or_default();
            let lines = runs.lines().count();
            let _ = std::fs::remove_dir_all(&dir);

            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "子进程用例失败: {stdout}{}",
                String::from_utf8_lossy(&result.stderr)
            );
            // 并发 8 个调用者,登录 Shell 只应被执行 1 次
            assert_eq!(
                lines, 1,
                "8 个并发调用者应只触发一次登录 Shell 探测,实际 {lines} 次"
            );
            return;
        }

        // 内层:8 个线程同时要求 PATH,断言它们拿到的是同一份探测结果
        let paths: Vec<Option<String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8).map(|_| scope.spawn(super::child_path_env)).collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });
        // 探测成功(探针写了合法 PATH)时全部相同;失败时同为 None
        let first = paths.first().cloned().flatten();
        for path in paths.iter().flatten() {
            assert_eq!(Some(path.clone()), first.clone(), "并发结果不一致");
        }
        assert!(
            first.is_some(),
            "假 shell 应能写出可解析的 PATH,实际全部失败"
        );
    }

    /// 预热接口不应 panic,且第二次调用读到缓存(不因重复调用而报错)
    #[test]
    fn warm_startup_is_idempotent() {
        if std::env::var_os("REPOMEOW_TEST_WARM_IDEMPOTENT").is_none() {
            let shell = PathBuf::from("/bin/sh");
            let _ = shell;
            let result = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "commands::toolchain::process::probe_tests::warm_startup_is_idempotent",
                ])
                .env("REPOMEOW_TEST_WARM_IDEMPOTENT", "1")
                .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
                .env("SHELL", "/bin/zsh")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        // 线程预热 + 立刻读取:先等预热线程完成(join 由 warm 自己返回时无句柄,
        // 故这里直接调两次,验证重复调用不 panic、结果自洽)
        super::warm_startup();
        super::warm_startup();
        // 预热是独立线程:轮询等待缓存就绪(上限 5s,与探测超时同量级)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if super::child_path_env().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // 不断言必成功(某些 CI 环境的 rc 会让探测失败),只断言调用前后不 panic
        let _ = super::child_path_env();
    }
}
