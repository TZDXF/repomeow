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
    let result = execute_schedule(app, data_dir, schedule, fired_at, &mut task).await;
    match &result {
        Ok((_, partial)) => task.finish(
            if *partial {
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
    result.map(|(id, _)| id)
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
    app: &AppHandle,
    data_dir: &Path,
    schedule: &ReportSchedule,
    fired_at: chrono::DateTime<chrono::Local>,
    background_task: &mut BackgroundTask,
) -> AppResult<(i64, bool)> {
    eprintln!(
        "[scheduler] 触发任务({}) @ {}",
        schedule.report_type,
        crate::time_util::now_local().format("%Y-%m-%d %H:%M")
    );

    // 1. 按标签反查项目,与显式选择的 project_ids 取并集
    // (任一选中标签命中即纳入;新项目打上标签后自动生效,无需修改任务)
    let effective_project_ids: Vec<i64> = {
        let db = app.state::<crate::db::Db>();
        let conn = db.0.lock().unwrap();
        let tag_pids =
            crate::commands::report::tag_project_ids(&conn, &schedule.tag_ids).map_err(|e| {
                eprintln!("[scheduler] 按标签反查项目失败: {e}");
                e
            })?;
        let mut ids = schedule.project_ids.clone();
        for pid in tag_pids {
            if !ids.contains(&pid) {
                ids.push(pid);
            }
        }
        ids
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

    // 3. 读取提示词模板(按报告类型) + 语言(决定 schedule 兜底名 / 报告连词 / AI 输出语言)
    let language = load_language(data_dir);
    // schedule.name 为空时给个兜底展示名,沿界面语言;前端 UI 自己再 `s.name || t("reportSchedule.title")` 兜一次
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
    background_task.set_completed(1);

    // 4. 计算日期范围
    let today = fired_at.date_naive();
    let today_str = today.format("%Y-%m-%d").to_string();
    let (date_from, date_to) = if is_weekly {
        if schedule.weekly_workweek {
            // 工作周模式:工作周起始日(含前挂的调休周日)~ 今天
            // (chinese-days 缓存走 runtime_data_root,与持久化 data_dir 分开解析)
            let start = work_week_start(today, &workday::cache_root());
            (start.format("%Y-%m-%d").to_string(), today_str.clone())
        } else {
            // 自定义模式:本周 weekly_start_weekday 日 ~ 今天(起始日晚于今天时取上周对应日)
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
        // 日报按任务配置取前一天(次日生成,覆盖全天)或当天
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

    // 5. 解析作者过滤并逐项目拉取提交("指定作者"模式按 name+email 精确匹配)
    let filter =
        crate::commands::report::parse_author_filter(&schedule.author_mode, &schedule.authors)
            .map_err(|error| {
                eprintln!("[scheduler] {schedule_name}: 作者模式非法: {error}");
                error
            })?;
    let db_state = app.state::<crate::db::Db>();
    let hook_projects = load_schedule_hook_projects(&db_state, &effective_project_ids)?;
    for project in &hook_projects {
        let ctx = schedule_report_hook_context(project, "before_report", &schedule_name);
        if let Err(error) = crate::commands::hook::runner::run_pre_stage_hooks(app, &ctx).await {
            eprintln!(
                "[scheduler] {schedule_name}: 项目 {}({}) 报告前置 Hook 失败,中止本次报告: {error}",
                project.id, project.name
            );
            return Err(error);
        }
    }
    let groups = crate::commands::ai::collect_report_groups(
        &db_state,
        &effective_project_ids,
        &date_from,
        &date_to,
        &filter,
        schedule.split_by_author,
        // 定时任务与改动前一致:单个项目读不到提交就跳过,不让整次触发失败
        true,
    )
    .await?;

    if groups.is_empty() {
        eprintln!("[scheduler] {schedule_name}: 无提交记录,跳过");
        // 不写历史、不更新 last_run_at，等待下次触发
        return Err(AppError::coded(ErrorCode::SchedulerNoCommits, ""));
    }
    background_task.set_completed(2);

    // 6-7. 逐份生成:分作者模式下每位作者一份正文;某一份失败不丢弃其它已生成的报告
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
    background_task.set_completed(3);

    if generated.is_empty() {
        // 全部失败:不写历史、不更新 last_run_at(与改动前一致)
        return Err(AppError::coded(
            ErrorCode::ReportTaskFailed,
            failures.join("; "),
        ));
    }

    // 8. 逐份事务落库(报告历史 + 提交明细 + 用量)。单份失败只丢那一份。
    let mut saved: Vec<(i64, Option<crate::models::GitAuthor>, String, Vec<String>)> = Vec::new();
    let mut save_errors: Vec<String> = Vec::new();
    for report in &generated {
        let project_names: Vec<String> = report
            .commit_data
            .iter()
            .map(|project| project.project_name.clone())
            .collect();
        match save_schedule_report(
            &db_state,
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
        // 一份都没落下:不更新 last_run_at(与改动前一致)
        return Err(AppError::coded(
            ErrorCode::ReportTaskFailed,
            save_errors.join("; "),
        ));
    }

    // 9. 更新 last_run_at(整次触发只更新一次);失败时清理本次已提交的历史并保留原始错误
    let mark_failed = {
        let db = app.state::<crate::db::Db>();
        let conn = db.0.lock().unwrap();
        match mark_last_run(&conn, &schedule.id, fired_at.timestamp()) {
            Ok(()) => None,
            Err(mark_err) => {
                for (history_id, ..) in &saved {
                    match delete_report_history_row(&conn, *history_id) {
                        Ok(()) => eprintln!(
                            "[scheduler] 清理孤儿历史成功: history_id={history_id}, schedule_id={}",
                            schedule.id
                        ),
                        Err(cleanup_err) => eprintln!(
                            "[scheduler] 清理孤儿历史失败: history_id={history_id}, cleanup_err={cleanup_err}; 保留原始 mark_last_run 错误继续上抛"
                        ),
                    }
                }
                Some(mark_err)
            }
        }
    };
    if let Some(mark_err) = mark_failed {
        return Err(mark_err);
    }
    background_task.set_completed(4);

    // 10-11. 逐份通知前端与通知渠道:分作者 N 人 → N 条历史 + N 次渠道投递
    let mut delivery = DeliverySummary::default();
    let mut first_history_id: Option<i64> = None;
    for (history_id, author, result, project_names) in saved {
        if first_history_id.is_none() {
            first_history_id = Some(history_id);
        }
        let payload = ReportGeneratedPayload {
            schedule_name: schedule_name.clone(),
            history_id,
            date_from: date_from.clone(),
            date_to: date_to.clone(),
        };
        if let Err(e) = app.emit("report://generated", payload) {
            eprintln!("[scheduler] 发送前端通知失败: {e}");
        }
        // 分作者时在既有 schedule_name 后缀上作者,不改通知模块的消息格式
        let notify_name = match author.as_ref().map(crate::commands::report::author_label) {
            Some(label) if !label.is_empty() => format!("{schedule_name} · {label}"),
            _ => schedule_name.clone(),
        };
        match crate::commands::notify::notify_report(
            app,
            &notify_name,
            &range_label,
            &project_names,
            &result,
        )
        .await
        {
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
        crate::commands::hook::runner::spawn_stage_hooks_with_context(app, ctx);
    }
    background_task.set_delivery(delivery_outcome(&delivery));
    Ok((
        first_history_id.unwrap_or_default(),
        !failures.is_empty() || !save_errors.is_empty(),
    ))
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
