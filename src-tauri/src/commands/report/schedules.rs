use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tokio::sync::Notify;

use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::GitAuthor;
use crate::workday;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSchedule {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_report_type")]
    pub report_type: String,
    #[serde(default)]
    pub project_ids: Vec<i64>,
    #[serde(default)]
    pub tag_ids: Vec<i64>,
    /// 按工作空间动态包含:"ungrouped" 表示未分组项目;执行时与 project_ids/tag_ids 取并集
    #[serde(default)]
    pub workspace_ids: Vec<String>,
    #[serde(default = "default_author_mode")]
    pub author_mode: String,
    /// 「指定作者」模式的作者集合(author_mode = custom 时生效)
    #[serde(default)]
    pub authors: Vec<GitAuthor>,
    /// 按作者分别生成:N 位作者 → N 份报告 / N 条历史 / N 次通知
    #[serde(default)]
    pub split_by_author: bool,
    #[serde(default)]
    pub time_of_day: String,
    #[serde(default)]
    pub weekdays_only: bool,
    #[serde(default)]
    pub chinese_workday_only: bool,
    #[serde(default = "default_previous_day")]
    pub previous_day: bool,
    #[serde(default = "default_weekly_workweek")]
    pub weekly_workweek: bool,
    #[serde(default = "default_weekly_start")]
    pub weekly_start_weekday: u32,
    #[serde(default = "default_weekly_end")]
    pub weekly_end_weekday: u32,
    #[serde(default)]
    pub last_run_at: Option<i64>,
}

fn default_enabled() -> bool {
    true
}

fn default_author_mode() -> String {
    "me".into()
}

fn default_report_type() -> String {
    "daily".into()
}

fn default_previous_day() -> bool {
    true
}

fn default_weekly_workweek() -> bool {
    true
}

fn default_weekly_start() -> u32 {
    1
}

fn default_weekly_end() -> u32 {
    5
}

const SCHEDULE_COLS: &str = "id, name, enabled, report_type, project_ids, tag_ids, author_mode, \
     time_of_day, weekdays_only, chinese_workday_only, weekly_workweek, weekly_start_weekday, \
     weekly_end_weekday, last_run_at, previous_day, authors, split_by_author, workspace_ids";

pub const UNGROUPED_WORKSPACE_ID: &str = "ungrouped";

fn map_schedule_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReportSchedule> {
    let ids_json: String = r.get(4)?;
    let tag_ids_json: String = r.get(5)?;
    let authors_json: String = r.get(15)?;
    Ok(ReportSchedule {
        id: r.get(0)?,
        name: r.get(1)?,
        enabled: r.get::<_, i64>(2)? != 0,
        report_type: r.get(3)?,
        project_ids: serde_json::from_str(&ids_json).unwrap_or_default(),
        tag_ids: serde_json::from_str(&tag_ids_json).unwrap_or_default(),
        author_mode: r.get(6)?,
        authors: crate::commands::report::authors_from_json(&authors_json),
        split_by_author: r.get::<_, i64>(16)? != 0,
        workspace_ids: serde_json::from_str(&r.get::<_, String>(17)?).unwrap_or_default(),
        time_of_day: r.get(7)?,
        weekdays_only: r.get::<_, i64>(8)? != 0,
        chinese_workday_only: r.get::<_, i64>(9)? != 0,
        weekly_workweek: r.get::<_, i64>(10)? != 0,
        weekly_start_weekday: r.get::<_, u32>(11)?,
        weekly_end_weekday: r.get::<_, u32>(12)?,
        last_run_at: r.get(13)?,
        previous_day: r.get::<_, i64>(14)? != 0,
    })
}

pub fn list_report_schedules(db: State<'_, Db>) -> AppResult<Vec<ReportSchedule>> {
    let conn = db.0.lock().unwrap();
    read_schedules(&conn)
}

pub fn save_report_schedules(
    db: State<'_, Db>,
    app: AppHandle,
    schedules: Vec<ReportSchedule>,
) -> AppResult<()> {
    {
        let mut conn = db.0.lock().unwrap();
        write_schedules(&mut conn, &schedules)?;
    }

    if let Some(notify) = app.try_state::<ScheduleNotify>() {
        notify.0.notify_one();
    }
    Ok(())
}

/// 全量覆盖写入报告调度的纯实现(供 CLI 复用;CLI 场景无运行中的调度器,无需 notify)。
pub(crate) fn write_schedules(
    conn: &mut Connection,
    schedules: &[ReportSchedule],
) -> AppResult<()> {
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // 页面或 CLI 读完配置后，调度器可能已成功执行。保存旧表单不能清掉去重基线。
        let last_runs = tx
            .prepare("SELECT id, last_run_at FROM report_schedules WHERE last_run_at IS NOT NULL")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
        tx.execute("DELETE FROM report_schedules", [])?;
        for s in schedules {
            let ids_json = serde_json::to_string(&s.project_ids).unwrap_or_default();
            let tag_ids_json = serde_json::to_string(&s.tag_ids).unwrap_or_default();
            let workspace_ids_json = serde_json::to_string(&s.workspace_ids).unwrap_or_default();
            let authors_json = crate::commands::report::authors_to_json(&s.authors);
            tx.execute(
                "INSERT INTO report_schedules (id, name, enabled, report_type, project_ids, tag_ids, author_mode,
                     time_of_day, weekdays_only, chinese_workday_only, weekly_workweek,
                     weekly_start_weekday, weekly_end_weekday, last_run_at, previous_day,
                     authors, split_by_author, workspace_ids)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                params![
                    s.id,
                    s.name,
                    s.enabled as i64,
                    s.report_type,
                    ids_json,
                    tag_ids_json,
                    s.author_mode,
                    s.time_of_day,
                    s.weekdays_only as i64,
                    s.chinese_workday_only as i64,
                    s.weekly_workweek as i64,
                    s.weekly_start_weekday,
                    s.weekly_end_weekday,
                    last_runs.get(&s.id).copied().or(s.last_run_at),
                    s.previous_day as i64,
                    authors_json,
                    s.split_by_author as i64,
                    workspace_ids_json,
                ],
            )?;
        }
        tx.commit()?;
    }
    Ok(())
}

pub async fn run_report_schedule_now(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> AppResult<i64> {
    let schedule = {
        let conn = db.0.lock().unwrap();
        let sql = format!("SELECT {SCHEDULE_COLS} FROM report_schedules WHERE id = ?1");
        conn.query_row(&sql, params![id], map_schedule_row)
            .map_err(|_| AppError::coded(ErrorCode::ScheduleNotFound, id.to_string()))?
    };
    let data_dir = workday::data_dir(&app);
    crate::scheduler::fire_schedule(&app, &data_dir, &schedule, crate::time_util::now_local()).await
}

/// 单条调度字段校验(纯数据规则,不查库);返回中文错误原因供 CLI 映射 invalid_arguments。
pub(crate) fn validate_schedule(s: &ReportSchedule) -> Result<(), String> {
    if s.id.trim().is_empty() {
        return Err("调度 id 不能为空".into());
    }
    if !matches!(s.report_type.as_str(), "daily" | "weekly") {
        return Err("reportType 必须是 daily 或 weekly".into());
    }
    let valid_time = chrono::NaiveTime::parse_from_str(&s.time_of_day, "%H:%M")
        .is_ok_and(|t| t.format("%H:%M").to_string() == s.time_of_day);
    if !valid_time {
        return Err("timeOfDay 必须是 HH:MM(24 小时制,如 09:00)".into());
    }
    if !(1..=7).contains(&s.weekly_start_weekday) || !(1..=7).contains(&s.weekly_end_weekday) {
        return Err("weeklyStartWeekday / weeklyEndWeekday 必须在 1..=7 之间".into());
    }
    if !matches!(s.author_mode.as_str(), "me" | "all" | "custom") {
        return Err("authorMode 必须是 me、all 或 custom".into());
    }
    if s.author_mode == "custom" && s.authors.is_empty() {
        return Err("authorMode=custom 时 authors 至少一位".into());
    }
    if s.project_ids.iter().any(|id| *id <= 0) || s.tag_ids.iter().any(|id| *id <= 0) {
        return Err("projectIds / tagIds 必须是正整数".into());
    }
    if s.workspace_ids.iter().any(|id| id.trim().is_empty()) {
        return Err("workspaceIds 不能包含空字符串".into());
    }
    Ok(())
}

pub(crate) fn get_schedule_by_id_impl(
    conn: &Connection,
    id: &str,
) -> AppResult<Option<ReportSchedule>> {
    let sql = format!("SELECT {SCHEDULE_COLS} FROM report_schedules WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id], map_schedule_row)
        .optional()?)
}

/// 在单个 BEGIN IMMEDIATE 事务内按 id upsert 一条调度,不动其它行,并保留数据库里已记录的 last_run_at。
pub(crate) fn upsert_schedule_impl(
    conn: &Connection,
    schedule: &ReportSchedule,
) -> AppResult<ReportSchedule> {
    let mut s = schedule.clone();
    s.id = s.id.trim().to_string();
    validate_schedule(&s).map_err(|msg| AppError::coded(ErrorCode::ReportTaskFailed, msg))?;
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    for pid in &s.project_ids {
        let exists: bool = tx.query_row(
            "SELECT COUNT(*) > 0 FROM projects WHERE id = ?1 AND archived_at IS NULL",
            params![pid],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(AppError::coded(ErrorCode::ProjectNotFound, pid.to_string()));
        }
    }
    let last_run: Option<i64> = tx
        .query_row(
            "SELECT last_run_at FROM report_schedules WHERE id = ?1",
            params![s.id],
            |row| row.get(0),
        )
        .optional()?
        .flatten()
        .or(s.last_run_at);
    let ids_json = serde_json::to_string(&s.project_ids).unwrap_or_default();
    let tag_ids_json = serde_json::to_string(&s.tag_ids).unwrap_or_default();
    let workspace_ids_json = serde_json::to_string(&s.workspace_ids).unwrap_or_default();
    let authors_json = crate::commands::report::authors_to_json(&s.authors);
    tx.execute(
        "INSERT INTO report_schedules (id, name, enabled, report_type, project_ids, tag_ids, author_mode,
             time_of_day, weekdays_only, chinese_workday_only, weekly_workweek,
             weekly_start_weekday, weekly_end_weekday, last_run_at, previous_day,
             authors, split_by_author, workspace_ids)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name, enabled = excluded.enabled, report_type = excluded.report_type,
             project_ids = excluded.project_ids, tag_ids = excluded.tag_ids,
             author_mode = excluded.author_mode, time_of_day = excluded.time_of_day,
             weekdays_only = excluded.weekdays_only, chinese_workday_only = excluded.chinese_workday_only,
             weekly_workweek = excluded.weekly_workweek, weekly_start_weekday = excluded.weekly_start_weekday,
             weekly_end_weekday = excluded.weekly_end_weekday, last_run_at = excluded.last_run_at,
             previous_day = excluded.previous_day, authors = excluded.authors,
             split_by_author = excluded.split_by_author, workspace_ids = excluded.workspace_ids",
        params![
            s.id, s.name, s.enabled as i64, s.report_type, ids_json, tag_ids_json, s.author_mode,
            s.time_of_day, s.weekdays_only as i64, s.chinese_workday_only as i64,
            s.weekly_workweek as i64, s.weekly_start_weekday, s.weekly_end_weekday, last_run,
            s.previous_day as i64, authors_json, s.split_by_author as i64, workspace_ids_json,
        ],
    )?;
    tx.commit()?;
    get_schedule_by_id_impl(conn, &s.id)?
        .ok_or_else(|| AppError::coded(ErrorCode::DbError, "upserted schedule missing"))
}

/// 在单个 BEGIN IMMEDIATE 事务内按 id 删除单条调度;不存在且未开 if_exists 时返回 ScheduleNotFound。
pub(crate) fn delete_schedule_impl(
    conn: &Connection,
    id: &str,
    if_exists: bool,
) -> AppResult<bool> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let deleted = tx.execute("DELETE FROM report_schedules WHERE id = ?1", params![id])?;
    if deleted == 0 && !if_exists {
        return Err(AppError::coded(ErrorCode::ScheduleNotFound, id.to_string()));
    }
    tx.commit()?;
    Ok(deleted > 0)
}

pub struct ScheduleNotify(pub Arc<Notify>);

pub fn read_schedules(conn: &Connection) -> AppResult<Vec<ReportSchedule>> {
    let sql = format!("SELECT {SCHEDULE_COLS} FROM report_schedules");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], map_schedule_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn workspace_project_ids(conn: &Connection, workspace_ids: &[String]) -> AppResult<Vec<i64>> {
    if workspace_ids.is_empty() {
        return Ok(Vec::new());
    }
    let include_ungrouped = workspace_ids.iter().any(|id| id == UNGROUPED_WORKSPACE_ID);
    let named_ids: Vec<&str> = workspace_ids
        .iter()
        .map(String::as_str)
        .filter(|id| *id != UNGROUPED_WORKSPACE_ID)
        .collect();

    let mut ids = Vec::new();
    if !named_ids.is_empty() {
        let marks = vec!["?"; named_ids.len()].join(", ");
        let sql = format!(
            "SELECT DISTINCT m.project_id FROM workbench_workspace_projects m \
             JOIN projects p ON p.id = m.project_id \
             WHERE m.workspace_id IN ({marks}) AND p.archived_at IS NULL \
             ORDER BY m.project_id"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(named_ids.iter()), |r| {
                r.get::<_, i64>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        ids.extend(rows);
    }

    if include_ungrouped {
        let mut stmt = conn.prepare(
            "SELECT p.id FROM projects p \
             WHERE p.archived_at IS NULL AND NOT EXISTS( \
                 SELECT 1 FROM workbench_workspace_projects m WHERE m.project_id = p.id \
             ) ORDER BY p.id",
        )?;
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.extend(rows);
    }

    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// 解析定时报告的项目范围:固定项目 + 动态标签成员 + 动态工作空间成员取并集。
pub fn resolve_schedule_project_ids(
    conn: &Connection,
    project_ids: &[i64],
    tag_ids: &[i64],
    workspace_ids: &[String],
) -> AppResult<Vec<i64>> {
    let mut ids = project_ids.to_vec();
    for pid in tag_project_ids(conn, tag_ids)?
        .into_iter()
        .chain(workspace_project_ids(conn, workspace_ids)?)
    {
        if !ids.contains(&pid) {
            ids.push(pid);
        }
    }
    Ok(ids)
}

pub fn tag_project_ids(conn: &Connection, tag_ids: &[i64]) -> AppResult<Vec<i64>> {
    if tag_ids.is_empty() {
        return Ok(Vec::new());
    }
    let marks = vec!["?"; tag_ids.len()].join(", ");
    let sql = format!(
        "SELECT DISTINCT pt.project_id FROM project_tags pt \
         JOIN projects p ON p.id = pt.project_id \
         WHERE pt.tag_id IN ({marks}) AND p.archived_at IS NULL \
         ORDER BY pt.project_id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(tag_ids.iter()), |r| {
            r.get::<_, i64>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[cfg(test)]
mod atomic_single_tests {
    use super::*;
    use crate::commands::project;

    fn sample(id: &str, pid: i64, hour: &str) -> ReportSchedule {
        ReportSchedule {
            id: id.into(),
            name: format!("name-{id}"),
            enabled: true,
            report_type: "daily".into(),
            project_ids: vec![pid],
            tag_ids: Vec::new(),
            workspace_ids: Vec::new(),
            author_mode: "me".into(),
            authors: Vec::new(),
            split_by_author: false,
            time_of_day: hour.into(),
            weekdays_only: false,
            chinese_workday_only: false,
            previous_day: true,
            weekly_workweek: true,
            weekly_start_weekday: 1,
            weekly_end_weekday: 5,
            last_run_at: None,
        }
    }

    #[test]
    fn upsert_and_delete_touch_only_target_row_and_preserve_last_run() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "repomeow-sched-atomic-{}",
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = project::add(&conn, &dir.to_string_lossy(), "demo", "").unwrap();

        let mut conn = conn;
        let s1 = sample("s1", p.id, "08:00");
        let s2 = sample("s2", p.id, "09:00");
        write_schedules(&mut conn, &[s1.clone(), s2.clone()]).unwrap();
        conn.execute(
            "UPDATE report_schedules SET last_run_at = 12345 WHERE id = 's1'",
            [],
        )
        .unwrap();

        let mut s1_new = sample("s1", p.id, "18:30");
        s1_new.enabled = false;
        let updated = upsert_schedule_impl(&conn, &s1_new).unwrap();
        assert_eq!(updated.time_of_day, "18:30");
        assert!(!updated.enabled);
        assert_eq!(updated.last_run_at, Some(12345));
        let all = read_schedules(&conn).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(
            all.iter().find(|s| s.id == "s2").unwrap().time_of_day,
            "09:00"
        );

        // 不存在 id 的删除在事务内失败并回滚,不影响现有行
        let err = delete_schedule_impl(&conn, "missing", false).unwrap_err();
        assert!(err.is_code(ErrorCode::ScheduleNotFound));
        assert!(!delete_schedule_impl(&conn, "missing", true).unwrap());
        assert!(delete_schedule_impl(&conn, "s2", false).unwrap());
        assert_eq!(read_schedules(&conn).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schedule_field_validation_catches_bad_time_and_author_mode() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "repomeow-sched-val-{}",
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = project::add(&conn, &dir.to_string_lossy(), "demo", "").unwrap();
        let mut bad = sample("b", p.id, "9:00");
        assert!(validate_schedule(&bad).is_err());
        bad.time_of_day = "09:00".into();
        bad.author_mode = "custom".into();
        assert!(validate_schedule(&bad).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
