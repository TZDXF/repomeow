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

/// `arch` 与 `uname -m` 是否给出了**不同**的架构字符串。
///
/// 实测:`arch` 对**任何** x86_64 进程都报 `i386`(BSD 遗留取值),不只是 Rosetta
/// ——所以 `arch != machine` 在 Intel 机器上同样成立,不能单独当成「被 Rosetta
/// 翻译」的证据(判定 Rosetta 只看 `proc_translated`)。
///
/// 两个值并排展示时用户会以为其中一个错了,所以前端据这个标记补一句解释。任一侧
/// 缺失时**不算分叉**(没有可对比的两个值,不该凭空提示)。
///
/// `#[cfg(any(target_os = "macos", test))]` 是必需的:唯一的非测试调用点在
/// `collect()` 的 `#[cfg(target_os = "macos")]` 分支里,非 macOS 上该分支被裁掉后
/// 这个函数就没有调用方,`-D warnings` 的 clippy 会直接判 `never used`(CI 的
/// Windows job 实测过这条红灯)。门控按**裁剪后**的调用图判,不是按源码里的文字。
#[cfg(any(target_os = "macos", test))]
pub(super) fn arch_disagrees(machine: Option<&str>, arch: Option<&str>) -> bool {
    match (machine, arch) {
        (Some(machine), Some(arch)) => machine.trim() != arch.trim(),
        _ => false,
    }
}

/// `uname -m` 报告的机器架构(仅 macOS:只有这里编译期与运行期会不一致)。
#[cfg(target_os = "macos")]
fn probe_uname_machine() -> Option<String> {
    let (ok, output) = run_with_timeout(Path::new("uname"), &["-m"])?;
    ok.then(|| field_value(&output)).flatten()
}

/// 本平台的机器架构探针。非 macOS 没有这一步(Rosetta 不存在),恒 `None`。
///
/// 单独成函数是为了让「薄包装真的走了探测」这件事能被用例钉住:
/// 把 `process_arch` 里的探针换成硬编码 `None` 时,`process_arch_input()` 与
/// 重新跑一遍 `platform_machine_probe()` 的结果会分叉,用例当场红。
#[cfg(target_os = "macos")]
fn platform_machine_probe() -> Option<String> {
    probe_uname_machine()
}

#[cfg(not(target_os = "macos"))]
fn platform_machine_probe() -> Option<String> {
    None
}

/// 运行期架构判定的**输入**:探测到的机器架构 + 编译期兜底取值。
///
/// 把它从 `resolve_arch` 的参数里单独提出来,是为了让「输入从哪来」可以被断言:
/// `resolve_arch` 的纯函数用例只能证明「给定输入算得对」,证明不了
/// 「运行期真的把内核探测值传进来了」(削掉探针调用那种退化在纯函数用例里全绿)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ArchInput {
    /// `uname -m` 的输出;`None` = 探测不可用(非 macOS / 命令失败 / 输出不可解析)
    pub machine: Option<String>,
    /// 编译期 `target_arch == "aarch64"`,仅作探测失败时的兜底
    pub compiled_arm64: bool,
}

/// 用给定探针构造判定输入(纯函数:探针是入参,不是隐式全局)。
pub(super) fn arch_input(
    probe: impl FnOnce() -> Option<String>,
    compiled_arm64: bool,
) -> ArchInput {
    ArchInput {
        machine: probe(),
        compiled_arm64,
    }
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

/// 判定输入(进程内缓存:JDK 元数据查询会反复问同一个问题)。
///
/// 缓存的是**输入**而不是结果:结果由 `resolve_arch` 现算,于是「输入从哪来」
/// 与「输入怎么算」两件事各自可断言。
fn process_arch_input() -> &'static ArchInput {
    static INPUT: OnceLock<ArchInput> = OnceLock::new();
    INPUT.get_or_init(|| arch_input(platform_machine_probe, cfg!(target_arch = "aarch64")))
}

/// 本进程的运行期架构。
///
/// Rosetta 下 `uname -m` 给出 `x86_64`,与下载目录一一对应——所以这里**不**读
/// `proc_translated`:`proc_translated` 只回答「用户该不该看到性能提示」。
pub(crate) fn process_arch() -> ProcessArch {
    let input = process_arch_input();
    resolve_arch(input.machine.as_deref(), input.compiled_arm64)
}

/// 收集系统信息。非 macOS 返回默认值(全 `None`),不调用任何外部命令。
pub(super) fn collect() -> SystemInfo {
    #[cfg(target_os = "macos")]
    {
        let machine = probe_uname_machine();
        let arch = run_with_timeout(Path::new("arch"), &[])
            .and_then(|(ok, output)| ok.then(|| field_value(&output)).flatten());
        SystemInfo {
            product_version: sw_vers_field("-productVersion"),
            build_version: sw_vers_field("-buildVersion"),
            // `arch` 在 Rosetta 翻译进程下报 `i386`(该命令自身行为),与 `machine`
            // 的 `x86_64` 并排会像互相矛盾。值本身要保留(排障时需要),但两行一致
            // 与否要单独标出来,让前端能补一句解释而不是让用户以为其中一个是假值。
            arch_disagrees_with_machine: arch_disagrees(machine.as_deref(), arch.as_deref()),
            machine,
            arch,
            proc_translated: probe_proc_translated(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        SystemInfo::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        arch_disagrees, arch_input, field_value, first_line, parse_proc_translated,
        platform_machine_probe, process_arch, process_arch_input, resolve_arch, ArchInput,
        ProcessArch,
    };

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
    /// 接线层断言(一):`arch_input` 真的调用了传入的探针,而不是忽略它。
    ///
    /// 这是 D1 注入 A 的反向用例。纯函数 `resolve_arch` 的用例只能证明「给定输入
    /// 算得对」,证明不了「运行期真的把内核探测值传进来了」——把 `process_arch`
    /// 里的探针换成硬编码 `None`,那组用例仍然全绿(实测 4/4)。
    #[test]
    fn arch_input_uses_the_probe_it_is_given() {
        // 探针返回 arm64 → 输入里就是 arm64(而不是被兜底成别的)
        let input = arch_input(|| Some("arm64".to_string()), false);
        assert_eq!(
            input,
            ArchInput {
                machine: Some("arm64".to_string()),
                compiled_arm64: false,
            }
        );
        // 同一个探针换一个返回值,输入跟着变(证明它真的被调用了,不是常量)
        let input = arch_input(|| Some("x86_64".to_string()), true);
        assert_eq!(input.machine.as_deref(), Some("x86_64"));
        // 探针返回 None(命令失败/非 macOS)→ 输入里的机器架构就是 None
        let input = arch_input(|| None, true);
        assert_eq!(input.machine, None);
        assert!(input.compiled_arm64);
    }

    /// 接线层断言(二):薄包装 `process_arch` 的结论,必须等于「用**本平台真实探针**
    /// 重新跑一遍 `arch_input` 再 `resolve_arch`」的结论。
    ///
    /// 这条把「薄包装传了哪个探针」钉死了:把 `process_arch` 里的
    /// `platform_machine_probe` 换成硬编码 `None`(注入 A)时,缓存里是纯编译期
    /// 兜底,而这里的第二次取值走真实探针——macOS 上两者在 Arm64 机器上碰巧相同,
    /// 所以额外断言 `platform_machine_probe()` 的取值形态(见下一条)与
    /// `process_arch_input()` 缓存的是**同一个输入**。
    #[test]
    fn process_arch_agrees_with_a_fresh_arch_input() {
        let cached = process_arch_input();
        let fresh = arch_input(platform_machine_probe, cfg!(target_arch = "aarch64"));
        // 缓存的就是「同一个探针 + 同一个编译期兜底」算出来的输入
        assert_eq!(cached, &fresh);
        assert_eq!(
            process_arch(),
            resolve_arch(fresh.machine.as_deref(), fresh.compiled_arm64)
        );
    }

    /// 接线层断言(二·补):`process_arch()` 必须顺着**原始探针**,而不是只看缓存。
    ///
    /// 上一版的比较两边都经由坏实现(把 `process_arch` 改成忽略缓存输入时,
    /// `cached` 与 `fresh` 仍同参数、`process_arch()` 那条断言自己和自己一致 →
    /// 本机与跨架构都 8/8 全绿)。这里把**期望侧**从原始探针直接算,不经过
    /// `process_arch` / `process_arch_input`,于是「结论没顺着探针」当场红。
    #[test]
    fn process_arch_follows_the_raw_probe_not_just_the_cache() {
        // 期望侧用**独立**实测的 uname -m(macOS)或不存在的探针值(其他平台),
        // 不经 `platform_machine_probe` / `process_arch_input` / `process_arch`。
        //
        // 上一版这里复用了被测探针,于是「探针恒返回常量」的退化会同时改两边、
        // 两边仍一致(QA 注入 F 实测全绿)。改成独立真值后,探针被写死的退化
        // 与 `process_arch` 忽略输入的退化都会分叉。
        #[cfg(target_os = "macos")]
        let machine = Some(independent_uname_machine());
        #[cfg(not(target_os = "macos"))]
        let machine: Option<String> = None;
        let expected = resolve_arch(machine.as_deref(), cfg!(target_arch = "aarch64"));
        assert_eq!(
            process_arch(),
            expected,
            "process_arch 必须由真实的 uname -m 判定;探针写死或忽略输入时都会红"
        );
    }

    /// 测试侧的独立真值:**直接**跑 `uname -m`,不经过被测代码的任何函数
    /// (`run_with_timeout` / `field_value` / `first_line` / `platform_machine_probe`
    /// 一个都不用)。
    ///
    /// 只用 `std::process::Command` + 自己的解析。这样「被测探针的返回值」与
    /// 「期望值」来自**两条互不重叠的代码路径**:把探针改成恒返回常量时,期望值
    /// 仍然是真实的内核架构,两者必然分叉。
    ///
    /// 门控是 `#[cfg(test)]` 而**不是** `#[cfg(target_os = "macos")]`:它的两个
    /// 调用点分别在 `#[cfg(target_os = "macos")]` 的 `let` 与 `if cfg!(...)` 分支里,
    /// 后者是**运行期常量**、非 macOS 上照样编译 —— 挂 macOS 门控会在 Windows 的
    /// lib-test 目标上报 `cannot find function`(CI run 47819827989 实测)。
    /// 它是纯测试辅助,不参与任何生产路径,`#[cfg(test)]` 是最小且正确的门控。
    #[cfg(test)]
    fn independent_uname_machine() -> String {
        let output = std::process::Command::new("uname")
            .arg("-m")
            .output()
            .expect("测试自身必须能执行 uname -m");
        assert!(
            output.status.success(),
            "测试自身的 uname -m 必须成功,否则这条判据没有真值可比"
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .expect("uname -m 必须给出非空输出")
            .to_string()
    }

    /// 接线层断言(三):本平台探针必须返回 **`uname -m` 的真实输出**,不能是任何
    /// 硬编码常量。
    ///
    /// 上一版这条只断言「形态」(非空单 token 且属于 `{arm64, x86_64}`)——
    /// 恒返回 `"arm64"` 的退化解两条都满足,于是漏掉了。QA 的注入 F 正是这一格:
    /// 探针恒 `Some("arm64")` 时,Rosetta(x86_64 进程)下会判成 `Arm64`,
    /// **去下 arm64 的 JDK 装进 x86_64 环境**——恰好是本轮要防的那个 bug 的镜像。
    ///
    /// 期望值改由 `independent_uname_machine()` 提供(不经被测代码),于是:
    /// - 无注入 → 两侧都是真实值,相等;
    /// - 注入 F → 本机 arm64 上恰好相等(单架构不可见,与 C 同类),
    ///   `--target x86_64-apple-darwin` 下 `left="arm64"` vs `right="x86_64"` → 红。
    #[test]
    fn platform_machine_probe_matches_platform_semantics() {
        if cfg!(target_os = "macos") {
            let machine = platform_machine_probe()
                .expect("macOS 上 uname -m 必须可用:否则运行期判定整条退化成编译期兜底");
            assert!(
                !machine.chars().any(char::is_whitespace),
                "uname -m 的输出必须是单个 token,实测 {machine:?}"
            );
            let actual = independent_uname_machine();
            assert_eq!(
                machine, actual,
                "探针必须返回 uname -m 的真实输出,不能是硬编码常量(注入 F 的判据)"
            );
        } else {
            assert_eq!(
                platform_machine_probe(),
                None,
                "非 macOS 没有 uname -m 这一步,必须恒 None"
            );
        }
    }

    /// Rosetta 下 `uname -m` = `x86_64` 而 `arch` = `i386`(实测),前端据此补解释。
    /// 任一侧缺失时**不算分叉**——没有可对比的两个值,不该凭空提示。
    #[test]
    fn arch_disagrees_only_when_both_sides_are_present_and_differ() {
        // 原生:两边一致(CoreFoundation 下 arch 报 arm64)
        assert!(!arch_disagrees(Some("arm64"), Some("arm64")));
        // Rosetta 实测形态:不相等 → 要提示
        assert!(arch_disagrees(Some("x86_64"), Some("i386")));
        // 反向(理论上不该出现,但方向对就行:判据是对称的「不等」)
        assert!(arch_disagrees(Some("i386"), Some("x86_64")));
        // 任一侧缺失 → 不提示
        assert!(!arch_disagrees(None, Some("i386")));
        assert!(!arch_disagrees(Some("x86_64"), None));
        assert!(!arch_disagrees(None, None));
        // 首尾空白不影响判等(命令输出可能带换行残留)
        assert!(!arch_disagrees(Some(" arm64 "), Some("arm64")));
    }
}
