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
/// 013 建表;014 的 `options` 列已并入下面的 `migrate_notify_schema`,**不要**
/// 再为 014 加一道 `if version < 14` 的版本门:开发期 015 曾短暂占用 014,走过
/// 该中间态的库 `user_version` 已经是 14,任何按版本号判断都会把它跳过(TZD-224)。
/// 014 的 SQL 文件保留给测试构造历史库状态,不再参与 `run()`。
const MIGRATION_013: &str = include_str!("../../migrations/013_notify_channels.sql");

/// 当前 schema 版本(= 最新迁移编号)。测试与「老库升级」断言引用这个常量,
/// 新增迁移时只需改这里与下面的迁移块,不用逐个改测试里的裸数字。
pub const LATEST_VERSION: i64 = 17;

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

/// 016 的按列补齐步骤(`ensure_column`),同时承担 TZD-236 之后的初始值定义。
///
/// 历史与两处刻意的差异,只在这里解释:
/// - `migrations/016_project_notify.sql` 已随 **v0.2.29** 发布,按仓库规则**不再修改**,
///   所以它里面仍写着 `DEFAULT 1`、文件头仍是发布时的 `in development` —— 那是发布事实
///   的记录,不是当前运行期的取值。运行时(新库)的初始值以本函数的定义为准。
/// - 已跑过 016 的库(0.2.29 的 `user_version=16`):`ensure_column` 见到列已存在就直接
///   返回,既不改列默认值也不改存量行;那批「发布默认值 1」由 017
///   (`migrate_project_notify_default_off`)一次性改回 0。
/// - 已升级库里的**新建项目**由 `project::repository::add` 显式写入 0,不依赖列默认值。
///
/// 仍然逐列补齐而不是整段 `execute_batch`:两条 `ADD COLUMN` 之间崩溃会留下
/// 「首列已存在、版本仍停在 15」的库,重跑整段会因首列 dup 而启动失败。
fn migrate_project_notify(conn: &Connection) -> AppResult<()> {
    for (column, definition) in [
        ("notify_git_update", "INTEGER NOT NULL DEFAULT 0"),
        ("notify_wiki_update", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "projects", column, definition)?;
    }
    Ok(())
}

/// 017:把 016 随 v0.2.29 发布时写下的「默认开启」一次性改回关闭(TZD-236)。
///
/// 016 的 `DEFAULT 1` 在升级时把**所有存量项目**都填成了 1 —— 那是发布时的默认值,
/// 不是用户的选择。用户随后明确要求「代码通知 / Wiki 通知默认全部关闭」,而只改
/// DDL 初始值对 0.2.29 用户无效(两列已经存在,`ensure_column` 直接返回),所以这里
/// 用一次版本门把这批行改回 0。
///
/// 只跑一次(`version < 17`):之后用户在任何界面上保存的选择都不会再被批量改写。
/// 代价是 0.2.29 发布后、本版本之前**主动打开过**通知的项目也会被改回关闭 —— 这个
/// 窗口只有一次发布间隔,且开关本身已修好,重新开启只需一次点击。
///
/// 幂等:重跑只是再写一次 0;库里没有项目行时是空操作。
fn migrate_project_notify_default_off(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "UPDATE projects SET notify_git_update = 0, notify_wiki_update = 0 \
         WHERE notify_git_update != 0 OR notify_wiki_update != 0",
        [],
    )?;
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
    // 最新一步用 LATEST_VERSION 而不是裸数字:新增迁移时只改常量与这块,
    // 也避免常量只在测试里被引用而变成 dead_code。
    if version < LATEST_VERSION {
        migrate_project_notify_default_off(conn)?;
        conn.pragma_update(None, "user_version", LATEST_VERSION)?;
    }
    Ok(())
}
