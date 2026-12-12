//! 项目服务注册表:跨进程共享、落盘的 service 状态与日志。
//!
//! 设计要点(见 CLI.md「service」):
//! - 服务以 `项目路径 + name` 为 key,id 一次性分配并持久化,重启/退出后不变;
//! - 状态机 Starting / Running / Exited / Stopped / SpawnFailed,每次启动 generation+1,
//!   旧 runner 的迟到写入按 generation 丢弃;
//! - 每个服务一份 append-only 日志,重启/停止只追加分隔标记,不删除旧输出;
//! - 跨进程读改写由 `service/registry.lock` 串行化,写入用原子替换。

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use chrono::TimeZone;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult, ErrorCode};
use crate::path_util::clean_str;
use crate::time_util::now_ts;

const REGISTRY_VERSION: u32 = 1;
/// 单服务命令历史上限(每次启动/重启一条,按时间保留最近 N 条)
pub(super) const MAX_HISTORY: usize = 50;
const REGISTRY_FILE: &str = "registry.json";
const LOCK_FILE: &str = "registry.lock";
const LOGS_DIR: &str = "logs";
const RUNS_DIR: &str = "runs";
/// 读取日志时单次最多返回的字节数(避免把整份日志拉进 IPC/上下文)
pub const LOG_READ_MAX_BYTES: usize = 256 * 1024;
/// tail 模式最多回看的原始字节数
const LOG_TAIL_WINDOW: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    /// runner 已拉起,命令进程尚未确认(通常几十毫秒)
    Starting,
    Running,
    Exited,
    Stopped,
    SpawnFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceHistoryRecord {
    pub generation: u64,
    pub command: String,
    pub cwd: String,
    /// 触发来源:cli / tool / gui / restart
    pub source: String,
    pub started_at: i64,
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceEntry {
    pub id: u64,
    pub name: String,
    pub project_id: i64,
    pub project_path: String,
    pub project_name: String,
    pub command: String,
    pub cwd: String,
    pub label: String,
    #[serde(default)]
    pub shell: Option<String>,
    /// 是否由 PTY runner 启动(新服务为 true;旧版本服务为 false,前端退化为只读日志)
    #[serde(default)]
    pub pty: bool,
    pub status: ServiceStatus,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub runner_pid: Option<u32>,
    pub generation: u64,
    #[serde(default)]
    pub restarts: u64,
    #[serde(default)]
    pub exit_code: Option<i32>,
    pub started_at: i64,
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub last_restart_at: Option<i64>,
    /// 日志绝对路径(创建服务时按当时数据根生成)
    pub log_path: String,
    #[serde(default)]
    pub history: Vec<ServiceHistoryRecord>,
}

impl ServiceEntry {
    pub(super) fn new(id: u64, spec: &super::ServiceSpec, log_path: String) -> Self {
        Self {
            id,
            name: spec.name.clone(),
            project_id: spec.project_id,
            project_path: spec.project_path.clone(),
            project_name: spec.project_name.clone(),
            command: spec.command.clone(),
            cwd: spec.cwd.clone(),
            label: if spec.label.trim().is_empty() {
                spec.name.clone()
            } else {
                spec.label.clone()
            },
            shell: spec.shell.clone(),
            pty: false,
            status: ServiceStatus::Starting,
            pid: None,
            runner_pid: None,
            generation: 0,
            restarts: 0,
            exit_code: None,
            started_at: now_ts(),
            finished_at: None,
            last_restart_at: None,
            log_path,
            history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceLogs {
    pub id: u64,
    /// 本次返回的文本(已剥离 ANSI / 控制字符,换行统一为 \n)
    pub content: String,
    /// 本次内容在日志文件中的起始字节偏移
    pub offset: u64,
    /// 下次续读应传入的偏移(文件当前尾部)
    pub next_offset: u64,
    pub total_bytes: u64,
    /// 是否还有更早/更多未返回的内容
    pub truncated: bool,
}

/// PTY 附加读取:content 为原始字节的 base64(保留 ANSI/UTF-8 分片),
/// 由前端解码为 Uint8Array 后写入 xterm;CLI 的 logs 仍返回清洗文本。
#[derive(Debug, Clone, Serialize)]
pub struct ServicePtyOutput {
    pub id: u64,
    pub content: String,
    /// 本次内容在日志文件中的起始字节偏移
    pub offset: u64,
    pub next_offset: u64,
    pub total_bytes: u64,
    /// 是否还有更多未返回内容
    pub truncated: bool,
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Registry {
    version: u32,
    next_id: u64,
    pub(super) services: BTreeMap<String, ServiceEntry>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: REGISTRY_VERSION,
            next_id: 1,
            services: BTreeMap::new(),
        }
    }
}

impl Registry {
    /// 服务 key:项目路径归一 + 服务名;同项目同名永远映射同一 id。
    pub(super) fn key(project_path: &str, name: &str) -> String {
        format!("{}|{}", clean_str(project_path), name.trim())
    }

    pub(super) fn find_by_id(&self, id: u64) -> Option<&ServiceEntry> {
        self.services.values().find(|entry| entry.id == id)
    }

    pub(super) fn find_by_id_mut(&mut self, id: u64) -> Option<&mut ServiceEntry> {
        self.services.values_mut().find(|entry| entry.id == id)
    }

    pub(super) fn find_key_by_id(&self, id: u64) -> Option<String> {
        self.services
            .iter()
            .find(|(_, entry)| entry.id == id)
            .map(|(key, _)| key.clone())
    }

    pub(super) fn allocate_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// 校正进程已消失但状态仍停留在运行中的条目(应用崩溃/runner 被强杀)。
    pub(super) fn reconcile_all(&mut self) {
        for entry in self.services.values_mut() {
            reconcile_entry(entry);
        }
    }
}

fn reconcile_entry(entry: &mut ServiceEntry) {
    if !matches!(
        entry.status,
        ServiceStatus::Starting | ServiceStatus::Running
    ) {
        return;
    }
    let child_alive = entry.pid.is_some_and(super::process::pid_alive);
    let runner_alive = entry.runner_pid.is_some_and(super::process::pid_alive);
    if child_alive {
        if entry.status == ServiceStatus::Starting && entry.pid.is_some() {
            entry.status = ServiceStatus::Running;
        }
        return;
    }
    if entry.pid.is_none() && runner_alive {
        // runner 还活着但尚未写出子进程 pid,保持 Starting
        return;
    }
    // 子进程已退出(runner 可能在收尾或也已不在):先按 Exited 呈现,
    // runner 存活时会补写退出码与 finished_at。
    entry.status = ServiceStatus::Exited;
    let now = now_ts();
    entry.finished_at = Some(now);
    entry.pid = None;
    entry.runner_pid = None;
    finish_history(entry, now, None);
}

/// 给当前 generation 的未完成历史记录补结束时间/退出码。
pub(super) fn finish_history(entry: &mut ServiceEntry, finished_at: i64, exit_code: Option<i32>) {
    for record in entry.history.iter_mut().rev() {
        if record.generation == entry.generation && record.finished_at.is_none() {
            record.finished_at = Some(finished_at);
            record.exit_code = exit_code;
            return;
        }
    }
}

/// 服务根目录(<数据根>/service)。
pub(super) fn service_root(data_root: &Path) -> PathBuf {
    data_root.join("service")
}

pub(super) fn log_file_path(data_root: &Path, id: u64) -> PathBuf {
    service_root(data_root)
        .join(LOGS_DIR)
        .join(format!("{id}.log"))
}

fn registry_path(data_root: &Path) -> PathBuf {
    service_root(data_root).join(REGISTRY_FILE)
}

fn lock_path(data_root: &Path) -> PathBuf {
    service_root(data_root).join(LOCK_FILE)
}

pub(super) fn runs_dir(data_root: &Path) -> PathBuf {
    service_root(data_root).join(RUNS_DIR)
}

/// 当前 generation 的 PTY 输入队列文件;runner 轮询追加内容并写入 PTY。
pub(super) fn input_file_path(data_root: &Path, id: u64, generation: u64) -> PathBuf {
    runs_dir(data_root).join(format!("{id}.input.{generation}"))
}

/// 当前 generation 的终端尺寸文件(内容 `cols rows`,由 GUI fit 后写入)。
pub(super) fn size_file_path(data_root: &Path, id: u64, generation: u64) -> PathBuf {
    runs_dir(data_root).join(format!("{id}.size.{generation}"))
}

/// 只读加载注册表(依赖原子替换:并发写时要么读到旧文件、要么读到新文件)。
pub(super) fn load(data_root: &Path) -> AppResult<Registry> {
    let path = registry_path(data_root);
    let raw = match fs::read(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Registry::default())
        }
        Err(error) => return Err(error.into()),
    };
    match serde_json::from_slice::<Registry>(&raw) {
        Ok(mut registry) => {
            if registry.version != REGISTRY_VERSION {
                // 版本不等时按空表处理,避免旧结构阻塞新版本;旧文件另存备查
                backup_registry(&path, "version");
                return Ok(Registry::default());
            }
            if registry.next_id == 0 {
                registry.next_id = registry
                    .services
                    .values()
                    .map(|entry| entry.id)
                    .max()
                    .unwrap_or(0)
                    + 1;
            }
            Ok(registry)
        }
        Err(_) => {
            backup_registry(&path, "corrupt");
            Ok(Registry::default())
        }
    }
}

fn backup_registry(path: &Path, reason: &str) {
    let backup = path.with_extension(format!("{reason}-{}.json", now_ts()));
    let _ = fs::rename(path, backup);
}

fn save(data_root: &Path, registry: &Registry) -> AppResult<()> {
    let body = serde_json::to_vec_pretty(registry).map_err(|error| {
        AppError::coded(ErrorCode::IoError, format!("序列化服务注册表失败: {error}"))
    })?;
    fs::create_dir_all(service_root(data_root))?;
    crate::data_sync::atomic_write(&registry_path(data_root), &body)?;
    Ok(())
}

/// 串行化读改写:整个过程持跨进程文件锁,结束后无论成功失败都落盘(保留中间状态)。
pub(super) fn with_registry<T>(
    data_root: &Path,
    op: impl FnOnce(&mut Registry) -> AppResult<T>,
) -> AppResult<T> {
    fs::create_dir_all(service_root(data_root))?;
    let _guard = crate::data_sync::lock_file(&lock_path(data_root)).map_err(|error| {
        AppError::coded(ErrorCode::IoError, format!("服务注册表加锁失败: {error}"))
    })?;
    let mut registry = load(data_root)?;
    let result = op(&mut registry);
    let saved = save(data_root, &registry);
    match (result, saved) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
    }
}

pub(super) fn append_log(data_root: &Path, id: u64, text: &str) {
    let path = log_file_path(data_root, id);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
        let _ = file.flush();
    }
}

/// 日志标记行统一时间格式(本地时区,便于用户对照)。
pub(super) fn log_marker_at(ts: i64) -> String {
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|value| value.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| ts.to_string())
}

pub(super) fn read_logs(
    _data_root: &Path,
    id: u64,
    log_path: &str,
    tail: Option<usize>,
    offset: Option<u64>,
    max_bytes: usize,
) -> AppResult<ServiceLogs> {
    let path = PathBuf::from(log_path);
    let total_bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    if total_bytes == 0 {
        return Ok(ServiceLogs {
            id,
            content: String::new(),
            offset: 0,
            next_offset: 0,
            total_bytes: 0,
            truncated: false,
        });
    }
    let max_bytes = max_bytes.clamp(1024, LOG_READ_MAX_BYTES);
    let mut file = fs::File::open(&path)?;
    let (start, length, text, truncated) = if let Some(tail) = tail {
        let tail = tail.clamp(1, 5000) as u64;
        let window = LOG_TAIL_WINDOW.min(total_bytes);
        let window_start = total_bytes - window;
        file.seek(SeekFrom::Start(window_start))?;
        let mut window_bytes = Vec::new();
        file.read_to_end(&mut window_bytes)?;
        // 按原始字节切行:即使输出含非 UTF-8 字节,start/length 仍与文件偏移一致
        let lines: Vec<&[u8]> = window_bytes
            .split_inclusive(|byte| *byte == b'\n')
            .collect();
        let keep = lines.len().min(tail as usize);
        let slice: Vec<u8> = lines[lines.len() - keep..].concat();
        let start = total_bytes.saturating_sub(slice.len() as u64);
        (
            start,
            slice.len() as u64,
            String::from_utf8_lossy(&slice).into_owned(),
            start > 0 || keep < lines.len(),
        )
    } else {
        let offset = offset.unwrap_or(0).min(total_bytes);
        let length = (total_bytes - offset).min(max_bytes as u64);
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0u8; length as usize];
        file.read_exact(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (offset, length, text, offset + length < total_bytes)
    };
    let content = clean_log_text(&text);
    Ok(ServiceLogs {
        id,
        content,
        offset: start,
        next_offset: start + length,
        total_bytes,
        truncated,
    })
}

/// 读取 PTY 原始输出(不清洗 ANSI),供 xterm 附加/续读。
pub(super) fn read_pty_output(
    id: u64,
    log_path: &str,
    offset: Option<u64>,
    max_bytes: usize,
    running: bool,
) -> AppResult<ServicePtyOutput> {
    let path = PathBuf::from(log_path);
    let total_bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let max_bytes = max_bytes.clamp(1024, LOG_READ_MAX_BYTES);
    if total_bytes == 0 {
        return Ok(ServicePtyOutput {
            id,
            content: String::new(),
            offset: 0,
            next_offset: 0,
            total_bytes: 0,
            truncated: false,
            running,
        });
    }
    let mut file = fs::File::open(&path)?;
    let start = match offset {
        // 首次附加回放最近一段,避免把整份日志灌进 xterm
        None => total_bytes.saturating_sub(LOG_READ_MAX_BYTES as u64),
        Some(offset) => offset.min(total_bytes),
    };
    let length = (total_bytes - start).min(max_bytes as u64);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0u8; length as usize];
    file.read_exact(&mut bytes)?;
    let next_offset = start + length;
    Ok(ServicePtyOutput {
        id,
        content: base64::engine::general_purpose::STANDARD.encode(&bytes),
        offset: start,
        next_offset,
        total_bytes,
        truncated: next_offset < total_bytes,
        running,
    })
}

/// 日志回放清洗:剥离 ANSI/控制字符,CRLF 归一为 LF,保留 tab。
fn clean_log_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                // OSC(窗口标题等):ESC ] ... BEL 或 ESC \\,整段丢弃
                Some(']') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\x07' {
                            break;
                        }
                    }
                }
                _ => {
                    let _ = chars.next();
                }
            },
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\n' | '\t' => out.push(ch),
            value if value.is_control() => {}
            value => out.push(value),
        }
    }
    out
}

/// 持锁直到调用方的 SQLite 事务提交。只改当前路径，不改历史、日志、id 或 generation。
pub(crate) fn relocate_project<T>(
    root: &Path,
    project_id: i64,
    source: &Path,
    target: &Path,
    commit: impl FnOnce() -> AppResult<T>,
) -> AppResult<T> {
    let _guard = crate::data_sync::lock_file(&lock_path(root))?;
    let original = load(root)?;
    if !original
        .services
        .values()
        .any(|e| e.project_id == project_id)
    {
        return commit();
    }
    let target = target.canonicalize()?;
    let project_path = clean_str(&target.to_string_lossy());
    let mut next = original.clone();
    next.reconcile_all();
    for (old_key, entry) in &original.services {
        if entry.project_id != project_id {
            continue;
        }
        // 预检到实际提交之间服务仍可能被另一个进程启动，持锁再确认。
        if super::is_active(&next.services[old_key]) {
            return Err(AppError::coded(ErrorCode::MoveServiceActive, &entry.name));
        }
        // 同一项目 ID 也可在其他 worktree 下启动服务，不得将它们合并到主目录。
        if !super::same_path(&source.to_string_lossy(), &entry.project_path) {
            continue;
        }
        next.services.remove(old_key);
        let relative = Path::new(&entry.cwd)
            .strip_prefix(&entry.project_path)
            .map_err(|_| AppError::coded(ErrorCode::InvalidPath, &entry.cwd))?;
        let mut moved = entry.clone();
        moved.cwd = clean_str(&target.join(relative).to_string_lossy());
        moved.project_path = project_path.clone();
        let key = Registry::key(&project_path, &entry.name);
        if next.services.insert(key, moved).is_some() {
            return Err(AppError::coded(
                ErrorCode::ProjectPathConflict,
                &project_path,
            ));
        }
    }
    save(root, &next)?;
    let result = commit();
    if let Err(error) = &result {
        save(root, &original).map_err(|rollback| {
            AppError::coded(
                ErrorCode::MoveRollbackFailed,
                format!("{}: {rollback} ({error})", registry_path(root).display()),
            )
        })?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "repomeow-service-registry-{label}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn registry_roundtrip_preserves_ids() {
        let root = temp_root("roundtrip");
        let mut registry = Registry::default();
        let id = registry.allocate_id();
        assert_eq!(id, 1);
        let spec = super::super::ServiceSpec {
            project_id: 7,
            project_path: "D:/demo".into(),
            project_name: "demo".into(),
            name: "dev".into(),
            command: "pnpm dev".into(),
            cwd: "D:/demo".into(),
            label: String::new(),
            shell: None,
            source: "cli".into(),
            replace: false,
        };
        registry.services.insert(
            Registry::key(&spec.project_path, &spec.name),
            ServiceEntry::new(
                id,
                &spec,
                log_file_path(&root, id).to_string_lossy().into_owned(),
            ),
        );
        save(&root, &registry).unwrap();
        let loaded = load(&root).unwrap();
        assert_eq!(loaded.next_id, 2);
        assert_eq!(loaded.services.len(), 1);
        assert_eq!(loaded.services.values().next().unwrap().id, 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_registry_is_empty() {
        let root = temp_root("missing");
        let registry = load(&root).unwrap();
        assert!(registry.services.is_empty());
        assert_eq!(registry.next_id, 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_registry_is_backed_up_and_reset() {
        let root = temp_root("corrupt");
        fs::create_dir_all(service_root(&root)).unwrap();
        fs::write(registry_path(&root), b"{ not json").unwrap();
        let registry = load(&root).unwrap();
        assert!(registry.services.is_empty());
        let backups = fs::read_dir(service_root(&root))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("corrupt"))
            .count();
        assert_eq!(backups, 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn clean_log_text_strips_ansi_and_normalizes_newlines() {
        let input = "\x1b[32mgreen\x1b[0m\r\nnext\rline\x07";
        assert_eq!(clean_log_text(input), "green\nnext\nline");
        // ConPTY/程序设置的窗口标题(OSC ... BEL)不能残留在日志里
        assert_eq!(clean_log_text("\x1b]0;C:\\pwsh.EXE\x07PROMPT:"), "PROMPT:");
    }

    #[test]
    fn read_logs_supports_tail_and_offset() {
        let root = temp_root("logs");
        let id = 3;
        let path = log_file_path(&root, id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "line1\nline2\nline3\n").unwrap();
        let tail = read_logs(
            &root,
            id,
            &path.to_string_lossy(),
            Some(2),
            None,
            LOG_READ_MAX_BYTES,
        )
        .unwrap();
        assert_eq!(tail.content, "line2\nline3\n");
        assert!(tail.truncated);
        let offset = read_logs(
            &root,
            id,
            &path.to_string_lossy(),
            None,
            Some(6),
            LOG_READ_MAX_BYTES,
        )
        .unwrap();
        assert_eq!(offset.content, "line2\nline3\n");
        assert_eq!(offset.offset, 6);
        assert!(!offset.truncated);
        let _ = fs::remove_dir_all(root);
    }
}
