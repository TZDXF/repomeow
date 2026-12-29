use std::env;
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::db::Db;
use crate::error::AppError;
use crate::path_util::clean_str;
use crate::APP_DATA_DIR_NAME;
use serde_json::json;

pub(super) const PROJECTS_DB_FILE: &str = "projects.db";
pub(super) const DATA_DIR_ENV: &str = "REPOMEOW_DATA_DIR";
pub(super) const WIKI_DIR_NAME: &str = "wiki";
pub(super) const WIKI_META_FILE: &str = "meta.json";

/// 报告正文 stdin 上限(8 MiB)。
pub(crate) const REPORT_STDIN_MAX_BYTES: usize = 8 * 1024 * 1024;
/// 通知凭据 JSON stdin 上限(64 KiB)。
pub(crate) const NOTIFY_STDIN_MAX_BYTES: usize = 64 * 1024;
/// 普通 token stdin 上限(16 KiB)。
#[allow(dead_code)] // 预留给后续 token/chat 类 stdin 命令统一引用。
pub(crate) const TOKEN_STDIN_MAX_BYTES: usize = 16 * 1024;
/// 文件写入 stdin 上限(512 KiB,与 files::save_text_file 上限一致)。
#[allow(dead_code)] // 预留给后续 file save --stdin 命令引用。
pub(crate) const FILE_STDIN_MAX_BYTES: usize = 512 * 1024;

#[derive(Debug)]
pub(crate) struct ToolFailure {
    pub(crate) code: String,
    pub(crate) message: String,
    pub(crate) detail: Option<String>,
}

impl ToolFailure {
    pub(crate) fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            detail: None,
        }
    }

    pub(crate) fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(crate) fn from_app(message: impl Into<String>, error: AppError) -> Self {
        Self {
            code: error.code().to_string(),
            message: message.into(),
            detail: Some(error.to_string()),
        }
    }

    /// 序列化为 CLI stderr 输出的错误 JSON。
    pub(crate) fn to_json(&self) -> serde_json::Value {
        json!({
            "code": self.code,
            "message": self.message,
            "detail": self.detail,
        })
    }
}

pub(super) fn repomeow_data_root() -> Result<PathBuf, ToolFailure> {
    if let Some(path) = env::var_os(DATA_DIR_ENV).filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    home_dir()
        .map(|home| home.join(APP_DATA_DIR_NAME))
        .ok_or_else(|| ToolFailure::new("home_directory_unavailable", "无法确定当前用户主目录"))
}

// ── 共享辅助 ──────────────────────────────────────────────────────────

/// 在拿任何跨进程写锁之前从 stdin 最多读取 `max_bytes` 字节。
/// 超限、非 UTF-8 或读取失败均返回 `invalid_arguments`(CLI 退出码 2);成功结果去除 UTF-8 BOM。
pub(crate) fn read_stdin_limited(max_bytes: usize) -> Result<String, ToolFailure> {
    read_stdin_from(std::io::stdin().lock(), max_bytes)
}

fn read_stdin_from(mut reader: impl Read, max_bytes: usize) -> Result<String, ToolFailure> {
    let mut buf = Vec::new();
    reader
        .by_ref()
        .take(max_bytes.saturating_add(1) as u64)
        .read_to_end(&mut buf)
        .map_err(|error| {
            ToolFailure::new("invalid_arguments", "读取标准输入失败").with_detail(error.to_string())
        })?;
    if buf.len() > max_bytes {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("标准输入超过 {max_bytes} 字节上限"),
        ));
    }
    let text = String::from_utf8(buf).map_err(|error| {
        ToolFailure::new("invalid_arguments", "标准输入必须是合法 UTF-8")
            .with_detail(error.to_string())
    })?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

/// 按 UTF-8 边界截断;返回 (文本, 是否截断)。
pub(super) fn truncate_text(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

pub(super) fn data_root_or_default(data_root: Option<&Path>) -> Result<PathBuf, ToolFailure> {
    match data_root {
        Some(root) => Ok(root.to_path_buf()),
        None => repomeow_data_root(),
    }
}

pub(super) fn open_db(data_root: &Path) -> Result<Db, ToolFailure> {
    Db::open(&data_root.join(PROJECTS_DB_FILE))
        .map_err(|error| ToolFailure::from_app("打开 RepoMeow 数据库失败", error))
}

/// 按登记目录(归一化后)定位未归档项目 id。
pub(super) fn resolve_project_id(
    conn: &Connection,
    directory: &str,
) -> Result<Option<i64>, ToolFailure> {
    let path = clean_str(directory);
    conn.query_row(
        "SELECT id FROM projects WHERE path = ?1 AND archived_at IS NULL",
        params![path],
        |row| row.get(0),
    )
    .optional()
    .map_err(|error| {
        ToolFailure::new("db_query_failed", "查询项目失败").with_detail(error.to_string())
    })
}

/// 按登记目录(归一化后)定位项目 id(含已归档;归档/删除等管理操作需要)。
pub(super) fn require_project_id_including_archived(
    conn: &Connection,
    directory: &str,
) -> Result<i64, ToolFailure> {
    let path = clean_str(directory);
    conn.query_row(
        "SELECT id FROM projects WHERE path = ?1",
        params![path],
        |row| row.get(0),
    )
    .optional()
    .map_err(|error| {
        ToolFailure::new("db_query_failed", "查询项目失败").with_detail(error.to_string())
    })?
    .ok_or_else(|| {
        ToolFailure::new("project_not_found", "该项目未在 RepoMeow 登记").with_detail(path)
    })
}

pub(super) fn require_project_id(conn: &Connection, directory: &str) -> Result<i64, ToolFailure> {
    resolve_project_id(conn, directory)?.ok_or_else(|| {
        ToolFailure::new("project_not_found", "该项目未在 RepoMeow 登记或已归档")
            .with_detail(clean_str(directory))
    })
}

#[cfg(windows)]
pub(super) fn home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE").map(PathBuf::from).or_else(|| {
        let drive = env::var_os("HOMEDRIVE")?;
        let path = env::var_os("HOMEPATH")?;
        Some(PathBuf::from(drive).join(path))
    })
}

#[cfg(not(windows))]
pub(super) fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_limit_accepts_exact_boundary_and_rejects_one_more_byte() {
        let exact = "猫".repeat(2); // 6 bytes
        assert_eq!(read_stdin_from(exact.as_bytes(), 6).unwrap(), exact);
        let error = read_stdin_from(exact.as_bytes(), 5).unwrap_err();
        assert_eq!(error.code, "invalid_arguments");
        assert!(error.message.contains('5'));
    }

    #[test]
    fn stdin_limit_strips_utf8_bom_and_rejects_invalid_utf8() {
        assert_eq!(
            read_stdin_from(&b"\xef\xbb\xbfhello"[..], 32).unwrap(),
            "hello"
        );
        assert_eq!(read_stdin_from(&b""[..], 0).unwrap(), "");
        let error = read_stdin_from(&[0xc3, 0x28][..], 16).unwrap_err();
        assert_eq!(error.code, "invalid_arguments");
    }

    struct FailingReader;
    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken pipe"))
        }
    }

    #[test]
    fn stdin_limit_maps_reader_failure_to_invalid_arguments() {
        let error = read_stdin_from(FailingReader, 16).unwrap_err();
        assert_eq!(error.code, "invalid_arguments");
    }
}
