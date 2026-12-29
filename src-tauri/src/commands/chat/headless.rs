//! 无头(CLI)项目 AI 问答执行核心。
//!
//! 复用 GUI `commands::chat` 的 `ChatSession` 事件聚合、`chat_event_listener`、
//! 重试编排 `run_chat_prompt_with_policy` 与 SQLite `chat_history` 持久化格式,
//! 不依赖 `AppHandle` / `Channel` / Tauri 托管状态,可在独立 `repomeow-cli` 进程运行。
//!
//! 工具安全策略:
//! - 只读工具(`read` / `grep` / `find` / `ls` 经 `RestrictedEnv` 收敛在项目根目录内,
//!   拒绝 shell 与根外/符号链接逃逸;`read_project_file` 内部亦做 canonicalize 根前缀校验)
//!   默认直接执行;
//! - 副作用工具(`bash` / `write` / `edit`)默认不执行:模型发起未授权调用时由
//!   `before_tool_call` 拦截(`terminate: true`),记入 `pending_tool_calls` 并以
//!   `status = "approval_required"` / `finish_reason = "tool_approval_required"` 收尾(退出码 0);
//!   只有显式 `--auto-approve` 或 `--allow-tools <name>` 才放行对应副作用工具。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;

use crate::agent::chat_tools::{read_project_file_tool, ChatToolContext};
use crate::agent::harness::env::TokioEnv;
use crate::agent::harness::restricted_env::RestrictedEnv;
use crate::agent::harness::tools::bash::create_local_bash_tool;
use crate::agent::harness::tools::index::{
    create_edit_tool, create_find_tool, create_grep_tool, create_ls_tool, create_read_tool,
    create_write_tool,
};
use crate::agent::harness::uuid::uuid_v7;
use crate::agent::llm::retry::DEFAULT_BASE_DELAY_MS;
use crate::agent::llm::{stream_simple, AssistantContent, Model, SimpleStreamOptions, Usage};
use crate::agent::types::{
    AgentLoopConfig, AgentMessage, AgentState, BeforeToolCallHookFn, BeforeToolCallResult,
    ToolExecutionMode,
};
use crate::agent::Agent;
use crate::ai::catalog::{self, ModelRef};
use crate::commands::usage::insert_usage_row;
use crate::db::Db;
use crate::error::ErrorCode;
use crate::models::AiUsageRecord;
use crate::path_util::clean_str;
use crate::time_util::{now_ts, now_ts_nanos};

use super::history::{self, SavedContext};
use super::session::{
    build_system_prompt, default_convert_to_llm, lookup_project_id, resolve_prefs, ResolvedPrefs,
};
use super::stream::{error_event_stream, estimate_context_breakdown};
use super::turn::{run_chat_prompt_with_policy, CHAT_MAX_RETRIES};
use super::{
    usage_to_summary, CancelCell, ChatContextBreakdown, ChatEvent, ChatSession, ChatUsageSummary,
    EventSink,
};
use crate::cli::util::ToolFailure;

/// `--thinking` 合法取值(与 GUI `ai-config.json` `chat.thinking` 一致)。
pub(crate) const CHAT_THINKING_LEVELS: [&str; 7] =
    ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// 默认只读工具集(路径限制在项目根目录内)。
pub(crate) const READ_ONLY_TOOLS: [&str; 5] = ["read", "grep", "find", "ls", "read_project_file"];
/// 需要显式授权才执行的副作用工具。
pub(crate) const SIDE_EFFECT_TOOLS: [&str; 3] = ["bash", "write", "edit"];

pub(crate) const DEFAULT_TIMEOUT_SECS: u64 = 300;
pub(crate) const DEFAULT_SESSION_LIST_LIMIT: usize = 50;
pub(crate) const MAX_SESSION_LIST_LIMIT: usize = 500;
const SESSION_ID_MAX_LEN: usize = 128;

/// 校验 session-id 为安全字符集合(仅 ASCII 字母数字、`-`、`_`,1..=128 字符)。
/// 天然拒绝 `/`、`\`、`..`、控制字符与空白,杜绝目录穿越/注入。
pub(crate) fn validate_session_id(session_id: &str) -> Result<(), String> {
    if session_id.is_empty() || session_id.len() > SESSION_ID_MAX_LEN {
        return Err(format!(
            "session-id 长度须为 1..={SESSION_ID_MAX_LEN} 个字符"
        ));
    }
    if !session_id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(
            "session-id 只允许 ASCII 字母、数字、'-' 和 '_'，不允许 '/'、'\\'、'.' 或空白"
                .to_string(),
        );
    }
    Ok(())
}

pub(crate) fn is_valid_thinking(thinking: &str) -> bool {
    CHAT_THINKING_LEVELS.contains(&thinking)
}

/// 解析 `--model` 复合引用:支持 `providerId/modelId`(首个 `/` 拆分,模型 id 可含 `/`)
/// 与 `providerId:modelId`。返回 (provider_id, model_id)。
pub(crate) fn parse_model_ref(input: &str) -> Result<(String, String), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("--model 不能为空".to_string());
    }
    let colon_pos = trimmed.find(':');
    let slash_pos = trimmed.find('/');
    let pair = match (colon_pos, slash_pos) {
        (Some(colon), Some(slash)) if colon < slash => trimmed.split_once(':'),
        (_, Some(_)) => trimmed.split_once('/'),
        (Some(_), None) => trimmed.split_once(':'),
        (None, None) => None,
    };
    let Some((provider_id, model_id)) = pair else {
        return Err(format!(
            "模型引用格式非法: {trimmed}(须为 providerId/modelId 或 providerId:modelId)"
        ));
    };
    let (provider_id, model_id) = (provider_id.trim(), model_id.trim());
    if provider_id.is_empty() || model_id.is_empty() {
        return Err(format!(
            "模型引用格式非法: {trimmed}(providerId 与 modelId 均不能为空)"
        ));
    }
    Ok((provider_id.to_string(), model_id.to_string()))
}

/// 无头工具授权策略:只读工具恒放行;副作用工具须 `auto_approve` 或出现在 `allow_tools`。
#[derive(Debug, Clone, Default)]
pub(crate) struct HeadlessToolPolicy {
    pub auto_approve: bool,
    pub allow_tools: HashSet<String>,
}

impl HeadlessToolPolicy {
    pub fn is_allowed(&self, tool_name: &str) -> bool {
        self.auto_approve
            || READ_ONLY_TOOLS.contains(&tool_name)
            || self.allow_tools.contains(tool_name)
    }

    /// 校验 `--allow-tools` 中的名称均为已挂载的已知工具名。
    pub fn validate_allow_tools(names: &[String]) -> Result<Vec<String>, ToolFailure> {
        let mut normalized = Vec::with_capacity(names.len());
        for raw in names {
            let name = raw.trim();
            if !READ_ONLY_TOOLS.contains(&name) && !SIDE_EFFECT_TOOLS.contains(&name) {
                let known = READ_ONLY_TOOLS
                    .iter()
                    .chain(SIDE_EFFECT_TOOLS.iter())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(ToolFailure::new(
                    "invalid_arguments",
                    format!("--allow-tools 包含未知工具名: {name}"),
                )
                .with_detail(format!("可用工具名: {known}")));
            }
            normalized.push(name.to_string());
        }
        Ok(normalized)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct HeadlessChatOptions {
    pub project_path: String,
    pub message: String,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub thinking: Option<String>,
    pub auto_approve: bool,
    pub allow_tools: Vec<String>,
    pub timeout_secs: u64,
}

/// `chat send` 单回合最终结果(默认模式作为单个 JSON 输出;`--jsonl` 模式并入最后一行 `done`)。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeadlessChatOutput {
    pub session_id: String,
    /// `ok` 或 `approval_required`(后者退出码仍为 0,需看 `status` / `finishReason`)。
    pub status: String,
    /// `stop` / `length` / `tool_approval_required`。
    pub finish_reason: String,
    pub message: String,
    pub message_id: Option<String>,
    pub usage: ChatUsageSummary,
    pub tool_call_count: usize,
    pub pending_tool_calls: Vec<Value>,
}

impl HeadlessChatOutput {
    /// 转为带 `"type":"done"` 的 NDJSON 终行对象。
    pub fn to_done_event(&self) -> Value {
        let mut map = serde_json::to_value(self)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        map.insert("type".to_string(), Value::String("done".to_string()));
        Value::Object(map)
    }
}

/// 与前端 `src/stores/chat.ts` 对齐的持久化时间线状态(字段名与 `ChatStoredState` 一致)。
struct UiTimelineState {
    messages: Vec<Value>,
    tool_runs: Map<String, Value>,
    streaming_text: String,
    streaming_thinking: String,
    pending_tool_run_ids: Vec<String>,
    last_assistant_message_id: Option<String>,
    context_tokens: Option<i64>,
    context_breakdown: Option<ChatContextBreakdown>,
    cache_hit_input_tokens: i64,
    cache_hit_cached_tokens: i64,
}

impl UiTimelineState {
    fn from_state(
        state: Option<&Value>,
        context_tokens: i64,
        breakdown: Option<ChatContextBreakdown>,
    ) -> Self {
        let state_messages = state
            .and_then(|value| value.get("messages"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let tool_runs = state
            .and_then(|value| value.get("toolRuns"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let saved_context_tokens = state
            .and_then(|value| value.get("contextTokens"))
            .and_then(Value::as_i64)
            .or((context_tokens > 0).then_some(context_tokens));
        let saved_breakdown = state
            .and_then(|value| value.get("contextBreakdown"))
            .cloned()
            .and_then(|value| serde_json::from_value::<ChatContextBreakdown>(value).ok())
            .or(breakdown);
        let cache_hit_input_tokens = state
            .and_then(|value| value.get("cacheHitInputTokens"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let cache_hit_cached_tokens = state
            .and_then(|value| value.get("cacheHitCachedTokens"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Self {
            messages: state_messages,
            tool_runs,
            streaming_text: String::new(),
            streaming_thinking: String::new(),
            pending_tool_run_ids: Vec::new(),
            last_assistant_message_id: None,
            context_tokens: saved_context_tokens,
            context_breakdown: saved_breakdown,
            cache_hit_input_tokens,
            cache_hit_cached_tokens,
        }
    }

    fn push_user(&mut self, text: &str) {
        let created_at = now_ts_nanos() / 1_000_000;
        self.messages.push(json!({
            "id": format!("chat-msg-{created_at}-{}", uuid_v7()),
            "role": "user",
            "createdAt": created_at,
            "content": text,
            "toolRunIds": [],
        }));
    }

    fn handle(&mut self, event: &ChatEvent) {
        match event {
            ChatEvent::TextDelta { delta } => self.streaming_text.push_str(delta),
            ChatEvent::ThinkingDelta { delta } => self.streaming_thinking.push_str(delta),
            ChatEvent::ToolCall { id, name, args } => {
                let previous = self.tool_runs.get(id);
                let ok = previous
                    .and_then(|run| run.get("ok"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let summary = previous
                    .and_then(|run| run.get("summary"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.tool_runs.insert(
                    id.clone(),
                    json!({ "id": id, "name": name, "args": args, "ok": ok, "summary": summary }),
                );
                if !self.pending_tool_run_ids.contains(id) {
                    self.pending_tool_run_ids.push(id.clone());
                }
            }
            ChatEvent::ToolResult { id, ok, summary } => {
                if let Some(run) = self.tool_runs.get_mut(id).and_then(Value::as_object_mut) {
                    run.insert("ok".to_string(), Value::Bool(*ok));
                    run.insert("summary".to_string(), Value::String(summary.clone()));
                }
            }
            ChatEvent::TurnEnd {
                context_tokens,
                breakdown,
            } => {
                if !self.streaming_text.is_empty()
                    || !self.streaming_thinking.is_empty()
                    || !self.pending_tool_run_ids.is_empty()
                {
                    let created_at = now_ts_nanos() / 1_000_000;
                    let id = format!("chat-msg-{created_at}-{}", uuid_v7());
                    let mut message = json!({
                        "id": id,
                        "role": "assistant",
                        "createdAt": created_at,
                        "content": self.streaming_text,
                        "toolRunIds": self.pending_tool_run_ids,
                    });
                    if !self.streaming_thinking.is_empty() {
                        message["thinking"] =
                            Value::String(std::mem::take(&mut self.streaming_thinking));
                    }
                    self.last_assistant_message_id = Some(id);
                    self.messages.push(message);
                }
                self.streaming_text.clear();
                self.streaming_thinking.clear();
                self.pending_tool_run_ids.clear();
                if context_tokens.is_some() {
                    self.context_tokens = *context_tokens;
                }
                if breakdown.is_some() {
                    self.context_breakdown = *breakdown;
                }
            }
            ChatEvent::RetryScheduled { .. } => {
                self.streaming_text.clear();
                self.streaming_thinking.clear();
                self.pending_tool_run_ids.clear();
            }
            _ => {}
        }
    }

    fn mark_tool_runs_blocked(&mut self, pending: &[Value]) {
        for item in pending {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(run) = self.tool_runs.get_mut(id).and_then(Value::as_object_mut) {
                run.insert("ok".to_string(), Value::Bool(false));
                run.insert(
                    "summary".to_string(),
                    Value::String("未执行:需 --auto-approve 或 --allow-tools 授权".to_string()),
                );
            }
        }
    }

    fn last_message_id(&self) -> Option<String> {
        self.last_assistant_message_id.clone().or_else(|| {
            self.messages
                .last()
                .and_then(|message| message.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
    }

    fn first_user_text(&self) -> Option<&str> {
        self.messages
            .iter()
            .find(|message| message.get("role").and_then(Value::as_str) == Some("user"))
            .and_then(|message| message.get("content").and_then(Value::as_str))
    }

    fn to_state_value(&self, usage: &ChatUsageSummary) -> Value {
        let cached = usage.cached_tokens.unwrap_or(0);
        json!({
            "messages": self.messages,
            "toolRuns": self.tool_runs,
            "lastUsage": usage,
            "contextTokens": self.context_tokens,
            "contextBreakdown": self.context_breakdown,
            "cacheHitInputTokens": self.cache_hit_input_tokens + usage.input_tokens,
            "cacheHitCachedTokens": self.cache_hit_cached_tokens + cached,
        })
    }
}

/// 把 GUI `ChatEvent` 序列化为 NDJSON 事件对象(tag 由 `kind` 改名为 `type`,字段 camelCase 不变)。
fn chat_event_to_ndjson(event: &ChatEvent) -> Option<Value> {
    if matches!(event, ChatEvent::Done { .. } | ChatEvent::Error { .. }) {
        return None;
    }
    let mut map = serde_json::to_value(event).ok()?.as_object().cloned()?;
    let kind = map.remove("kind")?;
    map.insert("type".to_string(), kind);
    Some(Value::Object(map))
}

struct ResolvedHeadlessModel {
    model: Model,
    api_key: String,
    provider_id: String,
    model_id: String,
    thinking: String,
}

fn resolve_headless_model(
    config_file: &catalog::AiConfigFile,
    model_arg: Option<&str>,
    thinking_arg: Option<&str>,
) -> Result<ResolvedHeadlessModel, ToolFailure> {
    if let Some(thinking) = thinking_arg {
        if !is_valid_thinking(thinking) {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("--thinking 取值非法: {thinking}"),
            )
            .with_detail(format!("可选值: {}", CHAT_THINKING_LEVELS.join("/"))));
        }
    }
    if let Some(model_input) = model_arg {
        let (provider_id, model_id) = parse_model_ref(model_input)
            .map_err(|message| ToolFailure::new("invalid_arguments", message))?;
        let model = catalog::resolve_model(config_file, &provider_id, &model_id)
            .map_err(|error| ToolFailure::from_app("指定的模型不存在", error))?;
        let api_key = config_file
            .providers
            .get(&provider_id)
            .map(|provider| provider.api_key.trim().to_string())
            .unwrap_or_default();
        if api_key.is_empty() {
            return Err(ToolFailure::new(
                ErrorCode::AiNotConfigured.as_str(),
                format!("厂商 {provider_id} 未配置 API Key"),
            ));
        }
        let thinking = thinking_arg.map(str::to_string).unwrap_or_else(|| {
            if model.reasoning {
                "medium".to_string()
            } else {
                "off".to_string()
            }
        });
        return Ok(ResolvedHeadlessModel {
            model,
            api_key,
            provider_id,
            model_id,
            thinking,
        });
    }

    let (
        model,
        ResolvedPrefs {
            model_ref,
            thinking,
        },
        api_key,
    ) = resolve_prefs(config_file)
        .map_err(|error| ToolFailure::from_app("未配置可用的 chat/默认 AI 模型", error))?;
    let thinking = thinking_arg.map(str::to_string).unwrap_or(thinking);
    let ModelRef {
        provider_id,
        model_id,
    } = model_ref;
    Ok(ResolvedHeadlessModel {
        model,
        api_key,
        provider_id,
        model_id,
        thinking,
    })
}

/// 无头 StreamFn:每次 LLM 调用按会话已确定的 provider/model 重读 `<data_root>/ai-config.json`
/// 刷新模型元数据与 api_key(不回退切换成别的 chat 默认模型),沿用 GUI 的 breakdown 估算。
fn headless_stream_fn(
    data_root: PathBuf,
    provider_id: String,
    model_id: String,
    fallback_model: Model,
    fallback_api_key: String,
    cancel_cell: CancelCell,
    breakdown: Arc<Mutex<Option<ChatContextBreakdown>>>,
) -> crate::agent::types::StreamFn {
    Arc::new(move |_model, context, options| {
        let data_root = data_root.clone();
        let provider_id = provider_id.clone();
        let model_id = model_id.clone();
        let fallback_model = fallback_model.clone();
        let fallback_api_key = fallback_api_key.clone();
        let cancel_cell = cancel_cell.clone();
        let breakdown = breakdown.clone();
        Box::pin(async move {
            let signal = cancel_cell.get();
            let config_file = catalog::load_ai_config_file_at(&data_root);
            let resolved = catalog::resolve_model(&config_file, &provider_id, &model_id)
                .ok()
                .map(|resolved_model| {
                    let api_key = config_file
                        .providers
                        .get(&provider_id)
                        .map(|provider| provider.api_key.trim().to_string())
                        .unwrap_or_default();
                    (resolved_model, api_key)
                })
                .filter(|(_, api_key)| !api_key.trim().is_empty());
            let (stream_model, api_key) = match resolved {
                Some(pair) => pair,
                None if fallback_api_key.trim().is_empty() => {
                    return error_event_stream(
                        &fallback_model,
                        "chat provider config unavailable or api key missing",
                    );
                }
                None => (fallback_model, fallback_api_key),
            };
            *breakdown.lock().unwrap() =
                Some(estimate_context_breakdown(&stream_model.id, &context));
            let base = options.unwrap_or_default();
            let options = SimpleStreamOptions {
                api_key: Some(api_key),
                ..base
            };
            stream_simple(stream_model, context, Some(options), signal)
        })
    })
}

fn headless_tools(
    project_root: &Path,
    project_name: &str,
    db: &Db,
    session_key: &str,
) -> Result<Vec<crate::agent::types::AgentTool>, ToolFailure> {
    let work_dir = project_root.to_string_lossy().to_string();
    // 指向项目根内一个不存在的哨兵路径,使 RestrictedEnv 事实只读、禁止 shell 与任何真实写入。
    let sentinel_write = project_root.join(".repomeow-chat-readonly-guard");
    let read_env = RestrictedEnv::for_agent(project_root, &sentinel_write).map_err(|error| {
        ToolFailure::new("invalid_arguments", "项目目录无法作为受限文件访问根目录")
            .with_detail(error.to_string())
    })?;
    let mut bash = create_local_bash_tool(work_dir.clone(), None);
    bash.execution_mode = Some(ToolExecutionMode::Sequential);
    let io_env: Arc<TokioEnv> = Arc::new(TokioEnv::new(work_dir));
    Ok(vec![
        create_read_tool(read_env.clone(), None),
        read_project_file_tool(&ChatToolContext {
            project_path: session_key.to_string(),
            project_name: project_name.to_string(),
            project_id: lookup_project_id(db, session_key),
            worktree_path: None,
        }),
        create_grep_tool(read_env.clone()),
        create_find_tool(read_env.clone()),
        create_ls_tool(read_env),
        bash,
        create_write_tool(io_env.clone()),
        create_edit_tool(io_env),
    ])
}

/// 构建无头 `ChatSession`(结构、监听器与 GUI `build_session` 一致,工具与 StreamFn 为无头版)。
#[allow(clippy::too_many_arguments)]
fn build_headless_session(
    data_root: &Path,
    resolved: &ResolvedHeadlessModel,
    db: &Db,
    session_key: &str,
    project_name: &str,
    project_root: &Path,
    policy: &HeadlessToolPolicy,
    pending_approvals: Arc<Mutex<Vec<Value>>>,
    event_sink: EventSink,
    cancel_cell: CancelCell,
    usage_cell: Arc<Mutex<Usage>>,
    context_tokens_cell: Arc<Mutex<i64>>,
    breakdown_cell: Arc<Mutex<Option<ChatContextBreakdown>>>,
) -> Result<ChatSession, ToolFailure> {
    let policy = policy.clone();
    let before_tool_call: BeforeToolCallHookFn = Arc::new(move |ctx, _signal| {
        let policy = policy.clone();
        let pending = pending_approvals.clone();
        let name = ctx.tool_call.name.clone();
        Box::pin(async move {
            if policy.is_allowed(&name) {
                return None;
            }
            pending.lock().unwrap().push(json!({
                "id": ctx.tool_call.id,
                "name": name,
                "args": ctx.args,
            }));
            Some(BeforeToolCallResult {
                args: None,
                block: true,
                reason: Some(format!(
                    "Tool '{name}' was not executed: headless CLI requires --auto-approve or --allow-tools {name}"
                )),
                terminate: true,
            })
        })
    });

    let tools = headless_tools(project_root, project_name, db, session_key)?;
    let last_compaction_ts = Arc::new(Mutex::new(0));
    let system_prompt = format!(
        "{}\n\n# 当前运行环境(CLI 无头模式)\n当前通过 CLI 无桌面窗口运行,只挂载以下工具:\n- 只读工具(默认可直接执行,访问范围严格限制在项目目录内):read、read_project_file、grep、find、ls。\n- 副作用工具(需调用方显式 --auto-approve 或 --allow-tools 授权才会真正执行):bash、write、edit。\n桌面端的 Wiki、自定义命令、报告、终端 Tab、项目服务等工具在当前环境不可用,请勿调用。若工具返回未授权,不要重复尝试调用,直接说明所需授权并结束本轮。\n",
        build_system_prompt(project_name, session_key)
    );
    let thinking_level = catalog::parse_thinking_level(&resolved.thinking);
    let loop_config = AgentLoopConfig {
        model: resolved.model.clone(),
        stream: SimpleStreamOptions {
            api_key: Some(resolved.api_key.clone()),
            ..Default::default()
        },
        convert_to_llm: default_convert_to_llm(),
        transform_context: None,
        get_api_key: None,
        finish_turn: None,
        prepare_next_turn: None,
        get_steering_messages: None,
        get_follow_up_messages: None,
        tool_execution: ToolExecutionMode::Parallel,
        before_tool_call: Some(before_tool_call),
        after_tool_call: None,
        prepare_request: None,
    };
    let agent = Arc::new(Agent::new(
        AgentState {
            system_prompt,
            model: resolved.model.clone(),
            thinking_level,
            tools,
            messages: Vec::new(),
            is_streaming: false,
            streaming_message: None,
            pending_tool_calls: HashSet::new(),
            error_message: None,
        },
        loop_config,
        headless_stream_fn(
            data_root.to_path_buf(),
            resolved.provider_id.clone(),
            resolved.model_id.clone(),
            resolved.model.clone(),
            resolved.api_key.clone(),
            cancel_cell.clone(),
            breakdown_cell.clone(),
        ),
    ));
    let session = ChatSession {
        agent,
        cancel_cell,
        sink: event_sink,
        usage: usage_cell,
        context_tokens: context_tokens_cell,
        breakdown: breakdown_cell,
        busy: Arc::new(AtomicBool::new(false)),
        run_id: Arc::new(Mutex::new(String::new())),
        prefs: Arc::new(Mutex::new(Some(ResolvedPrefs {
            model_ref: ModelRef {
                provider_id: resolved.provider_id.clone(),
                model_id: resolved.model_id.clone(),
            },
            thinking: resolved.thinking.clone(),
        }))),
        last_compaction_ts,
    };
    session.agent.subscribe(super::events::chat_event_listener(
        session.usage.clone(),
        session.context_tokens.clone(),
        session.breakdown.clone(),
        session.sink.clone(),
    ));
    Ok(session)
}

fn assistant_final_text(session: &ChatSession) -> (String, String) {
    // 审批拦截以 terminate 收尾时,agent 消息尾部是 toolResult,故从尾部向前找最近一条 assistant。
    let last_assistant =
        session
            .agent
            .messages()
            .into_iter()
            .rev()
            .find_map(|message| match message {
                crate::agent::types::AgentMessage::Message(
                    crate::agent::types::TypedMessage::Assistant(assistant),
                ) => Some(assistant),
                _ => None,
            });
    if let Some(assistant) = last_assistant {
        let text = assistant
            .content
            .iter()
            .filter_map(|block| match block {
                AssistantContent::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let finish_reason = match assistant.stop_reason {
            crate::agent::llm::StopReason::Length => "length",
            _ => "stop",
        };
        (text, finish_reason.to_string())
    } else {
        (String::new(), "stop".to_string())
    }
}

fn record_headless_usage(db: &Db, model_id: &str, usage: &Usage, duration_ms: i64) {
    let record = AiUsageRecord {
        task_type: "chat".to_string(),
        model: model_id.to_string(),
        input_tokens: (usage.input > 0).then_some(usage.input),
        output_tokens: (usage.output > 0).then_some(usage.output),
        total_tokens: (usage.total_tokens > 0).then_some(usage.total_tokens),
        duration_ms: Some(duration_ms),
        cached_tokens: (usage.cache_read > 0).then_some(usage.cache_read),
    };
    if let Ok(conn) = db.0.lock() {
        if let Err(error) = insert_usage_row(&conn, &record, now_ts()) {
            eprintln!("[chat] 记录无头 chat AI 用量失败: {error}");
        }
    }
}

fn lookup_project_name(db: &Db, session_key: &str, fallback_root: &Path) -> String {
    let name: Option<String> = db.0.lock().ok().and_then(|conn| {
        conn.query_row(
            "SELECT name FROM projects WHERE path = ?1",
            [session_key],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    });
    name.unwrap_or_else(|| {
        fallback_root
            .file_name()
            .map(|part| part.to_string_lossy().into_owned())
            .filter(|part| !part.is_empty())
            .unwrap_or_else(|| session_key.to_string())
    })
}

/// 执行一次无头用户回合(内部多步工具循环直到最终回复、审批拦截或超时)。
/// 会话历史写入 GUI 同一张 `chat_history` / `chat_active_sessions` 表。
pub(crate) async fn run_headless_chat(
    db: &Db,
    data_root: &Path,
    options: HeadlessChatOptions,
    on_ndjson_event: Option<Arc<dyn Fn(Value) + Send + Sync>>,
) -> Result<HeadlessChatOutput, ToolFailure> {
    let message = options.message.trim();
    if message.is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "消息内容不能为空或纯空白",
        ));
    }
    let session_key = clean_str(&options.project_path);
    let project_root = PathBuf::from(&session_key);
    if !project_root.is_dir() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("项目目录不存在或不是目录: {session_key}"),
        ));
    }
    let session_id = match options.session_id.as_deref() {
        Some(id) => {
            validate_session_id(id)
                .map_err(|message| ToolFailure::new("invalid_arguments", message))?;
            id.to_string()
        }
        None => format!("chat-{}", uuid_v7()),
    };
    let allow_tools = HeadlessToolPolicy::validate_allow_tools(&options.allow_tools)?;
    let policy = HeadlessToolPolicy {
        auto_approve: options.auto_approve,
        allow_tools: allow_tools.into_iter().collect(),
    };

    let config_file = catalog::load_ai_config_file_at(data_root);
    let resolved = resolve_headless_model(
        &config_file,
        options.model.as_deref(),
        options.thinking.as_deref(),
    )?;
    let project_name = lookup_project_name(db, &session_key, &project_root);

    // 加载指定会话的历史上下文与 GUI 时间线(不从全局 active 指针猜测)。
    let existing_loaded = {
        let conn =
            db.0.lock()
                .map_err(|_| ToolFailure::new("db_error", "数据库锁异常"))?;
        let context = history::load_session_context(&conn, &session_key, &session_id)
            .map_err(|error| ToolFailure::from_app("读取会话上下文失败", error))?;
        match context {
            Some(saved) => {
                let snapshot = history::query_session_snapshot(&conn, &session_key, &session_id)
                    .map_err(|error| ToolFailure::from_app("读取会话历史失败", error))?;
                Some((snapshot.map(|snap| snap.state), saved))
            }
            None => None,
        }
    };
    let existing_state = existing_loaded
        .as_ref()
        .and_then(|(state, _)| state.clone());
    let previous_tool_ids: HashSet<String> = existing_state
        .as_ref()
        .and_then(|state| state.get("toolRuns"))
        .and_then(Value::as_object)
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default();

    let ui_timeline = {
        let (context_tokens, breakdown) = existing_loaded
            .as_ref()
            .map(|(_, saved)| (saved.context_tokens, saved.breakdown))
            .unwrap_or((0, None));
        Arc::new(Mutex::new(UiTimelineState::from_state(
            existing_state.as_ref(),
            context_tokens,
            breakdown,
        )))
    };

    let pending_approvals: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let sink_cell: EventSink = Arc::new(Mutex::new(None));
    let cancel_cell = CancelCell::default();
    let cancel_token = CancellationToken::new();
    cancel_cell.set(cancel_token.clone());
    let usage_cell = Arc::new(Mutex::new(Usage::zero()));
    let context_tokens_cell = Arc::new(Mutex::new(0));
    let breakdown_cell = Arc::new(Mutex::new(None));

    let session = build_headless_session(
        data_root,
        &resolved,
        db,
        &session_key,
        &project_name,
        &project_root,
        &policy,
        pending_approvals.clone(),
        sink_cell.clone(),
        cancel_cell.clone(),
        usage_cell.clone(),
        context_tokens_cell.clone(),
        breakdown_cell.clone(),
    )?;

    // 恢复已有会话的 agent 消息与统计上下文(与 GUI `restore_active_context` 同字段)。
    if let Some((_, saved)) = &existing_loaded {
        session.agent.set_messages(saved.messages.clone());
        *session.context_tokens.lock().unwrap() = saved.context_tokens;
        *session.breakdown.lock().unwrap() = saved.breakdown;
        *session.last_compaction_ts.lock().unwrap() = saved.last_compaction_ts;
    }

    let emit: Arc<dyn Fn(ChatEvent) + Send + Sync> = {
        let ui_timeline = ui_timeline.clone();
        let on_ndjson_event = on_ndjson_event.clone();
        Arc::new(move |event: ChatEvent| {
            ui_timeline.lock().unwrap().handle(&event);
            if let (Some(sink), Some(ndjson)) = (&on_ndjson_event, chat_event_to_ndjson(&event)) {
                sink(ndjson);
            }
        })
    };
    *sink_cell.lock().unwrap() = Some(emit.clone());

    // session_start 作为 `--jsonl` 第一条事件,便于脚本尽早拿到 sessionId。
    if let Some(sink) = &on_ndjson_event {
        sink(json!({
            "type": "session_start",
            "sessionId": session_id,
            "projectPath": session_key,
            "model": format!("{}/{}", resolved.provider_id, resolved.model_id),
        }));
    }

    ui_timeline.lock().unwrap().push_user(message);
    let prompt = AgentMessage::user_text(message.to_string(), now_ts_nanos() / 1_000_000);
    let started = Instant::now();
    let timeout_secs = options.timeout_secs.max(1);
    let run_result = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        run_chat_prompt_with_policy(
            &session.agent,
            prompt,
            &cancel_token,
            CHAT_MAX_RETRIES,
            DEFAULT_BASE_DELAY_MS,
            None,
            {
                let emit = emit.clone();
                move |event| emit(event)
            },
        ),
    )
    .await;

    let usage_snapshot = usage_cell.lock().unwrap().clone();
    let context_tokens = *session.context_tokens.lock().unwrap();
    let duration_ms = started.elapsed().as_millis() as i64;
    session.cancel_cell.clear();
    session.sink.lock().unwrap().take();
    record_headless_usage(db, &resolved.model_id, &usage_snapshot, duration_ms);

    let run_outcome = match run_result {
        Ok(outcome) => outcome,
        Err(_) => {
            cancel_token.cancel();
            session.agent.abort();
            return Err(ToolFailure::new(
                "chat_timeout",
                format!("chat 回合超过 {timeout_secs} 秒超时上限,已取消并清理工具资源"),
            ));
        }
    };
    if let Err(error) = run_outcome {
        // `before_tool_call` 以 terminate 拦截副作用工具时,agent 循环直接停在 toolResult 尾部,
        // `run_chat_prompt_with_policy` 会因末尾非 assistant 返回 Err;有审批记录即按正常审批拦截收尾。
        if pending_approvals.lock().unwrap().is_empty() {
            return Err(
                ToolFailure::new(ErrorCode::AiRequestFailed.as_str(), "chat 回合执行失败")
                    .with_detail(error),
            );
        }
    }
    if cancel_token.is_cancelled() {
        return Err(ToolFailure::new("agent_canceled", "chat 回合被取消"));
    }

    let summary = usage_to_summary(&usage_snapshot, context_tokens);
    let (mut final_text, mut finish_reason) = assistant_final_text(&session);
    let pending_tool_calls = std::mem::take(&mut *pending_approvals.lock().unwrap());

    let (status, tool_call_count, message_id) = {
        let mut ui = ui_timeline.lock().unwrap();
        let tool_call_count = ui
            .tool_runs
            .keys()
            .filter(|key| !previous_tool_ids.contains(*key))
            .count();
        let status = if !pending_tool_calls.is_empty() {
            ui.mark_tool_runs_blocked(&pending_tool_calls);
            finish_reason = "tool_approval_required".to_string();
            if final_text.trim().is_empty() {
                final_text = format!(
                    "模型请求执行 {} 个需授权的工具,当前未执行。请确认后加 --auto-approve 或 --allow-tools 重试。",
                    pending_tool_calls.len()
                );
            }
            "approval_required".to_string()
        } else {
            "ok".to_string()
        };
        let ui_value = ui.to_state_value(&summary);
        let context = SavedContext {
            messages: session.agent.messages(),
            context_tokens,
            breakdown: *session.breakdown.lock().unwrap(),
            last_compaction_ts: *session.last_compaction_ts.lock().unwrap(),
        };
        let title = ui
            .first_user_text()
            .unwrap_or(message)
            .chars()
            .take(80)
            .collect::<String>();
        history::upsert_session_snapshot(
            db,
            &session_key,
            &session_id,
            &title,
            &ui_value,
            &context,
        )
        .map_err(|error| ToolFailure::from_app("保存 chat 会话历史失败", error))?;
        let message_id = ui.last_message_id();
        (status, tool_call_count, message_id)
    };

    let output = HeadlessChatOutput {
        session_id: session_id.clone(),
        status,
        finish_reason,
        message: final_text,
        message_id,
        usage: summary,
        tool_call_count,
        pending_tool_calls,
    };
    if let Some(sink) = &on_ndjson_event {
        sink(output.to_done_event());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::types::ToolExecutionMode;
    use rusqlite::Connection;

    #[test]
    fn session_id_validation_blocks_traversal_and_unsafe_chars() {
        for bad in [
            "",
            "../../evil",
            "..",
            "a/b",
            "a\\b",
            "a..b",
            "with space",
            "id\n",
            &"x".repeat(129),
        ] {
            assert!(validate_session_id(bad).is_err(), "should reject {bad:?}");
        }
        for good in [
            "chat-019c-abc_DEF",
            "chat-msg-1712345678901-abc123",
            "A1_b-c",
        ] {
            assert!(validate_session_id(good).is_ok(), "should accept {good}");
        }
    }

    #[test]
    fn model_ref_and_thinking_parsing() {
        assert_eq!(
            parse_model_ref("deepseek/deepseek-v4-pro").unwrap(),
            ("deepseek".to_string(), "deepseek-v4-pro".to_string())
        );
        assert_eq!(
            parse_model_ref("openai:org/gpt-5").unwrap(),
            ("openai".to_string(), "org/gpt-5".to_string())
        );
        assert!(parse_model_ref("just-model").is_err());
        assert!(parse_model_ref("p/").is_err());
        assert!(is_valid_thinking("high"));
        assert!(is_valid_thinking("off"));
        assert!(!is_valid_thinking("ultra"));
    }

    #[test]
    fn tool_policy_only_allows_readonly_by_default() {
        let policy = HeadlessToolPolicy::default();
        for name in READ_ONLY_TOOLS {
            assert!(policy.is_allowed(name));
        }
        for name in SIDE_EFFECT_TOOLS {
            assert!(!policy.is_allowed(name));
        }
        assert!(HeadlessToolPolicy::validate_allow_tools(&["rm".into()]).is_err());
        assert!(
            HeadlessToolPolicy::validate_allow_tools(&[" bash ".into(), "write".into()]).is_ok()
        );
    }

    fn database() -> Db {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init(&conn).unwrap();
        Db(Mutex::new(conn))
    }

    #[test]
    fn saved_session_matches_gui_history_and_restore_paths() {
        use super::super::history;
        use crate::agent::llm::Model;
        let db = database();
        let path = "/tmp/repomeow-headless-chat-compat";
        use crate::agent::types::{ToolResultMessage, TypedMessage};
        let assistant = AgentMessage::Message(TypedMessage::Assistant(
            serde_json::from_value(json!({
                "role": "assistant", "api": "openai-completions", "provider": "mock", "model": "m",
                "content": [{"type": "text", "text": "最终答案"}],
                "usage": {"input": 10, "output": 4, "totalTokens": 14},
                "stopReason": "stop", "timestamp": 20,
            }))
            .unwrap(),
        ));
        let tool_result_msg: ToolResultMessage = serde_json::from_value(json!({
            "role": "toolResult", "toolCallId": "t1", "toolName": "read",
            "content": [{"type": "text", "text": "file body"}], "isError": false, "timestamp": 19,
        }))
        .unwrap();
        let tool_result = AgentMessage::Message(TypedMessage::ToolResult(tool_result_msg));
        let context = SavedContext {
            messages: vec![
                AgentMessage::user_text("原始提问", 10),
                tool_result,
                assistant,
            ],
            context_tokens: 14,
            breakdown: None,
            last_compaction_ts: 0,
        };
        let state = json!({
            "messages": [
                {"id": "m1", "role": "user", "createdAt": 1000, "content": "原始提问", "toolRunIds": []},
                {"id": "m2", "role": "assistant", "createdAt": 2000, "content": "最终答案", "toolRunIds": []},
            ],
            "toolRuns": {},
            "lastUsage": null,
            "contextTokens": 14,
            "contextBreakdown": null,
            "cacheHitInputTokens": 10,
            "cacheHitCachedTokens": 0,
        });
        history::upsert_session_snapshot(&db, path, "chat-test-1", "原始提问", &state, &context)
            .unwrap();

        // GUI 列表/加载核心直接可读。
        let gui_history = history::get_history(&db, path).unwrap();
        assert_eq!(gui_history.entries.len(), 1);
        assert_eq!(gui_history.entries[0].id, "chat-test-1");
        assert_eq!(gui_history.active.as_ref().unwrap().entry.id, "chat-test-1");
        assert_eq!(gui_history.active.as_ref().unwrap().state, state);

        // 用 GUI 的 restore_active_context 恢复到内存会话,验证消息与统计字段完整还原。
        let model = Model::from_settings("m", "http://localhost");
        let agent = Arc::new(Agent::new(
            AgentState {
                system_prompt: String::new(),
                model: model.clone(),
                thinking_level: catalog::parse_thinking_level("off"),
                tools: Vec::new(),
                messages: Vec::new(),
                is_streaming: false,
                streaming_message: None,
                pending_tool_calls: HashSet::new(),
                error_message: None,
            },
            AgentLoopConfig {
                model,
                stream: SimpleStreamOptions::default(),
                convert_to_llm: default_convert_to_llm(),
                transform_context: None,
                get_api_key: None,
                finish_turn: None,
                prepare_next_turn: None,
                get_steering_messages: None,
                get_follow_up_messages: None,
                tool_execution: ToolExecutionMode::Sequential,
                before_tool_call: None,
                after_tool_call: None,
                prepare_request: None,
            },
            Arc::new(|_, _, _| {
                Box::pin(async move { unreachable!("restore_active_context 不触发 LLM 流调用") })
            }),
        ));
        let session = ChatSession {
            agent,
            cancel_cell: CancelCell::default(),
            sink: Arc::new(Mutex::new(None)),
            usage: Arc::new(Mutex::new(Usage::zero())),
            context_tokens: Arc::new(Mutex::new(0)),
            breakdown: Arc::new(Mutex::new(None)),
            busy: Arc::new(AtomicBool::new(false)),
            run_id: Arc::new(Mutex::new(String::new())),
            prefs: Arc::new(Mutex::new(None)),
            last_compaction_ts: Arc::new(Mutex::new(0)),
        };
        history::restore_active_context(&db, &clean_str(path), &session).unwrap();
        assert_eq!(session.agent.messages(), context.messages);
        assert_eq!(*session.context_tokens.lock().unwrap(), 14);

        assert!(history::delete_session_row(&db, path, "chat-test-1").unwrap());
        assert!(!history::delete_session_row(&db, path, "chat-test-1").unwrap());
        assert!(history::get_history(&db, path).unwrap().entries.is_empty());
    }
}
