//! `@earendil-works/pi-ai` 的统一类型契约、事件流与 provider adapters。
//!
//! 对齐蓝本:`D:\code\pi\packages\ai`。Rust 以静态 match 替代 TS provider registry;
//! adapter 的请求转换、流事件与终态语义保持一致。

mod adapter_utils;
pub mod anthropic_messages;
mod estimate;
pub mod event_stream;
pub mod google_generative_ai;
pub mod openai_completions;
pub mod openai_responses;
mod openai_retry;
pub mod overflow;
pub mod retry;
mod sse;
pub(crate) mod tool_arguments;
pub mod types;
pub mod validate;

pub use types::*;

use tokio_util::sync::CancellationToken;

use crate::time_util::now_ts_nanos;
use event_stream::event_stream;

/// 传输层错误 → 带根因的可读文案。
///
/// `reqwest::Error` 的 Display 只有「error sending request for url (...)",
/// 真正的 DNS 解析失败、连接被拒、证书不受信任全在 source 链里。把它逐层拼上,
/// 前端分类与用户排障才有依据(否则「网络不可达」「证书错误」「超时」无法区分)。
pub(crate) fn transport_error_text(error: &reqwest::Error) -> String {
    let mut parts = vec![match (error.is_timeout(), error.is_connect()) {
        // 显式打标签:调用方按文本分类时不必猜 reqwest 的措辞
        (true, _) => "timeout",
        (_, true) => "connect error",
        _ => "transfer error",
    }
    .to_string()];
    parts.push(error.to_string());
    let mut source: Option<&dyn std::error::Error> = std::error::Error::source(error);
    while let Some(item) = source {
        let text = item.to_string();
        if !text.is_empty() && !parts.iter().any(|part| part == &text) {
            parts.push(text);
        }
        source = item.source();
    }
    parts.join(": ")
}

/// 发送请求并仅限制等待响应头的时间；响应后的流式正文不受该超时影响。
pub(crate) async fn send_with_header_timeout(
    request: reqwest::RequestBuilder,
    timeout_ms: Option<u64>,
) -> Result<reqwest::Response, String> {
    let send = request.send();
    match timeout_ms {
        Some(timeout_ms) => {
            match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), send).await {
                Ok(result) => result.map_err(|error| transport_error_text(&error)),
                Err(_) => Err(format!("timeout: request timed out after {timeout_ms}ms")),
            }
        }
        None => send.await.map_err(|error| transport_error_text(&error)),
    }
}

/// 流式/非流式共用的 HTTP 客户端:除了建连超时,还给**每次读取**设上界。
///
/// `send_with_header_timeout` 只限制「等待响应头」,响应头之后的正文读取原本完全
/// 不受约束:服务商半响应/流一发就停住时,调用方会无限挂起(TZD-169 复审 B3)。
/// `reqwest` 的 `read_timeout` 在每次成功读取后重置,既能打断停滞,又不会把
/// 长时间但仍在持续输出的流式响应误杀。
pub(crate) fn build_http_client(
    stall_timeout: std::time::Duration,
) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(stall_timeout)
        .build()
        .map_err(|error| format!("failed to build HTTP client: {error}"))
}

/// 默认的「读取停滞」上界:超过该时长没有新字节即判失败
pub(crate) const DEFAULT_STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// 按 `Model.api` 分派到与 pi 对齐的 `streamSimple` adapter。
pub fn stream_simple(
    model: Model,
    context: Context,
    options: Option<SimpleStreamOptions>,
    signal: Option<CancellationToken>,
) -> AssistantMessageEventStream {
    match model.api.as_str() {
        API_OPENAI_COMPLETIONS => {
            openai_completions::stream_openai_completions(model, context, options, signal)
        }
        API_OPENAI_RESPONSES => {
            openai_responses::stream_openai_responses(model, context, options, signal)
        }
        API_ANTHROPIC_MESSAGES => {
            anthropic_messages::stream_anthropic_messages(model, context, options, signal)
        }
        API_GOOGLE_GENERATIVE_AI => {
            google_generative_ai::stream_google_generative_ai(model, context, options, signal)
        }
        _ => unsupported_api_stream(model),
    }
}

/// 按 `Model.api` 分派的非流式(标准)一次性生成:同一请求语义(`stream: false`
/// 或对应的非 SSE 端点),响应体一次性读回并解析为最终 [`AssistantMessage`],
/// 终态语义(stopReason / errorMessage / usage)与流式终态消息一致。
/// 翻译、提交信息、日报/周报等无增量展示需求的单发调用走此路径。
pub async fn complete_simple(
    model: Model,
    context: Context,
    options: Option<SimpleStreamOptions>,
    signal: Option<CancellationToken>,
) -> AssistantMessage {
    let started_at = std::time::Instant::now();
    let mut result = match model.api.as_str() {
        API_OPENAI_COMPLETIONS => {
            openai_completions::complete_openai_completions(model, context, options, signal).await
        }
        API_OPENAI_RESPONSES => {
            openai_responses::complete_openai_responses(model, context, options, signal).await
        }
        API_ANTHROPIC_MESSAGES => {
            anthropic_messages::complete_anthropic_messages(model, context, options, signal).await
        }
        API_GOOGLE_GENERATIVE_AI => {
            google_generative_ai::complete_google_generative_ai(model, context, options, signal)
                .await
        }
        _ => unsupported_api_message(&model),
    };
    result.duration_ms = Some(started_at.elapsed().as_millis() as u64);
    result
}

fn unsupported_api_message(model: &Model) -> AssistantMessage {
    AssistantMessage {
        role: "assistant".to_string(),
        content: Vec::new(),
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: model.id.clone(),
        response_model: None,
        response_id: None,
        usage: Usage::zero(),
        stop_reason: StopReason::Error,
        error_message: Some(format!("No API provider registered for api: {}", model.api)),
        raw_stop_reason: None,
        end_turn: None,
        duration_ms: None,
        thinking_level: None,
        timestamp: now_ts_nanos() / 1_000_000,
    }
}

fn unsupported_api_stream(model: Model) -> AssistantMessageEventStream {
    let (stream, writer) = event_stream::<AssistantMessageEvent, AssistantMessage>();
    let error = unsupported_api_message(&model);
    writer.push(AssistantMessageEvent::Start {
        partial: error.clone(),
    });
    writer.push(AssistantMessageEvent::Error {
        reason: StopReason::Error,
        error: error.clone(),
    });
    writer.end_timed(error);
    stream
}
