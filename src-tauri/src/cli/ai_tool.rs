//! CLI `ai` / `prompt` 分组:AI 接入配置、模型探测、连接测试、用量统计与提示词管理。

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{json, Value};

use crate::ai::{catalog, cc_switch, sdk};
use crate::commands::{prompt, usage};

use super::util::{data_root_or_default, home_dir, open_db, ToolFailure};

fn clean_ai_app_failure(prefix: &str, error: crate::error::AppError) -> ToolFailure {
    let message = match &error {
        crate::error::AppError::Coded { message, .. } if !message.trim().is_empty() => {
            message.clone()
        }
        _ => error.to_string(),
    };
    ToolFailure::new(error.code().to_string(), message.clone())
        .with_detail(format!("{prefix}: {message}"))
}

/// 读取 AI 接入配置(含 apiKey;文件缺失/损坏时自动播种,与应用行为一致)。
/// 顶层额外带 `configHash`(规范化配置 SHA-256),可回传给 `config-save --expected-hash`。
pub(super) fn ai_config_get_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let (config, hash) = catalog::load_ai_config_file_with_hash_at(&data_root)
        .map_err(|error| clean_ai_app_failure("读取 AI 配置失败", error))?;
    let mut value = serde_json::to_value(&config).map_err(|error| {
        ToolFailure::new("ai_config_invalid", "配置序列化失败").with_detail(error.to_string())
    })?;
    if let Value::Object(map) = &mut value {
        map.insert("configHash".to_string(), json!(hash));
    }
    Ok(value)
}

/// 从 JSON 文件全量覆盖 AI 接入配置(结构同 config-get 输出;原子写 + 引用归一化)。
/// `expected_hash` 传入时在同一 `ai-config.lock` 排他临界区内做 CAS 检查,冲突返回
/// `ai_config_conflict`(CLI 退出码 1),绝不覆盖外部新写入的配置。
pub(super) fn ai_config_save_impl(
    file: &str,
    expected_hash: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let raw = std::fs::read_to_string(file).map_err(|error| {
        ToolFailure::new("ai_config_file_read_failed", "读取配置 JSON 文件失败")
            .with_detail(format!("{file}: {error}"))
    })?;
    let config: catalog::AiConfigFile = serde_json::from_str(&raw).map_err(|error| {
        ToolFailure::new("ai_config_invalid", "配置 JSON 格式无效").with_detail(error.to_string())
    })?;
    let data_root = data_root_or_default(data_root)?;
    let hash = catalog::save_ai_config_file_checked_at(&data_root, &config, expected_hash)
        .map_err(|error| {
            if error.code() == "ai_config_conflict" {
                ToolFailure::new(
                    "ai_config_conflict",
                    "AI 配置已被其他进程（如 GUI 或其他 CLI）修改，请重新 config-get 合并后再保存",
                )
            } else {
                clean_ai_app_failure("保存 AI 配置失败", error)
            }
        })?;
    Ok(json!({ "saved": true, "configHash": hash }))
}

/// 解析单厂商 JSON(支持顶层 `id` 字段,CLI `--id` 优先),返回 `(id, AiProvider)`。
pub(super) fn parse_provider_payload(
    raw: &str,
    explicit_id: Option<&str>,
) -> Result<(String, catalog::AiProvider), ToolFailure> {
    let mut value: Value = serde_json::from_str(raw).map_err(|error| {
        ToolFailure::new("invalid_arguments", "厂商 JSON 不是合法 JSON")
            .with_detail(error.to_string())
    })?;
    let Value::Object(ref mut map) = value else {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "厂商 JSON 必须是对象",
        ));
    };
    let inline_id = map
        .remove("id")
        .and_then(|v| v.as_str().map(str::trim).map(str::to_string))
        .filter(|v| !v.is_empty());
    let id = explicit_id
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or(inline_id)
        .ok_or_else(|| {
            ToolFailure::new(
                "invalid_arguments",
                "缺少厂商 ID：请传 --id 或在 JSON 中提供非空 id 字段",
            )
        })?;
    if id.chars().any(char::is_whitespace) {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("厂商 ID 不能包含空白字符: {id}"),
        ));
    }
    let provider: catalog::AiProvider = serde_json::from_value(value).map_err(|error| {
        ToolFailure::new("invalid_arguments", "厂商 JSON 字段不符合 AiProvider 结构")
            .with_detail(error.to_string())
    })?;
    if provider.base_url.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("厂商 {id} 的 baseUrl 不能为空"),
        ));
    }
    Ok((id, provider))
}

/// 单厂商原子 upsert:短锁内读最新配置 → 替换/插入该 id → 原子写回,其余 provider 原样保留。
pub(super) fn ai_provider_set_impl(
    raw: &str,
    explicit_id: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let (id, provider) = parse_provider_payload(raw, explicit_id)?;
    let data_root = data_root_or_default(data_root)?;
    let ((), hash) = catalog::update_ai_config_locked(&data_root, |config| {
        config.providers.insert(id.clone(), provider);
        Ok(())
    })
    .map_err(|error| clean_ai_app_failure("保存厂商失败", error))?;
    Ok(json!({ "saved": true, "id": id, "configHash": hash }))
}

/// 单厂商原子删除;引用该厂商的 defaultModel/chat/taskModels 按 GUI normalize 规则清理,
/// 不留悬空默认模型引用。
pub(super) fn ai_provider_delete_impl(
    provider_id: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let id = provider_id.trim();
    if id.is_empty() {
        return Err(ToolFailure::new("invalid_arguments", "--id 不能为空"));
    }
    let id_owned = id.to_string();
    let data_root = data_root_or_default(data_root)?;
    let ((), hash) = catalog::update_ai_config_locked(&data_root, |config| {
        if config.providers.remove(&id_owned).is_some() {
            Ok(())
        } else {
            Err(crate::error::AppError::coded(
                crate::error::ErrorCode::AiProviderNotFound,
                id_owned.clone(),
            ))
        }
    })
    .map_err(|error| {
        if error.code() == "ai_provider_not_found" {
            ToolFailure::new(
                "ai_provider_not_found",
                format!("未找到指定的 AI 厂商: {id}"),
            )
        } else {
            clean_ai_app_failure("删除厂商失败", error)
        }
    })?;
    Ok(json!({ "deleted": true, "id": id, "configHash": hash }))
}

/// 内置厂商目录(含预置模型清单,apiKey 恒为空)。
pub(super) fn ai_builtin_providers_impl() -> Result<Value, ToolFailure> {
    Ok(json!({ "providers": catalog::builtin_config().providers }))
}

/// 列出可用模型:不传 `--provider` 时沿用默认模型所属厂商;传入时只读该 provider 的配置
/// 调 `sdk::list_models`,不修改 `ai-config.json`。
pub(super) async fn ai_models_impl(
    provider_id: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let config = match provider_id.map(str::trim).filter(|v| !v.is_empty()) {
        None => sdk::load_config_at(&data_root, "default"),
        Some(pid) => {
            let file = catalog::load_ai_config_file_at(&data_root);
            if !file.providers.contains_key(pid) {
                return Err(ToolFailure::new(
                    "ai_provider_not_found",
                    format!("未找到指定的 AI 厂商: {pid}"),
                ));
            }
            catalog::legacy_ai_config_for_provider(&file, pid).normalized()
        }
    };
    let models = sdk::list_models(&config)
        .await
        .map_err(|error| ToolFailure::from_app("获取模型列表失败", error))?;
    Ok(json!({ "models": models }))
}

/// 测试模型连通性:默认测默认模型;`--provider` 测指定厂商(默认取其默认/首个模型),
/// `--model` 必须搭配 `--provider` 使用,直接测该厂商下指定模型 id。不写配置文件。
pub(super) async fn ai_test_impl(
    provider_id: Option<&str>,
    model_id: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let provider_id = provider_id.map(str::trim).filter(|v| !v.is_empty());
    let model_id = model_id.map(str::trim).filter(|v| !v.is_empty());
    if model_id.is_some() && provider_id.is_none() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--model 必须与 --provider 一起使用（请先用 --provider 指定厂商）",
        ));
    }
    let data_root = data_root_or_default(data_root)?;
    let (config, provider_label) = match provider_id {
        None => (sdk::load_config_at(&data_root, "default"), None),
        Some(pid) => {
            let file = catalog::load_ai_config_file_at(&data_root);
            if !file.providers.contains_key(pid) {
                return Err(ToolFailure::new(
                    "ai_provider_not_found",
                    format!("未找到指定的 AI 厂商: {pid}"),
                ));
            }
            let mut projected = catalog::legacy_ai_config_for_provider(&file, pid).normalized();
            if let Some(mid) = model_id {
                projected.ai_model = mid.to_string();
                projected.resolved_model = catalog::resolve_model(&file, pid, mid).ok();
            }
            (projected, Some(pid.to_string()))
        }
    };
    sdk::chat(
        &config,
        None,
        "Reply with the single word: ok",
        false,
        Some(8),
        None,
    )
    .await
    .map_err(|error| ToolFailure::from_app("AI 连接测试失败", error))?;
    Ok(json!({ "ok": true, "model": config.ai_model, "provider": provider_label }))
}

/// 从 CC Switch 导入供应商:默认读取 `~/.cc-switch`,`--path` 指定目录/config.json/cc-switch.db。
/// 默认跳过同名已有 id,`--overwrite` 时更新同名项;全程逐 id 在 `ai-config.lock` 内原子合并,
/// 不影响非 CC Switch 来源的其它 provider。`--dry-run` 只预览分类不写入。
pub(super) fn ai_import_cc_switch_impl(
    path: Option<&str>,
    dry_run: bool,
    overwrite: bool,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let scan = match path.map(str::trim).filter(|v| !v.is_empty()) {
        Some(target) => cc_switch::scan_cc_switch_path(Path::new(target)),
        None => {
            let home = home_dir().ok_or_else(|| {
                ToolFailure::new(
                    "home_directory_unavailable",
                    "无法确定当前用户主目录以定位 ~/.cc-switch",
                )
            })?;
            cc_switch::scan_cc_switch_path(&home.join(".cc-switch"))
        }
    }
    .map_err(|error| clean_ai_app_failure("扫描 CC Switch 配置失败", error))?;

    let mut candidates: Vec<(String, catalog::AiProvider)> = Vec::new();
    let mut seen = BTreeSet::new();
    for item in &scan.providers {
        let id = item.id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        candidates.push((
            id.to_string(),
            catalog::AiProvider {
                name: item.name.trim().to_string(),
                base_url: item.base_url.trim().to_string(),
                api_key: item.api_key.trim().to_string(),
                api: item.api.clone(),
                headers: None,
                models: item.models.clone(),
            },
        ));
    }

    let classify = |existing: &catalog::AiConfigFile| {
        let (mut imported, mut skipped, mut overwritten, mut invalid) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (id, provider) in &candidates {
            if !catalog::has_base_url_version(&provider.base_url) {
                invalid.push(id.clone());
            } else if existing.providers.contains_key(id) {
                if overwrite {
                    overwritten.push(id.clone());
                } else {
                    skipped.push(id.clone());
                }
            } else {
                imported.push(id.clone());
            }
        }
        json!({
            "found": scan.found,
            "dryRun": dry_run,
            "imported": imported,
            "skipped": skipped,
            "overwritten": overwritten,
            "invalid": invalid,
        })
    };

    let data_root = data_root_or_default(data_root)?;
    if dry_run || !scan.found || candidates.is_empty() {
        let config = catalog::load_ai_config_file_at(&data_root);
        return Ok(classify(&config));
    }

    let (summary, hash) = catalog::update_ai_config_locked(&data_root, |config| {
        let summary = classify(config);
        for (id, provider) in &candidates {
            if !catalog::has_base_url_version(&provider.base_url) {
                continue;
            }
            let exists = config.providers.contains_key(id);
            if !exists || overwrite {
                config.providers.insert(id.clone(), provider.clone());
            }
        }
        Ok(summary)
    })
    .map_err(|error| clean_ai_app_failure("导入 CC Switch 配置失败", error))?;
    let mut result = summary;
    if let Value::Object(ref mut map) = result {
        map.insert("configHash".to_string(), json!(hash));
    }
    Ok(result)
}

pub(super) fn ai_usage_summary_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let summary = usage::usage_summary(&conn)
        .map_err(|error| ToolFailure::from_app("查询 AI 用量汇总失败", error))?;
    Ok(json!(summary))
}

pub(super) fn ai_usage_log_impl(
    offset: i64,
    limit: i64,
    task_type: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let entries = usage::list_usage_rows(&conn, offset, limit, task_type)
        .map_err(|error| ToolFailure::from_app("查询 AI 用量日志失败", error))?;
    Ok(json!({ "entries": entries }))
}

pub(super) fn ai_usage_clear_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let deleted = usage::clear_usage_rows(&conn)
        .map_err(|error| ToolFailure::from_app("清空 AI 用量日志失败", error))?;
    Ok(json!({ "deleted": deleted }))
}

// ── AI 提示词 ─────────────────────────────────────────────────────────

/// 读取用户自定义提示词;空字符串表示该项使用内置默认模板。
pub(super) fn prompts_get_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let dir = prompt::prompts_dir_in(&data_root);
    let _guard = prompt::lock_prompts(&dir)
        .map_err(|error| ToolFailure::new("prompt_lock_failed", error.to_string()))?;
    Ok(json!(prompt::read_prompts_in(&dir)))
}

/// 读取内置默认提示词模板(只读预览)。
pub(super) fn prompts_default_impl() -> Result<Value, ToolFailure> {
    Ok(json!(prompt::AiPrompts {
        commit: crate::ai::prompts::DEFAULT_COMMIT_PROMPT.trim().to_string(),
        report: crate::ai::prompts::DEFAULT_REPORT_PROMPT.trim().to_string(),
        report_weekly: crate::ai::prompts::DEFAULT_WEEKLY_REPORT_PROMPT
            .trim()
            .to_string(),
    }))
}

/// 按文件内容设置提示词;未提供的项保持现状,传 --clear 的项恢复默认。
pub(super) fn prompts_set_impl(
    commit_file: Option<&str>,
    report_file: Option<&str>,
    report_weekly_file: Option<&str>,
    clear: bool,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let dir = prompt::prompts_dir_in(&data_root);
    let _guard = prompt::lock_prompts(&dir)
        .map_err(|error| ToolFailure::new("prompt_lock_failed", error.to_string()))?;
    let mut prompts = prompt::read_prompts_in(&dir);
    let read_file = |file: &str| -> Result<String, ToolFailure> {
        std::fs::read_to_string(file).map_err(|error| {
            ToolFailure::new("prompt_file_read_failed", "读取提示词文件失败")
                .with_detail(format!("{file}: {error}"))
        })
    };
    if let Some(file) = commit_file {
        prompts.commit = read_file(file)?;
    }
    if let Some(file) = report_file {
        prompts.report = read_file(file)?;
    }
    if let Some(file) = report_weekly_file {
        prompts.report_weekly = read_file(file)?;
    }
    if clear {
        // 仅清空本次未显式指定的项
        if commit_file.is_none() {
            prompts.commit = String::new();
        }
        if report_file.is_none() {
            prompts.report = String::new();
        }
        if report_weekly_file.is_none() {
            prompts.report_weekly = String::new();
        }
    }
    prompt::write_prompts_in(&dir, &prompts)
        .map_err(|error| ToolFailure::from_app("保存提示词失败", error))?;
    Ok(json!(prompts))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-ai-tool-{tag}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn provider_set_and_delete_preserve_other_providers_and_clean_refs() {
        let root = temp_root("provider-crud");
        ai_provider_set_impl(
            r#"{"id":"keep","baseUrl":"https://keep.example.com/v1","apiKey":"k","models":[{"id":"m1"}]}"#,
            None,
            Some(&root),
        )
        .unwrap();
        // --id 优先于 JSON 内 id
        let res = ai_provider_set_impl(
            r#"{"id":"ignored","baseUrl":"https://target.example.com/v1","apiKey":"t","models":[{"id":"mt"}]}"#,
            Some("target"),
            Some(&root),
        )
        .unwrap();
        assert_eq!(res["id"], "target");

        // 把 defaultModel 指到 target 后删除 target:defaultModel 不悬空,keep 原样保留
        let (mut cfg, _) = catalog::load_ai_config_file_with_hash_at(&root).unwrap();
        cfg.default_model = Some(catalog::ModelRef {
            provider_id: "target".into(),
            model_id: "mt".into(),
        });
        catalog::save_ai_config_file_at(&root, &cfg).unwrap();
        ai_provider_delete_impl("target", Some(&root)).unwrap();
        let after = catalog::load_ai_config_file_at(&root);
        assert!(!after.providers.contains_key("target"));
        assert!(after.default_model.is_none());
        assert_eq!(
            after.providers["keep"].base_url,
            "https://keep.example.com/v1"
        );

        let missing = ai_provider_delete_impl("target", Some(&root)).unwrap_err();
        assert_eq!(missing.code, "ai_provider_not_found");
        assert!(missing.message.contains("target"));

        // baseUrl 缺版本段 -> 拒绝且不写入损坏 provider
        let bad = ai_provider_set_impl(
            r#"{"id":"bad","baseUrl":"https://no-version.example.com","apiKey":"k"}"#,
            None,
            Some(&root),
        )
        .unwrap_err();
        assert_eq!(bad.code, "ai_base_url_version_required");
        assert!(!catalog::load_ai_config_file_at(&root)
            .providers
            .contains_key("bad"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cc_switch_import_dry_run_skip_and_overwrite() {
        let root = temp_root("cc-switch");
        let cc_dir = root.join("cc-switch-src");
        std::fs::create_dir_all(&cc_dir).unwrap();
        let legacy = serde_json::json!({
            "apps": {
                "hermes": {
                    "current": "ccNew",
                    "providers": {
                        "ccNew": { "name": "CC New", "settingsConfig": { "base_url": "http://127.0.0.1:1111/v1", "api_key": "cc-key-1" } },
                        "sharedId": { "name": "CC Shared", "settingsConfig": { "base_url": "http://127.0.0.1:2222/v1", "api_key": "cc-key-2" } }
                    }
                }
            }
        });
        std::fs::write(cc_dir.join("config.json"), legacy.to_string()).unwrap();

        ai_provider_set_impl(
            r#"{"id":"sharedId","baseUrl":"https://original.example.com/v1","apiKey":"orig-key","models":[]}"#,
            None,
            Some(&root),
        )
        .unwrap();
        ai_provider_set_impl(
            r#"{"id":"customKeep","baseUrl":"https://keep.example.com/v1","apiKey":"keep-key","models":[]}"#,
            None,
            Some(&root),
        )
        .unwrap();

        let cc_path = cc_dir.join("config.json");
        let before_bytes = std::fs::read(root.join(catalog::AI_CONFIG_FILE_NAME)).unwrap();
        // --dry-run 同时支持传目录或直接传 config.json 文件
        let dry =
            ai_import_cc_switch_impl(Some(cc_path.to_str().unwrap()), true, false, Some(&root))
                .unwrap();
        assert_eq!(dry["dryRun"], true);
        assert_eq!(dry["imported"], json!(["ccNew"]));
        assert_eq!(dry["skipped"], json!(["sharedId"]));
        assert_eq!(dry["overwritten"], json!([]));
        assert_eq!(
            std::fs::read(root.join(catalog::AI_CONFIG_FILE_NAME)).unwrap(),
            before_bytes,
            "dry-run 不得修改配置文件字节"
        );

        let applied =
            ai_import_cc_switch_impl(Some(cc_dir.to_str().unwrap()), false, false, Some(&root))
                .unwrap();
        assert_eq!(applied["imported"], json!(["ccNew"]));
        assert_eq!(applied["skipped"], json!(["sharedId"]));
        let after = catalog::load_ai_config_file_at(&root);
        assert_eq!(after.providers["sharedId"].api_key, "orig-key");
        assert_eq!(after.providers["customKeep"].api_key, "keep-key");
        assert_eq!(after.providers["ccNew"].api_key, "cc-key-1");

        let over =
            ai_import_cc_switch_impl(Some(cc_dir.to_str().unwrap()), false, true, Some(&root))
                .unwrap();
        assert_eq!(over["overwritten"], json!(["ccNew", "sharedId"]));
        assert_eq!(over["imported"], json!([]));
        let after_over = catalog::load_ai_config_file_at(&root);
        assert_eq!(after_over.providers["sharedId"].api_key, "cc-key-2");
        assert_eq!(after_over.providers["customKeep"].api_key, "keep-key");
        let _ = std::fs::remove_dir_all(&root);
    }
}
