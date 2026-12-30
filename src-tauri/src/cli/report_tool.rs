use serde_json::{json, Value};

use crate::commands::ai::{cli_generate_and_save_reports, GenerateAndSaveReportRequest};
use crate::commands::report::parse_author_spec;

use super::types::GenerateReportInput;
use super::util::{
    data_root_or_default, open_db, read_stdin_limited, require_project_id, resolve_project_id,
    truncate_text, ToolFailure, REPORT_STDIN_MAX_BYTES,
};
use crate::path_util::clean_str;
use std::io::Read;
use std::path::{Path, PathBuf};

pub(super) const SCHEDULE_STDIN_MAX_BYTES: usize = 64 * 1024;
const PREVIEW_DEFAULT_MAX_BYTES: usize = 4 * 1024;

#[derive(Debug, clap::Args)]
#[group(required = true, multiple = false)]
pub(super) struct ReportBody {
    /// 直接传入 Markdown 正文
    #[arg(long)]
    content: Option<String>,
    /// 从 UTF-8 文件读取正文
    #[arg(long)]
    file: Option<PathBuf>,
    /// 从标准输入读取 UTF-8 正文直到 EOF
    #[arg(long)]
    stdin: bool,
}

impl ReportBody {
    pub(super) fn load(&mut self) -> Result<(), ToolFailure> {
        if self.stdin {
            self.content = Some(read_stdin_limited(REPORT_STDIN_MAX_BYTES)?);
        } else {
            let raw = if let Some(path) = &self.file {
                let metadata = std::fs::metadata(path).map_err(|e| {
                    ToolFailure::new("report_read_failed", "读取 UTF-8 报告正文失败")
                        .with_detail(e.to_string())
                })?;
                if metadata.len() > REPORT_STDIN_MAX_BYTES as u64 {
                    return Err(ToolFailure::new(
                        "invalid_arguments",
                        format!("报告文件超过 {} 字节(8 MiB)上限", REPORT_STDIN_MAX_BYTES),
                    ));
                }
                let file = std::fs::File::open(path).map_err(|e| {
                    ToolFailure::new("report_read_failed", "打开报告正文文件失败")
                        .with_detail(e.to_string())
                })?;
                let mut buf = String::new();
                file.take(REPORT_STDIN_MAX_BYTES as u64 + 1)
                    .read_to_string(&mut buf)
                    .map_err(|e| {
                        if e.kind() == std::io::ErrorKind::InvalidData {
                            ToolFailure::new("invalid_arguments", "报告正文文件不是合法 UTF-8")
                        } else {
                            ToolFailure::new("report_read_failed", "读取 UTF-8 报告正文失败")
                                .with_detail(e.to_string())
                        }
                    })?;
                if buf.len() > REPORT_STDIN_MAX_BYTES {
                    return Err(ToolFailure::new(
                        "invalid_arguments",
                        "报告文件超过 8 MiB 上限",
                    ));
                }
                Ok(buf)
            } else {
                Ok(self.content.take().unwrap_or_default())
            }?;
            self.content = Some(raw);
        }
        self.text().map(|_| ())
    }

    pub(super) fn text(&self) -> Result<&str, ToolFailure> {
        let raw = self.content.as_deref().unwrap_or_default();
        let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        if text.trim().is_empty() {
            return Err(ToolFailure::new("invalid_arguments", "报告正文不能为空"));
        }
        Ok(text)
    }
}

struct PreparedReport {
    data_root: PathBuf,
    db: crate::db::Db,
    request: GenerateAndSaveReportRequest,
}

pub(super) async fn create_report_impl(
    input: GenerateReportInput,
    body: &str,
    no_notify: bool,
) -> Result<Value, ToolFailure> {
    let PreparedReport {
        data_root,
        db,
        request: r,
    } = prepare_report(input, None)?;
    let valid_date = |date: &str| {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|d| d.to_string() == date)
    };
    if !valid_date(&r.date_from) || !valid_date(&r.date_to) || r.date_from > r.date_to {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "日期须为 YYYY-MM-DD，起始日期不能晚于结束日期",
        ));
    }
    // 短事务提交 + 释放连接互斥锁后,才允许进入 IPC / HTTP 通知阶段。
    let detail = {
        let conn = db.0.lock().unwrap();
        let id = crate::commands::report::save_report_history_impl(
            None,
            &conn,
            &r.project_ids,
            &r.date_from,
            &r.date_to,
            &r.range_label,
            &r.author_mode,
            &r.authors,
            r.split_by_author,
            &r.language,
            &r.period_type,
            body,
            &[],
        )
        .map_err(|e| ToolFailure::from_app("保存报告失败", e))?;
        crate::commands::report::get_report_history_impl(&conn, id)
            .map_err(|e| ToolFailure::from_app("读取新建报告失败", e))?
    };
    let id = detail.item.id;
    // ShortTransactionOnly 的 revision 默认在 dispatch 前发布一次;提交后再发布一次并补发
    // report://generated,确保 GUI 不会只读到提交前的空快照(后者刷新不依赖 revision 时机)。
    if let Err(error) = crate::data_sync::publish_write_intent(&data_root, &["report"]) {
        eprintln!("[report] 发布后报告 revision 失败: {error}");
    }
    let desktop_notified = crate::cli::desktop_bridge::notify_report_generated(
        id,
        &detail.item.date_from,
        &detail.item.date_to,
    )
    .await
    .unwrap_or(false);
    let notify = if no_notify {
        empty_notify_summary()
    } else {
        deliver_saved_report_notify(&db, &detail, false).await
    };
    Ok(report_write_json(
        id,
        &detail.item.range_label,
        desktop_notified,
        notify,
    ))
}

fn empty_notify_summary() -> Value {
    json!({"attempted": 0, "sent": 0, "failed": 0})
}

/// 与调度报告一致的 report 事件通知:复用 `report_message` 与 `dispatch_for_db`,
/// 仅筛选 enabled 且 events 含 `report` 的渠道,投递结果落 notify_log,失败不回滚报告。
/// 调用前必须已释放 SQLite 连接锁与全局 CLI 写锁。
async fn deliver_saved_report_notify(
    db: &crate::db::Db,
    detail: &crate::commands::report::ReportHistoryDetail,
    updated: bool,
) -> Value {
    let kind = if detail.item.period_type == "weekly" {
        "周报"
    } else {
        "日报"
    };
    let kind_en = if detail.item.period_type == "weekly" {
        "weekly report"
    } else {
        "daily report"
    };
    let schedule_name = if detail.item.language == "en-US" {
        if updated {
            format!("Manual update · {kind_en}")
        } else {
            format!("Manual report · {kind_en}")
        }
    } else if updated {
        format!("手动更新{kind}")
    } else {
        format!("手动录入{kind}")
    };
    let message = crate::commands::notify::report_message(
        &detail.item.language,
        &schedule_name,
        &detail.item.range_label,
        &detail.item.project_names,
        &detail.result,
    );
    match crate::commands::notify::dispatch_for_db(
        db,
        crate::commands::notify::EVENT_REPORT,
        message,
    )
    .await
    {
        Ok(summary) => {
            json!({"attempted": summary.sent + summary.failed, "sent": summary.sent, "failed": summary.failed})
        }
        Err(error) => {
            eprintln!("[notify] 报告通知派发失败: {error}");
            empty_notify_summary()
        }
    }
}

fn report_write_json(id: i64, range_label: &str, desktop_notified: bool, notify: Value) -> Value {
    let failed = notify["failed"].as_u64().unwrap_or(0);
    let mut payload = json!({
        "historyId": id,
        "rangeLabel": range_label,
        "desktopNotified": desktop_notified,
        "notify": notify,
    });
    if failed > 0 {
        payload["message"] = json!(
            "报告已保存到历史记录，但部分通知渠道投递失败(详见 notify log)；请勿重复创建报告"
        );
    }
    payload
}

pub(super) async fn update_report_impl(
    id: i64,
    body: &str,
    notify: bool,
) -> Result<Value, ToolFailure> {
    update_report_impl_in(id, body, None, notify).await
}

pub(super) async fn update_report_impl_in(
    id: i64,
    body: &str,
    data_root: Option<&Path>,
    notify: bool,
) -> Result<Value, ToolFailure> {
    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let detail = {
        let conn = db.0.lock().unwrap();
        let updated = crate::commands::report::update_report_history_impl(&conn, id, body)
            .map_err(|e| ToolFailure::from_app("更新报告失败", e))?;
        if !updated {
            return Err(ToolFailure::new("report_not_found", "报告不存在"));
        }
        crate::commands::report::get_report_history_impl(&conn, id)
            .map_err(|e| ToolFailure::from_app("读取报告详情失败", e))?
    };
    // 数据库更新已提交并释放连接锁;桌面不在运行或通知失败均不回滚,用 desktopNotified 标明。
    if let Err(error) = crate::data_sync::publish_write_intent(&root, &["report"]) {
        eprintln!("[report] 发布后报告 revision 失败: {error}");
    }
    let desktop_notified = crate::cli::desktop_bridge::notify_report_generated(
        id,
        &detail.item.date_from,
        &detail.item.date_to,
    )
    .await
    .unwrap_or(false);
    let notify_summary = if notify {
        deliver_saved_report_notify(&db, &detail, true).await
    } else {
        empty_notify_summary()
    };
    let mut payload = report_write_json(
        id,
        &detail.item.range_label,
        desktop_notified,
        notify_summary,
    );
    payload["updated"] = json!(true);
    Ok(payload)
}

// ── 报告生成 ──────────────────────────────────────────────────────────

fn prepare_report(
    input: GenerateReportInput,
    data_root: Option<&Path>,
) -> Result<PreparedReport, ToolFailure> {
    let period_type = match input.period_type.trim() {
        "daily" => "daily",
        "weekly" => "weekly",
        _ => {
            return Err(ToolFailure::new(
                "invalid_period_type",
                "periodType 必须是 daily 或 weekly",
            ))
        }
    };
    if input.project_directories.is_empty() {
        return Err(ToolFailure::new(
            "project_directories_required",
            "projectDirectories 至少需要一个项目目录",
        ));
    }
    let today = crate::time_util::now_local().date_naive();
    let default_from = if period_type == "weekly" {
        today - chrono::Duration::days(6)
    } else {
        today
    };
    let date_from = input
        .date_from
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_from.format("%Y-%m-%d").to_string());
    let date_to = input
        .date_to
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| today.format("%Y-%m-%d").to_string());
    let range_label = if date_from != date_to {
        format!("{date_from} ~ {date_to}")
    } else {
        date_from.clone()
    };
    // 作者模式:all / me 语义与序列化保持不变;custom 需要 --author 至少一位
    let raw_author_mode = input
        .author_mode
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let author_mode = match raw_author_mode {
        None | Some("all") => "all",
        Some("me") => "me",
        Some("custom") => "custom",
        Some(_) => {
            return Err(ToolFailure::new(
                "invalid_author_mode",
                "authorMode 必须是 all、me 或 custom",
            ));
        }
    };
    let authors: Vec<crate::models::GitAuthor> = input
        .authors
        .iter()
        .filter_map(|raw| parse_author_spec(raw))
        .collect();
    if author_mode == "custom" && authors.is_empty() {
        return Err(ToolFailure::new(
            "invalid_author_mode",
            "authorMode=custom 需要至少一个 --author(格式:\"姓名 <邮箱>\" / \"邮箱\" / \"姓名\")",
        ));
    }
    // 分作者只对指定作者生效;me/all 保持单份汇总报告
    let split_by_author = input.split_by_author && author_mode == "custom";
    let language = match input
        .language
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        None | Some("zh-CN") => "zh-CN",
        Some("en-US") => "en-US",
        Some(_) => {
            return Err(ToolFailure::new(
                "invalid_language",
                "language 必须是 zh-CN 或 en-US",
            ));
        }
    };

    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let mut project_ids: Vec<i64> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    {
        let conn = db.0.lock().unwrap();
        for directory in &input.project_directories {
            match resolve_project_id(&conn, directory)? {
                Some(id) if !project_ids.contains(&id) => project_ids.push(id),
                Some(_) => {}
                None => unknown.push(clean_str(directory)),
            }
        }
    }
    if !unknown.is_empty() {
        return Err(
            ToolFailure::new("project_not_found", "以下目录未在 RepoMeow 登记或已归档")
                .with_detail(unknown.join("; ")),
        );
    }

    let request = GenerateAndSaveReportRequest {
        run_id: format!("cli-{}", crate::time_util::now_ts_nanos()),
        project_ids,
        date_from,
        date_to,
        range_label,
        author_mode: author_mode.to_string(),
        authors: authors.clone(),
        split_by_author,
        language: language.to_string(),
        period_type: period_type.to_string(),
    };
    Ok(PreparedReport {
        data_root,
        db,
        request,
    })
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct GenerateReportOptions {
    pub run_hooks: bool,
    pub preview: bool,
    pub preview_max_bytes: Option<usize>,
    pub dry_run: bool,
}

#[allow(dead_code)] // 保留兼容旧调用签名;dispatch 使用 generate_report_with_options_impl
pub(super) async fn generate_report_impl(
    input: GenerateReportInput,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    generate_report_with_options_impl(
        input,
        data_root,
        GenerateReportOptions {
            run_hooks: true,
            ..GenerateReportOptions::default()
        },
    )
    .await
}

fn commit_brief(commits: &[crate::models::GitCommitInfo]) -> Vec<Value> {
    commits
        .iter()
        .map(|c| {
            json!({
                "hash": c.hash,
                "subject": c.subject,
                "author": c.author,
                "date": c.date,
            })
        })
        .collect()
}

pub(super) async fn generate_report_with_options_impl(
    input: GenerateReportInput,
    data_root: Option<&Path>,
    options: GenerateReportOptions,
) -> Result<Value, ToolFailure> {
    let preview_limit = match options.preview_max_bytes {
        Some(0) => {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "--preview-max-bytes 必须大于 0",
            ))
        }
        Some(n) if n > REPORT_STDIN_MAX_BYTES => {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("--preview-max-bytes 不能超过 {REPORT_STDIN_MAX_BYTES}"),
            ))
        }
        Some(n) => Some(n),
        None if options.preview => Some(PREVIEW_DEFAULT_MAX_BYTES),
        None => None,
    };
    let PreparedReport {
        data_root,
        db,
        request,
    } = prepare_report(input, data_root)?;
    let range_label = &request.range_label;
    if options.dry_run {
        let filter =
            crate::commands::report::parse_author_filter(&request.author_mode, &request.authors)
                .map_err(|error| ToolFailure::from_app("解析作者过滤失败", error))?;
        let groups = crate::commands::ai::collect_report_groups(
            &db,
            &request.project_ids,
            &request.date_from,
            &request.date_to,
            &filter,
            request.split_by_author,
            false,
        )
        .await
        .map_err(|error| ToolFailure::from_app("采集提交失败", error))?;
        let groups_json: Vec<Value> = groups
            .iter()
            .map(|group| {
                let commit_count: usize = group.commit_data.iter().map(|p| p.commits.len()).sum();
                let commits: Vec<Value> = group
                    .commit_data
                    .iter()
                    .flat_map(|p| commit_brief(&p.commits))
                    .collect();
                let projects: Vec<Value> = group
                    .commit_data
                    .iter()
                    .map(|p| {
                        json!({
                            "projectId": p.project_id,
                            "name": p.project_name,
                            "commitCount": p.commits.len(),
                            "commits": commit_brief(&p.commits),
                        })
                    })
                    .collect();
                json!({
                    "author": group.author,
                    "commitCount": commit_count,
                    "projects": projects,
                    "commits": commits,
                })
            })
            .collect();
        return Ok(json!({
            "dryRun": true,
            "generated": false,
            "dateFrom": request.date_from,
            "dateTo": request.date_to,
            "rangeLabel": range_label,
            "periodType": request.period_type,
            "authorMode": request.author_mode,
            "splitByAuthor": request.split_by_author,
            "expectedReportCount": groups.len(),
            "groups": groups_json,
        }));
    }

    let reports = cli_generate_and_save_reports(&data_root, &db, &request, options.run_hooks)
        .await
        .map_err(|error| ToolFailure::from_app("生成报告失败", error))?;
    let Some(first) = reports.first() else {
        return Ok(json!({
            "generated": false,
            "resultTruncated": false,
            "rangeLabel": range_label,
            "message": "所选时间范围内没有提交记录,未生成报告。",
        }));
    };
    let format_text = |text: &str| match preview_limit {
        Some(max) => {
            let (s, truncated) = truncate_text(text, max);
            (s, truncated)
        }
        None => (text.to_string(), false),
    };
    let (result, result_truncated) = format_text(&first.result);
    let project_summary = |report: &crate::commands::ai::GeneratedReport| -> Value {
        json!(report
            .commit_data
            .iter()
            .map(|project| json!({
                "name": project.project_name,
                "commits": project.commits.len(),
            }))
            .collect::<Vec<_>>())
    };
    let mut payload = json!({
        "generated": true,
        "historyId": first.history_id,
        "rangeLabel": range_label,
        "result": result,
        "resultTruncated": result_truncated,
        "projects": project_summary(first),
    });
    if reports.len() > 1 || request.split_by_author {
        payload["reports"] = json!(reports
            .iter()
            .map(|report| {
                let (text, truncated) = format_text(&report.result);
                let mut item = json!({
                    "historyId": report.history_id,
                    "result": text,
                    "resultTruncated": truncated,
                    "projects": project_summary(report),
                });
                if let Some(author) = &report.author {
                    item["author"] = json!({
                        "name": author.name,
                        "email": author.email,
                    });
                }
                item
            })
            .collect::<Vec<_>>());
    }
    Ok(payload)
}

// ── 报告历史与调度管理 ─────────────────────────────────────────────────

/// 读取单条报告详情(含 Markdown 正文与提交记录)。
pub(super) fn get_report_impl(id: i64, data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let detail = crate::commands::report::get_report_history_impl(&conn, id)
        .map_err(|error| ToolFailure::from_app("查询报告详情失败", error))?;
    Ok(json!(detail))
}

/// 删除单条报告历史(级联删除关联提交记录)。
pub(super) fn delete_report_impl(id: i64, data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    crate::commands::report::delete_report_history_impl(&conn, id)
        .map_err(|error| ToolFailure::from_app("删除报告失败", error))?;
    Ok(json!({ "id": id, "deleted": true }))
}

/// 列出全部报告调度。
pub(super) fn list_schedules_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let schedules = crate::commands::report::read_schedules(&conn)
        .map_err(|error| ToolFailure::from_app("查询报告调度失败", error))?;
    Ok(json!({ "schedules": schedules }))
}

/// 从 JSON 文件全量覆盖报告调度(数组,元素结构同 schedules 输出)。
/// 运行中的桌面应用由持久化版本监视器唤醒调度循环。
pub(super) fn save_schedules_impl(
    file: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let raw = std::fs::read_to_string(file).map_err(|error| {
        ToolFailure::new("schedule_file_read_failed", "读取调度 JSON 文件失败")
            .with_detail(format!("{file}: {error}"))
    })?;
    let schedules: Vec<crate::commands::report::ReportSchedule> = serde_json::from_str(&raw)
        .map_err(|error| {
            ToolFailure::new("schedule_file_invalid", "调度 JSON 格式无效")
                .with_detail(error.to_string())
        })?;
    let count = schedules.len();
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let mut conn = db.0.lock().unwrap();
    crate::commands::report::write_schedules(&mut conn, &schedules)
        .map_err(|error| ToolFailure::from_app("保存报告调度失败", error))?;
    Ok(json!({ "saved": count }))
}

fn valid_date_str(date: &str) -> bool {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .is_ok_and(|d| d.format("%Y-%m-%d").to_string() == date)
}

fn validate_optional_date_range(
    date_from: Option<&str>,
    date_to: Option<&str>,
) -> Result<(), ToolFailure> {
    for value in [date_from, date_to].into_iter().flatten() {
        if !valid_date_str(value) {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("日期须为 YYYY-MM-DD: {value}"),
            ));
        }
    }
    if let (Some(from), Some(to)) = (date_from, date_to) {
        if from > to {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "date-from 不能晚于 date-to",
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn list_history_filtered_impl(
    project_id: Option<i64>,
    project_directory: Option<&str>,
    date_from: Option<String>,
    date_to: Option<String>,
    period_type: Option<String>,
    tag_id: Option<i64>,
    limit: i64,
    offset: i64,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    if project_id.is_some() && project_directory.is_some() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--project-id 与 -p/--project-directory 不能同时使用",
        ));
    }
    if project_id.is_some_and(|id| id <= 0) || tag_id.is_some_and(|id| id <= 0) {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--project-id / --tag-id 必须是正整数",
        ));
    }
    if let Some(period) = period_type.as_deref() {
        if !matches!(period, "daily" | "weekly") {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "--period-type 必须是 daily 或 weekly",
            ));
        }
    }
    validate_optional_date_range(date_from.as_deref(), date_to.as_deref())?;
    if !(1..=500).contains(&limit) {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--limit 必须在 1..=500 之间",
        ));
    }
    if offset < 0 {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--offset 必须大于等于 0",
        ));
    }

    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let conn = db.0.lock().unwrap();
    let resolved_pid = if let Some(dir) = project_directory {
        Some(require_project_id(&conn, dir)?)
    } else {
        project_id
    };
    let filter = crate::commands::report::ReportHistoryFilter {
        project_id: resolved_pid,
        tag_id,
        date_from,
        date_to,
        period_type,
    };
    let (items, total) = crate::commands::report::list_report_history_filtered_impl(
        &conn,
        &filter,
        limit as usize,
        offset as usize,
    )
    .map_err(|error| ToolFailure::from_app("查询报告历史失败", error))?;
    Ok(json!({
        "reports": items,
        "total": total,
        "limit": limit,
        "offset": offset,
    }))
}

pub(super) async fn report_authors_impl(
    project_directory: &str,
    date_from: Option<String>,
    date_to: Option<String>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    validate_optional_date_range(date_from.as_deref(), date_to.as_deref())?;
    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let pid = {
        let conn = db.0.lock().unwrap();
        require_project_id(&conn, project_directory)?
    };
    let authors = crate::commands::report::list_report_authors_impl(
        &db,
        vec![pid],
        date_from.clone(),
        date_to.clone(),
    )
    .await
    .map_err(|error| ToolFailure::from_app("查询候选作者失败", error))?;
    Ok(json!({
        "projectId": pid,
        "dateFrom": date_from,
        "dateTo": date_to,
        "authors": authors,
    }))
}

fn read_schedule_content(
    file: Option<&str>,
    content: Option<String>,
    stdin_flag: bool,
) -> Result<String, ToolFailure> {
    let provided =
        usize::from(file.is_some()) + usize::from(content.is_some()) + usize::from(stdin_flag);
    if provided != 1 {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--file、--content、--stdin 必须三选一",
        ));
    }
    if let Some(path) = file {
        let metadata = std::fs::metadata(path).map_err(|e| {
            ToolFailure::new("schedule_file_read_failed", "读取调度 JSON 文件失败")
                .with_detail(format!("{path}: {e}"))
        })?;
        if metadata.len() > SCHEDULE_STDIN_MAX_BYTES as u64 {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "调度 JSON 文件不能超过 64 KiB",
            ));
        }
        let raw = std::fs::read_to_string(path).map_err(|e| {
            ToolFailure::new("schedule_file_read_failed", "读取调度 JSON 文件失败")
                .with_detail(format!("{path}: {e}"))
        })?;
        return Ok(raw);
    }
    if stdin_flag {
        // run_cli 已在拿写锁前把 stdin 读入 content;直接进 dispatch 的单测也可调这里。
        return read_stdin_limited(SCHEDULE_STDIN_MAX_BYTES);
    }
    Ok(content.unwrap_or_default())
}

pub(super) fn upsert_schedule_single_impl(
    file: Option<&str>,
    content: Option<String>,
    stdin_flag: bool,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let raw = read_schedule_content(file, content, stdin_flag)?;
    let schedule: crate::commands::report::ReportSchedule =
        serde_json::from_str(&raw).map_err(|e| {
            ToolFailure::new("invalid_arguments", "单条调度 JSON 格式无效")
                .with_detail(e.to_string())
        })?;
    crate::commands::report::validate_schedule(&schedule)
        .map_err(|msg| ToolFailure::new("invalid_arguments", msg))?;
    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let conn = db.0.lock().unwrap();
    let saved = crate::commands::report::upsert_schedule_impl(&conn, &schedule)
        .map_err(|error| ToolFailure::from_app("保存单条报告调度失败", error))?;
    Ok(json!(saved))
}

pub(super) fn delete_schedule_single_impl(
    id: &str,
    if_exists: bool,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    if id.trim().is_empty() {
        return Err(ToolFailure::new("invalid_arguments", "--id 不能为空"));
    }
    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let conn = db.0.lock().unwrap();
    let deleted = crate::commands::report::delete_schedule_impl(&conn, id, if_exists)
        .map_err(|error| ToolFailure::from_app("删除报告调度失败", error))?;
    Ok(json!({ "id": id, "deleted": deleted }))
}

pub(super) async fn run_schedule_now_impl(
    id: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    if id.trim().is_empty() {
        return Err(ToolFailure::new("invalid_arguments", "--id 不能为空"));
    }
    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let schedule = {
        let conn = db.0.lock().unwrap();
        crate::commands::report::get_schedule_by_id_impl(&conn, id)
            .map_err(|error| ToolFailure::from_app("查询报告调度失败", error))?
    }
    .ok_or_else(|| {
        ToolFailure::new("schedule_not_found", "报告调度不存在").with_detail(id.to_string())
    })?;
    let result = crate::scheduler::fire_schedule_headless(
        &db,
        &root,
        &schedule,
        crate::time_util::now_local(),
    )
    .await
    .map_err(|error| ToolFailure::from_app("立即执行报告调度失败", error))?;
    Ok(json!({
        "started": true,
        "completed": true,
        "scheduleId": schedule.id,
        "historyId": result.history_ids.first().copied().unwrap_or_default(),
        "historyIds": result.history_ids,
        "dateFrom": result.date_from,
        "dateTo": result.date_to,
        "rangeLabel": result.range_label,
        "partial": result.partial,
        "notificationSent": result.notification_sent,
        "notificationFailed": result.notification_failed,
    }))
}

fn atomic_write_new_file(
    path: &Path,
    content: &str,
    overwrite: bool,
) -> Result<usize, ToolFailure> {
    if path.exists() && !overwrite {
        return Err(ToolFailure::new(
            "file_exists",
            format!(
                "目标文件已存在(如需覆盖请加 --overwrite): {}",
                path.display()
            ),
        ));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            ToolFailure::new("report_export_failed", "创建导出目录失败").with_detail(e.to_string())
        })?;
    }
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "report.md".into());
    let temp_path = path.with_file_name(format!(
        ".{file_name}.{}.tmp",
        crate::time_util::now_ts_nanos()
    ));
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::File::create(&temp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if overwrite && path.exists() {
            #[cfg(windows)]
            std::fs::remove_file(path)?;
        }
        std::fs::rename(&temp_path, path)?;
        Ok(())
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&temp_path);
        return Err(
            ToolFailure::new("report_export_failed", "写入导出 Markdown 失败")
                .with_detail(e.to_string()),
        );
    }
    Ok(content.len())
}

pub(super) fn export_report_history_impl(
    ids: &[i64],
    file: Option<&Path>,
    overwrite: bool,
    language: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    if ids.is_empty() || ids.iter().any(|id| *id <= 0) {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--id 至少一个且必须是正整数",
        ));
    }
    if !matches!(language, "zh-CN" | "en-US") {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--language 必须是 zh-CN 或 en-US",
        ));
    }
    let root = data_root_or_default(data_root)?;
    let db = open_db(&root)?;
    let conn = db.0.lock().unwrap();
    let mut details = Vec::with_capacity(ids.len());
    for id in ids {
        let detail = crate::commands::report::get_report_history_impl(&conn, *id).map_err(|e| {
            ToolFailure::new("report_not_found", format!("报告 {id} 不存在"))
                .with_detail(e.to_string())
        })?;
        details.push(detail);
    }
    drop(conn);

    let mut targets: Vec<PathBuf> = Vec::with_capacity(details.len());
    if details.len() == 1 {
        let detail = &details[0];
        let target = match file {
            Some(f) if f.is_dir() => f.join(
                crate::commands::report::default_report_export_filename(detail, language),
            ),
            Some(f) => f.to_path_buf(),
            None => std::env::current_dir()
                .map_err(|e| {
                    ToolFailure::new("report_export_failed", "获取当前目录失败")
                        .with_detail(e.to_string())
                })?
                .join(crate::commands::report::default_report_export_filename(
                    detail, language,
                )),
        };
        targets.push(target);
    } else {
        if let Some(f) = file {
            if f.exists() && !f.is_dir() {
                return Err(ToolFailure::new(
                    "invalid_arguments",
                    "多个 --id 导出时 --file 必须是目录",
                ));
            }
        }
        let dir = match file {
            Some(f) => f.to_path_buf(),
            None => std::env::current_dir().map_err(|e| {
                ToolFailure::new("report_export_failed", "获取当前目录失败")
                    .with_detail(e.to_string())
            })?,
        };
        for detail in &details {
            targets.push(
                dir.join(crate::commands::report::default_report_export_filename(
                    detail, language,
                )),
            );
        }
    }

    // 先检查全部目标,避免多文件导出覆盖到一半才失败
    if !overwrite {
        if let Some(existing) = targets.iter().find(|p| p.exists()) {
            return Err(ToolFailure::new(
                "file_exists",
                format!(
                    "目标文件已存在(如需覆盖请加 --overwrite): {}",
                    existing.display()
                ),
            ));
        }
    }

    let mut written = Vec::with_capacity(details.len());
    for (detail, target) in details.iter().zip(&targets) {
        let markdown = crate::commands::report::build_report_export_markdown(
            std::slice::from_ref(detail),
            language,
        );
        let bytes = atomic_write_new_file(target, &markdown, overwrite)?;
        written.push(json!({
            "id": detail.item.id,
            "path": clean_str(&target.to_string_lossy()),
            "bytes": bytes,
        }));
    }
    let mut out = json!({
        "exported": true,
        "count": written.len(),
        "files": written,
    });
    if written.len() == 1 {
        out["path"] = written[0]["path"].clone();
        out["bytes"] = written[0]["bytes"].clone();
    }
    Ok(out)
}

/// 列出系统级调度(当前仅 git_update 后台检查)。
pub(super) fn list_system_schedules_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let schedule = crate::commands::git::read_git_system_schedule(&conn)
        .map_err(|error| ToolFailure::from_app("查询系统调度失败", error))?;
    Ok(json!({ "schedules": [schedule] }))
}

/// 保存系统级调度(git_update)，桌面版本监视器会唤醒检查循环。
pub(super) fn save_system_schedule_impl(
    enabled: bool,
    interval_minutes: u64,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let schedule =
        crate::commands::git::write_git_system_schedule(&conn, enabled, interval_minutes)
            .map_err(|error| ToolFailure::from_app("保存系统调度失败", error))?;
    Ok(json!(schedule))
}

#[cfg(test)]
mod report_body_file_tests {
    use super::*;

    #[test]
    fn oversized_sparse_report_file_rejected_as_invalid_arguments() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-report-sparse-{}",
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.md");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len((REPORT_STDIN_MAX_BYTES as u64) + 1).unwrap();
        drop(file);
        let mut body = ReportBody {
            content: None,
            file: Some(path),
            stdin: false,
        };
        let err = body.load().unwrap_err();
        assert_eq!(err.code, "invalid_arguments");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bom_file_stripped_like_stdin() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-report-bom-{}",
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bom.md");
        std::fs::write(&path, "\u{feff}# 标题\r\n正文").unwrap();
        let mut body = ReportBody {
            content: None,
            file: Some(path),
            stdin: false,
        };
        body.load().unwrap();
        assert_eq!(body.text().unwrap(), "# 标题\r\n正文");
        let _ = std::fs::remove_dir_all(dir);
    }
}
