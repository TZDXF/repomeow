#[cfg(test)]
mod tests {
    use super::schedules::{tag_project_ids, workspace_project_ids};
    use super::*;
    use crate::db;
    use crate::models::{GitAuthor, GitCommitInfo};
    use rusqlite::{Connection, params};

    /// 创建内存 SQLite(应用所有迁移),用于报告测试
    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        conn
    }

    /// 直接向 projects 表插入一行(绕过 `add` 的目录存在检查)
    fn insert_project(conn: &Connection, name: &str) -> i64 {
        let now = crate::time_util::now_ts();
        conn.execute(
            "INSERT INTO projects (path, name, description, created_at, updated_at)
             VALUES (?1, ?2, '', ?3, ?3)",
            params![format!("/tmp/{name}-{now}"), name, now],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn insert_tag(conn: &Connection, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO tags (name, color) VALUES (?1, '#000000')",
            params![name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn tag_project(conn: &Connection, project_id: i64, tag_id: i64) {
        conn.execute(
            "INSERT INTO project_tags (project_id, tag_id) VALUES (?1, ?2)",
            params![project_id, tag_id],
        )
        .unwrap();
    }

    #[test]
    fn tag_project_ids_matches_any_selected_tag() {
        let conn = test_conn();
        let a = insert_project(&conn, "alpha");
        let b = insert_project(&conn, "beta");
        let c = insert_project(&conn, "gamma");
        let t1 = insert_tag(&conn, "t1");
        let t2 = insert_tag(&conn, "t2");
        tag_project(&conn, a, t1);
        tag_project(&conn, b, t2);
        tag_project(&conn, c, t1);
        tag_project(&conn, c, t2);

        // 任一标签命中即纳入;c 同时含两个标签只出现一次(按 id 排序)
        assert_eq!(tag_project_ids(&conn, &[t1, t2]).unwrap(), vec![a, b, c]);
        assert_eq!(tag_project_ids(&conn, &[t1]).unwrap(), vec![a, c]);
        // 空标签列表 → 空结果
        assert_eq!(tag_project_ids(&conn, &[]).unwrap(), Vec::<i64>::new());
    }

    #[test]
    fn tag_project_ids_excludes_archived_projects() {
        let conn = test_conn();
        let a = insert_project(&conn, "alpha");
        let t1 = insert_tag(&conn, "t1");
        tag_project(&conn, a, t1);
        conn.execute(
            "UPDATE projects SET archived_at = 1 WHERE id = ?1",
            params![a],
        )
        .unwrap();
        assert_eq!(tag_project_ids(&conn, &[t1]).unwrap(), Vec::<i64>::new());
    }

    /// 老库升级:停在 user_version=13 的库跑迁移 014/015 后,既有行读出来仍等于改动前的语义。
    fn legacy_conn_at_version_13() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        // 逐个应用到 013,模拟 0.2.25 用户的既有数据库
        for sql in [
            include_str!("../../../migrations/001_init.sql"),
            include_str!("../../../migrations/002_favorite.sql"),
            include_str!("../../../migrations/003_pinned_commands.sql"),
            include_str!("../../../migrations/004_git_account_token_invalid.sql"),
            include_str!("../../../migrations/005_auto_pull.sql"),
            include_str!("../../../migrations/006_schedule_tag_ids.sql"),
            include_str!("../../../migrations/007_daily_previous_day.sql"),
            include_str!("../../../migrations/008_wiki_auto_update.sql"),
            include_str!("../../../migrations/009_ai_usage_log.sql"),
            include_str!("../../../migrations/010_ai_usage_cached_tokens.sql"),
            include_str!("../../../migrations/011_system_schedules.sql"),
            include_str!("../../../migrations/012_chat_history.sql"),
            include_str!("../../../migrations/013_notify_channels.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 13).unwrap();
        conn
    }

    #[test]
    fn migration_015_defaults_on_upgraded_legacy_database() {
        let conn = legacy_conn_at_version_13();
        let now = crate::time_util::now_ts();
        // 升级写入一条 0.2.25 风格的定时任务与一条报告历史
        conn.execute(
            "INSERT INTO report_schedules (id, name, enabled, report_type, project_ids, tag_ids,
                 author_mode, time_of_day, weekdays_only, chinese_workday_only,
                 weekly_workweek, weekly_start_weekday, weekly_end_weekday, last_run_at,
                 previous_day)
             VALUES ('legacy-upgrade', '老任务', 1, 'daily', '[1]', '[]', 'me', '09:00',
                     0, 0, 1, 1, 5, NULL, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_history (project_ids, date_from, date_to, range_label,
                 author_mode, language, period_type, result, created_at)
             VALUES ('[1]', '2026-12-01', '2026-12-01', '', 'me', 'zh-CN', 'daily', '老报告', ?1)",
            params![now],
        )
        .unwrap();

        // 迁移 014(通知渠道 options)+ 015(报告作者)在上面的库上执行
        // (整个 run 幂等,已是 13 → 依次补 14 与 15)
        crate::db::init(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            version,
            crate::db::migrations::LATEST_VERSION,
            "老库必须一路升到最新版本"
        );

        let schedules = read_schedules(&conn).unwrap();
        assert_eq!(schedules.len(), 1);
        assert_eq!(
            schedules[0].author_mode, "me",
            "老配置的 author_mode 必须原样保留"
        );
        assert!(schedules[0].authors.is_empty(), "老配置读出的作者集合为空");
        assert!(!schedules[0].split_by_author, "老配置不按作者拆分");
        assert_eq!(schedules[0].name, "老任务");

        let history = list_report_history_impl(&conn, None, None, None).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].author_mode, "me");
        assert!(history[0].authors.is_empty());
        assert!(!history[0].split_by_author);
        assert_eq!(history[0].project_ids, vec![1]);
        let detail = get_report_history_impl(&conn, history[0].id).unwrap();
        assert_eq!(detail.result, "老报告");
    }

    #[test]
    fn legacy_schedule_rows_default_to_unchanged_author_behaviour() {
        // 老配置(迁移 007 时代写入的行)读出来必须等于改动前的语义:
        // author_mode 原样、authors 为空、不按作者拆分
        let conn = test_conn();
        conn.execute(
            "INSERT INTO report_schedules (id, name, enabled, report_type, project_ids, tag_ids,
                 author_mode, time_of_day, weekdays_only, chinese_workday_only,
                 weekly_workweek, weekly_start_weekday, weekly_end_weekday, last_run_at,
                 previous_day)
             VALUES ('legacy', '日报', 1, 'daily', '[1]', '[]', 'all', '09:00', 0, 0, 1, 1, 5, NULL, 1)",
            [],
        )
        .unwrap();
        let schedules = read_schedules(&conn).unwrap();
        assert_eq!(schedules.len(), 1);
        assert_eq!(schedules[0].author_mode, "all");
        assert!(schedules[0].authors.is_empty());
        assert!(!schedules[0].split_by_author);
        assert!(schedules[0].workspace_ids.is_empty());
    }

    #[test]
    fn schedule_custom_authors_roundtrip() {
        // 指定作者 + 分作者开关:写入后能原样读回(重启后仍在)
        let conn = test_conn();
        let mut conn = conn;
        let schedule = ReportSchedule {
            id: "custom".into(),
            name: "自定义作者".into(),
            enabled: true,
            report_type: "daily".into(),
            project_ids: vec![1, 2],
            tag_ids: vec![],
            workspace_ids: vec!["ws-desktop".into()],
            author_mode: "custom".into(),
            authors: vec![
                GitAuthor {
                    name: "Alice".into(),
                    email: "alice@example.com".into(),
                },
                GitAuthor {
                    name: "Alice".into(),
                    email: "alice@home.com".into(),
                },
            ],
            split_by_author: true,
            time_of_day: "18:00".into(),
            weekdays_only: false,
            chinese_workday_only: true,
            previous_day: false,
            weekly_workweek: true,
            weekly_start_weekday: 1,
            weekly_end_weekday: 5,
            last_run_at: Some(123),
        };
        write_schedules(&mut conn, std::slice::from_ref(&schedule)).unwrap();
        let read_back = read_schedules(&conn).unwrap();
        assert_eq!(read_back.len(), 1);
        assert_eq!(read_back[0].workspace_ids, vec!["ws-desktop"]);
        assert_eq!(read_back[0].author_mode, "custom");
        assert_eq!(read_back[0].authors, schedule.authors);
        assert!(read_back[0].split_by_author);
        assert_eq!(read_back[0].project_ids, vec![1, 2]);
    }

    #[test]
    fn report_history_persists_authors_and_split_flag() {
        let conn = test_conn();
        let p = insert_project(&conn, "author-report");
        let authors = vec![GitAuthor {
            name: "Alice".into(),
            email: "alice@example.com".into(),
        }];
        let history_id = save_report_history_impl(
            None,
            &conn,
            &[p],
            "2026-12-03",
            "2026-12-03",
            "2026-12-03",
            "custom",
            &authors,
            true,
            "zh-CN",
            "daily",
            "正文",
            &[],
        )
        .unwrap();
        let list = list_report_history_impl(&conn, None, None, None).unwrap();
        assert_eq!(list[0].id, history_id);
        assert_eq!(list[0].authors, authors);
        assert!(list[0].split_by_author);
        // 详情走同一条读取路径,作者明细不能丢
        let detail = get_report_history_impl(&conn, history_id).unwrap();
        assert_eq!(detail.item.authors, authors);
        assert!(detail.item.split_by_author);
        assert_eq!(detail.result, "正文");
        // 未指定作者的旧式报告:作者为空、不分作者(默认值等于现状)
        let plain = save_report_history_impl(
            None,
            &conn,
            &[p],
            "2026-12-03",
            "2026-12-03",
            "2026-12-03",
            "all",
            &[],
            false,
            "zh-CN",
            "daily",
            "正文",
            &[],
        )
        .unwrap();
        let detail = get_report_history_impl(&conn, plain).unwrap();
        assert!(detail.item.authors.is_empty());
        assert!(!detail.item.split_by_author);
    }

    #[test]
    fn read_schedules_parses_tag_ids() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO report_schedules (id, name, enabled, report_type, project_ids, tag_ids,
                 author_mode, time_of_day, weekdays_only, chinese_workday_only,
                 weekly_workweek, weekly_start_weekday, weekly_end_weekday, last_run_at)
             VALUES ('s1', '', 1, 'daily', '[1,2]', '[3,4]', 'me', '09:00', 0, 0, 1, 1, 5, NULL)",
            [],
        )
        .unwrap();
        let schedules = read_schedules(&conn).unwrap();
        assert_eq!(schedules[0].project_ids, vec![1, 2]);
        assert_eq!(schedules[0].tag_ids, vec![3, 4]);
    }

    #[test]
    fn workspace_project_ids_and_scope_union_support_dynamic_membership() {
        let conn = test_conn();
        let a = insert_project(&conn, "alpha");
        let b = insert_project(&conn, "beta-archived");
        let c = insert_project(&conn, "gamma-ungrouped");
        let d = insert_project(&conn, "delta-tagged");
        crate::commands::workbench::save(&conn, None, "桌面组", &[a, b]).unwrap();
        crate::commands::workbench::save(&conn, None, "空组", &[]).unwrap();
        let ws = crate::commands::workbench::get_state(&conn)
            .unwrap()
            .workspaces
            .into_iter()
            .find(|w| w.name == "桌面组")
            .unwrap();
        conn.execute(
            "UPDATE projects SET archived_at = 1 WHERE id = ?1",
            params![b],
        )
        .unwrap();
        let tag = insert_tag(&conn, "daily");
        tag_project(&conn, d, tag);

        assert_eq!(
            workspace_project_ids(&conn, std::slice::from_ref(&ws.id)).unwrap(),
            vec![a]
        );
        assert_eq!(
            workspace_project_ids(&conn, &["ungrouped".into()]).unwrap(),
            vec![c, d]
        );
        let ids =
            resolve_schedule_project_ids(&conn, &[b], &[tag], &[ws.id.clone(), "ungrouped".into()])
                .unwrap();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![a, b, c, d]);
        assert_eq!(ids.len(), 4, "同一项目多路命中时不能重复");
    }

    /// 插入报告 + 关联 commits;commits_per_record 表示每个 project 的 commit 数。
    /// created_at 显式传入,避免连续插入时 created_at 相同导致排序无法断言。
    fn insert_report(
        conn: &Connection,
        project_ids: &[i64],
        date_from: &str,
        date_to: &str,
        period_type: &str,
        commits_per_record: usize,
    ) -> i64 {
        insert_report_with_ts(
            conn,
            project_ids,
            date_from,
            date_to,
            period_type,
            commits_per_record,
            crate::time_util::now_ts(),
        )
    }

    /// 与 `insert_report` 类似,但允许指定 `created_at` 以便稳定断言排序。
    fn insert_report_with_ts(
        conn: &Connection,
        project_ids: &[i64],
        date_from: &str,
        date_to: &str,
        period_type: &str,
        commits_per_record: usize,
        created_at: i64,
    ) -> i64 {
        let ids_json = serde_json::to_string(project_ids).unwrap();
        conn.execute(
            "INSERT INTO report_history (project_ids, date_from, date_to, range_label,
                 author_mode, language, period_type, result, created_at)
             VALUES (?1, ?2, ?3, '', 'me', 'zh-CN', ?4, '', ?5)",
            params![ids_json, date_from, date_to, period_type, created_at],
        )
        .unwrap();
        let report_id = conn.last_insert_rowid();
        for pid in project_ids {
            let commits: Vec<GitCommitInfo> = (0..commits_per_record)
                .map(|i| GitCommitInfo {
                    hash: format!("h{i}"),
                    author: "tester".into(),
                    date: "2026-07-01 09:00".into(),
                    subject: format!("commit {i}"),
                })
                .collect();
            let commit_data = serde_json::to_string(&commits).unwrap();
            conn.execute(
                "INSERT INTO report_commits (report_id, project_id, project_name,
                     project_description, commit_data)
                 VALUES (?1, ?2, '', '', ?3)",
                params![report_id, pid, commit_data],
            )
            .unwrap();
        }
        report_id
    }

    #[test]
    fn list_filters_exact_project_id_not_substring() {
        // json_each 按 JSON 数组元素精确匹配项目 ID
        let conn = test_conn();
        let p1 = insert_project(&conn, "p1");
        let p12 = insert_project(&conn, "p12");
        let p123 = insert_project(&conn, "p123");

        insert_report(&conn, &[p1], "2026-07-01", "2026-07-01", "daily", 1);
        insert_report(&conn, &[p12], "2026-07-02", "2026-07-02", "daily", 2);
        insert_report(&conn, &[p123], "2026-07-03", "2026-07-03", "daily", 3);

        let only_p12 = list_report_history_impl(&conn, None, None, Some(p12)).unwrap();
        assert_eq!(
            only_p12.len(),
            1,
            "筛选 12 必须只返回一条记录(不应包含 1/123)"
        );
        assert_eq!(only_p12[0].project_ids, vec![p12]);
        assert_eq!(only_p12[0].project_names, vec!["p12".to_string()]);
        assert_eq!(only_p12[0].total_commits, 2);

        let only_p1 = list_report_history_impl(&conn, None, None, Some(p1)).unwrap();
        assert_eq!(only_p1.len(), 1);
        assert_eq!(only_p1[0].project_ids, vec![p1]);

        let only_p123 = list_report_history_impl(&conn, None, None, Some(p123)).unwrap();
        assert_eq!(only_p123.len(), 1);
        assert_eq!(only_p123[0].project_ids, vec![p123]);

        // 不筛选应返回全部
        let all = list_report_history_impl(&conn, None, None, None).unwrap();
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn list_returns_descending_by_created_at() {
        let conn = test_conn();
        let p = insert_project(&conn, "p");
        let r1 = insert_report_with_ts(
            &conn,
            &[p],
            "2026-07-01",
            "2026-07-01",
            "daily",
            1,
            1_000_000,
        );
        let r2 = insert_report_with_ts(
            &conn,
            &[p],
            "2026-07-02",
            "2026-07-02",
            "daily",
            1,
            2_000_000,
        );
        let r3 = insert_report_with_ts(
            &conn,
            &[p],
            "2026-07-03",
            "2026-07-03",
            "daily",
            1,
            3_000_000,
        );
        let items = list_report_history_impl(&conn, None, None, None).unwrap();
        assert_eq!(items.len(), 3);
        // 最后插入的(created_at 最大)应在第一位
        assert_eq!(items[0].id, r3);
        assert_eq!(items[2].id, r1);
        assert!(items[0].created_at >= items[1].created_at);
        assert!(items[1].created_at >= items[2].created_at);
        let _ = (r1, r2);
    }

    #[test]
    fn list_pagination_limit_offset() {
        let conn = test_conn();
        let p = insert_project(&conn, "p");
        for _ in 0..5 {
            insert_report(&conn, &[p], "2026-07-01", "2026-07-01", "daily", 1);
        }
        let page1 = list_report_history_impl(&conn, Some(2), Some(0), None).unwrap();
        let page2 = list_report_history_impl(&conn, Some(2), Some(2), None).unwrap();
        let page3 = list_report_history_impl(&conn, Some(2), Some(4), None).unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page2.len(), 2);
        assert_eq!(page3.len(), 1);
        // 三页 id 应互不重复
        let mut ids: Vec<i64> = page1
            .iter()
            .chain(page2.iter())
            .chain(page3.iter())
            .map(|i| i.id)
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn list_clamps_limit_to_200() {
        let conn = test_conn();
        let p = insert_project(&conn, "p");
        insert_report(&conn, &[p], "2026-07-01", "2026-07-01", "daily", 1);
        let items = list_report_history_impl(&conn, Some(10_000), Some(0), None).unwrap();
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn list_no_filter_returns_correct_names_and_counts() {
        let conn = test_conn();
        let a = insert_project(&conn, "alpha");
        let b = insert_project(&conn, "beta");
        insert_report(&conn, &[a, b], "2026-07-01", "2026-07-01", "daily", 3);
        let items = list_report_history_impl(&conn, None, None, None).unwrap();
        assert_eq!(items.len(), 1);
        // 名称按 NOCASE 排序:alpha, beta
        assert_eq!(
            items[0].project_names,
            vec!["alpha".to_string(), "beta".to_string()]
        );
        // total_commits = 3 + 3 = 6
        assert_eq!(items[0].total_commits, 6);
    }

    #[test]
    fn calendar_meta_groups_by_date_to() {
        let conn = test_conn();
        let p = insert_project(&conn, "p");
        // 2026-07-01: 2 份日报
        insert_report(&conn, &[p], "2026-07-01", "2026-07-01", "daily", 1);
        insert_report(&conn, &[p], "2026-07-01", "2026-07-01", "daily", 1);
        // 2026-07-05: 1 份周报
        insert_report(&conn, &[p], "2026-06-29", "2026-07-05", "weekly", 2);
        // 2026-07-10: 0 份,不应出现在 map 中
        // 2026-07-15: 1 份日报 + 1 份周报(混合日)
        insert_report(&conn, &[p], "2026-07-15", "2026-07-15", "daily", 1);
        insert_report(&conn, &[p], "2026-07-09", "2026-07-15", "weekly", 1);
        // 7 月范围:2026-07-01 ~ 2026-07-31
        let dates = get_calendar_meta_impl(&conn, 2026, 7, &[], &[], &None).unwrap();
        assert_eq!(
            dates.get("2026-07-01"),
            Some(&CalendarDayReports {
                daily: 2,
                weekly: 0
            })
        );
        assert_eq!(
            dates.get("2026-07-05"),
            Some(&CalendarDayReports {
                daily: 0,
                weekly: 1
            })
        );
        assert_eq!(
            dates.get("2026-07-15"),
            Some(&CalendarDayReports {
                daily: 1,
                weekly: 1
            })
        );
        assert!(!dates.contains_key("2026-07-10"));
    }

    #[test]
    fn calendar_meta_filters_by_project() {
        let conn = test_conn();
        let p1 = insert_project(&conn, "p1");
        let p2 = insert_project(&conn, "p2");
        insert_report(&conn, &[p1], "2026-07-01", "2026-07-01", "daily", 1);
        insert_report(&conn, &[p2], "2026-07-01", "2026-07-01", "daily", 1);
        let only_p1 = get_calendar_meta_impl(&conn, 2026, 7, &[p1], &[], &None).unwrap();
        assert_eq!(
            only_p1.get("2026-07-01"),
            Some(&CalendarDayReports {
                daily: 1,
                weekly: 0
            })
        );
        let only_p2 = get_calendar_meta_impl(&conn, 2026, 7, &[p2], &[], &None).unwrap();
        assert_eq!(
            only_p2.get("2026-07-01"),
            Some(&CalendarDayReports {
                daily: 1,
                weekly: 0
            })
        );
        let both = get_calendar_meta_impl(&conn, 2026, 7, &[p1, p2], &[], &None).unwrap();
        assert_eq!(
            both.get("2026-07-01"),
            Some(&CalendarDayReports {
                daily: 2,
                weekly: 0
            })
        );
    }

    #[test]
    fn calendar_meta_includes_neighbour_month_padding() {
        // 锁住"前后月填充日也能拿到报告计数"的行为:
        // reka-ui CalendarRoot 把上月末尾与下月开头作为填充日一起渲染,
        // 后端查询区间必须覆盖整张网格,否则填充格的标注丢失。
        let conn = test_conn();
        let p = insert_project(&conn, "p");
        // 2026-07-01 是周三,网格首格 = 2026-06-29(周一)
        insert_report(&conn, &[p], "2026-06-29", "2026-06-29", "daily", 1);
        // 下个月首周内的日期(2026-08-04 周二)
        insert_report(&conn, &[p], "2026-08-04", "2026-08-04", "daily", 1);
        // 当月内对照点
        insert_report(&conn, &[p], "2026-07-15", "2026-07-15", "daily", 1);
        // 远离网格的日期(2026-08-10 已超过 grid_end = 2026-08-09)
        insert_report(&conn, &[p], "2026-08-10", "2026-08-10", "daily", 1);

        let dates = get_calendar_meta_impl(&conn, 2026, 7, &[], &[], &None).unwrap();

        let one_daily = CalendarDayReports {
            daily: 1,
            weekly: 0,
        };
        // 前月填充日
        assert_eq!(dates.get("2026-06-29"), Some(&one_daily));
        // 当月内对照点
        assert_eq!(dates.get("2026-07-15"), Some(&one_daily));
        // 下月填充日
        assert_eq!(dates.get("2026-08-04"), Some(&one_daily));
        // 超出网格末尾的日期不应出现
        assert!(!dates.contains_key("2026-08-10"));
    }

    #[test]
    fn calendar_meta_filters_by_report_type() {
        let conn = test_conn();
        let p = insert_project(&conn, "p");
        insert_report(&conn, &[p], "2026-07-01", "2026-07-01", "daily", 1);
        insert_report(&conn, &[p], "2026-06-29", "2026-07-05", "weekly", 1);
        let only_daily =
            get_calendar_meta_impl(&conn, 2026, 7, &[], &[], &Some("daily".into())).unwrap();
        assert_eq!(
            only_daily.get("2026-07-01"),
            Some(&CalendarDayReports {
                daily: 1,
                weekly: 0
            })
        );
        assert!(!only_daily.contains_key("2026-07-05"));
        let only_weekly =
            get_calendar_meta_impl(&conn, 2026, 7, &[], &[], &Some("weekly".into())).unwrap();
        assert_eq!(
            only_weekly.get("2026-07-05"),
            Some(&CalendarDayReports {
                daily: 0,
                weekly: 1
            })
        );
        assert!(!only_weekly.contains_key("2026-07-01"));
    }

    #[test]
    fn reports_by_date_returns_commits_and_aggregates() {
        let conn = test_conn();
        let a = insert_project(&conn, "alpha");
        let b = insert_project(&conn, "beta");
        // 同一天两条报告,使用显式 created_at 以稳定断言排序
        let r1 = insert_report_with_ts(
            &conn,
            &[a],
            "2026-07-01",
            "2026-07-01",
            "daily",
            2,
            1_000_000,
        );
        let r2 = insert_report_with_ts(
            &conn,
            &[b],
            "2026-07-01",
            "2026-07-01",
            "daily",
            3,
            2_000_000,
        );

        let details =
            get_reports_by_range_impl(&conn, "2026-07-01", "2026-07-01", &[], &[], &None).unwrap();
        assert_eq!(details.len(), 2);

        // 顺序按 created_at DESC: r2 在前
        let first = &details[0];
        let second = &details[1];
        let (first_id, second_id) = (first.item.id, second.item.id);
        assert_eq!(first_id, r2);
        assert_eq!(second_id, r1);

        // first(r2): project_names=[beta], total_commits=3, commits.len()=3
        assert_eq!(first.item.project_names, vec!["beta".to_string()]);
        assert_eq!(first.item.total_commits, 3);
        assert_eq!(first.commits.len(), 1);
        assert_eq!(first.commits[0].commits.len(), 3);

        // second(r1): project_names=[alpha], total_commits=2
        assert_eq!(second.item.project_names, vec!["alpha".to_string()]);
        assert_eq!(second.item.total_commits, 2);
        assert_eq!(second.commits.len(), 1);
        assert_eq!(second.commits[0].commits.len(), 2);
    }

    #[test]
    fn reports_by_date_filters_by_project() {
        let conn = test_conn();
        let a = insert_project(&conn, "alpha");
        let b = insert_project(&conn, "beta");
        insert_report(&conn, &[a], "2026-07-01", "2026-07-01", "daily", 1);
        insert_report(&conn, &[b], "2026-07-01", "2026-07-01", "daily", 1);
        let only_a =
            get_reports_by_range_impl(&conn, "2026-07-01", "2026-07-01", &[a], &[], &None).unwrap();
        assert_eq!(only_a.len(), 1);
        assert_eq!(only_a[0].item.project_names, vec!["alpha".to_string()]);
    }

    #[test]
    fn batch_helpers_handle_empty_input() {
        let conn = test_conn();
        let names = resolve_project_names_batch(&conn, &[]).unwrap();
        assert!(names.is_empty());
        let counts = count_commits_batch(&conn, &[]).unwrap();
        assert!(counts.is_empty());
        let commits = load_report_commits_batch(&conn, &[]).unwrap();
        assert!(commits.is_empty());
    }

    #[test]
    fn list_report_history_empty_db() {
        let conn = test_conn();
        let items = list_report_history_impl(&conn, None, None, None).unwrap();
        assert!(items.is_empty());
        let items2 = list_report_history_impl(&conn, None, None, Some(1)).unwrap();
        assert!(items2.is_empty());
    }

    #[test]
    fn exact_project_id_filter_avoids_substring_matches() {
        let conn = test_conn();
        let now = crate::time_util::now_ts();
        for (pid, label) in [(1i64, "p1"), (12, "p12"), (123, "p123")] {
            conn.execute(
                "INSERT INTO projects (id, path, name, description, created_at, updated_at)
                 VALUES (?1, ?2, ?3, '', ?4, ?4)",
                params![pid, format!("/tmp/{label}-{now}"), label, now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO report_history (project_ids, date_from, date_to, range_label,
                     author_mode, language, period_type, result, created_at)
                 VALUES (?1, '2026-07-01', '2026-07-01', '', 'me', 'zh-CN', 'daily', '', ?2)",
                params![format!("[{pid}]"), now],
            )
            .unwrap();
        }

        let exact = list_report_history_impl(&conn, None, None, Some(1)).unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].project_ids, vec![1]);
    }

    #[tokio::test]
    async fn report_blocking_tasks_hold_db_lock_off_caller_async_thread() {
        use std::sync::{Arc, Condvar, Mutex};

        let db = Arc::new(Db(Mutex::new(test_conn())));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));

        // 模拟一个持全局 DB 锁的慢任务在 blocking 线程运行,直到测试放行
        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let holder_db = db.clone();
        let holder_gate = gate.clone();
        let holder = tokio::spawn(run_report_blocking(move || {
            let _conn = holder_db.0.lock().unwrap();
            let _ = started_tx.send(());
            let (lock, cvar) = &*holder_gate;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = cvar.wait(released).unwrap();
            }
            Ok(())
        }));

        started_rx.await.unwrap();

        // 另一查询在同一 Db 锁上等待,同样跑在 blocking 线程,不会阻塞当前 async 线程
        let reader_db = db.clone();
        let (reader_started_tx, reader_started_rx) = tokio::sync::oneshot::channel::<()>();
        let reader = tokio::spawn(run_report_blocking(move || {
            let _ = reader_started_tx.send(());
            let conn = reader_db.0.lock().unwrap();
            get_calendar_meta_impl(&conn, 2026, 7, &[], &[], &None)
        }));

        // 若锁等待发生在调用方(如 AppKit 主线程)的 async 线程上,这里会死等无法执行到放行
        reader_started_rx.await.unwrap();
        let probe = run_report_blocking(|| Ok(42)).await.unwrap();
        assert_eq!(probe, 42);

        // 放行持锁慢任务,reader 随后完成
        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        holder.await.unwrap().unwrap();
        let dates = reader.await.unwrap().unwrap();
        assert!(dates.is_empty());

        // panic 转成 ReportTaskFailed 错误而非炸掉调用方任务
        let err = run_report_blocking(|| -> AppResult<()> { panic!("boom") })
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            crate::error::AppError::Coded {
                code: crate::error::ErrorCode::ReportTaskFailed,
                ..
            }
        ));
    }

    #[test]
    fn get_reports_by_range_handles_thousands_with_batch_lookups() {
        let mut conn = test_conn();
        let p1 = insert_project(&conn, "p-alpha");
        let p2 = insert_project(&conn, "p-beta");

        let tx = conn.transaction().unwrap();
        let ids_json = serde_json::to_string(&vec![p1, p2]).unwrap();
        for i in 0..3000_i64 {
            tx.execute(
                "INSERT INTO report_history (project_ids, date_from, date_to, range_label, author_mode, language, period_type, result, created_at)
                 VALUES (?1, '2026-07-01', '2026-07-01', 'range', 'me', 'zh-CN', 'daily', ?2, ?3)",
                params![ids_json, format!("body-{i}"), 1_000_000 + i],
            )
            .unwrap();
            let rid = tx.last_insert_rowid();
            for pid in [p1, p2] {
                tx.execute(
                    "INSERT INTO report_commits (report_id, project_id, project_name, project_description, commit_data)
                     VALUES (?1, ?2, 'proj', '', ?3)",
                    params![
                        rid,
                        pid,
                        serde_json::to_string(&vec![serde_json::json!({"hash":"h","author":"a","date":"2026-07-01 10:00","subject":"s"})]).unwrap()
                    ],
                )
                .unwrap();
            }
        }
        tx.commit().unwrap();

        let rows =
            get_reports_by_range_impl(&conn, "2026-07-01", "2026-07-01", &[], &[], &None).unwrap();
        assert_eq!(rows.len(), 3000);
        let newest = &rows[0];
        assert_eq!(newest.item.total_commits, 2);
        assert_eq!(newest.item.project_names.len(), 2);
        assert_eq!(newest.commits.len(), 2);

        let filtered = get_reports_by_range_impl(
            &conn,
            "2026-07-01",
            "2026-07-01",
            &[p1],
            &[],
            &Some("daily".into()),
        )
        .unwrap();
        assert_eq!(filtered.len(), 3000);
    }
}

#[cfg(test)]
mod author_dimension_tests {
    use crate::commands::ai::collect_report_groups;
    use crate::commands::report::parse_author_filter;
    use crate::models::GitAuthor;
    use rusqlite::{Connection, params};
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git 不可用");
        assert!(
            output.status.success(),
            "git {args:?} 失败: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn temp_repo(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-report-authors-{tag}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "test"]);
        dir
    }

    fn commit(dir: &Path, name: &str, email: &str, file: &str, subject: &str) {
        std::fs::write(dir.join(file), file).unwrap();
        git(dir, &["add", file]);
        git(
            dir,
            &[
                "-c",
                &format!("user.name={name}"),
                "-c",
                &format!("user.email={email}"),
                "commit",
                "-m",
                subject,
            ],
        );
    }

    fn author(name: &str, email: &str) -> GitAuthor {
        GitAuthor {
            name: name.to_string(),
            email: email.to_string(),
        }
    }

    /// 建一个登记了真实 git 仓库的内存库,返回 (Db, 项目 id)。
    fn db_with_repo(path: &Path) -> (crate::db::Db, i64) {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        let now = crate::time_util::now_ts();
        conn.execute(
            "INSERT INTO projects (path, name, description, created_at, updated_at)
             VALUES (?1, 'demo', '', ?2, ?2)",
            params![path.to_str().unwrap(), now],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        (crate::db::Db(std::sync::Mutex::new(conn)), id)
    }

    #[tokio::test]
    async fn custom_authors_union_and_split_over_real_repository() {
        let dir = temp_repo("split");
        // 同名不同 email 的两位作者,各在不同项目目录里提交
        commit(&dir, "Alice", "alice@corp.com", "a.txt", "feat: corp");
        commit(&dir, "Alice", "alice@home.com", "b.txt", "feat: home");
        commit(&dir, "Bob", "bob@example.com", "c.txt", "feat: bob");
        let (db, project_id) = db_with_repo(&dir);
        let today = crate::time_util::now_local()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        let filter = parse_author_filter(
            "custom",
            &[
                author("Alice", "alice@corp.com"),
                author("Alice", "alice@home.com"),
            ],
        )
        .unwrap();

        // 关闭分作者:一份汇总报告覆盖两位 author 的并集(3 → 2 条提交,Bob 不算)
        let union =
            collect_report_groups(&db, &[project_id], &today, &today, &filter, false, false)
                .await
                .unwrap();
        assert_eq!(union.len(), 1);
        assert!(union[0].author.is_none());
        assert_eq!(union[0].commit_data.len(), 1);
        assert_eq!(union[0].commit_data[0].commits.len(), 2);

        // 分作者:一人一份,各自只含自己的提交
        let split = collect_report_groups(&db, &[project_id], &today, &today, &filter, true, false)
            .await
            .unwrap();
        assert_eq!(split.len(), 2);
        let corp = split
            .iter()
            .find(|group| group.author.as_ref().unwrap().email == "alice@corp.com")
            .unwrap();
        let home = split
            .iter()
            .find(|group| group.author.as_ref().unwrap().email == "alice@home.com")
            .unwrap();
        assert_eq!(corp.commit_data[0].commits.len(), 1);
        assert_eq!(corp.commit_data[0].commits[0].subject, "feat: corp");
        assert_eq!(home.commit_data[0].commits[0].subject, "feat: home");

        // 质检 P2 复现:同一 email 的两种写法 + 分作者 → 只能有 1 个分组(1 份报告/1 条历史/1 次投递)
        let same_email = parse_author_filter(
            "custom",
            &[
                author("Alice", "alice@corp.com"),
                author("", "alice@corp.com"),
                author("Alice", "ALICE@corp.com"),
            ],
        )
        .unwrap();
        let split_same_email =
            collect_report_groups(&db, &[project_id], &today, &today, &same_email, true, false)
                .await
                .unwrap();
        assert_eq!(split_same_email.len(), 1, "同一个人只能出一份报告");
        assert_eq!(
            split_same_email[0].author.as_ref().unwrap().email,
            "alice@corp.com"
        );
        assert_eq!(split_same_email[0].commit_data[0].commits.len(), 1);
        // 关掉分作者时同样只是一份并集报告(不会因写法不同翻倍)
        let union_same_email = collect_report_groups(
            &db,
            &[project_id],
            &today,
            &today,
            &same_email,
            false,
            false,
        )
        .await
        .unwrap();
        assert_eq!(union_same_email.len(), 1);

        // 选中作者在该范围内没有任何提交 → 空分组(调用方据此不写空报告)
        let nobody = parse_author_filter("custom", &[author("Nobody", "no@example.com")]).unwrap();
        assert!(
            collect_report_groups(&db, &[project_id], &today, &today, &nobody, false, false)
                .await
                .unwrap()
                .is_empty()
        );
        // 「仅我自己」沿用旧语义:git 用户是 test,不存在该身份的提交 → 空
        let mine = parse_author_filter("me", &[]).unwrap();
        assert!(
            collect_report_groups(&db, &[project_id], &today, &today, &mine, false, false)
                .await
                .unwrap()
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }


}
