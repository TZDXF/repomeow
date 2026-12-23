//! 单文件 Git 历史：跟随重命名查询、读取版本、任意历史版本 diff 与安全恢复。
//!
//! 本模块刻意自持数据结构和错误映射，接线时只需注册模块及四个 Tauri 命令。
//! 恢复只写工作区目标文件，不改索引、不切换分支，也不创建提交。

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    process::Output,
    sync::atomic::{AtomicU64, Ordering},
};

use base64::Engine as _;
use git2::{ObjectType, Repository};
use serde::Serialize;
use similar::{TextDiff, WhitespaceMode};

use crate::{
    commands::git::{friendly_git_error, git_command},
    error::{AppError, AppResult, ErrorCode},
};

const DEFAULT_HISTORY_LIMIT: usize = 200;
const MAX_HISTORY_LIMIT: usize = 1_000;
const VERSION_PREVIEW_MAX_BYTES: usize = 4 * 1024 * 1024;
const DIFF_SIDE_MAX_BYTES: usize = 4 * 1024 * 1024;
const DIFF_MAX_CHARS: usize = 200_000;
/// 超大 diff 二次生成时采用的紧凑上下文,随后按完整 hunk 装入 DIFF_MAX_CHARS。
const DIFF_COMPACT_CONTEXT_LINES: usize = 5;
const RESTORE_MAX_BYTES: usize = 64 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GitFileHistoryEntry {
    /// 完整提交 OID，后续读取/diff/恢复均使用该稳定标识。
    pub hash: String,
    pub short_hash: String,
    pub author: String,
    pub email: String,
    /// ISO 8601 作者时间，含原始时区偏移。
    pub date: String,
    pub subject: String,
    /// 此提交中的仓库相对路径；重命名后跟随历史时可能与当前路径不同。
    pub path: String,
    pub old_path: Option<String>,
    /// A/M/D/R/C/T 等 Git name-status 首字符。
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitFileVersion {
    pub exists: bool,
    /// utf8 时 content 为原文；base64 时为二进制原始内容的 base64。
    pub encoding: String,
    pub content: String,
    pub size: usize,
    /// 超过预览上限时不返回 content，仍保留 exists/size 供界面说明。
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitFileHistoryDiff {
    pub diff: String,
    pub truncated: bool,
    pub binary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitFileRestoreResult {
    pub path: String,
    pub bytes_written: usize,
}

#[tauri::command]
pub async fn git_file_history(
    root: String,
    file_path: String,
    limit: Option<u32>,
) -> AppResult<Vec<GitFileHistoryEntry>> {
    run_blocking(move || {
        file_history_blocking(
            &root,
            &file_path,
            limit.unwrap_or(DEFAULT_HISTORY_LIMIT as u32),
        )
    })
    .await
}

#[tauri::command]
pub async fn git_file_history_version(
    root: String,
    hash: String,
    file_path: String,
) -> AppResult<GitFileVersion> {
    run_blocking(move || file_version_blocking(&root, &hash, &file_path)).await
}

/// old_hash=None 表示空文件；new_hash=None 表示当前工作区文件。
/// 历史两侧的 path 应取对应 history entry.path，从而支持跨重命名比较。
#[tauri::command]
pub async fn git_file_history_diff(
    root: String,
    file_path: String,
    old_hash: Option<String>,
    old_path: Option<String>,
    new_hash: Option<String>,
    new_path: Option<String>,
    ignore_ws: Option<String>,
) -> AppResult<GitFileHistoryDiff> {
    run_blocking(move || {
        file_diff_blocking(
            &root,
            &file_path,
            old_hash.as_deref(),
            old_path.as_deref(),
            new_hash.as_deref(),
            new_path.as_deref(),
            ignore_ws.as_deref(),
        )
    })
    .await
}

/// 将历史 blob 恢复到当前 file_path。revision_path 是 blob 在所选提交中的路径。
/// 写入采用同目录临时文件 + 原文件备份回滚，避免写入失败截断用户现有内容。
#[tauri::command]
pub async fn restore_git_file_version(
    root: String,
    file_path: String,
    hash: String,
    revision_path: String,
) -> AppResult<GitFileRestoreResult> {
    run_blocking(move || restore_file_version_blocking(&root, &file_path, &hash, &revision_path))
        .await
}

async fn run_blocking<T: Send + 'static>(
    operation: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|error| AppError::coded(ErrorCode::GitTaskFailed, error.to_string()))?
}

fn file_history_blocking(
    root: &str,
    file_path: &str,
    limit: u32,
) -> AppResult<Vec<GitFileHistoryEntry>> {
    validate_repo_path(file_path)?;
    let root = crate::path_util::clean_str(root);
    let limit = (limit as usize).clamp(1, MAX_HISTORY_LIMIT);
    // RS 分隔提交、NUL 分隔元数据和路径；-z 保证换行/空格/非 ASCII 文件名不被拆坏。
    let format = "--format=\u{1e}%H%x00%h%x00%an%x00%ae%x00%aI%x00%s%x00";
    let output = run_git(
        &root,
        &[
            "-c",
            "core.quotepath=false",
            "--literal-pathspecs",
            "log",
            "--follow",
            "--name-status",
            "-z",
            format,
            "-n",
            &limit.to_string(),
            "--",
            file_path,
        ],
    )?;
    parse_history_output(&output.stdout)
}

fn parse_history_output(bytes: &[u8]) -> AppResult<Vec<GitFileHistoryEntry>> {
    let mut entries = Vec::new();
    for raw_record in bytes
        .split(|byte| *byte == 0x1e)
        .filter(|part| !part.is_empty())
    {
        // 去掉 format 与 -z 之间可能残留的换行，但不裁剪路径或主题内容。
        let record = raw_record.strip_prefix(b"\n").unwrap_or(raw_record);
        let fields: Vec<&[u8]> = record.split(|byte| *byte == 0).collect();
        if fields.len() < 8 {
            return Err(history_parse_error("incomplete record"));
        }
        let text = |index: usize| String::from_utf8_lossy(fields[index]).to_string();
        // --format 尾部的 NUL 与 --name-status -z 的记录起始 NUL 会形成空字段。
        let status_index = if fields[6].is_empty() { 7 } else { 6 };
        let Some(status_field) = fields.get(status_index) else {
            return Err(history_parse_error("missing name-status"));
        };
        let status = String::from_utf8_lossy(status_field);
        let status = status.trim_start_matches(['\r', '\n']);
        // 合并提交可能没有默认 name-status 输出，不把它伪装成一次文件版本变化。
        if status.is_empty() {
            continue;
        }
        let status_kind = status.chars().next().unwrap_or('M');
        let (old_path, path) = if matches!(status_kind, 'R' | 'C') {
            if fields.len() <= status_index + 2 {
                return Err(history_parse_error("incomplete rename record"));
            }
            (Some(text(status_index + 1)), text(status_index + 2))
        } else {
            if fields.len() <= status_index + 1 {
                return Err(history_parse_error("missing path"));
            }
            (None, text(status_index + 1))
        };
        if path.is_empty() {
            return Err(history_parse_error("empty path"));
        }
        entries.push(GitFileHistoryEntry {
            hash: text(0),
            short_hash: text(1),
            author: text(2),
            email: text(3),
            date: text(4),
            subject: text(5),
            path,
            old_path,
            status: status_kind.to_string(),
        });
    }
    Ok(entries)
}

fn history_parse_error(detail: &str) -> AppError {
    AppError::coded(
        ErrorCode::GitLogFailed,
        format!("invalid file history output: {detail}"),
    )
}

fn file_version_blocking(root: &str, hash: &str, file_path: &str) -> AppResult<GitFileVersion> {
    validate_hash(hash)?;
    validate_repo_path(file_path)?;
    let repo = open_repo(root)?;
    let bytes = blob_at(&repo, hash, file_path)?;
    let Some(bytes) = bytes else {
        return Ok(GitFileVersion {
            exists: false,
            encoding: "utf8".into(),
            content: String::new(),
            size: 0,
            truncated: false,
        });
    };
    let size = bytes.len();
    if size > VERSION_PREVIEW_MAX_BYTES {
        return Ok(GitFileVersion {
            exists: true,
            encoding: "utf8".into(),
            content: String::new(),
            size,
            truncated: true,
        });
    }
    match std::str::from_utf8(&bytes) {
        Ok(text) if !looks_binary(&bytes) => Ok(GitFileVersion {
            exists: true,
            encoding: "utf8".into(),
            content: text.to_string(),
            size,
            truncated: false,
        }),
        _ => Ok(GitFileVersion {
            exists: true,
            encoding: "base64".into(),
            content: base64::engine::general_purpose::STANDARD.encode(bytes),
            size,
            truncated: false,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn file_diff_blocking(
    root: &str,
    file_path: &str,
    old_hash: Option<&str>,
    old_path: Option<&str>,
    new_hash: Option<&str>,
    new_path: Option<&str>,
    ignore_ws: Option<&str>,
) -> AppResult<GitFileHistoryDiff> {
    validate_repo_path(file_path)?;
    let repo = open_repo(root)?;
    let old_label = old_path.unwrap_or(file_path);
    let new_label = if new_hash.is_some() {
        new_path.unwrap_or(file_path)
    } else {
        file_path
    };
    let old = match old_hash {
        Some(hash) => {
            validate_hash(hash)?;
            validate_repo_path(old_label)?;
            blob_at(&repo, hash, old_label)?
        }
        None => None,
    };
    let new = match new_hash {
        Some(hash) => {
            validate_hash(hash)?;
            validate_repo_path(new_label)?;
            blob_at(&repo, hash, new_label)?
        }
        None => worktree_bytes(&repo, file_path, DIFF_SIDE_MAX_BYTES)?,
    };
    if old
        .as_ref()
        .is_some_and(|bytes| bytes.len() > DIFF_SIDE_MAX_BYTES)
        || new
            .as_ref()
            .is_some_and(|bytes| bytes.len() > DIFF_SIDE_MAX_BYTES)
    {
        return Ok(GitFileHistoryDiff {
            diff: String::new(),
            truncated: true,
            binary: false,
        });
    }
    let old_bytes = old.as_deref().unwrap_or_default();
    let new_bytes = new.as_deref().unwrap_or_default();
    if looks_binary(old_bytes) || looks_binary(new_bytes) {
        return Ok(GitFileHistoryDiff {
            diff: String::new(),
            truncated: false,
            binary: old_bytes != new_bytes,
        });
    }
    let old_text = String::from_utf8_lossy(old_bytes).to_string();
    let new_text = String::from_utf8_lossy(new_bytes).to_string();
    let (old_text, new_text) = if ignore_ws == Some("eol") {
        (normalize_eol(&old_text), normalize_eol(&new_text))
    } else {
        (old_text, new_text)
    };
    let whitespace = match ignore_ws {
        Some("change") => WhitespaceMode::IgnoreChanges,
        Some("all") => WhitespaceMode::IgnoreAll,
        _ => WhitespaceMode::Exact,
    };
    let diff = TextDiff::configure()
        .whitespace_mode(whitespace)
        .diff_lines(&old_text, &new_text);
    let header = (format!("a/{old_label}"), format!("b/{new_label}"));
    let full_text = diff
        .unified_diff()
        .context_radius(100_000)
        .header(&header.0, &header.1)
        .to_string();
    // 未超预算保持完整上下文(前端折叠未变区间);超预算改用紧凑上下文按 hunk 装入,
    // 避免从头字符截断把靠后的 hunk 整段切掉或切出半段 hunk。
    let (text, truncated) = if full_text.chars().count() <= DIFF_MAX_CHARS {
        (full_text, false)
    } else {
        let compact = diff
            .unified_diff()
            .context_radius(DIFF_COMPACT_CONTEXT_LINES)
            .header(&header.0, &header.1)
            .to_string();
        (truncate_unified_diff_hunks(&compact, DIFF_MAX_CHARS), true)
    };
    Ok(GitFileHistoryDiff {
        diff: text,
        truncated,
        binary: false,
    })
}

fn truncate_unified_diff_hunks(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut header = String::new();
    let mut hunks: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in text.split_inclusive('\n') {
        if line.starts_with("@@ ") {
            if !current.is_empty() {
                hunks.push(std::mem::take(&mut current));
            }
            current.push_str(line);
        } else if current.is_empty() {
            header.push_str(line);
        } else {
            current.push_str(line);
        }
    }
    if !current.is_empty() {
        hunks.push(current);
    }

    let header_chars = header.chars().count();
    if header_chars >= max_chars {
        return truncate_chars(text, max_chars).0;
    }
    let mut used = header_chars;
    let mut selected: Vec<String> = Vec::new();
    for hunk in hunks.iter().rev() {
        let hunk_chars = hunk.chars().count();
        if used + hunk_chars <= max_chars {
            selected.push(hunk.clone());
            used += hunk_chars;
        } else if selected.is_empty() {
            // 单个尾部 hunk 仍超预算(如超长单行/大段替换)时,按整行截断该 hunk。
            let budget = max_chars - used;
            let mut prefix = String::new();
            let mut prefix_chars = 0;
            for line in hunk.split_inclusive('\n') {
                let line_chars = line.chars().count();
                if prefix_chars + line_chars > budget {
                    break;
                }
                prefix.push_str(line);
                prefix_chars += line_chars;
            }
            selected.push(prefix);
            break;
        }
    }
    selected.reverse();
    format!("{header}{}", selected.concat())
}

fn restore_file_version_blocking(
    root: &str,
    file_path: &str,
    hash: &str,
    revision_path: &str,
) -> AppResult<GitFileRestoreResult> {
    validate_repo_path(file_path)?;
    validate_repo_path(revision_path)?;
    validate_hash(hash)?;
    let repo = open_repo(root)?;
    let blob = blob_details_at(&repo, hash, revision_path)?.ok_or_else(|| {
        AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("file does not exist in {hash}: {revision_path}"),
        )
    })?;
    if blob.mode == 0o120000 {
        return Err(invalid_path(
            "restoring a historical symlink is not supported",
        ));
    }
    let bytes = blob.content;
    if bytes.len() > RESTORE_MAX_BYTES {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("file is too large to restore: {} bytes", bytes.len()),
        ));
    }
    let target = safe_worktree_path(&repo, file_path)?;
    write_file_transactionally(&target, &bytes, blob.mode)?;
    Ok(GitFileRestoreResult {
        path: crate::path_util::to_forward_slash_str(file_path),
        bytes_written: bytes.len(),
    })
}

fn open_repo(root: &str) -> AppResult<Repository> {
    let root = crate::path_util::clean_str(root);
    match Repository::discover(&root) {
        Ok(repo) => Ok(repo),
        Err(error) if error.code() == git2::ErrorCode::NotFound => {
            Err(AppError::coded(ErrorCode::NotGitRepository, ""))
        }
        Err(error) => Err(git_error(error)),
    }
}

struct FileBlob {
    content: Vec<u8>,
    mode: i32,
}

fn blob_at(repo: &Repository, hash: &str, path: &str) -> AppResult<Option<Vec<u8>>> {
    Ok(blob_details_at(repo, hash, path)?.map(|blob| blob.content))
}

fn blob_details_at(repo: &Repository, hash: &str, path: &str) -> AppResult<Option<FileBlob>> {
    let commit = repo
        .revparse_single(hash)
        .and_then(|object| object.peel_to_commit())
        .map_err(git_error)?;
    let tree = commit.tree().map_err(git_error)?;
    let entry = match tree.get_path(Path::new(path)) {
        Ok(entry) => entry,
        Err(error) if error.code() == git2::ErrorCode::NotFound => return Ok(None),
        Err(error) => return Err(git_error(error)),
    };
    if entry.kind() != Some(ObjectType::Blob) {
        return Ok(None);
    }
    let blob = repo.find_blob(entry.id()).map_err(git_error)?;
    Ok(Some(FileBlob {
        content: blob.content().to_vec(),
        mode: entry.filemode(),
    }))
}

fn worktree_bytes(repo: &Repository, path: &str, max_size: usize) -> AppResult<Option<Vec<u8>>> {
    let target = safe_worktree_path(repo, path)?;
    let metadata = match fs::metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        return Err(invalid_path(path));
    }
    if metadata.len() > max_size as u64 {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("file is too large to diff: {path}"),
        ));
    }
    let bytes = fs::read(target)?;
    if bytes.len() > max_size {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("file is too large to diff: {path}"),
        ));
    }
    Ok(Some(bytes))
}

fn safe_worktree_path(repo: &Repository, relative: &str) -> AppResult<PathBuf> {
    validate_repo_path(relative)?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| invalid_path("bare repository has no worktree"))?
        .canonicalize()?;
    let target = workdir.join(relative);
    if let Ok(metadata) = fs::symlink_metadata(&target) {
        // 不跟随目标符号链接读写到仓库外；恢复历史 symlink 也不应变成间接写入。
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(invalid_path(relative));
        }
    }
    let mut ancestor = target.parent().unwrap_or(&workdir);
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or_else(|| invalid_path(relative))?;
    }
    let canonical_ancestor = ancestor.canonicalize()?;
    let git_dir = repo.path().canonicalize()?;
    if !canonical_ancestor.starts_with(&workdir) || canonical_ancestor.starts_with(&git_dir) {
        return Err(invalid_path(relative));
    }
    // 固定到已解析的父目录，后续读取/写入不再经过仓库内 symlink 的路径别名。
    let suffix = target
        .strip_prefix(ancestor)
        .map_err(|_| invalid_path(relative))?;
    Ok(canonical_ancestor.join(suffix))
}

fn write_file_transactionally(target: &Path, bytes: &[u8], historical_mode: i32) -> AppResult<()> {
    let parent = target
        .parent()
        .ok_or_else(|| invalid_path("missing parent"))?;
    fs::create_dir_all(parent)?;
    let temp = temporary_sibling(target, "tmp");
    let backup = temporary_sibling(target, "backup");
    let result = (|| -> AppResult<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(metadata) = fs::metadata(target) {
            // 已存在文件以当前权限为准，避免恢复内容时意外去掉用户的只读/执行设置。
            fs::set_permissions(&temp, metadata.permissions())?;
        } else {
            apply_historical_executable_bit(&temp, historical_mode)?;
        }
        drop(file);

        let had_original = target.exists();
        if had_original {
            fs::rename(target, &backup)?;
        }
        if let Err(error) = fs::rename(&temp, target) {
            if had_original {
                let _ = fs::rename(&backup, target);
            }
            return Err(error.into());
        }
        if had_original {
            fs::remove_file(&backup)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        // backup 仍存在时优先恢复原文件；极端失败下也保留备份，绝不静默删除。
        if backup.exists() && !target.exists() {
            let _ = fs::rename(&backup, target);
        }
    }
    result
}

#[cfg(unix)]
fn apply_historical_executable_bit(temp: &Path, historical_mode: i32) -> AppResult<()> {
    use std::os::unix::fs::PermissionsExt;

    if historical_mode == 0o100755 {
        let permissions = fs::metadata(temp)?.permissions();
        // 以临时文件当前 mode 为基础，保留进程 umask，仅补 Git 记录的执行位。
        fs::set_permissions(temp, fs::Permissions::from_mode(permissions.mode() | 0o111))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_historical_executable_bit(_temp: &Path, _historical_mode: i32) -> AppResult<()> {
    Ok(())
}

fn temporary_sibling(target: &Path, purpose: &str) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let nonce = crate::time_util::now_ts_nanos();
    let name = target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    target.with_file_name(format!(
        ".{name}.repomeow-history-{purpose}-{}-{nonce}-{sequence}",
        std::process::id()
    ))
}

fn validate_repo_path(path: &str) -> AppResult<()> {
    if path.is_empty() || path.as_bytes().contains(&0) {
        return Err(invalid_path(path));
    }
    let components: Vec<_> = Path::new(path).components().collect();
    let valid = !components.is_empty()
        && components.iter().all(|part| {
            matches!(part, Component::Normal(name) if !name.to_string_lossy().eq_ignore_ascii_case(".git"))
        });
    if valid {
        Ok(())
    } else {
        Err(invalid_path(path))
    }
}

fn validate_hash(hash: &str) -> AppResult<()> {
    if matches!(hash.len(), 40 | 64) && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("invalid commit hash: {hash}"),
        ))
    }
}

fn invalid_path(detail: impl Into<String>) -> AppError {
    AppError::coded(ErrorCode::InvalidPath, detail.into())
}

fn git_error(error: impl std::fmt::Display) -> AppError {
    AppError::coded(ErrorCode::GitCommandFailed, error.to_string())
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(8_000)].contains(&0)
}

fn normalize_eol(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn truncate_chars(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let end = text
        .char_indices()
        .nth(max)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    (text[..end].to_string(), true)
}

fn run_git(root: &str, args: &[&str]) -> AppResult<Output> {
    let output = git_command(root).args(args).output()?;
    if output.status.success() {
        return Ok(output);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if stderr.is_empty() { stdout } else { stderr };
    Err(if detail.is_empty() {
        AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("file history command failed: {}", output.status),
        )
    } else {
        friendly_git_error(&detail)
    })
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    struct TestRepo(PathBuf);

    impl TestRepo {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "repomeow-file-history-test-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            run(&path, &["init", "--quiet"]);
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn write(&self, path: &str, content: &str) {
            fs::write(self.0.join(path), content).unwrap();
        }

        fn commit(&self, subject: &str) {
            run(&self.0, &["add", "-A"]);
            run(
                &self.0,
                &[
                    "-c",
                    "user.name=History Test",
                    "-c",
                    "user.email=history@example.com",
                    "commit",
                    "--quiet",
                    "-m",
                    subject,
                ],
            );
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn parses_nul_delimited_history_and_renames() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"\x1e0123456789abcdef\0abcdef1\0Alice\0a@example.com\0");
        bytes.extend_from_slice(b"2026-01-02T03:04:05+08:00\0Rename file\0\0\nR100\0");
        bytes.extend_from_slice("旧 文件.txt\0new\nfile.txt\0".as_bytes());
        bytes.extend_from_slice(b"\x1e1234567890abcdef\0bcdef12\0Bob\0b@example.com\0");
        bytes.extend_from_slice(b"2026-01-01T00:00:00Z\0Initial\0\0\nA\0old.txt\0");

        let entries = parse_history_output(&bytes).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].old_path.as_deref(), Some("旧 文件.txt"));
        assert_eq!(entries[0].path, "new\nfile.txt");
        assert_eq!(entries[0].status, "R");
        assert_eq!(entries[1].subject, "Initial");
    }

    #[test]
    fn follows_rename_reads_diffs_and_restores_to_current_path() {
        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("old.txt", "keep 1\nkeep 2\nkeep 3\none\n");
        repo.commit("initial");
        fs::rename(repo.path().join("old.txt"), repo.path().join("new.txt")).unwrap();
        repo.write("new.txt", "keep 1\nkeep 2\nkeep 3\ntwo\n");
        repo.commit("rename and edit");

        let history = file_history_blocking(&root, "new.txt", 20).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].path, "new.txt");
        assert_eq!(history[0].old_path.as_deref(), Some("old.txt"));
        assert_eq!(history[1].path, "old.txt");

        let old = file_version_blocking(&root, &history[1].hash, &history[1].path).unwrap();
        assert_eq!(old.content, "keep 1\nkeep 2\nkeep 3\none\n");
        let diff = file_diff_blocking(
            &root,
            "new.txt",
            Some(&history[1].hash),
            Some(&history[1].path),
            Some(&history[0].hash),
            Some(&history[0].path),
            None,
        )
        .unwrap();
        assert!(diff.diff.contains("-one\n"));
        assert!(diff.diff.contains("+two\n"));

        repo.write("new.txt", "uncommitted changes\n");
        restore_file_version_blocking(&root, "new.txt", &history[1].hash, "old.txt").unwrap();
        assert_eq!(
            fs::read_to_string(repo.path().join("new.txt")).unwrap(),
            "keep 1\nkeep 2\nkeep 3\none\n"
        );
        // 恢复不得顺带暂存文件。
        let status = Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args(["status", "--porcelain", "new.txt"])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&status.stdout).starts_with(" M"));
    }

    #[test]
    fn diff_supports_worktree_and_whitespace_modes() {
        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("sample.txt", "a b\n");
        repo.commit("initial");
        let entry = file_history_blocking(&root, "sample.txt", 1)
            .unwrap()
            .remove(0);
        repo.write("sample.txt", "ab\n");

        let exact = file_diff_blocking(
            &root,
            "sample.txt",
            Some(&entry.hash),
            Some(&entry.path),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(!exact.diff.is_empty());
        let ignored = file_diff_blocking(
            &root,
            "sample.txt",
            Some(&entry.hash),
            Some(&entry.path),
            None,
            None,
            Some("all"),
        )
        .unwrap();
        assert!(ignored.diff.is_empty());
    }

    #[test]
    fn diff_keeps_tail_change_after_large_unchanged_prefix() {
        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        let mut old_text = String::new();
        for line in 0..12_000 {
            old_text.push_str(&format!("unchanged prefix line {line:05}\n"));
        }
        let prefix_chars = old_text.chars().count();
        assert!(prefix_chars > DIFF_MAX_CHARS);
        old_text.push_str("tail-old-value\n");
        repo.write("large.txt", &old_text);
        repo.commit("large initial");
        let old_hash = file_history_blocking(&root, "large.txt", 1)
            .unwrap()
            .remove(0)
            .hash;

        let new_text = old_text.replace("tail-old-value\n", "tail-new-value\n");
        repo.write("large.txt", &new_text);
        repo.commit("edit tail");
        let new_hash = file_history_blocking(&root, "large.txt", 1)
            .unwrap()
            .remove(0)
            .hash;

        let diff = file_diff_blocking(
            &root,
            "large.txt",
            Some(&old_hash),
            Some("large.txt"),
            Some(&new_hash),
            Some("large.txt"),
            None,
        )
        .unwrap();
        assert!(!diff.binary);
        assert!(diff.truncated);
        assert!(diff.diff.chars().count() <= DIFF_MAX_CHARS);
        assert!(diff.diff.contains("@@ "), "{}", diff.diff);
        assert!(diff.diff.contains("-tail-old-value\n"), "{}", diff.diff);
        assert!(diff.diff.contains("+tail-new-value\n"), "{}", diff.diff);
        assert!(!diff.diff.contains("unchanged prefix line 00000"));
    }

    #[test]
    fn history_uses_literal_pathspec_and_rejects_git_metadata_paths() {
        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("literal[1].txt", "literal\n");
        repo.commit("literal");
        repo.write("literal1.txt", "other\n");
        repo.commit("other");

        let history = file_history_blocking(&root, "literal[1].txt", 20).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].path, "literal[1].txt");
        for path in [".git/config", "dir/.git/config", ".GIT/config"] {
            assert!(file_history_blocking(&root, path, 20).is_err(), "{path}");
        }
        assert!(validate_repo_path(".gitmodules").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn restore_rejects_symlinks_escaping_the_worktree() {
        use std::os::unix::fs::symlink;

        let repo = TestRepo::new();
        let outside = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("sample.txt", "committed\n");
        repo.commit("initial");
        let entry = file_history_blocking(&root, "sample.txt", 1)
            .unwrap()
            .remove(0);
        outside.write("outside.txt", "must not change\n");

        fs::remove_file(repo.path().join("sample.txt")).unwrap();
        symlink(
            outside.path().join("outside.txt"),
            repo.path().join("sample.txt"),
        )
        .unwrap();
        assert!(
            restore_file_version_blocking(&root, "sample.txt", &entry.hash, "sample.txt").is_err()
        );
        assert_eq!(
            fs::read_to_string(outside.path().join("outside.txt")).unwrap(),
            "must not change\n"
        );

        fs::remove_file(repo.path().join("sample.txt")).unwrap();
        symlink(outside.path(), repo.path().join("escape")).unwrap();
        assert!(
            restore_file_version_blocking(&root, "escape/new.txt", &entry.hash, "sample.txt")
                .is_err()
        );
        assert!(!outside.path().join("new.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn restore_rejects_parent_symlink_to_git_metadata() {
        use std::os::unix::fs::symlink;

        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("sample.txt", "committed\n");
        repo.commit("initial");
        let entry = file_history_blocking(&root, "sample.txt", 1)
            .unwrap()
            .remove(0);
        symlink(repo.path().join(".git"), repo.path().join("metadata")).unwrap();

        assert!(restore_file_version_blocking(
            &root,
            "metadata/hooks/custom",
            &entry.hash,
            "sample.txt"
        )
        .is_err());
        assert!(!repo.path().join(".git/hooks/custom").exists());
    }

    #[cfg(unix)]
    #[test]
    fn restore_preserves_current_permissions_and_historical_executable_bit() {
        use std::os::unix::fs::PermissionsExt;

        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("sample.txt", "old\n");
        repo.write("run.sh", "#!/bin/sh\necho old\n");
        fs::set_permissions(
            repo.path().join("run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        repo.commit("initial");
        let entries = file_history_blocking(&root, "sample.txt", 1).unwrap();
        let run_entry = file_history_blocking(&root, "run.sh", 1).unwrap().remove(0);

        repo.write("sample.txt", "dirty\n");
        fs::set_permissions(
            repo.path().join("sample.txt"),
            fs::Permissions::from_mode(0o744),
        )
        .unwrap();
        restore_file_version_blocking(&root, "sample.txt", &entries[0].hash, "sample.txt").unwrap();
        assert_eq!(
            fs::metadata(repo.path().join("sample.txt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o744
        );

        fs::remove_file(repo.path().join("run.sh")).unwrap();
        restore_file_version_blocking(&root, "run.sh", &run_entry.hash, "run.sh").unwrap();
        assert_ne!(
            fs::metadata(repo.path().join("run.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0
        );
    }

    #[test]
    fn rejects_traversal_and_non_commit_revisions() {
        let repo = TestRepo::new();
        let root = repo.path().to_string_lossy().to_string();
        repo.write("sample.txt", "content\n");
        repo.commit("initial");
        assert!(file_history_blocking(&root, "../outside", 20).is_err());
        assert!(file_version_blocking(&root, "HEAD", "sample.txt").is_err());
        assert!(restore_file_version_blocking(&root, "sample.txt", "HEAD", "sample.txt").is_err());
    }
}
