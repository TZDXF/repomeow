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
    input_with_root(&root, id, text, enter)
}

pub(super) fn input_with_root(
    root: &Path,
    id: u64,
    text: &str,
    enter: bool,
) -> Result<Value, ToolFailure> {
    let mut data = text.to_string();
    if enter {
        data.push('\r');
    }
    crate::service::input(root, id, &data)
        .map_err(|error| ToolFailure::from_app("写入服务输入失败", error))?;
    Ok(json!({
        "id": id,
        "written": data.len(),
        "bytesWritten": data.len(),
        "enter": enter
    }))
}

const MAX_PTY_DIMENSION: u16 = 1000;
const MAX_RENAME_CHARS: usize = 120;

pub(super) fn resize_impl(id: u64, cols: u16, rows: u16) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    resize_with_root(&root, id, cols, rows)
}

pub(super) fn resize_with_root(
    root: &Path,
    id: u64,
    cols: u16,
    rows: u16,
) -> Result<Value, ToolFailure> {
    if !(1..=MAX_PTY_DIMENSION).contains(&cols) || !(1..=MAX_PTY_DIMENSION).contains(&rows) {
        return Err(invalid("--cols 与 --rows 必须在 1..=1000 之间"));
    }
    let entry = crate::service::get(root, id)
        .map_err(|error| ToolFailure::from_app("读取会话状态失败", error))?;
    if !entry.pty || !crate::service::is_active(&entry) {
        let error = crate::error::AppError::coded(
            crate::error::ErrorCode::ServiceNotInteractive,
            if entry.pty {
                format!("会话 {id} 未在运行,无法调整终端尺寸")
            } else {
                format!("会话 {id} 不是 PTY 会话,无法调整终端尺寸")
            },
        );
        return Err(ToolFailure::from_app("调整终端尺寸失败", error));
    }
    crate::service::resize(root, id, cols, rows)
        .map_err(|error| ToolFailure::from_app("调整终端尺寸失败", error))?;
    Ok(json!({ "id": id, "cols": cols, "rows": rows, "resized": true }))
}

pub(super) fn rename_impl(id: u64, name: &str) -> Result<Value, ToolFailure> {
    let root = repomeow_data_root()?;
    rename_with_root(&root, id, name)
}

pub(super) fn rename_with_root(root: &Path, id: u64, name: &str) -> Result<Value, ToolFailure> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_RENAME_CHARS {
        return Err(invalid(format!(
            "--name 去除首尾空白后不能为空且不能超过 {MAX_RENAME_CHARS} 个字符"
        )));
    }
    let entry = crate::service::rename(root, id, trimmed)
        .map_err(|error| ToolFailure::from_app("重命名会话失败", error))?;
    Ok(json!({ "id": entry.id, "name": entry.label, "label": entry.label }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::ServiceStatus;

    #[test]
    fn resize_validates_bounds_and_session_state() {
        let root = std::env::temp_dir().join(format!(
            "repomeow-resize-test-{}",
            crate::time_util::now_ts_nanos()
        ));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();

        for (cols, rows) in [(0, 24), (24, 0), (1001, 24), (24, 1001)] {
            let err = resize_with_root(&root, 1, cols, rows).unwrap_err();
            assert_eq!(err.code, "invalid_arguments");
        }

        let missing = resize_with_root(&root, 404_404, 80, 24).unwrap_err();
        assert_eq!(missing.code, "service_not_found");

        let (exited_id, _, _) =
            crate::service::seed_test_session(&root, &project, "shell", ServiceStatus::Exited);
        let exited = resize_with_root(&root, exited_id, 80, 24).unwrap_err();
        assert_eq!(exited.code, "service_not_interactive");

        let (id, _, size_path) =
            crate::service::seed_test_session(&root, &project, "docker", ServiceStatus::Running);
        let out = resize_with_root(&root, id, 120, 40).unwrap();
        assert_eq!(out["resized"], json!(true));
        assert_eq!(out["cols"], json!(120));
        assert_eq!(out["rows"], json!(40));
        assert_eq!(std::fs::read_to_string(&size_path).unwrap(), "120 40");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rename_updates_label_and_validates_length() {
        let root = std::env::temp_dir().join(format!(
            "repomeow-rename-test-{}",
            crate::time_util::now_ts_nanos()
        ));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();

        let (id, _, _) =
            crate::service::seed_test_session(&root, &project, "shell", ServiceStatus::Stopped);
        for bad in ["", "   ", &"a".repeat(121)] {
            assert_eq!(
                rename_with_root(&root, id, bad).unwrap_err().code,
                "invalid_arguments"
            );
        }
        assert_eq!(
            rename_with_root(&root, 999_999, "ok").unwrap_err().code,
            "service_not_found"
        );

        let name = "新 标签".to_string();
        let out = rename_with_root(&root, id, &format!("  {name}  ")).unwrap();
        assert_eq!(out["id"], json!(id));
        assert_eq!(out["name"], json!(name));
        assert_eq!(crate::service::get(&root, id).unwrap().label, name);
        assert_eq!(crate::service::list(&root, None).unwrap()[0].label, name);

        let max_name = "x".repeat(120);
        assert!(rename_with_root(&root, id, &max_name).is_ok());

        let _ = std::fs::remove_dir_all(root);
    }
}
