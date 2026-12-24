use rusqlite::{params, Connection};
use tauri::{AppHandle, Emitter, State};

use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::PinnedCommand;

const KINDS: [&str; 6] = [
    "packageScript",
    "composeFile",
    "composeService",
    "composeAction",
    "customCommand",
    "javaBuild",
];

fn now() -> i64 {
    crate::time_util::now_system()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// NULL 尚未设置，空串表示明确重置：两者展示时都回退到命令默认值，
// 但导入旧版配置时不可覆盖 CLI 已经重置的字段。
const PIN_COLS: &str =
    "p.id, p.project_id, p.kind, p.target_key, p.label, p.command, p.cwd, p.created_at,
     c.icon, NULLIF(a.name,''), NULLIF(a.description,''), NULLIF(a.icon,''), a.sort_order, c.description";

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PinnedCommand> {
    Ok(PinnedCommand {
        id: r.get(0)?,
        project_id: r.get(1)?,
        kind: r.get(2)?,
        target_key: r.get(3)?,
        label: r.get(4)?,
        command: r.get(5)?,
        cwd: r.get(6)?,
        created_at: r.get(7)?,
        icon: r.get(8)?,
        card_name: r.get(9)?,
        card_description: r.get(10)?,
        card_icon: r.get(11)?,
        sort_order: r.get(12)?,
        description: r.get(13)?,
    })
}

/// 列出标记命令;project_id 为 None 时返回全部(托盘弹窗一次拉取)
pub fn list(conn: &Connection, project_id: Option<i64>) -> AppResult<Vec<PinnedCommand>> {
    let sql = format!(
        "SELECT {PIN_COLS} FROM pinned_commands p
         LEFT JOIN command_cards a ON a.pin_id=p.id
         LEFT JOIN custom_commands c
           ON p.kind = 'customCommand' AND c.project_id=p.project_id AND c.id = CAST(p.target_key AS INTEGER)
         {where} ORDER BY p.project_id, a.sort_order IS NULL, a.sort_order, p.created_at, p.id",
        where = if project_id.is_some() {
            "WHERE p.project_id = ?1"
        } else {
            ""
        },
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = match project_id {
        Some(id) => stmt.query_map(params![id], map_row)?,
        None => stmt.query_map([], map_row)?,
    };
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

#[allow(clippy::too_many_arguments)]
pub fn set_pinned(
    conn: &Connection,
    project_id: i64,
    kind: &str,
    target_key: &str,
    pinned: bool,
    label: &str,
    command: &str,
    cwd: Option<&str>,
) -> AppResult<()> {
    if !KINDS.contains(&kind) {
        return Err(AppError::coded(ErrorCode::PinTypeUnknown, kind.to_string()));
    }
    if target_key.is_empty() {
        return Err(AppError::coded(ErrorCode::PinKeyRequired, ""));
    }
    if pinned {
        if label.is_empty() || command.is_empty() {
            return Err(AppError::coded(ErrorCode::PinLabelCommandRequired, ""));
        }
        // 已存在时刷新快照(命令文本可能已变化),幂等
        conn.execute(
            "INSERT INTO pinned_commands (project_id, kind, target_key, label, command, cwd, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (project_id, kind, target_key)
             DO UPDATE SET label = ?4, command = ?5, cwd = ?6",
            params![project_id, kind, target_key, label, command, cwd, now()],
        )?;
    } else {
        conn.execute(
            "DELETE FROM pinned_commands WHERE project_id = ?1 AND kind = ?2 AND target_key = ?3",
            params![project_id, kind, target_key],
        )?;
    }
    Ok(())
}

#[derive(Debug, serde::Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum CardChange {
    Update {
        id: i64,
        name: Option<String>,
        description: Option<String>,
        icon: Option<String>,
    },
    Reset {
        id: i64,
    },
    Reorder {
        ids: Vec<i64>,
    },
}

fn invalid_card(message: &str) -> AppError {
    AppError::coded(ErrorCode::PinCardInvalid, message)
}

fn set_order(conn: &Connection, ids: &[i64]) -> AppResult<()> {
    let mut stmt = conn.prepare(
        "INSERT INTO command_cards(pin_id,sort_order) VALUES(?1,?2)
        ON CONFLICT(pin_id) DO UPDATE SET sort_order=excluded.sort_order",
    )?;
    for (index, id) in ids.iter().enumerate() {
        stmt.execute(params![id, index as i64])?;
    }
    Ok(())
}

/// GUI、CLI、问答统一入口。省略字段保留原值，空字符串清除单项覆盖。
pub fn change_card(conn: &mut Connection, project_id: i64, change: CardChange) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    match change {
        CardChange::Reorder { ids } => {
            let mut actual = list(&tx, Some(project_id))?
                .into_iter()
                .map(|p| p.id)
                .collect::<Vec<_>>();
            let mut expected = ids.clone();
            actual.sort_unstable();
            expected.sort_unstable();
            if ids.is_empty() || actual != expected {
                return Err(invalid_card("排序必须包含当前项目全部卡片 ID 且不能重复"));
            }
            set_order(&tx, &ids)?;
        }
        CardChange::Update {
            id,
            name,
            description,
            icon,
        } => {
            update_appearance(
                &tx,
                project_id,
                id,
                name.as_deref(),
                description.as_deref(),
                icon.as_deref(),
            )?;
        }
        CardChange::Reset { id } => {
            update_appearance(&tx, project_id, id, Some(""), Some(""), Some(""))?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn update_appearance(
    conn: &Connection,
    project_id: i64,
    id: i64,
    name: Option<&str>,
    description: Option<&str>,
    icon: Option<&str>,
) -> AppResult<()> {
    if name.is_none() && description.is_none() && icon.is_none() {
        return Err(invalid_card("至少提供一项卡片配置"));
    }
    let changed = conn.execute(
        "INSERT INTO command_cards(pin_id,name,description,icon)
         SELECT id,?3,?4,?5 FROM pinned_commands
         WHERE project_id=?1 AND id=?2
         ON CONFLICT(pin_id) DO UPDATE SET
           name=COALESCE(excluded.name,name),
           description=COALESCE(excluded.description,description),
           icon=COALESCE(excluded.icon,icon)",
        params![
            project_id,
            id,
            name.map(str::trim),
            description.map(str::trim),
            icon.map(str::trim)
        ],
    )?;
    if changed == 0 {
        return Err(invalid_card("当前项目中找不到这张卡片"));
    }
    Ok(())
}

#[derive(serde::Deserialize)]
pub struct LegacyCard {
    id: i64,
    name: Option<String>,
    description: Option<String>,
    icon: Option<String>,
}

// 旧版 WebView 的本地配置只补齐未配置项，不覆盖 CLI 已写入的配置。
fn import_cards(
    conn: &mut Connection,
    project_id: i64,
    cards: Vec<LegacyCard>,
    order: Vec<i64>,
) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = list(&tx, Some(project_id))?;
    for card in cards {
        tx.execute(
            "INSERT INTO command_cards(pin_id,name,description,icon)
          SELECT id,?3,?4,?5 FROM pinned_commands WHERE project_id=?1 AND id=?2
          ON CONFLICT(pin_id) DO UPDATE SET
            name=COALESCE(name,excluded.name),
            description=COALESCE(description,excluded.description),
            icon=COALESCE(icon,excluded.icon)",
            params![project_id, card.id, card.name, card.description, card.icon],
        )?;
    }
    if !order.is_empty() && current.iter().all(|p| p.sort_order.is_none()) {
        let ids = order
            .into_iter()
            .filter(|id| current.iter().any(|p| p.id == *id))
            .collect::<Vec<_>>();
        set_order(&tx, &ids)?;
    }
    tx.commit()?;
    Ok(())
}

#[tauri::command]
pub fn import_command_cards(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    cards: Vec<LegacyCard>,
    order: Vec<i64>,
) -> AppResult<()> {
    import_cards(&mut db.0.lock().unwrap(), project_id, cards, order)?;
    emit_changed(&app, project_id);
    Ok(())
}

#[tauri::command]
pub fn change_command_card(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    change: CardChange,
) -> AppResult<()> {
    change_card(&mut db.0.lock().unwrap(), project_id, change)?;
    emit_changed(&app, project_id);
    Ok(())
}

pub fn emit_changed(app: &AppHandle, project_id: i64) {
    let _ = app.emit(
        "projects://pins-changed",
        serde_json::json!({"projectId":project_id}),
    );
}

#[tauri::command]
pub fn list_pinned_commands(
    db: State<'_, Db>,
    project_id: Option<i64>,
) -> AppResult<Vec<PinnedCommand>> {
    let conn = db.0.lock().unwrap();
    list(&conn, project_id)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn set_pinned_command(
    app: AppHandle,
    db: State<'_, Db>,
    project_id: i64,
    kind: String,
    target_key: String,
    pinned: bool,
    label: Option<String>,
    command: Option<String>,
    cwd: Option<String>,
) -> AppResult<()> {
    {
        let conn = db.0.lock().unwrap();
        set_pinned(
            &conn,
            project_id,
            &kind,
            &target_key,
            pinned,
            label.as_deref().unwrap_or(""),
            command.as_deref().unwrap_or(""),
            cwd.as_deref(),
        )?;
    }
    // 托盘弹窗与主窗口是独立 Pinia 实例,广播标记变更让另一窗口同步刷新
    emit_changed(&app, project_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::project;
    use crate::db;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        conn
    }

    fn add_project(conn: &Connection) -> i64 {
        let dir = std::env::temp_dir().to_string_lossy().to_string();
        project::add(conn, &dir, "demo", "").unwrap().id
    }

    #[test]
    fn set_list_unset() {
        let conn = test_conn();
        let pid = add_project(&conn);

        set_pinned(
            &conn,
            pid,
            "packageScript",
            ".\ndev",
            true,
            "dev",
            "npm run dev",
            None,
        )
        .unwrap();
        set_pinned(
            &conn,
            pid,
            "composeService",
            "compose.yml\ndb",
            true,
            "db",
            "docker compose -f \"compose.yml\"",
            None,
        )
        .unwrap();
        // 重复标记幂等,且刷新快照
        set_pinned(
            &conn,
            pid,
            "packageScript",
            ".\ndev",
            true,
            "dev",
            "npm run dev",
            None,
        )
        .unwrap();

        let items = list(&conn, None).unwrap();
        assert_eq!(items.len(), 2);
        let items = list(&conn, Some(pid)).unwrap();
        assert_eq!(items.len(), 2);
        assert!(list(&conn, Some(pid + 1)).unwrap().is_empty());

        set_pinned(&conn, pid, "packageScript", ".\ndev", false, "", "", None).unwrap();
        let items = list(&conn, Some(pid)).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "composeService");
        // 取消不存在的标记不报错
        set_pinned(&conn, pid, "packageScript", ".\ndev", false, "", "", None).unwrap();
    }

    #[test]
    fn re_pin_refreshes_snapshot() {
        let conn = test_conn();
        let pid = add_project(&conn);

        set_pinned(
            &conn,
            pid,
            "packageScript",
            ".\ndev",
            true,
            "dev",
            "npm run dev",
            None,
        )
        .unwrap();
        // 同一 target 再次标记:不新增行,快照被刷新
        set_pinned(
            &conn,
            pid,
            "packageScript",
            ".\ndev",
            true,
            "dev-v2",
            "npm run dev2",
            Some("packages/web"),
        )
        .unwrap();

        let items = list(&conn, Some(pid)).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "dev-v2");
        assert_eq!(items[0].command, "npm run dev2");
        assert_eq!(items[0].cwd.as_deref(), Some("packages/web"));
    }

    #[test]
    fn rejects_bad_input() {
        let conn = test_conn();
        let pid = add_project(&conn);

        assert!(matches!(
            set_pinned(&conn, pid, "bogus", "x", true, "x", "x", None),
            Err(ref e) if e.is_code(ErrorCode::PinTypeUnknown)
        ));
        assert!(matches!(
            set_pinned(&conn, pid, "packageScript", "", true, "x", "x", None),
            Err(ref e) if e.is_code(ErrorCode::PinKeyRequired)
        ));
        assert!(matches!(
            set_pinned(&conn, pid, "packageScript", "x", true, "", "x", None),
            Err(ref e) if e.is_code(ErrorCode::PinLabelCommandRequired)
        ));
    }

    #[test]
    fn custom_command_pin_carries_icon() {
        use crate::commands::script;
        let conn = test_conn();
        let pid = add_project(&conn);

        let cmd = script::create_command(&conn, pid, "部署", "make deploy", "", "rocket").unwrap();
        set_pinned(
            &conn,
            pid,
            "customCommand",
            &cmd.id.to_string(),
            true,
            "部署",
            "make deploy",
            None,
        )
        .unwrap();
        set_pinned(
            &conn,
            pid,
            "packageScript",
            ".\ndev",
            true,
            "dev",
            "npm run dev",
            None,
        )
        .unwrap();

        let items = list(&conn, Some(pid)).unwrap();
        let custom = items.iter().find(|p| p.kind == "customCommand").unwrap();
        assert_eq!(custom.icon.as_deref(), Some("rocket"));
        // 非自定义命令没有图标
        let npm = items.iter().find(|p| p.kind == "packageScript").unwrap();
        assert_eq!(npm.icon, None);
    }

    #[test]
    fn cascades_on_project_delete() {
        let conn = test_conn();
        let pid = add_project(&conn);
        set_pinned(
            &conn,
            pid,
            "composeFile",
            "compose.yml",
            true,
            "compose.yml",
            "docker compose -f \"compose.yml\"",
            None,
        )
        .unwrap();

        conn.execute("DELETE FROM projects WHERE id = ?1", params![pid])
            .unwrap();
        assert!(list(&conn, Some(pid)).unwrap().is_empty());
    }
    #[test]
    fn upgrade_17_keeps_pins_and_merges_legacy_fields_after_cli_changes() {
        let mut conn = test_conn();
        let pid = add_project(&conn);
        conn.execute_batch("DROP TABLE command_cards; PRAGMA user_version=17;")
            .unwrap();
        set_pinned(
            &conn,
            pid,
            "packageScript",
            "dev",
            true,
            "dev",
            "pnpm dev",
            None,
        )
        .unwrap();
        db::init(&conn).unwrap();
        let id = list(&conn, Some(pid)).unwrap()[0].id;
        change_card(&mut conn, pid, CardChange::Reorder { ids: vec![id] }).unwrap();
        change_card(
            &mut conn,
            pid,
            CardChange::Update {
                id,
                name: Some("新名称".into()),
                description: None,
                icon: None,
            },
        )
        .unwrap();
        import_cards(
            &mut conn,
            pid,
            vec![LegacyCard {
                id,
                name: Some("旧名称".into()),
                description: None,
                icon: Some("rocket".into()),
            }],
            vec![],
        )
        .unwrap();
        db::init(&conn).unwrap();
        let cards = list(&conn, Some(pid)).unwrap();
        assert_eq!(cards[0].card_name.as_deref(), Some("新名称"));
        assert_eq!(cards[0].card_icon.as_deref(), Some("rocket"));
        assert_eq!(cards[0].sort_order, Some(0));
    }

    #[test]
    fn card_migration_and_edits_preserve_order_and_command() {
        let mut conn = test_conn();
        let pid = add_project(&conn);
        for key in ["dev", "build"] {
            set_pinned(&conn, pid, "packageScript", key, true, key, key, None).unwrap();
        }
        let pins = list(&conn, Some(pid)).unwrap();
        let (a, b) = (pins[0].id, pins[1].id);
        let legacy = || {
            vec![LegacyCard {
                id: a,
                name: Some("启动".into()),
                description: Some("开发".into()),
                icon: Some("rocket".into()),
            }]
        };
        import_cards(&mut conn, pid, legacy(), vec![b, a]).unwrap();
        let cards = list(&conn, Some(pid)).unwrap();
        assert_eq!(cards[1].card_name.as_deref(), Some("启动"));
        assert_eq!(cards[1].card_icon.as_deref(), Some("rocket"));
        let change = serde_json::from_value(
            serde_json::json!({"action":"update","id":a,"name":"预览","icon":""}),
        )
        .unwrap();
        change_card(&mut conn, pid, change).unwrap();
        import_cards(&mut conn, pid, legacy(), vec![a, b]).unwrap();
        let cards = list(&conn, Some(pid)).unwrap();
        assert_eq!(cards[1].id, a);
        assert_eq!(cards[1].card_name.as_deref(), Some("预览"));
        assert_eq!(cards[1].card_description.as_deref(), Some("开发"));
        assert!(cards[1].card_icon.is_none());
        assert_eq!(cards[1].command, "dev");
        change_card(&mut conn, pid, CardChange::Reset { id: a }).unwrap();
        let cards = list(&conn, Some(pid)).unwrap();
        assert_eq!(cards[1].id, a);
        assert!(cards[1].card_name.is_none() && cards[1].card_description.is_none());
        set_pinned(&conn, pid, "packageScript", "dev", false, "", "", None).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM command_cards WHERE pin_id=?1",
                [a],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn reorder_checks_entire_project_before_writing() {
        let mut conn = test_conn();
        let pid = add_project(&conn);
        for key in ["dev", "build"] {
            set_pinned(&conn, pid, "packageScript", key, true, key, key, None).unwrap();
        }
        let pins = list(&conn, Some(pid)).unwrap();
        let (a, b) = (pins[0].id, pins[1].id);
        change_card(&mut conn, pid, CardChange::Reorder { ids: vec![b, a] }).unwrap();
        for ids in [vec![a], vec![a, a], vec![a, 999]] {
            assert!(change_card(&mut conn, pid, CardChange::Reorder { ids }).is_err());
        }
        assert!(change_card(&mut conn, pid + 1, CardChange::Reset { id: a }).is_err());
        set_pinned(
            &conn,
            pid,
            "packageScript",
            "test",
            true,
            "test",
            "test",
            None,
        )
        .unwrap();
        let cards = list(&conn, Some(pid)).unwrap();
        assert_eq!((cards[0].id, cards[1].id), (b, a));
        assert_eq!(cards[2].label, "test");
    }
}
