use clap::Subcommand;
use serde_json::{json, Value};

use super::util::{repomeow_data_root, ToolFailure};
use crate::commands::cli::{install_builtin_skills_local, user_path};

#[derive(Debug, Subcommand)]
pub(super) enum CliToolCommands {
    /// 把编译进二进制的内置 skill(默认全部,当前为 repomeow)幂等导入资源库并写本地 git 快照;写域 resource
    InstallSkill {
        /// 仅导入指定内置技能名(当前支持 repomeow);不传则导入全部内置技能
        #[arg(long)]
        name: Option<String>,
    },
    /// 只读输出 PATH 状态:对齐 GUI cli_get_path_status 的 supported/directory/added,另附 inPath、platform 与 manualHint
    PathStatus,
    /// 设置用户 PATH:Windows 写用户注册表并广播;macOS/Linux 与 GUI 一致不改 shell rc(supported=false),返回 manualHint 供手动配置
    SetPath {
        /// true 添加当前 repomeow-cli 所在目录,false 移除;Windows 下去重且不影响其他 PATH 条目
        #[arg(
            long,
            action = clap::ArgAction::Set,
            value_parser = clap::value_parser!(bool)
        )]
        enabled: bool,
    },
}

pub(super) fn run(command: CliToolCommands) -> Result<Value, ToolFailure> {
    match command {
        CliToolCommands::InstallSkill { name } => {
            let root = repomeow_data_root()?;
            let result = install_builtin_skills_local(&root, name.as_deref()).map_err(|e| {
                ToolFailure::new(e.code(), "导入内置技能失败").with_detail(e.message())
            })?;
            Ok(json!(result))
        }
        CliToolCommands::PathStatus => path_json(None),
        CliToolCommands::SetPath { enabled } => path_json(Some(enabled)),
    }
}

fn path_json(enabled: Option<bool>) -> Result<Value, ToolFailure> {
    let status =
        user_path(enabled).map_err(|e| ToolFailure::from_app("获取或更新用户 PATH 失败", e))?;
    let mut value = serde_json::to_value(&status).map_err(|e| {
        ToolFailure::new("io_error", "序列化 PATH 状态失败").with_detail(e.to_string())
    })?;
    let directory = value["directory"].as_str().unwrap_or_default().to_string();
    let target = crate::path_util::clean_str(&directory);
    let in_path = std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|p| {
            let text = p.to_string_lossy();
            let clean = crate::path_util::clean_str(&text);
            if cfg!(windows) {
                clean.eq_ignore_ascii_case(&target)
            } else {
                clean == target
            }
        })
    });
    let supported = value["supported"].as_bool().unwrap_or(false);
    let manual_hint = if supported {
        if enabled.is_some() {
            "Windows 用户 PATH 已按需在注册表更新并广播;当前已打开的终端不会自动继承,请重启终端后使用 repomeow-cli。"
        } else {
            "Windows 支持通过 set-path 写入用户注册表 PATH;inPath 反映当前进程环境变量是否已包含 directory。"
        }
    } else {
        "macOS/Linux 与 GUI 一致不自动修改 ~/.zshrc 等 shell 配置;请手动把 directory 追加到 shell 配置的 PATH 导出并重启终端(Windows 可用 set-path 自动写注册表)。"
    };
    if let Some(obj) = value.as_object_mut() {
        obj.insert("inPath".into(), json!(in_path));
        obj.insert("platform".into(), json!(std::env::consts::OS));
        obj.insert("manualHint".into(), json!(manual_hint));
    }
    Ok(value)
}
