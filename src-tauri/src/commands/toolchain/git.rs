use crate::error::AppResult;

use super::operation::{unsupported, winget};

pub(super) fn resolve(tool: &str, op: &str, source: Option<&str>) -> AppResult<String> {
    let package = match tool {
        "git" => "Git.Git",
        "gh" => "GitHub.cli",
        "glab" => "GLab.GLab",
        _ => return Err(unsupported(tool, op)),
    };
    match op {
        "install" => Ok(install_command(tool, package)),
        "login" if tool != "git" => Ok(format!("{tool} auth login")),
        "update" | "uninstall" => package_op(tool, op, source, package),
        _ => Err(unsupported(tool, op)),
    }
}

fn install_command(tool: &str, package: &str) -> String {
    if cfg!(windows) {
        winget("install", package)
    } else if cfg!(target_os = "macos") {
        format!("brew install {tool}")
    } else {
        format!("sudo apt-get install -y {tool}")
    }
}

fn package_op(tool: &str, op: &str, source: Option<&str>, winget_id: &str) -> AppResult<String> {
    let action = if op == "update" {
        "upgrade"
    } else {
        "uninstall"
    };
    if cfg!(windows) {
        Ok(winget(action, winget_id))
    } else if cfg!(target_os = "macos") && source == Some("brew") {
        Ok(format!("brew {action} {tool}"))
    } else {
        Err(unsupported(tool, op))
    }
}
