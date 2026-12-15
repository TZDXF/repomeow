//! 首页工作空间与主动访问统计。数据由 GUI 与 CLI 共用，纯展示偏好仍留在 WebView。

use std::collections::HashMap;

use rusqlite::{params, Connection};
use tauri::State;

use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{Visit, WorkbenchState, Workspace};

const LEGACY_IMPORT_KEY: &str = "workbench.legacy_local_storage_imported";

fn list_workspaces(conn: &Connection) -> AppResult<Vec<Workspace>> {
    let mut statement = conn.prepare(
        "SELECT w.id, w.name, m.project_id
         FROM workbench_workspaces w
         LEFT JOIN workbench_workspace_projects m ON m.workspace_id = w.id
         ORDER BY w.sort_order, w.rowid, m.project_id",
    )?;
    let mut rows = statement.query([])?;
    let mut workspaces: Vec<Workspace> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if workspaces.last().is_none_or(|workspace| workspace.id != id) {
            workspaces.push(Workspace {
                id,
                name: row.get(1)?,
                ids: Vec::new(),
            });
        }
        if let Some(project_id) = row.get::<_, Option<i64>>(2)? {
            workspaces
                .last_mut()
                .expect("workspace row creates an entry")
                .ids
                .push(project_id);
        }
    }
    Ok(workspaces)
}

fn list_visits(conn: &Connection) -> AppResult<HashMap<i64, Visit>> {
    let mut statement = conn
        .prepare("SELECT project_id, last_visited_at, visit_count FROM workbench_project_visits")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            Visit {
                at: row.get(1)?,
                count: row.get(2)?,
            },
        ))
    })?;
    Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
}

pub(crate) fn get_state(conn: &Connection) -> AppResult<WorkbenchState> {
    Ok(WorkbenchState {
        workspaces: list_workspaces(conn)?,
        visits: list_visits(conn)?,
    })
}

fn workspace_by_id(conn: &Connection, id: &str) -> AppResult<Workspace> {
    list_workspaces(conn)?
        .into_iter()
        .find(|workspace| workspace.id == id)
        .ok_or_else(|| AppError::coded(ErrorCode::WorkspaceNotFound, id))
}

pub(crate) fn save(
    conn: &Connection,
    id: Option<String>,
    name: &str,
    project_ids: &[i64],
) -> AppResult<Workspace> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::coded(ErrorCode::WorkspaceNameRequired, ""));
    }
    let id = id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(crate::agent::harness::uuid::uuid_v7);
    let tx = conn.unchecked_transaction()?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM workbench_workspaces WHERE id = ?1)",
        [&id],
        |row| row.get(0),
    )?;
    if exists {
        tx.execute(
            "UPDATE workbench_workspaces SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
    } else {
        tx.execute(
            "INSERT INTO workbench_workspaces(id, name, sort_order)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(sort_order) + 1, 0) FROM workbench_workspaces))",
            params![id, name],
        )?;
    }

    // 先加入目标组；project_id 主键会把选中项目从旧组移出，再精确裁剪目标组。
    for project_id in project_ids
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
    {
        tx.execute(
            "INSERT INTO workbench_workspace_projects(project_id, workspace_id)
             SELECT ?1, ?2 WHERE EXISTS(SELECT 1 FROM projects WHERE id = ?1)
             ON CONFLICT(project_id) DO UPDATE SET workspace_id = excluded.workspace_id",
            params![project_id, id],
        )?;
    }
    if project_ids.is_empty() {
        tx.execute(
            "DELETE FROM workbench_workspace_projects WHERE workspace_id = ?1",
            [&id],
        )?;
    } else {
        // 占位符仅由内部生成，不接受 SQL 片段。
        let placeholders = vec!["?"; project_ids.len()].join(",");
        let mut values = Vec::<&dyn rusqlite::ToSql>::with_capacity(project_ids.len() + 1);
        values.push(&id);
        for project_id in project_ids {
            values.push(project_id);
        }
        tx.execute(
            &format!(
                "DELETE FROM workbench_workspace_projects
                 WHERE workspace_id = ?1 AND project_id NOT IN ({placeholders})"
            ),
            values.as_slice(),
        )?;
    }
    tx.commit()?;
    workspace_by_id(conn, &id)
}

pub(crate) fn remove(conn: &Connection, id: &str) -> AppResult<()> {
    let affected = conn.execute("DELETE FROM workbench_workspaces WHERE id = ?1", [id])?;
    if affected == 0 {
        return Err(AppError::coded(ErrorCode::WorkspaceNotFound, id));
    }
    Ok(())
}

pub(crate) fn record_visit(conn: &Connection, project_id: i64) -> AppResult<Visit> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND archived_at IS NULL)",
        [project_id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(AppError::coded(ErrorCode::ProjectNotFound, ""));
    }
    let at = crate::time_util::now_ms();
    conn.execute(
        "INSERT INTO workbench_project_visits(project_id, last_visited_at, visit_count)
         VALUES (?1, ?2, 1)
         ON CONFLICT(project_id) DO UPDATE SET
             last_visited_at = excluded.last_visited_at,
             visit_count = workbench_project_visits.visit_count + 1",
        params![project_id, at],
    )?;
    conn.query_row(
        "SELECT last_visited_at, visit_count FROM workbench_project_visits WHERE project_id = ?1",
        [project_id],
        |row| {
            Ok(Visit {
                at: row.get(0)?,
                count: row.get(1)?,
            })
        },
    )
    .map_err(Into::into)
}

/// 旧 WebView 数据只在整个数据根内导入一次。设置标记与数据在同一事务中，
/// 多窗口同时启动也不会重复合并；已存在统计取较大值，避免 CLI 新数据被旧快照回退。
pub(crate) fn import_legacy(
    conn: &Connection,
    workspaces: &[Workspace],
    visits: &HashMap<i64, Visit>,
) -> AppResult<()> {
    if crate::db::get_setting(conn, LEGACY_IMPORT_KEY)?.is_some() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    for (index, workspace) in workspaces.iter().enumerate() {
        let id = workspace.id.trim();
        let name = workspace.name.trim();
        if id.is_empty() || name.is_empty() {
            continue;
        }
        tx.execute(
            "INSERT INTO workbench_workspaces(id, name, sort_order) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO NOTHING",
            params![id, name, index as i64],
        )?;
        for project_id in &workspace.ids {
            tx.execute(
                "INSERT INTO workbench_workspace_projects(project_id, workspace_id)
                 SELECT ?1, ?2 WHERE EXISTS(SELECT 1 FROM projects WHERE id = ?1)
                 ON CONFLICT(project_id) DO UPDATE SET workspace_id = excluded.workspace_id",
                params![project_id, id],
            )?;
        }
    }
    for (project_id, visit) in visits {
        if visit.count < 0 {
            continue;
        }
        tx.execute(
            "INSERT INTO workbench_project_visits(project_id, last_visited_at, visit_count)
             SELECT ?1, ?2, ?3 WHERE EXISTS(SELECT 1 FROM projects WHERE id = ?1)
             ON CONFLICT(project_id) DO UPDATE SET
                 last_visited_at = MAX(workbench_project_visits.last_visited_at, excluded.last_visited_at),
                 visit_count = MAX(workbench_project_visits.visit_count, excluded.visit_count)",
            params![project_id, visit.at, visit.count],
        )?;
    }
    crate::db::set_setting(&tx, LEGACY_IMPORT_KEY, "1")?;
    tx.commit()?;
    Ok(())
}

#[tauri::command]
pub fn get_workbench_state(db: State<'_, Db>) -> AppResult<WorkbenchState> {
    get_state(&db.0.lock().unwrap())
}

#[tauri::command]
pub fn save_workspace(
    db: State<'_, Db>,
    id: Option<String>,
    name: String,
    project_ids: Vec<i64>,
) -> AppResult<Workspace> {
    save(&db.0.lock().unwrap(), id, &name, &project_ids)
}

#[tauri::command]
pub fn delete_workspace(db: State<'_, Db>, id: String) -> AppResult<()> {
    remove(&db.0.lock().unwrap(), &id)
}

#[tauri::command]
pub fn record_project_visit(db: State<'_, Db>, project_id: i64) -> AppResult<Visit> {
    record_visit(&db.0.lock().unwrap(), project_id)
}

#[tauri::command]
pub fn import_legacy_workbench(
    db: State<'_, Db>,
    workspaces: Vec<Workspace>,
    visits: HashMap<i64, Visit>,
) -> AppResult<()> {
    import_legacy(&db.0.lock().unwrap(), &workspaces, &visits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        for id in 1..=3 {
            conn.execute(
                "INSERT INTO projects(path, name, description, created_at, updated_at) VALUES (?1, ?2, '', 1, 1)",
                params![format!("/tmp/{id}"), format!("p{id}")],
            )
            .unwrap();
        }
        conn
    }

    #[test]
    fn workspace_membership_is_unique_and_can_be_removed() {
        let conn = database();
        let a = save(&conn, None, " A ", &[1, 2]).unwrap();
        let b = save(&conn, None, "B", &[2, 3]).unwrap();
        assert_eq!(workspace_by_id(&conn, &a.id).unwrap().ids, [1]);
        assert_eq!(workspace_by_id(&conn, &b.id).unwrap().ids, [2, 3]);
        assert_eq!(
            save(&conn, Some(b.id.clone()), "B", &[]).unwrap().ids,
            Vec::<i64>::new()
        );
        remove(&conn, &a.id).unwrap();
        let state = get_state(&conn).unwrap();
        assert_eq!(state.workspaces.len(), 1);
        assert_eq!(state.workspaces[0].id, b.id);
    }

    #[test]
    fn visits_increment_and_legacy_import_is_idempotent() {
        let conn = database();
        let first = record_visit(&conn, 1).unwrap();
        let second = record_visit(&conn, 1).unwrap();
        assert_eq!((first.count, second.count), (1, 2));
        let legacy = HashMap::from([(1, Visit { at: 1, count: 9 })]);
        import_legacy(&conn, &[], &legacy).unwrap();
        import_legacy(&conn, &[], &legacy).unwrap();
        assert_eq!(get_state(&conn).unwrap().visits[&1].count, 9);
        record_visit(&conn, 1).unwrap();
        import_legacy(&conn, &[], &legacy).unwrap();
        assert_eq!(get_state(&conn).unwrap().visits[&1].count, 10);
    }

    #[test]
    fn deleting_project_cascades_membership_and_visits() {
        let conn = database();
        save(&conn, None, "A", &[1]).unwrap();
        record_visit(&conn, 1).unwrap();
        conn.execute("DELETE FROM projects WHERE id = 1", [])
            .unwrap();
        assert_eq!(
            get_state(&conn).unwrap().workspaces[0].ids,
            Vec::<i64>::new()
        );
        assert!(get_state(&conn).unwrap().visits.is_empty());
    }
}
