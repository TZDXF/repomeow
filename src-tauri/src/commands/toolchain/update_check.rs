//! 「更新」按钮的自动检测:按各工具的**第一通道**(winget / rustup / uv 自查 / brew)
//! 查询远端版本;第一通道不适用时退到 `remote_latest` 的公开发行元数据通道。
//!
//! 三态语义见 `ToolchainUpdateState`:`update_available` / `up_to_date` 是结论,
//! `unknown` 是「此来源没有通道」,`check_failed` 是「有通道但没查成」。
//! 任何一路失败都不许降级成「已是最新」。

use std::path::Path;
use std::time::Duration;

use crate::models::{ToolchainUpdateInfo, ToolchainUpdateState};

use super::dotnet;
use super::process::{classify_source, cli_hits_on_path, run_with_timeout_in};
use super::remote_latest::{self, Verdict};
use super::version::extract_semver;

/// 联网探测(winget / brew / rustup check)允许比本地探测更长的超时
const REMOTE_CHECK_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) fn check_toolchain_update_blocking(
    tool: &str,
    current: Option<&str>,
    refresh: bool,
) -> ToolchainUpdateInfo {
    let (state, latest) = match detect_update_state(tool, current, refresh) {
        Verdict::UpToDate => (ToolchainUpdateState::UpToDate, None),
        Verdict::Available(latest) => (ToolchainUpdateState::UpdateAvailable, latest),
        Verdict::NoChannel => (ToolchainUpdateState::Unknown, None),
        Verdict::Failed => (ToolchainUpdateState::CheckFailed, None),
    };
    ToolchainUpdateInfo {
        tool: tool.to_string(),
        state,
        latest,
    }
}

/// 先走第一通道,不适用(或失败)时退到远端发行元数据(`remote_latest`)。
///
/// 第一通道失败也退:**两条通道查的是同一个问题**(上游有没有比本地新的版本),
/// 多一次机会;两边都失败才落 `check_failed`。第一通道给了结论(可更新/已最新)
/// 就不再打远端 —— 包管理器知道得比版本号比较更多(比如 brew 已 pin、已 rebuild)。
fn detect_update_state(tool: &str, current: Option<&str>, refresh: bool) -> Verdict {
    let exe = cli_hits_on_path(tool).into_iter().next();
    if tool != "brew" && exe.is_none() {
        // 未安装:没有可比较/可更新的对象
        return Verdict::NoChannel;
    }
    let source = exe.as_deref().map(classify_source);
    let primary = primary_verdict(tool, exe.as_deref(), source.as_deref());
    match primary {
        Verdict::UpToDate | Verdict::Available(_) => primary,
        Verdict::NoChannel => remote_latest::verdict(tool, current, refresh),
        // 第一通道失败:远端兜底能给出结论就用它,否则保留「检测失败」
        Verdict::Failed => match remote_latest::verdict(tool, current, refresh) {
            Verdict::NoChannel => Verdict::Failed,
            other => other,
        },
    }
}

fn primary_verdict(tool: &str, exe: Option<&Path>, source: Option<&str>) -> Verdict {
    match tool {
        // rustup 系:rustup check 同时报告 rustup 自身与全部工具链(rustc/cargo 随之更新)
        "rustup" | "rustc" | "cargo" => rustup_check(tool),
        // uv:包管理器安装的走包管理器检测,独立安装(安装脚本)的用自带 dry-run 预检
        "uv" if source == Some("winget") => winget_check("astral-sh.uv"),
        "uv" if source == Some("brew") => brew_check(&["outdated", "--verbose", "uv"]),
        "uv" => match exe {
            Some(exe) => uv_self_check(exe),
            None => Verdict::NoChannel,
        },
        // vp 的 `vp upgrade` 即升级,没有只读预检;brew 本体与 `brew outdated` 判的
        // 是两个东西(前者是 brew 自己,后者是已装 formulae)。两者都交给
        // `remote_latest`(vp 读 vite-plus 发行 tag,brew 读 brew 自己的 tag)。
        "vp" | "brew" => Verdict::NoChannel,
        _ => {
            if cfg!(windows) {
                winget_id(tool).map_or(Verdict::NoChannel, |id| winget_check(&id))
            } else if source == Some("brew") {
                match tool {
                    "nvm" | "fnm" | "git" | "gh" | "go" => {
                        brew_check(&["outdated", "--verbose", tool])
                    }
                    "dotnet" => brew_check(&["outdated", "--verbose", "--cask", "dotnet-sdk"]),
                    _ => Verdict::NoChannel,
                }
            } else {
                // 非包管理器来源(安装脚本 / pkg / CLT):交给远端元数据通道
                Verdict::NoChannel
            }
        }
    }
}

/// 第一通道的解析结果(`Unknown` 表示「查了但没有结论」)→ `Failed`
fn from_parse(parse: (ToolchainUpdateState, Option<String>)) -> Verdict {
    match parse {
        (ToolchainUpdateState::UpToDate, _) => Verdict::UpToDate,
        (ToolchainUpdateState::UpdateAvailable, latest) => Verdict::Available(latest),
        _ => Verdict::Failed,
    }
}

/// 「输出即结论」的通道统一收口:**不看退出码**。
///
/// 实测这几条命令在「有更新」时都会返回非 0(`rustup check` 有可用更新时退出码
/// 为 1、`brew outdated --verbose` 同),沿用旧的「必须成功才算」会把「有更新」
/// 批量判成「检测失败」。能判的只有两件事:命令跑起来了(`Option::Some`)、
/// 输出里有约定格式的行;空输出或无匹配行都不许当作结论。
fn verdict_from_output(
    output: &str,
    parse: impl Fn(&str) -> (ToolchainUpdateState, Option<String>),
) -> Verdict {
    if output.trim().is_empty() {
        return Verdict::Failed;
    }
    from_parse(parse(output))
}

/// winget 安装的 pwsh/git/gh/nvm/fnm/dotnet,winget id 与 toolchain_op 的更新命令保持一致
fn winget_id(tool: &str) -> Option<String> {
    let id = match tool {
        "pwsh" => "Microsoft.PowerShell".to_string(),
        "git" => "Git.Git".to_string(),
        "gh" => "GitHub.cli".to_string(),
        "nvm" => "CoreyButler.NVMforWindows".to_string(),
        "fnm" => "Schniz.fnm".to_string(),
        "go" => "GoLang.Go".to_string(),
        // dotnet 更新针对已装的最高大版本 SDK,与 dotnet::resolve 的 update 一致
        "dotnet" => format!("Microsoft.DotNet.SDK.{}", dotnet::highest_major()?),
        _ => return None,
    };
    Some(id)
}

/// winget list 的输出含「可用」列即代表可更新;表头随系统语言变化,改为按数据行解析
fn winget_check(winget_id: &str) -> Verdict {
    let args = [
        "list",
        "--id",
        winget_id,
        "-e",
        "--disable-interactivity",
        "--accept-source-agreements",
    ];
    let Some((_, output)) =
        run_with_timeout_in(Path::new("winget"), &args, REMOTE_CHECK_TIMEOUT)
    else {
        return Verdict::Failed;
    };
    verdict_from_output(&output, |output| parse_winget_list_row(output, winget_id))
}

/// winget list 数据行:<名称> <ID> <当前版本> [可用版本] [源];ID 之后第二个版本号即「可用」
pub(super) fn parse_winget_list_row(
    output: &str,
    winget_id: &str,
) -> (ToolchainUpdateState, Option<String>) {
    for line in output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(pos) = tokens.iter().position(|token| *token == winget_id) else {
            continue;
        };
        let versions: Vec<&str> = tokens[pos + 1..]
            .iter()
            .copied()
            .filter(|token| is_plain_version(token))
            .collect();
        return match versions.as_slice() {
            [] => (ToolchainUpdateState::Unknown, None),
            [_current] => (ToolchainUpdateState::UpToDate, None),
            [_, latest, ..] => (
                ToolchainUpdateState::UpdateAvailable,
                Some((*latest).to_string()),
            ),
        };
    }
    (ToolchainUpdateState::Unknown, None)
}

/// 纯数字+点的版本号(2.51.0 / 10.0.100);用于排除 winget 源列等杂项
fn is_plain_version(token: &str) -> bool {
    let token = token.strip_prefix('v').unwrap_or(token);
    token.contains('.')
        && token.starts_with(|c: char| c.is_ascii_digit())
        && token.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn rustup_check(tool: &str) -> Verdict {
    let Some(exe) = cli_hits_on_path("rustup").into_iter().next() else {
        return Verdict::NoChannel;
    };
    let Some((_, output)) = run_with_timeout_in(&exe, &["check"], REMOTE_CHECK_TIMEOUT) else {
        return Verdict::Failed;
    };
    verdict_from_output(&output, |output| parse_rustup_check(output, tool))
}

/// `rustup check` 输出:`<工具链|rustup> - up to date(:| :) x` 或 `... - update available: a -> b`;
/// 大小写与冒号间距随 rustup 版本不一(旧版首字母大写),统一小写匹配;
/// rustup 行看 rustup 自身,rustc/cargo 看工具链行(任一可更新即提示)
pub(super) fn parse_rustup_check(
    output: &str,
    tool: &str,
) -> (ToolchainUpdateState, Option<String>) {
    let mut up_to_date = false;
    for line in output.lines() {
        let Some((name, rest)) = line.split_once(" - ") else {
            continue;
        };
        if (tool == "rustup") != (name.trim() == "rustup") {
            continue;
        }
        let lower = rest.to_lowercase();
        if lower.contains("update available") {
            let latest = rest
                .split_once("->")
                .and_then(|(_, tail)| tail.split_whitespace().next())
                .map(str::to_string);
            return (ToolchainUpdateState::UpdateAvailable, latest);
        }
        if lower.contains("up to date") {
            up_to_date = true;
        }
    }
    if up_to_date {
        (ToolchainUpdateState::UpToDate, None)
    } else {
        (ToolchainUpdateState::Unknown, None)
    }
}

/// 独立安装的 uv:`uv self update --dry-run` 与真实更新命令同源(自带 receipt 校验、
/// UV_GITHUB_TOKEN 等处理),比直接调 GitHub API 更不易被限流
fn uv_self_check(exe: &Path) -> Verdict {
    let args = ["self", "update", "--dry-run"];
    let Some((_, output)) = run_with_timeout_in(exe, &args, REMOTE_CHECK_TIMEOUT) else {
        return Verdict::Failed;
    };
    verdict_from_output(&output, parse_uv_self_update_dry_run)
}

/// dry-run 输出:可更新 "Would update uv from a to b";
/// 已最新 "You're already on version vx of uv (the latest version)"
pub(super) fn parse_uv_self_update_dry_run(output: &str) -> (ToolchainUpdateState, Option<String>) {
    let lower = output.to_lowercase();
    if lower.contains("would update") {
        let latest = output.rsplit(" to ").next().and_then(extract_semver);
        return (ToolchainUpdateState::UpdateAvailable, latest);
    }
    if lower.contains("already on version") || lower.contains("the latest version") {
        return (ToolchainUpdateState::UpToDate, None);
    }
    (ToolchainUpdateState::Unknown, None)
}

/// brew 通道:`brew outdated --verbose <formula>` 有更新时打印
/// `<name> (<当前>) < <最新>`(rebuild 形态是 `!=`),恰好给了「当前 → 最新」两端。
///
/// **不能按退出码判定**:实测「有更新」时该命令退出码为 1(up-to-date 时为 0),
/// 沿用旧的「必须成功才算」会把「有更新」全判成失败。改为先看输出:
/// 输出空 + 成功 = 已最新,输出空 + 失败 = 检测失败。
///
/// 已知前提(质量工程师复验的建议 1,本轮不做交叉校验):这条通道读的是 brew
/// 自己的 catalog 元数据。`HOMEBREW_NO_AUTO_UPDATE=1` 或被节流的机器上,陈旧
/// 元数据可能给出假的「已最新」;要彻底消除得对 brew 来源的「已最新」再用发行
/// tag 交叉校验,属于后续项。
fn brew_check(args: &[&str]) -> Verdict {
    #[cfg(windows)]
    {
        let _ = args;
        Verdict::NoChannel
    }
    #[cfg(not(windows))]
    {
        let Some((ok, output)) =
            run_with_timeout_in(Path::new("brew"), args, REMOTE_CHECK_TIMEOUT)
        else {
            return Verdict::Failed;
        };
        parse_brew_outdated(&output, ok)
    }
}

/// `brew outdated --verbose` 输出解析(纯函数,单测可钉住三种路径)。
///
/// **门控必须与调用点一致**:本函数只被 `brew_check` 的 `#[cfg(not(windows))]`
/// 分支调用(Windows 上 `brew_check` 恒回 `NoChannel`),所以这里也必须是
/// `not(windows)` —— 否则 Windows 目标下它没有任何调用点,CI 的
/// `clippy --all-targets -- -D warnings` 会以 dead_code 拒绝编译(实测 head
/// 7b049146 的 CI 就是这样红的)。不要用 `#[allow(dead_code)]` 压掉:
/// 那会把「单平台死代码」这类门控不对称问题一起藏起来。
#[cfg(not(windows))]
pub(super) fn parse_brew_outdated(output: &str, ok: bool) -> Verdict {
    for line in output.lines() {
        let line = line.trim();
        // 数据行形如 `go (1.27.4) < 1.27.5` / `wailbrew (0.15.0) != 0.15.3`
        let Some((_, rest)) = line.split_once(' ') else {
            continue;
        };
        let rest = rest.trim();
        let Some((_, tail)) = rest.split_once(')') else {
            continue;
        };
        let tail = tail.trim();
        let Some(latest) = tail
            .strip_prefix('<')
            .or_else(|| tail.strip_prefix("!="))
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        // cask 的版本可能带逗号分隔的修订号(`1.2.3,1.2.3`),取前半段
        let latest = latest.split(',').next().unwrap_or(latest).trim();
        return Verdict::Available(Some(latest.to_string()));
    }
    if output.trim().is_empty() && ok {
        Verdict::UpToDate
    } else {
        // 有输出但没有可识别的更新行(多半是 brew 的 Error 行)
        Verdict::Failed
    }
}
