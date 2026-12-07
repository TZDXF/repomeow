//! 只读系统信息(设置页「关于」)与运行期架构判定。
//!
//! 全部只读、全部有超时:每条外部命令都走 `run_with_timeout`(3s),超时或失败
//! 只让对应字段变 `None`,绝不让「关于」页卡住。非 macOS 上 `collect` 整份返回
//! 空值(命令在 `tauri::generate_handler!` 里照样注册——那里不认 `#[cfg]`),
//! 前端据 `isMacOS()` 决定是否渲染。
//!
//! `ProcessArch` 是**运行期**的进程架构:Apple Silicon 上跑 x64 安装包(Rosetta
//! 翻译)时 `uname -m` 报 `x86_64`,与编译期 `cfg!(target_arch)` 一致,两者都
//! 说不出「用户在 Rosetta 下」这件事——后者由 `sysctl.proc_translated` 单独回答,
//! 只用于 UI 提示,**绝不参与选包**:架构必须匹配运行环境,照 arm64 下载会装出
//! 跑不起来的 JDK。
//!
//! 判定写成「参数化纯函数 + 一个 `cfg!` 取值点」:本机只跑得了一支,`cfg!` 分叉
//! 里的另一支永远不可断言(项目判据 3)。

use std::sync::OnceLock;

#[cfg(target_os = "macos")]
use std::path::Path;

use crate::models::SystemInfo;

#[cfg(target_os = "macos")]
use super::process::run_with_timeout;

/// 进程实际运行的架构。下载 JDK 等「必须匹配运行环境」的选择按这个来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcessArch {
    Arm64,
    X64,
}

/// 取输出里的首个非空行并两端去空白(`sw_vers` / `uname -m` / `arch` 共用)。
#[cfg(any(target_os = "macos", test))]
pub(super) fn first_line(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// 从「合并了 stderr 的输出」里取一个字段值。
///
/// `run_with_timeout` 把 stdout 与 stderr 拼在一起,命令失败时首行可能是报错文本
/// (如 `sw_vers: unknown option`),所以这里额外要求「不含空白」——版本号与构建号
/// 都是无空白的单 token,带空格的句子一律判为噪音。
#[cfg(any(target_os = "macos", test))]
pub(super) fn field_value(output: &str) -> Option<String> {
    first_line(output).filter(|value| !value.chars().any(char::is_whitespace))
}

/// 解析 `sysctl -n sysctl.proc_translated` 的取值。
///
/// `1` = 本进程正被 Rosetta 翻译;`0` = 原生执行;其他任何东西(包括 Intel 机器
/// 根本没有这个键时输出的报错文本)一律 `None` = **未知**,不猜成「原生」。
#[cfg(any(target_os = "macos", test))]
pub(super) fn parse_proc_translated(output: &str) -> Option<bool> {
    match output.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// 由「内核报告的机器架构」决定进程架构,取不到时退回编译期目标架构。
///
/// 判据全部参数化:本机只能跑一支,把 `cfg!` 写进函数体里另一支就永远不可断言。
/// `machine` 为 `None`(命令失败/超时/非 macOS)时行为与改动前**完全一致**
/// (编译期 `target_arch`)——探测不到绝不能改变下载目标。
pub(super) fn resolve_arch(machine: Option<&str>, compiled_arm64: bool) -> ProcessArch {
    match machine.map(str::trim) {
        Some("arm64") | Some("aarch64") => ProcessArch::Arm64,
        Some("x86_64") | Some("amd64") => ProcessArch::X64,
        _ => {
            if compiled_arm64 {
                ProcessArch::Arm64
            } else {
                ProcessArch::X64
            }
        }
    }
}

/// `uname -m` 报告的机器架构(仅 macOS:只有这里编译期与运行期会不一致)。
#[cfg(target_os = "macos")]
fn probe_uname_machine() -> Option<String> {
    let (ok, output) = run_with_timeout(Path::new("uname"), &["-m"])?;
    ok.then(|| field_value(&output)).flatten()
}

/// 「本进程是否正被 Rosetta 翻译执行」——全仓唯一取值点。
#[cfg(target_os = "macos")]
fn probe_proc_translated() -> Option<bool> {
    let (ok, output) = run_with_timeout(Path::new("sysctl"), &["-n", "sysctl.proc_translated"])?;
    if !ok {
        // 非零退出 = 键不存在(Intel 机器)或调用方式不对,两种情况都不该当成 false
        return None;
    }
    parse_proc_translated(&output)
}

/// `sw_vers <flag>` 取单个字段(如 `-productVersion` / `-buildVersion`)。
///
/// 逐字段各跑一次命令而不是解析整段输出:一次超时只损失一个字段,
/// 不会让整块信息全空。
#[cfg(target_os = "macos")]
fn sw_vers_field(flag: &str) -> Option<String> {
    let (ok, output) = run_with_timeout(Path::new("sw_vers"), &[flag])?;
    ok.then(|| field_value(&output)).flatten()
}

/// 本进程的运行期架构(进程内缓存:JDK 元数据查询会反复问同一个问题)。
///
/// Rosetta 下 `uname -m` 给出 `x86_64`,与下载目录一一对应——所以这里**不**读
/// `proc_translated`:`proc_translated` 只回答「用户该不该看到性能提示」。
pub(crate) fn process_arch() -> ProcessArch {
    static ARCH: OnceLock<ProcessArch> = OnceLock::new();
    *ARCH.get_or_init(|| {
        #[cfg(target_os = "macos")]
        let machine = probe_uname_machine();
        #[cfg(not(target_os = "macos"))]
        let machine: Option<String> = None;
        resolve_arch(machine.as_deref(), cfg!(target_arch = "aarch64"))
    })
}

/// 收集系统信息。非 macOS 返回默认值(全 `None`),不调用任何外部命令。
pub(super) fn collect() -> SystemInfo {
    #[cfg(target_os = "macos")]
    {
        SystemInfo {
            product_version: sw_vers_field("-productVersion"),
            build_version: sw_vers_field("-buildVersion"),
            machine: probe_uname_machine(),
            proc_translated: probe_proc_translated(),
            arch: run_with_timeout(Path::new("arch"), &[])
                .and_then(|(ok, output)| ok.then(|| field_value(&output)).flatten()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        SystemInfo::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{field_value, first_line, parse_proc_translated, resolve_arch, ProcessArch};

    /// 命令失败时 stderr 也在合并输出里:首行若是句子(带空白),一律不许当字段值。
    #[test]
    fn field_value_rejects_error_text_with_whitespace() {
        assert_eq!(field_value("27.3\n"), Some("27.3".to_string()));
        assert_eq!(field_value("  26C5056a \n"), Some("26C5056a".to_string()));
        assert_eq!(field_value("sw_vers: unknown option -x\n"), None);
        assert_eq!(field_value(""), None);
        assert_eq!(field_value("  \n\n"), None);
    }

    /// 只有 `1` / `0` 有语义:其余一律 `None`,不把「键不存在」猜成「原生」。
    #[test]
    fn proc_translated_only_understands_zero_and_one() {
        assert_eq!(parse_proc_translated("1\n"), Some(true));
        assert_eq!(parse_proc_translated(" 0 \n"), Some(false));
        assert_eq!(parse_proc_translated("2"), None);
        assert_eq!(parse_proc_translated("true"), None);
        assert_eq!(
            parse_proc_translated("sysctl: unknown oid 'sysctl.proc_translated'\n"),
            None
        );
        assert_eq!(parse_proc_translated(""), None);
    }

    /// 机器架构 × 编译期取值的交叉矩阵:结论必须来自「机器架构」而非编译期,
    /// 且取不到时退回编译期(不改变下载目录)。
    #[test]
    fn resolve_arch_covers_every_machine_and_fallback_combination() {
        // 正向:内核报告的两个架构都认,与编译期取值无关
        assert_eq!(resolve_arch(Some("arm64"), true), ProcessArch::Arm64);
        assert_eq!(resolve_arch(Some("arm64"), false), ProcessArch::Arm64);
        assert_eq!(resolve_arch(Some("x86_64"), false), ProcessArch::X64);
        // 反向防串台:上述两组都不能被编译期取值带偏
        assert_eq!(resolve_arch(Some("x86_64"), true), ProcessArch::X64);
        assert_eq!(resolve_arch(Some("arm64"), false), ProcessArch::Arm64);
        // 别名(Rosetta 下 uname 报 x86_64,Linux 报 aarch64/amd64)
        assert_eq!(resolve_arch(Some("aarch64"), false), ProcessArch::Arm64);
        assert_eq!(resolve_arch(Some("amd64"), true), ProcessArch::X64);
        // 探测失败/不可解析 → 编译期兜底,与改动前一致
        for unknown in [None, Some(""), Some("unknown"), Some("x86"), Some("i686")] {
            assert_eq!(resolve_arch(unknown, true), ProcessArch::Arm64);
            assert_eq!(resolve_arch(unknown, false), ProcessArch::X64);
        }
    }

    /// 合并输出里 stderr 噪音可能在前:取值只挑首个非空行。
    #[test]
    fn first_line_skips_leading_blank_lines() {
        assert_eq!(first_line("\n  arm64  \n"), Some("arm64".to_string()));
        assert_eq!(first_line("x86_64\narm64\n"), Some("x86_64".to_string()));
        assert_eq!(first_line("   \n\n"), None);
    }
}
