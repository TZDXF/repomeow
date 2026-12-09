use rusqlite::Connection;

use crate::error::AppResult;

const MIGRATION_001: &str = include_str!("../../migrations/001_init.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_favorite.sql");
const MIGRATION_003: &str = include_str!("../../migrations/003_pinned_commands.sql");
const MIGRATION_004: &str = include_str!("../../migrations/004_git_account_token_invalid.sql");
const MIGRATION_005: &str = include_str!("../../migrations/005_auto_pull.sql");
const MIGRATION_006: &str = include_str!("../../migrations/006_schedule_tag_ids.sql");
const MIGRATION_007: &str = include_str!("../../migrations/007_daily_previous_day.sql");
const MIGRATION_008: &str = include_str!("../../migrations/008_wiki_auto_update.sql");
const MIGRATION_009: &str = include_str!("../../migrations/009_ai_usage_log.sql");
const MIGRATION_010: &str = include_str!("../../migrations/010_ai_usage_cached_tokens.sql");
const MIGRATION_011: &str = include_str!("../../migrations/011_system_schedules.sql");
const MIGRATION_012: &str = include_str!("../../migrations/012_chat_history.sql");
const MIGRATION_013: &str = include_str!("../../migrations/013_notify_channels.sql");

/// 当前 schema 版本(= 最新迁移编号)。测试与「老库升级」断言引用这个常量,
/// 新增迁移时只需改这里与下面的迁移块,不用逐个改测试里的裸数字。
pub const LATEST_VERSION: i64 = 16;

/// 015 曾在开发期短暂编号为 014,已应用该中间态的数据库会停在
/// `user_version=14`,但报告作者列已经存在。已发布的迁移文件不能改写,
/// 因此这里按列补齐而不是整段执行,避免重复 `ADD COLUMN` 让启动直接 panic。
fn ensure_column(conn: &Connection, table: &str, column: &str, definition: &str) -> AppResult<()> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let existing: String = row.get(1)?;
        if existing == column {
            return Ok(());
        }
    }

    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {definition}"
    ))?;
    Ok(())
}

fn migrate_report_authors(conn: &Connection) -> AppResult<()> {
    for (table, column, definition) in [
        ("report_history", "authors", "TEXT NOT NULL DEFAULT ''"),
        (
            "report_history",
            "split_by_author",
            "INTEGER NOT NULL DEFAULT 0",
        ),
        ("report_schedules", "authors", "TEXT NOT NULL DEFAULT ''"),
        (
            "report_schedules",
            "split_by_author",
            "INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        ensure_column(conn, table, column, definition)?;
    }
    Ok(())
}

/// 通知渠道的 schema 自愈:013 建表 + 014 的 `options` 列都不按版本号判定。
///
/// 根因(TZD-224):报告作者迁移在开发期曾短暂占用 014 编号(后被改名 015),
/// 走过该中间态的库会把 `user_version` 推到 14,而 `014_notify_channel_options`
/// 一次都没执行过。此后 `if version < 14` 永远为假,`options` 列就永久缺失,
/// `list_channels` 的 SELECT 直接报 `no such column: options`,设置页只能显示
/// 「通知渠道加载失败」。只看版本号的迁移序列无法自我修复这种情况。
///
/// 013 全部是 `CREATE ... IF NOT EXISTS`,重跑安全(`notify_channels` 表本身若缺失
/// 也能补建);014 按列补齐,`ensure_column` 只读 PRAGMA,列已存在时立即返回。
/// 两者都在 `001~012` 的版本门之后无条件执行,不能只挂在 `if version < 13/14`
/// 的门里 —— 那正是被中间态绕过去的地方。
fn migrate_notify_schema(conn: &Connection) -> AppResult<()> {
    conn.execute_batch(MIGRATION_013)?;
    ensure_column(
        conn,
        "notify_channels",
        "options",
        "TEXT NOT NULL DEFAULT '{}'",
    )
}

/// 016 还没随任何 Release 发出去,但仍按 015 的口径用 `ensure_column` 应用:
/// 两条 `ADD COLUMN` 之间崩溃会留下「首列已存在、版本仍停在 15」的库,
/// 整段 `execute_batch` 重跑会因首列 dup 而启动失败。
fn migrate_project_notify(conn: &Connection) -> AppResult<()> {
    for (column, definition) in [
        ("notify_git_update", "INTEGER NOT NULL DEFAULT 1"),
        ("notify_wiki_update", "INTEGER NOT NULL DEFAULT 1"),
    ] {
        ensure_column(conn, "projects", column, definition)?;
    }
    Ok(())
}

/// 按 PRAGMA user_version 顺序应用迁移,保证幂等
pub fn run(conn: &Connection) -> AppResult<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        conn.execute_batch(MIGRATION_001)?;
        conn.pragma_update(None, "user_version", 1)?;
    }
    if version < 2 {
        conn.execute_batch(MIGRATION_002)?;
        conn.pragma_update(None, "user_version", 2)?;
    }
    if version < 3 {
        conn.execute_batch(MIGRATION_003)?;
        conn.pragma_update(None, "user_version", 3)?;
    }
    if version < 4 {
        conn.execute_batch(MIGRATION_004)?;
        conn.pragma_update(None, "user_version", 4)?;
    }
    if version < 5 {
        conn.execute_batch(MIGRATION_005)?;
        conn.pragma_update(None, "user_version", 5)?;
    }
    if version < 6 {
        conn.execute_batch(MIGRATION_006)?;
        conn.pragma_update(None, "user_version", 6)?;
    }
    if version < 7 {
        conn.execute_batch(MIGRATION_007)?;
        conn.pragma_update(None, "user_version", 7)?;
    }
    if version < 8 {
        conn.execute_batch(MIGRATION_008)?;
        conn.pragma_update(None, "user_version", 8)?;
    }
    if version < 9 {
        conn.execute_batch(MIGRATION_009)?;
        conn.pragma_update(None, "user_version", 9)?;
    }
    if version < 10 {
        conn.execute_batch(MIGRATION_010)?;
        conn.pragma_update(None, "user_version", 10)?;
    }
    if version < 11 {
        conn.execute_batch(MIGRATION_011)?;
        conn.pragma_update(None, "user_version", 11)?;
    }
    if version < 12 {
        conn.execute_batch(MIGRATION_012)?;
        conn.pragma_update(None, "user_version", 12)?;
    }
    // 通知渠道的 schema 自愈(见 `migrate_notify_schema` 注释):不按版本号判定。
    migrate_notify_schema(conn)?;
    if version < 13 {
        conn.pragma_update(None, "user_version", 13)?;
    }
    if version < 14 {
        conn.pragma_update(None, "user_version", 14)?;
    }
    if version < 15 {
        migrate_report_authors(conn)?;
        conn.pragma_update(None, "user_version", 15)?;
    }
    if version < LATEST_VERSION {
        migrate_project_notify(conn)?;
        conn.pragma_update(None, "user_version", LATEST_VERSION)?;
    }
    Ok(())
}
