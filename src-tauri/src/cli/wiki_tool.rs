use std::path::Path;

use serde_json::{json, Value};

use crate::commands::ai::{
    cli_generate_wiki, cli_update_wiki, regenerate_wiki_page_core, GenerateWikiRequest,
    RegenerateWikiPageRequest, UpdateWikiRequest,
};
use crate::commands::wiki::{
    load_config_in, load_wiki_at, remove_wiki_dir, wiki_dir_at, wiki_dir_in, WikiGenerationConfig,
};

use super::types::{
    GetWikiDirectoryInput, ProjectDirectoryInput, ReadWikiPageInput, WikiDirectoryOutput,
    WikiPagesOutput,
};
use super::util::{
    data_root_or_default, open_db, repomeow_data_root, ToolFailure, WIKI_DIR_NAME, WIKI_META_FILE,
};
use crate::path_util::clean_str;
use std::fs;

/// wiki read 默认单次返回字节上限(24 KiB,对齐原 chat 工具截断口径)。
pub(super) const WIKI_PAGE_MAX_BYTES: usize = 24 * 1024;
/// wiki read `--max-bytes` 允许的最大上限(256 KiB)。
pub(super) const WIKI_PAGE_MAX_BYTES_LIMIT: usize = 256 * 1024;

const VALID_THINKING_LEVELS: [&str; 7] =
    ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

pub(super) fn get_wiki_directory_impl(
    input: GetWikiDirectoryInput,
    data_root: Option<&Path>,
) -> Result<WikiDirectoryOutput, ToolFailure> {
    let project_directory = clean_str(&input.project_directory);
    if project_directory.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_project_directory",
            "项目目录不能为空",
        ));
    }

    let data_root = match data_root {
        Some(root) => root.to_path_buf(),
        None => repomeow_data_root()?,
    };
    let wiki_directory = wiki_dir_in(&data_root.join(WIKI_DIR_NAME), &project_directory);
    let meta_path = wiki_directory.join(WIKI_META_FILE);
    let raw = fs::read_to_string(&meta_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ToolFailure::new("wiki_not_generated", "该项目尚未生成 Wiki")
                .with_detail(meta_path.to_string_lossy())
        } else {
            ToolFailure::new("wiki_meta_read_failed", "读取 Wiki meta.json 失败")
                .with_detail(error.to_string())
        }
    })?;
    let meta: Value = serde_json::from_str(&raw).map_err(|error| {
        ToolFailure::new("wiki_meta_invalid", "Wiki meta.json 格式无效")
            .with_detail(error.to_string())
    })?;
    if meta.get("status").and_then(Value::as_str) != Some("completed") {
        return Err(
            ToolFailure::new("wiki_not_generated", "该项目的 Wiki 尚未生成完成")
                .with_detail(meta_path.to_string_lossy()),
        );
    }

    Ok(WikiDirectoryOutput {
        project_directory,
        wiki_directory: wiki_directory.to_string_lossy().into_owned(),
        meta_path: meta_path.to_string_lossy().into_owned(),
        meta,
    })
}

// ── Wiki 查询 ─────────────────────────────────────────────────────────

pub(super) fn load_project_wiki(
    project_directory: &str,
    data_root: Option<&Path>,
) -> Result<(String, crate::commands::wiki::WikiData), ToolFailure> {
    let project_directory = clean_str(project_directory);
    if project_directory.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_project_directory",
            "项目目录不能为空",
        ));
    }
    let data_root = data_root_or_default(data_root)?;
    let data = load_wiki_at(&data_root, &project_directory).ok_or_else(|| {
        ToolFailure::new(
            "wiki_not_generated",
            "该项目尚未生成 Wiki(或 Wiki 未生成完成)",
        )
    })?;
    Ok((project_directory, data))
}

pub(super) fn list_wiki_pages_impl(
    input: ProjectDirectoryInput,
    data_root: Option<&Path>,
) -> Result<WikiPagesOutput, ToolFailure> {
    let (project_directory, data) = load_project_wiki(&input.project_directory, data_root)?;
    let pages = data
        .meta
        .outline
        .iter()
        .map(|page| {
            json!({
                "id": page.id,
                "title": page.title,
                "description": page.description,
                "section": page.section,
                "relevantFiles": page.relevant_files,
            })
        })
        .collect();
    Ok(WikiPagesOutput {
        project_directory,
        stale: data.stale,
        generated_at: data.meta.generated_at,
        head_sha: data.meta.head_sha,
        generator: data.meta.generator,
        model: data.meta.model,
        pages,
    })
}

/// 按字节偏移切取 UTF-8 页面片段:起始向后对齐到下一字符边界,结尾回退到字符边界;
/// 若 max_bytes 小于起始处单个字符宽度,至少前进一个完整字符保证分页循环可终止。
/// 返回 `(实际起始字节偏移, 片段, 是否截断, 下一页偏移)`。
pub(super) fn slice_utf8_page(
    text: &str,
    offset_bytes: usize,
    max_bytes: usize,
) -> (usize, String, bool, Option<usize>) {
    let total = text.len();
    if offset_bytes >= total {
        return (offset_bytes, String::new(), false, None);
    }
    let mut start = offset_bytes;
    while start < total && !text.is_char_boundary(start) {
        start += 1;
    }
    let mut end = total.min(start.saturating_add(max_bytes));
    while end > start && !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == start {
        end = start
            + text[start..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(0);
    }
    let truncated = end < total;
    let next_offset = if truncated { Some(end) } else { None };
    (start, text[start..end].to_string(), truncated, next_offset)
}

pub(super) fn read_wiki_page_impl(
    input: ReadWikiPageInput,
    offset_bytes: usize,
    max_bytes: usize,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    if max_bytes == 0 || max_bytes > WIKI_PAGE_MAX_BYTES_LIMIT {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("max-bytes 必须在 1..={WIKI_PAGE_MAX_BYTES_LIMIT} 之间"),
        ));
    }
    let (_directory, data) = load_project_wiki(&input.project_directory, data_root)?;
    let page_id = input.page_id.trim();
    let Some(page) = data.pages.iter().find(|page| page.id == page_id) else {
        return Err(ToolFailure::new(
            "wiki_page_not_found",
            format!("未找到页面 id「{page_id}」,可用 wiki pages 查看页面清单"),
        ));
    };
    let (actual_offset, content, truncated, next_offset) =
        slice_utf8_page(&page.content, offset_bytes, max_bytes);
    Ok(json!({
        "id": page.id,
        "title": page.title,
        "file": page.file,
        "stale": data.stale,
        "content": content,
        "truncated": truncated,
        "offsetBytes": actual_offset,
        "nextOffsetBytes": next_offset,
    }))
}

// ── Wiki 生成与更新(对齐项目问答助手) ───────────────────────────────

pub(super) fn wiki_project_name(
    db: &crate::db::Db,
    project_directory: &str,
) -> Result<String, ToolFailure> {
    let registered = {
        let conn = db.0.lock().unwrap();
        crate::commands::project::get_by_path(&conn, project_directory)
            .map_err(|error| ToolFailure::from_app("查询项目失败", error))?
            .map(|project| project.name)
    };
    Ok(registered
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| {
            project_directory
                .rsplit(['\\', '/'])
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or("项目")
                .to_string()
        }))
}

pub(super) fn wiki_language(language: Option<String>) -> Result<String, ToolFailure> {
    match language.as_deref().unwrap_or("zh-CN") {
        "zh-CN" => Ok("zh-CN".to_string()),
        "en-US" => Ok("en-US".to_string()),
        _ => Err(ToolFailure::new(
            "invalid_language",
            "language 必须是 zh-CN 或 en-US",
        )),
    }
}

/// 解析 Wiki 语言优先级:显式 `--language` > settings.json 的 language(限 zh-CN/en-US)> zh-CN。
pub(super) fn resolve_wiki_language_from_settings(
    language: Option<String>,
    settings_language: Option<&str>,
) -> Result<String, ToolFailure> {
    if language.is_some() {
        return wiki_language(language);
    }
    if let Some(lang) = settings_language.map(str::trim) {
        if matches!(lang, "zh-CN" | "en-US") {
            return Ok(lang.to_string());
        }
    }
    Ok("zh-CN".to_string())
}

fn settings_language(data_root: &Path) -> Option<String> {
    fs::read_to_string(data_root.join("settings.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| {
            value
                .get("language")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
}

fn resolve_wiki_language(
    language: Option<String>,
    data_root: &Path,
) -> Result<String, ToolFailure> {
    resolve_wiki_language_from_settings(language, settings_language(data_root).as_deref())
}

fn wiki_project_directory(project_directory: &str) -> Result<String, ToolFailure> {
    let project_directory = clean_str(project_directory);
    if project_directory.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_project_directory",
            "项目目录不能为空",
        ));
    }
    Ok(project_directory)
}

pub(super) async fn generate_wiki_impl(
    project_directory: String,
    language: Option<String>,
    concurrency: usize,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let project_directory = wiki_project_directory(&project_directory)?;
    let language = wiki_language(language)?;
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let project_name = wiki_project_name(&db, &project_directory)?;
    let request = GenerateWikiRequest {
        run_id: format!("cli-{}", crate::time_util::now_ts_nanos()),
        project_path: project_directory.clone(),
        project_name,
        language,
        concurrency,
    };
    let page_ids = cli_generate_wiki(&data_root, &db, request)
        .await
        .map_err(|error| ToolFailure::from_app("生成 Wiki 失败", error))?;
    Ok(json!({
        "generated": true,
        "projectDirectory": project_directory,
        "wikiDirectory": wiki_dir_at(&data_root, &project_directory).to_string_lossy(),
        "pageCount": page_ids.len(),
        "pageIds": page_ids,
    }))
}

pub(super) async fn update_wiki_impl(
    project_directory: String,
    language: Option<String>,
    fallback_regenerate: bool,
    no_hooks: bool,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let project_directory = wiki_project_directory(&project_directory)?;
    let data_root = data_root_or_default(data_root)?;
    let language = resolve_wiki_language(language, &data_root)?;
    let db = open_db(&data_root)?;
    let request = UpdateWikiRequest {
        run_id: format!("cli-{}", crate::time_util::now_ts_nanos()),
        project_path: project_directory.clone(),
        language: language.clone(),
        automatic: false,
    };
    let result = match cli_update_wiki(&data_root, &db, request).await {
        Ok(result) => result,
        Err(error) if fallback_regenerate => {
            // 对齐 GUI catch 后整本 generate 的行为,但仅由显式 --fallback-regenerate 开启。
            let project_name = wiki_project_name(&db, &project_directory)?;
            let generate_request = GenerateWikiRequest {
                run_id: format!("cli-fallback-{}", crate::time_util::now_ts_nanos()),
                project_path: project_directory.clone(),
                project_name,
                language,
                concurrency: 2,
            };
            let page_ids = cli_generate_wiki(&data_root, &db, generate_request)
                .await
                .map_err(|gen_error| {
                    ToolFailure::from_app("Wiki 增量更新失败,且回退整本重生成也失败", gen_error)
                        .with_detail(format!("update error: {error}"))
                })?;
            return Ok(json!({
                "generated": true,
                "fellBackToGenerate": true,
                "projectDirectory": project_directory,
                "wikiDirectory": wiki_dir_at(&data_root, &project_directory).to_string_lossy(),
                "pageCount": page_ids.len(),
                "pageIds": page_ids,
                "updateError": error.to_string(),
            }));
        }
        Err(error) => return Err(ToolFailure::from_app("更新 Wiki 失败", error)),
    };
    if !no_hooks && !result.updated_page_ids.is_empty() {
        // 与 GUI ai_update_wiki 一致:update_wiki_at 返回时 operation_guard 已释放,
        // 在 Wiki 写入锁之外本地无头执行 wiki_update 阶段 Hook,绝不拉起桌面 GUI。
        trigger_wiki_update_hooks(
            &db,
            &data_root,
            &project_directory,
            &result.updated_page_ids,
        )
        .await;
    }
    Ok(json!({
        "updated": !result.updated_page_ids.is_empty(),
        "fellBackToGenerate": false,
        "projectDirectory": project_directory,
        "updatedPageCount": result.updated_page_ids.len(),
        "updatedPageIds": result.updated_page_ids,
    }))
}

/// CLI 单页 Wiki 重生成:复用已生成 Wiki 的大纲条目、项目 config.json 与 GUI 共享核心。
pub(super) async fn regenerate_page_wiki_impl(
    project_directory: String,
    page_id: String,
    language: Option<String>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let project_directory = wiki_project_directory(&project_directory)?;
    let page_id = page_id.trim().to_string();
    if page_id.is_empty() {
        return Err(ToolFailure::new("invalid_arguments", "page-id 不能为空"));
    }
    let data_root = data_root_or_default(data_root)?;
    let language = resolve_wiki_language(language, &data_root)?;
    let (_directory, data) = load_project_wiki(&project_directory, Some(&data_root))?;
    let Some(outline_page) = data
        .meta
        .outline
        .into_iter()
        .find(|page| page.id == page_id)
    else {
        return Err(ToolFailure::new(
            "wiki_page_not_found",
            format!("未找到页面 id「{page_id}」,可用 wiki pages 查看页面清单"),
        ));
    };
    let page_title = outline_page.title.clone();
    let db = open_db(&data_root)?;
    let request = RegenerateWikiPageRequest {
        run_id: format!("cli-page-{}", crate::time_util::now_ts_nanos()),
        project_path: project_directory.clone(),
        language: language.clone(),
        page: outline_page,
        changed_files: Vec::new(),
    };
    let generated =
        regenerate_wiki_page_core(&data_root, &db, request, std::sync::Arc::new(|_| {}))
            .await
            .map_err(|error| ToolFailure::from_app("重生成 Wiki 页面失败", error))?;
    Ok(json!({
        "pageId": page_id,
        "title": page_title,
        "updated": true,
        "model": generated.model,
        "generator": generated.generator,
        "language": language,
        "projectDirectory": project_directory,
        "wikiDirectory": wiki_dir_at(&data_root, &project_directory).to_string_lossy(),
    }))
}

/// CLI Wiki 增量更新实际更新了页面后,在 CLI 进程内本地无头执行 wiki_update 阶段 Hook。
/// 上下文与过滤规则与桌面端一致;Hook 属事后旁路,失败只输出 stderr 诊断,不影响已完成的 Wiki 更新结果。
async fn trigger_wiki_update_hooks(
    db: &crate::db::Db,
    data_root: &Path,
    project_directory: &str,
    updated_page_ids: &[String],
) {
    let work_dir = clean_str(project_directory);
    let ctx = {
        let conn = db.0.lock().unwrap();
        crate::commands::hook::runner::build_wiki_update_context(
            &conn,
            data_root,
            &work_dir,
            Some(&work_dir),
            updated_page_ids,
        )
    };
    let ctx = match ctx {
        Ok(ctx) if ctx.project_id > 0 => ctx,
        Ok(_) => return,
        Err(error) => {
            eprintln!("[hook] 构造 Wiki Hook 上下文失败: {error}");
            return;
        }
    };
    match crate::commands::hook::runner::run_stage_hooks_headless(db, data_root, &ctx).await {
        Ok(outcome) if outcome.failed == 0 => {}
        Ok(outcome) => eprintln!(
            "[hook] wiki_update Hook 部分失败: {}",
            outcome.failures.join("; ")
        ),
        Err(error) => eprintln!("[hook] wiki_update Hook 执行失败: {error}"),
    }
}

// ── Wiki 管理(配置与删除)───────────────────────────────────────────────

fn wiki_dir_for(
    project_directory: &str,
    data_root: Option<&Path>,
) -> Result<std::path::PathBuf, ToolFailure> {
    let project_directory = clean_str(project_directory);
    if project_directory.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_project_directory",
            "项目目录不能为空",
        ));
    }
    let data_root = data_root_or_default(data_root)?;
    Ok(wiki_dir_in(
        &data_root.join(WIKI_DIR_NAME),
        &project_directory,
    ))
}

/// 读取项目 Wiki 生成配置;从未配置过时返回默认配置(exists=false)。
pub(super) fn wiki_config_get_impl(
    project_directory: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let dir = wiki_dir_for(project_directory, data_root)?;
    let exists = dir.join("config.json").is_file();
    let config =
        load_config_in(&dir).map_err(|error| ToolFailure::from_app("读取 Wiki 配置失败", error))?;
    Ok(json!({
        "projectDirectory": clean_str(project_directory),
        "wikiDirectory": dir.to_string_lossy(),
        "exists": exists,
        "config": config,
    }))
}

fn normalize_wiki_model(data_root: &Path, raw: &str) -> Result<Option<String>, ToolFailure> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let Some((provider_id, model_id)) = value.split_once('/') else {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("model 必须是 providerId/modelId 格式: {value}"),
        ));
    };
    if provider_id.trim().is_empty() || model_id.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("model 的 providerId 与 modelId 均不能为空: {value}"),
        ));
    }
    let catalog = crate::ai::catalog::load_ai_config_file_at(data_root);
    let exists = catalog
        .providers
        .get(provider_id)
        .is_some_and(|provider| provider.models.iter().any(|m| m.id == model_id));
    if !exists {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!(
                "AI 配置目录中不存在模型「{value}」(providerId/modelId 需在 ai-config.json 中存在)"
            ),
        ));
    }
    Ok(Some(value.to_string()))
}

fn normalize_wiki_thinking(raw: &str) -> Result<Option<String>, ToolFailure> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if !VALID_THINKING_LEVELS.contains(&value) {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!(
                "thinking 必须是 {} 之一: {value}",
                VALID_THINKING_LEVELS.join("/")
            ),
        ));
    }
    Ok(Some(value.to_string()))
}

/// 局部 patch 写入项目 Wiki 生成配置(默认保留未传字段;`--reset-unspecified` 时先重置默认再覆盖)。
/// 校验口径与 GUI WikiGenerateDialog 对齐:concurrency 1-8、thinking 合法枚举、model 真实存在。
pub(super) fn wiki_config_set_impl(
    project_directory: &str,
    model: Option<String>,
    thinking: Option<String>,
    concurrency: Option<usize>,
    reset_unspecified: bool,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let dir = wiki_dir_for(project_directory, data_root)?;
    let data_root = data_root_or_default(data_root)?;
    if let Some(value) = concurrency {
        if !(1..=8).contains(&value) {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("concurrency 必须在 1..=8 之间,收到 {value}"),
            ));
        }
    }
    // 先完成全部参数校验再落盘,避免半更新。
    let next_model = model
        .as_deref()
        .map(|raw| normalize_wiki_model(&data_root, raw))
        .transpose()?;
    let next_thinking = thinking
        .as_deref()
        .map(normalize_wiki_thinking)
        .transpose()?;

    let mut config = if reset_unspecified {
        WikiGenerationConfig::default()
    } else {
        load_config_in(&dir).map_err(|error| ToolFailure::from_app("读取 Wiki 配置失败", error))?
    };
    if let Some(value) = next_model {
        config.model = value;
    }
    if let Some(value) = next_thinking {
        config.thinking = value;
    }
    if let Some(value) = concurrency {
        config.concurrency = Some(value);
    }
    let saved = if reset_unspecified {
        crate::commands::wiki::save_config_mode_in(&dir, config.clone(), false)
    } else {
        crate::commands::wiki::save_config_in(&dir, config.clone())
    };
    saved.map_err(|error| ToolFailure::from_app("保存 Wiki 配置失败", error))?;
    Ok(json!({
        "projectDirectory": clean_str(project_directory),
        "wikiDirectory": dir.to_string_lossy(),
        "config": config,
    }))
}

/// 删除项目已生成的 Wiki(整个 wiki 目录,含其 git 历史);不删除项目登记本身。
pub(super) fn delete_wiki_impl(
    project_directory: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let dir = wiki_dir_for(project_directory, data_root)?;
    // 删除结果按「目录是否存在并已被移除」报告,与 `has_wiki` 的「已生成数据」口径解耦:
    // 只写过 config.json 的目录同样会被删到,报告 true 才不误导
    let existed = dir.is_dir();
    remove_wiki_dir(&dir).map_err(|error| ToolFailure::from_app("删除 Wiki 失败", error))?;
    Ok(json!({
        "projectDirectory": clean_str(project_directory),
        "wikiDirectory": dir.to_string_lossy(),
        "deleted": existed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-wiki-tool-{tag}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_model_catalog(data_root: &Path) {
        let mut catalog = crate::ai::catalog::AiConfigFile::default();
        catalog.providers.insert(
            "mockprov".to_string(),
            crate::ai::catalog::AiProvider {
                name: "Mock".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                api_key: "sk-test".into(),
                api: "openai-completions".into(),
                headers: None,
                models: vec![crate::ai::catalog::AiModelDef {
                    id: "model-a".into(),
                    api: None,
                    base_url: None,
                    headers: None,
                    sampling_params: None,
                    name: "Model A".into(),
                    reasoning: false,
                    input: vec![],
                    context_window: 8192,
                    max_tokens: 2048,
                    cost: None,
                    thinking_level_map: None,
                    compat: None,
                }],
            },
        );
        crate::ai::catalog::save_ai_config_file_at(data_root, &catalog).unwrap();
    }

    fn wiki_dir_for_test(data_root: &Path, project_path: &str) -> PathBuf {
        wiki_dir_in(&data_root.join(WIKI_DIR_NAME), project_path)
    }

    #[test]
    fn config_set_patch_preserves_unspecified_and_reset_clears() {
        let data_root = temp_dir("config-patch");
        let project = temp_dir("config-patch-proj");
        let project_str = project.to_string_lossy().into_owned();
        seed_model_catalog(&data_root);

        wiki_config_set_impl(
            &project_str,
            Some("mockprov/model-a".into()),
            Some("high".into()),
            Some(5),
            false,
            Some(&data_root),
        )
        .unwrap();
        let dir = wiki_dir_for_test(&data_root, &project_str);
        // 额外未知字段也应保留
        let config_path = dir.join("config.json");
        let mut raw: Value =
            serde_json::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
        raw["wikiAutoUpdate"] = json!(true);
        fs::write(&config_path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

        let patched =
            wiki_config_set_impl(&project_str, None, None, Some(2), false, Some(&data_root))
                .unwrap();
        assert_eq!(patched["config"]["model"], json!("mockprov/model-a"));
        assert_eq!(patched["config"]["thinking"], json!("high"));
        assert_eq!(patched["config"]["concurrency"], json!(2));
        let raw_text = fs::read_to_string(&config_path).unwrap();
        assert!(raw_text.contains("wikiAutoUpdate"), "{raw_text}");

        let cleared_one = wiki_config_set_impl(
            &project_str,
            Some("".into()),
            None,
            None,
            false,
            Some(&data_root),
        )
        .unwrap();
        assert_eq!(cleared_one["config"]["model"], Value::Null);
        assert_eq!(cleared_one["config"]["thinking"], json!("high"));
        assert_eq!(cleared_one["config"]["concurrency"], json!(2));

        let reset =
            wiki_config_set_impl(&project_str, None, None, None, true, Some(&data_root)).unwrap();
        assert_eq!(reset["config"]["model"], Value::Null);
        assert_eq!(reset["config"]["thinking"], Value::Null);
        assert_eq!(reset["config"]["concurrency"], Value::Null);
        assert!(!fs::read_to_string(&config_path)
            .unwrap()
            .contains("wikiAutoUpdate"));

        let _ = fs::remove_dir_all(data_root);
        let _ = fs::remove_dir_all(project);
    }

    #[test]
    fn config_set_rejects_invalid_values_without_writing() {
        let data_root = temp_dir("config-invalid");
        let project = temp_dir("config-invalid-proj");
        let project_str = project.to_string_lossy().into_owned();
        seed_model_catalog(&data_root);

        for bad in [0, 9, 99] {
            let err =
                wiki_config_set_impl(&project_str, None, None, Some(bad), false, Some(&data_root))
                    .unwrap_err();
            assert_eq!(err.code, "invalid_arguments", "{bad}");
        }
        for bad_thinking in ["bogus", "medium-high"] {
            let err = wiki_config_set_impl(
                &project_str,
                None,
                Some(bad_thinking.into()),
                None,
                false,
                Some(&data_root),
            )
            .unwrap_err();
            assert_eq!(err.code, "invalid_arguments");
        }
        for bad_model in [
            "no-slash",
            "/model-a",
            "mockprov/",
            "ghost/model-a",
            "mockprov/nope",
        ] {
            let err = wiki_config_set_impl(
                &project_str,
                Some(bad_model.into()),
                None,
                None,
                false,
                Some(&data_root),
            )
            .unwrap_err();
            assert_eq!(err.code, "invalid_arguments", "{bad_model}");
        }
        assert!(!wiki_dir_for_test(&data_root, &project_str)
            .join("config.json")
            .exists());

        for valid_thinking in VALID_THINKING_LEVELS {
            wiki_config_set_impl(
                &project_str,
                None,
                Some(valid_thinking.into()),
                Some(8),
                false,
                Some(&data_root),
            )
            .unwrap();
        }

        let _ = fs::remove_dir_all(data_root);
        let _ = fs::remove_dir_all(project);
    }

    #[test]
    fn slice_utf8_page_never_splits_chars_and_pages_roundtrip() {
        let text = "ab中文🚀cd测试尾部xyz";
        // offset 落在「中」的 3 字节中间,向后对齐到下一个字符边界
        let (actual, slice, truncated, next) = slice_utf8_page(text, 3, 4);
        assert!(text.is_char_boundary(actual));
        assert_eq!(actual, 5); // a=0 b=1 中=2..5 -> 对齐到 5
        assert!(!slice.is_empty());
        assert!(text.is_char_boundary(next.unwrap_or(text.len())));
        assert!(truncated);

        // 跨页循环拼接等于原文,即使 max_bytes 小于中文字宽也不死循环
        for max_bytes in [1, 2, 3, 4, 7, 24] {
            let mut collected = String::new();
            let mut offset = 0usize;
            loop {
                let (_, chunk, trunc, next_offset) = slice_utf8_page(text, offset, max_bytes);
                assert!(!chunk.is_empty() || !trunc);
                collected.push_str(&chunk);
                if !trunc {
                    assert_eq!(next_offset, None);
                    break;
                }
                let next_offset = next_offset.unwrap();
                assert!(next_offset > offset);
                offset = next_offset;
            }
            assert_eq!(collected, text, "max_bytes={max_bytes}");
        }

        // 越界 offset 返回原样 offsetBytes(在 impl 层表现)、空串与未截断
        let (offset, chunk, trunc, next) = slice_utf8_page(text, 9999, 10);
        assert_eq!(offset, 9999);
        assert!(chunk.is_empty());
        assert!(!trunc);
        assert_eq!(next, None);
    }

    #[test]
    fn wiki_read_pagination_and_limits_via_impl() {
        let data_root = temp_dir("wiki-read-paging");
        let project = temp_dir("wiki-read-paging-proj");
        let project_str = project.to_string_lossy().into_owned();
        let dir = wiki_dir_for_test(&data_root, &project_str);
        fs::create_dir_all(dir.join("pages")).unwrap();
        let body = "# 总览\n\n中文段落🚀混合内容用于分页测试。".repeat(50);
        fs::write(dir.join("pages").join("01-overview.md"), &body).unwrap();
        fs::write(
            dir.join(WIKI_META_FILE),
            serde_json::json!({
                "status": "completed",
                "version": 1,
                "outline": [{"id":"overview","file":"01-overview.md","title":"总览","relevantFiles":[]}]
            })
            .to_string(),
        )
        .unwrap();

        let mut assembled = String::new();
        let mut offset = 0usize;
        loop {
            let page = read_wiki_page_impl(
                ReadWikiPageInput {
                    project_directory: project_str.clone(),
                    page_id: "overview".into(),
                },
                offset,
                37,
                Some(&data_root),
            )
            .unwrap();
            assembled.push_str(page["content"].as_str().unwrap());
            if !page["truncated"].as_bool().unwrap() {
                assert_eq!(page["nextOffsetBytes"], Value::Null);
                break;
            }
            offset = page["nextOffsetBytes"].as_u64().unwrap() as usize;
        }
        assert_eq!(assembled, body);

        let aligned = read_wiki_page_impl(
            ReadWikiPageInput {
                project_directory: project_str.clone(),
                page_id: "overview".into(),
            },
            3,
            20,
            Some(&data_root),
        )
        .unwrap();
        // "# " 后「总」占字节 2..5,offset=3 落在字中间,向后对齐到 5
        assert_eq!(aligned["offsetBytes"], json!(5));
        assert!(aligned["content"].as_str().unwrap().starts_with('览'));

        for max_bytes in [0, WIKI_PAGE_MAX_BYTES_LIMIT + 1] {
            let err = read_wiki_page_impl(
                ReadWikiPageInput {
                    project_directory: project_str.clone(),
                    page_id: "overview".into(),
                },
                0,
                max_bytes,
                Some(&data_root),
            )
            .unwrap_err();
            assert_eq!(err.code, "invalid_arguments");
        }

        let over = read_wiki_page_impl(
            ReadWikiPageInput {
                project_directory: project_str,
                page_id: "overview".into(),
            },
            body.len() + 500,
            100,
            Some(&data_root),
        )
        .unwrap();
        assert_eq!(over["content"], json!(""));
        assert_eq!(over["truncated"], json!(false));
        assert_eq!(over["nextOffsetBytes"], Value::Null);
        assert_eq!(over["offsetBytes"], json!(body.len() + 500));

        let _ = fs::remove_dir_all(data_root);
        let _ = fs::remove_dir_all(project);
    }

    #[test]
    fn resolve_wiki_language_priority_order() {
        assert_eq!(
            resolve_wiki_language_from_settings(Some("en-US".into()), Some("zh-CN")).unwrap(),
            "en-US"
        );
        assert_eq!(
            resolve_wiki_language_from_settings(None, Some("en-US")).unwrap(),
            "en-US"
        );
        assert_eq!(
            resolve_wiki_language_from_settings(None, Some("fr-FR")).unwrap(),
            "zh-CN"
        );
        assert_eq!(
            resolve_wiki_language_from_settings(None, None).unwrap(),
            "zh-CN"
        );
        assert!(resolve_wiki_language_from_settings(Some("fr-FR".into()), Some("en-US")).is_err());
    }
}
