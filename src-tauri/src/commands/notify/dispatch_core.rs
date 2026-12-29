//! 不依赖 AppHandle / 窗口的通知发送核心,供无头调度(CLI schedule-run)直接投递并写投递日志。

use super::{
    insert_log, list_channels, report_message, send_message, DeliverySummary, NotifyChannel,
    NotifyMessage, EVENT_REPORT,
};
use crate::db::Db;
use crate::error::AppResult;

/// 与 notify::dispatch 同语义,但显式传入数据库连接(不读取 Tauri State)。
pub(crate) async fn dispatch_for_db(
    db: &Db,
    event: &str,
    message: NotifyMessage,
) -> AppResult<DeliverySummary> {
    let channels: Vec<NotifyChannel> = {
        let conn = db.0.lock().unwrap();
        list_channels(&conn)?
            .into_iter()
            .map(|(channel, _, _)| channel)
            .filter(|channel| channel.enabled && channel.events.iter().any(|item| item == event))
            .collect()
    };
    let mut sent = 0;
    for channel in &channels {
        let result = send_message(channel, &message).await;
        if result.ok {
            sent += 1;
        } else {
            eprintln!(
                "[notify] 渠道「{}」投递失败({event}): {}",
                channel.name, result.detail
            );
        }
        let conn = db.0.lock().unwrap();
        if let Err(error) = insert_log(&conn, channel, event, &result) {
            eprintln!("[notify] 投递记录写入失败: {error}");
        }
    }
    Ok(DeliverySummary {
        sent,
        failed: channels.len() - sent,
    })
}

pub(crate) async fn notify_report_for_db(
    db: &Db,
    data_dir: &std::path::Path,
    schedule_name: &str,
    range_label: &str,
    project_names: &[String],
    result: &str,
) -> AppResult<DeliverySummary> {
    let language = crate::scheduler::load_language(data_dir);
    let message = report_message(&language, schedule_name, range_label, project_names, result);
    dispatch_for_db(db, EVENT_REPORT, message).await
}
