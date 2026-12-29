//! 开发工具链只读探测与在线更新检查 CLI(绝不执行安装/升级/版本切换)。

use std::time::Duration;

use clap::Subcommand;
use serde_json::{json, Value};

use crate::commands::toolchain::{
    cli_check_toolchain_update_blocking, cli_detect_toolchains_blocking, cli_is_supported_tool,
};
use crate::models::{ToolchainUpdateInfo, ToolchainUpdateState};

use super::util::ToolFailure;

const SINGLE_CHECK_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, Subcommand)]
pub(super) enum ToolchainCommands {
    /// 只读探测本机工具链(版本/路径/来源);默认本地快速探测不联网,可选 --check-update
    List {
        /// 额外对本地已安装的工具做在线更新检查(只读查询,可能耗时数秒,失败写入 error 字段)
        #[arg(long)]
        check_update: bool,
    },
    /// 只读检查远端版本更新(不执行安装);不指定 --tool 时检查本机已安装的工具
    CheckUpdate {
        /// 工具 id(如 node / rustc / cargo / go / git / uv / rustup / brew 等)
        #[arg(long)]
        tool: Option<String>,
        /// 当前本地版本(用于对比远端版本;缺省取本地探测版本)
        #[arg(long)]
        current: Option<String>,
        /// 忽略后端缓存的失败结果强制重查(成功结果仍走后端缓存)
        #[arg(long)]
        refresh: bool,
    },
}

pub(super) async fn execute(command: ToolchainCommands) -> Result<Value, ToolFailure> {
    match command {
        ToolchainCommands::List { check_update } => {
            let statuses = tokio::task::spawn_blocking(cli_detect_toolchains_blocking)
                .await
                .map_err(|error| {
                    ToolFailure::new("task_failed", "探测本机工具链任务失败")
                        .with_detail(error.to_string())
                })?;
            let updates = if check_update {
                let targets: Vec<(String, Option<String>)> = statuses
                    .iter()
                    .filter(|status| status.found)
                    .map(|status| (status.id.clone(), status.version.clone()))
                    .collect();
                Value::Array(collect_updates(targets, false).await)
            } else {
                Value::Null
            };
            let mut out = json!({
                "tools": statuses,
                "checkedUpdate": check_update,
            });
            if check_update {
                out["updates"] = updates;
            }
            Ok(out)
        }
        ToolchainCommands::CheckUpdate {
            tool,
            current,
            refresh,
        } => {
            if let Some(id) = &tool {
                if !cli_is_supported_tool(id) {
                    return Err(ToolFailure::new(
                        "invalid_arguments",
                        format!("未知工具链 id: {id}(用 toolchain list 查看支持的 id)"),
                    ));
                }
            }
            let targets = if let Some(id) = tool {
                vec![(id, current)]
            } else {
                let statuses = tokio::task::spawn_blocking(cli_detect_toolchains_blocking)
                    .await
                    .map_err(|error| {
                        ToolFailure::new("task_failed", "探测本机工具链任务失败")
                            .with_detail(error.to_string())
                    })?;
                statuses
                    .into_iter()
                    .filter(|status| status.found)
                    .map(|status| (status.id, current.clone().or(status.version)))
                    .collect()
            };
            Ok(Value::Array(collect_updates(targets, refresh).await))
        }
    }
}

async fn collect_updates(targets: Vec<(String, Option<String>)>, refresh: bool) -> Vec<Value> {
    let mut results = Vec::with_capacity(targets.len());
    for (tool, current) in targets {
        let task_tool = tool.clone();
        let task_current = current.clone();
        let handle = tokio::task::spawn_blocking(move || {
            cli_check_toolchain_update_blocking(&task_tool, task_current.as_deref(), refresh)
        });
        match tokio::time::timeout(SINGLE_CHECK_TIMEOUT, handle).await {
            Ok(Ok(info)) => results.push(update_item(info, current)),
            Ok(Err(error)) => results.push(json!({
                "tool": tool,
                "current": current,
                "latest": null,
                "state": "check_failed",
                "updateAvailable": false,
                "error": format!("更新检查任务失败: {error}"),
            })),
            Err(_) => results.push(json!({
                "tool": tool,
                "current": current,
                "latest": null,
                "state": "check_failed",
                "updateAvailable": false,
                "error": format!("更新检查超过 {} 秒超时", SINGLE_CHECK_TIMEOUT.as_secs()),
            })),
        }
    }
    results
}

fn update_item(info: ToolchainUpdateInfo, current: Option<String>) -> Value {
    let update_available = info.state == ToolchainUpdateState::UpdateAvailable;
    let mut item = json!({
        "tool": info.tool,
        "current": current,
        "latest": info.latest,
        "state": info.state,
        "updateAvailable": update_available,
    });
    if info.state == ToolchainUpdateState::CheckFailed {
        item["error"] = json!("远端版本查询失败(网络/超时/输出不可解析),可稍后重试");
    }
    item
}
