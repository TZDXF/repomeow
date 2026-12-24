pub mod migrations;

use std::fs;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;

use crate::error::AppResult;

/// 全局共享的 SQLite 连接(rusqlite Connection 非 Sync,用 Mutex 保护)
pub struct Db(pub Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        init(&conn)?;
        Ok(Self(Mutex::new(conn)))
    }
}

pub fn init(conn: &Connection) -> AppResult<()> {
    use std::time::{Duration, Instant};
    let timeout = Duration::from_secs(10);
    conn.busy_timeout(timeout)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    // 并发首开时多个连接都要从读锁升级到独占锁，SQLite 可能直接返回 BUSY，
    // 不调用 busy handler。只重试这条独立的 PRAGMA，不重放迁移或其他错误。
    let start = Instant::now();
    loop {
        match conn.execute_batch("PRAGMA journal_mode = WAL;") {
            Err(e)
                if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                    && start.elapsed() < timeout =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            result => break result?,
        }
    }
    migrations::run(conn)?;
    Ok(())
}

pub fn get_setting(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    use rusqlite::OptionalExtension;
    let value = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(value)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_conn_at_version_13() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for sql in [
            include_str!("../../migrations/001_init.sql"),
            include_str!("../../migrations/002_favorite.sql"),
            include_str!("../../migrations/003_pinned_commands.sql"),
            include_str!("../../migrations/004_git_account_token_invalid.sql"),
            include_str!("../../migrations/005_auto_pull.sql"),
            include_str!("../../migrations/006_schedule_tag_ids.sql"),
            include_str!("../../migrations/007_daily_previous_day.sql"),
            include_str!("../../migrations/008_wiki_auto_update.sql"),
            include_str!("../../migrations/009_ai_usage_log.sql"),
            include_str!("../../migrations/010_ai_usage_cached_tokens.sql"),
            include_str!("../../migrations/011_system_schedules.sql"),
            include_str!("../../migrations/012_chat_history.sql"),
            include_str!("../../migrations/013_notify_channels.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 13).unwrap();
        conn
    }

    fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
        let mut statement = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let existing: String = row.get(1).unwrap();
            if existing == column {
                return true;
            }
        }
        false
    }

    /// 停在「014/015 已全部应用、016 未应用」的库(真实 v15)
    fn conn_at_version_15() -> Connection {
        let conn = legacy_conn_at_version_13();
        conn.execute_batch(include_str!("../../migrations/014_notify_channel_options.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../../migrations/015_report_authors.sql"))
            .unwrap();
        conn.pragma_update(None, "user_version", 15).unwrap();
        conn
    }

    fn assert_report_author_columns(conn: &Connection) {
        for (table, column) in [
            ("report_history", "authors"),
            ("report_history", "split_by_author"),
            ("report_schedules", "authors"),
            ("report_schedules", "split_by_author"),
        ] {
            assert!(has_column(conn, table, column), "{table}.{column} 应存在");
        }
    }

    #[test]
    fn concurrent_first_open_migrates_once() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-db-race-{}",
            crate::time_util::now_ts_nanos()
        ));
        let path = dir.join("projects.db");
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    barrier.wait();
                    let db = Db::open(&path).unwrap();
                    assert!(has_column(
                        &db.0.lock().unwrap(),
                        "projects",
                        "notify_git_update"
                    ));
                });
            }
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_creates_db_file_and_tables() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-test-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        let db_path = dir.join("projects.db");
        let db = Db::open(&db_path).expect("open db");
        assert!(db_path.exists(), "DB 文件应被创建");

        let conn = db.0.lock().unwrap();
        for table in [
            "projects",
            "tags",
            "project_tags",
            "custom_commands",
            "project_hooks",
            "project_hook_runs",
            "settings",
            "hidden_items",
            "ai_usage_log",
            "system_schedules",
            "chat_history",
            "chat_active_sessions",
            "notify_channels",
            "notify_log",
            "notify_state",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "表 {table} 应存在");
        }
        let (enabled, interval_minutes): (i64, i64) = conn
            .query_row(
                "SELECT enabled, interval_minutes FROM system_schedules WHERE id = 'git_update'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(enabled, 1);
        assert_eq!(interval_minutes, 10);

        // 迁移幂等:重复执行不报错
        migrations::run(&conn).expect("migrations idempotent");

        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_016_adds_project_notify_flags_default_off() {
        // v15 = 只升到 0.2.28 的库(016 尚未应用):那条项目行从来没有过 notify_* 列,
        // 也就不存在「用户设置过的值」,补列时的初始值就是产品默认值:关闭(TZD-236)。
        // 已跑过 016 的 0.2.29 库不在这里,它们的列与行值由 017 处理(见下两个用例)。
        let conn = conn_at_version_15();
        conn.execute(
            "INSERT INTO projects (path, name, description, created_at, updated_at)
             VALUES ('/repo/demo', 'demo', '', 1, 1)",
            [],
        )
        .unwrap();

        migrations::run(&conn).expect("存量库应升级到包含通知开关的版本");
        assert!(has_column(&conn, "projects", "notify_git_update"));
        assert!(has_column(&conn, "projects", "notify_wiki_update"));
        let (git_notify, wiki_notify): (bool, bool) = conn
            .query_row(
                "SELECT notify_git_update, notify_wiki_update FROM projects WHERE name = 'demo'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(!git_notify, "新补列的代码更新通知初始值应为关闭");
        assert!(!wiki_notify, "新补列的 Wiki 更新通知初始值应为关闭");
        migrations::run(&conn).expect("升级后再次启动仍应幂等");
    }

    #[test]
    fn migration_017_preserves_released_project_preferences() {
        let conn = conn_at_version_15();
        conn.execute_batch(include_str!("../../migrations/016_project_notify.sql"))
            .unwrap();
        conn.pragma_update(None, "user_version", 16).unwrap();
        let choices = [(false, false), (false, true), (true, false), (true, true)];
        for (git, wiki) in choices {
            let path = format!("/repo/{git}-{wiki}");
            conn.execute(
                "INSERT INTO projects (path, name, description, notify_git_update,
                 notify_wiki_update, created_at, updated_at) VALUES (?1, ?1, '', ?2, ?3, 1, 1)",
                rusqlite::params![path, git, wiki],
            )
            .unwrap();
        }

        migrations::run(&conn).unwrap();
        let stored: Vec<(bool, bool)> = conn
            .prepare("SELECT notify_git_update, notify_wiki_update FROM projects ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(stored, choices);
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            migrations::LATEST_VERSION
        );
    }

    #[test]
    fn migration_017_never_reverts_choices_after_upgrade() {
        // 017 只跑一次:已经到 17 的库里,用户手动打开的通知在下一次启动时必须保留。
        let conn = conn_at_version_15();
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN notify_git_update INTEGER NOT NULL DEFAULT 1;
             ALTER TABLE projects ADD COLUMN notify_wiki_update INTEGER NOT NULL DEFAULT 1;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO projects \
             (path, name, description, notify_git_update, notify_wiki_update, created_at, updated_at)
             VALUES ('/repo/chosen', 'chosen', '', 1, 0, 1, 1)",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 17).unwrap();

        migrations::run(&conn).expect("列已存在的库重启应幂等");
        let (git_notify, wiki_notify): (bool, bool) = conn
            .query_row(
                "SELECT notify_git_update, notify_wiki_update FROM projects WHERE name = 'chosen'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(git_notify, "升级后用户打开的通知不得被翻转");
        assert!(!wiki_notify, "升级后用户关闭的通知同样保持");
        migrations::run(&conn).expect("再次启动仍应幂等");
    }

    #[test]
    fn project_add_uses_off_initial_value_on_upgraded_schema() {
        // 列默认值停在 1 的库(0.2.29 就在这个状态,`ensure_column` 不会重建列):
        // 新建项目也必须以关闭为初始值,所以 `add` 走显式 0 而不是依赖列默认值。
        let conn = conn_at_version_15();
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN notify_git_update INTEGER NOT NULL DEFAULT 1;
             ALTER TABLE projects ADD COLUMN notify_wiki_update INTEGER NOT NULL DEFAULT 1;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 16).unwrap();
        migrations::run(&conn).expect("库应可用");

        let dir = std::env::temp_dir().to_string_lossy().to_string();
        let project = crate::commands::project::add(&conn, &dir, "fresh", "").unwrap();
        assert!(!project.notify_git_update, "新建项目的代码更新通知应为关闭");
        assert!(
            !project.notify_wiki_update,
            "新建项目的 Wiki 更新通知应为关闭"
        );
    }

    #[test]
    fn migration_016_recovers_from_interrupted_add_column() {
        // 两条 ADD COLUMN 之间中断:首列已落库,版本仍停在 15。
        // 整段 execute_batch 重跑会因 notify_git_update 已存在而报错,
        // 按列补齐必须只补缺的那一列并正常升到最新版本。
        let conn = conn_at_version_15();
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN notify_git_update INTEGER NOT NULL DEFAULT 1",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 15).unwrap();

        migrations::run(&conn).expect("半完成 016 应补齐缺失列而不是重复 ADD COLUMN");
        assert!(has_column(&conn, "projects", "notify_git_update"));
        assert!(has_column(&conn, "projects", "notify_wiki_update"));
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            migrations::LATEST_VERSION
        );
        migrations::run(&conn).expect("补齐后再启动仍应幂等");
    }

    #[test]
    fn migration_016_tolerates_complete_columns_at_v15() {
        // 第二列也写完但版本号没来得及更新(或库被旧版本回退):两列都在,
        // 重跑不得因「duplicate column name」panic。
        let conn = conn_at_version_15();
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN notify_git_update INTEGER NOT NULL DEFAULT 1;
             ALTER TABLE projects ADD COLUMN notify_wiki_update INTEGER NOT NULL DEFAULT 1;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 15).unwrap();

        migrations::run(&conn).expect("两列已存在时重跑应无冲突地升级到最新版本");
        assert!(has_column(&conn, "projects", "notify_git_update"));
        assert!(has_column(&conn, "projects", "notify_wiki_update"));
        migrations::run(&conn).expect("升级后再次启动仍应幂等");
    }

    #[test]
    fn migration_015_repairs_complete_interim_v14_state() {
        // 开发期 015 曾编号为 014:列已经全部写完,但版本停在 14。
        let conn = legacy_conn_at_version_13();
        conn.execute_batch(
            "ALTER TABLE report_history ADD COLUMN authors TEXT NOT NULL DEFAULT '';
             ALTER TABLE report_history ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE report_schedules ADD COLUMN authors TEXT NOT NULL DEFAULT '';
             ALTER TABLE report_schedules ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 14).unwrap();

        migrations::run(&conn).expect("完整中间态 014 应无冲突地升级到最新版本");
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            migrations::LATEST_VERSION
        );
        assert_report_author_columns(&conn);
        migrations::run(&conn).expect("升级后再次启动仍应幂等");
    }

    /// 停在「015 曾编号为 014」的中间态:user_version = 14、报告作者列已写入,
    /// 但已发布的 `014_notify_channel_options` 从未执行(notify_channels 缺 options 列)。
    /// 真实用户库就是这个状态(见 TZD-224)。
    fn conn_at_interim_v14_without_notify_options() -> Connection {
        let conn = legacy_conn_at_version_13();
        conn.execute_batch(
            "ALTER TABLE report_history ADD COLUMN authors TEXT NOT NULL DEFAULT '';
             ALTER TABLE report_history ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE report_schedules ADD COLUMN authors TEXT NOT NULL DEFAULT '';
             ALTER TABLE report_schedules ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 14).unwrap();
        conn
    }

    #[test]
    fn migration_014_repairs_interim_v14_without_notify_options() {
        // 根因:中间态 014(报告作者)把版本号推到 14 后,`if version < 14` 分支再也
        // 不会执行,014_notify_channel_options 永久被跳过 ⇒ 读取渠道列表时
        // list_channels 的 SELECT 里 options 列不存在,设置页报「通知渠道加载失败」。
        let conn = conn_at_interim_v14_without_notify_options();
        assert!(!has_column(&conn, "notify_channels", "options"));
        conn.execute(
            "INSERT INTO notify_channels (id, name, kind, webhook_url, secret, enabled, events,
                 created_at, updated_at)
             VALUES ('c1', 'demo', 'feishu', 'https://open.feishu.cn/open-apis/bot/v2/hook/abc', '', 1, '[]', 1, 1)",
            [],
        )
        .unwrap();

        migrations::run(&conn).expect("缺 options 列的库应被补齐而不是继续跳过 014");

        assert!(has_column(&conn, "notify_channels", "options"));
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            migrations::LATEST_VERSION
        );
        // 命令层回归:修复后 list_channels 必须能读到存量渠道(空 options)
        let channels = crate::commands::notify::list_channels(&conn).expect("渠道列表应可读取");
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].0.id, "c1");
        assert!(channels[0].0.options.is_empty());
        migrations::run(&conn).expect("补齐后再启动仍应幂等");
    }

    #[test]
    fn migration_014_repairs_v15_reported_by_tzd224() {
        // 真实上报库的状态:中间态之后又被 v0.2.28 推到 15(报告作者迁移),
        // options 依旧缺失 —— 只看版本号会认为「14 早就执行过」。
        let conn = conn_at_interim_v14_without_notify_options();
        conn.pragma_update(None, "user_version", 15).unwrap();

        migrations::run(&conn).expect("v15 且缺 options 列的库应被补齐");

        assert!(has_column(&conn, "notify_channels", "options"));
        assert!(has_column(&conn, "projects", "notify_git_update"));
        assert!(has_column(&conn, "projects", "notify_wiki_update"));
        assert_report_author_columns(&conn);
        crate::commands::notify::list_channels(&conn).expect("渠道列表应可读取");
        migrations::run(&conn).expect("补齐后再启动仍应幂等");
    }

    #[test]
    fn migration_013_recreates_missing_notify_tables_at_v15() {
        // 版本号被外部推到 15、而通知表整体缺失的库:启动不能因此失败,
        // 013 全是 IF NOT EXISTS,重跑安全;建表后 options 列也要补上。
        let conn = legacy_conn_at_version_13();
        conn.execute_batch(
            "DROP TABLE notify_channels; DROP TABLE notify_log; DROP TABLE notify_state;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 15).unwrap();

        migrations::run(&conn).expect("缺表的库应被补建而不是启动失败");

        for table in ["notify_channels", "notify_log", "notify_state"] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "表 {table} 应被补建");
        }
        assert!(has_column(&conn, "notify_channels", "options"));
        crate::commands::notify::list_channels(&conn).expect("渠道列表应可读取");
        migrations::run(&conn).expect("补齐后再启动仍应幂等");
    }

    #[test]
    fn migration_022_simplifies_hooks_and_preserves_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrations::run(&conn).unwrap();

        // 还原到 021 的扩展表结构并停在 user_version = 21。
        conn.execute_batch("DROP TABLE project_hooks;").unwrap();
        conn.execute_batch(include_str!("../../migrations/020_project_hooks.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../../migrations/021_hook_expansion.sql"))
            .unwrap();
        conn.execute_batch(
            "INSERT INTO projects (id, path, name, created_at, updated_at)
             VALUES (1, '/repo', 'demo', 1, 1);
             INSERT INTO project_hooks (
                 id, project_id, stage, kind, target_key, label,
                 on_failure, branch_filter, notify_on_failure, sort_order, created_at, updated_at
             ) VALUES (7, 1, 'commit', 'inlineCommand', 'pnpm lint', 'lint',
                       'continue', 'main', 1, 0, 1, 1);
             INSERT INTO notify_channels (
                 id, name, kind, webhook_url, events, created_at, updated_at
             ) VALUES ('c1', 'feishu', 'feishu', 'https://example.com/hook', '[\"hook_failure\",\"report\"]', 1, 1);",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 21).unwrap();

        migrations::run(&conn).expect("021 -> 022 升级成功");
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
            migrations::LATEST_VERSION
        );
        for removed in [
            "timeout_secs",
            "wait_mode",
            "on_failure",
            "branch_filter",
            "path_filter",
            "source_filter",
            "cwd_mode",
            "notify_on_failure",
        ] {
            assert!(!has_column(&conn, "project_hooks", removed), "列 {removed} 应已删除");
        }
        for kept in ["id", "target_key", "args", "action_config", "working_dir", "enabled", "sort_order"] {
            assert!(has_column(&conn, "project_hooks", kept), "列 {kept} 应保留");
        }
        let hooks = crate::commands::hook::store::list_hooks(&conn, 1).unwrap();
        assert_eq!(hooks.len(), 1);
        assert_eq!(hooks[0].label, "lint");
        let channels = crate::commands::notify::list_channels(&conn).unwrap();
        assert_eq!(channels[0].0.events, vec!["report".to_string()]);
        migrations::run(&conn).expect("重复执行保持幂等");
    }

    #[test]
    fn migration_notify_failure_degrades_instead_of_blocking_startup() {
        // TZD-227 人工决定:通知侧迁移失败降级 —— 应用照常启动(版本号继续推进),
        // 坏掉的通知 schema 由通知页自己报错。
        // 用同名 VIEW 占住 `notify_channels`:013 的 CREATE TABLE IF NOT EXISTS 会静默
        // 跳过,`ensure_column` 的 ALTER TABLE 作用在 VIEW 上必然失败。
        let conn = legacy_conn_at_version_13();
        conn.execute_batch(
            "DROP TABLE notify_channels;
             CREATE TABLE broken_channels (
                 id TEXT, name TEXT, kind TEXT, webhook_url TEXT, secret TEXT,
                 enabled INTEGER, events TEXT, created_at INTEGER, updated_at INTEGER
             );
             CREATE VIEW notify_channels AS SELECT * FROM broken_channels;",
        )
        .unwrap();

        migrations::run(&conn).expect("通知侧迁移失败不能让启动失败");

        // 版本号仍要推进到最新,否则每次启动都停在同一处
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            migrations::LATEST_VERSION
        );
        // 通知页拿到可定位的原始错误(前端把 message 带进 toast)
        let error = crate::commands::notify::list_channels(&conn)
            .expect_err("坏掉的通知 schema 应由通知页报错");
        assert!(
            error.to_string().contains("options"),
            "错误应指出缺列: {error}"
        );
        // 自愈每次启动都会重试一次,仍失败也不能挡住启动
        migrations::run(&conn).expect("降级后再次启动仍应成功");
    }

    #[test]
    fn notify_schema_state_reports_missing_table_and_column() {
        // 只读状态探针:空库、缺列、自愈完成三种形态都要给出可区分结论。
        let conn = Connection::open_in_memory().unwrap();
        assert!(
            migrations::notify_schema_state(&conn).is_err(),
            "空库不应报告就绪"
        );
        conn.execute_batch("CREATE TABLE notify_channels (id TEXT PRIMARY KEY)")
            .unwrap();
        let reason = migrations::notify_schema_state(&conn).expect_err("缺 options 列应报告不完整");
        assert!(reason.contains("options"), "原因应指出缺列: {reason}");

        migrations::run(&conn).expect("自愈应把缺列补上");
        assert!(
            migrations::notify_schema_state(&conn).is_ok(),
            "自愈后应报告就绪"
        );
    }

    #[test]
    fn notify_schema_rebuilds_even_at_latest_version() {
        // 版本号已到最新但通知表被外部破坏:自愈不按版本号判定,下次启动要能补建。
        let conn = conn_at_version_15();
        migrations::run(&conn).expect("升级到最新版本");
        assert!(migrations::notify_schema_state(&conn).is_ok());

        conn.execute_batch("DROP TABLE notify_channels;").unwrap();
        assert!(
            migrations::notify_schema_state(&conn).is_err(),
            "缺表应报告不完整"
        );

        migrations::run(&conn).expect("最新版本的库缺表时仍应自愈补建");
        assert!(migrations::notify_schema_state(&conn).is_ok());
        crate::commands::notify::list_channels(&conn).expect("补建后渠道列表应可读取");
    }

    #[test]
    fn migration_015_completes_partial_interim_v14_state() {
        // 迁移中途崩溃也可能只留下部分列;缺的列要继续补齐,已有的列不能重复添加。
        let conn = legacy_conn_at_version_13();
        conn.execute_batch(
            "ALTER TABLE report_history ADD COLUMN authors TEXT NOT NULL DEFAULT '';
             ALTER TABLE report_schedules ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 14).unwrap();

        migrations::run(&conn).expect("半完成中间态 014 应补齐缺失列");
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            migrations::LATEST_VERSION
        );
        assert_report_author_columns(&conn);
    }
}
