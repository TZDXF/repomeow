//! 项目服务的桌面端命令:终端面板读取/管理 CLI 与 harness 创建的服务。
//!
//! 服务运行时由独立隐藏 runner 持有(见 crate::service),桌面退出不影响它们;
//! 前端按需轮询列表/日志,不依赖后端内存状态。

use tauri::AppHandle;

use crate::error::{AppError, AppResult};
use crate::service::{ServiceEntry, ServiceLogs, ServicePtyOutput, LOG_READ_MAX_BYTES};

fn data_root(app: &AppHandle) -> AppResult<std::path::PathBuf> {
    crate::app_data_dir(app)
}

#[tauri::command]
pub fn list_service_sessions(
    app: AppHandle,
    project_id: Option<i64>,
) -> AppResult<Vec<ServiceEntry>> {
    crate::service::list(&data_root(&app)?, project_id)
}

#[tauri::command]
pub fn get_service_session(app: AppHandle, id: u64) -> AppResult<ServiceEntry> {
    crate::service::get(&data_root(&app)?, id)
}

#[tauri::command]
pub fn get_service_session_logs(
    app: AppHandle,
    id: u64,
    tail: Option<usize>,
    offset: Option<u64>,
) -> AppResult<ServiceLogs> {
    crate::service::logs(
        &data_root(&app)?,
        id,
        if offset.is_some() {
            None
        } else {
            tail.or(Some(400))
        },
        offset,
        LOG_READ_MAX_BYTES,
    )
}

#[tauri::command(async)]
pub fn get_service_pty_output(
    app: AppHandle,
    id: u64,
    offset: Option<u64>,
    max_bytes: Option<usize>,
) -> AppResult<ServicePtyOutput> {
    crate::service::pty_output(
        &data_root(&app)?,
        id,
        offset,
        max_bytes.unwrap_or(LOG_READ_MAX_BYTES),
    )
}

#[tauri::command]
pub fn write_service_input(app: AppHandle, id: u64, data: String) -> AppResult<()> {
    crate::service::input(&data_root(&app)?, id, &data)
}

#[tauri::command]
pub fn resize_service_session(app: AppHandle, id: u64, cols: u16, rows: u16) -> AppResult<()> {
    crate::service::resize(&data_root(&app)?, id, cols, rows)
}

#[tauri::command]
pub async fn restart_service_session(app: AppHandle, id: u64) -> AppResult<ServiceEntry> {
    let root = data_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || crate::service::restart(&root, id, "gui"))
        .await
        .map_err(|error| {
            AppError::coded(
                crate::error::ErrorCode::ServiceSpawnFailed,
                format!("重启服务任务失败: {error}"),
            )
        })?
}

#[tauri::command]
pub async fn stop_service_session(app: AppHandle, id: u64) -> AppResult<ServiceEntry> {
    let root = data_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || crate::service::stop(&root, id))
        .await
        .map_err(|error| {
            AppError::coded(
                crate::error::ErrorCode::ServiceSpawnFailed,
                format!("停止服务任务失败: {error}"),
            )
        })?
}

#[tauri::command]
pub async fn remove_service_session(app: AppHandle, id: u64) -> AppResult<()> {
    let root = data_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || crate::service::remove(&root, id))
        .await
        .map_err(|error| {
            AppError::coded(
                crate::error::ErrorCode::ServiceSpawnFailed,
                format!("删除服务任务失败: {error}"),
            )
        })?
}
