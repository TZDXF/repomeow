use tauri::{AppHandle, Emitter, Manager, State};

use super::move_dir::{move_dir, relocate};
use super::repository::{
    add, archive, archived_snapshot, get, get_by_path, list_snapshot, remove, set_auto_pull,
    set_favorite, set_notify_git_update, set_notify_wiki_update, set_wiki_auto_update, unarchive,
    update,
};
use crate::db::Db;
use crate::error::AppResult;
use crate::models::Project;

#[tauri::command]
pub fn add_project(
    db: State<'_, Db>,
    path: String,
    name: String,
    description: Option<String>,
) -> AppResult<Project> {
    let conn = db.0.lock().unwrap();
    add(&conn, &path, &name, description.as_deref().unwrap_or(""))
}

#[tauri::command]
pub fn list_projects(
    db: State<'_, Db>,
    query: Option<String>,
    tag_ids: Option<Vec<i64>>,
) -> AppResult<Vec<Project>> {
    let snapshot = {
        #[cfg(feature = "desktop-bench")]
        let _timer = crate::desktop_bench::Timer::start("listLock");
        let conn = db.0.lock().unwrap();
        #[cfg(feature = "desktop-bench")]
        drop(_timer);
        #[cfg(feature = "desktop-bench")]
        let _timer = crate::desktop_bench::Timer::start("listQuery");
        list_snapshot(&conn, query, tag_ids)?
    };
    #[cfg(feature = "desktop-bench")]
    let _timer = crate::desktop_bench::Timer::start("listResolve");
    Ok(snapshot.resolve())
}

#[tauri::command]
pub fn get_project(db: State<'_, Db>, id: i64) -> AppResult<Project> {
    let conn = db.0.lock().unwrap();
    get(&conn, id)
}

#[tauri::command]
pub fn get_project_by_path(db: State<'_, Db>, path: String) -> AppResult<Option<Project>> {
    let conn = db.0.lock().unwrap();
    get_by_path(&conn, &path)
}

#[tauri::command]
pub fn update_project(
    db: State<'_, Db>,
    id: i64,
    name: String,
    description: String,
) -> AppResult<Project> {
    let conn = db.0.lock().unwrap();
    update(&conn, id, &name, &description)
}

#[tauri::command]
pub async fn update_project_path(app: AppHandle, id: i64, path: String) -> AppResult<Project> {
    tauri::async_runtime::spawn_blocking(move || {
        relocate(&app.state::<Db>(), &crate::app_data_dir(&app)?, id, &path)
    })
    .await
    .map_err(std::io::Error::other)?
}

#[tauri::command]
pub async fn move_project_dir(
    app: AppHandle,
    id: i64,
    target_parent: String,
    dir_name: String,
) -> AppResult<Project> {
    tauri::async_runtime::spawn_blocking(move || {
        move_dir(
            &app.state::<Db>(),
            &crate::app_data_dir(&app)?,
            id,
            &target_parent,
            &dir_name,
        )
    })
    .await
    .map_err(std::io::Error::other)?
}

#[tauri::command]
pub fn archive_project(db: State<'_, Db>, id: i64) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    archive(&conn, id)
}

#[tauri::command]
pub fn list_archived_projects(db: State<'_, Db>) -> AppResult<Vec<Project>> {
    let snapshot = archived_snapshot(&db.0.lock().unwrap())?;
    Ok(snapshot.resolve())
}

#[tauri::command]
pub fn unarchive_project(db: State<'_, Db>, id: i64) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    unarchive(&conn, id)
}

#[tauri::command]
pub fn set_project_favorite(
    app: AppHandle,
    db: State<'_, Db>,
    id: i64,
    favorite: bool,
) -> AppResult<()> {
    {
        let conn = db.0.lock().unwrap();
        set_favorite(&conn, id, favorite)?;
    }
    // 托盘弹窗与主窗口是独立 Pinia 实例,广播收藏变更让另一窗口同步刷新
    let _ = app.emit(
        "projects://favorite-changed",
        serde_json::json!({ "id": id, "favorite": favorite }),
    );
    Ok(())
}

#[tauri::command]
pub fn set_project_auto_pull(db: State<'_, Db>, id: i64, enabled: bool) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    set_auto_pull(&conn, id, enabled)
}

#[tauri::command]
pub fn set_project_wiki_auto_update(db: State<'_, Db>, id: i64, enabled: bool) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    set_wiki_auto_update(&conn, id, enabled)
}

/// 项目级「代码更新通知」开关(与 auto_pull 相互独立)
#[tauri::command]
pub fn set_project_notify_git_update(db: State<'_, Db>, id: i64, enabled: bool) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    set_notify_git_update(&conn, id, enabled)
}

/// 项目级「Wiki 更新通知」开关(与 wiki_auto_update 相互独立)
#[tauri::command]
pub fn set_project_notify_wiki_update(
    db: State<'_, Db>,
    id: i64,
    enabled: bool,
) -> AppResult<()> {
    let conn = db.0.lock().unwrap();
    set_notify_wiki_update(&conn, id, enabled)
}

#[tauri::command]
pub fn delete_project(app: AppHandle, db: State<'_, Db>, id: i64) -> AppResult<()> {
    let data_root = crate::app_data_dir(&app).ok();
    {
        let conn = db.0.lock().unwrap();
        let project = get(&conn, id)?;
        remove(&conn, id)?;
        crate::commands::git::invalidate_status(&project.path);
        crate::commands::walk::invalidate(std::path::Path::new(&project.path));
    }
    // 删除项目后清理其长驻服务,避免 runner/命令变成无主进程;日志保留。
    if let Some(root) = data_root {
        let _ = crate::service::remove_for_project(&root, id);
    }
    Ok(())
}
