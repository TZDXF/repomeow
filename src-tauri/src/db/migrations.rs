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
const MIGRATION_014: &str = include_str!("../../migrations/014_notify_channel_options.sql");
const MIGRATION_015: &str = include_str!("../../migrations/015_report_authors.sql");

/// 当前 schema 版本(= 最新迁移编号)。测试与「老库升级」断言引用这个常量,
/// 新增迁移时只需改这里与下面的迁移块,不用逐个改测试里的裸数字。
pub const LATEST_VERSION: i64 = 15;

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
    if version < 13 {
        conn.execute_batch(MIGRATION_013)?;
        conn.pragma_update(None, "user_version", 13)?;
    }
    if version < 14 {
        conn.execute_batch(MIGRATION_014)?;
        conn.pragma_update(None, "user_version", 14)?;
    }
    if version < LATEST_VERSION {
        conn.execute_batch(MIGRATION_015)?;
        conn.pragma_update(None, "user_version", LATEST_VERSION)?;
    }
    Ok(())
}
