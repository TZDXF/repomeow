//! 全局应用设置 CLI(settings get / settings set)与共享 JDK 配置 schema。
//!
//! 磁盘文件是 `<数据根>/settings.json`(tauri-plugin-store 的扁平 JSON 对象)。
//! 前端历史上把 bool / number 设置项存成字符串(`"true"`、`"2"`),本模块写入时
//! 保持同样的磁盘表示,读取与 CLI 输出时还原为布尔/数值逻辑值。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::data_sync::{atomic_write, lock_file};
use crate::path_util::clean_str;

use super::util::{data_root_or_default, read_stdin_limited, ToolFailure};

const SETTINGS_FILE: &str = "settings.json";
const SETTINGS_LOCK_FILE: &str = "settings.json.lock";
const PATCH_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Subcommand)]
pub(super) enum SettingsCommands {
    /// 读取白名单内的全局应用设置(不含任何凭据;布尔/并发数以逻辑类型返回)
    /// 只读返回白名单内全局设置(未给 --keys 返回全部白名单项;含 jdkSettings,不含凭据)
    Get {
        /// 只返回指定 key,逗号分隔(如 language,wikiAutoUpdate);未知/非白名单 key 报 invalid_arguments(退出码 2)
        #[arg(long, value_delimiter = ',')]
        keys: Vec<String>,
    },
    /// 原子合并更新白名单设置(patch 三选一必填;先完整校验再写盘,部分非法全部不生效)
    Set {
        #[command(flatten)]
        patch: SettingsPatchInput,
    },
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub(super) struct SettingsPatchInput {
    /// 内联 JSON 对象(与 --patch-file/--stdin 三选一必填、互斥),如 '{"language":"en-US"}';不支持凭据 key
    #[arg(long)]
    patch: Option<String>,
    /// 从 UTF-8 文件读取 JSON patch(三选一必填、互斥;≤64 KiB,拿写锁前读取)
    #[arg(long = "patch-file")]
    patch_file: Option<PathBuf>,
    /// 从标准输入读取 JSON patch 直到 EOF(三选一必填、互斥;≤64 KiB,拿写锁前读取)
    #[arg(long)]
    stdin: bool,
    #[arg(skip)]
    raw: Option<String>,
}

impl SettingsPatchInput {
    /// 必须在获取 cli-write.lock 前调用:读取 stdin/文件并做 JSON 对象语法校验。
    pub(super) fn load(&mut self) -> Result<(), ToolFailure> {
        let text = if self.stdin {
            read_stdin_limited(PATCH_MAX_BYTES)?
        } else if let Some(path) = &self.patch_file {
            let bytes = fs::read(path).map_err(|error| {
                ToolFailure::new("invalid_arguments", "读取 --patch-file 失败")
                    .with_detail(format!("{}: {error}", path.display()))
            })?;
            if bytes.len() > PATCH_MAX_BYTES {
                return Err(ToolFailure::new(
                    "invalid_arguments",
                    format!("patch 文件超过 {PATCH_MAX_BYTES} 字节上限"),
                ));
            }
            String::from_utf8(bytes).map_err(|error| {
                ToolFailure::new("invalid_arguments", "--patch-file 必须是合法 UTF-8")
                    .with_detail(error.to_string())
            })?
        } else {
            self.patch.take().unwrap_or_default()
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        if text.len() > PATCH_MAX_BYTES {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("settings patch 超过 {PATCH_MAX_BYTES} 字节上限"),
            ));
        }
        parse_patch_object(text)?;
        self.raw = Some(text.to_string());
        Ok(())
    }

    fn object(&self) -> Result<Map<String, Value>, ToolFailure> {
        if let Some(raw) = &self.raw {
            parse_patch_object(raw)
        } else if let Some(inline) = &self.patch {
            parse_patch_object(inline)
        } else {
            Err(ToolFailure::new(
                "invalid_arguments",
                "必须指定 --patch、--patch-file 或 --stdin 之一",
            ))
        }
    }
}

fn parse_patch_object(text: &str) -> Result<Map<String, Value>, ToolFailure> {
    if text.trim().is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "settings patch 不能为空",
        ));
    }
    let value: Value = serde_json::from_str(text).map_err(|error| {
        ToolFailure::new("invalid_arguments", "settings patch 不是合法 JSON")
            .with_detail(error.to_string())
    })?;
    let object = value
        .as_object()
        .cloned()
        .ok_or_else(|| ToolFailure::new("invalid_arguments", "settings patch 必须是 JSON 对象"))?;
    if object.is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "settings patch 至少包含一个白名单字段",
        ));
    }
    Ok(object)
}

// ── JDK 共享结构(settings.json 的 "jdkSettings" 键) ──────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JdkEntry {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct JdkSettings {
    pub(crate) jdk_list: Vec<JdkEntry>,
    #[serde(default)]
    pub(crate) default_jdk_id: Option<String>,
    #[serde(default)]
    pub(crate) project_jdk_map: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NormalizedJdkSettings {
    pub(crate) jdk_list: Vec<JdkEntry>,
    pub(crate) default_jdk_id: String,
    pub(crate) project_jdk_map: BTreeMap<String, String>,
}

pub(crate) fn default_jdk_settings() -> NormalizedJdkSettings {
    NormalizedJdkSettings {
        jdk_list: Vec::new(),
        default_jdk_id: String::new(),
        project_jdk_map: BTreeMap::new(),
    }
}

/// 严格校验并规范化 JDK 设置:非空 id/name/path、id 与 path 去重、默认 JDK 在列表内(或空/null)、
/// 项目映射 key 非空且引用的 JDK 存在。
pub(crate) fn normalize_jdk_settings(value: &Value) -> Result<NormalizedJdkSettings, ToolFailure> {
    let parsed: JdkSettings = serde_json::from_value(value.clone()).map_err(|error| {
        ToolFailure::new("invalid_arguments", "jdkSettings 结构不合法")
            .with_detail(error.to_string())
    })?;
    let mut ids = std::collections::HashSet::new();
    let mut paths = std::collections::HashSet::new();
    let mut list = Vec::with_capacity(parsed.jdk_list.len());
    for item in parsed.jdk_list {
        let id = item.id.trim().to_string();
        let name = item.name.trim().to_string();
        let path = item.path.trim().to_string();
        if id.is_empty()
            || id.len() > 128
            || name.is_empty()
            || name.len() > 256
            || path.is_empty()
            || path.len() > 4096
            || [id.as_str(), name.as_str(), path.as_str()]
                .iter()
                .any(|s| s.chars().any(|c| matches!(c, '\0' | '\n' | '\r')))
        {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "jdkSettings.jdkList 项的 id/name/path 必须为非空字符串且长度受限、不含换行/NUL",
            ));
        }
        if !ids.insert(id.clone()) {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("jdkSettings 存在重复 id: {id}"),
            ));
        }
        let path_key = clean_str(&path);
        if !paths.insert(path_key) {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("jdkSettings 存在重复 path: {path}"),
            ));
        }
        list.push(JdkEntry { id, name, path });
    }
    let default_jdk_id = parsed.default_jdk_id.unwrap_or_default().trim().to_string();
    if !default_jdk_id.is_empty() && !ids.contains(&default_jdk_id) {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("jdkSettings.defaultJdkId 不在 jdkList 中: {default_jdk_id}"),
        ));
    }
    let mut map = BTreeMap::new();
    for (key, value) in parsed.project_jdk_map {
        let key = key.trim().to_string();
        let jdk_id = value.trim().to_string();
        if key.is_empty() || key.len() > 128 || !ids.contains(&jdk_id) {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("projectJdkMap 的项目 key 须非空(≤128 字符)且值必须引用已有 JDK id: {key}"),
            ));
        }
        map.insert(key, jdk_id);
    }
    Ok(NormalizedJdkSettings {
        jdk_list: list,
        default_jdk_id,
        project_jdk_map: map,
    })
}

/// 从 settings.json 的未知原始值容错解析(GUI 读取时不因坏数据报错,回退空配置)。
pub(crate) fn jdk_settings_from_disk(value: Option<&Value>) -> NormalizedJdkSettings {
    value
        .and_then(|v| normalize_jdk_settings(v).ok())
        .unwrap_or_else(default_jdk_settings)
}

// ── 白名单定义与校验 ─────────────────────────────────────────────────────

const WHITELIST: &[&str] = &[
    "language",
    "wikiAutoUpdate",
    "aiConcurrency",
    "terminal",
    "macTerminal",
    "worktreeDirTemplate",
    "closeAction",
    "theme",
    "themeSkin",
    "mdTheme",
    "uiZoomPercent",
    "developerMode",
    "jdkSettings",
];

fn is_whitelisted(key: &str) -> bool {
    WHITELIST.contains(&key)
}

fn invalid(message: impl Into<String>) -> ToolFailure {
    ToolFailure::new("invalid_arguments", message)
}

fn enum_string(value: &Value, allowed: &[&str], key: &str) -> Result<Value, ToolFailure> {
    match value.as_str() {
        Some(text) if allowed.contains(&text) => Ok(Value::String(text.to_string())),
        _ => Err(invalid(format!(
            "{key} 必须是字符串且取值属于: {}",
            allowed.join(" / ")
        ))),
    }
}

fn bool_to_disk(value: &Value, key: &str) -> Result<Value, ToolFailure> {
    match value.as_bool() {
        Some(flag) => Ok(Value::String(
            if flag { "true" } else { "false" }.to_string(),
        )),
        None => Err(invalid(format!("{key} 必须是布尔值 true/false"))),
    }
}

fn int_to_disk_string(
    value: &Value,
    min: i64,
    max: i64,
    step: i64,
    key: &str,
) -> Result<Value, ToolFailure> {
    let n = value
        .as_i64()
        .ok_or_else(|| invalid(format!("{key} 必须是整数")))?;
    if n < min || n > max || (n - min) % step != 0 {
        return Err(invalid(format!(
            "{key} 必须在 {min}..={max} 范围内且步长为 {step}"
        )));
    }
    Ok(Value::String(n.to_string()))
}

/// 校验单个 patch 字段并返回 (磁盘 key, 磁盘 JSON 值)。任何字段失败都整体拒绝。
fn validate_field(key: &str, value: &Value) -> Result<Value, ToolFailure> {
    match key {
        "language" => enum_string(value, &["zh-CN", "en-US"], key),
        "wikiAutoUpdate" | "developerMode" => bool_to_disk(value, key),
        "aiConcurrency" => int_to_disk_string(value, 1, 5, 1, key),
        "uiZoomPercent" => int_to_disk_string(value, 50, 200, 10, key),
        "terminal" => enum_string(value, &["cmd", "powershell", "gitbash"], key),
        "macTerminal" => enum_string(value, &["terminal", "iterm", "warp", "ghostty"], key),
        "closeAction" => enum_string(value, &["tray", "exit"], key),
        "theme" => enum_string(value, &["system", "light", "dark"], key),
        "themeSkin" => enum_string(value, &["default", "island", "pixel", "glassmorphism"], key),
        "mdTheme" => enum_string(value, &["default", "github", "notion", "serif"], key),
        "worktreeDirTemplate" => {
            let text = value.as_str().map(str::trim).unwrap_or_default();
            let first = text.chars().next().unwrap_or_default();
            let bytes = text.as_bytes();
            let has_drive_prefix =
                bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic();
            let segments = text.split(['/', '\\']).collect::<Vec<_>>();
            if text.is_empty()
                || text.len() > 512
                || !text.contains("{branch}")
                || text.contains('\0')
                || first == '/'
                || first == '\\'
                || has_drive_prefix
                || segments.contains(&"..")
            {
                return Err(invalid(
                    "worktreeDirTemplate 必须是非空相对路径模板(含 {branch}、≤512 字符),不允许绝对路径、盘符路径或 .. 段",
                ));
            }
            Ok(Value::String(text.to_string()))
        }
        "jdkSettings" => {
            let normalized = normalize_jdk_settings(value)?;
            serde_json::to_value(normalized)
                .map_err(|error| invalid(format!("序列化 jdkSettings 失败: {error}")))
        }
        _ => Err(invalid(format!("不支持的 settings key(不在白名单): {key}"))),
    }
}

fn bool_from_disk(value: Option<&Value>, default: bool) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) if text == "true" => true,
        Some(Value::String(text)) if text == "false" => false,
        _ => default,
    }
}

fn int_from_disk(value: Option<&Value>, default: i64) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(default),
        Some(Value::String(text)) => text.parse::<i64>().unwrap_or(default),
        _ => default,
    }
}

fn string_from_disk(value: Option<&Value>, default: &str) -> Value {
    Value::String(value.and_then(Value::as_str).unwrap_or(default).to_string())
}

/// 把磁盘上的原始 map 转成白名单逻辑值(只读取请求 keys,空 keys = 全部白名单)。
fn project_whitelist(
    disk: &Map<String, Value>,
    keys: &[String],
) -> Result<Map<String, Value>, ToolFailure> {
    let selected: Vec<String> = if keys.is_empty() {
        WHITELIST.iter().map(|k| (*k).to_string()).collect()
    } else {
        let mut unique = Vec::new();
        for key in keys {
            let trimmed = key.trim();
            if !is_whitelisted(trimmed) {
                return Err(invalid(format!(
                    "--keys 包含非白名单或不存在的 key: {trimmed}"
                )));
            }
            if !unique.iter().any(|k| k == trimmed) {
                unique.push(trimmed.to_string());
            }
        }
        unique
    };
    let mut out = Map::new();
    for key in selected {
        let raw = disk.get(&key);
        let value = match key.as_str() {
            "language" => string_from_disk(raw, "zh-CN"),
            "wikiAutoUpdate" => Value::Bool(bool_from_disk(raw, false)),
            "developerMode" => Value::Bool(bool_from_disk(raw, false)),
            "aiConcurrency" => Value::from(int_from_disk(raw, 2)),
            "uiZoomPercent" => Value::from(int_from_disk(raw, 100)),
            "terminal" => string_from_disk(raw, "cmd"),
            "macTerminal" => string_from_disk(raw, "terminal"),
            "worktreeDirTemplate" => string_from_disk(raw, ".worktrees/{branch}"),
            "closeAction" => string_from_disk(raw, "tray"),
            "theme" => string_from_disk(raw, "system"),
            "themeSkin" => string_from_disk(raw, "default"),
            "mdTheme" => string_from_disk(raw, "default"),
            "jdkSettings" => {
                let normalized = jdk_settings_from_disk(raw);
                serde_json::to_value(normalized).unwrap_or_else(|_| json!({}))
            }
            _ => Value::Null,
        };
        out.insert(key, value);
    }
    Ok(out)
}

fn read_disk_map(path: &Path) -> Result<Map<String, Value>, ToolFailure> {
    match fs::read(path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes).map_err(|error| {
                ToolFailure::new("settings_parse_failed", "settings.json 不是合法 JSON")
                    .with_detail(error.to_string())
            })?;
            value.as_object().cloned().ok_or_else(|| {
                ToolFailure::new(
                    "settings_parse_failed",
                    "settings.json 顶层必须是 JSON 对象",
                )
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(
            ToolFailure::new("settings_read_failed", "读取 settings.json 失败")
                .with_detail(error.to_string()),
        ),
    }
}

pub(super) fn get_impl(keys: Vec<String>) -> Result<Value, ToolFailure> {
    let root = data_root_or_default(None)?;
    get_at(&root, &keys)
}

fn get_at(root: &Path, keys: &[String]) -> Result<Value, ToolFailure> {
    let _guard = lock_file(&root.join(SETTINGS_LOCK_FILE)).map_err(|error| {
        ToolFailure::new("settings_lock_failed", "获取 settings 读取锁失败")
            .with_detail(error.to_string())
    })?;
    let disk = read_disk_map(&root.join(SETTINGS_FILE))?;
    Ok(Value::Object(project_whitelist(&disk, keys)?))
}

pub(super) fn set_impl(patch: &SettingsPatchInput) -> Result<Value, ToolFailure> {
    let patch_map = patch.object()?;
    // 先完整校验全部字段,再碰磁盘——部分非法时文件完全不变。
    let mut validated = Vec::with_capacity(patch_map.len());
    for (key, value) in &patch_map {
        let disk_value = validate_field(key, value)?;
        validated.push((key.clone(), disk_value));
    }
    let root = data_root_or_default(None)?;
    apply_validated_at(&root, validated)
}

fn apply_validated_at(root: &Path, validated: Vec<(String, Value)>) -> Result<Value, ToolFailure> {
    fs::create_dir_all(root).map_err(|error| {
        ToolFailure::new("settings_write_failed", "创建数据目录失败").with_detail(error.to_string())
    })?;
    let _guard = lock_file(&root.join(SETTINGS_LOCK_FILE)).map_err(|error| {
        ToolFailure::new("settings_lock_failed", "获取 settings 写锁失败")
            .with_detail(error.to_string())
    })?;
    let mut disk = read_disk_map(&root.join(SETTINGS_FILE))?;
    for (key, value) in validated {
        disk.insert(key, value);
    }
    let mut body = serde_json::to_vec_pretty(&Value::Object(disk)).map_err(|error| {
        ToolFailure::new("settings_write_failed", "序列化 settings.json 失败")
            .with_detail(error.to_string())
    })?;
    body.push(b'\n');
    atomic_write(&root.join(SETTINGS_FILE), &body).map_err(|error| {
        ToolFailure::new("settings_write_failed", "原子写入 settings.json 失败")
            .with_detail(error.to_string())
    })?;
    Ok(Value::Object(project_whitelist(
        &read_disk_map(&root.join(SETTINGS_FILE))?,
        &[],
    )?))
}

/// 供 `jdk list` 读取当前 JDK 配置(与 settings get 同一存储与锁)。
pub(super) fn read_jdk_settings(root: &Path) -> NormalizedJdkSettings {
    let path = root.join(SETTINGS_FILE);
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.get("jdkSettings").cloned())
        .map_or_else(default_jdk_settings, |value| {
            jdk_settings_from_disk(Some(&value))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_root(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "repomeow-settings-tool-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn patch_rejects_unknown_and_wrong_type_atomically() {
        let root = temp_root("atomic");
        let path = root.join(SETTINGS_FILE);
        fs::write(&path, br#"{"language":"zh-CN","customKeep":"yes"}"#).unwrap();
        let before = fs::read(&path).unwrap();

        for bad in [
            json!({"language": "fr-FR"}),
            json!({"wikiAutoUpdate": "true"}),
            json!({"apiKey": "secret"}),
            json!({"language": "en-US", "unknownKey": 1}),
            json!({"worktreeDirTemplate": "/tmp/override/{branch}"}),
            json!({"worktreeDirTemplate": "../outside/{branch}"}),
            json!({"worktreeDirTemplate": "plain"}),
            json!({"aiConcurrency": 9}),
            json!({"uiZoomPercent": 105}),
        ] {
            let text = bad.to_string();
            let input = SettingsPatchInput {
                patch: Some(text.clone()),
                patch_file: None,
                stdin: false,
                raw: Some(text),
            };
            let err = set_at(&root, &input).unwrap_err();
            assert_eq!(err.code, "invalid_arguments");
            assert_eq!(fs::read(&path).unwrap(), before, "非法 patch 不得改动文件");
        }
        let _ = fs::remove_dir_all(root);
    }

    // 测试辅助:不依赖环境变量直接验证指定 root 的全量校验语义。
    fn set_at(root: &Path, patch: &SettingsPatchInput) -> Result<Value, ToolFailure> {
        let map = patch.object()?;
        let mut validated = Vec::new();
        for (key, value) in &map {
            validated.push((key.clone(), validate_field(key, value)?));
        }
        apply_validated_at(root, validated)
    }

    #[test]
    fn jdk_settings_validation_and_roundtrip() {
        let root = temp_root("jdk");
        let patch_value = json!({
            "jdkSettings": {
                "jdkList": [{"id": "j21", "name": "Temurin 21", "path": "/opt/jdk-21"}],
                "defaultJdkId": "j21",
                "projectJdkMap": {"42": "j21"}
            }
        });
        let input = SettingsPatchInput {
            patch: Some(patch_value.to_string()),
            patch_file: None,
            stdin: false,
            raw: None,
        };
        let result = set_at(&root, &input).unwrap();
        assert_eq!(result["jdkSettings"]["defaultJdkId"], "j21");
        assert_eq!(read_jdk_settings(&root).default_jdk_id, "j21");

        // 非白名单原有键保留,字符串磁盘格式与 plugin-store 既有约定一致
        let mut raw: Value =
            serde_json::from_slice(&fs::read(root.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert!(raw.get("wikiAutoUpdate").is_none());
        let p2: SettingsPatchInput = SettingsPatchInput {
            patch: Some(r#"{"wikiAutoUpdate":true,"language":"en-US"}"#.into()),
            patch_file: None,
            stdin: false,
            raw: None,
        };
        let out = set_at(&root, &p2).unwrap();
        assert_eq!(out["wikiAutoUpdate"], true);
        assert_eq!(out["language"], "en-US");
        raw = serde_json::from_slice(&fs::read(root.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(raw["wikiAutoUpdate"], "true");
        assert_eq!(raw["jdkSettings"]["jdkList"][0]["id"], "j21");

        for bad_jdk in [
            json!({"jdkList": [], "defaultJdkId": "missing"}),
            json!({"jdkList": [{"id": "a", "name": "A", "path": ""}], "defaultJdkId": ""}),
            json!({"jdkList": [{"id": "a", "name": "A", "path": "/a"}], "projectJdkMap": {"p1": "b"}}),
        ] {
            let bad_patch = json!({"jdkSettings": bad_jdk}).to_string();
            let bad_input = SettingsPatchInput {
                patch: Some(bad_patch.clone()),
                patch_file: None,
                stdin: false,
                raw: Some(bad_patch),
            };
            assert_eq!(
                set_at(&root, &bad_input).unwrap_err().code,
                "invalid_arguments"
            );
        }
        let _ = fs::remove_dir_all(root);
    }
}
