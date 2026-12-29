//! 调度执行:标记上次运行时间,执行一次定时任务(拉提交 → 调 AI → 落库 → emit)。
//! 「指定作者」模式的定时任务在开启分作者后一次触发产出多份报告(每位作者一份),
//! 每份各自落库、各自推送通知渠道;单份失败不丢弃其它作者的报告。
use std::collections::HashSet;
use std::path::Path;

use chrono::Datelike;
use tauri::{AppHandle, Emitter, Manager};

use crate::background_task::{BackgroundTask, TaskOutcome};
use crate::commands::notify::DeliverySummary;
use crate::commands::report::{ReportGeneratedPayload, ReportSchedule};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::GitCommitInfo;
use crate::workday;

use super::calendar::{daily_report_date, work_week_start};
use super::config::{
    build_report_prompt, call_ai, default_prompt, default_schedule_name, load_ai_config,
    load_language, load_report_prompt,
};
/// 更新 last_run_at,并要求恰好命中一个定时任务。
/// 调用方传入 AppHandle 托管的数据库连接,避免使用独立连接。
pub fn mark_last_run(
    conn: &rusqlite::Connection,
    schedule_id: &str,
    fired_at: i64,
) -> AppResult<()> {
    let updated = conn.execute(
        "UPDATE report_schedules SET last_run_at = ?1 WHERE id = ?2",
        rusqlite::params![fired_at, schedule_id],
    )?;
    if updated != 1 {
        return Err(AppError::coded(
            ErrorCode::DbError,
            format!(
                "scheduler: last_run_at update missing schedule_id={schedule_id} updated={updated}"
            ),
        ));
    }
    Ok(())
}

/// 删除指定 report_history 行;关联的 report_commits 由外键级联删除。
/// 未命中恰好一行时返回错误。
pub fn delete_report_history_row(conn: &rusqlite::Connection, history_id: i64) -> AppResult<()> {
    let deleted = conn.execute(
        "DELETE FROM report_history WHERE id = ?1",
        rusqlite::params![history_id],
    )?;
    if deleted != 1 {
        return Err(AppError::coded(
            ErrorCode::DbError,
            format!(
                "scheduler: orphan report_history cleanup failed id={history_id} deleted={deleted}"
            ),
        ));
    }
    Ok(())
}

// ── schedule execution ─────────────────────────────────────────────────

/// 定时任务生成的一份报告(分作者时一位作者一份)。
pub(crate) struct GeneratedScheduleReport {
    pub(crate) author: Option<crate::models::GitAuthor>,
    /// 该份报告覆盖的项目(项目 id / 名称 / 描述 / 提交,落库与推送都用这份快照)
    pub(crate) commit_data: Vec<crate::commands::ai::ReportProjectCommits>,
    pub(crate) result: String,
    pub(crate) usage: Option<crate::ai::sdk::TokenUsage>,
    pub(crate) duration_ms: i64,
}

/// 逐份调用 AI 生成正文:某一位作者失败只记录,不影响其它已生成的报告。
///
/// AI 调用通过闭包注入,便于在单测里用 stub 覆盖「分作者下某一份失败」这条路径,
/// 不必构造 `AppHandle`。
#[allow(clippy::type_complexity)]
pub(crate) async fn generate_schedule_reports<'a, F>(
    groups: Vec<crate::commands::ai::ReportGroup>,
    schedule_name: &str,
    range_label: &str,
    language: &str,
    mut ai: F,
) -> (Vec<GeneratedScheduleReport>, Vec<String>)
where
    F: FnMut(
        String,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = AppResult<crate::ai::sdk::ChatOutput>> + Send + 'a>,
    >,
{
    let mut generated: Vec<GeneratedScheduleReport> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for group in groups {
        let prompt_data: Vec<(String, String, Vec<GitCommitInfo>)> = group
            .commit_data
            .iter()
            .map(|project| {
                (
                    project.project_name.clone(),
                    project.project_description.clone(),
                    project.commits.clone(),
                )
            })
            .collect();
        let user_prompt = build_report_prompt(&prompt_data, range_label, language);
        let author_label = group
            .author
            .as_ref()
            .map(crate::commands::report::author_label)
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| schedule_name.to_string());
        let ai_started = std::time::Instant::now();
        match ai(user_prompt).await {
            Ok(output) => generated.push(GeneratedScheduleReport {
                author: group.author,
                commit_data: group.commit_data,
                result: output.text,
                usage: output.usage,
                duration_ms: ai_started.elapsed().as_millis() as i64,
            }),
            Err(error) => {
                eprintln!("[scheduler] {schedule_name}({author_label}): AI 调用失败: {error}");
                failures.push(format!("{author_label}: {error}"));
            }
        }
    }
    (generated, failures)
}

/// 单份报告落库(报告历史 + 提交明细 + 用量),同一个事务。
/// 供 `fire_schedule` 逐份调用;测试可直接用内存库验证分作者落库语义。
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_schedule_report(
    db: &crate::db::Db,
    schedule: &ReportSchedule,
    report: &GeneratedScheduleReport,
    date_from: &str,
    date_to: &str,
    range_label: &str,
    language: &str,
    ai_model: &str,
    schedule_name: &str,
) -> AppResult<i64> {
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    let now = crate::time_util::now_ts();
    let project_ids: Vec<i64> = report
        .commit_data
        .iter()
        .filter_map(|project| project.project_id)
        .collect();
    let ids_json = serde_json::to_string(&project_ids).unwrap_or_default();
    let authors: Vec<crate::models::GitAuthor> = report.author.iter().cloned().collect();
    let authors_json = crate::commands::report::authors_to_json(&authors);
    tx.execute(
        "INSERT INTO report_history (project_ids, date_from, date_to, range_label, author_mode, authors, split_by_author, language, period_type, result, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![
            ids_json,
            date_from,
            date_to,
            range_label,
            &schedule.author_mode,
            authors_json,
            (schedule.split_by_author && report.author.is_some()) as i64,
            language,
            schedule.report_type,
            &report.result,
            now,
        ],
    )?;
    let report_id = tx.last_insert_rowid();
    for project in &report.commit_data {
        let commits_json = serde_json::to_string(&project.commits).unwrap_or_default();
        tx.execute(
            "INSERT INTO report_commits (report_id, project_id, project_name, project_description, commit_data)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                report_id,
                project.project_id,
                project.project_name,
                project.project_description,
                commits_json,
            ],
        )?;
    }
    // 用量日志与报告同事务落库;记录失败仅记日志,不影响报告保存
    let usage_record = crate::models::AiUsageRecord {
        task_type: "report".to_string(),
        model: ai_model.to_string(),
        input_tokens: report.usage.as_ref().and_then(|usage| usage.input_tokens),
        output_tokens: report.usage.as_ref().and_then(|usage| usage.output_tokens),
        total_tokens: report.usage.as_ref().and_then(|usage| usage.total_tokens),
        duration_ms: Some(report.duration_ms),
        cached_tokens: report.usage.as_ref().and_then(|usage| usage.cached_tokens),
    };
    if let Err(e) = crate::commands::usage::insert_usage_row(&tx, &usage_record, now) {
        eprintln!("[scheduler] {schedule_name}: 用量日志写入失败: {e}");
    }
    tx.commit()?;
    Ok(report_id)
}

/// 执行一次定时任务:拉取提交 → 调 AI → 写报告历史 → 更新运行时间 → emit 事件。
/// 成功返回报告历史 id;任何失败以 Err 返回。
///
/// 报告历史和提交明细在同一事务中写入。更新运行时间失败时尝试删除已写入的
/// 报告历史,并保留原始更新错误;只有运行时间更新成功后才发送前端事件。
/// 一次调度触发的完整结果(供无头 CLI schedule-run 返回;GUI fire_schedule 取首份 id)。
#[derive(Debug, Clone)]
pub(crate) struct ScheduleFireResult {
    pub(crate) history_ids: Vec<i64>,
    pub(crate) date_from: String,
    pub(crate) date_to: String,
    pub(crate) range_label: String,
    pub(crate) partial: bool,
    pub(crate) notification_sent: usize,
    pub(crate) notification_failed: usize,
}

pub(crate) async fn fire_schedule(
    app: &AppHandle,
    data_dir: &Path,
    schedule: &ReportSchedule,
    fired_at: chrono::DateTime<chrono::Local>,
) -> AppResult<i64> {
    let task_label = if schedule.name.is_empty() {
        schedule.report_type.clone()
    } else {
        schedule.name.clone()
    };
    let mut task = BackgroundTask::new(app, "report", task_label, 4);
    let db = app.state::<crate::db::Db>();
    let result = execute_schedule(
        &db,
        data_dir,
        schedule,
        fired_at,
        Some(app),
        Some(&mut task),
    )
    .await;
    match &result {
        Ok(res) => task.finish(
            if res.partial {
                TaskOutcome::Partial
            } else {
                TaskOutcome::Succeeded
            },
            None,
        ),
        Err(error) => task.finish(
            if error.code_enum() == ErrorCode::SchedulerNoCommits {
                TaskOutcome::Skipped
            } else {
                TaskOutcome::Failed
            },
            Some(error.code()),
        ),
    }
    result.map(|res| res.history_ids.first().copied().unwrap_or_default())
}

/// 无窗口无头立即执行调度:与 GUI fire_schedule 共用日期口径、动态范围、Hook 与通知链路,
/// 但不创建桌面 BackgroundTask / PTY Hook;前端事件在桌面运行时经非拉起 IPC 补发。
pub(crate) async fn fire_schedule_headless(
    db: &crate::db::Db,
    data_dir: &Path,
    schedule: &ReportSchedule,
    fired_at: chrono::DateTime<chrono::Local>,
) -> AppResult<ScheduleFireResult> {
    execute_schedule(db, data_dir, schedule, fired_at, None, None).await
}

fn set_progress(task: &mut Option<&mut BackgroundTask>, completed: usize) {
    if let Some(task) = task.as_mut() {
        task.set_completed(completed);
    }
}

#[derive(Debug, Clone)]
struct ScheduleHookProject {
    id: i64,
    path: String,
    name: String,
}

fn deduplicated_project_ids(project_ids: &[i64]) -> Vec<i64> {
    let mut seen = HashSet::new();
    project_ids
        .iter()
        .copied()
        .filter(|id| *id > 0 && seen.insert(*id))
        .collect()
}

fn load_schedule_hook_projects(
    db: &crate::db::Db,
    project_ids: &[i64],
) -> AppResult<Vec<ScheduleHookProject>> {
    let conn = db.0.lock().unwrap();
    let mut stmt =
        conn.prepare("SELECT path, name FROM projects WHERE id = ?1 AND archived_at IS NULL")?;
    let mut projects = Vec::new();
    for id in deduplicated_project_ids(project_ids) {
        match stmt.query_row(rusqlite::params![id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) {
            Ok((path, name)) => projects.push(ScheduleHookProject { id, path, name }),
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(projects)
}

fn schedule_report_hook_context(
    project: &ScheduleHookProject,
    stage: &str,
    schedule_name: &str,
) -> crate::models::HookTriggerContext {
    crate::models::HookTriggerContext {
        project_id: project.id,
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        work_dir: Some(crate::path_util::clean_str(&project.path)),
        branch: None,
        trigger_source: "automatic".to_string(),
        stage: stage.to_string(),
        old_head: None,
        new_head: None,
        changed_files: Vec::new(),
        wiki_updated_pages: Vec::new(),
        report_schedule_name: Some(schedule_name.to_string()),
    }
}

fn delivery_outcome(summary: &DeliverySummary) -> Option<TaskOutcome> {
    match (summary.sent, summary.failed) {
        (0, 0) => None,
        (_, 0) => Some(TaskOutcome::Succeeded),
        (0, _) => Some(TaskOutcome::Failed),
        _ => Some(TaskOutcome::Partial),
    }
}

async fn execute_schedule(
    db: &crate::db::Db,
    data_dir: &Path,
    schedule: &ReportSchedule,
    fired_at: chrono::DateTime<chrono::Local>,
    desktop_app: Option<&AppHandle>,
    mut background_task: Option<&mut BackgroundTask>,
) -> AppResult<ScheduleFireResult> {
    eprintln!(
        "[scheduler] 触发任务({}) @ {}",
        schedule.report_type,
        crate::time_util::now_local().format("%Y-%m-%d %H:%M")
    );

    // 1. 固定项目与动态标签/工作空间成员取并集;每次执行实时反查,新加入成员自动生效。
    let effective_project_ids: Vec<i64> = {
        let conn = db.0.lock().unwrap();
        crate::commands::report::resolve_schedule_project_ids(
            &conn,
            &schedule.project_ids,
            &schedule.tag_ids,
            &schedule.workspace_ids,
        )
        .map_err(|e| {
            eprintln!("[scheduler] 按标签/工作空间反查项目失败: {e}");
            e
        })?
    };

    // 2. 读取 AI 配置(三项任意一项缺失即拒绝执行)
    let ai_config = load_ai_config(data_dir);
    if ai_config.ai_base_url.is_empty() {
        eprintln!("[scheduler] AI 接口地址未配置,跳过生成");
        return Err(AppError::coded(ErrorCode::AiNotConfigured, "base_url"));
    }
    if ai_config.ai_api_key.is_empty() {
        eprintln!("[scheduler] AI API Key 未配置,跳过生成");
        return Err(AppError::coded(ErrorCode::AiNotConfigured, "api_key"));
    }
    if ai_config.ai_model.is_empty() {
        eprintln!("[scheduler] AI 模型未配置,跳过生成");
        return Err(AppError::coded(ErrorCode::AiNotConfigured, "model"));
    }

    // 3. 读取提示词模板 + 语言
    let language = load_language(data_dir);
    let is_weekly = schedule.report_type == "weekly";
    let default_name = default_schedule_name(is_weekly, &language);
    let schedule_name = if schedule.name.is_empty() {
        default_name.to_string()
    } else {
        schedule.name.clone()
    };

    let custom_prompt = load_report_prompt(data_dir, &schedule.report_type);
    let system_prompt = if custom_prompt.trim().is_empty() {
        default_prompt(&schedule.report_type).to_string()
    } else {
        custom_prompt
    };
    let system_prompt = if language == "zh-CN" {
        format!("{system_prompt}\n\nRespond in 中文.")
    } else {
        format!("{system_prompt}\n\nRespond in English.")
    };
    set_progress(&mut background_task, 1);

    // 4. 计算日期范围
    let today = fired_at.date_naive();
    let today_str = today.format("%Y-%m-%d").to_string();
    let (date_from, date_to) = if is_weekly {
        if schedule.weekly_workweek {
            let start = work_week_start(today, &workday::cache_root());
            (start.format("%Y-%m-%d").to_string(), today_str.clone())
        } else {
            let monday =
                today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
            let offset = schedule.weekly_start_weekday.clamp(1, 7) - 1;
            let mut start = monday + chrono::Duration::days(offset as i64);
            if start > today {
                start -= chrono::Duration::days(7);
            }
            (start.format("%Y-%m-%d").to_string(), today_str.clone())
        }
    } else {
        let report_date = daily_report_date(today, schedule.previous_day);
        let date = report_date.format("%Y-%m-%d").to_string();
        (date.clone(), date)
    };
    let range_label = if date_from == date_to {
        date_from.clone()
    } else if language == "zh-CN" {
        format!("{date_from} 至 {date_to}")
    } else {
        format!("{date_from} ~ {date_to}")
    };

    // 5. 解析作者过滤并逐项目拉取提交
    let filter =
        crate::commands::report::parse_author_filter(&schedule.author_mode, &schedule.authors)
            .map_err(|error| {
                eprintln!("[scheduler] {schedule_name}: 作者模式非法: {error}");
                error
            })?;
    let hook_projects = load_schedule_hook_projects(db, &effective_project_ids)?;
    for project in &hook_projects {
        let ctx = schedule_report_hook_context(project, "before_report", &schedule_name);
        let hook_result = match desktop_app {
            Some(app) => crate::commands::hook::runner::run_pre_stage_hooks(app, &ctx).await,
            None => {
                crate::commands::hook::runner::run_pre_stage_hooks_headless(db, data_dir, &ctx)
                    .await
            }
        };
        if let Err(error) = hook_result {
            eprintln!(
                "[scheduler] {schedule_name}: 项目 {}({}) 报告前置 Hook 失败,中止本次报告: {error}",
                project.id, project.name
            );
            return Err(error);
        }
    }
    let groups = crate::commands::ai::collect_report_groups(
        db,
        &effective_project_ids,
        &date_from,
        &date_to,
        &filter,
        schedule.split_by_author,
        true,
    )
    .await?;

    if groups.is_empty() {
        eprintln!("[scheduler] {schedule_name}: 无提交记录,跳过");
        return Err(AppError::coded(ErrorCode::SchedulerNoCommits, ""));
    }
    set_progress(&mut background_task, 2);

    // 6-7. 逐份生成
    let (generated, failures) = {
        let ai_config = ai_config.clone();
        let system_prompt = system_prompt.clone();
        generate_schedule_reports(groups, &schedule_name, &range_label, &language, |prompt| {
            let config = ai_config.clone();
            let prompt_system = system_prompt.clone();
            Box::pin(async move { call_ai(&config, &prompt_system, &prompt).await })
        })
        .await
    };
    set_progress(&mut background_task, 3);

    if generated.is_empty() {
        return Err(AppError::coded(
            ErrorCode::ReportTaskFailed,
            failures.join("; "),
        ));
    }

    // 8. 逐份事务落库
    let mut saved: Vec<(i64, Option<crate::models::GitAuthor>, String, Vec<String>)> = Vec::new();
    let mut save_errors: Vec<String> = Vec::new();
    for report in &generated {
        let project_names: Vec<String> = report
            .commit_data
            .iter()
            .map(|project| project.project_name.clone())
            .collect();
        match save_schedule_report(
            db,
            schedule,
            report,
            &date_from,
            &date_to,
            &range_label,
            &language,
            &ai_config.ai_model,
            &schedule_name,
        ) {
            Ok(history_id) => saved.push((
                history_id,
                report.author.clone(),
                report.result.clone(),
                project_names,
            )),
            Err(error) => {
                eprintln!("[scheduler] {schedule_name}: 报告落库失败: {error}");
                save_errors.push(error.to_string());
            }
        }
    }

    if saved.is_empty() {
        return Err(AppError::coded(
            ErrorCode::ReportTaskFailed,
            save_errors.join("; "),
        ));
    }

    // 9. 更新 last_run_at
    let mark_failed = {
        let conn = db.0.lock().unwrap();
        match mark_last_run(&conn, &schedule.id, fired_at.timestamp()) {
            Ok(()) => None,
            Err(mark_err) => {
                for (history_id, ..) in &saved {
                    if let Err(cleanup_err) = delete_report_history_row(&conn, *history_id) {
                        eprintln!(
                            "[scheduler] 清理孤儿历史失败: history_id={history_id}, cleanup_err={cleanup_err}; 保留原始 mark_last_run 错误继续上抛"
                        );
                    }
                }
                Some(mark_err)
            }
        }
    };
    if let Some(mark_err) = mark_failed {
        return Err(mark_err);
    }
    set_progress(&mut background_task, 4);

    // 10-11. 通知前端与通知渠道 + report_after Hook
    let mut delivery = DeliverySummary::default();
    let mut history_ids: Vec<i64> = Vec::with_capacity(saved.len());
    for (history_id, author, result, project_names) in saved {
        history_ids.push(history_id);
        let payload = ReportGeneratedPayload {
            schedule_name: schedule_name.clone(),
            history_id,
            date_from: date_from.clone(),
            date_to: date_to.clone(),
        };
        match desktop_app {
            Some(app) => {
                if let Err(e) = app.emit("report://generated", payload) {
                    eprintln!("[scheduler] 发送前端通知失败: {e}");
                }
            }
            None => {
                let value = serde_json::to_value(&payload).unwrap_or_default();
                if let Err(error) =
                    crate::cli::desktop_bridge::try_emit_desktop_event("report://generated", value)
                        .await
                {
                    eprintln!("[scheduler] 补发桌面报告事件失败: {}", error.message);
                }
            }
        }
        let notify_name = match author.as_ref().map(crate::commands::report::author_label) {
            Some(label) if !label.is_empty() => format!("{schedule_name} · {label}"),
            _ => schedule_name.clone(),
        };
        let notify_result = match desktop_app {
            Some(app) => {
                crate::commands::notify::notify_report(
                    app,
                    &notify_name,
                    &range_label,
                    &project_names,
                    &result,
                )
                .await
            }
            None => {
                crate::commands::notify::notify_report_for_db(
                    db,
                    data_dir,
                    &notify_name,
                    &range_label,
                    &project_names,
                    &result,
                )
                .await
            }
        };
        match notify_result {
            Ok(summary) => {
                delivery.sent += summary.sent;
                delivery.failed += summary.failed;
            }
            Err(error) => {
                eprintln!("[notify] 报告通知派发失败: {error}");
                delivery.failed += 1;
            }
        }
        eprintln!("[scheduler] {schedule_name}: 报告已生成 (id={history_id})");
    }
    for project in &hook_projects {
        let ctx = schedule_report_hook_context(project, "report_after", &schedule_name);
        match desktop_app {
            Some(app) => {
                crate::commands::hook::runner::spawn_stage_hooks_with_context(app, ctx);
            }
            None => {
                match crate::commands::hook::runner::run_stage_hooks_headless(db, data_dir, &ctx)
                    .await
                {
                    Ok(outcome) if outcome.failed == 0 => {}
                    Ok(outcome) => eprintln!(
                        "[scheduler] report_after Hook 部分失败: {}",
                        outcome.failures.join("; ")
                    ),
                    Err(error) => eprintln!("[scheduler] report_after Hook 执行失败: {error}"),
                }
            }
        }
    }
    if let Some(task) = background_task {
        task.set_delivery(delivery_outcome(&delivery));
    }
    Ok(ScheduleFireResult {
        history_ids,
        date_from,
        date_to,
        range_label,
        partial: !failures.is_empty() || !save_errors.is_empty(),
        notification_sent: delivery.sent,
        notification_failed: delivery.failed,
    })
}

#[cfg(test)]
mod task_tests {
    use super::*;

    #[test]
    fn schedule_hook_project_ids_dedup_preserve_order_and_skip_invalid() {
        assert_eq!(
            deduplicated_project_ids(&[3, 1, 3, 0, -2, 2, 1]),
            vec![3, 1, 2]
        );
    }

    #[test]
    fn schedule_report_hook_context_carries_schedule_and_automatic_source() {
        let project = ScheduleHookProject {
            id: 5,
            path: "/tmp/project".to_string(),
            name: "项目五".to_string(),
        };
        let ctx = schedule_report_hook_context(&project, "before_report", "日报");
        assert_eq!(ctx.project_id, 5);
        assert_eq!(
            ctx.work_dir,
            Some(crate::path_util::clean_str("/tmp/project"))
        );
        assert_eq!(ctx.trigger_source, "automatic");
        assert_eq!(ctx.stage, "before_report");
        assert_eq!(ctx.report_schedule_name.as_deref(), Some("日报"));
    }

    #[test]
    fn delivery_distinguishes_unsubscribed_failed_and_partial() {
        for (sent, failed, expected) in [
            (0, 0, None),
            (2, 0, Some(TaskOutcome::Succeeded)),
            (0, 2, Some(TaskOutcome::Failed)),
            (1, 1, Some(TaskOutcome::Partial)),
        ] {
            assert_eq!(
                delivery_outcome(&DeliverySummary { sent, failed }),
                expected
            );
        }
    }
}
