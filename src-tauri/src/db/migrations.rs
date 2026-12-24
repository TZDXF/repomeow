use rusqlite::{Connection, Transaction, TransactionBehavior};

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
/// 013 建表;014 的 `options` 列已并入下面的 `migrate_notify_schema`,**不要**
/// 再为 014 加一道 `if version < 14` 的版本门:开发期 015 曾短暂占用 014,走过
/// 该中间态的库 `user_version` 已经是 14,任何按版本号判断都会把它跳过(TZD-224)。
/// 014 的 SQL 文件保留给测试构造历史库状态,不再参与 `run()`。
const MIGRATION_013: &str = include_str!("../../migrations/013_notify_channels.sql");
const MIGRATION_019: &str = include_str!("../../migrations/019_workbench.sql");
const MIGRATION_020: &str = include_str!("../../migrations/020_project_hooks.sql");
const MIGRATION_021: &str = include_str!("../../migrations/021_hook_expansion.sql");
const MIGRATION_022: &str = include_str!("../../migrations/022_hook_simplify.sql");
const MIGRATION_023: &str = include_str!("../../migrations/023_schedule_workspace_ids.sql");

/// 当前 schema 版本(= 最新迁移编号)。测试与「老库升级」断言引用这个常量,
/// 新增迁移时只需改这里与下面的迁移块,不用逐个改测试里的裸数字。
pub const LATEST_VERSION: i64 = 23;

/// 015 曾在开发期短暂编号为 014,已应用该中间态的数据库会停在
/// `user_version=14`,但报告作者列已经存在。已发布的迁移文件不能改写,
/// 因此这里按列补齐而不是整段执行,避免重复 `ADD COLUMN` 让启动直接 panic。
fn ensure_column(conn: &Connection, table: &str, column: &str, definition: &str) -> AppResult<()> {
    add_column_once(
        conn,
        table,
        column,
        &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
    )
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
/// 013 全部是 `CREATE ... IF NOT EXISTS`,重复执行不会失败(`notify_channels` 表
/// 本身若缺失也能补建);014 按列补齐,`ensure_column` 只读 PRAGMA,列已存在时
/// 立即返回。两者都在 `001~012` 的版本门之后无条件执行,不能只挂在
/// `if version < 13/14` 的门里 —— 那正是被中间态绕过去的地方。
///
/// 失败语义(按人工决定降级):本函数返回 `Err` 不会让应用启动失败,`run()` 只记
/// 日志并继续推进版本号;坏掉的通知 schema 由通知页自己报错(前端会把后端的
/// `no such column: options` 之类原始错误带到 toast)。因此这里的注释不能写成
/// 「通知是旁路所以不会失败」——它确实会失败,只是失败被刻意吞掉。
///
/// 约定:今后任何以 notify 表为前置的迁移,第一条语句必须是
/// `notify_schema_state(conn).is_ok()` 断言,否则拒绝执行并报明确错误——
/// 降级只保证应用能启动,不代表后续迁移可以踩在残缺的 schema 上。
fn migrate_notify_schema(conn: &Connection) -> AppResult<()> {
    conn.execute_batch(MIGRATION_013)?;
    ensure_column(
        conn,
        "notify_channels",
        "options",
        "TEXT NOT NULL DEFAULT '{}'",
    )
}

/// 通知渠道 schema 是否可用:表存在且 `options` 列存在。
///
/// 只读 PRAGMA,不改数据。`run()` 用它把降级原因写进日志(而不是只写一句
/// 「自愈失败」);后续以 notify 表为前置的迁移也用它做前置断言。
pub(crate) fn notify_schema_state(conn: &Connection) -> Result<(), String> {
    let mut statement = conn
        .prepare("PRAGMA table_info(notify_channels)")
        .map_err(|error| format!("读取 notify_channels 结构失败: {error}"))?;
    let mut rows = statement
        .query([])
        .map_err(|error| format!("读取 notify_channels 结构失败: {error}"))?;
    let mut has_options = false;
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("读取 notify_channels 结构失败: {error}"))?
    {
        let column: String = row
            .get(1)
            .map_err(|error| format!("读取 notify_channels 列名失败: {error}"))?;
        if column == "options" {
            has_options = true;
        }
    }
    if has_options {
        Ok(())
    } else {
        Err("缺 notify_channels 表或 options 列".to_string())
    }
}

/// 按列补齐以支持中断后重试。新列默认关闭，已有列保留原值。
/// v0.2.29 的列默认开启，新增项目由 repository::add 显式写入关闭。
fn migrate_project_notify(conn: &Connection) -> AppResult<()> {
    for (column, definition) in [
        ("notify_git_update", "INTEGER NOT NULL DEFAULT 0"),
        ("notify_wiki_update", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "projects", column, definition)?;
    }
    Ok(())
}

/// 兼容旧版本在 ALTER 已提交、user_version 尚未更新时中断的库。
fn add_column_once(conn: &Connection, table: &str, column: &str, sql: &str) -> AppResult<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, column],
        |row| row.get(0),
    )?;
    if !exists {
        conn.execute_batch(sql)?;
    }
    Ok(())
}

/// 按 PRAGMA user_version 顺序应用迁移,保证幂等
pub fn run(conn: &Connection) -> AppResult<()> {
    // 先取得写锁再读版本，避免并发首启在等待期间拿到过期版本。
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    migrate(&tx)?;
    tx.commit()?;
    Ok(())
}

fn migrate(conn: &Connection) -> AppResult<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        conn.execute_batch(MIGRATION_001)?;
        conn.pragma_update(None, "user_version", 1)?;
    }
    if version < 2 {
        add_column_once(conn, "projects", "favorited_at", MIGRATION_002)?;
        conn.pragma_update(None, "user_version", 2)?;
    }
    if version < 3 {
        conn.execute_batch(MIGRATION_003)?;
        conn.pragma_update(None, "user_version", 3)?;
    }
    if version < 4 {
        add_column_once(conn, "git_accounts", "token_invalid", MIGRATION_004)?;
        conn.pragma_update(None, "user_version", 4)?;
    }
    if version < 5 {
        add_column_once(conn, "projects", "auto_pull", MIGRATION_005)?;
        conn.pragma_update(None, "user_version", 5)?;
    }
    if version < 6 {
        add_column_once(conn, "report_schedules", "tag_ids", MIGRATION_006)?;
        conn.pragma_update(None, "user_version", 6)?;
    }
    if version < 7 {
        add_column_once(conn, "report_schedules", "previous_day", MIGRATION_007)?;
        conn.pragma_update(None, "user_version", 7)?;
    }
    if version < 8 {
        add_column_once(conn, "projects", "wiki_auto_update", MIGRATION_008)?;
        conn.pragma_update(None, "user_version", 8)?;
    }
    if version < 9 {
        // 009 没有 IF NOT EXISTS，旧库可能仅完成了建表。
        if conn.table_exists(None, "ai_usage_log")? {
            conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_ai_usage_log_created_at ON ai_usage_log (created_at)")?;
        } else {
            conn.execute_batch(MIGRATION_009)?;
        }
        conn.pragma_update(None, "user_version", 9)?;
    }
    if version < 10 {
        add_column_once(conn, "ai_usage_log", "cached_tokens", MIGRATION_010)?;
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
    // 通知渠道的 schema 自愈(见 `migrate_notify_schema` 注释):不按版本号判定,
    // 且按人工决定降级 —— 失败只记日志并继续启动,通知页会显示具体错误。
    if let Err(error) = migrate_notify_schema(conn) {
        eprintln!("[db] 通知渠道 schema 自愈失败,已跳过(通知页会显示该错误): {error}");
    }
    // 自愈是否真的成功要读结构确认:失败被吞掉时至少把缺什么写进日志,且不漏成
    // 「看起来一切正常」。version 仍照实推进(既定降级),下次启动仍会重试自愈。
    if let Err(reason) = notify_schema_state(conn) {
        eprintln!(
            "[db] 通知渠道 schema 不完整({reason});版本号按既定降级继续推进,下次启动会重试自愈。任何以 notify 表为前置的迁移必须先断言 notify_schema_state(conn).is_ok()"
        );
    }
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
    if version < 16 {
        migrate_project_notify(conn)?;
        conn.pragma_update(None, "user_version", 16)?;
    }
    if version < 17 {
        // 017 保留已有通知偏好，仅推进版本号。
        conn.pragma_update(None, "user_version", 17)?;
    }
    // 最新一步用 LATEST_VERSION 而不是裸数字:新增迁移时只改常量与这块,
    // 也避免常量只在测试里被引用而变成 dead_code。
    if version < 20 {
        conn.execute_batch(include_str!("../../migrations/018_command_cards.sql"))?;
        conn.execute_batch(MIGRATION_019)?;
        conn.execute_batch(MIGRATION_020)?;
        conn.pragma_update(None, "user_version", 20)?;
    }
    if version < 21 {
        conn.execute_batch(MIGRATION_021)?;
        conn.pragma_update(None, "user_version", 21)?;
    }
    if version < 22 {
        conn.execute_batch(MIGRATION_022)?;
        conn.pragma_update(None, "user_version", 22)?;
    }
    if version < 23 {
        add_column_once(conn, "report_schedules", "workspace_ids", MIGRATION_023)?;
        conn.pragma_update(None, "user_version", LATEST_VERSION)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_legacy_migrations_keep_existing_data() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATION_001).unwrap();
        conn.execute_batch(MIGRATION_002).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute_batch(MIGRATION_009.split("CREATE INDEX").next().unwrap())
            .unwrap();
        conn.execute_batch("INSERT INTO ai_usage_log(created_at,task_type) VALUES(1,'test')")
            .unwrap();
        run(&conn).unwrap();
        run(&conn).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM ai_usage_log INDEXED BY idx_ai_usage_log_created_at",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn migration_failure_rolls_back_ddl_and_version_together() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE ai_usage_log(broken INTEGER)")
            .unwrap();
        assert!(run(&conn).is_err());
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(conn.prepare("SELECT * FROM projects").is_err());
    }
}
