use std::path::Path;

use serde_json::{json, Value};

use super::util::{data_root_or_default, open_db, require_project_id, ToolFailure};
use crate::commands::workbench;

pub(super) fn list_workspaces_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let state = workbench::get_state(&conn)
        .map_err(|error| ToolFailure::from_app("查询工作空间失败", error))?;
    Ok(json!({ "workspaces": state.workspaces }))
}

pub(super) fn save_workspace_impl(
    id: Option<String>,
    name: &str,
    project_directories: &[String],
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let mut project_ids = Vec::with_capacity(project_directories.len());
    for directory in project_directories {
        let project_id = require_project_id(&conn, directory)?;
        if !project_ids.contains(&project_id) {
            project_ids.push(project_id);
        }
    }
    let workspace = workbench::save(&conn, id, name, &project_ids)
        .map_err(|error| ToolFailure::from_app("保存工作空间失败", error))?;
    Ok(json!(workspace))
}

pub(super) fn delete_workspace_impl(
    id: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    workbench::remove(&conn, id)
        .map_err(|error| ToolFailure::from_app("删除工作空间失败", error))?;
    Ok(json!({ "id": id, "deleted": true }))
}

pub(super) fn list_project_visits_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let state = workbench::get_state(&conn)
        .map_err(|error| ToolFailure::from_app("查询项目访问统计失败", error))?;
    Ok(json!({ "visits": state.visits }))
}
