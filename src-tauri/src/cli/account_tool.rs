//! CLI `account` 分组:Git 平台账号(github/gitee/gitlab)管理。

use std::path::Path;

use serde_json::{json, Value};

use crate::commands::account;

use super::util::{data_root_or_default, open_db, ToolFailure, TOKEN_STDIN_MAX_BYTES};

/// token 文件大小上限(16 KiB,与 stdin 上限一致)。
pub(super) const TOKEN_FILE_MAX_BYTES: usize = TOKEN_STDIN_MAX_BYTES;

fn normalize_token(raw: &str, source: &str) -> Result<String, ToolFailure> {
    let trimmed = raw
        .trim()
        .strip_prefix('\u{feff}')
        .unwrap_or(raw.trim())
        .trim();
    if trimmed.is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("{source} 中的 token 不能为空"),
        ));
    }
    Ok(trimmed.to_string())
}

/// 从标准输入文本提取非空 token(已在拿写锁前由 read_stdin_limited 读取)。
pub(super) fn token_from_stdin(raw: &str) -> Result<String, ToolFailure> {
    normalize_token(raw, "标准输入")
}

/// 读取 `--token-file`:限制 16 KiB、拒绝目录/非 UTF-8/空 token,并去除首尾空白。
pub(super) fn token_from_file(path: &str) -> Result<String, ToolFailure> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        ToolFailure::new("invalid_arguments", "读取 --token-file 失败")
            .with_detail(error.to_string())
    })?;
    if !metadata.is_file() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "--token-file 必须指向普通文件（不支持目录或设备文件）",
        ));
    }
    if metadata.len() > TOKEN_FILE_MAX_BYTES as u64 {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("token 文件超过 {TOKEN_FILE_MAX_BYTES} 字节上限"),
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| {
        ToolFailure::new("invalid_arguments", "读取 --token-file 失败")
            .with_detail(error.to_string())
    })?;
    if bytes.len() > TOKEN_FILE_MAX_BYTES {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("token 文件超过 {TOKEN_FILE_MAX_BYTES} 字节上限"),
        ));
    }
    let text = std::str::from_utf8(&bytes).map_err(|error| {
        ToolFailure::new("invalid_arguments", "token 文件必须是合法 UTF-8")
            .with_detail(error.to_string())
    })?;
    normalize_token(text, "token 文件")
}

pub(super) fn list_accounts_impl(data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    let accounts = account::list_accounts(&conn)
        .map_err(|error| ToolFailure::from_app("查询 Git 账号失败", error))?;
    Ok(json!({ "accounts": accounts }))
}

/// 绑定账号:先调平台 API 验证 token,成功才落库。
pub(super) async fn add_account_impl(
    provider: &str,
    label: &str,
    base_url: Option<&str>,
    token: &str,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let account = account::add_account(&db, provider, label, base_url, token)
        .await
        .map_err(|error| ToolFailure::from_app("添加 Git 账号失败", error))?;
    Ok(json!(account))
}

/// 更新账号;--token 缺省表示保留原 token,token 或实例地址变化时重新验证。
pub(super) async fn update_account_impl(
    id: i64,
    label: &str,
    base_url: Option<&str>,
    token: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let account = account::update_account(&db, id, label, base_url, token)
        .await
        .map_err(|error| ToolFailure::from_app("更新 Git 账号失败", error))?;
    Ok(json!(account))
}

/// 查询远端仓库列表:复用 GUI `list_account_repos` 核心,输出前按 owner 过滤并分页;
/// 输出结构为 `RemoteRepo`(无 token 明文)。
pub(super) async fn list_account_repos_impl(
    account_id: i64,
    owner: Option<&str>,
    limit: u32,
    page: u32,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let repos = account::list_account_repos_core(&db, account_id)
        .await
        .map_err(|error| {
            ToolFailure::new(error.code().to_string(), "查询远端仓库失败")
                .with_detail(error.to_string())
        })?;
    let (total, slice) = account::filter_and_paginate_repos(repos, owner, page, limit);
    Ok(json!({
        "account": account_id,
        "total": total,
        "page": page.max(1),
        "limit": limit.clamp(1, 1000),
        "repos": slice,
    }))
}

/// 只读探测 gh / glab 安装与登录状态及虚拟账号开关。
pub(super) async fn account_cli_status_impl(
    provider: Option<&str>,
    data_root: Option<&Path>,
) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    Ok(account::cli_tool_status(&data_root, provider).await)
}

pub(super) fn remove_account_impl(id: i64, data_root: Option<&Path>) -> Result<Value, ToolFailure> {
    let data_root = data_root_or_default(data_root)?;
    let db = open_db(&data_root)?;
    let conn = db.0.lock().unwrap();
    account::remove_account(&conn, id)
        .map_err(|error| ToolFailure::from_app("删除 Git 账号失败", error))?;
    Ok(json!({ "id": id, "deleted": true }))
}
