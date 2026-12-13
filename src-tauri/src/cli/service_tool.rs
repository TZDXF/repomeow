//! CLI `service` 分组:跨会话共享的长驻命令(无头运行,不依赖桌面窗口)。
//!
//! 与 `terminal` 分组的区别:
//! - service 由独立隐藏 runner 执行,CLI 退出后继续运行;
//! - 同项目同 name 只起一份,多个 agent 会话/CLI 调用共享;
//! - id / 命令历史落盘，重启后 id 不变，输出重新计数。

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::commands::script;
use crate::path_util::clean_str;
use crate::service::ServiceSpec;

use super::util::{open_db, repomeow_data_root, ToolFailure};

fn resolve_project(
    conn: &Connection,
    directory: &str,
) -> Result<(i64, String, String), ToolFailure> {
    let path = clean_str(directory);
    conn.query_row(
        "SELECT id, name, path FROM projects WHERE path = ?1 AND archived_at IS NULL",
        params![path],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(|error| {
        ToolFailure::new("db_query_failed", "查询项目失败").with_detail(error.to_string())
    })?
    .ok_or_else(|| {
        ToolFailure::new("project_not_found", "该项目未在 RepoMeow 登记或已归档").with_detail(path)
    })
}

fn invalid(message: impl Into<String>) -> ToolFailure {
    ToolFailure::new("invalid_arguments", message)
}

/// 把 npm script 解析成实际命令(跟随 package_manager:pnpm/yarn/bun/npm)。
fn npm_script_command(
    project_path: &str,
    script_name: &str,
    package: Option<&str>,
) -> Result<(String, String), ToolFailure> {
    let package = package.unwrap_or(".");
    let groups = script::package_scripts(project_path)
        .map_err(|error| ToolFailure::from_app("读取 package.json 脚本失败", error))?;
    let group = groups
        .into_iter()
        .find(|group| group.dir == package)
        .ok_or_else(|| invalid(format!("未找到 package.json 目录: {package}")))?;
    let found = group
        .scripts
        .iter()
        .find(|item| item.name == script_name)
        .ok_or_else(|| invalid(format!("未找到 npm script: {package}:{script_name}")))?;
    Ok((
        script_name.to_string(),
        format!("{} run {}", group.package_manager, found.name),
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn up_impl(
    project_directory: &str,
    name: Option<String>,
    npm: Option<String>,
    package: Option<String>,
    custom: Option<i64>,
    command: Option<String>,
    cwd: Option<String>,
    label: Option<String>,
    shell: Option<String>,
    replace: bool,
) -> Result<Value, ToolFailure> {
    let sources = [npm.is_some(), custom.is_some(), command.is_some()]
        .into_iter()
        .filter(|value| *value)
        .count();
    if sources != 1 {
        return Err(invalid("必须且只能指定 --npm / --custom / --command 之一"));
    }
    let root = repomeow_data_root()?;
    let db = open_db(&root)?;
    let conn = db.0.lock().unwrap();
    let (project_id, project_name, project_path) = resolve_project(&conn, project_directory)?;
    let kind = if npm.is_some() {
        "npm"
    } else if custom.is_some() {
        "custom"
    } else {
        ""
    };

    let (default_name, resolved_command) = if let Some(script_name) = npm {
        let (name, command) = npm_script_command(&project_path, &script_name, package.as_deref())?;
        (name, command)
    } else if let Some(id) = custom {
        let found = script::list_commands(&conn, project_id)
            .map_err(|error| ToolFailure::from_app("读取自定义命令失败", error))?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| invalid(format!("未找到自定义命令: {id}")))?;
        (found.name, found.command)
    } else {
        (
            String::new(),
            command.unwrap_or_default().trim().to_string(),
        )
    };
    drop(conn);
    drop(db);
    let cwd = match cwd
        .or(if kind == "npm" { package } else { None })
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        None => String::new(),
        Some(value) if Path::new(&value).is_absolute() => value,
        Some(value) => Path::new(&project_path)
            .join(value)
            .to_string_lossy()
            .into_owned(),
    };
    let name = name
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| crate::service::command_name(&project_path, &cwd, &default_name));
    if name.is_empty() {
        return Err(invalid(
            "--command 需要同时指定 --name(用于跨会话共享与稳定 id)",
        ));
    }
    let spec = ServiceSpec {
        kind: kind.into(),
        java_home: None,
        project_id,
        project_path,
        project_name,
        name,
        command: resolved_command,
        cwd,
        label: label.unwrap_or_default(),
        shell,
        source: "cli".into(),
        replace,
    };
    let outcome = crate::service::ensure(&root, spec)
        .map_err(|error| ToolFailure::from_app("启动项目服务失败", error))?;
    serde_json::to_value(outcome).map_err(|error| {
        ToolFailure::new("serialize_failed", "序列化服务结果失败").with_detail(error.to_string())
    })
}

pub(super) fn list_impl(project_directory: Option<&str>) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let project_id = match project_directory {
        None => None,
        Some(directory) => {
            let db = open_db(&root)?;
            let conn = db.0.lock().unwrap();
            let (id, _, _) = resolve_project(&conn, directory)?;
            Some(id)
        }
    };
    let sessions = crate::service::list(&root, project_id)
        .map_err(|error| ToolFailure::from_app("读取服务列表失败", error))?;
    Ok(json!({ "sessions": sessions }))
}

pub(super) fn status_impl(id: u64) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let session = crate::service::get(&root, id)
        .map_err(|error| ToolFailure::from_app("读取服务状态失败", error))?;
    Ok(json!(session))
}

pub(super) fn logs_impl(
    id: u64,
    tail: Option<usize>,
    offset: Option<u64>,
    max_bytes: Option<usize>,
) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let logs = crate::service::logs(
        &root,
        id,
        tail,
        offset,
        max_bytes.unwrap_or(crate::service::LOG_READ_MAX_BYTES),
    )
    .map_err(|error| ToolFailure::from_app("读取服务日志失败", error))?;
    Ok(json!(logs))
}

pub(super) fn input_impl(id: u64, text: &str, enter: bool) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let mut data = text.to_string();
    if enter {
        data.push('\r');
    }
    crate::service::input(&root, id, &data)
        .map_err(|error| ToolFailure::from_app("写入服务输入失败", error))?;
    Ok(json!({
        "id": id,
        "written": data.len(),
        "enter": enter
    }))
}

pub(super) fn restart_impl(id: u64) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let session = crate::service::restart(&root, id, "cli")
        .map_err(|error| ToolFailure::from_app("重启项目服务失败", error))?;
    Ok(json!(session))
}

pub(super) fn stop_impl(id: u64) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let session = crate::service::stop(&root, id)
        .map_err(|error| ToolFailure::from_app("停止项目服务失败", error))?;
    Ok(json!(session))
}

pub(super) fn history_impl(id: u64, limit: Option<usize>) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    let mut history = crate::service::history(&root, id)
        .map_err(|error| ToolFailure::from_app("读取服务命令历史失败", error))?;
    if let Some(limit) = limit {
        let keep = limit.clamp(1, 50);
        if history.len() > keep {
            history = history.split_off(history.len() - keep);
        }
    }
    Ok(json!({ "id": id, "history": history }))
}

pub(super) fn remove_impl(id: u64) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    crate::service::remove(&root, id)
        .map_err(|error| ToolFailure::from_app("删除服务条目失败", error))?;
    Ok(json!({ "id": id, "removed": true }))
}
