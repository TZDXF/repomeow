use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::ToolchainCaps;

use super::{dotnet, git, go, node, python, rust};

pub(super) fn manageable(source: Option<&str>) -> bool {
    if cfg!(windows) {
        true
    } else if cfg!(target_os = "macos") {
        source == Some("brew")
    } else {
        false
    }
}

pub(super) fn caps_for(
    id: &str,
    found: bool,
    source: Option<&str>,
    rustup_found: bool,
) -> ToolchainCaps {
    match id {
        "pwsh" => ToolchainCaps {
            can_install: cfg!(windows) && !found,
            can_update: cfg!(windows) && found,
            can_uninstall: cfg!(windows) && found,
            can_switch: false,
            can_list_remote: false,
        },
        // Xcode / 命令行工具:不由应用安装或卸载(那是 `xcode-select --install`
        // 与 App Store 的事),只展示状态与指引
        "xcode" => ToolchainCaps {
            can_install: false,
            can_update: false,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
        // Homebrew 自身:只给「更新」入口(`brew update` 在终端里跑),
        // 装/卸不走这里 —— 装 brew 是官方安装脚本的事,卸 brew 会连带卸掉用户
        // 用它装的全部工具,不该由本应用触发。
        // `can_update` 只在已检出时开:`brew update` 需要真实可执行文件。
        // 刻意不给 `check_toolchain_update` 加 brew 自己的通道 ——
        // `brew outdated` 判的是「已装的 formulae 有没有新版本」,不是 brew 自身,
        // 两者混在一起会让「已是最新」的语义失真。所以这里恒走 `unknown`,
        // 前端保留下手动「更新」按钮(点击即执行),不伪造远端结论。
        "brew" => ToolchainCaps {
            can_install: false,
            can_update: found,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
        "rustup" | "vp" => ToolchainCaps {
            can_install: !found,
            can_update: found,
            can_uninstall: found,
            can_switch: id == "vp" && found,
            can_list_remote: id == "vp" && found,
        },
        "rustc" | "cargo" => ToolchainCaps {
            can_install: !found && !rustup_found,
            can_update: found && rustup_found,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
        "uv" => ToolchainCaps {
            can_install: !found,
            can_update: found,
            can_uninstall: found,
            can_switch: found,
            can_list_remote: found,
        },
        // node 本身只做识别(装/更新交给 nvm / fnm / vp 的版本管理),
        // 与 node::resolve 未提供 node 分支保持一致,不开任何操作
        "node" => ToolchainCaps {
            can_install: false,
            can_update: false,
            can_uninstall: false,
            can_switch: false,
            can_list_remote: false,
        },
        "nvm" | "fnm" => {
            let manageable = found && manageable(source);
            ToolchainCaps {
                can_install: !found,
                can_update: manageable,
                can_uninstall: manageable,
                can_switch: found,
                can_list_remote: id == "fnm" && found,
            }
        }
        _ => {
            let manageable = found && manageable(source);
            ToolchainCaps {
                can_install: !found,
                can_update: manageable,
                can_uninstall: manageable,
                can_switch: false,
                can_list_remote: false,
            }
        }
    }
}

pub(super) fn winget(action: &str, id: &str) -> String {
    format!("winget {action} --id {id} -e")
}

pub(super) fn unsupported(tool: &str, op: &str) -> AppError {
    AppError::coded(ErrorCode::ToolchainOpUnsupported, format!("{tool} {op}"))
}

pub(super) fn sanitize_version(version: &str) -> AppResult<&str> {
    let valid = !version.is_empty()
        && version.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '/')
        });
    if valid {
        Ok(version)
    } else {
        Err(AppError::coded(
            ErrorCode::ToolchainVersionInvalid,
            version.to_string(),
        ))
    }
}

pub(super) fn resolve_op(
    tool: &str,
    op: &str,
    version: Option<&str>,
    source: Option<&str>,
) -> AppResult<String> {
    let version = match version.map(str::trim).filter(|version| !version.is_empty()) {
        Some(version) => Some(sanitize_version(version)?),
        None => None,
    };
    match tool {
        "pwsh" if cfg!(windows) => match op {
            "install" => Ok(winget("install", "Microsoft.PowerShell")),
            "update" => Ok(winget("upgrade", "Microsoft.PowerShell")),
            "uninstall" => Ok(winget("uninstall", "Microsoft.PowerShell")),
            _ => Err(unsupported(tool, op)),
        },
        "rustup" | "rustc" | "cargo" => rust::resolve(tool, op),
        "uv" => python::resolve(op, version, source),
        "nvm" | "fnm" | "vp" => node::resolve(tool, op, version, source),
        "dotnet" => dotnet::resolve(op, version, source),
        "go" => go::resolve(tool, op, source),
        "git" | "gh" => git::resolve(tool, op, source),
        // xcode 的三种状态都在检测结果里:hint 指示是给指引还是不用管,
        // 不由应用发起安装(那是 `xcode-select --install` / App Store 的事)
        "xcode" => Err(unsupported(tool, op)),
        // brew 自身只有「更新」:`brew update` 拉取 formulae 索引并升级 brew
        // 本体,正是用户在终端里会自己敲的那条。装/卸/版本切换都不提供。
        "brew" if op == "update" => Ok("brew update".to_string()),
        "brew" => Err(unsupported(tool, op)),
        _ => Err(unsupported(tool, op)),
    }
}
