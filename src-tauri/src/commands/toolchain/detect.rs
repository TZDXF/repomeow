use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::models::{ToolchainCaps, ToolchainKind, ToolchainStatus, ToolchainVersion};

use super::operation::caps_for;
#[cfg(unix)]
use super::process::is_executable_file;
use super::process::{
    classify_source, cli_hits_on_path, display_path, run_with_timeout, run_with_timeout_in,
};
use super::version::{
    parse_dotnet_sdks, parse_gh_auth_status, parse_nvm_list, parse_token_versions,
    parse_vp_env_list, probe_version, uv_python_versions,
};
#[cfg(not(windows))]
use super::{process::user_home_path, version::natural_version_cmp};

const AUTH_PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// 运行平台。**这是 `commands::toolchain` 子树里唯一的平台枚举**:
/// 检测项按平台裁剪(`hidden_on_platform`)与 JDK 安装按平台选包
/// (`java::remote::openjdk_platform`)共用同一个,避免同一判据两份实现。
///
/// 放在 `toolchain::detect` 是因为它最先在这里被定义;`pub(crate)` 是为了让
/// `java::remote` 能复用(两个模块都在 `commands` 下)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
    Windows,
    Macos,
    Linux,
}

/// 当前构建目标对应的平台。**全仓 `commands` 子树里唯一的 `cfg!` → 平台值
/// 转换点**(`java::remote` 复用这里,不再各写一份 `if cfg!` 链)。
pub(crate) fn current_platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Macos
    } else {
        Platform::Linux
    }
}

/// 该检测项是否从结果里剔除:
/// macOS 上的 .NET 与 PowerShell 7 属于「不适用的桌面环境工具」,未安装时整条不展示
/// (已安装则照常展示并给出能力);其他平台一律保留,未安装时显示「未检测到」。
///
/// Xcode / 命令行工具与 Homebrew 反过来:只在 macOS 上有意义,其他平台整条剔除
/// (不论 found)。brew 在 Linux 上也有发行版(`/home/linuxbrew`),但本项按
/// `ToolchainKind::Apple` 分组、只回答「这台 mac 上 brew 装没装」,不扩到 Linux——
/// 扩了就要新增 kind 与前端分组,与本次「复用 Apple」的范围不符。
pub(super) fn hidden_on_platform(platform: Platform, id: &str, found: bool) -> bool {
    if matches!(id, "xcode" | "brew") {
        return platform != Platform::Macos;
    }
    !found && platform == Platform::Macos && matches!(id, "dotnet" | "pwsh")
}

/// 按平台裁剪检测结果(与 `hidden_on_platform` 同一判定,便于整表单测)。
pub(super) fn retain_for_platform(platform: Platform, statuses: &mut Vec<ToolchainStatus>) {
    statuses.retain(|status| !hidden_on_platform(platform, &status.id, status.found));
}

pub(super) struct ToolSpec {
    pub(super) id: &'static str,
    pub(super) kind: ToolchainKind,
    /// 取版本的参数;`pub(super)` 只为让单测钉住 brew 用的是 `--version`
    /// (其余工具的取值方式已由各自解析用例间接覆盖)
    pub(super) version_args: &'static [&'static str],
}

pub(super) const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        id: "pwsh",
        kind: ToolchainKind::Powershell,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "rustup",
        kind: ToolchainKind::Rust,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "rustc",
        kind: ToolchainKind::Rust,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "cargo",
        kind: ToolchainKind::Rust,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "uv",
        kind: ToolchainKind::Python,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "node",
        kind: ToolchainKind::Node,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "nvm",
        kind: ToolchainKind::Node,
        version_args: &["--version", "version"],
    },
    ToolSpec {
        id: "fnm",
        kind: ToolchainKind::Node,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "vp",
        kind: ToolchainKind::Node,
        version_args: &["--version", "-v"],
    },
    ToolSpec {
        id: "go",
        kind: ToolchainKind::Go,
        version_args: &["version"],
    },
    ToolSpec {
        id: "dotnet",
        kind: ToolchainKind::Dotnet,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "git",
        kind: ToolchainKind::Git,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "gh",
        kind: ToolchainKind::Git,
        version_args: &["--version"],
    },
    ToolSpec {
        id: "glab",
        kind: ToolchainKind::Git,
        version_args: &["--version"],
    },
    // Xcode / 命令行工具:macOS 专属,`detect_xcode_status` 单独处理
    // (`xcode-select -p` 与 `xcodebuild -version` 都不是 `--version` 语义)
    ToolSpec {
        id: "xcode",
        kind: ToolchainKind::Apple,
        version_args: &[],
    },
    // Homebrew 自身:macOS 专属,复用 `ToolchainKind::Apple`(与 xcode 同分组),
    // 因此不需要新增 kind —— 不涉及 `models.rs` / `lib/toolchain.ts` /
    // 两处 i18n 的 `groups.*` 四处同步。命中路径见 `brew_hit`(不是纯 PATH 查找)。
    ToolSpec {
        id: "brew",
        kind: ToolchainKind::Apple,
        version_args: &["--version"],
    },
];

pub(super) fn detect_toolchains_blocking() -> Vec<ToolchainStatus> {
    detect_toolchains_on(current_platform())
}

/// 检测实现本体:平台作为参数传入,便于单测覆盖各平台的裁剪规则。
/// `TOOLS` 注册表保持全量(nvm/fnm 等联动与 `toolchain_op` 的工具校验都依赖它),
/// 只在产出结果前按平台剔除未安装的 .NET / PowerShell 7。
pub(super) fn detect_toolchains_on(platform: Platform) -> Vec<ToolchainStatus> {
    // 生产接线:真实 PATH 命中 + 真实 `--version` 探测 + 真实 xcode 探测
    detect_toolchains_with(
        platform,
        tool_hits_on_path,
        |spec, exe| probe_version(exe, spec.version_args),
        super::xcode::detect_xcode_status(platform),
    )
}

/// 检测项的命中来源分派:**brew 不是纯 PATH 查找**。
///
/// brew 还要认 `HOMEBREW_PREFIX` 与静态 prefix(`/opt/homebrew`、`/usr/local`),
/// 因为按官方方式装了 brew 却没配 `shellenv` 的机器,GUI 冷启动的 PATH 里没有
/// `/opt/homebrew/bin`,纯 PATH 查找会整条漏掉(见 `brew_hit`)。
///
/// 分派放在这里而不是 `detect_one` 里:`detect_toolchains_with` 的 `hits` 是唯一的
/// 命中来源入口,放在这里才能被**生产入口**接上(`detect_toolchains_on` 传的就是本函数)。
///
/// **不要**用「注入 `hits`」去钉「brew 真的走 `brew_hit`」—— 注入会替换掉命中来源、
/// 绕过本函数,删掉这段分派照样绿(同一条 e2e 在两种变异下的实测结果)。
/// 钉它的是 `production_entry_routes_brew_through_homebrew_prefix`(子进程 e2e,
/// 靠「静态表之外的 `HOMEBREW_PREFIX`」让 `brew_hit` 与 `cli_hits_on_path` 必然不同)。
/// `detect_one` 内部的分派才是真的无法被单独钉住的,所以不要在 `detect_one` 里分派。
///
/// 不加 `#[cfg]`:`detect_toolchains_with` 在**每个平台**都遍历 `TOOLS` 并调用本函数,
/// 门控会让 `brew_hit` 在另一平台没有调用方而报 `dead_code`;Windows 上多一次
/// `where.exe brew` 是这种门控口径的已知代价,而且 brew 本来就会被
/// `hidden_on_platform` 从结果里剔除。
pub(super) fn tool_hits_on_path(id: &str) -> Vec<PathBuf> {
    if id == "brew" {
        brew_hit().into_iter().collect()
    } else {
        cli_hits_on_path(id)
    }
}

/// 同上,但「PATH 命中」「版本探测」「xcode 结论」三者都作为参数传入。
///
/// 三者都要可注入,单测才能与测试机状态无关:
/// - 真实 PATH 上的 git 位置逐机不同(macOS CI runner 是 `/usr/local/bin/git`),
///   只凭真机就无法稳定覆盖「命中是 Apple 自带的桩」这一支;
/// - 版本探测要能证明「桩没被执行」—— 那正是不该发生的事(见下);
/// - xcode 结论在非 macOS 上恒为「未找到」,注入后 Windows/Linux 的 CI 也能跑到
///   降级接线(`git_stub_hint` / caps 清零),而不只是跑纯函数。
pub(super) fn detect_toolchains_with(
    platform: Platform,
    hits: impl Fn(&str) -> Vec<PathBuf>,
    probe: impl Fn(&ToolSpec, &Path) -> Option<String>,
    xcode: ToolchainStatus,
) -> Vec<ToolchainStatus> {
    // 每次检测重解析一次登录 shell 的 PATH:macOS GUI 进程继承的最小 PATH 里没有
    // Homebrew / cargo / nvm 目录,而用户改完 shell 配置后点「重新检测」应当生效。
    #[cfg(target_os = "macos")]
    super::process::refresh_login_shell_path();
    // 先把命中收集齐,再构造状态:git 是否该被执行取决于「命中路径 + xcode 结论」,
    // 而后者在 `detect_one` 里还拿不到。
    let found_hits: Vec<(&ToolSpec, Option<PathBuf>)> = TOOLS
        .iter()
        .map(|spec| (spec, hits(spec.id).into_iter().next()))
        .collect();
    // **Apple 自带的 `/usr/bin/git` 在 CLT / Xcode 不可用时绝不能被执行**:它是桩,
    // 一跑 (`/usr/bin/git --version`) 就弹「安装命令行开发者工具」的系统对话框,
    // 而设置页打开时就会扫描一次 —— 用户什么都没点却被弹窗打断。所以在这里先判定,
    // 命中是桩时连版本探测都跳过(found 由 `downgrade_git_stub` 随后置 false)。
    #[cfg(any(target_os = "macos", test))]
    let stub_hint = {
        let git_hit = found_hits
            .iter()
            .find(|(spec, _)| spec.id == "git")
            .and_then(|(_, hit)| hit.as_deref())
            .map(display_path);
        super::xcode::git_stub_hint_from(git_hit.as_deref(), xcode.hint)
    };
    let mut statuses: Vec<ToolchainStatus> = found_hits
        .into_iter()
        .map(|(spec, hit)| {
            // 只有 git 会命中这个条件(其余 id 的 `stub_hint` 判定里直接返回 None),
            // 但按 id 判一下,避免「将来别的工具也复用 git 的桩判定」时误跳过探测
            #[cfg(any(target_os = "macos", test))]
            let skip_probe = spec.id == "git" && stub_hint.is_some();
            #[cfg(not(any(target_os = "macos", test)))]
            let skip_probe = false;
            detect_one(spec, hit, skip_probe, &probe)
        })
        .collect();
    // xcode 没有 `--version` 语义,单独探(xcode-select -p 区分三种状态)
    if let Some(status) = statuses.iter_mut().find(|status| status.id == "xcode") {
        *status = xcode;
    }
    // 桩已判定为「不可用」:挂上与 xcode 同一份 hint 并清版本
    #[cfg(any(target_os = "macos", test))]
    downgrade_git_stub(&mut statuses);
    let nvm_binary = statuses
        .iter()
        .any(|status| status.id == "nvm" && status.found);

    #[cfg(not(windows))]
    {
        if let Some(status) = statuses.iter_mut().find(|status| status.id == "nvm") {
            if !status.found {
                fill_unix_nvm(status);
            }
        }
    }

    for status in &mut statuses {
        if !status.found {
            continue;
        }
        let Some(path) = status.path.as_ref() else {
            continue;
        };
        let exe = PathBuf::from(path);
        status.versions = match status.id.as_str() {
            "nvm" => command_versions(&exe, &["list"], parse_nvm_list),
            "fnm" => command_versions(&exe, &["list"], parse_token_versions),
            "vp" => command_versions(&exe, &["env", "list"], parse_vp_env_list),
            "dotnet" => command_versions(&exe, &["--list-sdks"], parse_dotnet_sdks),
            "uv" => uv_python_versions(&exe),
            _ => Vec::new(),
        };
    }

    for status in statuses
        .iter_mut()
        .filter(|status| matches!(status.id.as_str(), "gh" | "glab") && status.found)
    {
        if let Some(exe) = status.path.as_ref().map(PathBuf::from) {
            status.account = run_with_timeout_in(&exe, &["auth", "status"], AUTH_PROBE_TIMEOUT)
                .filter(|(ok, _)| *ok || status.id == "glab")
                .and_then(|(_, output)| {
                    if status.id == "glab" {
                        crate::commands::account::glab_logins(&output)
                            .next()
                            .map(|(_, user)| user.to_string())
                    } else {
                        parse_gh_auth_status(&output)
                    }
                });
        }
    }

    let rustup_found = statuses
        .iter()
        .any(|status| status.id == "rustup" && status.found);
    for status in &mut statuses {
        status.caps = caps_for(
            &status.id,
            status.found,
            status.source.as_deref(),
            rustup_found,
        );
        if status.id == "nvm" {
            status.caps.can_list_remote = nvm_binary;
        }
    }
    // 「安装」按钮**保留**:降级后 found=false,`caps_for` 本身就给出 can_install=true
    // (更新/卸载仍为 false,因为命中的是 standalone 来源、且卸载 app 自带 git 无意义)。
    // 不额外清零的理由:`xcode-select --install` 是首选动作(hint 里已写明),但装完 CLT
    // 后用户可能仍想装 brew 版 git;按钮留着让他自己决定,不该由我们替他关掉。
    retain_for_platform(platform, &mut statuses);
    statuses
}

/// 把「Apple 自带的桩 git」标为不可用(仅在 CLT / Xcode 不可用时)。
///
/// 判据全在 `xcode::git_stub_hint` 里(命中路径 + xcode 结论),本函数只负责接线:
/// 改 `found`、清版本、挂上与 xcode 同一份 hint。
///
/// 不改 caps:降级后 `found=false`,后续 `caps_for` 自然给出「可安装」——这是用户明确
/// 要求保留的入口,不要在这里替他关掉。
///
/// 「完整 Xcode / 仅 CLT」两种状态在这里一律不动 —— 那两种机器上的 `/usr/bin/git`
/// 是真 git,返回后 `found` 保持 true(**不得误伤**)。
#[cfg(any(target_os = "macos", test))]
pub(super) fn downgrade_git_stub(statuses: &mut [ToolchainStatus]) {
    let xcode_hint = statuses
        .iter()
        .find(|status| status.id == "xcode")
        .and_then(|status| status.hint);
    let Some(hit) = statuses
        .iter()
        .find(|status| status.id == "git")
        .and_then(|status| status.path.clone())
    else {
        return;
    };
    let Some(hint) = super::xcode::git_stub_hint(&hit, xcode_hint) else {
        return;
    };
    if let Some(git) = statuses.iter_mut().find(|status| status.id == "git") {
        git.found = false;
        git.version = None;
        git.hint = Some(hint);
    }
}

fn command_versions(
    exe: &Path,
    args: &[&str],
    parse: fn(&str) -> Vec<ToolchainVersion>,
) -> Vec<ToolchainVersion> {
    run_with_timeout(exe, args)
        .filter(|(ok, _)| *ok)
        .map(|(_, output)| parse(&output))
        .unwrap_or_default()
}

fn detect_one(
    spec: &ToolSpec,
    hit: Option<PathBuf>,
    skip_probe: bool,
    probe: &impl Fn(&ToolSpec, &Path) -> Option<String>,
) -> ToolchainStatus {
    let mut status = ToolchainStatus {
        id: spec.id.to_string(),
        kind: spec.kind,
        found: hit.is_some(),
        version: None,
        path: hit.as_ref().map(|path| display_path(path)),
        source: hit.as_ref().map(|path| classify_source(path)),
        versions: Vec::new(),
        account: None,
        hint: None,
        caps: ToolchainCaps {
            can_install: false,
            can_update: false,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
    };
    if let (false, Some(exe)) = (skip_probe, &hit) {
        status.version = probe(spec, exe);
    }
    status
}

/// `HOMEBREW_PREFIX` 的环境变量名(Homebrew 用它标出实际安装前缀)。
pub(super) const HOMEBREW_PREFIX_ENV: &str = "HOMEBREW_PREFIX";

/// brew 可执行文件相对 prefix 的位置(macOS 上是 `bin/brew`)。
const BREW_BIN_SUBPATH: &str = "bin/brew";

/// 静态候选 prefix:Apple Silicon 的 `/opt/homebrew` 与 Intel 的 `/usr/local`。
///
/// 两者本来也在 `process::fallback_probe_dirs` 的兜底目录里,但那条路径的前提是
/// 「登录 shell 探测失败」——探测成功时只认 shell 的真实 PATH。用户按官方方式装了
/// brew 却没配 `shellenv` 时,GUI 冷启动的 PATH 里没有 `/opt/homebrew/bin`,
/// 于是 brew 整条漏掉;所以静态 prefix 独立列在这里,不依赖兜底目录何时生效。
pub(super) const HOMEBREW_STATIC_PREFIXES: &[&str] = &["/opt/homebrew", "/usr/local"];

/// brew 检测项的命中路径。优先级(顺序本身是判据,不是美观):
/// 1. `HOMEBREW_PREFIX` 指向的 prefix —— 用户把 brew 装到 `/Users/x/homebrew` 这类
///    非标准位置时,静态表与不含 shellenv 的 PATH 都会漏,而这个环境变量一定指对;
/// 2. PATH(登录 shell 的真实 PATH 由 `cli_hits_on_path` 提供)—— 配了 `shellenv`
///    的用户靠这条命中,拿到的就是「用户在终端里 `which brew` 会得到的那个」;
/// 3. 静态 prefix 兜底 —— 探测失败或未配 shellenv 时仍能认出 Apple Silicon / Intel
///    的标准安装。
///
/// 环境变量必须排在静态 prefix **之前**:改过 prefix 的用户,`/opt/homebrew/bin/brew`
/// 往往仍是旧安装残留且依然可执行,静态项在前就会报出用户已经不用的那个 brew
/// (版本、来源、更新通道全部指向旧 prefix)。
///
/// 每一跳都要过「可执行文件真的存在」这一关(由 `brew_hit_with` 自己保证,不依赖
/// 调用方):静态 prefix 是猜的,卸载后残留的空目录最典型;PATH 那一跳虽然上游
/// `cli_hits_on_path` 已经校验过,但判据放在这里才是结构性的。
///
/// 无平台门控:遍历 `TOOLS` 的是 `detect_toolchains_with`(`detect_one` 只拿已算好的
/// 命中,不碰注册表),而 `detect_toolchains_on` 在每个平台都传 `tool_hits_on_path`,
/// 所以本函数在 Windows 上也有真实调用方(只是结果随后被 `hidden_on_platform` 剔除)
/// ——门控加在这里会触发 `cannot find`,加在调用点又会是 dead_code。
/// 可执行判定由 `brew_candidate_is_executable` 按平台给实现。
pub(super) fn brew_hit() -> Option<PathBuf> {
    let env_prefix = std::env::var_os(HOMEBREW_PREFIX_ENV).filter(|value| !value.is_empty());
    brew_hit_with(
        env_prefix.map(|prefix| Path::new(&prefix).join(BREW_BIN_SUBPATH)),
        cli_hits_on_path("brew").into_iter().next(),
        static_brew_candidates(HOMEBREW_STATIC_PREFIXES),
        brew_candidate_is_executable,
    )
}

/// 「这个候选路径是不是可用的 brew 可执行文件」。
/// Unix 判 `is_file && mode & 0o111`(与 `cli_hits_on_path` 同一判据,避免两套口径);
/// Windows 只判存在(本项在 Windows 上最终会被剔除,不值得为它引入权限位依赖)。
#[cfg(unix)]
fn brew_candidate_is_executable(path: &Path) -> bool {
    is_executable_file(path)
}

#[cfg(windows)]
fn brew_candidate_is_executable(path: &Path) -> bool {
    path.is_file()
}

/// `brew_hit` 的判定本体:三个来源与「文件是否存在」全部作为参数传入。
/// 这样单测能钉住**优先级**与**逐跳存在性校验**,而不依赖测试机装了什么 brew
/// (本机一定装/CI runner 一定没装这类差异会让断言随机器漂移)。
pub(super) fn brew_hit_with(
    env_candidate: Option<PathBuf>,
    path_hit: Option<PathBuf>,
    static_candidates: Vec<PathBuf>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    // **三跳一律过存在性校验**,不靠调用方施舍。此前 PATH 那一跳是
    // `if path_hit.is_some() { return path_hit }`,与上方 doc 的「每一跳都要过这一关」
    // 直接矛盾 —— 现网没出问题只是因为 `cli_hits_on_path` 自己带了校验(unix 走
    // `is_executable_file`、Windows 走 `where.exe`),这属于「判据写在 doc 上、
    // 却不由结构兜住」。把校验放进这里,「漏掉一跳」就变成做不到错,而不是记得做。
    if let Some(candidate) = env_candidate.filter(|candidate| exists(candidate)) {
        return Some(candidate);
    }
    if let Some(candidate) = path_hit.filter(|candidate| exists(candidate)) {
        return Some(candidate);
    }
    static_candidates
        .into_iter()
        .find(|candidate| exists(candidate))
}

/// 静态 prefix → 候选可执行路径(纯函数,与真实 Environment 和文件系统都无关)。
///
/// 无平台门控:`brew_hit` 在所有平台都调用它,而 `brew_hit` 由 `tool_hits_on_path`
/// 调用、后者又由 `detect_toolchains_with` 在**每个平台**遍历 `TOOLS` 时调用
/// (`detect_one` 不碰注册表)。加 `unix` 门控会让 Windows 那遍报 `cannot find`。
pub(super) fn static_brew_candidates(static_prefixes: &[&str]) -> Vec<PathBuf> {
    static_prefixes
        .iter()
        .map(|prefix| Path::new(prefix).join(BREW_BIN_SUBPATH))
        .collect()
}

#[cfg(not(windows))]
pub(super) fn fill_unix_nvm(status: &mut ToolchainStatus) {
    let Some(home) = user_home_path() else {
        return;
    };
    let root = home.join(".nvm");
    if !root.is_dir() {
        return;
    }
    let mut names: Vec<String> = child_dir_names(&root.join("versions").join("node"))
        .into_iter()
        .filter_map(|name| {
            let bare = name.trim_start_matches('v').to_string();
            bare.starts_with(|character: char| character.is_ascii_digit())
                .then_some(bare)
        })
        .collect();
    names.sort_by(|a, b| natural_version_cmp(a, b));
    let alias = std::fs::read_to_string(root.join("alias").join("default"))
        .unwrap_or_default()
        .trim()
        .trim_start_matches('v')
        .to_string();
    let current_name = if let Some(exact) = names.iter().find(|name| **name == alias) {
        Some(exact.clone())
    } else {
        names
            .iter()
            .filter(|name| name.starts_with(&format!("{alias}.")))
            .max()
            .cloned()
    };
    status.found = true;
    status.version = None;
    status.path = Some(display_path(&root));
    status.source = Some("standalone".to_string());
    status.versions = names
        .into_iter()
        .map(|name| ToolchainVersion {
            current: Some(&name) == current_name.as_ref(),
            name,
        })
        .collect();
}

#[cfg(not(windows))]
fn child_dir_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_dir())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}
