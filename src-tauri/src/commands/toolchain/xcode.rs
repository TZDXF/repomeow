//! Xcode / 命令行工具(CLT)检测项:回答「为什么 git / 构建不能用」。
//!
//! macOS 上未装 CLT 时 `/usr/bin/git` 是个桩:执行会弹「安装命令行开发者工具」
//! 的系统对话框,`GIT_TERMINAL_PROMPT=0` 拦不住,用户侧表现为 git 操作卡住或失败。
//! 因此把这些状态显式做进「开发环境」面板,而不是让用户去猜。
//!
//! 三种状态用 `xcode-select -p` 的输出来区分:
//! - `/Applications/Xcode*.app/Contents/Developer` → 完整 Xcode
//! - `/Library/Developer/CommandLineTools` → 仅命令行工具
//! - 命令失败 / 无输出 → 都没装,给 `xcode-select --install` 指引
//!
//! 这条结论同时决定「git 能不能用」:CLT 都没装时 `/usr/bin/git` 就是上面那个桩,
//! 所以 git 检测项的降级判定(`git_stub_hint`)也放在本模块,与 xcode 共用同一份
//! hint 文案(`models::ToolchainHint` + 前端 `xcodeHints` 词条),不新造第二份。
//!
//! 纯逻辑放在 `classify_developer_dir_with` / `parse_xcodebuild_version` 里,只在
//! `macos` 与 `test` 目标编译(与 `open/macos_apps.rs` 同一门控口径):Windows/Linux
//! 的 CI 照样能跑单测,又不会在非 macOS 的 lib 目标上变成 dead_code。
//!
//! 导入也需要门控而不只是函数:`cargo clippy --all-targets` 按
//! (平台 × lib / lib-test / bin) 多遍编译,`ToolchainHint` 在本文件的全部引用都落在
//! `macos` 或 `test` 门控之下,所以非 macOS 的 lib 那遍会报 `unused import`。

#[cfg(any(target_os = "macos", test))]
use std::path::Path;

#[cfg(any(target_os = "macos", test))]
use crate::models::ToolchainHint;
use crate::models::{ToolchainCaps, ToolchainKind, ToolchainStatus};

/// 平台参数与 `detect::current_platform()` 同一枚举,便于单测覆盖「非 macOS 剔除」
use super::detect::Platform;

/// `xcode-select -p` 的输出分类(生产路径用)。`None` 表示都没装
/// (空输出/命令失败时调用方传入空串)。
#[cfg(target_os = "macos")]
pub(super) fn classify_developer_dir(output: &str) -> Option<ToolchainHint> {
    classify_developer_dir_with(output, |path| path.is_dir())
}

/// 同上，把「目录是否存在」作为参数传入:单测因此与测试机状态无关
/// (不能因为「这台机器没装 CLT」就让断言跳过,那等于没钉住)。
#[cfg(any(target_os = "macos", test))]
pub(super) fn classify_developer_dir_with(
    output: &str,
    exists: impl Fn(&Path) -> bool,
) -> Option<ToolchainHint> {
    let value = output.trim();
    if value.is_empty() {
        return Some(ToolchainHint::XcodeMissing);
    }
    // 目录已被用户删掉:路径是陈旧的,不是「装了」
    if !exists(Path::new(value)) {
        return Some(ToolchainHint::XcodeDeveloperDirStale);
    }
    if is_command_line_tools_dir(value) {
        return Some(ToolchainHint::CommandLineToolsOnly);
    }
    // 完整 Xcode:.../Xcode.app/Contents/Developer 或 .../Xcode-beta.app/Contents/Developer
    if value.contains(".app/Contents/Developer") {
        return Some(ToolchainHint::XcodeFull);
    }
    // 路径在但既不是 CLT 也不是 .app 内:Xcode 的活跃开发者目录被手动改过,
    // 视作完整工具链(能解析 xcrun 即可),不误报为「都没装」
    Some(ToolchainHint::XcodeFull)
}

/// Apple 自带的 git:CLT / 完整 Xcode 不可用时它只是个「执行才弹安装对话框」的桩
/// (见模块文档)。按 PATH 上命中的**字面路径**判定 —— brew 版 git
/// (`/usr/local/bin/git`、`/opt/homebrew/bin/git`)是真二进制,不能一起降级。
#[cfg(any(target_os = "macos", test))]
const APPLE_SYSTEM_GIT: &str = "/usr/bin/git";

/// git 是否该被标成「不可用」,以及要复用的哪份 xcode hint。
///
/// 判定只依赖两件事实:xcode 检测项的结论,与 PATH 上命中的是不是 Apple 自带的
/// `/usr/bin/git`。文案**直接复用**该 hint(前端就取 `xcodeHints` 同一组词条),
/// 不新造第二份 —— 否则同一屏上会出现「Xcode / CLT 未安装」与「git 已安装」
/// 自相矛盾的两行,还想让用户去点那条 `xcode-select --install` 指引。
///
/// - 都没装 → `XcodeMissing`:用户要做的正是 `xcode-select --install`;
/// - 开发者目录已失效 → `XcodeDeveloperDirStale`:同一份路径事实下 git 同样跑不起来
///   (`DEVELOPER_DIR` 指向不存在路径时 `xcode-select -p` 仍打印该路径,而
///   `/usr/bin/git --version` 以非 0 退出 —— 本 issue 的等价驱动证据);
/// - 完整 Xcode / 仅 CLT → `None`:`/usr/bin/git` 是真 git,**不得误伤**。
#[cfg(any(target_os = "macos", test))]
pub(super) fn git_stub_hint(hit: &str, xcode: Option<ToolchainHint>) -> Option<ToolchainHint> {
    git_stub_hint_from(Some(hit), xcode)
}

/// 同 `git_stub_hint`,但把「没有命中」也作为一种输入:`None` 表示 PATH 上没有 git。
///
/// 单独给出这个形态是为了让调用方能在**探测之前**就判定「命中的是不是桩」——
/// 桩绝不能被执行(见 `detect::detect_toolchains_with` 的说明)。
#[cfg(any(target_os = "macos", test))]
pub(super) fn git_stub_hint_from(
    hit: Option<&str>,
    xcode: Option<ToolchainHint>,
) -> Option<ToolchainHint> {
    if hit != Some(APPLE_SYSTEM_GIT) {
        return None;
    }
    match xcode? {
        ToolchainHint::XcodeMissing => Some(ToolchainHint::XcodeMissing),
        ToolchainHint::XcodeDeveloperDirStale => Some(ToolchainHint::XcodeDeveloperDirStale),
        ToolchainHint::XcodeFull | ToolchainHint::CommandLineToolsOnly => None,
    }
}

/// 是否是「命令行工具」的开发者目录。
///
/// 不能只认标准的 `/Library/Developer/CommandLineTools`:用户可以
/// `xcode-select -s ~/CommandLineTools` 把 CLT 装/指到任意位置,而那个目录里
/// 同样只有 CLT(没有 Xcode.app),没有 `bin/xcodebuild` 之外的产物。
/// 因此改为看目录形态:目录名是 `CommandLineTools`(标装或自定义位置),
/// 或目录里没有 `../Xcode.app` 这种上层 Xcode 结构,则一律判为「仅 CLT」。
/// 仍保留标准路径的精确判断作为主路径。
#[cfg(any(target_os = "macos", test))]
fn is_command_line_tools_dir(value: &str) -> bool {
    // 标准路径(含 user 级安装时常见的前缀变体)
    if value.ends_with("/Library/Developer/CommandLineTools") {
        return true;
    }
    // 自定义位置:`xcode-select -s <任意目录>`,目录名通常是 CommandLineTools
    Path::new(value)
        .file_name()
        .map(|name| name.to_string_lossy())
        .is_some_and(|name| name.eq_ignore_ascii_case("CommandLineTools"))
}

/// 从 `xcodebuild -version` 输出取首行版本(形如 `Xcode 16.1`),取不到返回 None。
/// 仅用于「完整 Xcode」时补齐版本号。
#[cfg(any(target_os = "macos", test))]
pub(super) fn parse_xcodebuild_version(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        // 只认首个非空行:许可未接受 / 报错时 stdout 可能是空,stderr 的报错在后面,
        // 不能把任意一行当成版本号
        .find(|line| !line.is_empty())
        .filter(|line| line.starts_with("Xcode"))
        .map(str::to_string)
}

/// 从 `xcode-select -p` 的 stdout 取开发者目录。
/// `run_with_timeout` 把 stdout 与 stderr 拼在一起(stderr 在 stdout 之内并不保证),
/// 所以这里只取「第一行、且看起来是绝对路径」的那一行,否则返回空串。
/// 这样命令成功但 stderr 有噪音时不会被误判成「开发者目录已失效」。
#[cfg(any(target_os = "macos", test))]
pub(super) fn first_absolute_path_line(output: &str) -> String {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find(|line| line.starts_with('/'))
        .unwrap_or_default()
        .to_string()
}

/// 每种状态对应的 (是否视为已安装, 展示用标题)。
/// 标题用英文技术名词原文(与 `displayName` 的 pwsh / vp 同一口径),
/// 需要本地化的措辞由前端按 hint 取词条。
#[cfg(any(target_os = "macos", test))]
fn describe_hint(hint: ToolchainHint) -> (bool, String) {
    match hint {
        ToolchainHint::XcodeFull => (true, "Xcode".to_string()),
        ToolchainHint::CommandLineToolsOnly => (true, "Command Line Tools".to_string()),
        ToolchainHint::XcodeMissing => (false, "xcode-select --install".to_string()),
        ToolchainHint::XcodeDeveloperDirStale => (false, "stale developer dir".to_string()),
    }
}

/// xcode 检测项本体。
///
/// macOS:先跑 `xcode-select -p` 拿开发者目录并按结果分类;
/// 仅「完整 Xcode」时才跑 `xcodebuild -version` 取版本。
/// 两条命令都走 `run_with_timeout`(3s):`xcodebuild` 在许可未接受时会报错且可能
/// 长时间不返回,超时即放弃,绝不卡住「重新检测」。
/// 其他平台:恒为未找到且不给 hint(`hidden_on_platform` 会把整条剔除)。
#[cfg(target_os = "macos")]
pub(super) fn detect_xcode_status(_platform: Platform) -> ToolchainStatus {
    use super::process::{display_path, run_with_timeout};

    let select = run_with_timeout(Path::new("xcode-select"), &["-p"]);
    // run_with_timeout 返回的是 stdout+stderr 合并文本:只取第一行绝对路径,
    // 避免「命令成功但 stderr 有噪音」被当成路径去判 is_dir 而误报「目录已失效」
    let dir = select
        .as_ref()
        .filter(|(ok, _)| *ok)
        .map(|(_, output)| first_absolute_path_line(output))
        .unwrap_or_default();
    let hint = classify_developer_dir(&dir);
    let found = hint.map(|hint| describe_hint(hint).0).unwrap_or(false);

    let mut status = ToolchainStatus {
        id: "xcode".to_string(),
        kind: ToolchainKind::Apple,
        found,
        version: None,
        path: (!dir.is_empty()).then(|| display_path(Path::new(&dir))),
        source: Some("standalone".to_string()),
        versions: Vec::new(),
        account: None,
        hint,
        caps: ToolchainCaps {
            can_install: false,
            can_update: false,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
    };

    // 「仅 CLT」拿不到 Xcode 版本(那台机上的 xcodebuild 会报 requires Xcode),
    // 所以只在完整 Xcode 下探版本;探失败不影响 found 与 hint
    if found && hint == Some(ToolchainHint::XcodeFull) {
        if let Some((true, output)) = run_with_timeout(Path::new("xcodebuild"), &["-version"]) {
            status.version = parse_xcodebuild_version(&output);
        }
    }
    status
}

/// 非 macOS:没有 Xcode 这一说,固定未找到且不给 macOS 专属指引。
#[cfg(not(target_os = "macos"))]
pub(super) fn detect_xcode_status(_platform: Platform) -> ToolchainStatus {
    ToolchainStatus {
        id: "xcode".to_string(),
        kind: ToolchainKind::Apple,
        found: false,
        version: None,
        path: None,
        source: None,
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_hides_xcode_item_off_macos() {
        use crate::commands::toolchain::detect::hidden_on_platform;
        // 非 macOS 一律剔除(无论 found);macOS 保留(无论 found,以便给出指引)
        assert!(hidden_on_platform(Platform::Windows, "xcode", true));
        assert!(hidden_on_platform(Platform::Linux, "xcode", true));
        assert!(!hidden_on_platform(Platform::Macos, "xcode", false));
        assert!(!hidden_on_platform(Platform::Macos, "xcode", true));
    }

    /// 只在非 macOS 目标上有意义:macOS 上这个函数会去真跑 `xcode-select -p`,
    /// 结果取决于测试机装了什么,不能断言
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn non_macos_status_is_not_found_without_hint() {
        let status = detect_xcode_status(Platform::Windows);
        assert!(!status.found);
        assert!(status.hint.is_none(), "非 macOS 不该给出 macOS 专属指引");
        assert!(status.version.is_none());
        assert_eq!(status.kind, ToolchainKind::Apple);
    }

    #[test]
    fn classifies_full_xcode() {
        let all = |_: &Path| true;
        let dir = "/Applications/Xcode.app/Contents/Developer";
        assert_eq!(
            classify_developer_dir_with(dir, all),
            Some(ToolchainHint::XcodeFull)
        );
        // beta 版同样是完整 Xcode
        assert_eq!(
            classify_developer_dir_with("/Applications/Xcode-beta.app/Contents/Developer", all),
            Some(ToolchainHint::XcodeFull)
        );
    }

    #[test]
    fn classifies_command_line_tools_only() {
        let all = |_: &Path| true;
        assert_eq!(
            classify_developer_dir_with("/Library/Developer/CommandLineTools", all),
            Some(ToolchainHint::CommandLineToolsOnly)
        );
    }

    #[test]
    fn classifies_missing_and_stale() {
        let all = |_: &Path| true;
        let none = |_: &Path| false;
        // 空输出 = 命令失败或用户未选择过开发者目录
        assert_eq!(
            classify_developer_dir_with("", all),
            Some(ToolchainHint::XcodeMissing)
        );
        assert_eq!(
            classify_developer_dir_with("   \n", all),
            Some(ToolchainHint::XcodeMissing)
        );
        // 路径写了但目录不存在:陈旧,不是「已安装」
        assert_eq!(
            classify_developer_dir_with("/Applications/Gone.app/Contents/Developer", none),
            Some(ToolchainHint::XcodeDeveloperDirStale)
        );
        // 同一个路径在目录存在时算完整 Xcode
        assert_eq!(
            classify_developer_dir_with("/Applications/Xcode.app/Contents/Developer", all),
            Some(ToolchainHint::XcodeFull)
        );
    }

    #[test]
    fn parses_xcodebuild_version_header() {
        let real = "Xcode 16.1\nBuild version 16B40\n";
        assert_eq!(
            parse_xcodebuild_version(real).as_deref(),
            Some("Xcode 16.1")
        );
        // 许可未接受时 stdout 为空、报错在 stderr:拿不到版本就是 None,不伪造
        assert_eq!(parse_xcodebuild_version(""), None);
        assert_eq!(
            parse_xcodebuild_version("xcode-select: error: tool 'xcodebuild' requires Xcode"),
            None
        );
    }

    /// 非标准位置安装的 CLT(`xcode-select -s ~/CommandLineTools` 是官方支持的用法)
    /// 不能落到「完整 Xcode」兜底分支并去跑 xcodebuild
    #[test]
    fn classifies_nonstandard_command_line_tools_dir() {
        let all = |_: &Path| true;
        assert_eq!(
            classify_developer_dir_with("/Users/dev/CommandLineTools", all),
            Some(ToolchainHint::CommandLineToolsOnly)
        );
        assert_eq!(
            classify_developer_dir_with("/opt/clt/CommandLineTools", all),
            Some(ToolchainHint::CommandLineToolsOnly)
        );
        // .app 内的开发者目录不能被目录名规则误伤(Xcode.app 的末段是 Developer)
        assert_eq!(
            classify_developer_dir_with("/Applications/Xcode.app/Contents/Developer", all),
            Some(ToolchainHint::XcodeFull)
        );
    }

    /// git 检测项的降级判定(xcode 结论 × 命中路径),这是「同一屏两行不自相矛盾」的
    /// 唯一判据:完整 Xcode / 仅 CLT 下 `/usr/bin/git` 是真 git,必须保持「已安装」。
    #[test]
    fn git_is_unavailable_only_for_the_apple_stub_when_toolchain_is_unusable() {
        use super::git_stub_hint;
        // Apple 自带的桩 + 两种「不可用」结论 → 降级,并复用同一份 hint
        assert_eq!(
            git_stub_hint(APPLE_SYSTEM_GIT, Some(ToolchainHint::XcodeMissing)),
            Some(ToolchainHint::XcodeMissing),
        );
        assert_eq!(
            git_stub_hint(
                APPLE_SYSTEM_GIT,
                Some(ToolchainHint::XcodeDeveloperDirStale)
            ),
            Some(ToolchainHint::XcodeDeveloperDirStale),
        );
        // 完整 Xcode / 仅 CLT:/usr/bin/git 是真 git,不得误伤(返修约束)
        assert_eq!(
            git_stub_hint(APPLE_SYSTEM_GIT, Some(ToolchainHint::XcodeFull)),
            None
        );
        assert_eq!(
            git_stub_hint(APPLE_SYSTEM_GIT, Some(ToolchainHint::CommandLineToolsOnly)),
            None
        );
        // 没有 xcode 结论(非 macOS 的调用方 / 探测缺项)时不降级
        assert_eq!(git_stub_hint(APPLE_SYSTEM_GIT, None), None);
        // PATH 上没有 git:同样不该降级(那是「未检测到」,不是「不可用」)
        assert_eq!(
            git_stub_hint_from(None, Some(ToolchainHint::XcodeMissing)),
            None
        );
        assert_eq!(
            git_stub_hint_from(Some(APPLE_SYSTEM_GIT), Some(ToolchainHint::XcodeMissing)),
            Some(ToolchainHint::XcodeMissing),
        );
        // brew / 用户自装的 git 是真二进制:即使 CLT 都没装也照常可用
        for hit in [
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
            "/usr/bin/git-real",
        ] {
            assert_eq!(git_stub_hint(hit, Some(ToolchainHint::XcodeMissing)), None);
        }
    }

    /// `run_with_timeout` 把 stdout 与 stderr 拼接回来:命令成功但 stderr 有噪音时,
    /// 不能把噪音当成开发者目录。只取第一行绝对路径即可。
    #[test]
    fn picks_first_absolute_path_line_from_merged_output() {
        assert_eq!(
            first_absolute_path_line("/Applications/Xcode.app/Contents/Developer\n"),
            "/Applications/Xcode.app/Contents/Developer"
        );
        // stderr 噪音在 stdout 前面 / 后面都不影响
        assert_eq!(
            first_absolute_path_line(
                "warning: xcode-select is deprecated\n/Applications/Xcode.app/Contents/Developer\n"
            ),
            "/Applications/Xcode.app/Contents/Developer"
        );
        assert_eq!(
            first_absolute_path_line(
                "/Library/Developer/CommandLineTools\nxcode-select: warning: ...\n"
            ),
            "/Library/Developer/CommandLineTools"
        );
        // 全是噪音 => 空串,调用方按「都没装」处理,不会构造出垃圾路径
        assert_eq!(
            first_absolute_path_line(
                "xcode-select: error: unable to get active developer directory"
            ),
            ""
        );
        assert_eq!(first_absolute_path_line(""), "");
    }

    /// macOS 上必须总能给出一个 hint(不能是 None——那会退化成一句「未检测到」);
    /// found 与 hint 的一致性也要成立。本用例不看具体值,因此与测试机装没装无关。
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_status_always_carries_a_hint_consistent_with_found() {
        let status = detect_xcode_status(Platform::Macos);
        assert_eq!(status.kind, ToolchainKind::Apple);
        let hint = status.hint.expect("macOS 上应总能给出三种状态之一");
        assert_eq!(status.found, describe_hint(hint).0);
        // 仅完整 Xcode 才有版本(其他情形拿不到也不该伪造)
        if hint != ToolchainHint::XcodeFull {
            assert!(status.version.is_none());
        }
    }

    /// found 与 hint 的对应关系:只有「装了东西」才 found=true
    #[test]
    fn hint_maps_to_found_and_spotlight() {
        for (hint, found, caption) in [
            (ToolchainHint::XcodeFull, true, "Xcode"),
            (
                ToolchainHint::CommandLineToolsOnly,
                true,
                "Command Line Tools",
            ),
            (ToolchainHint::XcodeMissing, false, "xcode-select --install"),
            (ToolchainHint::XcodeDeveloperDirStale, false, "stale"),
        ] {
            let (is_found, caption_text) = describe_hint(hint);
            assert_eq!(is_found, found, "{caption}");
            assert!(
                caption_text.contains(caption),
                "{hint:?} 的标题应包含 {caption},实际是 {caption_text}"
            );
        }
    }
}
