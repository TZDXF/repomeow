//! Hook 动作解析与执行:模板渲染、环境变量、各类命令构建、Webhook/AI 动作与失败通知。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::{Client, Method};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Manager};

use crate::ai::sdk;
use crate::commands::script;
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{HookTriggerContext, ProjectHook};
use crate::path_util::clean_str;

const AI_CHANGED_FILES_PREVIEW: usize = 200;
const AI_OUTPUT_MAX_CHARS: usize = 12000;
const WEBHOOK_BODY_MAX_CHARS: usize = 8000;
const WEBHOOK_ERROR_BODY_MAX_CHARS: usize = 500;

/// 模板变量替换:{{PROJECT_PATH}} {{WORK_DIR}} {{BRANCH}} {{OLD_HEAD}} {{NEW_HEAD}}
/// {{CHANGED_FILES}}(空格连接) {{WIKI_UPDATED_PAGES}} {{TRIGGER_SOURCE}} {{STAGE}}。
pub(crate) fn render_template(template: &str, ctx: &HookTriggerContext) -> String {
    let work_dir = ctx.work_dir.as_deref().unwrap_or(&ctx.project_path);
    template
        .replace("{{PROJECT_PATH}}", &ctx.project_path)
        .replace("{{WORK_DIR}}", work_dir)
        .replace("{{BRANCH}}", ctx.branch.as_deref().unwrap_or(""))
        .replace("{{OLD_HEAD}}", ctx.old_head.as_deref().unwrap_or(""))
        .replace("{{NEW_HEAD}}", ctx.new_head.as_deref().unwrap_or(""))
        .replace("{{CHANGED_FILES}}", &ctx.changed_files.join(" "))
        .replace("{{WIKI_UPDATED_PAGES}}", &ctx.wiki_updated_pages.join(" "))
        .replace("{{TRIGGER_SOURCE}}", &ctx.trigger_source)
        .replace("{{STAGE}}", &ctx.stage)
}

/// 构造注入命令进程的环境变量(REPOMEOW_HOOK_STAGE / REPOMEOW_TRIGGER_SOURCE / REPOMEOW_PROJECT_PATH /
/// REPOMEOW_WORK_DIR / REPOMEOW_BRANCH / REPOMEOW_OLD_HEAD / REPOMEOW_NEW_HEAD /
/// REPOMEOW_CHANGED_FILES(换行连接) / REPOMEOW_WIKI_UPDATED_PAGES(换行连接))。
pub(crate) fn build_hook_env(ctx: &HookTriggerContext) -> Vec<(String, String)> {
    let work_dir = ctx.work_dir.as_deref().unwrap_or(&ctx.project_path);
    [
        ("REPOMEOW_HOOK_STAGE", ctx.stage.as_str()),
        ("REPOMEOW_TRIGGER_SOURCE", ctx.trigger_source.as_str()),
        ("REPOMEOW_PROJECT_PATH", ctx.project_path.as_str()),
        ("REPOMEOW_WORK_DIR", work_dir),
        ("REPOMEOW_BRANCH", ctx.branch.as_deref().unwrap_or("")),
        ("REPOMEOW_OLD_HEAD", ctx.old_head.as_deref().unwrap_or("")),
        ("REPOMEOW_NEW_HEAD", ctx.new_head.as_deref().unwrap_or("")),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .chain([
        (
            "REPOMEOW_CHANGED_FILES".to_string(),
            ctx.changed_files.join("\n"),
        ),
        (
            "REPOMEOW_WIKI_UPDATED_PAGES".to_string(),
            ctx.wiki_updated_pages.join("\n"),
        ),
    ])
    .collect()
}

/// 解析命令型 Hook(packageScript / customCommand / inlineCommand / dockerCompose):
/// 入参 base_cwd 为触发上下文的基础工作目录,args_rendered 为模板替换后的附加参数。
/// 返回 (完整命令字符串, 绝对工作目录)。
pub(crate) fn resolve_command_action(
    base_cwd: &str,
    hook: &ProjectHook,
    args_rendered: &str,
) -> AppResult<(String, String)> {
    if hook.kind == "customCommand" {
        // 该签名不带 &Connection(见 runner 约定),只读打开同一个 SQLite 库按 id+project_id 查询当前命令文本。
        let db_path = default_projects_db_path()?;
        let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        return resolve_command_action_with_conn(&conn, base_cwd, hook, args_rendered);
    }
    resolve_command_inner(base_cwd, hook, args_rendered, None)
}

/// 供已持有数据库连接的调用方/测试复用完整解析逻辑(customCommand 不另开连接)。
pub(crate) fn resolve_command_action_with_conn(
    conn: &Connection,
    base_cwd: &str,
    hook: &ProjectHook,
    args_rendered: &str,
) -> AppResult<(String, String)> {
    resolve_command_inner(base_cwd, hook, args_rendered, Some(conn))
}

fn resolve_command_inner(
    base_cwd: &str,
    hook: &ProjectHook,
    args_rendered: &str,
    conn: Option<&Connection>,
) -> AppResult<(String, String)> {
    let base_clean = clean_str(base_cwd);
    let args = args_rendered.trim();
    match hook.kind.as_str() {
        "packageScript" => {
            let (dir, name) = hook
                .target_key
                .split_once('\n')
                .ok_or_else(|| command_not_found(hook, &hook.target_key))?;
            let name = name.trim();
            if name.is_empty() {
                return Err(command_not_found(hook, &hook.target_key));
            }
            let relative =
                safe_relative_dir(dir).ok_or_else(|| command_not_found(hook, &hook.target_key))?;
            let package_dir = Path::new(&base_clean).join(&relative);
            let content = std::fs::read_to_string(package_dir.join("package.json"))
                .map_err(|_| command_not_found(hook, &hook.target_key))?;
            let (_, declared, scripts) = script::parse_package_json(&content)
                .ok_or_else(|| command_not_found(hook, &hook.target_key))?;
            if !scripts.iter().any(|item| item.name == name) {
                return Err(command_not_found(hook, &hook.target_key));
            }
            let manager = script::resolve_package_manager(declared.as_deref(), &package_dir);
            let mut command = format!("{manager} run {name}");
            if !args.is_empty() {
                command.push_str(&format!(" -- {args}"));
            }
            let default_cwd = clean_str(&package_dir.to_string_lossy());
            let cwd = effective_cwd(&base_clean, &default_cwd, &hook.working_dir);
            Ok((command, cwd))
        }
        "customCommand" => {
            let conn = conn.ok_or_else(|| command_not_found(hook, &hook.target_key))?;
            let command_id = hook
                .target_key
                .trim()
                .parse::<i64>()
                .map_err(|_| command_not_found(hook, &hook.target_key))?;
            let command: String = conn
                .query_row(
                    "SELECT command FROM custom_commands WHERE id = ?1 AND project_id = ?2",
                    params![command_id, hook.project_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| command_not_found(hook, &hook.target_key))?;
            let command = command.trim_end();
            if command.trim().is_empty() {
                return Err(command_not_found(hook, &hook.target_key));
            }
            let full = append_args(command, args);
            let cwd = effective_cwd(&base_clean, &base_clean, &hook.working_dir);
            Ok((full, cwd))
        }
        "inlineCommand" => {
            let command = hook.target_key.trim();
            if command.is_empty() {
                return Err(AppError::coded(
                    ErrorCode::HookInvalidConfig,
                    "empty inline command",
                ));
            }
            let full = append_args(command, args);
            let cwd = effective_cwd(&base_clean, &base_clean, &hook.working_dir);
            Ok((full, cwd))
        }
        "dockerCompose" => {
            let relative_file = safe_relative_file(&hook.target_key)
                .ok_or_else(|| AppError::coded(ErrorCode::HookInvalidConfig, &hook.target_key))?;
            let cfg: DockerComposeConfig = parse_action_config(&hook.action_config)?;
            let command = build_compose_command(&relative_file, &cfg, args)?;
            let cwd = effective_cwd(&base_clean, &base_clean, &hook.working_dir);
            Ok((command, cwd))
        }
        other => Err(AppError::coded(ErrorCode::HookKindUnknown, other)),
    }
}

fn command_not_found(hook: &ProjectHook, target: &str) -> AppError {
    AppError::coded(
        ErrorCode::HookCommandNotFound,
        format!("{}: {}", hook.kind, target.trim()),
    )
}

fn append_args(command: &str, args: &str) -> String {
    if args.is_empty() {
        command.to_string()
    } else {
        format!("{command} {args}")
    }
}

fn effective_cwd(base_clean: &str, default_cwd: &str, working_dir: &str) -> String {
    let work = working_dir.trim();
    if work.is_empty() {
        default_cwd.to_string()
    } else {
        clean_str(&Path::new(base_clean).join(work).to_string_lossy())
    }
}

/// 校验工作目录仅含普通相对路径段,拒绝绝对路径与 `..`。
fn safe_relative_dir(dir: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in Path::new(dir.trim()).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

fn safe_relative_file(file: &str) -> Option<String> {
    let trimmed = file.trim();
    if trimmed.is_empty() {
        return None;
    }
    let relative = safe_relative_dir(trimmed)?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

#[cfg(windows)]
fn home_dir_from_env() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let drive = std::env::var_os("HOMEDRIVE")?;
            let path = std::env::var_os("HOMEPATH")?;
            Some(PathBuf::from(drive).join(path))
        })
}

#[cfg(not(windows))]
fn home_dir_from_env() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn default_projects_db_path() -> AppResult<PathBuf> {
    let root = if let Some(dir) =
        std::env::var_os("REPOMEOW_DATA_DIR").filter(|value| !value.is_empty())
    {
        PathBuf::from(dir)
    } else {
        home_dir_from_env()
            .map(|home| home.join(crate::APP_DATA_DIR_NAME))
            .ok_or_else(|| {
                AppError::coded(ErrorCode::DbError, "projects.db data root unavailable")
            })?
    };
    Ok(root.join("projects.db"))
}

#[derive(Debug, Deserialize)]
struct DockerComposeConfig {
    #[serde(default = "default_compose_action")]
    action: String,
    #[serde(default)]
    services: Vec<String>,
    #[serde(default)]
    build: bool,
}

impl Default for DockerComposeConfig {
    fn default() -> Self {
        Self {
            action: default_compose_action(),
            services: Vec::new(),
            build: false,
        }
    }
}

fn default_compose_action() -> String {
    "up".to_string()
}

fn parse_action_config<T: DeserializeOwned + Default>(raw: &str) -> AppResult<T> {
    if raw.trim().is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(raw).map_err(|error| {
        AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("action_config JSON: {error}"),
        )
    })
}

fn quote_shell_arg(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        if matches!(ch, '"' | '`' | '$') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn build_compose_command(
    compose_file: &str,
    cfg: &DockerComposeConfig,
    args: &str,
) -> AppResult<String> {
    if !matches!(
        cfg.action.as_str(),
        "up" | "down" | "restart" | "build" | "pull" | "stop"
    ) {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("docker action: {}", cfg.action),
        ));
    }
    let mut command = format!(
        "docker compose -f {} {}",
        quote_shell_arg(compose_file),
        cfg.action
    );
    if cfg.action == "up" {
        command.push_str(" -d");
        if cfg.build {
            command.push_str(" --build");
        }
    }
    for service in &cfg.services {
        let service = service.trim();
        if service.is_empty()
            || service.starts_with('-')
            || service.chars().any(|ch| matches!(ch, '\r' | '\n'))
        {
            return Err(AppError::coded(
                ErrorCode::HookInvalidConfig,
                format!("docker service: {service}"),
            ));
        }
        command.push(' ');
        command.push_str(&quote_shell_arg(service));
    }
    if !args.is_empty() {
        command.push(' ');
        command.push_str(args);
    }
    Ok(command)
}

#[derive(Debug)]
struct PreparedWebhookRequest {
    url: String,
    method: Method,
    headers: HeaderMap,
    body: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WebhookActionConfig {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    body: String,
}

fn parse_webhook_url(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            "empty webhook url",
        ));
    }
    // 先做字符串首段非空检查:`Url::parse("https:///x")` 会按 WHATWG 规则把 x 归一化成 host。
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &trimmed["https://".len()..]
    } else if lower.starts_with("http://") {
        &trimmed["http://".len()..]
    } else {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("webhook url scheme: {trimmed}"),
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("webhook url host empty: {trimmed}"),
        ));
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|error| {
        AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("webhook url: {error}"),
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none_or(str::is_empty) {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("webhook url host/scheme: {trimmed}"),
        ));
    }
    Ok(trimmed.to_string())
}

fn webhook_host_label(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| {
            let host = parsed.host_str()?.to_string();
            Some(match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| "unknown-host".to_string())
}

fn prepare_webhook_request(
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> AppResult<PreparedWebhookRequest> {
    let url = parse_webhook_url(&hook.target_key)?;
    let cfg: WebhookActionConfig = parse_action_config(&hook.action_config)?;
    let method_text = cfg
        .method
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("POST")
        .to_ascii_uppercase();
    if !matches!(
        method_text.as_str(),
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE"
    ) {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            format!("webhook method: {method_text}"),
        ));
    }
    let method = Method::from_bytes(method_text.as_bytes()).map_err(|error| {
        AppError::coded(ErrorCode::HookInvalidConfig, format!("method: {error}"))
    })?;

    let mut headers = HeaderMap::new();
    for (key, value) in &cfg.headers {
        if key.contains(':') || key.contains(['\r', '\n']) {
            return Err(AppError::coded(
                ErrorCode::HookInvalidConfig,
                format!("webhook header name: {key}"),
            ));
        }
        let name = HeaderName::from_bytes(key.as_bytes()).map_err(|error| {
            AppError::coded(
                ErrorCode::HookInvalidConfig,
                format!("webhook header {key}: {error}"),
            )
        })?;
        let header_value = HeaderValue::from_str(value).map_err(|error| {
            AppError::coded(
                ErrorCode::HookInvalidConfig,
                format!("webhook header {key}: {error}"),
            )
        })?;
        headers.insert(name, header_value);
    }

    let rendered_body = render_template(&cfg.body, ctx);
    let body_trimmed = rendered_body.trim();
    let has_body = !body_trimmed.is_empty();
    let body = if (method == Method::GET || method == Method::DELETE) && !has_body {
        None
    } else if has_body {
        if !headers.contains_key(CONTENT_TYPE) {
            let content_type = if body_trimmed.starts_with('{') || body_trimmed.starts_with('[') {
                "application/json"
            } else {
                "text/plain; charset=utf-8"
            };
            headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
        }
        Some(rendered_body)
    } else {
        let payload = json!({
            "event": "hook",
            "stage": ctx.stage,
            "project": ctx.project_name,
            "hook": hook_display_label(hook),
            "branch": ctx.branch,
            "oldHead": ctx.old_head,
            "newHead": ctx.new_head,
            "triggerSource": ctx.trigger_source,
        });
        let json_body = serde_json::to_string(&payload).map_err(|error| {
            AppError::coded(
                ErrorCode::HookActionFailed,
                format!("webhook body json: {error}"),
            )
        })?;
        if !headers.contains_key(CONTENT_TYPE) {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        Some(json_body)
    };

    Ok(PreparedWebhookRequest {
        url,
        method,
        headers,
        body,
    })
}

async fn execute_webhook(hook: &ProjectHook, ctx: &HookTriggerContext) -> AppResult<String> {
    let prepared = prepare_webhook_request(hook, ctx)?;
    let host = webhook_host_label(&prepared.url);
    let client = Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| {
            AppError::coded(
                ErrorCode::HookActionFailed,
                format!("{host}: {}", error.without_url()),
            )
        })?;
    let mut builder = client
        .request(prepared.method, &prepared.url)
        .headers(prepared.headers);
    if let Some(body) = prepared.body {
        builder = builder.body(body);
    }
    let response = builder.send().await.map_err(|error| {
        AppError::coded(
            ErrorCode::HookActionFailed,
            format!("{host}: {}", error.without_url()),
        )
    })?;
    let status = response.status();
    let text = response.text().await.map_err(|error| {
        AppError::coded(
            ErrorCode::HookActionFailed,
            format!("{host}: {}", error.without_url()),
        )
    })?;
    if !status.is_success() {
        return Err(AppError::coded(
            ErrorCode::HookActionFailed,
            format!(
                "{host} HTTP {}: {}",
                status.as_u16(),
                truncate_chars(&text, WEBHOOK_ERROR_BODY_MAX_CHARS)
            ),
        ));
    }
    Ok(truncate_chars(&text, WEBHOOK_BODY_MAX_CHARS))
}

#[derive(Debug, Deserialize)]
struct AiPromptActionConfig {
    #[serde(rename = "systemPrompt", default)]
    system_prompt: Option<String>,
    #[serde(rename = "maxOutputTokens", default = "default_ai_max_output_tokens")]
    max_output_tokens: u32,
    #[serde(default = "default_ai_purpose")]
    purpose: String,
}

impl Default for AiPromptActionConfig {
    fn default() -> Self {
        Self {
            system_prompt: None,
            max_output_tokens: default_ai_max_output_tokens(),
            purpose: default_ai_purpose(),
        }
    }
}

fn default_ai_max_output_tokens() -> u32 {
    2000
}

fn default_ai_purpose() -> String {
    "chat".to_string()
}

fn build_ai_user_prompt(hook: &ProjectHook, ctx: &HookTriggerContext) -> AppResult<String> {
    let rendered = render_template(&hook.target_key, ctx);
    if rendered.trim().is_empty() {
        return Err(AppError::coded(
            ErrorCode::HookInvalidConfig,
            "empty aiPrompt template",
        ));
    }
    let mut prompt = rendered;
    prompt.push_str("\n\n---\n### RepoMeow Hook 上下文\n");
    prompt.push_str(&format!("- 项目路径: {}\n", ctx.project_path));
    prompt.push_str(&format!(
        "- 工作目录: {}\n",
        ctx.work_dir.as_deref().unwrap_or(&ctx.project_path)
    ));
    prompt.push_str(&format!(
        "- 分支: {}\n",
        ctx.branch.as_deref().unwrap_or("")
    ));
    prompt.push_str(&format!(
        "- 旧 HEAD: {}\n- 新 HEAD: {}\n",
        ctx.old_head.as_deref().unwrap_or(""),
        ctx.new_head.as_deref().unwrap_or("")
    ));
    prompt.push_str(&format!(
        "- 触发来源: {}\n- 阶段: {}\n",
        ctx.trigger_source, ctx.stage
    ));
    if let Some(schedule) = ctx
        .report_schedule_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        prompt.push_str(&format!("- 定时报告: {schedule}\n"));
    }

    prompt.push_str(&format!("- 变更文件(共 {} 个):\n", ctx.changed_files.len()));
    for file in ctx.changed_files.iter().take(AI_CHANGED_FILES_PREVIEW) {
        prompt.push_str(&format!("  - {file}\n"));
    }
    if ctx.changed_files.len() > AI_CHANGED_FILES_PREVIEW {
        prompt.push_str(&format!(
            "  - ……其余 {} 个文件未列出\n",
            ctx.changed_files.len() - AI_CHANGED_FILES_PREVIEW
        ));
    }
    prompt.push_str(&format!(
        "- Wiki 更新页面(共 {} 个):\n",
        ctx.wiki_updated_pages.len()
    ));
    for page in &ctx.wiki_updated_pages {
        prompt.push_str(&format!("  - {page}\n"));
    }
    Ok(prompt)
}

async fn execute_ai_prompt(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> AppResult<String> {
    let cfg: AiPromptActionConfig = parse_action_config(&hook.action_config)?;
    let purpose = cfg.purpose.trim();
    let purpose = if purpose.is_empty() {
        default_ai_purpose()
    } else {
        purpose.to_string()
    };
    let user_prompt = build_ai_user_prompt(hook, ctx)?;
    let config = sdk::load_config_for(app, &purpose);
    let db = app.state::<Db>();
    execute_ai_prompt_with_config(db.inner(), config, cfg, user_prompt).await
}

async fn execute_ai_prompt_with_config(
    db: &Db,
    config: sdk::AiConfig,
    cfg: AiPromptActionConfig,
    user_prompt: String,
) -> AppResult<String> {
    let max_output_tokens = cfg.max_output_tokens.clamp(256, 16384);
    let system_prompt = cfg
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let started = Instant::now();
    let output = sdk::chat(
        &config,
        system_prompt,
        &user_prompt,
        false,
        Some(max_output_tokens),
        None,
    )
    .await?;
    let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    crate::commands::ai::record_usage(db, "hook_ai", &config.ai_model, &output, duration_ms);

    let text = output.text.trim();
    if text.is_empty() {
        return Err(AppError::coded(ErrorCode::HookActionFailed, "AI 返回为空"));
    }
    Ok(truncate_chars(text, AI_OUTPUT_MAX_CHARS))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn hook_display_label(hook: &ProjectHook) -> String {
    let label = hook.label.trim();
    if !label.is_empty() {
        return label.to_string();
    }
    match hook.kind.as_str() {
        "webhook" | "inlineCommand" | "aiPrompt" => hook.kind.clone(),
        _ => hook.target_key.trim().to_string(),
    }
}

/// 无窗口执行非命令型 Hook(webhook / aiPrompt);AI 配置直接从 data_dir 读取。
pub(crate) async fn execute_non_command_action_headless(
    db: &Db,
    data_dir: &std::path::Path,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> AppResult<String> {
    match hook.kind.as_str() {
        "webhook" => execute_webhook(hook, ctx).await,
        "aiPrompt" => {
            let cfg: AiPromptActionConfig = parse_action_config(&hook.action_config)?;
            let purpose = cfg.purpose.trim();
            let purpose = if purpose.is_empty() {
                default_ai_purpose()
            } else {
                purpose.to_string()
            };
            let user_prompt = build_ai_user_prompt(hook, ctx)?;
            let config = sdk::load_config_at(data_dir, &purpose).normalized();
            execute_ai_prompt_with_config(db, config, cfg, user_prompt).await
        }
        other => Err(AppError::coded(ErrorCode::HookKindUnknown, other)),
    }
}

/// 执行非命令型 Hook(webhook / aiPrompt),成功返回 output_summary(截断到安全长度),失败返回 AppError。
pub(crate) async fn execute_non_command_action(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> AppResult<String> {
    match hook.kind.as_str() {
        "webhook" => execute_webhook(hook, ctx).await,
        "aiPrompt" => execute_ai_prompt(app, hook, ctx).await,
        other => Err(AppError::coded(ErrorCode::HookKindUnknown, other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn sample_hook(kind: &str, target_key: &str) -> ProjectHook {
        ProjectHook {
            id: 1,
            project_id: 42,
            stage: "code_update".to_string(),
            kind: kind.to_string(),
            target_key: target_key.to_string(),
            label: "测试 Hook".to_string(),
            args: String::new(),
            action_config: String::new(),
            working_dir: String::new(),
            enabled: true,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn sample_ctx() -> HookTriggerContext {
        HookTriggerContext {
            project_id: 42,
            project_name: "Demo".to_string(),
            project_path: "/repo/demo".to_string(),
            work_dir: Some("/repo/demo-wt".to_string()),
            branch: Some("feature/x".to_string()),
            trigger_source: "automatic".to_string(),
            stage: "code_update".to_string(),
            old_head: Some("aaa".to_string()),
            new_head: Some("bbb".to_string()),
            changed_files: vec!["src/a.rs".to_string(), "src/b.rs".to_string()],
            wiki_updated_pages: vec!["概览".to_string(), "API".to_string()],
            report_schedule_name: Some("日报".to_string()),
        }
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let stamp = crate::time_util::now_ts_nanos();
        let dir = std::env::temp_dir().join(format!(
            "repomeow-hook-actions-{label}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn template_and_env_render_all_tokens() {
        let mut ctx = sample_ctx();
        let rendered = render_template(
            "{{PROJECT_PATH}}|{{WORK_DIR}}|{{BRANCH}}|{{OLD_HEAD}}|{{NEW_HEAD}}|{{CHANGED_FILES}}|{{WIKI_UPDATED_PAGES}}|{{TRIGGER_SOURCE}}|{{STAGE}}|{{PROJECT_PATH}}|{{UNKNOWN}}",
            &ctx,
        );
        assert_eq!(
            rendered,
            "/repo/demo|/repo/demo-wt|feature/x|aaa|bbb|src/a.rs src/b.rs|概览 API|automatic|code_update|/repo/demo|{{UNKNOWN}}"
        );
        let env: HashMap<String, String> = build_hook_env(&ctx).into_iter().collect();
        assert_eq!(env["REPOMEOW_WORK_DIR"], "/repo/demo-wt");
        assert_eq!(env["REPOMEOW_CHANGED_FILES"], "src/a.rs\nsrc/b.rs");
        assert_eq!(env["REPOMEOW_WIKI_UPDATED_PAGES"], "概览\nAPI");

        ctx.work_dir = None;
        ctx.branch = None;
        assert!(render_template("{{WORK_DIR}}", &ctx).contains("/repo/demo"));
        assert!(render_template("{{BRANCH}}", &ctx).is_empty());
        let env: HashMap<String, String> = build_hook_env(&ctx).into_iter().collect();
        assert_eq!(env["REPOMEOW_BRANCH"], "");
        assert_eq!(env["REPOMEOW_WORK_DIR"], "/repo/demo");
    }

    #[test]
    fn package_script_and_inline_resolve_commands_and_cwd() {
        let dir = unique_temp_dir("pkg");
        let sub = dir.join("packages").join("web");
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join("package.json"),
            r#"{"name":"web","packageManager":"pnpm@11.10.0","scripts":{"build":"vite build"}}"#,
        )
        .unwrap();
        let base = dir.to_string_lossy().to_string();

        let hook = sample_hook("packageScript", "packages/web\nbuild");
        let (command, cwd) = resolve_command_action(&base, &hook, " --watch ").unwrap();
        assert_eq!(command, "pnpm run build -- --watch");
        assert_eq!(cwd, clean_str(&sub.to_string_lossy()));

        let mut with_wd = hook.clone();
        with_wd.working_dir = "other-dir".to_string();
        let (_, cwd) = resolve_command_action(&base, &with_wd, "").unwrap();
        assert_eq!(cwd, clean_str(&dir.join("other-dir").to_string_lossy()));

        let missing = sample_hook("packageScript", "packages/web\nlint");
        let err = resolve_command_action(&base, &missing, "").unwrap_err();
        assert!(err.is_code(ErrorCode::HookCommandNotFound));
        let traversal = sample_hook("packageScript", "../outside\nbuild");
        assert!(resolve_command_action(&base, &traversal, "")
            .unwrap_err()
            .is_code(ErrorCode::HookCommandNotFound));

        let inline = sample_hook("inlineCommand", "echo hello");
        let (command, _) = resolve_command_action(&base, &inline, "--flag").unwrap();
        assert_eq!(command, "echo hello --flag");
        assert!(
            resolve_command_action(&base, &sample_hook("inlineCommand", "  "), "")
                .unwrap_err()
                .is_code(ErrorCode::HookInvalidConfig)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_command_queries_by_id_and_project_id() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE custom_commands (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, command TEXT NOT NULL);
             INSERT INTO custom_commands (id, project_id, command) VALUES (7, 42, 'pnpm run dev'), (8, 99, 'other-project');",
        )
        .unwrap();
        let hook = sample_hook("customCommand", "7");
        let (command, cwd) =
            resolve_command_action_with_conn(&conn, "/repo/demo/", &hook, " --host 0.0.0.0")
                .unwrap();
        assert_eq!(command, "pnpm run dev --host 0.0.0.0");
        assert_eq!(cwd, clean_str("/repo/demo"));

        assert!(resolve_command_action_with_conn(
            &conn,
            "/repo/demo",
            &sample_hook("customCommand", "8"),
            ""
        )
        .unwrap_err()
        .is_code(ErrorCode::HookCommandNotFound));
        assert!(resolve_command_action_with_conn(
            &conn,
            "/repo/demo",
            &sample_hook("customCommand", "abc"),
            ""
        )
        .unwrap_err()
        .is_code(ErrorCode::HookCommandNotFound));
    }

    #[test]
    fn docker_compose_builds_actions_and_rejects_unsafe_config() {
        let mut hook = sample_hook("dockerCompose", "deploy/docker-compose.yml");
        hook.working_dir = "deploy".to_string();

        // docker 的 compose 文件相对 cwd 解析,这里 target_key 直接传给 -f。
        hook.action_config = String::new();
        let (cmd, cwd) = resolve_command_action("/repo", &hook, "").unwrap();
        assert_eq!(
            cmd,
            r#"docker compose -f "deploy/docker-compose.yml" up -d"#
        );
        assert_eq!(cwd, clean_str("/repo/deploy"));

        hook.action_config = r#"{"action":"up","build":true,"services":["web","worker"]}"#.into();
        let (cmd, _) = resolve_command_action("/repo", &hook, "--force-recreate").unwrap();
        assert_eq!(
            cmd,
            r#"docker compose -f "deploy/docker-compose.yml" up -d --build "web" "worker" --force-recreate"#
        );

        for action in ["down", "restart", "build", "pull", "stop"] {
            hook.action_config = format!(r#"{{"action":"{action}","build":true}}"#);
            let (cmd, _) = resolve_command_action("/repo", &hook, "").unwrap();
            assert_eq!(
                cmd,
                format!(r#"docker compose -f "deploy/docker-compose.yml" {action}"#)
            );
        }

        hook.action_config = r#"{"action":"up","services":["-v"]}"#.into();
        assert!(resolve_command_action("/repo", &hook, "")
            .unwrap_err()
            .is_code(ErrorCode::HookInvalidConfig));
        hook.action_config = r#"{"action":"up","services":["  "]}"#.into();
        assert!(resolve_command_action("/repo", &hook, "")
            .unwrap_err()
            .is_code(ErrorCode::HookInvalidConfig));
        hook.action_config = r#"{"action":"exec"}"#.into();
        assert!(resolve_command_action("/repo", &hook, "")
            .unwrap_err()
            .is_code(ErrorCode::HookInvalidConfig));
        hook.action_config = String::new();
        assert!(
            resolve_command_action("/repo", &sample_hook("dockerCompose", "../x.yml"), "")
                .unwrap_err()
                .is_code(ErrorCode::HookInvalidConfig)
        );
        assert!(
            resolve_command_action("/repo", &sample_hook("dockerCompose", "/abs.yml"), "")
                .unwrap_err()
                .is_code(ErrorCode::HookInvalidConfig)
        );
    }

    #[test]
    fn webhook_config_url_method_headers_and_default_body() {
        let mut ctx = sample_ctx();
        ctx.branch = None;
        let mut hook = sample_hook("webhook", "https://example.com/hook?token=secret");

        let default_req = prepare_webhook_request(&hook, &ctx).unwrap();
        assert_eq!(default_req.method, Method::POST);
        assert_eq!(
            default_req.headers.get(CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let payload: serde_json::Value =
            serde_json::from_str(default_req.body.as_deref().unwrap()).unwrap();
        assert_eq!(payload["event"], "hook");
        assert_eq!(payload["stage"], "code_update");
        assert_eq!(payload["project"], "Demo");
        assert_eq!(payload["branch"], serde_json::Value::Null);
        assert_eq!(payload["newHead"], "bbb");

        hook.action_config = r#"{"method":"get","headers":{"X-Custom":"1"}}"#.into();
        let get_req = prepare_webhook_request(&hook, &ctx).unwrap();
        assert_eq!(get_req.method, Method::GET);
        assert!(get_req.body.is_none());
        assert_eq!(get_req.headers.get("X-Custom").unwrap(), "1");

        hook.action_config = r#"{"method":"delete"}"#.into();
        assert!(prepare_webhook_request(&hook, &ctx).unwrap().body.is_none());

        hook.action_config = r#"{"method":"PUT","body":"{\"branch\":\"{{BRANCH}}\"}"}"#.into();
        let put_req = prepare_webhook_request(&hook, &ctx).unwrap();
        assert_eq!(put_req.method, Method::PUT);
        assert_eq!(put_req.body.as_deref(), Some(r#"{"branch":""}"#));
        assert_eq!(
            put_req.headers.get(CONTENT_TYPE).unwrap(),
            "application/json"
        );

        hook.action_config = r#"{"method":"patch","body":"plain {{STAGE}}"}"#.into();
        let patch_req = prepare_webhook_request(&hook, &ctx).unwrap();
        assert_eq!(patch_req.method, Method::PATCH);
        assert_eq!(patch_req.body.as_deref(), Some("plain code_update"));
        assert_eq!(
            patch_req.headers.get(CONTENT_TYPE).unwrap(),
            "text/plain; charset=utf-8"
        );

        hook.action_config =
            r#"{"method":"post","headers":{"content-type":"application/custom"},"body":"{}"}"#
                .into();
        let custom_ct = prepare_webhook_request(&hook, &ctx).unwrap();
        assert_eq!(
            custom_ct.headers.get(CONTENT_TYPE).unwrap(),
            "application/custom"
        );

        for bad_url in [
            "ftp://example.com/x",
            "file:///tmp/x",
            "https:///path-only",
            "https://exa mple.com/x",
            "",
        ] {
            assert!(
                prepare_webhook_request(&sample_hook("webhook", bad_url), &ctx)
                    .unwrap_err()
                    .is_code(ErrorCode::HookInvalidConfig),
                "should reject {bad_url}"
            );
        }
        for bad_cfg in [
            r#"{"method":"OPTIONS"}"#,
            r#"{"headers":{"Bad:Name":"x"}}"#,
            r#"{"headers":{"X-Bad":"line1\nline2"}}"#,
            r#"{"method":"post","body":"line1
line2"}"#,
        ] {
            let mut bad = sample_hook("webhook", "http://127.0.0.1/hook");
            bad.action_config = bad_cfg.into();
            assert!(prepare_webhook_request(&bad, &ctx)
                .unwrap_err()
                .is_code(ErrorCode::HookInvalidConfig));
        }
        // 含换行的合法 JSON body 字符串(json 转义后的换行)不应被误判。
        let mut ok_body = sample_hook("webhook", "http://127.0.0.1/hook");
        ok_body.action_config = serde_json::json!({"body": "line1\nline2"}).to_string();
        assert!(prepare_webhook_request(&ok_body, &ctx).is_ok());
    }

    fn spawn_one_shot_http_server(status: &str, response_body: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let status_line = format!("HTTP/1.1 {status}\r\n");
        let content_type = "Content-Type: text/plain; charset=utf-8\r\n";
        let body = response_body.to_string();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "{status_line}Content-Length: {}\r\n{content_type}Connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        format!("http://{addr}/hook")
    }

    #[tokio::test]
    async fn webhook_http_success_and_failure_map_expected_codes() {
        let ctx = sample_ctx();
        let ok_url = spawn_one_shot_http_server("200 OK", "pong");
        let hook = sample_hook("webhook", &ok_url);
        assert_eq!(execute_webhook(&hook, &ctx).await.unwrap(), "pong");

        let fail_url = spawn_one_shot_http_server("500 Internal Server Error", "boom-detail");
        let fail_hook = sample_hook("webhook", &fail_url);
        let err = execute_webhook(&fail_hook, &ctx).await.unwrap_err();
        assert!(err.is_code(ErrorCode::HookActionFailed));
        assert_eq!(err.code(), "hook_action_failed");
        assert!(err.to_string().contains("500"));
        assert!(err.to_string().contains("boom-detail"));
        assert!(err.to_string().contains("127.0.0.1"));
        assert!(ErrorCode::HookActionFailed.as_str() == "hook_action_failed");
    }

    #[test]
    fn runner_entry_point_signatures_stay_stable() {
        // runner.rs 并行接入前在测试构建中显式引用,既锁定签名又覆盖入口可达性。
        let _non_command = execute_non_command_action;
        let _resolve = resolve_command_action;
        let _resolve_with_conn = resolve_command_action_with_conn;
        let _template = render_template;
        let _env = build_hook_env;
    }

    #[test]
    fn ai_prompt_context_truncates_changed_files_and_clamps_tokens() {
        let mut ctx = sample_ctx();
        ctx.changed_files = (0..205).map(|i| format!("src/file-{i}.rs")).collect();
        let hook = sample_hook("aiPrompt", "总结变更 {{STAGE}}");
        let prompt = build_ai_user_prompt(&hook, &ctx).unwrap();
        assert!(prompt.starts_with("总结变更 code_update"));
        assert!(prompt.contains("src/file-199.rs"));
        assert!(!prompt.contains("src/file-200.rs"));
        assert!(prompt.contains("共 205 个"));
        assert!(prompt.contains("其余 5 个文件未列出"));
        assert!(prompt.contains("定时报告: 日报"));

        let cfg: AiPromptActionConfig = parse_action_config(r#"{"maxOutputTokens":10}"#).unwrap();
        assert_eq!(cfg.max_output_tokens.clamp(256, 16384), 256);
        let default_cfg: AiPromptActionConfig = parse_action_config("").unwrap();
        assert_eq!(default_cfg.max_output_tokens, 2000);
        assert_eq!(default_cfg.purpose, "chat");
        assert!(build_ai_user_prompt(&sample_hook("aiPrompt", "  "), &ctx)
            .unwrap_err()
            .is_code(ErrorCode::HookInvalidConfig));

        let emoji = "好".repeat(20);
        assert_eq!(truncate_chars(&emoji, 5).chars().count(), 5);
    }
}
