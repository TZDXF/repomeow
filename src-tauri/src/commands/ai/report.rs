use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use futures::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;

use crate::ai::prompts::{
    effective_system_prompt_at, DEFAULT_REPORT_PROMPT, DEFAULT_WEEKLY_REPORT_PROMPT,
};
use crate::ai::sdk;
use crate::commands::git;
use crate::commands::report::{
    self, normalize_authors, parse_author_filter, AuthorFilter, MODE_ALL, MODE_CUSTOM, MODE_ME,
};
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{GitAuthor, GitCommitInfo};

use super::run::{record_usage, RegisteredRun};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportProjectCommits {
    #[serde(default)]
    pub(crate) project_id: Option<i64>,
    pub(crate) project_name: String,
    #[serde(default)]
    pub(crate) project_description: String,
    pub(crate) commits: Vec<GitCommitInfo>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateAndSaveReportRequest {
    pub(crate) run_id: String,
    pub(crate) project_ids: Vec<i64>,
    pub(crate) date_from: String,
    pub(crate) date_to: String,
    pub(crate) range_label: String,
    /// "me" | "all" | "custom";me/all 的语义与序列化保持不变
    pub(crate) author_mode: String,
    /// 「指定作者」模式的作者集合(author_mode = custom 时生效)
    #[serde(default)]
    pub(crate) authors: Vec<GitAuthor>,
    /// 按作者分别生成:N 位作者 → N 份报告(仅 custom 模式生效)
    #[serde(default)]
    pub(crate) split_by_author: bool,
    pub(crate) language: String,
    pub(crate) period_type: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedReport {
    pub(crate) history_id: i64,
    pub(crate) result: String,
    pub(crate) commit_data: Vec<ReportProjectCommits>,
    /// 分作者生成时这份报告面向的作者;汇总报告为 None(不参与序列化)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) author: Option<GitAuthor>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchReportItem {
    date_from: String,
    date_to: String,
    label: String,
    status: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateBatchReportsRequest {
    run_id: String,
    items: Vec<BatchReportItem>,
    project_ids: Vec<i64>,
    author_mode: String,
    #[serde(default)]
    authors: Vec<GitAuthor>,
    #[serde(default)]
    split_by_author: bool,
    language: String,
    period_type: String,
    concurrency: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchReportEvent {
    date_from: String,
    date_to: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// 一份待生成的报告:分作者时 author 有值,汇总报告为 None。
#[derive(Clone)]
pub(crate) struct ReportGroup {
    pub(crate) author: Option<GitAuthor>,
    pub(crate) commit_data: Vec<ReportProjectCommits>,
}

async fn generate_report_text(
    data_dir: &Path,
    db: &Db,
    data: &[ReportProjectCommits],
    range_label: &str,
    language: &str,
    period_type: &str,
    cancel: &CancellationToken,
) -> AppResult<String> {
    let sections = data
        .iter()
        .map(|project| {
            let description = project.project_description.trim();
            let heading = if description.is_empty() {
                project.project_name.clone()
            } else {
                format!("{} — {description}", project.project_name)
            };
            let commits = project
                .commits
                .iter()
                .map(|commit| {
                    format!(
                        "- Project: {heading} | [{}] {} ({}, {})",
                        commit.date, commit.subject, commit.hash, commit.author
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("### {heading}\n{commits}")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let weekly = period_type == "weekly";
    let system_prompt = effective_system_prompt_at(
        data_dir,
        if weekly {
            "report-weekly.md"
        } else {
            "report.md"
        },
        if weekly {
            DEFAULT_WEEKLY_REPORT_PROMPT
        } else {
            DEFAULT_REPORT_PROMPT
        },
        language,
    );
    let mut user_prompt = format!(
        "Time range: {}.\n\nCommit records:\n{sections}",
        range_label
    );
    let config = sdk::load_config_at(data_dir, "report");
    let budget = crate::ai::budget::RequestBudget::new(&config.model(), &system_prompt, "", None)?;
    let summary_system = "Summarize these commit records or intermediate summaries. Preserve project names, dates, authors, commit identifiers and concrete changes. Do not invent facts. Return concise factual notes.";
    let summary_budget =
        crate::ai::budget::RequestBudget::new(&config.model(), summary_system, "", Some(1024))?;
    for _ in 0..8 {
        if budget.fits(&user_prompt) {
            break;
        }
        let mut summaries = Vec::new();
        for chunk in summary_budget.split(&user_prompt, summary_budget.input)? {
            let started = Instant::now();
            let output = sdk::chat(
                &config,
                Some(summary_system),
                chunk,
                false,
                Some(1024),
                Some(cancel),
            )
            .await?;
            record_usage(
                db,
                "report",
                &config.ai_model,
                &output,
                started.elapsed().as_millis() as i64,
            );
            summaries.push(output.text);
        }
        let reduced = format!(
            "Time range: {range_label}.\n\nCommit summaries:\n{}",
            summaries.join("\n\n")
        );
        if budget.tokens(&reduced) >= budget.tokens(&user_prompt) {
            return Err(AppError::coded(
                ErrorCode::AiResponseError,
                "报告分阶段汇总未能缩减上下文，请缩小日期范围",
            ));
        }
        user_prompt = reduced;
    }
    let started = Instant::now();
    let output = sdk::chat(
        &config,
        Some(&system_prompt),
        &user_prompt,
        false,
        None,
        Some(cancel),
    )
    .await?;
    record_usage(
        db,
        "report",
        &config.ai_model,
        &output,
        started.elapsed().as_millis() as i64,
    );
    Ok(output.text)
}

#[derive(Clone)]
struct ReportProject {
    id: i64,
    path: String,
    name: String,
    description: String,
}

fn load_report_projects(db: &Db, project_ids: &[i64]) -> AppResult<Vec<ReportProject>> {
    let selected: HashSet<i64> = project_ids.iter().copied().collect();
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, path, name, description FROM projects WHERE archived_at IS NULL ORDER BY id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(ReportProject {
            id: row.get(0)?,
            path: row.get(1)?,
            name: row.get(2)?,
            description: row.get(3)?,
        })
    })?;
    Ok(rows
        .filter_map(Result::ok)
        .filter(|project| selected.contains(&project.id))
        .collect())
}

/// 某项目在时间范围内的提交(以及每条提交的作者身份)。
/// 「仅我自己」优先精确匹配邮箱，无邮箱时匹配完整姓名；缺少身份按项目读取失败处理。
/// 「指定作者」用 author 集合精确匹配并回传真实身份,便于分作者归组。
type ProjectCommitsWithAuthors = (ReportProject, Vec<(GitCommitInfo, GitAuthor)>);

async fn collect_project_commits(
    db: &Db,
    project_ids: &[i64],
    date_from: &str,
    date_to: &str,
    filter: &AuthorFilter,
    tolerant: bool,
) -> AppResult<Vec<ProjectCommitsWithAuthors>> {
    let projects = load_report_projects(db, project_ids)?;
    let since = format!("{date_from} 00:00:00");
    let until = format!("{date_to} 23:59:59");
    let filter = filter.clone();
    tokio::task::spawn_blocking(move || {
        projects
            .into_iter()
            .filter_map(|project| {
                let path = project.path.clone();
                if !std::path::Path::new(&path).is_absolute() {
                    if tolerant {
                        eprintln!("[report] 跳过需要重新定位的项目: {path}");
                        return None;
                    }
                    return Some(Err(AppError::coded(ErrorCode::InvalidPath, path)));
                }
                // 结果保持 Result 以便区分"该项目读失败"与"该项目没有提交"
                let commits: AppResult<Vec<(GitCommitInfo, GitAuthor)>> = match &filter {
                    AuthorFilter::All => {
                        git::run_git_log(&project.path, Some(&since), Some(&until), Some(500), None)
                            .map(|commits| {
                                commits
                                    .into_iter()
                                    .map(|commit| {
                                        let author = GitAuthor {
                                            name: commit.author.clone(),
                                            email: String::new(),
                                        };
                                        (commit, author)
                                    })
                                    .collect()
                            })
                    }
                    AuthorFilter::Me => git::current_author(&project.path).and_then(|author| {
                        git::run_git_log_by_authors(
                            &project.path,
                            Some(&since),
                            Some(&until),
                            Some(500),
                            &[author],
                        )
                    }),
                    AuthorFilter::Custom(authors) => git::run_git_log_by_authors(
                        &project.path,
                        Some(&since),
                        Some(&until),
                        Some(500),
                        authors,
                    ),
                };
                // 单个项目读取失败:定时任务按旧行为跳过该项目(不让一个坏仓库吞掉整次触发),
                // 手动/批量保持把错误抛给用户
                match commits {
                    Ok(commits) => Some(Ok((project, commits))),
                    Err(error) if tolerant => {
                        eprintln!("[report] 跳过 git 读取失败的项目 {path}: {error}");
                        None
                    }
                    Err(error) => Some(Err(error)),
                }
            })
            .collect::<AppResult<Vec<_>>>()
    })
    .await
    .map_err(|error| AppError::coded(ErrorCode::ReportTaskFailed, error.to_string()))?
}

/// 把项目提交整理成待生成的报告分组:
/// 非分作者 = 一份覆盖所有命中提交的汇总报告;分作者 = 每位作者一份(无提交的作者跳过)。
fn build_report_groups(
    filter: &AuthorFilter,
    split_by_author: bool,
    collected: Vec<ProjectCommitsWithAuthors>,
) -> Vec<ReportGroup> {
    let non_empty: Vec<ProjectCommitsWithAuthors> = collected
        .into_iter()
        .filter(|(_, commits)| !commits.is_empty())
        .collect();
    if non_empty.is_empty() {
        return Vec::new();
    }
    let authors = if filter.is_custom() && split_by_author {
        filter.split_authors()
    } else {
        Vec::new()
    };
    if authors.is_empty() {
        // 汇总报告:保持原有顺序(项目顺序 + git log 倒序),作者身份不参与输出
        let commit_data = non_empty
            .into_iter()
            .map(|(project, commits)| ReportProjectCommits {
                project_id: Some(project.id),
                project_name: project.name,
                project_description: project.description,
                commits: commits.into_iter().map(|(commit, _)| commit).collect(),
            })
            .collect();
        return vec![ReportGroup {
            author: None,
            commit_data,
        }];
    }
    let by_project: Vec<(i64, String, String, Vec<GitCommitInfo>)> = non_empty
        .iter()
        .map(|(project, commits)| {
            (
                project.id,
                project.name.clone(),
                project.description.clone(),
                commits.iter().map(|(commit, _)| commit.clone()).collect(),
            )
        })
        .collect();
    let identity = |project_index: usize, commit_index: usize| -> Option<GitAuthor> {
        non_empty
            .get(project_index)
            .and_then(|(_, commits)| commits.get(commit_index))
            .map(|(_, author)| author.clone())
    };
    report::split_by_author(&authors, &by_project, &identity)
        .into_iter()
        .map(|(author, projects)| ReportGroup {
            author: Some(author),
            commit_data: projects
                .into_iter()
                .map(|(project_id, project_name, project_description, commits)| {
                    ReportProjectCommits {
                        project_id: Some(project_id),
                        project_name,
                        project_description,
                        commits,
                    }
                })
                .collect(),
        })
        .collect()
}

fn save_generated_report(
    app: Option<&AppHandle>,
    db: &Db,
    request: &GenerateAndSaveReportRequest,
    author: Option<&GitAuthor>,
    result: String,
    data: Vec<ReportProjectCommits>,
) -> AppResult<GeneratedReport> {
    let commit_data: Vec<report::SaveReportCommit> = data
        .iter()
        .map(|project| report::SaveReportCommit {
            project_id: project.project_id,
            project_name: project.project_name.clone(),
            project_description: project.project_description.clone(),
            commits: project.commits.clone(),
        })
        .collect();
    let project_ids: Vec<i64> = commit_data
        .iter()
        .filter_map(|project| project.project_id)
        .collect();
    // 分作者报告只记录自己那一位作者;汇总报告记录本次覆盖的作者集合(custom 模式)
    let authors: Vec<GitAuthor> = match author {
        Some(author) => vec![author.clone()],
        None if request.author_mode == MODE_CUSTOM => normalize_authors(&request.authors),
        None => Vec::new(),
    };
    let conn = db.0.lock().unwrap();
    let history_id = report::save_report_history_impl(
        app,
        &conn,
        &project_ids,
        &request.date_from,
        &request.date_to,
        &request.range_label,
        &request.author_mode,
        &authors,
        request.split_by_author && author.is_some(),
        &request.language,
        &request.period_type,
        &result,
        &commit_data,
    )?;
    Ok(GeneratedReport {
        history_id,
        result,
        commit_data: data,
        author: author.cloned(),
    })
}

/// 收集提交并整理成报告分组(手动/批量/定时三条链路共用这一入口)。
pub(crate) async fn collect_report_groups(
    db: &Db,
    project_ids: &[i64],
    date_from: &str,
    date_to: &str,
    filter: &AuthorFilter,
    split_by_author: bool,
    tolerant: bool,
) -> AppResult<Vec<ReportGroup>> {
    let collected =
        collect_project_commits(db, project_ids, date_from, date_to, filter, tolerant).await?;
    Ok(build_report_groups(filter, split_by_author, collected))
}

/// 报告管线核心:收集提交 → 分组 → 逐份生成正文并落库。
/// 汇总模式只产出一份;分作者模式下每位有提交的作者各一份(无提交者跳过)。
/// 某一位作者的生成/落库失败不会丢弃其它已完成的报告:错误聚合后仅在
/// 「一份都没成功」时上抛。
fn report_hook_context(
    project: &ReportProject,
    stage: &str,
    trigger_source: &str,
) -> crate::models::HookTriggerContext {
    crate::models::HookTriggerContext {
        project_id: project.id,
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        work_dir: Some(crate::path_util::clean_str(&project.path)),
        branch: None,
        trigger_source: trigger_source.to_string(),
        stage: stage.to_string(),
        old_head: None,
        new_head: None,
        changed_files: Vec::new(),
        wiki_updated_pages: Vec::new(),
        report_schedule_name: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReportHookMode {
    /// 桌面 AppHandle 管线的窗口事件与 PTY Hook
    Desktop,
    /// CLI 进程内无头执行(不拉起桌面),前置 Hook 失败同样中止
    Headless,
    /// 显式 --no-hooks 跳过报告 Hook
    Disabled,
}

async fn generate_reports_core(
    app: Option<&AppHandle>,
    hook_mode: ReportHookMode,
    data_dir: &Path,
    db: &Db,
    request: &GenerateAndSaveReportRequest,
    filter: &AuthorFilter,
    cancel: &CancellationToken,
) -> AppResult<Vec<GeneratedReport>> {
    let hook_projects = match hook_mode {
        ReportHookMode::Desktop => {
            let app_handle = app.expect("Desktop hook mode requires AppHandle");
            let projects = load_report_projects(db, &request.project_ids)?;
            for project in &projects {
                let ctx = report_hook_context(project, "before_report", "manual");
                if let Err(error) =
                    crate::commands::hook::runner::run_pre_stage_hooks(app_handle, &ctx).await
                {
                    eprintln!(
                        "[report] 手动报告前置 Hook 中止生成: project_id={} name={} error={error}",
                        project.id, project.name
                    );
                    return Err(error);
                }
            }
            projects
        }
        ReportHookMode::Headless => {
            let projects = load_report_projects(db, &request.project_ids)?;
            for project in &projects {
                let ctx = report_hook_context(project, "before_report", "manual");
                // ? 直接返回错误,不在 CLI stderr 先打印日志,保持失败时 stderr 为纯错误 JSON。
                crate::commands::hook::runner::run_pre_stage_hooks_headless(db, data_dir, &ctx)
                    .await?;
            }
            projects
        }
        ReportHookMode::Disabled => Vec::new(),
    };
    let groups = collect_report_groups(
        db,
        &request.project_ids,
        &request.date_from,
        &request.date_to,
        filter,
        request.split_by_author,
        false,
    )
    .await?;
    if groups.is_empty() || cancel.is_cancelled() {
        return Ok(Vec::new());
    }
    let mut reports = Vec::with_capacity(groups.len());
    let mut failures: Vec<AppError> = Vec::new();
    for group in groups {
        if cancel.is_cancelled() {
            break;
        }
        let result = match generate_report_text(
            data_dir,
            db,
            &group.commit_data,
            &request.range_label,
            &request.language,
            &request.period_type,
            cancel,
        )
        .await
        {
            Ok(result) => result,
            // 取消不算失败:已生成的报告照旧返回
            Err(_) if cancel.is_cancelled() => break,
            Err(error) => {
                failures.push(error);
                continue;
            }
        };
        if cancel.is_cancelled() {
            break;
        }
        match save_generated_report(
            app,
            db,
            request,
            group.author.as_ref(),
            result,
            group.commit_data,
        ) {
            Ok(report) => reports.push(report),
            Err(error) => failures.push(error),
        }
    }
    if reports.is_empty() {
        if let Some(error) = failures.into_iter().next() {
            return Err(error);
        }
    } else {
        for project in &hook_projects {
            let ctx = report_hook_context(project, "report_after", "manual");
            match hook_mode {
                ReportHookMode::Desktop => {
                    if let Some(app_handle) = app {
                        crate::commands::hook::runner::spawn_stage_hooks_with_context(
                            app_handle, ctx,
                        );
                    }
                }
                ReportHookMode::Headless => {
                    // 无头 CLI 进程退出即销毁运行时,after Hook 必须等待执行完再返回。
                    // after 属事后旁路:失败记 stderr,不撤销已生成并落库的报告。
                    match crate::commands::hook::runner::run_stage_hooks_headless(
                        db, data_dir, &ctx,
                    )
                    .await
                    {
                        Ok(outcome) if outcome.failed == 0 => {}
                        Ok(outcome) => eprintln!(
                            "[report] report_after Hook 部分失败: {}",
                            outcome.failures.join("; ")
                        ),
                        Err(error) => eprintln!("[report] report_after Hook 执行失败: {error}"),
                    }
                }
                ReportHookMode::Disabled => {}
            }
        }
    }
    Ok(reports)
}

/// 手动报告的完整后端管线:读取项目与 Git 提交、生成正文并保存历史。
/// 非分作者模式返回唯一一份报告;分作者 + 已开启拆分时返回全部(首份),其余见
/// `ai_generate_and_save_reports` —— CLI/agent 工具走这条保持单份语义。
#[tauri::command]
pub async fn ai_generate_and_save_report(
    app: AppHandle,
    db: State<'_, Db>,
    request: GenerateAndSaveReportRequest,
) -> AppResult<Option<GeneratedReport>> {
    let run = RegisteredRun::new(request.run_id.clone());
    let filter = parse_author_filter(&request.author_mode, &request.authors)?;
    let data_dir = crate::app_data_dir(&app)?;
    let reports = generate_reports_core(
        Some(&app),
        ReportHookMode::Desktop,
        &data_dir,
        &db,
        &request,
        &filter,
        &run.token,
    )
    .await?;
    Ok(reports.into_iter().next())
}

/// 手动报告(可多份):分作者生成时每位作者各一份历史记录。
/// 全部作者在时间范围内都没有提交时返回空数组(与单份版本返回 None 等价)。
#[tauri::command]
pub async fn ai_generate_and_save_reports(
    app: AppHandle,
    db: State<'_, Db>,
    request: GenerateAndSaveReportRequest,
) -> AppResult<Vec<GeneratedReport>> {
    let run = RegisteredRun::new(request.run_id.clone());
    let filter = parse_author_filter(&request.author_mode, &request.authors)?;
    let data_dir = crate::app_data_dir(&app)?;
    generate_reports_core(
        Some(&app),
        ReportHookMode::Desktop,
        &data_dir,
        &db,
        &request,
        &filter,
        &run.token,
    )
    .await
}

/// CLI 报告管线(可多份):默认 run_hooks=true 执行 before_report / report_after,--no-hooks 传 false。
pub(crate) async fn cli_generate_and_save_reports(
    data_dir: &Path,
    db: &Db,
    request: &GenerateAndSaveReportRequest,
    run_hooks: bool,
) -> AppResult<Vec<GeneratedReport>> {
    let token = CancellationToken::new();
    let filter = parse_author_filter(&request.author_mode, &request.authors)?;
    let mode = if run_hooks {
        ReportHookMode::Headless
    } else {
        ReportHookMode::Disabled
    };
    generate_reports_core(None, mode, data_dir, db, request, &filter, &token).await
}

fn send_batch_status(
    channel: &Channel<BatchReportEvent>,
    item: &BatchReportItem,
    status: &str,
    error: Option<String>,
) {
    let _ = channel.send(BatchReportEvent {
        date_from: item.date_from.clone(),
        date_to: item.date_to.clone(),
        status: status.to_string(),
        error,
    });
}

/// 批量报告在 Rust 中并发执行；Channel 只向前端投递可渲染的状态变化。
/// 分作者开启时,单个时段会产出多位作者各自的一份报告(全部成功才算 done)。
#[tauri::command]
pub async fn ai_generate_batch_reports(
    app: AppHandle,
    db: State<'_, Db>,
    request: GenerateBatchReportsRequest,
    on_event: Channel<BatchReportEvent>,
) -> AppResult<()> {
    let run = RegisteredRun::new(request.run_id.clone());
    // 模式在派发任何时段之前校验:非法作者模式不该只让每个时段各自失败一次
    let filter = parse_author_filter(&request.author_mode, &request.authors)?;
    let concurrency = request.concurrency.clamp(1, 8);
    let data_dir = crate::app_data_dir(&app)?;
    let pending: Vec<BatchReportItem> = request
        .items
        .iter()
        .filter(|item| item.status == "pending")
        .cloned()
        .collect();
    let project_ids = request.project_ids.clone();
    let authors = request.authors.clone();
    let split_by_author = request.split_by_author;
    let language = request.language.clone();
    let period_type = request.period_type.clone();

    stream::iter(pending)
        .for_each_concurrent(concurrency, |item| {
            let app = app.clone();
            let db = &db;
            let data_dir = &data_dir;
            let token = run.token.clone();
            let project_ids = project_ids.clone();
            let filter = filter.clone();
            let authors = authors.clone();
            let language = language.clone();
            let period_type = period_type.clone();
            let on_event = on_event.clone();
            async move {
                if token.is_cancelled() {
                    send_batch_status(&on_event, &item, "cancelled", None);
                    return;
                }
                send_batch_status(&on_event, &item, "running", None);
                let outcome = async {
                    let single = GenerateAndSaveReportRequest {
                        run_id: String::new(),
                        project_ids: project_ids.clone(),
                        date_from: item.date_from.clone(),
                        date_to: item.date_to.clone(),
                        range_label: item.label.clone(),
                        author_mode: filter_mode(&filter),
                        authors: authors.clone(),
                        split_by_author,
                        language: language.clone(),
                        period_type: period_type.clone(),
                    };
                    let reports = generate_reports_core(
                        Some(&app),
                        ReportHookMode::Desktop,
                        data_dir,
                        db,
                        &single,
                        &filter,
                        &token,
                    )
                    .await?;
                    if token.is_cancelled() {
                        return Ok::<_, AppError>(false);
                    }
                    Ok(!reports.is_empty())
                }
                .await;
                match outcome {
                    Ok(true) => send_batch_status(&on_event, &item, "done", None),
                    Ok(false) if token.is_cancelled() => {
                        send_batch_status(&on_event, &item, "cancelled", None)
                    }
                    Ok(false) => send_batch_status(&on_event, &item, "skipped-no-commits", None),
                    Err(_) if token.is_cancelled() => {
                        send_batch_status(&on_event, &item, "cancelled", None)
                    }
                    Err(error) => {
                        send_batch_status(&on_event, &item, "failed", Some(error.to_string()))
                    }
                }
            }
        })
        .await;
    Ok(())
}

/// 把解析后的过滤器还原成落库用的 author_mode 字符串(保持 me/all/custom 三值)。
fn filter_mode(filter: &AuthorFilter) -> String {
    match filter {
        AuthorFilter::Me => MODE_ME.to_string(),
        AuthorFilter::All => MODE_ALL.to_string(),
        AuthorFilter::Custom(_) => MODE_CUSTOM.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::report::{parse_author_filter, AuthorFilter};

    fn project(id: i64, name: &str) -> ReportProject {
        ReportProject {
            id,
            path: format!("/tmp/{name}"),
            name: name.to_string(),
            description: String::new(),
        }
    }

    #[test]
    fn manual_report_hook_context_uses_project_work_dir_and_manual_source() {
        let ctx = report_hook_context(&project(7, "demo"), "before_report", "manual");
        assert_eq!(ctx.project_id, 7);
        assert_eq!(ctx.project_name, "demo");
        assert_eq!(ctx.work_dir, Some(crate::path_util::clean_str("/tmp/demo")));
        assert_eq!(ctx.stage, "before_report");
        assert_eq!(ctx.trigger_source, "manual");
        assert_eq!(ctx.report_schedule_name, None);
    }

    fn commit(subject: &str, author: &str) -> GitCommitInfo {
        GitCommitInfo {
            hash: subject.to_string(),
            author: author.to_string(),
            date: "2026-12-03 10:00:00".to_string(),
            subject: subject.to_string(),
        }
    }

    fn author(name: &str, email: &str) -> GitAuthor {
        GitAuthor {
            name: name.to_string(),
            email: email.to_string(),
        }
    }

    fn collected() -> Vec<ProjectCommitsWithAuthors> {
        vec![
            (
                project(1, "alpha"),
                vec![
                    (commit("a1", "Alice"), author("Alice", "alice@corp.com")),
                    (commit("a2", "Alice"), author("Alice", "alice@home.com")),
                ],
            ),
            (
                project(2, "beta"),
                vec![(commit("b1", "Alice"), author("Alice", "alice@corp.com"))],
            ),
        ]
    }

    #[test]
    fn summary_group_covers_the_union_of_selected_authors() {
        let filter = parse_author_filter(
            "custom",
            &[
                author("Alice", "alice@corp.com"),
                author("Alice", "alice@home.com"),
            ],
        )
        .unwrap();
        // 关掉分作者开关:一份覆盖作者并集的汇总报告
        let groups = build_report_groups(&filter, false, collected());
        assert_eq!(groups.len(), 1);
        assert!(groups[0].author.is_none());
        assert_eq!(groups[0].commit_data.len(), 2);
        assert_eq!(groups[0].commit_data[0].commits.len(), 2);
        assert_eq!(groups[0].commit_data[1].commits.len(), 1);
    }

    #[test]
    fn split_groups_produce_one_report_per_author() {
        let filter = parse_author_filter(
            "custom",
            &[
                author("Alice", "alice@corp.com"),
                author("Alice", "alice@home.com"),
                author("Bob", "bob@example.com"),
            ],
        )
        .unwrap();
        let groups = build_report_groups(&filter, true, collected());
        // 同名不同 email 各自一份;无提交的 Bob 不产生空报告
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].author, Some(author("Alice", "alice@corp.com")));
        assert_eq!(groups[0].commit_data.len(), 2);
        assert_eq!(groups[0].commit_data[0].commits[0].subject, "a1");
        assert_eq!(groups[1].author, Some(author("Alice", "alice@home.com")));
        assert_eq!(groups[1].commit_data.len(), 1);
        assert_eq!(groups[1].commit_data[0].commits[0].subject, "a2");
    }

    #[test]
    fn split_is_ignored_for_legacy_modes() {
        for mode in ["all", "me"] {
            let filter = parse_author_filter(mode, &[]).unwrap();
            let groups = build_report_groups(&filter, true, collected());
            assert_eq!(groups.len(), 1, "mode={mode} 必须保持单份汇总报告");
            assert!(groups[0].author.is_none());
        }
    }

    #[test]
    fn no_commits_yields_no_groups() {
        let filter = AuthorFilter::All;
        let groups = build_report_groups(&filter, false, Vec::new());
        assert!(groups.is_empty());
        // 有项目但都没有提交(被过滤掉)同样是空
        let empty = vec![(project(1, "alpha"), Vec::new())];
        assert!(build_report_groups(&filter, false, empty).is_empty());
    }
}
