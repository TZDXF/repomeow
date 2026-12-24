use super::default_schedule_name;

#[test]
fn default_schedule_name_follows_ui_language() {
    // 中文(zh-CN 或其他未识别语言):周报/日报
    assert_eq!(default_schedule_name(true, "zh-CN"), "周报定时任务");
    assert_eq!(default_schedule_name(false, "zh-CN"), "日报定时任务");
    assert_eq!(default_schedule_name(true, "ja-JP"), "周报定时任务");
    // 英文(en-US):Weekly / Daily Schedule
    assert_eq!(default_schedule_name(true, "en-US"), "Weekly Schedule");
    assert_eq!(default_schedule_name(false, "en-US"), "Daily Schedule");
}

#[test]
fn daily_report_date_is_previous_day() {
    // 次日生成(默认):8/20 触发 → 报告日 8/19
    assert_eq!(
        super::daily_report_date(chrono::NaiveDate::from_ymd_opt(2026, 8, 20).unwrap(), true),
        chrono::NaiveDate::from_ymd_opt(2026, 8, 19).unwrap()
    );
    // 跨月:8/1 触发 → 报告日 7/31
    assert_eq!(
        super::daily_report_date(chrono::NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(), true),
        chrono::NaiveDate::from_ymd_opt(2026, 7, 31).unwrap()
    );
    // 当天生成:报告日 = 触发日
    let fire = chrono::NaiveDate::from_ymd_opt(2026, 8, 20).unwrap();
    assert_eq!(super::daily_report_date(fire, false), fire);
}

#[test]
fn daily_filters_apply_to_report_date_not_fire_date() {
    use chrono::Datelike;
    let all_days = &|_: chrono::NaiveDate| true;
    // 报告日为周五(触发日周六):「仅周一至周五」仍生成 —— 周五晚加班提交不丢
    let fri = chrono::NaiveDate::from_ymd_opt(2026, 8, 14).unwrap();
    assert_eq!(fri.weekday(), chrono::Weekday::Fri);
    assert!(super::daily_filters_allow(fri, true, false, all_days));
    // 报告日为周六(触发日周日):「仅周一至周五」跳过
    let sat = chrono::NaiveDate::from_ymd_opt(2026, 8, 15).unwrap();
    assert_eq!(sat.weekday(), chrono::Weekday::Sat);
    assert!(!super::daily_filters_allow(sat, true, false, all_days));
    // 「仅中国工作日」:报告日为节假日跳过,为工作日(含调休补班)生成
    let except_fri = &|d: chrono::NaiveDate| d != fri;
    assert!(!super::daily_filters_allow(fri, false, true, except_fri));
    assert!(super::daily_filters_allow(sat, false, true, all_days));
    // 不过滤:任意报告日都生成
    assert!(super::daily_filters_allow(sat, false, false, all_days));
}

use crate::commands::report::read_schedules;
use crate::db;

fn test_conn() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    db::init(&conn).unwrap();
    conn
}

/// test_conn + 登记一个项目(id = 1),供分作者落库用例(报告明细有 projects 外键)
fn test_conn_with_project() -> rusqlite::Connection {
    let conn = test_conn();
    let now = crate::time_util::now_ts();
    conn.execute(
        "INSERT INTO projects (id, path, name, description, created_at, updated_at)
         VALUES (1, '/tmp/repomeow-scheduler-demo', 'demo1', '', ?1, ?1)",
        rusqlite::params![now],
    )
    .unwrap();
    conn
}

fn insert_schedule(conn: &rusqlite::Connection, id: &str) {
    conn.execute(
        "INSERT INTO report_schedules (id, name, enabled, report_type, project_ids,
             author_mode, time_of_day, weekdays_only, chinese_workday_only,
             weekly_workweek, weekly_start_weekday, weekly_end_weekday, last_run_at)
         VALUES (?1, '', 1, 'daily', '[]', 'me', '09:00', 0, 0, 1, 1, 5, NULL)",
        rusqlite::params![id],
    )
    .unwrap();
}

#[test]
fn saving_stale_config_keeps_completed_schedule_timestamp() {
    let mut conn = test_conn();
    insert_schedule(&conn, "daily");
    let stale = read_schedules(&conn).unwrap();
    super::mark_last_run(&conn, "daily", 123).unwrap();
    crate::commands::report::write_schedules(&mut conn, &stale).unwrap();
    assert_eq!(read_schedules(&conn).unwrap()[0].last_run_at, Some(123));
}

#[test]
fn mark_last_run_writes_timestamp_on_success() {
    // 正常路径:写入 last_run_at,函数返回 Ok
    let conn = test_conn();
    insert_schedule(&conn, "s-ok");

    let result = super::mark_last_run(&conn, "s-ok", crate::time_util::now_ts());
    assert!(result.is_ok(), "正常写入应成功: {result:?}");

    let schedules = read_schedules(&conn).unwrap();
    let s = schedules
        .iter()
        .find(|s| s.id == "s-ok")
        .expect("schedule 存在");
    let ts = s.last_run_at.expect("last_run_at 应被更新");
    let now = crate::time_util::now_local().timestamp();
    // 允许 ±2s 抖动
    assert!(
        (ts - now).abs() <= 2,
        "last_run_at 应接近当前时间(差值={})",
        ts - now
    );
}

#[test]
fn mark_last_run_returns_error_on_missing_schedule() {
    // 不插入 schedule,确保更新命中零行
    let conn = test_conn();
    let result = super::mark_last_run(&conn, "nonexistent", crate::time_util::now_ts());
    assert!(
        result.is_err(),
        "对不存在的 schedule_id 调用 mark_last_run 应返回 Err"
    );
}

#[test]
fn mark_last_run_no_silent_recovery_on_zero_row_update() {
    // 不插入 schedule,确保更新命中零行
    let conn = test_conn();
    let result = super::mark_last_run(&conn, "missing-schedule", crate::time_util::now_ts());
    assert!(
        result.is_err(),
        "对不存在的 schedule 调用 mark_last_run 应返回 Err(防止 last_run_at 未更新却 emit)"
    );
}

#[test]
fn mark_last_run_persists_timestamp_visible_via_read_schedules() {
    let conn = test_conn();
    insert_schedule(&conn, "s-1");
    let result = super::mark_last_run(&conn, "s-1", crate::time_util::now_ts());
    assert!(result.is_ok());

    let schedules = read_schedules(&conn).unwrap();
    let s = schedules.iter().find(|s| s.id == "s-1").unwrap();
    assert!(s.last_run_at.is_some(), "last_run_at 应被持久化");
}

use crate::commands::report::delete_report_history_impl;

fn insert_history_row(conn: &rusqlite::Connection) -> i64 {
    let now = crate::time_util::now_ts();
    conn.execute(
        "INSERT INTO report_history (project_ids, date_from, date_to, range_label,
             author_mode, language, period_type, result, created_at)
         VALUES ('[]', '2026-07-01', '2026-07-01', '', 'me', 'zh-CN', 'daily', '', ?1)",
        rusqlite::params![now],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn count_history(conn: &rusqlite::Connection) -> i64 {
    conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM report_history", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn delete_report_history_row_removes_existing_row() {
    let conn = test_conn();
    let id = insert_history_row(&conn);
    assert_eq!(count_history(&conn), 1);

    let res = super::delete_report_history_row(&conn, id);
    assert!(res.is_ok(), "删除存在的行应成功: {res:?}");
    assert_eq!(count_history(&conn), 0, "行应已被删除");
}

#[test]
fn delete_report_history_row_returns_err_for_missing_id() {
    let conn = test_conn();
    let res = super::delete_report_history_row(&conn, 999_999);
    assert!(res.is_err(), "删除不存在的 id 应返回 Err");
}

#[test]
fn delete_report_history_row_via_command_cascades_commits() {
    // 通过命令实现验证 report_commits 的外键级联删除
    let conn = test_conn();
    let history_id = insert_history_row(&conn);
    // 插入一条关联 commit 行,模拟 fire_schedule 写入的子表
    let commits_json =
        r#"[{"hash":"abc","author":"tester","date":"2026-07-01 09:00","subject":"x"}]"#;
    conn.execute(
        "INSERT INTO report_commits (report_id, project_id, project_name,
             project_description, commit_data)
         VALUES (?1, NULL, '', '', ?2)",
        rusqlite::params![history_id, commits_json],
    )
    .unwrap();
    assert_eq!(count_history(&conn), 1);

    delete_report_history_impl(&conn, history_id).unwrap();
    assert_eq!(count_history(&conn), 0);
    let commit_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM report_commits WHERE report_id = ?1",
            rusqlite::params![history_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(commit_count, 0, "report_commits 应随外键级联删除");
}

// ── 分作者定时任务:生成与落库链路(不构造 AppHandle,用注入的 stub AI)──

use crate::commands::ai::ReportProjectCommits;
use crate::commands::report::{parse_author_filter, ReportSchedule};
use crate::models::{GitAuthor, GitCommitInfo};
use crate::scheduler::{generate_schedule_reports, save_schedule_report};

fn author(name: &str, email: &str) -> GitAuthor {
    GitAuthor {
        name: name.to_string(),
        email: email.to_string(),
    }
}

fn commit(subject: &str) -> GitCommitInfo {
    GitCommitInfo {
        hash: subject.to_string(),
        author: "ignored".to_string(),
        date: "2026-12-04 10:00:00".to_string(),
        subject: subject.to_string(),
    }
}

fn project_commits(pid: i64, commits: Vec<GitCommitInfo>) -> ReportProjectCommits {
    ReportProjectCommits {
        project_id: Some(pid),
        project_name: format!("demo{pid}"),
        project_description: String::new(),
        commits,
    }
}

fn split_schedule() -> ReportSchedule {
    ReportSchedule {
        id: "split".into(),
        name: "分作者日报".into(),
        enabled: true,
        report_type: "daily".into(),
        project_ids: vec![1],
        tag_ids: vec![],
        workspace_ids: vec![],
        author_mode: "custom".into(),
        authors: vec![
            author("Alice", "alice@corp.com"),
            author("Bob", "bob@corp.com"),
        ],
        split_by_author: true,
        time_of_day: "09:00".into(),
        weekdays_only: false,
        chinese_workday_only: false,
        previous_day: true,
        weekly_workweek: true,
        weekly_start_weekday: 1,
        weekly_end_weekday: 5,
        last_run_at: None,
    }
}

/// 分作者生成:两位作者各一份正文,某一位 AI 失败只丢那一份。
#[tokio::test]
async fn split_schedule_generation_survives_single_author_failure() {
    let groups = vec![
        crate::commands::ai::ReportGroup {
            author: Some(author("Alice", "alice@corp.com")),
            commit_data: vec![project_commits(1, vec![commit("a1")])],
        },
        crate::commands::ai::ReportGroup {
            author: Some(author("Bob", "bob@corp.com")),
            commit_data: vec![project_commits(1, vec![commit("b1")])],
        },
    ];
    let (generated, failures) =
        generate_schedule_reports(groups, "分作者日报", "2026-12-03", "zh-CN", |prompt| {
            Box::pin(async move {
                if prompt.contains("b1") {
                    // 模拟第二位作者的 AI 调用失败
                    Err(crate::error::AppError::coded(
                        crate::error::ErrorCode::AiRequestFailed,
                        "stub failure",
                    ))
                } else {
                    Ok(crate::ai::sdk::ChatOutput {
                        text: "Alice 的日报正文".to_string(),
                        usage: None,
                    })
                }
            })
        })
        .await;
    assert_eq!(generated.len(), 1, "失败的那一份不能连累另一份");
    assert_eq!(failures.len(), 1);
    assert_eq!(
        generated[0].author.as_ref().unwrap().email,
        "alice@corp.com"
    );
    assert!(generated[0].result.contains("Alice"));
}

/// 分作者落库:每份一条历史、history.authors 可辨识作者、split_by_author=1。
#[test]
fn split_schedule_saves_one_history_row_per_author() {
    let conn = test_conn_with_project();
    let db = crate::db::Db(std::sync::Mutex::new(conn));
    let schedule = split_schedule();
    let from = "2026-12-03";
    for (email, text) in [
        ("alice@corp.com", "Alice 正文"),
        ("bob@corp.com", "Bob 正文"),
    ] {
        let report = crate::scheduler::GeneratedScheduleReport {
            author: Some(author(email.split('@').next().unwrap(), email)),
            commit_data: vec![project_commits(1, vec![commit(email)])],
            result: text.to_string(),
            usage: None,
            duration_ms: 12,
        };
        save_schedule_report(
            &db,
            &schedule,
            &report,
            from,
            from,
            from,
            "zh-CN",
            "stub-model",
            "分作者日报",
        )
        .unwrap();
    }

    let conn = db.0.lock().unwrap();
    let rows: Vec<(i64, String, String, i64)> = conn
        .prepare("SELECT id, author_mode, authors, split_by_author FROM report_history ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 2, "两位作者 → 两条历史");
    assert_eq!(rows[0].1, "custom");
    assert!(rows[0].2.contains("alice@corp.com"));
    assert!(rows[1].2.contains("bob@corp.com"));
    assert_eq!(rows[0].3, 1);
    assert_eq!(rows[1].3, 1);
    // 每条历史各自一条提交明细
    let commits: i64 = conn
        .query_row("SELECT COUNT(*) FROM report_commits", [], |r| r.get(0))
        .unwrap();
    assert_eq!(commits, 2);
    // 用量日志按份写入(2 份报告 → 2 条 report 用量)
    let usage: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM ai_usage_log WHERE task_type = 'report'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(usage, 2);
}

/// 关闭分作者 + custom 多作者:仍是一条汇总历史(不按作者拆分)。
#[test]
fn summary_schedule_writes_single_history_row() {
    let conn = test_conn_with_project();
    let db = crate::db::Db(std::sync::Mutex::new(conn));
    let mut schedule = split_schedule();
    schedule.split_by_author = false;
    let report = crate::scheduler::GeneratedScheduleReport {
        author: None,
        commit_data: vec![project_commits(1, vec![commit("a1"), commit("b1")])],
        result: "汇总正文".to_string(),
        usage: None,
        duration_ms: 5,
    };
    save_schedule_report(
        &db,
        &schedule,
        &report,
        "2026-12-03",
        "2026-12-03",
        "2026-12-03",
        "zh-CN",
        "stub-model",
        "汇总日报",
    )
    .unwrap();
    let conn = db.0.lock().unwrap();
    let (authors, split): (String, i64) = conn
        .query_row(
            "SELECT authors, split_by_author FROM report_history",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(authors, "", "汇总报告不记单个作者");
    assert_eq!(split, 0);
}

/// 分作者配置解析:custom 空名单 → invalid_author_mode(不会静默当「所有人」)。
#[test]
fn split_schedule_rejects_empty_custom_authors() {
    let mut schedule = split_schedule();
    schedule.authors = Vec::new();
    let err = parse_author_filter(&schedule.author_mode, &schedule.authors).unwrap_err();
    assert_eq!(err.code(), "invalid_author_mode");
    // 同一 email 的两种写法在定时任务里也只会算一位作者(1 份历史/1 次投递)
    let merged = parse_author_filter(
        "custom",
        &[
            author("Alice", "alice@corp.com"),
            author("", "alice@corp.com"),
        ],
    )
    .unwrap();
    assert_eq!(merged.split_authors().len(), 1);
}
