use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;
use tokio_util::sync::CancellationToken;

use crate::agent::llm::{
    API_ANTHROPIC_MESSAGES, API_GOOGLE_GENERATIVE_AI, API_OPENAI_COMPLETIONS, API_OPENAI_RESPONSES,
    AssistantContent, Context, InputKind, Message, Model, ModelCost, ModelCostRates,
    SimpleStreamOptions, StopReason, UserContent, UserMessage, complete_simple,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::time_util::now_ts_nanos;

fn default_api() -> String {
    API_OPENAI_COMPLETIONS.to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfig {
    pub ai_base_url: String,
    pub ai_api_key: String,
    pub ai_model: String,
    #[serde(default = "default_api")]
    pub api: String,
    #[serde(skip)]
    pub resolved_model: Option<Model>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            ai_base_url: String::new(),
            ai_api_key: String::new(),
            ai_model: String::new(),
            api: default_api(),
            resolved_model: None,
        }
    }
}

impl AiConfig {
    pub fn normalized(mut self) -> Self {
        self.ai_base_url = self.ai_base_url.trim().trim_end_matches('/').to_string();
        self.ai_api_key = self.ai_api_key.trim().to_string();
        self.ai_model = self.ai_model.trim().to_string();
        self.api = self.api.trim().to_string();
        if self.api.is_empty() {
            self.api = default_api();
        }
        self
    }

    pub fn validate(&self, require_model: bool) -> AppResult<()> {
        if self.ai_base_url.is_empty()
            || self.ai_api_key.is_empty()
            || (require_model && self.ai_model.is_empty())
        {
            return Err(AppError::coded(ErrorCode::AiNotConfigured, ""));
        }
        let request_base_url = self
            .resolved_model
            .as_ref()
            .map_or(self.ai_base_url.as_str(), |model| model.base_url.as_str());
        if !crate::ai::catalog::has_base_url_version(request_base_url) {
            return Err(AppError::coded(ErrorCode::AiBaseUrlVersionRequired, ""));
        }
        Ok(())
    }

    pub(crate) fn model(&self) -> Model {
        self.resolved_model.clone().unwrap_or_else(|| Model {
            id: self.ai_model.clone(),
            name: self.ai_model.clone(),
            api: self.api.clone(),
            provider: "custom".to_string(),
            base_url: self.ai_base_url.clone(),
            reasoning: false,
            thinking_level_map: None,
            input: vec![InputKind::Text],
            cost: ModelCost {
                rates: ModelCostRates {
                    input: 0.0,
                    output: 0.0,
                    cache_read: 0.0,
                    cache_write: 0.0,
                },
                tiers: None,
            },
            context_window: 0,
            max_tokens: 0,
            sampling_params: None,
            headers: None,
            compat: None,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct TokenUsage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct ChatOutput {
    pub text: String,
    pub usage: Option<TokenUsage>,
}

pub fn load_config(app: &AppHandle) -> AiConfig {
    let file = crate::ai::catalog::load_ai_config_file(app);
    crate::ai::catalog::legacy_ai_config(&file).normalized()
}

pub fn load_config_for(app: &AppHandle, purpose: &str) -> AiConfig {
    let file = crate::ai::catalog::load_ai_config_file(app);
    crate::ai::catalog::legacy_ai_config_for(&file, purpose).normalized()
}

pub fn load_config_at(data_dir: &std::path::Path, purpose: &str) -> AiConfig {
    let file = crate::ai::catalog::load_ai_config_file_at(data_dir);
    crate::ai::catalog::legacy_ai_config_for(&file, purpose).normalized()
}

/// 「获取模型列表」与「测试连接」的总超时(秒):设置页的即时探测,必须有界
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// 响应体摘要上限:足够定位问题(错误 JSON / 网关 HTML 的首段),又不至于把
/// 整页日志塞进 toast。
const BODY_SUMMARY_LIMIT: usize = 300;

/// 抹掉错误串里可能出现的 API Key(服务商有时把 key 片段回显在错误里)。
/// 先按完整值替换,再兜底处理常见的 key 形态,保证任何路径都不泄露 key。
fn mask_secret(message: &str, secret: &str) -> String {
    let mut out = message.to_string();

    // 1) 配置值本身:不设长度门槛,一律替换。短 key(< 8 字符)整段替换虽然会牵连
    //    句中偶发的同名词,但漏一个真实 key 的代价远高于多抹几个字。
    let secret = secret.trim();
    if !secret.is_empty() {
        out = out.replace(secret, "***(redacted)");
        // 服务商常只回显 key 的片段(如 "…sk-abcd***"),再把片段也当作独立串替换
        for fragment in secret_fragments(secret) {
            out = out.replace(&fragment, "***");
        }
    }

    // 2) 已知前缀形态:前缀与形态一起抹掉,避免只留 "sk-***" 这类可拼接的半截信息
    for prefix in [
        "sk-",
        "sk_",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "ghr_",
        "xai-",
        "AIza",
        "Bearer ",
        "token=",
        "api_key=",
        "api-key=",
        "access_token=",
    ] {
        out = mask_prefixed_token(&out, prefix);
    }

    // 3) 兜底:未知前缀的长 token 片段。服务商的错误串里常见
    //    "bad key proxy_ABCDEF1234567890" 这种自定义命名,靠前缀清单覆盖不到;
    //    对「≥16 字符的连续字母数字/下划线/短横线」整体替换。URL 与路径里的
    //    单段超长串也会被一并抹掉,这在错误展示场景是可接受的代价。
    mask_long_tokens(&out)
}

/// 从配置值里切出可信的片段(去掉常见前缀后的主体),用于替换服务商回显的半截 key。
fn secret_fragments(secret: &str) -> Vec<String> {
    let mut fragments = Vec::new();
    for prefix in ["sk-", "sk_", "ghp_", "gho_", "ghs_", "ghu_", "ghr_", "xai-"] {
        if let Some(rest) = secret.strip_prefix(prefix) {
            let rest = rest.trim();
            if rest.len() >= 4 {
                fragments.push(rest.to_string());
            }
        }
    }
    fragments
}

/// 抹掉 `prefix` 之后紧跟的一段 token(直到空白/引号/分隔符)
fn mask_prefixed_token(message: &str, prefix: &str) -> String {
    let mut out = message.to_string();
    while let Some(position) = out.find(prefix) {
        let token_start = position + prefix.len();
        let token_end = out[token_start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '}' | ')' | ';'))
            .map_or(out.len(), |offset| token_start + offset);
        out.replace_range(position..token_end, "***");
        if token_end == out.len() {
            break;
        }
    }
    out
}

/// 兜底:把孤立的「长 token 片段」整体替换(≥16 字符的连续字母数字/`_`/`-`)。
/// 不碰已经含 `/` `:` `.` 的 URL 与路径主体,只抹单个可疑词组。
fn mask_long_tokens(message: &str) -> String {
    const MIN_LEN: usize = 16;
    let mut out = String::with_capacity(message.len());
    let mut current = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if token.is_empty() {
            return;
        }
        let suspicious = token.chars().count() >= MIN_LEN
            && token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if suspicious {
            out.push_str("***");
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in message.chars() {
        // 允许的 token 字符累积,其余字符冲刷;URL/路径里的 `/` `:` `.` 会自然断词
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            current.push(c);
            continue;
        }
        flush(&mut current, &mut out);
        out.push(c);
    }
    flush(&mut current, &mut out);
    out
}

/// 错误信息里的 secret(完整 key 与其可能的片段)都不外泄
fn scrub(message: &str, config: &AiConfig) -> String {
    mask_secret(message, &config.ai_api_key)
}

/// HTTP 失败的可读描述:状态码 + 响应体摘要(优先 `error.message`,否则原文截断)。
/// 这是「前端能看到 status + body 摘要」的来源;key 已在调用方 scrub。
fn describe_http_failure(status: u16, body: &str) -> String {
    let trimmed = body.trim();
    let summary = serde_json::from_str::<Value>(trimmed)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .or_else(|| value.get("message"))
                .and_then(Value::as_str)
                .map(|message| message.trim().to_string())
        })
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| scrub_body_summary(trimmed));
    if summary.is_empty() {
        format!("{status}")
    } else {
        format!("{status}: {summary}")
    }
}

/// 响应体摘要:去换行/压缩空白,截断到上限(给用户看,不当作结构化数据)。
fn scrub_body_summary(body: &str) -> String {
    let joined = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = joined.chars().take(BODY_SUMMARY_LIMIT).collect();
    if joined.chars().count() > BODY_SUMMARY_LIMIT {
        format!("{trimmed}…")
    } else {
        trimmed
    }
}

/// 传输层错误里判定「网络不可达 / 证书」的标记。
/// 文案来自 llm::transport_error_text 的标签与 reqwest 的 source 链。
fn looks_unreachable(lower: &str) -> bool {
    const MARKERS: [&str; 11] = [
        "connect error",
        "connection refused",
        "dns",
        "failed to lookup address",
        "no such host",
        "tls",
        "certificate",
        "unknown issuer",
        "unable to get local issuer",
        "proxy",
        "network is unreachable",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

/// 把适配器/传输层的错误文案映射成错误码。
/// 顺序有讲究:先判定「是不是超时/不可达」再判定状态码,避免 4xx 文案里的
/// 数字被误当成传输错误;同一状态码(401/403/404/429/5xx)各有独立文案。
/// 错误串开头的 HTTP 状态码(形如 `401: …`),非状态码错误返回 None。
/// 有状态码时**一律按状态码分类**:服务端的 401 正文里可能恰好含 `proxy`、`certificate`
/// 这类词(如 "rejected by proxy"),先跑传输层启发式会把「key 无效」误判成「网络不可达」。
fn leading_status(message: &str) -> Option<u16> {
    let head = message.trim_start();
    let digits: String = head.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() != 3 {
        return None;
    }
    head.chars()
        .nth(3)
        .filter(|c| *c == ':')
        .and_then(|_| digits.parse::<u16>().ok())
}

fn map_assistant_error(message: &str) -> AppError {
    let lower = message.to_ascii_lowercase();
    let code = if let Some(status) = leading_status(message) {
        // 有明确状态码:按状态码分类,不再看正文里的词
        match status {
            401 | 403 => ErrorCode::AiAuthFailed,
            404 => ErrorCode::AiEndpointNotFound,
            429 => ErrorCode::AiRateLimited,
            408 | 409 => ErrorCode::AiServiceUnavailable,
            500..=599 => ErrorCode::AiServiceUnavailable,
            _ => ErrorCode::AiResponseError,
        }
    } else if lower.starts_with("timeout") || lower.contains("timed out") {
        ErrorCode::AiTimeout
    } else if looks_unreachable(&lower) {
        ErrorCode::AiNetworkUnreachable
    } else if lower.contains("429") || lower.contains("rate limit") {
        ErrorCode::AiRateLimited
    } else if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid api key")
        || lower.contains("incorrect api key")
    {
        ErrorCode::AiAuthFailed
    } else if lower.contains("404") {
        // 只认带状态码的 404:服务商也可能返回 "model not found" 这类业务错误,
        // 不能一律归到「接口路径写错」
        ErrorCode::AiEndpointNotFound
    } else if lower.contains("408")
        || lower.contains("409")
        || lower.contains("500")
        || lower.contains("502")
        || lower.contains("503")
        || lower.contains("504")
        || lower.contains("service unavailable")
        || lower.contains("overloaded")
    {
        ErrorCode::AiServiceUnavailable
    } else if lower.contains("error sending request") || lower.contains("transfer error") {
        // 有传输失败但没有可判定的根因:仍归为请求失败(带原始 detail)
        ErrorCode::AiRequestFailed
    } else {
        ErrorCode::AiResponseError
    };
    AppError::ai_provider_error(code, message.to_string())
}

/// 测试连接:发一条最小请求验证 key/模型可用。与 [`chat`] 的区别是带**总超时**
/// (设置页的即时探测不能无限挂着),并把超时/鉴权/不可达分别映射成可区分的错误码。
pub async fn ping(config: &AiConfig, timeout_ms: u64) -> AppResult<()> {
    config.validate(true)?;
    let model = config.model();
    let options = SimpleStreamOptions {
        api_key: Some(config.ai_api_key.clone()),
        max_tokens: Some(8),
        // 单次请求的「等待响应头」上限;整体上限见下面的 tokio::time::timeout
        timeout_ms: Some(timeout_ms),
        ..Default::default()
    };
    let context = Context {
        system_prompt: None,
        messages: vec![Message::User(UserMessage {
            role: "user".to_string(),
            content: UserContent::Text("Reply with the single word: ok".to_string()),
            timestamp: now_ts_nanos() / 1_000_000,
        })],
        tools: Vec::new(),
    };
    // 整体超时:适配器内部的「响应头超时」只管等 header,provider 重试会叠加、
    // 响应头之后的正文读取完全不受约束 —— 服务商半响应/流式挂住时界面仍会「没反应」。
    // 这里把整条 complete_simple(含重试与正文读取)包进同一个 deadline。
    let budget = std::time::Duration::from_millis(timeout_ms);
    let assistant =
        match tokio::time::timeout(budget, complete_simple(model, context, Some(options), None))
            .await
        {
            Ok(assistant) => assistant,
            Err(_) => {
                return Err(AppError::coded(
                    ErrorCode::AiTimeout,
                    format!("timeout: 测试连接超过 {}ms 未完成", timeout_ms),
                ));
            }
        };
    if matches!(
        assistant.stop_reason,
        StopReason::Error | StopReason::Aborted
    ) {
        let message = assistant
            .error_message
            .as_deref()
            .unwrap_or("AI request failed");
        return Err(map_assistant_error(&scrub(message, config)));
    }
    Ok(())
}

/// 单次 AI 调用的总时限:翻译/提交信息/日报等单发请求都必须有上界。
/// 读停滞由 client 的 `read_timeout`(120s)兜底,这里再给整条流程(含 provider
/// 重试与正文读取)一个硬 deadline,避免「服务商半响应 → 无限挂着」。
pub const CHAT_TOTAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

pub async fn chat(
    config: &AiConfig,
    system_prompt: Option<&str>,
    user_prompt: &str,
    thinking_enabled: bool,
    max_output_tokens: Option<u32>,
    cancel: Option<&CancellationToken>,
) -> AppResult<ChatOutput> {
    chat_with_timeout(
        config,
        system_prompt,
        user_prompt,
        thinking_enabled,
        max_output_tokens,
        cancel,
        CHAT_TOTAL_TIMEOUT,
    )
    .await
}

/// [`chat`] 的可注入时限版本(单测用小 budget 做确定性验证)
pub async fn chat_with_timeout(
    config: &AiConfig,
    system_prompt: Option<&str>,
    user_prompt: &str,
    thinking_enabled: bool,
    max_output_tokens: Option<u32>,
    cancel: Option<&CancellationToken>,
    total_timeout: std::time::Duration,
) -> AppResult<ChatOutput> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(AppError::coded(ErrorCode::AiResponseError, "生成已取消"));
    }
    config.validate(true)?;
    let model = config.model();
    let budget = super::budget::RequestBudget::new(
        &model,
        system_prompt.unwrap_or_default(),
        "",
        max_output_tokens,
    )?;
    if !budget.fits(user_prompt) {
        return Err(AppError::coded(
            ErrorCode::AiResponseError,
            "请求超过模型上下文预算，请分块或汇总后重试",
        ));
    }
    let context = Context {
        system_prompt: system_prompt.map(str::to_string),
        messages: vec![Message::User(UserMessage {
            role: "user".to_string(),
            content: UserContent::Text(user_prompt.to_string()),
            timestamp: now_ts_nanos() / 1_000_000,
        })],
        tools: Vec::new(),
    };
    let options = SimpleStreamOptions {
        api_key: Some(config.ai_api_key.clone()),
        max_tokens: Some(budget.output),
        reasoning: thinking_enabled.then_some(crate::agent::llm::ThinkingLevel::Medium),
        // 单次尝试等待响应头的上限与整体 deadline 对齐
        timeout_ms: Some(total_timeout.as_millis() as u64),
        ..Default::default()
    };
    // 翻译/提交信息/日报周报等单发调用走非流式(标准)请求,直接取最终消息。
    // 整条流程(provider 重试 + 正文读取)包在同一个 deadline 里。
    let assistant = match tokio::time::timeout(
        total_timeout,
        complete_simple(model, context, Some(options), cancel.cloned()),
    )
    .await
    {
        Ok(assistant) => assistant,
        Err(_) => {
            return Err(AppError::coded(
                ErrorCode::AiTimeout,
                format!(
                    "timeout: AI 请求超过 {}ms 未完成",
                    total_timeout.as_millis()
                ),
            ));
        }
    };
    if matches!(
        assistant.stop_reason,
        StopReason::Error | StopReason::Aborted
    ) {
        let message = assistant
            .error_message
            .as_deref()
            .unwrap_or("AI request failed");
        // 适配器把服务商回显的 key 片段可能带在错误串里,统一脱敏后再抛
        let scrubbed = scrub(message, config);
        if assistant.stop_reason == StopReason::Aborted && scrubbed.contains("aborted") {
            return Err(AppError::coded(ErrorCode::AiResponseError, scrubbed));
        }
        return Err(map_assistant_error(&scrubbed));
    }
    if assistant.stop_reason == StopReason::Length {
        return Err(AppError::coded(
            ErrorCode::AiResponseError,
            "模型输出达到上限，生成结果不完整",
        ));
    }
    let text = assistant
        .content
        .iter()
        .filter_map(|content| match content {
            AssistantContent::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    if text.trim().is_empty() {
        return Err(AppError::coded(ErrorCode::AiEmptyResponse, ""));
    }
    Ok(ChatOutput {
        text: strip_thinking(&text),
        usage: Some(TokenUsage {
            input_tokens: Some(assistant.usage.input + assistant.usage.cache_read),
            output_tokens: Some(assistant.usage.output),
            total_tokens: Some(assistant.usage.total_tokens),
            cached_tokens: Some(assistant.usage.cache_read),
        }),
    })
}

fn model_list_url(config: &AiConfig) -> AppResult<String> {
    let base = config.ai_base_url.trim_end_matches('/');
    match config.api.as_str() {
        API_OPENAI_COMPLETIONS | API_OPENAI_RESPONSES => Ok(format!("{base}/models")),
        API_ANTHROPIC_MESSAGES => Ok(format!("{base}/models")),
        API_GOOGLE_GENERATIVE_AI => Ok(format!("{base}/models?key={}", config.ai_api_key)),
        api => Err(AppError::coded(
            ErrorCode::AiRequestFailed,
            format!("暂不支持 AI API 类型「{api}」"),
        )),
    }
}

pub async fn list_models(config: &AiConfig) -> AppResult<Vec<String>> {
    config.validate(false)?;
    let url = model_list_url(config)?;
    // 总超时:建连 15s + 拿到响应的整体上限。「获取模型列表」是用户在设置页
    // 点的即时操作,不能无限挂着;超时会落成 ai_timeout 而不是笼统的请求失败。
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .build()
        .map_err(|error| {
            AppError::coded(
                ErrorCode::AiRequestFailed,
                scrub(&format!("failed to build HTTP client: {error}"), config),
            )
        })?;
    let mut request = client.get(&url);
    request = match config.api.as_str() {
        API_ANTHROPIC_MESSAGES => request
            .header("x-api-key", &config.ai_api_key)
            .header("anthropic-version", "2023-06-01"),
        API_GOOGLE_GENERATIVE_AI => request,
        _ => request.bearer_auth(&config.ai_api_key),
    };
    // 传输层错误(证书/代理/DNS/超时)在这里落地,不能与「解析失败」混为一谈
    let response = request.send().await.map_err(|error| {
        let detail = crate::agent::llm::transport_error_text(&error);
        map_assistant_error(&scrub(&format!("GET {url} -> {detail}"), config))
    })?;
    let status = response.status();
    // 先按文本读回来:非 2xx 的响应体常是 HTML/纯文本(网关/WAF),按 JSON 解析
    // 会丢掉真正的状态码与原因(旧实现把 401 报成「解析 AI 响应失败」)
    let body_text = response.text().await.map_err(|error| {
        let detail = crate::agent::llm::transport_error_text(&error);
        map_assistant_error(&scrub(
            &format!("GET {url} -> {status} -> {detail}"),
            config,
        ))
    })?;
    if !status.is_success() {
        return Err(map_assistant_error(&scrub(
            &describe_http_failure(status.as_u16(), &body_text),
            config,
        )));
    }
    let body: Value = serde_json::from_str(&body_text).map_err(|error| {
        let summary: String = body_text.trim().chars().take(BODY_SUMMARY_LIMIT).collect();
        AppError::coded(
            ErrorCode::AiResponseParseFailed,
            scrub(
                &format!(
                    "{status} -> 响应不是 JSON({error});body={}",
                    scrub_body_summary(&summary)
                ),
                config,
            ),
        )
    })?;
    let mut seen = HashSet::new();
    let mut models: Vec<String> = body
        .get("data")
        .or_else(|| body.get("models"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| {
            model
                .get("id")
                .or_else(|| model.get("name"))
                .and_then(Value::as_str)
        })
        .map(|id| id.strip_prefix("models/").unwrap_or(id).trim().to_string())
        .filter(|id| !id.is_empty() && seen.insert(id.clone()))
        .collect();
    models.sort();
    Ok(models)
}

/// 模型偶尔无视提示词里「不要代码围栏」的约定,把整条输出包进 ``` 围栏;
/// 提交信息等纯文本消费方需要兜底剥离。只剥离首尾成对的围栏行,
/// 正文内部出现的围栏原样保留。
pub fn strip_code_fence(text: &str) -> String {
    let trimmed = text.trim();
    if !trimmed.starts_with("```") {
        return trimmed.to_string();
    }
    let Some(first_line_end) = trimmed.find('\n') else {
        // 单行形态:```message``` / ``` message
        return trimmed
            .trim_start_matches('`')
            .trim_end_matches('`')
            .trim()
            .to_string();
    };
    // 首行其余部分是可选的语言标记,随围栏一起丢弃
    let body = trimmed[first_line_end + 1..].trim_end();
    let body = body.strip_suffix("```").unwrap_or(body);
    body.trim().to_string()
}

pub fn strip_thinking(text: &str) -> String {
    let mut out = text.trim_start();
    loop {
        if !out
            .get(.."<think>".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("<think>"))
        {
            break;
        }
        let lower = out.to_ascii_lowercase();
        let Some(close) = lower.find("</think>") else {
            return String::new();
        };
        out = out[close + "</think>".len()..].trim_start();
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一次性本地假端点:按脚本顺序对每个连接回一段固定响应。
    /// 用于确定性验证「401 + HTML 体 / 200 JSON / 端口拒绝」等形态,
    /// 不依赖任何真实第三方服务。
    fn spawn_stub_server(
        responses: Vec<String>,
    ) -> (std::net::SocketAddr, std::thread::JoinHandle<u32>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut served = 0u32;
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                served += 1;
                let mut buffer = [0u8; 1024];
                let mut received = Vec::new();
                while let Ok(read) = stream.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    received.extend_from_slice(&buffer[..read]);
                    if received.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                if stream.write_all(response.as_bytes()).is_err() {
                    break;
                }
                let _ = stream.flush();
            }
            served
        });
        (addr, handle)
    }

    fn stub_response(status: &str, content_type: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn config_normalization_preserves_api() {
        let config = AiConfig {
            ai_base_url: " http://localhost:11434/v1/ ".into(),
            ai_api_key: " key ".into(),
            ai_model: " model ".into(),
            api: " anthropic-messages ".into(),
            resolved_model: None,
        }
        .normalized();
        assert_eq!(config.ai_base_url, "http://localhost:11434/v1");
        assert_eq!(config.ai_api_key, "key");
        assert_eq!(config.ai_model, "model");
        assert_eq!(config.api, API_ANTHROPIC_MESSAGES);
    }

    #[test]
    fn model_list_urls_follow_wire_api() {
        let mut config = AiConfig {
            ai_base_url: "https://example.com/v1".into(),
            ai_api_key: "key".into(),
            ..Default::default()
        };
        assert_eq!(
            model_list_url(&config).unwrap(),
            "https://example.com/v1/models"
        );
        config.api = API_ANTHROPIC_MESSAGES.into();
        assert_eq!(
            model_list_url(&config).unwrap(),
            "https://example.com/v1/models"
        );
        config.api = API_GOOGLE_GENERATIVE_AI.into();
        assert_eq!(
            model_list_url(&config).unwrap(),
            "https://example.com/v1/models?key=key"
        );
    }

    #[test]
    fn config_validation_requires_an_explicit_version_for_every_api() {
        for api in [
            API_OPENAI_COMPLETIONS,
            API_OPENAI_RESPONSES,
            API_ANTHROPIC_MESSAGES,
            API_GOOGLE_GENERATIVE_AI,
        ] {
            let config = AiConfig {
                ai_base_url: "https://example.com".into(),
                ai_api_key: "key".into(),
                ai_model: "model".into(),
                api: api.into(),
                resolved_model: None,
            };
            assert!(
                config
                    .validate(true)
                    .unwrap_err()
                    .is_code(ErrorCode::AiBaseUrlVersionRequired)
            );
        }
    }

    fn config_with_key(key: &str) -> AiConfig {
        AiConfig {
            ai_base_url: "https://example.com/v1".into(),
            ai_api_key: key.into(),
            ai_model: "m".into(),
            ..Default::default()
        }
    }

    #[test]
    fn http_failures_keep_status_and_body_summary() {
        // JSON 错误体取 error.message,保留状态码
        assert_eq!(
            describe_http_failure(401, r#"{"error":{"message":"Incorrect API key"}}"#),
            "401: Incorrect API key"
        );
        // 网关/WAF 的 HTML 体:压缩空白后截断,状态码不丢(旧实现会报「解析失败」)
        assert_eq!(
            describe_http_failure(401, "<html>\n <body>401 Unauthorized</body>\n</html>"),
            "401: <html> <body>401 Unauthorized</body> </html>"
        );
        // 空体只留状态码
        assert_eq!(describe_http_failure(502, "   \n"), "502");
        // 超长体截断到摘要上限,并带省略号提示后面还有内容
        let long = "x".repeat(BODY_SUMMARY_LIMIT + 100);
        let described = describe_http_failure(500, &long);
        assert_eq!(
            described,
            format!("500: {}…", "x".repeat(BODY_SUMMARY_LIMIT))
        );
        assert_eq!(
            described.chars().count(),
            "500: ".len() + BODY_SUMMARY_LIMIT + 1
        );
    }

    #[test]
    fn secrets_are_redacted_from_error_messages() {
        let config = config_with_key("sk-secret-abcdef123456");
        // 完整 key 回显 → 整体替换
        assert_eq!(
            scrub(
                "Incorrect API key provided: sk-secret-abcdef123456",
                &config
            ),
            "Incorrect API key provided: ***(redacted)"
        );
        // 只回显片段(常见于服务商错误)也不能漏
        assert_eq!(
            scrub("Incorrect API key provided: sk-abcd***", &config),
            "Incorrect API key provided: ***"
        );
        // Bearer token 形态同样抹掉(前缀一起替换,不留半截信息)
        assert_eq!(
            scrub("authorization: Bearer gho_abcdef123456 rejected", &config),
            "authorization: *** rejected"
        );
    }

    #[test]
    fn assistant_errors_split_into_actionable_codes() {
        use ErrorCode::*;
        // 401/403/Key 无效:统一归到鉴权失败,让用户去改 key 而不是去查网络
        for message in [
            "401: Incorrect API key provided",
            "403: Forbidden",
            "Unauthorized: invalid api key",
        ] {
            assert!(
                map_assistant_error(message).is_code(AiAuthFailed),
                "{message}"
            );
        }
        // baseUrl 版本段写错 → 404
        assert!(map_assistant_error("404: page not found").is_code(AiEndpointNotFound));
        // 传输层失败与根因标记:网络不可达 / 证书 / 代理
        for message in [
            "connect error: error sending request for url (https://api.example.com/v1/models): Connection refused (os error 61)",
            "connect error: dns error: failed to lookup address information: nodename nor servname provided",
            "transfer error: error sending request: invalid peer certificate: UnknownIssuer",
            "transfer error: error sending request: proxy connect failed",
        ] {
            assert!(
                map_assistant_error(message).is_code(AiNetworkUnreachable),
                "{message}"
            );
        }
        // 超时与不可达必须分开,否则用户无法判断该等还是该改网络
        assert!(map_assistant_error("timeout: request timed out after 30ms").is_code(AiTimeout));
        assert!(map_assistant_error("Request timed out").is_code(AiTimeout));
        // 已知状态码保持原有细分
        assert!(map_assistant_error("429: rate limited").is_code(AiRateLimited));
        assert!(map_assistant_error("503: service unavailable").is_code(AiServiceUnavailable));
        // 兜底:既不是传输错误也不是已知状态码
        assert!(
            map_assistant_error("provider returned an error stop reason").is_code(AiResponseError)
        );
    }

    #[tokio::test]
    async fn list_models_reports_status_and_body_instead_of_parse_failure() {
        // 关键回归:401 + HTML 体(网关/WAF 常见)旧实现会报「解析 AI 响应失败」,
        // 现在必须给出 401 与响应体摘要,便于用户判断是 key 问题
        let (addr, handler) = spawn_stub_server(vec![stub_response(
            "401 Unauthorized",
            "text/html",
            "<html><body>401 Unauthorized</body></html>",
        )]);
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ai_api_key: "sk-bad-key-123456".into(),
            ai_model: String::new(),
            api: API_OPENAI_COMPLETIONS.into(),
            resolved_model: None,
        };
        let error = list_models(&config).await.unwrap_err();
        assert!(error.is_code(ErrorCode::AiAuthFailed));
        let detail = format!("{error:?}");
        assert!(detail.contains("401"), "{detail}");
        assert!(detail.contains("401 Unauthorized"), "{detail}");
        assert!(!detail.contains("sk-bad-key-123456"), "key 泄露: {detail}");

        // 200 + 合法 JSON → 模型 id 去重排序,正常返回
        let (addr, handler2) = spawn_stub_server(vec![stub_response(
            "200 OK",
            "application/json",
            r#"{"data":[{"id":"b-model"},{"id":"a-model"},{"id":"a-model"}]}"#,
        )]);
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ai_api_key: "sk-good".into(),
            ..config
        };
        let models = list_models(&config).await.unwrap();
        assert_eq!(models, vec!["a-model".to_string(), "b-model".to_string()]);
        drop((handler.join(), handler2.join()));
    }

    #[tokio::test]
    async fn list_models_distinguishes_unreachable_from_timeout() {
        // 端口没人监听 → 连接被拒归类为网络不可达
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ai_api_key: "sk-good".into(),
            ai_model: String::new(),
            api: API_OPENAI_COMPLETIONS.into(),
            resolved_model: None,
        };
        let error = list_models(&config).await.unwrap_err();
        assert!(error.is_code(ErrorCode::AiNetworkUnreachable), "{error:?}");
        // 文案里要有根因(连接被拒),而不是只有 reqwest 的「error sending request」
        let detail = format!("{error:?}").to_ascii_lowercase();
        assert!(detail.contains("connect error"), "{detail}");

        // 解析不到主机名时环境里可能的代理/DNS 行为不一,归到请求失败而不假装成功;
        // 只要有可判定的根因(拒绝连接/证书/DNS 标记)就必须落到「网络不可达」
        let error = list_models(&AiConfig {
            ai_base_url: "http://ai-provider.invalid/v1".into(),
            ..config
        })
        .await
        .unwrap_err();
        assert!(
            matches!(
                error.code(),
                "ai_network_unreachable" | "ai_request_failed" | "ai_timeout"
            ),
            "{error:?}"
        );
    }

    /// 只 accept 不回包的服务端:连接成功后不发任何字节,
    /// 用来确定性验证「测试连接」的总超时(不依赖外部网络)。
    /// 连接必须被持有(一旦关闭客户端看到的是 reset 而不是超时);
    /// 监听器设为非阻塞并轮询 stop 标志,测试结束可正常 join。
    fn spawn_silent_server() -> (
        std::net::SocketAddr,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<u32>,
    ) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).expect("non-blocking");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = std::thread::spawn(move || {
            let mut served = 0u32;
            let mut held: Vec<std::net::TcpStream> = Vec::new();
            while !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        served += 1;
                        held.push(stream);
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
            drop(held);
            served
        });
        (addr, stop, handle)
    }

    #[tokio::test]
    async fn ping_maps_bad_key_and_timeout_to_distinct_codes() {
        // key 无效:401 + 服务端回显的 key 片段必须脱敏后随 status 一起抛
        let (addr, handler) = spawn_stub_server(vec![stub_response(
            "401 Unauthorized",
            "application/json",
            r#"{"error":{"message":"Incorrect API key provided: sk-bad***"}}"#,
        )]);
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ai_api_key: "sk-bad-key-abcdef123456".into(),
            ai_model: "m".into(),
            api: API_OPENAI_COMPLETIONS.into(),
            resolved_model: None,
        };
        let error = ping(&config, 30_000).await.unwrap_err();
        assert!(error.is_code(ErrorCode::AiAuthFailed), "{error:?}");
        let detail = format!("{error:?}");
        assert!(detail.contains("401"), "{detail}");
        assert!(!detail.contains("sk-bad"), "key 片段泄露: {detail}");
        drop(handler.join());

        // 响应头永不到达 → 总超时,归类为 ai_timeout 而不是「请求失败」
        let (addr, stop, handler) = spawn_silent_server();
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ..config
        };
        let error = ping(&config, 300).await.unwrap_err();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let served = handler.join().unwrap();
        assert!(served >= 1, "静默服务端至少接受一次连接");
        assert!(error.is_code(ErrorCode::AiTimeout), "{error:?}");
    }

    /// B3 回归(chat 路径):总时限必须覆盖「响应头之后 body 停滞」,
    /// 且错误串要给出可读的 deadline(毫秒),而不是 0s 这种被截断的单位
    #[tokio::test]
    async fn chat_total_timeout_covers_stalled_body() {
        let (addr, stop, handler) = spawn_stalled_body_server();
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ai_api_key: "sk-stall-chat-abcdef123456".into(),
            ai_model: "m".into(),
            api: API_OPENAI_COMPLETIONS.into(),
            resolved_model: None,
        };
        let started = std::time::Instant::now();
        let error = chat_with_timeout(
            &config,
            None,
            "hi",
            false,
            Some(8),
            None,
            std::time::Duration::from_millis(500),
        )
        .await
        .unwrap_err();
        let elapsed = started.elapsed();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = handler.join();
        assert!(error.is_code(ErrorCode::AiTimeout), "{error:?}");
        assert!(
            elapsed < std::time::Duration::from_secs(3),
            "chat 总超时未生效: {elapsed:?}"
        );
        assert!(format!("{error:?}").contains("500ms"), "{error:?}");
    }

    /// 状态码优先于传输层启发式:401 正文里出现 "proxy" 之类词时仍要判成鉴权失败
    #[test]
    fn status_code_wins_over_transport_heuristics() {
        assert_eq!(
            leading_status("401: Invalid token: *** rejected by proxy"),
            Some(401)
        );
        assert_eq!(leading_status("503: upstream unavailable"), Some(503));
        assert_eq!(leading_status("timeout: request timed out"), None);
        assert_eq!(leading_status("Connect error: refused"), None);
        // 关键回归:正文含 proxy / certificate 但状态码是 401 → 鉴权失败
        for message in [
            "401: Invalid token: abc rejected by proxy",
            "403: certificate not authorized for this key",
        ] {
            assert!(
                map_assistant_error(message).is_code(ErrorCode::AiAuthFailed),
                "{message}"
            );
        }
        // 404 同理
        assert!(
            map_assistant_error("404: proxy route not found")
                .is_code(ErrorCode::AiEndpointNotFound)
        );
        // 没有状态码时启发式照旧生效
        assert!(
            map_assistant_error("connect error: error sending request: proxy connect failed")
                .is_code(ErrorCode::AiNetworkUnreachable)
        );
    }

    /// B4 回归:复审给出的两条原始样例必须被抹掉
    #[test]
    fn secrets_cover_custom_prefix_and_short_values() {
        // 配置值正好是样例里的短串(< 8 字符):不设门槛,整段替换
        let config = config_with_key("abc123");
        assert_eq!(
            scrub("Invalid token: abc123 rejected by proxy", &config),
            "Invalid token: ***(redacted) rejected by proxy"
        );
        // 自定义前缀(不在任何已知清单里):靠「长 token 片段」兜底抹掉
        let config = config_with_key("proxy_ABCDEF1234567890");
        assert_eq!(
            scrub("bad key proxy_ABCDEF1234567890", &config),
            "bad key ***(redacted)"
        );
        // 即使是别的配置、错误里只回显了这个自定义形态,兜底也要命中
        let config = config_with_key("unrelated-key");
        assert_eq!(
            scrub("bad key proxy_ABCDEF1234567890", &config),
            "bad key ***"
        );
        // 不误伤:短词、URL 路径不被抹
        let config = config_with_key("");
        assert_eq!(
            scrub("GET https://api.example.com/v1/models failed", &config),
            "GET https://api.example.com/v1/models failed"
        );
        assert_eq!(scrub("model not found", &config), "model not found");
    }

    /// B3 回归:响应头之后 body 停滞也必须被整体超时打断
    #[tokio::test]
    async fn ping_times_out_when_body_stalls_after_headers() {
        let (addr, stop, handler) = spawn_stalled_body_server();
        let config = AiConfig {
            ai_base_url: format!("http://{addr}/v1"),
            ai_api_key: "sk-stall-test-abcdef123456".into(),
            ai_model: "m".into(),
            api: API_OPENAI_COMPLETIONS.into(),
            resolved_model: None,
        };
        let started = std::time::Instant::now();
        let error = ping(&config, 400).await.unwrap_err();
        let elapsed = started.elapsed();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let served = handler.join().unwrap();
        assert!(served >= 1, "服务端应至少收到一次请求");
        assert!(error.is_code(ErrorCode::AiTimeout), "{error:?}");
        // 只在「等 header」限时的话这里会等到很久(实测 8s 未返回);
        // 整体超时必须让它落在 deadline 附近
        assert!(
            elapsed < std::time::Duration::from_secs(3),
            "整体超时未生效: {elapsed:?}"
        );
    }

    /// 发完响应头就停住(body 永不发送),用来验证「整体超时」而不只是「响应头超时」
    fn spawn_stalled_body_server() -> (
        std::net::SocketAddr,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<u32>,
    ) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        // 非阻塞 accept:否则测试结束时线程卡在 accept 上,stop 标志永远不会被看到
        listener.set_nonblocking(true).expect("non-blocking");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = std::thread::spawn(move || {
            let mut served = 0u32;
            let mut held = Vec::new();
            while !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                };
                // 阻塞读请求也设个读超时,避免 stop 后仍卡在读上
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                served += 1;
                let mut buffer = [0u8; 1024];
                let mut received = Vec::new();
                while let Ok(read) = stream.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    received.extend_from_slice(&buffer[..read]);
                    if received.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                // 只写响应头,声明一个永远不发完的 body,然后把这个连接挂住
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 4096\r\n\r\n",
                );
                let _ = stream.flush();
                held.push(stream);
            }
            drop(held);
            served
        });
        (addr, stop, handle)
    }

    #[test]
    fn request_timeout_error_text_is_labelled() {
        // send_with_header_timeout 的超时文案带 timeout 前缀,分类不必猜措辞
        let error = map_assistant_error("timeout: request timed out after 5000ms");
        assert!(error.is_code(ErrorCode::AiTimeout));
        assert!(format!("{error:?}").contains("5000ms"));
    }

    #[test]
    fn max_output_token_api_errors_have_a_specific_code() {
        let error = map_assistant_error(
            "invalid params, model[MiniMax-M3] does not support max tokens > 524288 (2013)",
        );
        assert!(error.is_code(ErrorCode::AiMaxOutputTokensExceeded));
    }

    #[test]
    fn strip_thinking_only_removes_leading_blocks() {
        assert_eq!(strip_thinking("<think>x</think>result"), "result");
        assert_eq!(
            strip_thinking("<think>a</think> <THINK>b</THINK> result"),
            "result"
        );
        assert_eq!(
            strip_thinking("body <think>keep</think>"),
            "body <think>keep</think>"
        );
        assert_eq!(strip_thinking("<think>unfinished"), "");
    }

    #[test]
    fn strip_code_fence_removes_wrapping_only() {
        assert_eq!(
            strip_code_fence("```md\n✨ feat: add dark mode\n```"),
            "✨ feat: add dark mode"
        );
        assert_eq!(
            strip_code_fence("```\n✨ feat: x\n\n- body line\n```"),
            "✨ feat: x\n\n- body line"
        );
        assert_eq!(
            strip_code_fence("```✨ feat: single line```"),
            "✨ feat: single line"
        );
        assert_eq!(
            strip_code_fence("```\n✨ feat: unclosed"),
            "✨ feat: unclosed"
        );
        // 未被围栏包裹的输出原样返回
        assert_eq!(strip_code_fence("✨ feat: plain"), "✨ feat: plain");
        assert_eq!(
            strip_code_fence("✨ feat: x\n\n- body with ``` inline fence"),
            "✨ feat: x\n\n- body with ``` inline fence"
        );
        // 正文内部的围栏(如 diff 示例)不受影响
        assert_eq!(
            strip_code_fence("```\n✨ feat: x\n\n```diff\n- a\n```\n```"),
            "✨ feat: x\n\n```diff\n- a\n```"
        );
    }
}
