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
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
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
    fn migration_016_adds_project_notify_flags_default_on() {
        // 存量项目行:升级后默认仍推送(不因新列而被静默掉通知)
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
        assert!(git_notify, "存量项目的代码更新通知应为默认开启");
        assert!(wiki_notify, "存量项目的 Wiki 更新通知应为默认开启");
        migrations::run(&conn).expect("升级后再次启动仍应幂等");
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
