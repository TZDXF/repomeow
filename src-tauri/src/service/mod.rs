//! 项目服务(service):跨会话共享、可持久化、由 PTY 托管的长驻命令。
//!
//! 与内嵌终端 Tab 共用同一注册表:
//! - 身份稳定:key = 项目路径 + name,id 落盘,重启/桌面退出/id 都不变;
//! - 跨会话共享:harness 工具、CLI、GUI 都走同一注册表,同 name 只起一份;
//! - 无头运行:runner 以隐藏/独立进程组启动,CLI 不依赖桌面进程与主窗口;
//! - PTY 交互:runner 用 portable-pty 托管命令,GUI 附加 xterm 直接输入,CLI 经
//!   输入队列写入;PTY 输出由 runner 内存持有;
//! - 输出限额:每代独立的 2 MiB 环形缓冲区;
//! - 重启可见:generation / restarts / last_restart_at / exit_code + 历史命令记录。
//!
//! 本模块不依赖 Tauri;桌面命令、CLI、chat 工具共用。

mod output;
mod process;
mod registry;
mod runner;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::path_util::clean_str;
use crate::time_util::now_ts;

pub(crate) use registry::relocate_project;
use registry::Registry;
pub use registry::{
    ServiceEntry, ServiceHistoryRecord, ServiceLogs, ServicePtyOutput, ServiceStatus,
    LOG_READ_MAX_BYTES,
};
#[cfg(test)]
pub(crate) use runner::QueryReader;
pub use runner::RUNNER_ARG;

/// 一次 ensure/restart 的完整参数。命令文本允许任意 shell 文本(项目必须已登记)。
#[derive(Debug, Clone)]
pub struct ServiceSpec {
    pub project_id: i64,
    pub project_path: String,
    pub project_name: String,
    /// 项目内共享名:同项目同 name = 同一服务(与命令原文无关)
    pub name: String,
    pub command: String,
    /// 工作目录;空串表示项目根
    pub cwd: String,
    pub label: String,
    /// 显式 shell(cmd/powershell/gitbash/sh);None 按默认
    pub shell: Option<String>,
    pub kind: String,
    pub java_home: Option<String>,
    /// 触发来源:cli / tool / gui / restart
    pub source: String,
    /// 同名服务运行中且命令/目录不同时,是否允许替换(默认返回 service_conflict)
    pub replace: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceEnsureResult {
    pub session: ServiceEntry,
    pub created: bool,
    /// 已存在且正在运行,本次未重启
    pub reused: bool,
    /// 已存在但本次重新拉起(含退出后自动恢复)
    pub restarted: bool,
}

fn not_found(id: u64) -> AppError {
    AppError::coded(ErrorCode::ServiceNotFound, id.to_string())
}

pub(crate) fn is_active(entry: &ServiceEntry) -> bool {
    matches!(
        entry.status,
        ServiceStatus::Starting | ServiceStatus::Running
    )
}

fn same_path(left: &str, right: &str) -> bool {
    let left = clean_str(left);
    let right = clean_str(right);
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

/// Derive subpackage identities relative to the workspace, not the installation path.
pub(crate) fn command_name(project: &str, cwd: &str, name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let root = Path::new(project);
    let dir = Path::new(cwd);
    let relative = dir.strip_prefix(root).unwrap_or(dir);
    let key = crate::path_util::repo_relative_str(&relative.to_string_lossy());
    if key.is_empty() || key == "." {
        name.into()
    } else {
        format!("{key}:{name}")
    }
}

fn same_spec(entry: &ServiceEntry, spec: &ServiceSpec) -> bool {
    entry.command == spec.command.trim()
        && same_path(&entry.cwd, &spec.cwd)
        && entry.java_home == spec.java_home
        && (entry.kind == "shell") == (spec.kind == "shell")
}

fn spec_from_entry(entry: &ServiceEntry, source: &str) -> ServiceSpec {
    ServiceSpec {
        project_id: entry.project_id,
        project_path: entry.project_path.clone(),
        project_name: entry.project_name.clone(),
        name: entry.name.clone(),
        command: entry.command.clone(),
        cwd: entry.cwd.clone(),
        label: entry.label.clone(),
        shell: entry.shell.clone(),
        kind: entry.kind.clone(),
        java_home: entry.java_home.clone(),
        source: source.to_string(),
        replace: true,
    }
}

fn validate_spec(mut spec: ServiceSpec) -> AppResult<ServiceSpec> {
    spec.name = spec.name.trim().to_string();
    if spec.name.is_empty() {
        return Err(AppError::coded(ErrorCode::ServiceNameRequired, ""));
    }
    spec.command = spec.command.trim().to_string();
    if spec.command.is_empty() {
        return Err(AppError::coded(ErrorCode::ServiceCommandRequired, ""));
    }
    let project = Path::new(spec.project_path.trim());
    if !project.is_dir() {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            spec.project_path.clone(),
        ));
    }
    let project = project.canonicalize().map_err(|error| {
        AppError::coded(
            ErrorCode::InvalidPath,
            format!("{}: {error}", spec.project_path),
        )
    })?;
    let cwd = PathBuf::from(spec.cwd.trim());
    let cwd = if cwd.as_os_str().is_empty() {
        project.clone()
    } else if cwd.is_absolute() {
        cwd
    } else {
        project.join(cwd)
    };
    let cwd = cwd.canonicalize().map_err(|error| {
        AppError::coded(
            ErrorCode::InvalidPath,
            format!("{}: {error}", cwd.display()),
        )
    })?;
    if !cwd.starts_with(&project) || !cwd.is_dir() {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            cwd.to_string_lossy().into_owned(),
        ));
    }
    spec.project_path = clean_str(&project.to_string_lossy());
    spec.cwd = clean_str(&cwd.to_string_lossy());
    spec.label = if spec.label.trim().is_empty() {
        spec.name.clone()
    } else {
        spec.label.trim().to_string()
    };
    Ok(spec)
}

/// Agent 允许在项目的其他 Git 工作区运行服务，但不能把任意子目录当成工作区。
fn related_worktree(main: &Path, candidate: &Path) -> bool {
    fn common_dir(root: &Path) -> Option<PathBuf> {
        let repo = git2::Repository::open(root).ok()?;
        if repo.workdir()?.canonicalize().ok()? != root.canonicalize().ok()? {
            return None;
        }
        repo.commondir().canonicalize().ok()
    }
    common_dir(main).is_some_and(|common| common_dir(candidate).as_ref() == Some(&common))
}

pub(crate) fn check_project_idle(root: &Path, id: i64) -> AppResult<()> {
    if let Some(entry) = list(root, Some(id))?.iter().find(|entry| is_active(entry)) {
        return Err(AppError::coded(ErrorCode::MoveServiceActive, &entry.name));
    }
    Ok(())
}

/// 注册表可能来自旧版本或过期的项目页。持注册表锁再核实数据库，不在停止后才发现路径变化。
fn verify_project(root: &Path, spec: &ServiceSpec) -> AppResult<()> {
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    let db =
        Connection::open_with_flags(root.join("projects.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let registered: String = db
        .query_row(
            "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
            [spec.project_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::coded(ErrorCode::ProjectNotFound, spec.project_id.to_string()))?;
    let path = Path::new(&registered);
    if !path.is_absolute()
        || (!same_path(&path.canonicalize()?.to_string_lossy(), &spec.project_path)
            && !related_worktree(path, Path::new(&spec.project_path)))
    {
        return Err(AppError::coded(ErrorCode::ProjectPathConflict, registered));
    }
    Ok(())
}

/// 同项目同 name 的服务:运行中则复用,退出/停止则沿用原 id 重启,不存在则创建。
pub fn ensure(data_root: &Path, spec: ServiceSpec) -> AppResult<ServiceEnsureResult> {
    let spec = validate_spec(spec)?;
    let requested_key = Registry::key(&spec.project_path, &spec.name);
    let (entry, created, reused, restarted, generation) =
        registry::with_registry(data_root, |registry| {
            verify_project(data_root, &spec)?;
            registry.reconcile_all();
            // A desktop card may target an already named CLI service. Never alias
            // interactive shells or replace a different command under an explicit name.
            let key = if (spec.source == "gui" || matches!(spec.kind.as_str(), "npm" | "custom"))
                && spec.kind != "shell"
                && !registry.services.get(&requested_key).is_some_and(is_active)
            {
                registry
                    .services
                    .iter()
                    .find(|(_, e)| {
                        e.project_id == spec.project_id
                            && same_path(&e.project_path, &spec.project_path)
                            && is_active(e)
                            && (spec.source == "gui" || e.kind == spec.kind)
                            && same_spec(e, &spec)
                    })
                    .map(|(key, _)| key.clone())
                    .unwrap_or(requested_key)
            } else {
                requested_key
            };
            let mut created = false;
            let mut reused = false;
            let mut restarted = false;
            if !registry.services.contains_key(&key) {
                let id = registry.allocate_id();
                let log_path = String::new();
                registry
                    .services
                    .insert(key.clone(), ServiceEntry::new(id, &spec, log_path));
                created = true;
                start_locked(data_root, registry, &key, &spec, true)?;
            } else {
                let (active, same) = {
                    let entry = registry.services.get(&key).expect("key exists");
                    if entry.project_id != spec.project_id {
                        return Err(AppError::coded(ErrorCode::ServiceConflict, &spec.name));
                    }
                    (is_active(entry), same_spec(entry, &spec))
                };
                if active {
                    if same {
                        reused = true;
                    } else {
                        if !spec.replace {
                            let existing = registry.services.get(&key).expect("key exists");
                            return Err(AppError::coded(
                                ErrorCode::ServiceConflict,
                                format!(
                                    "{}: 运行中命令为 {} (cwd {})",
                                    spec.name, existing.command, existing.cwd
                                ),
                            ));
                        }
                        {
                            let entry = registry.services.get(&key).expect("key exists");
                            process::kill_service_tree(entry.runner_pid, entry.pid);
                        }
                        restarted = true;
                        start_locked(data_root, registry, &key, &spec, false)?;
                    }
                } else {
                    restarted = true;
                    start_locked(data_root, registry, &key, &spec, false)?;
                }
            }
            let entry = registry.services.get(&key).expect("key exists").clone();
            let generation = entry.generation;
            Ok((entry, created, reused, restarted, generation))
        })?;
    let session = if reused || entry.status == ServiceStatus::SpawnFailed {
        entry
    } else {
        wait_started(data_root, entry.id, generation, Duration::from_millis(5000))
    };
    Ok(ServiceEnsureResult {
        session,
        created,
        reused,
        restarted,
    })
}

/// 全部服务(运行中优先,其余按启动时间倒序)。
pub fn list(data_root: &Path, project_id: Option<i64>) -> AppResult<Vec<ServiceEntry>> {
    let mut registry = registry::load(data_root)?;
    registry.reconcile_all();
    let mut entries: Vec<ServiceEntry> = registry
        .services
        .values()
        .filter(|entry| project_id.is_none_or(|id| entry.project_id == id))
        .cloned()
        .collect();
    entries.sort_by(|left, right| {
        (right.status == ServiceStatus::Running)
            .cmp(&(left.status == ServiceStatus::Running))
            .then(right.started_at.cmp(&left.started_at))
            .then(left.id.cmp(&right.id))
    });
    Ok(entries)
}

pub fn get(data_root: &Path, id: u64) -> AppResult<ServiceEntry> {
    let mut registry = registry::load(data_root)?;
    registry.reconcile_all();
    registry
        .find_by_id(id)
        .cloned()
        .ok_or_else(|| not_found(id))
}

/// 修改会话展示名,不影响服务身份 name 与运行状态;重启后仍沿用该名称。
pub fn rename(data_root: &Path, id: u64, label: &str) -> AppResult<ServiceEntry> {
    let label = label.trim();
    if label.is_empty() {
        return Err(AppError::coded(ErrorCode::ServiceNameRequired, ""));
    }
    registry::with_registry(data_root, |registry| {
        registry.reconcile_all();
        let key = registry.find_key_by_id(id).ok_or_else(|| not_found(id))?;
        let entry = registry
            .services
            .get_mut(&key)
            .ok_or_else(|| not_found(id))?;
        entry.label = label.to_string();
        Ok(entry.clone())
    })
}

/// 按原命令/目录重启,id 不变;generation+1,输出重新计数,历史追加一条记录。
pub fn restart(data_root: &Path, id: u64, source: &str) -> AppResult<ServiceEntry> {
    let (_, generation) = registry::with_registry(data_root, |registry| {
        registry.reconcile_all();
        let key = registry.find_key_by_id(id).ok_or_else(|| not_found(id))?;
        let entry = registry.services.get(&key).expect("key exists");
        let spec = validate_spec(spec_from_entry(entry, source))?;
        verify_project(data_root, &spec)?;
        process::kill_service_tree(entry.runner_pid, entry.pid);
        start_locked(data_root, registry, &key, &spec, false)?;
        let entry = registry.services.get(&key).expect("key exists").clone();
        let generation = entry.generation;
        Ok((entry, generation))
    })?;
    Ok(wait_started(
        data_root,
        id,
        generation,
        Duration::from_millis(5000),
    ))
}

/// 停止服务(整棵进程树);id/历史保留,再次 ensure 会沿用原 id 重启。
pub fn stop(data_root: &Path, id: u64) -> AppResult<ServiceEntry> {
    stop_generation(data_root, id, None)
}
pub(crate) fn stop_generation(
    data_root: &Path,
    id: u64,
    generation: Option<u64>,
) -> AppResult<ServiceEntry> {
    registry::with_registry(data_root, |registry| {
        registry.reconcile_all();
        let key = registry.find_key_by_id(id).ok_or_else(|| not_found(id))?;
        let active = registry.services.get(&key).map(is_active).unwrap_or(false);
        if generation.is_some_and(|g| registry.services[&key].generation != g) {
            return Err(AppError::coded(ErrorCode::ServiceConflict, id.to_string()));
        }
        if !active {
            return Ok(registry.services.get(&key).expect("key exists").clone());
        }
        {
            let entry = registry.services.get(&key).expect("key exists");
            process::kill_service_tree(entry.runner_pid, entry.pid);
            // Never report a successful stop (especially on quit) after a failed OS kill.
            let deadline = Instant::now() + Duration::from_secs(2);
            while [entry.runner_pid, entry.pid]
                .into_iter()
                .flatten()
                .any(process::pid_alive)
            {
                if Instant::now() >= deadline {
                    return Err(AppError::coded(
                        ErrorCode::IoError,
                        format!("Failed to stop service {id}"),
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let now = now_ts();
        let entry = registry.services.get_mut(&key).expect("key exists");
        // 不推进 generation:它只统计启动/重启次数;Stopped 状态本身即可让
        // 旧 runner 的回调失效(见 mark_running / mark_finished 的 Stopped 判断)。
        output::cleanup(data_root, id, entry.generation);
        entry.status = ServiceStatus::Stopped;
        entry.exit_code = None;
        entry.finished_at = Some(now);
        entry.pid = None;
        entry.runner_pid = None;
        registry::finish_history(entry, now, None);
        Ok(entry.clone())
    })
}

/// 读取日志:tail 与 offset 二选一;内容已清洗 ANSI/控制字符。
pub fn logs(
    data_root: &Path,
    id: u64,
    tail: Option<usize>,
    offset: Option<u64>,
    max_bytes: usize,
) -> AppResult<ServiceLogs> {
    let entry = get(data_root, id)?;
    if !entry.log_path.is_empty() {
        return registry::read_logs(data_root, id, &entry.log_path, tail, offset, max_bytes);
    }
    let limit = max_bytes.clamp(1024, LOG_READ_MAX_BYTES);
    let (total_bytes, mut start, bytes) = output::read(
        data_root,
        &entry,
        if tail.is_some() {
            None
        } else {
            Some(offset.unwrap_or(0))
        },
        limit,
    )?;
    let mut slice = bytes.as_slice();
    if let Some(lines) = tail {
        let skip = slice
            .split_inclusive(|b| *b == b'\n')
            .rev()
            .take(lines.clamp(1, 5000))
            .map(<[u8]>::len)
            .sum::<usize>();
        start += (slice.len() - skip) as u64;
        slice = &slice[slice.len() - skip..];
    }
    let next_offset = start + slice.len() as u64;
    Ok(ServiceLogs {
        id,
        content: registry::clean_log_text(&crate::commands::terminal::decode(slice)),
        offset: start,
        next_offset,
        total_bytes,
        truncated: start > offset.unwrap_or(0) || next_offset < total_bytes,
    })
}

pub fn history(data_root: &Path, id: u64) -> AppResult<Vec<ServiceHistoryRecord>> {
    Ok(get(data_root, id)?.history)
}

/// 向运行中的 PTY 服务写入原始输入字节(键盘序列/粘贴文本)。
pub fn input(data_root: &Path, id: u64, data: &str) -> AppResult<()> {
    let entry = get(data_root, id)?;
    if !entry.pty {
        return Err(AppError::coded(
            ErrorCode::ServiceNotInteractive,
            format!("服务 {id} 不是 PTY 服务"),
        ));
    }
    if !is_active(&entry) {
        return Err(AppError::coded(
            ErrorCode::ServiceNotInteractive,
            format!("服务 {id} 未运行"),
        ));
    }
    if entry.log_path.is_empty() {
        return Ok(output::control(
            data_root,
            &entry,
            output::Control::Input(data.as_bytes().to_vec()),
        )?);
    }
    let path = registry::input_file_path(data_root, id, entry.generation);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(data.as_bytes())?;
    file.flush()?;
    Ok(())
}

/// 更新 PTY 服务的终端尺寸;服务已退出时静默忽略。
pub fn resize(data_root: &Path, id: u64, cols: u16, rows: u16) -> AppResult<()> {
    let entry = get(data_root, id)?;
    if !entry.pty || !is_active(&entry) {
        return Ok(());
    }
    if entry.log_path.is_empty() {
        return Ok(output::control(
            data_root,
            &entry,
            output::Control::Resize(cols, rows),
        )?);
    }
    let path = registry::size_file_path(data_root, id, entry.generation);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, format!("{cols} {rows}"))?;
    Ok(())
}

/// PTY 原始输出:offset=None 时回放最近一段,否则从 offset 续读。
pub fn pty_output(
    data_root: &Path,
    id: u64,
    offset: Option<u64>,
    max_bytes: usize,
) -> AppResult<ServicePtyOutput> {
    let entry = get(data_root, id)?;
    if !entry.log_path.is_empty() {
        return registry::read_pty_output(
            id,
            entry.generation,
            &entry.log_path,
            offset,
            max_bytes,
            is_active(&entry),
        );
    }
    use base64::Engine as _;
    let (total_bytes, start, bytes) = output::read(
        data_root,
        &entry,
        offset,
        max_bytes.clamp(1024, LOG_READ_MAX_BYTES),
    )?;
    let next_offset = start + bytes.len() as u64;
    Ok(ServicePtyOutput {
        id,
        generation: entry.generation,
        content: base64::engine::general_purpose::STANDARD.encode(bytes),
        offset: start,
        next_offset,
        total_bytes,
        truncated: next_offset < total_bytes,
        running: is_active(&entry),
    })
}

/// 停止并移除某项目的全部服务(项目删除时调用);日志文件保留。
pub fn remove_for_project(data_root: &Path, project_id: i64) -> AppResult<()> {
    registry::with_registry(data_root, |registry| {
        registry.reconcile_all();
        let ids: Vec<u64> = registry
            .services
            .values()
            .filter(|entry| entry.project_id == project_id)
            .map(|entry| entry.id)
            .collect();
        for id in ids {
            let Some(key) = registry.find_key_by_id(id) else {
                continue;
            };
            {
                let entry = registry.services.get(&key).expect("key exists");
                process::kill_service_tree(entry.runner_pid, entry.pid);
            }
            if let Some(entry) = registry.services.remove(&key) {
                output::cleanup(data_root, entry.id, entry.generation);
            }
        }
        Ok(())
    })
}

/// 移除服务条目(运行中先停止);移除内存输出端点。
pub fn remove(data_root: &Path, id: u64) -> AppResult<()> {
    registry::with_registry(data_root, |registry| {
        registry.reconcile_all();
        let key = registry.find_key_by_id(id).ok_or_else(|| not_found(id))?;
        {
            let entry = registry.services.get(&key).expect("key exists");
            process::kill_service_tree(entry.runner_pid, entry.pid);
        }
        if let Some(entry) = registry.services.remove(&key) {
            output::cleanup(data_root, entry.id, entry.generation);
        }
        Ok(())
    })
}

fn start_locked(
    data_root: &Path,
    registry_file: &mut Registry,
    key: &str,
    spec: &ServiceSpec,
    first: bool,
) -> AppResult<()> {
    let now = now_ts();
    let entry = registry_file
        .services
        .get_mut(key)
        .ok_or_else(|| AppError::coded(ErrorCode::ServiceNotFound, key.to_string()))?;
    if !first {
        entry.restarts += 1;
        entry.last_restart_at = Some(now);
    }
    output::cleanup(data_root, entry.id, entry.generation);
    entry.log_path.clear();
    entry.kind = spec.kind.clone();
    entry.java_home = spec.java_home.clone();
    entry.generation += 1;
    entry.project_id = spec.project_id;
    entry.project_path = spec.project_path.clone();
    entry.project_name = spec.project_name.clone();
    entry.name = spec.name.clone();
    entry.command = spec.command.clone();
    entry.cwd = spec.cwd.clone();
    entry.label = spec.label.clone();
    entry.shell = spec.shell.clone();
    entry.pty = false;
    entry.status = ServiceStatus::Starting;
    entry.pid = None;
    entry.runner_pid = None;
    entry.exit_code = None;
    entry.finished_at = None;
    entry.started_at = now;
    entry.history.push(ServiceHistoryRecord {
        generation: entry.generation,
        command: entry.command.clone(),
        cwd: entry.cwd.clone(),
        source: spec.source.clone(),
        started_at: now,
        finished_at: None,
        exit_code: None,
    });
    if entry.history.len() > registry::MAX_HISTORY {
        entry.history.remove(0);
    }
    let (id, generation, command, cwd, shell) = (
        entry.id,
        entry.generation,
        entry.command.clone(),
        entry.cwd.clone(),
        entry.shell.clone(),
    );
    match runner::spawn_detached(data_root, id, generation, &command, &cwd, shell.as_deref()) {
        Ok(pid) => {
            entry.runner_pid = Some(pid);
            // 新 runner 统一走 PTY;GUI 据此选择可交互的 xterm 视图
            entry.pty = true;
            Ok(())
        }
        Err(error) => {
            let now = now_ts();
            entry.status = ServiceStatus::SpawnFailed;
            entry.finished_at = Some(now);
            entry.pid = None;
            entry.runner_pid = None;
            registry::finish_history(entry, now, None);
            Err(error)
        }
    }
}

fn wait_started(data_root: &Path, id: u64, generation: u64, timeout: Duration) -> ServiceEntry {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(entry) = get(data_root, id) {
            let settled = entry.generation != generation
                || matches!(
                    entry.status,
                    ServiceStatus::Running
                        | ServiceStatus::SpawnFailed
                        | ServiceStatus::Exited
                        | ServiceStatus::Stopped
                )
                || entry.pid.is_some();
            if settled || Instant::now() >= deadline {
                return entry;
            }
        } else if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    get(data_root, id).unwrap_or_else(|_| ServiceEntry {
        id,
        name: String::new(),
        project_id: 0,
        project_path: String::new(),
        project_name: String::new(),
        command: String::new(),
        cwd: String::new(),
        label: String::new(),
        shell: None,
        kind: String::new(),
        java_home: None,
        pty: false,
        status: ServiceStatus::SpawnFailed,
        pid: None,
        runner_pid: None,
        generation,
        restarts: 0,
        exit_code: None,
        started_at: now_ts(),
        finished_at: Some(now_ts()),
        last_restart_at: None,
        log_path: String::new(),
        history: Vec::new(),
    })
}

// ── runner 回调(按 generation 校验,旧 runner 的迟到写入直接丢弃)──────────

pub(super) fn service_is_current(data_root: &Path, id: u64, generation: u64) -> bool {
    registry::load(data_root)
        .ok()
        .and_then(|registry| registry.find_by_id(id).cloned())
        .is_some_and(|entry| {
            entry.generation == generation && entry.status != ServiceStatus::Stopped
        })
}

pub(super) fn mark_running(
    data_root: &Path,
    id: u64,
    generation: u64,
    pid: u32,
) -> AppResult<bool> {
    registry::with_registry(data_root, |registry| {
        let Some(entry) = registry.find_by_id_mut(id) else {
            return Ok(false);
        };
        if entry.generation != generation || entry.status == ServiceStatus::Stopped {
            return Ok(false);
        }
        entry.pid = Some(pid);
        entry.pty = true;
        entry.status = ServiceStatus::Running;
        Ok(true)
    })
}

pub(super) fn mark_spawn_failed(data_root: &Path, id: u64, generation: u64) -> AppResult<bool> {
    registry::with_registry(data_root, |registry| {
        let Some(entry) = registry.find_by_id_mut(id) else {
            return Ok(false);
        };
        if entry.generation != generation || entry.status == ServiceStatus::Stopped {
            return Ok(false);
        }
        let now = now_ts();
        entry.status = ServiceStatus::SpawnFailed;
        entry.finished_at = Some(now);
        entry.pid = None;
        entry.runner_pid = None;
        registry::finish_history(entry, now, None);
        Ok(true)
    })
}

pub(super) fn mark_finished(
    data_root: &Path,
    id: u64,
    generation: u64,
    exit_code: Option<i32>,
) -> AppResult<bool> {
    registry::with_registry(data_root, |registry| {
        let Some(entry) = registry.find_by_id_mut(id) else {
            return Ok(false);
        };
        if entry.generation != generation || entry.status == ServiceStatus::Stopped {
            return Ok(false);
        }
        let now = now_ts();
        entry.status = ServiceStatus::Exited;
        entry.exit_code = exit_code;
        entry.finished_at = Some(now);
        entry.pid = None;
        entry.runner_pid = None;
        registry::finish_history(entry, now, exit_code);
        Ok(true)
    })
}

/// CLI 隐藏子命令入口。
pub fn run_hidden_runner(spec_path: &str) -> i32 {
    runner::run(spec_path)
}

#[cfg(test)]
mod tests;

/// 测试辅助:写入一条可控的注册表会话(不启动真实 runner),返回 (id, input 队列路径, size 文件路径)。
#[cfg(test)]
pub(crate) fn seed_test_session(
    data_root: &Path,
    project_dir: &Path,
    kind: &str,
    status: ServiceStatus,
) -> (u64, PathBuf, PathBuf) {
    let name = format!("test-{kind}-{}", now_ts_nanos());
    let spec = validate_spec(ServiceSpec {
        kind: kind.to_string(),
        java_home: None,
        project_id: 7,
        project_path: project_dir.to_string_lossy().into_owned(),
        project_name: "demo".into(),
        name: name.clone(),
        command: "test-command".into(),
        cwd: String::new(),
        label: name,
        shell: None,
        source: "test".into(),
        replace: false,
    })
    .unwrap();
    registry::with_registry(data_root, |registry| {
        let id = registry.allocate_id();
        let log_path = registry::log_file_path(data_root, id)
            .to_string_lossy()
            .into_owned();
        let mut entry = ServiceEntry::new(id, &spec, log_path);
        entry.kind = kind.to_string();
        entry.pty = true;
        entry.generation = 1;
        entry.status = status;
        if status == ServiceStatus::Running {
            let pid = std::process::id();
            entry.pid = Some(pid);
            entry.runner_pid = Some(pid);
        }
        let input_path = registry::input_file_path(data_root, id, entry.generation);
        let size_path = registry::size_file_path(data_root, id, entry.generation);
        registry
            .services
            .insert(Registry::key(&spec.project_path, &spec.name), entry);
        Ok((id, input_path, size_path))
    })
    .unwrap()
}

#[cfg(test)]
fn now_ts_nanos() -> i64 {
    crate::time_util::now_ts_nanos()
}
