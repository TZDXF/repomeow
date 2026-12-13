//! All real quit paths converge at ExitRequested. Never block the UI thread on
//! a native dialog or on process-tree termination.
use crate::{app_data_dir, service, tray};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};
static APPROVED: AtomicBool = AtomicBool::new(false);
static PENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn request(app: &tauri::AppHandle, api: tauri::ExitRequestApi) {
    if APPROVED.load(Ordering::Acquire) {
        return;
    }
    api.prevent_exit();
    if PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let en = tray::read_setting_string(&app, "language").as_deref() == Some("en-US");
        match confirm(&app, en) {
            Ok(true) => {
                APPROVED.store(true, Ordering::Release);
                app.exit(0);
            }
            Ok(false) => {}
            Err(error) => {
                let title = if en {
                    "Could not verify running commands. Exit cancelled."
                } else {
                    "未能确认命令运行状态，已取消退出。"
                };
                app.dialog()
                    .message(format!("{title}\n{error}"))
                    .blocking_show();
            }
        }
        PENDING.store(false, Ordering::Release);
    });
}
fn confirm(app: &tauri::AppHandle, en: bool) -> crate::error::AppResult<bool> {
    let root = app_data_dir(app)?;
    let running = service::list(&root, None)?
        .into_iter()
        .filter(service::is_active)
        .collect::<Vec<_>>();
    if running.is_empty() {
        return Ok(true);
    }
    let count = running.len();
    let (title, keep, stop, cancel) = if en {
        (
            format!("{count} commands running. Keep them running after quitting RepoMeow?"),
            "Keep running and quit",
            "Stop all and quit",
            "Cancel",
        )
    } else {
        (
            format!("有 {count} 个命令正在运行。退出喵库后是否保留运行？"),
            "保留运行并退出",
            "停止全部并退出",
            "取消",
        )
    };
    let mut lines = vec![title];
    for e in running.iter().take(10) {
        let source = e.history.last().map_or("—", |h| h.source.as_str());
        let label = e
            .label
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect::<String>();
        lines.push(format!("{} · {label} ({source})", e.project_name));
    }
    if count > 10 {
        lines.push(format!("… +{}", count - 10));
    }
    let answer = app
        .dialog()
        .message(lines.join("\n"))
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            keep.into(),
            stop.into(),
            cancel.into(),
        ))
        .blocking_show_with_result();
    match decision(answer, keep, stop) {
        Decision::Keep => return Ok(true),
        Decision::Cancel => return Ok(false),
        Decision::Stop => {}
    }
    for entry in running {
        service::stop_generation(&root, entry.id, Some(entry.generation))?;
    }
    if service::list(&root, None)?.iter().any(service::is_active) {
        return Err(crate::error::AppError::coded(
            crate::error::ErrorCode::ServiceConflict,
            "Running commands changed",
        ));
    }
    Ok(true)
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Keep,
    Stop,
    Cancel,
}
fn decision(answer: MessageDialogResult, keep: &str, stop: &str) -> Decision {
    match answer {
        MessageDialogResult::Yes => Decision::Keep,
        MessageDialogResult::No => Decision::Stop,
        MessageDialogResult::Custom(s) if s == keep => Decision::Keep,
        MessageDialogResult::Custom(s) if s == stop => Decision::Stop,
        _ => Decision::Cancel,
    }
}
#[test]
fn only_explicit_stop_can_terminate_commands() {
    use MessageDialogResult::*;
    let choose = |result| decision(result, "保留", "停止");
    assert_eq!(choose(Custom("保留".into())), Decision::Keep);
    assert_eq!(choose(Custom("停止".into())), Decision::Stop);
    assert_eq!(choose(Cancel), Decision::Cancel);
    assert_eq!(choose(Custom("unknown".into())), Decision::Cancel);
}
