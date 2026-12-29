//! CLI `file` 分组:项目文件浏览/搜索/写入。

use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use crate::commands::files;

use super::util::ToolFailure;
use crate::path_util::{clean_str, to_forward_slash_str};

fn require_project_root(project_directory: &str) -> Result<String, ToolFailure> {
    let root = clean_str(project_directory);
    if root.is_empty() || !Path::new(&root).is_dir() {
        return Err(ToolFailure::new(
            "invalid_project_directory",
            "项目目录不存在或不是文件夹",
        ));
    }
    Ok(root)
}

/// 列出项目目录下一层条目(文件/文件夹)。
pub(super) fn list_files_impl(
    project_directory: &str,
    dir: Option<&str>,
) -> Result<Value, ToolFailure> {
    let root = require_project_root(project_directory)?;
    let entries = files::list_project_files(root, dir.map(str::to_string))
        .map_err(|error| ToolFailure::from_app("列出项目文件失败", error))?;
    Ok(json!({ "entries": entries }))
}

/// 按文件名模糊搜索项目文件。
pub(super) fn search_files_impl(
    project_directory: &str,
    query: &str,
    limit: Option<u32>,
) -> Result<Value, ToolFailure> {
    let root = require_project_root(project_directory)?;
    if query.trim().is_empty() {
        return Err(ToolFailure::new("invalid_query", "搜索关键词不能为空"));
    }
    let entries = files::search_project_files(root, query.to_string(), limit)
        .map_err(|error| ToolFailure::from_app("搜索项目文件失败", error))?;
    Ok(json!({ "entries": entries }))
}

/// 全文搜索项目文本内容(glob 过滤语法与设置页一致)。
#[allow(clippy::too_many_arguments)]
pub(super) fn search_text_impl(
    project_directory: &str,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    include: Option<&str>,
    exclude: Option<&str>,
) -> Result<Value, ToolFailure> {
    let root = require_project_root(project_directory)?;
    if query.is_empty() {
        return Err(ToolFailure::new("invalid_query", "搜索关键词不能为空"));
    }
    let outcome = files::search_project_text(
        root,
        query.to_string(),
        case_sensitive,
        whole_word,
        regex,
        include.unwrap_or_default().to_string(),
        exclude.unwrap_or_default().to_string(),
    )
    .map_err(|error| ToolFailure::from_app("搜索项目文本失败", error))?;
    Ok(json!(outcome))
}

fn invalid_save_path() -> ToolFailure {
    ToolFailure::new(
        "invalid_file_path",
        "文件路径必须是项目内的相对路径,且不能通过符号链接或 junction 逃逸",
    )
}

/// 将待写路径限制在项目根目录内。父目录必须存在;已有目标不允许是符号链接。
fn resolve_save_target(root: &str, rel: &str) -> Result<PathBuf, ToolFailure> {
    let rel_path = Path::new(rel);
    let bytes = rel.as_bytes();
    let has_windows_drive_prefix =
        bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if rel_path.is_absolute()
        || has_windows_drive_prefix
        || !rel_path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(invalid_save_path());
    }

    let root = std::fs::canonicalize(root).map_err(|_| invalid_save_path())?;
    let target = root.join(rel_path);
    let parent = target.parent().ok_or_else(invalid_save_path)?;
    let canonical_parent = std::fs::canonicalize(parent).map_err(|_| invalid_save_path())?;
    if !canonical_parent.is_dir() || !canonical_parent.starts_with(&root) {
        return Err(invalid_save_path());
    }

    match std::fs::symlink_metadata(&target) {
        Ok(metadata) => {
            // 已存在的符号链接即使当前指向项目内也拒绝,避免写入目标被替换。
            if metadata.file_type().is_symlink() {
                return Err(invalid_save_path());
            }
            let canonical_target =
                std::fs::canonicalize(&target).map_err(|_| invalid_save_path())?;
            if !canonical_target.is_file() || !canonical_target.starts_with(&root) {
                return Err(invalid_save_path());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(invalid_save_path()),
    }
    Ok(target)
}

pub(super) const FILE_MAX_BYTES: usize = super::util::FILE_STDIN_MAX_BYTES;

/// `file save` 内容来源三选一(--content / --content-file / --stdin)。
#[derive(Debug, clap::Args)]
#[group(id = "file_save_source", required = true, multiple = false)]
pub(super) struct FileSaveSource {
    /// 直接传入内联文本内容(与 --content-file / --stdin 三选一)
    #[arg(long)]
    pub(super) content: Option<String>,
    /// 从 UTF-8 文件读入内容(≤512KiB,与 --content / --stdin 三选一)
    #[arg(long)]
    pub(super) content_file: Option<PathBuf>,
    /// 从标准输入读取 UTF-8 内容直到 EOF(≤512KiB,与 --content / --content-file 三选一;去除开头一个 UTF-8 BOM)
    #[arg(long)]
    pub(super) stdin: bool,
}

impl FileSaveSource {
    /// 在获取全局写锁之前预读 --stdin / --content-file,结果合并进 content。
    pub(super) fn preload(&mut self) -> Result<(), ToolFailure> {
        if self.stdin {
            self.content = Some(super::util::read_stdin_limited(FILE_MAX_BYTES)?);
            self.stdin = false;
        } else if let Some(path) = self.content_file.take() {
            self.content = Some(read_file_limited(&path, "内容文件(--content-file)")?);
        }
        Ok(())
    }
}

/// 在获取全局写锁之前预读 --expected-file 到 expected_content。
pub(super) fn preload_expected(
    expected_content: &mut Option<String>,
    expected_file: &mut Option<PathBuf>,
) -> Result<(), ToolFailure> {
    if let Some(path) = expected_file.take() {
        *expected_content = Some(read_file_limited(&path, "期望原文文件(--expected-file)")?);
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> ToolFailure {
    ToolFailure::new("invalid_arguments", message)
}

/// 读取 ≤512 KiB 的 UTF-8 文件(内容文件或乐观锁期望原文文件)。
/// 先 metadata 校验普通文件与大小,避免把超大文件读进内存;不剥离 BOM。
pub(super) fn read_file_limited(path: &Path, label: &str) -> Result<String, ToolFailure> {
    let display = path.display().to_string();
    let metadata = std::fs::metadata(path).map_err(|error| {
        invalid(format!("{label}不可读: {display}")).with_detail(error.to_string())
    })?;
    if !metadata.is_file() {
        return Err(invalid(format!(
            "{label}必须是普通文件,不能是目录或特殊文件: {display}"
        )));
    }
    if metadata.len() > FILE_MAX_BYTES as u64 {
        return Err(invalid(format!(
            "{label}超过 {} 字节(512 KiB)上限: {display}",
            FILE_MAX_BYTES
        )));
    }
    let bytes = std::fs::read(path).map_err(|error| {
        invalid(format!("{label}读取失败: {display}")).with_detail(error.to_string())
    })?;
    if bytes.len() > FILE_MAX_BYTES {
        return Err(invalid(format!(
            "{label}超过 {} 字节(512 KiB)上限: {display}",
            FILE_MAX_BYTES
        )));
    }
    String::from_utf8(bytes).map_err(|error| {
        invalid(format!("{label}必须是合法 UTF-8: {display}")).with_detail(error.to_string())
    })
}

/// 写入项目内文本文件(创建或覆盖;内容上限 512KB,父目录必须已存在)。
/// 拒绝绝对路径、..、符号链接/junction 逃逸及已有符号链接目标。
/// 内容须由调用方预先加载(或传 --content);expected 为乐观锁期望原文(Some 时不一致返回 save_source_changed)。
pub(super) fn save_file_impl(
    project_directory: &str,
    path: &str,
    content: Option<&str>,
    expected: Option<&str>,
) -> Result<Value, ToolFailure> {
    let root = require_project_root(project_directory)?;
    let rel = to_forward_slash_str(path.trim());
    if rel.is_empty() {
        return Err(ToolFailure::new("invalid_file_path", "文件路径不能为空"));
    }
    let target = resolve_save_target(&root, &rel)?;
    let body = content
        .ok_or_else(|| invalid("必须通过 --content、--content-file 或 --stdin 之一提供写入内容"))?;
    files::save_text_file(
        target.to_string_lossy().into_owned(),
        body.to_string(),
        expected.map(str::to_string),
    )
    .map_err(|error| ToolFailure::from_app("写入文件失败", error))?;
    Ok(json!({ "path": rel, "saved": true }))
}
