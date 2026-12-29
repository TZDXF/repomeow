//! 多厂商 AI 接入配置(`~/.repomeow/ai-config.json`)。
//!
//! 格式对齐 pi 的 models.json(provider 列表 + 模型元数据),字段为 camelCase;
//! `api` 按 pi 的 wire adapter 语义支持 `openai-completions` / `openai-responses` /
//! `anthropic-messages` / `google-generative-ai`,模型级可覆盖厂商默认值。文件缺失时用
//! 空配置初始化;初始化时若旧版 `settings.json` 的
//! `aiBaseUrl/aiApiKey/aiModel` 三键仍在,额外合成一个「自定义」厂商完成
//! 迁移。文件损坏时备份后重新播种,绝不阻塞调用方。
//!
//! 消费方式:
//! - commit/report/wiki/测试连接:经 [`legacy_ai_config`] 投影成单一
//!   `AiConfig`(defaultModel 指向的厂商/模型),`sdk::load_config` 内部切换;
//! - 项目问答(chat):经 [`resolve_chat_prefs`] 取 chat 偏好(缺省回退
//!   defaultModel),再经 [`resolve_model`] 得到填全元数据的 `Model`。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::AppHandle;

use crate::agent::llm::types::{
    is_supported_api, InputKind, Model, ModelCost, ModelCostRates, ModelThinkingLevel,
    OpenAICompletionsCompat, API_OPENAI_COMPLETIONS,
};
use crate::app_data_dir;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::time_util::now_ts;

/// 配置文件名(位于 `~/.repomeow/` 下)。
pub const AI_CONFIG_FILE_NAME: &str = "ai-config.json";
const AI_CONFIG_VERSION: u32 = 1;
const BUILTIN_CONFIG: &str = include_str!("builtin_models.json");

// ── 配置结构(camelCase,与 pi models.json 同族) ─────────────────────

/// 顶层配置。`defaultModel` 是 commit/report/wiki/测试连接使用的默认模型;
/// `chat` 是问答面板的全局偏好。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfigFile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub providers: BTreeMap<String, AiProvider>,
    #[serde(default)]
    pub default_model: Option<ModelRef>,
    #[serde(default)]
    pub chat: ChatPrefs,
    #[serde(default)]
    pub task_models: BTreeMap<String, Option<ModelRef>>,
}

fn default_version() -> u32 {
    AI_CONFIG_VERSION
}

fn default_api() -> String {
    API_OPENAI_COMPLETIONS.to_string()
}

fn default_thinking() -> String {
    "medium".to_string()
}

/// 一个厂商；`api` 决定默认 wire adapter。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProvider {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_api")]
    pub api: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default)]
    pub models: Vec<AiModelDef>,
}

/// 厂商下的模型定义(元数据用于上下文占用、思考参数与成本计算)。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiModelDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling_params: Option<HashMap<String, Value>>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub reasoning: bool,
    /// 空列表按 `[Text]` 处理。
    #[serde(default)]
    pub input: Vec<InputKind>,
    #[serde(default)]
    pub context_window: i64,
    #[serde(default)]
    pub max_tokens: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ModelCost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level_map: Option<BTreeMap<String, Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<OpenAICompletionsCompat>,
}

/// 模型引用:厂商 id + 模型 id。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRef {
    pub provider_id: String,
    pub model_id: String,
}

/// 问答面板的全局偏好。`thinking` 取值:
/// `off/minimal/low/medium/high/xhigh/max`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPrefs {
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default = "default_thinking")]
    pub thinking: String,
}

impl Default for ChatPrefs {
    fn default() -> Self {
        Self {
            provider_id: None,
            model_id: None,
            thinking: default_thinking(),
        }
    }
}

// ── 读写(原子写;缺/坏 → 播种) ──────────────────────────────────────

pub fn config_path(app: &AppHandle) -> AppResult<PathBuf> {
    app_data_dir(app).map(|dir| dir.join(AI_CONFIG_FILE_NAME))
}

pub fn load_ai_config_file(app: &AppHandle) -> AiConfigFile {
    match app_data_dir(app) {
        Ok(dir) => load_ai_config_file_at(&dir),
        Err(error) => {
            eprintln!("[ai-catalog] 解析应用数据目录失败,使用内置目录: {error}");
            builtin_config()
        }
    }
}

/// 读取配置;缺失或损坏时播种(含旧 settings.json 键迁移)并尽力落盘。
pub fn load_ai_config_file_at(data_dir: &Path) -> AiConfigFile {
    // Seeding is also a write: do not let a concurrent first read replace a
    // configuration that another process just saved.
    let Ok(_guard) = crate::data_sync::lock_file(&data_dir.join("ai-config.lock")) else {
        return AiConfigFile::default();
    };
    load_ai_config_file_unlocked(data_dir)
}

fn load_ai_config_file_unlocked(data_dir: &Path) -> AiConfigFile {
    let path = data_dir.join(AI_CONFIG_FILE_NAME);
    let loaded = match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<AiConfigFile>(&raw) {
            Ok(mut config) => {
                normalize(&mut config);
                config
            }
            Err(error) => {
                eprintln!("[ai-catalog] {AI_CONFIG_FILE_NAME} 解析失败({error}),备份后重新播种");
                backup_corrupt(&path);
                seed_at(data_dir)
            }
        },
        Err(_) => seed_at(data_dir),
    };
    loaded
}

#[cfg(test)]
pub fn save_ai_config_file_at(data_dir: &Path, config: &AiConfigFile) -> AppResult<()> {
    save_ai_config_file_checked_at(data_dir, config, None).map(|_| ())
}

/// 规范化配置的确定性 SHA-256(格式 `sha256:<hex>`):序列化前递归排序对象 key,
/// 不受 HashMap 迭代顺序或文件排版影响,跨进程 round-trip 稳定。
pub fn ai_config_hash(config: &AiConfigFile) -> String {
    let mut normalized = config.clone();
    normalize(&mut normalized);
    let value = serde_json::to_value(&normalized).unwrap_or(Value::Null);
    let mut bytes = Vec::new();
    write_canonical_json(&value, &mut bytes);
    let digest = Sha256::digest(&bytes);
    format!("sha256:{}", hex_lower(&digest))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn write_canonical_json(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Object(map) => {
            out.push(b'{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                if let Ok(key_json) = serde_json::to_vec(key) {
                    out.extend_from_slice(&key_json);
                }
                out.push(b':');
                write_canonical_json(&map[key.as_str()], out);
            }
            out.push(b'}');
        }
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out);
            }
            out.push(b']');
        }
        other => {
            if let Ok(raw) = serde_json::to_vec(other) {
                out.extend_from_slice(&raw);
            }
        }
    }
}

fn hash_hex_part(hash: &str) -> String {
    let trimmed = hash.trim();
    let bare = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed);
    bare.to_ascii_lowercase()
}

/// 读取配置及对应的规范化 hash(同一 `ai-config.lock` 临界区)。
pub fn load_ai_config_file_with_hash_at(data_dir: &Path) -> AppResult<(AiConfigFile, String)> {
    let _guard = crate::data_sync::lock_file(&data_dir.join("ai-config.lock"))?;
    let config = load_ai_config_file_unlocked(data_dir);
    let hash = ai_config_hash(&config);
    Ok((config, hash))
}

/// 乐观并发条件写:在持有排他 `ai-config.lock` 的同一临界区内比较当前 hash 与
/// `expected_hash`,不一致返回 `ai_config_conflict` 且绝不覆盖;匹配或 None 时原子写回。
pub fn save_ai_config_file_checked_at(
    data_dir: &Path,
    config: &AiConfigFile,
    expected_hash: Option<&str>,
) -> AppResult<String> {
    let _guard = crate::data_sync::lock_file(&data_dir.join("ai-config.lock"))?;
    if let Some(expected) = expected_hash.filter(|value| !value.trim().is_empty()) {
        let current = load_ai_config_file_unlocked(data_dir);
        let current_hash = ai_config_hash(&current);
        if hash_hex_part(&current_hash) != hash_hex_part(expected) {
            return Err(AppError::coded(ErrorCode::AiConfigConflict, current_hash));
        }
    }
    save_ai_config_file_unlocked(data_dir, config)?;
    Ok(ai_config_hash(config))
}

/// 在 `ai-config.lock` 排他短锁内执行「读最新配置 → 修改 → 原子写回」,其余字段保留。
pub fn update_ai_config_locked<T>(
    data_dir: &Path,
    mutate: impl FnOnce(&mut AiConfigFile) -> AppResult<T>,
) -> AppResult<(T, String)> {
    let _guard = crate::data_sync::lock_file(&data_dir.join("ai-config.lock"))?;
    let mut config = load_ai_config_file_unlocked(data_dir);
    let result = mutate(&mut config)?;
    save_ai_config_file_unlocked(data_dir, &config)?;
    Ok((result, ai_config_hash(&config)))
}

fn save_ai_config_file_unlocked(data_dir: &Path, config: &AiConfigFile) -> AppResult<()> {
    let mut config = config.clone();
    normalize(&mut config);
    if config.providers.values().any(|provider| {
        !has_base_url_version(&provider.base_url)
            || provider.models.iter().any(|model| {
                model
                    .base_url
                    .as_deref()
                    .is_some_and(|base_url| !has_base_url_version(base_url))
            })
    }) {
        return Err(AppError::coded(ErrorCode::AiBaseUrlVersionRequired, ""));
    }
    let path = data_dir.join(AI_CONFIG_FILE_NAME);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::coded(ErrorCode::IoError, format!("{}: {e}", parent.display()))
        })?;
    }
    let body = serde_json::to_string_pretty(&config)
        .map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))?;
    crate::data_sync::atomic_write(&path, body.as_bytes())
        .map_err(|e| AppError::coded(ErrorCode::IoError, format!("{}: {e}", path.display())))?;
    Ok(())
}

/// Base URL 的最后一段必须是显式 API 版本,如 v1、v4、v1beta。
pub fn has_base_url_version(base_url: &str) -> bool {
    let segment = base_url
        .trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let Some(version) = segment.strip_prefix('v') else {
        return false;
    };
    let mut chars = version.chars();
    chars.next().is_some_and(|first| first.is_ascii_digit())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
}

/// 播种:空配置 + 旧 settings.json 三键迁移(三键齐备时合成「自定义」厂商)。
fn seed_at(data_dir: &Path) -> AiConfigFile {
    let mut config = AiConfigFile::default();
    let legacy = read_legacy_settings(data_dir);
    let base_url = legacy
        .get("aiBaseUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let api_key = legacy
        .get("aiApiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let model = legacy
        .get("aiModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if !base_url.is_empty() && !api_key.is_empty() && !model.is_empty() {
        config.providers.insert(
            LEGACY_PROVIDER_ID.to_string(),
            AiProvider {
                name: "自定义".to_string(),
                base_url: base_url.trim_end_matches('/').to_string(),
                api_key: api_key.to_string(),
                api: API_OPENAI_COMPLETIONS.to_string(),
                headers: None,
                models: vec![AiModelDef {
                    id: model.to_string(),
                    api: None,
                    base_url: None,
                    headers: None,
                    sampling_params: None,
                    name: String::new(),
                    reasoning: false,
                    input: vec![InputKind::Text],
                    context_window: 0,
                    max_tokens: 0,
                    cost: None,
                    thinking_level_map: None,
                    compat: None,
                }],
            },
        );
        config.default_model = Some(ModelRef {
            provider_id: LEGACY_PROVIDER_ID.to_string(),
            model_id: model.to_string(),
        });
        config.chat = ChatPrefs {
            provider_id: Some(LEGACY_PROVIDER_ID.to_string()),
            model_id: Some(model.to_string()),
            thinking: default_thinking(),
        };
    }
    normalize(&mut config);
    if let Err(error) = save_ai_config_file_unlocked(data_dir, &config) {
        eprintln!("[ai-catalog] 播种 {AI_CONFIG_FILE_NAME} 失败: {error}");
    }
    config
}

fn backup_corrupt(path: &Path) {
    let backup = path.with_extension(format!("json.corrupt-{}", now_ts()));
    if let Err(error) = fs::rename(path, &backup) {
        eprintln!("[ai-catalog] 备份损坏配置失败: {error}");
    }
}

/// 内置目录(静态资源,解析失败回退空配置)。
pub fn builtin_config() -> AiConfigFile {
    serde_json::from_str::<AiConfigFile>(BUILTIN_CONFIG).unwrap_or_default()
}

/// 旧 settings.json 的原始键(迁移用)。
fn read_legacy_settings(data_dir: &Path) -> serde_json::Value {
    fs::read_to_string(data_dir.join("settings.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

// ── 归一化 ───────────────────────────────────────────────────────────

/// 迁移旧单配置的厂商 id。
pub const LEGACY_PROVIDER_ID: &str = "custom";

/// 去空白、剔除空厂商/空模型、去重,并清掉悬空的 default/chat 引用。
pub fn normalize(config: &mut AiConfigFile) {
    config.version = AI_CONFIG_VERSION;
    let mut providers = BTreeMap::new();
    for (id, mut provider) in std::mem::take(&mut config.providers) {
        let id = id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        provider.name = provider.name.trim().to_string();
        provider.base_url = provider.base_url.trim().trim_end_matches('/').to_string();
        provider.api_key = provider.api_key.trim().to_string();
        provider.api = provider.api.trim().to_string();
        if provider.api.is_empty() {
            provider.api = API_OPENAI_COMPLETIONS.to_string();
        }
        let mut models = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for mut model in provider.models {
            model.id = model.id.trim().to_string();
            if model.id.is_empty() || !seen.insert(model.id.clone()) {
                continue;
            }
            model.api = model
                .api
                .take()
                .map(|api| api.trim().to_string())
                .filter(|api| !api.is_empty());
            model.base_url = model
                .base_url
                .take()
                .map(|url| url.trim().trim_end_matches('/').to_string())
                .filter(|url| !url.is_empty());
            model.name = model.name.trim().to_string();
            if model.input.is_empty() {
                model.input = vec![InputKind::Text];
            }
            models.push(model);
        }
        provider.models = models;
        providers.insert(id, provider);
    }
    config.providers = providers;

    config.default_model = config
        .default_model
        .take()
        .filter(|reference| model_exists(config, &reference.provider_id, &reference.model_id));
    config.task_models = std::mem::take(&mut config.task_models)
        .into_iter()
        .map(|(purpose, reference)| {
            (
                purpose,
                reference.filter(|r| model_exists(config, &r.provider_id, &r.model_id)),
            )
        })
        .collect();
    let chat_model_valid = config
        .chat
        .provider_id
        .as_deref()
        .zip(config.chat.model_id.as_deref())
        .is_some_and(|(provider_id, model_id)| model_exists(config, provider_id, model_id));
    if !chat_model_valid {
        config.chat.provider_id = None;
        config.chat.model_id = None;
    }
    if !matches!(
        config.chat.thinking.as_str(),
        "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    ) {
        config.chat.thinking = default_thinking();
    }
}

fn model_exists(config: &AiConfigFile, provider_id: &str, model_id: &str) -> bool {
    config
        .providers
        .get(provider_id)
        .is_some_and(|provider| provider.models.iter().any(|model| model.id == model_id))
}

// ── 解析 ─────────────────────────────────────────────────────────────

/// 解析 defaultModel 指向的完整模型与厂商密钥。
pub fn resolve_default_model(config: &AiConfigFile) -> AppResult<(Model, String)> {
    let reference = config
        .default_model
        .as_ref()
        .ok_or_else(|| AppError::coded(ErrorCode::AiNotConfigured, ""))?;
    let model = resolve_model(config, &reference.provider_id, &reference.model_id)?;
    let api_key = config
        .providers
        .get(&reference.provider_id)
        .map(|provider| provider.api_key.trim().to_string())
        .unwrap_or_default();
    if api_key.is_empty() {
        return Err(AppError::coded(ErrorCode::AiNotConfigured, ""));
    }
    Ok((model, api_key))
}

/// 解析 chat 偏好指向的模型:chat 未设置/失效时回退 defaultModel;
/// 都无效时返回 None(等价于「AI 尚未配置」)。
pub fn resolve_chat_prefs(config: &AiConfigFile) -> Option<(ModelRef, ChatPrefs)> {
    let chat = config.chat.clone();
    let reference = match (&chat.provider_id, &chat.model_id) {
        (Some(provider_id), Some(model_id)) if model_exists(config, provider_id, model_id) => {
            ModelRef {
                provider_id: provider_id.clone(),
                model_id: model_id.clone(),
            }
        }
        _ => config.default_model.clone()?,
    };
    Some((reference, chat))
}

/// 厂商 + 模型定义 → 填全元数据的 `Model`(替代原 `Model::from_settings`)。
pub fn resolve_model(config: &AiConfigFile, provider_id: &str, model_id: &str) -> AppResult<Model> {
    let provider = config.providers.get(provider_id).ok_or_else(|| {
        AppError::coded(
            ErrorCode::AiNotConfigured,
            format!("provider not found: {provider_id}"),
        )
    })?;
    let definition = provider
        .models
        .iter()
        .find(|model| model.id == model_id)
        .ok_or_else(|| {
            AppError::coded(
                ErrorCode::AiNotConfigured,
                format!("model not found: {provider_id}/{model_id}"),
            )
        })?;
    let api = definition.api.as_deref().unwrap_or(&provider.api);
    if !is_supported_api(api) {
        return Err(AppError::coded(
            ErrorCode::AiRequestFailed,
            format!("暂不支持 AI API 类型「{api}」"),
        ));
    }
    let mut headers = provider.headers.clone().unwrap_or_default();
    if let Some(model_headers) = &definition.headers {
        headers.extend(model_headers.clone());
    }
    Ok(Model {
        id: definition.id.clone(),
        name: if definition.name.is_empty() {
            definition.id.clone()
        } else {
            definition.name.clone()
        },
        api: api.to_string(),
        provider: provider_id.to_string(),
        base_url: definition
            .base_url
            .clone()
            .unwrap_or_else(|| provider.base_url.clone()),
        reasoning: definition.reasoning,
        thinking_level_map: definition.thinking_level_map.as_ref().map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        }),
        input: if definition.input.is_empty() {
            vec![InputKind::Text]
        } else {
            definition.input.clone()
        },
        cost: definition.cost.clone().unwrap_or(ModelCost {
            rates: ModelCostRates {
                input: 0.0,
                output: 0.0,
                cache_read: 0.0,
                cache_write: 0.0,
            },
            tiers: None,
        }),
        context_window: definition.context_window,
        max_tokens: definition.max_tokens,
        sampling_params: definition.sampling_params.clone(),
        headers: (!headers.is_empty()).then_some(headers),
        compat: definition.compat.clone(),
    })
}

/// defaultModel 投影成单一 `AiConfig`(commit/report/wiki/测试连接继续用)。
pub fn legacy_ai_config(config: &AiConfigFile) -> crate::ai::sdk::AiConfig {
    project_ai_config(config, config.default_model.as_ref())
}

/// 厂商连接测试使用其默认模型;默认模型属于其他厂商时回退到该厂商首个模型。
pub fn legacy_ai_config_for_provider(
    config: &AiConfigFile,
    provider_id: &str,
) -> crate::ai::sdk::AiConfig {
    let reference = config
        .default_model
        .as_ref()
        .filter(|reference| reference.provider_id == provider_id)
        .cloned()
        .or_else(|| {
            config
                .providers
                .get(provider_id)?
                .models
                .first()
                .map(|model| ModelRef {
                    provider_id: provider_id.to_string(),
                    model_id: model.id.clone(),
                })
        });
    project_ai_config(config, reference.as_ref())
}

/// 场景模型未指定或引用失效时跟随默认模型。
pub fn legacy_ai_config_for(config: &AiConfigFile, purpose: &str) -> crate::ai::sdk::AiConfig {
    let reference = config
        .task_models
        .get(purpose)
        .and_then(Option::as_ref)
        .filter(|r| model_exists(config, &r.provider_id, &r.model_id))
        .or(config.default_model.as_ref());
    project_ai_config(config, reference)
}

fn project_ai_config(
    config: &AiConfigFile,
    reference: Option<&ModelRef>,
) -> crate::ai::sdk::AiConfig {
    let empty = crate::ai::sdk::AiConfig::default();
    let Some(reference) = reference else {
        return empty;
    };
    let Some(provider) = config.providers.get(&reference.provider_id) else {
        return empty;
    };
    let resolved_model = resolve_model(config, &reference.provider_id, &reference.model_id).ok();
    crate::ai::sdk::AiConfig {
        ai_base_url: provider.base_url.clone(),
        ai_api_key: provider.api_key.clone(),
        ai_model: reference.model_id.clone(),
        api: resolved_model
            .as_ref()
            .map(|model| model.api.clone())
            .unwrap_or_else(|| provider.api.clone()),
        resolved_model,
    }
}

/// chat 偏好的 thinking 字符串 → `ModelThinkingLevel`(未知值按 off)。
pub fn parse_thinking_level(thinking: &str) -> ModelThinkingLevel {
    match thinking {
        "minimal" => ModelThinkingLevel::Minimal,
        "low" => ModelThinkingLevel::Low,
        "medium" => ModelThinkingLevel::Medium,
        "high" => ModelThinkingLevel::High,
        "xhigh" => ModelThinkingLevel::Xhigh,
        "max" => ModelThinkingLevel::Max,
        _ => ModelThinkingLevel::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("repomeow-catalog-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builtin_catalog_resolves_full_metadata() {
        let config = builtin_config();
        let model = resolve_model(&config, "deepseek", "deepseek-v4-pro").unwrap();
        assert_eq!(model.provider, "deepseek");
        assert_eq!(model.base_url, "https://api.deepseek.com/v1");
        assert!(model.reasoning);
        assert_eq!(model.context_window, 1_000_000);
        assert_eq!(model.max_tokens, 384_000);
        assert!(model.cost.rates.input > 0.0);
        assert_eq!(model.input, vec![InputKind::Text]);

        let fallback = builtin_config();
        let unnamed = resolve_model(&fallback, "ollama", "missing-model");
        assert!(unnamed.is_err());
    }

    #[test]
    fn default_model_resolves_full_model_and_api_key() {
        let mut config = builtin_config();
        config.default_model = Some(ModelRef {
            provider_id: "deepseek".to_string(),
            model_id: "deepseek-v4-pro".to_string(),
        });
        let reference = config.default_model.as_ref().unwrap();
        let expected_base_url = config.providers[&reference.provider_id].base_url.clone();
        config
            .providers
            .get_mut(&reference.provider_id)
            .unwrap()
            .api_key = " sk-test ".to_string();
        let (model, api_key) = resolve_default_model(&config).unwrap();
        assert_eq!(model.id, reference.model_id);
        assert_eq!(model.base_url, expected_base_url);
        assert_eq!(api_key, "sk-test");
        // 未配置 defaultModel 时明确报 AiNotConfigured
        let mut unset = builtin_config();
        unset.default_model = None;
        assert!(resolve_default_model(&unset).is_err());
    }

    #[test]
    fn task_models_follow_override_and_recover_from_deleted_models() {
        let mut config = builtin_config();
        let reference = ModelRef {
            provider_id: "deepseek".into(),
            model_id: "deepseek-v4-pro".into(),
        };
        config.default_model = Some(reference.clone());
        for purpose in ["commit", "report", "translation"] {
            assert_eq!(
                legacy_ai_config_for(&config, purpose).ai_model,
                reference.model_id
            );
            config
                .task_models
                .insert(purpose.into(), Some(reference.clone()));
        }
        config.default_model = None;
        for purpose in ["commit", "report", "translation"] {
            assert_eq!(
                legacy_ai_config_for(&config, purpose).ai_model,
                reference.model_id
            );
        }
        config.default_model = Some(reference.clone());
        config.task_models.insert(
            "report".into(),
            Some(ModelRef {
                provider_id: "deleted".into(),
                model_id: "deleted".into(),
            }),
        );
        assert_eq!(
            legacy_ai_config_for(&config, "report").ai_model,
            reference.model_id
        );
        normalize(&mut config);
        assert_eq!(config.task_models.get("report"), Some(&None));
        let roundtrip: AiConfigFile =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(roundtrip.task_models, config.task_models);
        let old: AiConfigFile = serde_json::from_str("{}").unwrap();
        assert!(old.task_models.is_empty());
    }

    #[test]
    fn provider_test_prefers_its_default_model_then_falls_back_to_first() {
        let mut config = builtin_config();
        config.default_model = Some(ModelRef {
            provider_id: "deepseek".into(),
            model_id: "deepseek-v4-pro".into(),
        });
        let preferred = legacy_ai_config_for_provider(&config, "deepseek");
        assert_eq!(preferred.ai_model, "deepseek-v4-pro");
        let fallback = legacy_ai_config_for_provider(&config, "openai");
        assert_eq!(fallback.ai_model, "gpt-5.3-chat-latest");
        assert_eq!(fallback.ai_base_url, "https://api.openai.com/v1");
        assert!(legacy_ai_config_for_provider(&config, "missing")
            .ai_model
            .is_empty());
        config.providers.get_mut("openai").unwrap().models.clear();
        assert!(legacy_ai_config_for_provider(&config, "openai")
            .ai_model
            .is_empty());
    }

    #[test]
    fn normalize_drops_dangling_refs_and_keeps_defaults() {
        let mut config = builtin_config();
        config.default_model = Some(ModelRef {
            provider_id: "deepseek".to_string(),
            model_id: "no-such-model".to_string(),
        });
        config.chat.provider_id = Some("ghost".to_string());
        config.chat.model_id = Some("ghost-model".to_string());
        config.chat.thinking = "ultra".to_string();
        normalize(&mut config);
        assert!(config.default_model.is_none());
        assert!(config.chat.provider_id.is_none());
        assert!(config.chat.model_id.is_none());
        assert_eq!(config.chat.thinking, "medium");
        assert_eq!(config.providers["openai"].api, "openai-responses");
        assert_eq!(config.providers["deepseek"].api, API_OPENAI_COMPLETIONS);
    }

    #[test]
    fn model_api_overrides_provider_and_unknown_values_survive_normalize() {
        let mut config: AiConfigFile = serde_json::from_str(
            r#"{
              "providers": {
                "mixed": {
                  "baseUrl": "https://example.com",
                  "apiKey": "key",
                  "api": "openai-responses",
                  "models": [
                    {"id":"chat","api":"openai-completions"},
                    {"id":"future","api":"future-wire"}
                  ]
                }
              }
            }"#,
        )
        .unwrap();
        normalize(&mut config);
        assert_eq!(
            resolve_model(&config, "mixed", "chat").unwrap().api,
            API_OPENAI_COMPLETIONS
        );
        assert_eq!(
            config.providers["mixed"].models[1].api.as_deref(),
            Some("future-wire")
        );
        assert!(resolve_model(&config, "mixed", "future").is_err());
    }

    #[test]
    fn fresh_install_starts_with_empty_config() {
        let dir = temp_dir("fresh-install");
        let config = load_ai_config_file_at(&dir);
        assert_eq!(config.version, AI_CONFIG_VERSION);
        assert!(config.providers.is_empty());
        assert!(config.default_model.is_none());
        assert!(config.chat.provider_id.is_none());
        assert!(config.chat.model_id.is_none());
        assert!(config.task_models.is_empty());
        assert!(dir.join(AI_CONFIG_FILE_NAME).exists());
        assert_eq!(load_ai_config_file_at(&dir), config);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_providers_are_preserved() {
        let dir = temp_dir("existing-providers");
        let mut config = builtin_config();
        normalize(&mut config);
        save_ai_config_file_at(&dir, &config).unwrap();
        assert_eq!(load_ai_config_file_at(&dir), config);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_requires_explicit_provider_and_model_url_versions() {
        let dir = temp_dir("url-version-required");
        let mut config = builtin_config();
        config.default_model = None;
        config.providers.get_mut("anthropic").unwrap().base_url =
            "https://api.anthropic.com".into();
        assert!(save_ai_config_file_at(&dir, &config)
            .unwrap_err()
            .is_code(ErrorCode::AiBaseUrlVersionRequired));
        config.providers.get_mut("anthropic").unwrap().base_url =
            "https://api.anthropic.com/v1".into();
        config.providers.get_mut("anthropic").unwrap().models[0].base_url =
            Some("https://proxy.example.com".into());
        assert!(save_ai_config_file_at(&dir, &config)
            .unwrap_err()
            .is_code(ErrorCode::AiBaseUrlVersionRequired));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn seed_migrates_legacy_settings_keys() {
        let dir = temp_dir("migrate");
        fs::write(
            dir.join("settings.json"),
            r#"{"aiBaseUrl":"https://api.example.com/v1/","aiApiKey":"sk-test","aiModel":"my-model"}"#,
        )
        .unwrap();
        let config = load_ai_config_file_at(&dir);
        assert_eq!(config.providers.len(), 1);
        assert!(config.providers.contains_key(LEGACY_PROVIDER_ID));
        let reference = config.default_model.as_ref().unwrap();
        assert_eq!(reference.provider_id, LEGACY_PROVIDER_ID);
        assert_eq!(reference.model_id, "my-model");
        assert_eq!(config.chat.model_id.as_deref(), Some("my-model"));
        let projected = legacy_ai_config(&config);
        assert_eq!(projected.ai_base_url, "https://api.example.com/v1");
        assert_eq!(projected.ai_model, "my-model");
        // 落盘后幂等:再次读取不重复播种也不丢数据。
        let again = load_ai_config_file_at(&dir);
        assert_eq!(again, config);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_reseeded() {
        let dir = temp_dir("corrupt");
        let path = dir.join(AI_CONFIG_FILE_NAME);
        fs::write(&path, "{ not json").unwrap();
        let config = load_ai_config_file_at(&dir);
        assert!(config.providers.is_empty());
        assert!(config.default_model.is_none());
        assert!(path.exists(), "重新播种应生成新配置");
        let backups = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .filter(|name| name.contains(".corrupt-"))
            .count();
        assert_eq!(backups, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_thinking_level_covers_all_levels() {
        assert_eq!(parse_thinking_level("off"), ModelThinkingLevel::Off);
        assert_eq!(parse_thinking_level("high"), ModelThinkingLevel::High);
        assert_eq!(parse_thinking_level("xhigh"), ModelThinkingLevel::Xhigh);
        assert_eq!(parse_thinking_level("bogus"), ModelThinkingLevel::Off);
    }

    #[test]
    fn chat_prefs_ignore_legacy_permissions() {
        for permission in ["readOnly", "ask", "all", "unknown"] {
            let prefs: ChatPrefs = serde_json::from_value(serde_json::json!({
                "permission": permission,
                "thinking": "high",
                "providerId": "provider",
                "modelId": "model"
            }))
            .unwrap();
            assert_eq!(prefs.thinking, "high");
            assert_eq!(prefs.provider_id.as_deref(), Some("provider"));
            assert_eq!(prefs.model_id.as_deref(), Some("model"));
            assert!(serde_json::to_value(&prefs)
                .unwrap()
                .get("permission")
                .is_none());
        }
        assert_eq!(
            serde_json::from_str::<ChatPrefs>("{}").unwrap(),
            ChatPrefs::default()
        );
    }

    #[test]
    fn config_hash_is_canonical_and_cas_conflict_preserves_file() {
        let dir = temp_dir("cas-conflict");
        let mut base = builtin_config();
        base.default_model = None;
        save_ai_config_file_at(&dir, &base).unwrap();
        let (_, hash1) = load_ai_config_file_with_hash_at(&dir).unwrap();
        assert!(hash1.starts_with("sha256:") && hash1.len() == 7 + 64);

        // headers HashMap 插入顺序不同 -> 规范化 hash 一致
        let mut reordered = base.clone();
        let mut h1 = HashMap::new();
        h1.insert("X-B".to_string(), "2".to_string());
        h1.insert("X-A".to_string(), "1".to_string());
        reordered.providers.get_mut("deepseek").unwrap().headers = Some(h1);
        let mut reordered_2 = reordered.clone();
        let mut h2 = HashMap::new();
        h2.insert("X-A".to_string(), "1".to_string());
        h2.insert("X-B".to_string(), "2".to_string());
        reordered_2.providers.get_mut("deepseek").unwrap().headers = Some(h2);
        assert_eq!(ai_config_hash(&reordered), ai_config_hash(&reordered_2));

        // 外部先写入一个 provider,再用旧 hash 保存应返回 AiConfigConflict 且不覆盖
        let (mut latest, _) = load_ai_config_file_with_hash_at(&dir).unwrap();
        latest.providers.insert(
            "external-p".into(),
            AiProvider {
                name: "ext".into(),
                base_url: "https://example.com/v1".into(),
                api_key: "k".into(),
                api: API_OPENAI_COMPLETIONS.into(),
                headers: None,
                models: vec![],
            },
        );
        save_ai_config_file_at(&dir, &latest).unwrap();
        let before = fs::read(dir.join(AI_CONFIG_FILE_NAME)).unwrap();

        let err = save_ai_config_file_checked_at(&dir, &base, Some(&hash1)).unwrap_err();
        assert!(err.is_code(ErrorCode::AiConfigConflict), "{err}");
        assert_eq!(fs::read(dir.join(AI_CONFIG_FILE_NAME)).unwrap(), before);

        // 传最新 hash(不带 sha256: 前缀也可比较)保存成功
        let (_, hash2) = load_ai_config_file_with_hash_at(&dir).unwrap();
        let bare = hash2.strip_prefix("sha256:").unwrap().to_string();
        save_ai_config_file_checked_at(&dir, &base, Some(&bare)).unwrap();
        assert!(fs::read_to_string(dir.join(AI_CONFIG_FILE_NAME))
            .unwrap()
            .contains("\"deepseek\""));
        assert!(!load_ai_config_file_at(&dir)
            .providers
            .contains_key("external-p"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_ai_config_locked_merges_single_provider_only() {
        let dir = temp_dir("locked-merge");
        let mut initial = builtin_config();
        initial.default_model = None;
        save_ai_config_file_at(&dir, &initial).unwrap();

        let mut extra = AiProvider {
            name: "Extra".into(),
            base_url: "https://extra.example.com/v1".into(),
            api_key: "k1".into(),
            api: API_OPENAI_COMPLETIONS.into(),
            headers: None,
            models: vec![],
        };
        update_ai_config_locked(&dir, |config| {
            config.providers.insert("extra".into(), extra.clone());
            Ok(())
        })
        .unwrap();
        assert!(load_ai_config_file_at(&dir)
            .providers
            .contains_key("deepseek"));
        assert!(load_ai_config_file_at(&dir).providers.contains_key("extra"));

        // 模拟并发另一个写者插入其它 provider 后再改 extra,不丢其它 provider
        extra.api_key = "k2".into();
        update_ai_config_locked(&dir, |config| {
            config.providers.insert("extra".into(), extra.clone());
            config.providers.remove("deepseek");
            Ok(())
        })
        .unwrap();
        let after = load_ai_config_file_at(&dir);
        assert_eq!(after.providers["extra"].api_key, "k2");
        assert!(!after.providers.contains_key("deepseek"));
        assert!(after.providers.contains_key("openai"));
        let _ = fs::remove_dir_all(&dir);
    }
}
