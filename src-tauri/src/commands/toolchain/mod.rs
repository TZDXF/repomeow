//! 设置页「工具链」面板:常用开发 CLI 的检测与安装/更新/卸载/版本切换。

/// 平台枚举与 `cfg!` → 平台值的唯一转换点(`java::remote` 复用)
pub(crate) mod detect;
mod dotnet;
mod git;
mod go;
mod node;
mod operation;
mod process;
mod python;
mod remote;
/// 没有包管理器通道时的公开版本元数据(发行 tag / 官方 JSON)
mod remote_latest;
mod rust;
/// 只读系统信息(「关于」页)与运行期架构判定
mod sysinfo;
mod update_check;
mod version;
#[cfg(windows)]
mod windows_env;
/// Xcode / 命令行工具检测项(macOS 专属;纯逻辑部分在 Windows/Linux 也编译以便跑单测)
pub(super) mod xcode;

#[cfg(not(windows))]
use crate::commands::open::spawn_terminal;
#[cfg(windows)]
use crate::commands::open::spawn_terminal_with_env;
use crate::commands::open::ShellKind;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{SystemInfo, ToolchainRemoteVersion, ToolchainStatus, ToolchainUpdateInfo};

use detect::{detect_toolchains_blocking, TOOLS};
use operation::{resolve_op, unsupported};
pub(crate) use process::cli_hits_on_path;
#[cfg(target_os = "macos")]
pub(crate) use process::macos_child_path;
/// 启动阶段预热登录 Shell 的 PATH(避开 async 任务里的首次阻塞探测)
pub(crate) use process::warm_startup;
/// 子进程 PATH 注入的唯一入口(docker / git / 工具链三家共用,勿再各自拼候选目录)
pub(crate) use process::{apply_child_path, apply_child_path_tokio};
use process::{classify_source, display_path, user_home_path};
use remote::list_toolchain_versions_blocking;
/// 运行期进程架构与唯一取值点:JDK 在线安装按它选包(Rosetta 下仍是 x86_64),
/// 不是编译期 `target_arch`
pub(crate) use sysinfo::{process_arch, ProcessArch};

#[tauri::command]
pub async fn detect_toolchains() -> AppResult<Vec<ToolchainStatus>> {
    tokio::task::spawn_blocking(detect_toolchains_blocking)
        .await
        .map_err(|error| AppError::coded(ErrorCode::IoError, error.to_string()))
}

/// 供无 AppHandle 的 CLI 只读调用:本机工具链探测与在线更新检查(不执行任何安装/切换)。
pub(crate) fn cli_detect_toolchains_blocking() -> Vec<ToolchainStatus> {
    detect_toolchains_blocking()
}

pub(crate) fn cli_is_supported_tool(tool: &str) -> bool {
    TOOLS.iter().any(|spec| spec.id == tool)
}

pub(crate) fn cli_check_toolchain_update_blocking(
    tool: &str,
    current: Option<&str>,
    refresh: bool,
) -> ToolchainUpdateInfo {
    update_check::check_toolchain_update_blocking(tool, current, refresh)
}

/// 「关于」页的系统信息:macOS 版本 / 构建号、内核架构、是否跑在 Rosetta 下。
///
/// 非 macOS 上也注册(返回全空值):`tauri::generate_handler!` 不认 `#[cfg]`,
/// 前端据 `isMacOS()` 决定是否渲染这块。
#[tauri::command]
pub async fn get_system_info() -> SystemInfo {
    tokio::task::spawn_blocking(sysinfo::collect)
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn list_toolchain_versions(tool: String) -> AppResult<Vec<ToolchainRemoteVersion>> {
    tokio::task::spawn_blocking(move || list_toolchain_versions_blocking(&tool))
        .await
        .map_err(|error| AppError::coded(ErrorCode::IoError, error.to_string()))?
}

/// 「更新」按钮的自动检测:联网查询远端版本,判定 可更新/已最新/无通道/检测失败。
///
/// `current` 是页面上展示的本地版本:远端兜底通道用「远端 > 本地」判定,
/// 基准必须与界面显示同一个值,否则会出现「页面显示 22.11,结论却按 24 算」。
///
/// `refresh` 是用户显式触发的重查(点「重试」/「重新检测」):它绕过**失败**缓存
/// 让这次真的发出远端请求,成功结果仍按 30 分钟缓存复用。
#[tauri::command]
pub async fn check_toolchain_update(
    tool: String,
    current: Option<String>,
    refresh: Option<bool>,
) -> AppResult<ToolchainUpdateInfo> {
    let tool = tool.trim().to_string();
    if !TOOLS.iter().any(|spec| spec.id == tool) {
        return Err(unsupported(&tool, "check_update"));
    }
    let current = current
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let refresh = refresh.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        update_check::check_toolchain_update_blocking(&tool, current.as_deref(), refresh)
    })
    .await
    .map_err(|error| AppError::coded(ErrorCode::IoError, error.to_string()))
}
#[tauri::command]
pub fn toolchain_op(
    // 非 Windows 上要交给 `spawn_terminal`(它按 macOS 设置项选终端应用);
    // Windows 分支固定走 cmd 不需要它,故按平台禁用以免 unused variable。
    #[cfg_attr(windows, allow(unused_variables))] app: tauri::AppHandle,
    tool: String,
    op: String,
    version: Option<String>,
) -> AppResult<()> {
    let tool = tool.trim();
    let op = op.trim();
    if TOOLS.iter().any(|spec| spec.id == tool) {
        let source = cli_hits_on_path(tool)
            .into_iter()
            .next()
            .as_ref()
            .map(|path| classify_source(path));
        let command = resolve_op(tool, op, version.as_deref(), source.as_deref())?;
        let home = user_home_path()
            .map(|path| display_path(&path))
            .unwrap_or_else(|| ".".to_string());
        // 工具链命令文本是 cmd 专属语法(del /f、%USERPROFILE%、`&` 串联),
        // 在 PowerShell / bash 下会直接报错,固定走 cmd,不跟随终端设置
        #[cfg(windows)]
        return spawn_terminal_with_env(
            &home,
            &format!("Toolchain: {tool}"),
            Some(&command),
            ShellKind::Cmd,
            windows_env::apply,
        );
        #[cfg(not(windows))]
        return spawn_terminal(
            &app,
            &home,
            &format!("Toolchain: {tool}"),
            Some(&command),
            ShellKind::Cmd,
        );
    }
    Err(unsupported(tool, op))
}

#[cfg(test)]
mod tests;
