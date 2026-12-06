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
//! 纯逻辑放在 `classify_developer_dir` 里,便于在 Windows/Linux 的 CI 上跑单测
//! (与 `open/macos_apps.rs` 同一口径:平台相关只体现在「谁来喂数据」)。

use std::path::Path;

use crate::models::{ToolchainCaps, ToolchainHint, ToolchainKind, ToolchainStatus};

/// 平台参数与 `detect::current_platform()` 同一枚举,便于单测覆盖「非 macOS 剔除」
use super::detect::Platform;

/// `xcode-select -p` 的输出分类(生产路径用)。`None` 表示都没装
/// (空输出/命令失败时调用方传入空串)。
#[cfg(target_os = "macos")]
pub(super) fn classify_developer_dir(output: &str) -> Option<ToolchainHint> {
    classify_developer_dir_with(output, |path| path.is_dir())
}

/// 同上,把「目录是否存在」作为参数传入:单测因此与测试机状态无关
/// (不能因为「这台机器没装 CLT」就让断言跳过,那等于没钉住)。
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
    if value.ends_with("/Library/Developer/CommandLineTools") {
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

/// 从 `xcodebuild -version` 输出取首行版本(形如 `Xcode 16.1`),取不到返回 None。
/// 仅用于「完整 Xcode」时补齐版本号。
pub(super) fn parse_xcodebuild_version(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .filter(|line| line.starts_with("Xcode"))
        .map(str::to_string)
}

/// 每种状态对应的 (是否视为已安装, 展示用标题)。
/// 标题用英文技术名词原文(与 `displayName` 的 pwsh / vp 同一口径),
/// 需要本地化的措辞由前端按 hint 取词条。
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
    let dir = select
        .as_ref()
        .filter(|(ok, _)| *ok)
        .map(|(_, output)| output.trim().to_string())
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
        assert_eq!(classify_developer_dir_with(dir, all), Some(ToolchainHint::XcodeFull));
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
        assert_eq!(classify_developer_dir_with("", all), Some(ToolchainHint::XcodeMissing));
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
        assert_eq!(parse_xcodebuild_version("xcode-select: error: tool 'xcodebuild' requires Xcode"), None);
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
            (ToolchainHint::CommandLineToolsOnly, true, "Command Line Tools"),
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
