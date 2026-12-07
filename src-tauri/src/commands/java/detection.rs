use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::JdkCandidate;

/// `java -version` 探测超时:坏掉的 JDK 不应拖住整个探测流程
const JAVA_VERSION_TIMEOUT: Duration = Duration::from_secs(3);

/// 自动探测本机 JDK(detect_jdks 的阻塞实现):扫常见安装目录 + PATH 上的 java
/// 反推 JAVA_HOME,逐个跑 `java -version` 取版本,按真实路径去重。
/// 子进程探测串行执行(每候选一个 -version,JDK 总数小),单候选超时兜底。
pub(super) fn detect_jdks_blocking() -> AppResult<Vec<JdkCandidate>> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut result = Vec::new();
    for home in candidate_homes() {
        let Some(java) = java_bin(&home) else {
            continue;
        };
        let key = norm_key(&home);
        if !seen.insert(key) {
            continue;
        }
        if let Some(version) = probe_java_version(&java) {
            // 对外报 `Contents/Home`(macOS bundle)而不是 `.jdk` 包根,
            // 否则用户拿这个值当 JAVA_HOME 时 `$JAVA_HOME/bin` 是空的
            result.push(JdkCandidate {
                path: display_path(&jdk_home(&home)),
                version,
            });
        }
    }
    result.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(result)
}

/// 汇总 JDK 根目录候选(不校验,由调用方逐一验证)
fn candidate_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    // PATH 上的 java 优先:最可能正在被使用
    for java in java_paths_on_path() {
        // bin/java(.exe) 的上两级即 JAVA_HOME;WindowsApps 下的 java.exe 是
        // Store 存根(执行会拉起商店),跳过
        if let Some(home) = java.parent().and_then(Path::parent) {
            let s = home.to_string_lossy();
            if cfg!(windows) && s.contains("WindowsApps") {
                continue;
            }
            homes.push(home.to_path_buf());
        }
    }
    #[cfg(windows)]
    {
        if let Some(pf) = env_dir("ProgramFiles") {
            for vendor in [
                "Java",
                "Eclipse Adoptium",
                "Microsoft",
                "Amazon Corretto",
                "Zulu",
                "BellSoft",
            ] {
                homes.extend(child_dirs(&pf.join(vendor)));
            }
        }
        // IntelliJ IDEA 下载/登记的 JDK
        if let Some(user) = env_dir("USERPROFILE") {
            homes.extend(child_dirs(&user.join(".jdks")));
        }
    }
    #[cfg(any(target_os = "macos", test))]
    homes.extend(macos_home_candidates(home_dir().as_deref()));
    #[cfg(target_os = "linux")]
    {
        homes.extend(child_dirs(&PathBuf::from("/usr/lib/jvm")));
        if let Some(user) = env_dir("HOME") {
            homes.extend(child_dirs(&user.join(".sdkman/candidates/java")));
        }
    }
    homes
}

/// 用户主目录(`HOME`;Windows 上 `detect_jdks_blocking` 不经过这里,
/// 但测试需要注入自定义 home,故保留这个读取点)。
#[cfg(any(target_os = "macos", test))]
fn home_dir() -> Option<PathBuf> {
    env_dir("HOME").or_else(|| env_dir("USERPROFILE"))
}

/// macOS 系统级 JDK 目录(pkg 装出来的固定位置)。提成常量是为了让用例
/// 能**双重断言**:既断言 `_with` 的接线,也断言本常量的字面值。
/// 只断言前者时,把薄包装改成传 `/tmp/definitely-not-jvms` 仍会全绿。
#[cfg(any(target_os = "macos", test))]
pub(super) const SYSTEM_JVMS_DIR: &str = "/Library/Java/JavaVirtualMachines";

/// macOS 的用户级 JDK 候选(**可注入 home**,便于用真实目录形状做行为测试)。
///
/// 四处来源:
/// 1. `SYSTEM_JVMS_DIR`(`/Library/Java/JavaVirtualMachines`):Apple 与各厂商
///    pkg 装到这里,均 `.jdk` bundle → 取 `Contents/Home`;
/// 2. `~/Library/Java/JavaVirtualMachines`:用户级 pkg / IntelliJ 下载,同布局;
/// 3. `~/.jdks`:**本应用 `install_jdk` 自己的安装目录**。不扫这里的话
///    「在线安装成功 → 点重新检测 → 扫不到」,而历史安装也全在这个路径下,
///    所以这条同时覆盖旧数据、不需要迁移;
/// 4. `~/.sdkman/candidates/java`:`sdk install java` 的目录,原来只有 linux 块扫。
///
/// **对 `.jdks` / `.sdkman` 不要预拼 `Contents/Home`**:`java_bin` 已经认
/// bundle 布局,直接传包根即可;预先拼接会得到
/// `~/.jdks/x.jdk/Contents/Home/Contents/Home` 这种假路径。只有 1、2 两处
/// 是「pkg 装出来的固定 bundle 布局」,才在候选里就地展开。
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_home_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    macos_home_candidates_with(Path::new(SYSTEM_JVMS_DIR), home)
}

/// `macos_home_candidates` 的可注入版:系统级目录也作为参数。
///
/// 拆出这一层是为了让**接线**本身可测:质检实测过把「扫系统级目录」那一行
/// 整个删掉后,全量 java 测试仍 23 passed —— `bundle_home` 的单元用例只测纯函数,
/// 不碰接线。带 `sys_jvms` 参数后,用例可以造一个临时目录当系统级根,不需 root。
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_home_candidates_with(sys_jvms: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    out.extend(child_dirs(sys_jvms).into_iter().map(bundle_home));
    if let Some(user) = home {
        let user_jvms = user.join("Library/Java/JavaVirtualMachines");
        out.extend(child_dirs(&user_jvms).into_iter().map(bundle_home));
        out.extend(child_dirs(&user.join(".jdks")));
        out.extend(child_dirs(&user.join(".sdkman/candidates/java")));
    }
    out
}

/// `.jdk` bundle 的 `Contents/Home`(pkg 装出来的固定布局)。
#[cfg(any(target_os = "macos", test))]
pub(super) fn bundle_home(dir: PathBuf) -> PathBuf {
    dir.join("Contents").join("Home")
}

/// where/which java 的全部命中路径(找不到或执行失败返回空)。
///
/// macOS 上必须注入登录 Shell 的 PATH:本应用由 Finder/Dock 启动时继承的是
/// GUI 的最小 PATH,`which` 自己都未必在里面,`java` 更不可能(brew 装到
/// `/opt/homebrew/opt/openjdk/bin`、用户自己配的路径都只出现在 shell rc 里)。
/// 这里**复用** `toolchain::macos_child_path()`(A 组已收敛的共用实现),
/// 不再复制第三份 PATH 拼装逻辑 —— 否则以后 PATH 口径一变就要改多处。
fn java_paths_on_path() -> Vec<PathBuf> {
    #[cfg(windows)]
    let probe = crate::commands::open::hidden(std::process::Command::new("where"))
        .arg("java")
        .output();
    #[cfg(target_os = "macos")]
    let probe = {
        let mut cmd = crate::commands::open::hidden(std::process::Command::new("/usr/bin/which"));
        if let Some(path) = crate::commands::toolchain::macos_child_path() {
            cmd.env("PATH", path);
        }
        cmd.arg("java").output()
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let probe = std::process::Command::new("which").arg("java").output();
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

pub(super) fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

/// 候选目录里的 java 可执行文件;两种布局都认,不存在则该候选无效。
///
/// macOS 发行包(Adoptium/Zulu 的 `mac` 资产)是 **`.jdk` bundle 布局**:
/// 解压出来 `<top>/Contents/Home/bin/java`,而不是 `<top>/bin/java`。
/// 已用真实包核实(OpenJDK21U-jdk_aarch64_mac ... .tar.gz 里唯一一条
/// `bin/java` 是 `jdk-21.0.13.1+2/Contents/Home/bin/java`)。
/// 所以这里在 macOS 上先按标准布局找,再回退 `Contents/Home` ——
/// 否则「在线安装成功但安装完立刻判无效」,install 与探测两处都会失败。
pub(super) fn java_bin(home: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    // 标准布局(Windows / Linux / macOS 的 Linux 式打包)
    let direct = home.join("bin").join(exe);
    if direct.is_file() {
        return Some(direct);
    }
    // macOS bundle 布局:`<name>.jdk/Contents/Home/bin/java`
    if cfg!(target_os = "macos") {
        let bundled = home.join("Contents").join("Home").join("bin").join(exe);
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    None
}

/// 把一个候选目录规整成「真正的 JDK home」:macOS 上若传入的是 `.jdk` 包根
/// (`<name>.jdk/`),返回其 `Contents/Home`;其余情况原样返回。
///
/// 用途:UI/持久化里记录的是能作为 JAVA_HOME 的目录。`java_bin` 已经能透过
/// bundle 找到 java,但 `JAVA_HOME` 若指向 `.jdk` 包根,`javac`/构建工具按
/// `$JAVA_HOME/bin` 拼路径会找不到 —— 所以对外暴露的 path 必须是 `Contents/Home`。
pub(super) fn jdk_home(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        let inner = home.join("Contents").join("Home");
        if inner.is_dir() {
            return inner;
        }
    }
    home.to_path_buf()
}

/// 去重用的稳定 key:canonicalize 失败(目录已消失等)回退原路径
fn norm_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 展示/入库路径:剥掉 canonicalize 带来的 \\?\ 前缀
pub(super) fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy().into_owned();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// 跑 `<java> -version` 并解析版本串;失败/超时返回 None。
/// 版本信息输出在 stderr(`openjdk version "17.0.2" 2022-...`),
/// 兼容个别发行版输出到 stdout 的实现。
pub(super) fn probe_java_version(java: &Path) -> Option<String> {
    let mut child = crate::commands::open::hidden(std::process::Command::new(java))
        .arg("-version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + JAVA_VERSION_TIMEOUT;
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
    let out = child.wait_with_output().ok()?;
    parse_java_version(&String::from_utf8_lossy(&out.stderr))
        .or_else(|| parse_java_version(&String::from_utf8_lossy(&out.stdout)))
}

/// 从 `-version` 输出首行提取 `version "x.y.z"` 的引号内内容
pub(super) fn parse_java_version(text: &str) -> Option<String> {
    let start = text.find("version \"")? + "version \"".len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    let version = &rest[..end];
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

/// 自动探测本机 JDK 候选(设置页「自动探测」按钮调用)。
/// 串行子进程探测总时长可能到秒级,放入 spawn_blocking 避免阻塞。
pub(super) async fn detect_jdks() -> AppResult<Vec<JdkCandidate>> {
    tokio::task::spawn_blocking(detect_jdks_blocking)
        .await
        .map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))?
}

/// 校验手动添加的 JDK 根目录:bin/java 存在且 -version 可解析,
/// 成功返回版本串(前端用于展示与默认命名),失败返回 JdkInvalid
pub(super) fn check_jdk(path: String) -> AppResult<String> {
    let home = PathBuf::from(&path);
    let Some(java) = java_bin(&home) else {
        return Err(AppError::coded(ErrorCode::JdkInvalid, path));
    };
    probe_java_version(&java).ok_or_else(|| AppError::coded(ErrorCode::JdkInvalid, path))
}
