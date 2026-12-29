use serde_json::{json, Value};

use crate::commands::ai::{cli_generate_and_save_reports, GenerateAndSaveReportRequest};
use crate::commands::report::parse_author_spec;

use super::types::GenerateReportInput;
use super::util::{
    data_root_or_default, open_db, read_stdin_limited, resolve_project_id, truncate_text,
    ToolFailure, REPORT_STDIN_MAX_BYTES,
};
use crate::path_util::clean_str;
use std::path::{Path, PathBuf};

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
                std::fs::read_to_string(path)
            } else {
                Ok(self.content.take().unwrap_or_default())
            }
            .map_err(|e| {
                ToolFailure::new("report_read_failed", "读取 UTF-8 报告正文失败")
                    .with_detail(e.to_string())
            })?;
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

pub(super) fn create_report_impl(
    input: GenerateReportInput,
    body: &str,
) -> Result<Value, ToolFailure> {
    let PreparedReport { db, request: r, .. } = prepare_report(input, None)?;
    let valid_date = |date: &str| {
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|d| d.to_string() == date)
    };
    if !valid_date(&r.date_from) || !valid_date(&r.date_to) || r.date_from > r.date_to {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "日期须为 YYYY-MM-DD，起始日期不能晚于结束日期",
        ));
    }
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
    Ok(json!({"historyId": id, "rangeLabel": r.range_label}))
}

pub(super) fn update_report_impl(id: i64, body: &str) -> Result<Value, ToolFailure> {
    let db = open_db(&data_root_or_default(None)?)?;
    let conn = db.0.lock().unwrap();
    let changed = conn
        .execute(
            "UPDATE report_history SET result = ?1 WHERE id = ?2",
            rusqlite::params![body, id],
        )
        .map_err(|e| ToolFailure::from_app("更新报告失败", e.into()))?;
    if changed == 0 {
        return Err(ToolFailure::new("report_not_found", "报告不存在"));
    }
    Ok(json!({"historyId": id, "updated": true}))
}

/// generate_report 返回正文的字节上限(对齐 chat 工具)。
const REPORT_RESULT_MAX_BYTES: usize = 4 * 1024;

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

pub(super) async fn generate_report_impl(
    input: GenerateReportInput,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let PreparedReport {
        data_root,
        db,
        request,
    } = prepare_report(input, data_root)?;
    let range_label = &request.range_label;
    let reports = cli_generate_and_save_reports(&data_root, &db, &request)
        .await
        .map_err(|error| ToolFailure::from_app("生成报告失败", error))?;
    let Some(first) = reports.first() else {
        return Ok(json!({
            "generated": false,
            "rangeLabel": range_label,
            "message": "所选时间范围内没有提交记录,未生成报告。",
        }));
    };
    // 单份报告保持原有输出结构(historyId/result/projects 仍是首份),
    // 分作者时额外给出 reports 数组,每份带自己的 historyId 与作者身份
    let (result, result_truncated) = truncate_text(&first.result, REPORT_RESULT_MAX_BYTES);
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
                let (text, truncated) = truncate_text(&report.result, REPORT_RESULT_MAX_BYTES);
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
