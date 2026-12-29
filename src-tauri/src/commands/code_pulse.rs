//! 「代码心跳」实时代码量监听：覆盖主工作区与全部本地 worktree。
//! 使用 notify 监听文件写入，短去抖后重算源码行数；每次产生增删行都生成一根
//! 以总行数（open/close）与区间毛增删（high/low）描述的 K 线，并通过事件广播给页面与悬浮窗。

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use notify::event::{EventKind, ModifyKind};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::commands::git::{list_worktrees_blocking, open_repo};
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{GitWorktree, Project};
use crate::time_util::now_ms;

pub const CODE_PULSE_EVENT: &str = "code-pulse://snapshot";

/// 悬浮窗已存在而被再次打开/聚焦时，定向发给该悬浮窗 label 以恢复监听的事件。
pub const CODE_PULSE_OPEN_EVENT: &str = "code-pulse://open-window";
/// 全局监听开关状态事件（后端为唯一事实源，广播给所有窗口同步 enabled）。
pub const CODE_PULSE_STATE_EVENT: &str = "code-pulse://monitor-state";
/// 基础桶周期：1 分钟；360 桶可保留约 6 小时连续活跃历史。
const BUCKET_PERIOD_MS: i64 = 60_000;
const MAX_CANDLES: usize = 360;
const MAX_MARKERS: usize = 160;
/// 提交/reflog 摘要详情的兜底字节上限（16 KiB，UTF-8 字符边界截断）：正常提交说明不截断，
/// 仅防几百 KB 级病态文本随快照 clone 与每次广播膨胀。
const MAX_MARKER_DETAIL_BYTES: usize = 16 * 1024;
const MAX_REFLOG_SCAN: usize = 500;
const MAX_REFLOG_MARKERS_PER_SCAN: usize = 50;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES_PER_WORKTREE: usize = 50_000;
const DEBOUNCE_QUIET: Duration = Duration::from_millis(350);
const DEBOUNCE_MAX: Duration = Duration::from_millis(1_000);
const SAFETY_SCAN_INTERVAL: Duration = Duration::from_secs(10);

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "vue", "svelte", "py", "pyw", "go", "java", "kt",
    "kts", "c", "h", "cc", "cpp", "cxx", "hpp", "cs", "php", "rb", "swift", "dart", "scala", "sh",
    "bash", "zsh", "fish", "ps1", "lua", "sql", "html", "htm", "css", "scss", "less", "sass",
    "xml", "yml", "yaml", "json", "toml",
];

const SPECIAL_CODE_FILES: &[&str] = &["dockerfile", "makefile", "cmakelists.txt"];

/// 依赖/构建产物目录不计入业务代码，也不对其文件事件做出反应。
fn is_skipped_dir_name(name: &std::ffi::OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(
            ".git"
                | ".hg"
                | ".svn"
                | "node_modules"
                | "target"
                | "dist"
                | "build"
                | ".next"
                | ".nuxt"
                | ".output"
                | "coverage"
                | ".venv"
                | "venv"
                | "__pycache__"
                | "vendor"
                | "Pods"
        )
    )
}

fn relative_has_skipped_dir(path: &Path) -> bool {
    path.components()
        .any(|part| matches!(part, Component::Normal(name) if is_skipped_dir_name(name)))
}

fn is_code_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if SPECIAL_CODE_FILES.contains(&name.to_ascii_lowercase().as_str()) {
        return true;
    }
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| CODE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn count_non_empty_lines(bytes: &[u8]) -> u64 {
    if bytes[..bytes.len().min(8_000)].contains(&0) {
        return 0;
    }
    bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| line.iter().any(|byte| !byte.is_ascii_whitespace()))
        .count() as u64
}

#[derive(Clone)]
struct WorktreeScan {
    info: GitWorktree,
    files: HashMap<String, u64>,
    total_lines: u64,
    code_files: u64,
}

fn scan_worktree(info: GitWorktree) -> WorktreeScan {
    let root = PathBuf::from(&info.path);
    let mut files = HashMap::new();
    if root.is_dir() {
        let walker = ignore::WalkBuilder::new(&root)
            .require_git(false)
            .hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .filter_entry(|entry| {
                !(entry.file_type().is_some_and(|kind| kind.is_dir())
                    && is_skipped_dir_name(entry.file_name()))
            })
            .build();
        for entry in walker.into_iter().filter_map(Result::ok) {
            if files.len() >= MAX_FILES_PER_WORKTREE {
                break;
            }
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            let path = entry.path();
            if !is_code_file(path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let lines = count_non_empty_lines(&bytes);
            let rel = crate::path_util::to_forward_slash(path.strip_prefix(&root).unwrap_or(path));
            files.insert(rel, lines);
        }
    }
    let total_lines = files.values().copied().sum();
    WorktreeScan {
        info,
        code_files: files.len() as u64,
        files,
        total_lines,
    }
}

fn collect_worktrees(root_path: &str) -> Vec<GitWorktree> {
    let mut worktrees: Vec<GitWorktree> = list_worktrees_blocking(root_path)
        .unwrap_or_default()
        .into_iter()
        .filter(|wt| !wt.missing && Path::new(&wt.path).is_dir())
        .map(|mut wt| {
            wt.path = crate::path_util::clean_str(&wt.path);
            wt
        })
        .collect();
    if worktrees.is_empty() && Path::new(root_path).is_dir() {
        worktrees.push(GitWorktree {
            path: crate::path_util::clean_str(root_path),
            branch: None,
            head: String::new(),
            is_main: true,
            detached: false,
            missing: false,
            base_branch: None,
            base_behind: None,
        });
    }
    worktrees.sort_by_key(|wt| !wt.is_main);
    worktrees.dedup_by(|a, b| a.path == b.path);
    worktrees
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseCandle {
    pub timestamp_ms: i64,
    pub open: i64,
    pub close: i64,
    pub low: i64,
    pub high: i64,
    pub added: i64,
    pub removed: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseSeries {
    pub id: String,
    pub label: String,
    pub branch: Option<String>,
    pub path: Option<String>,
    pub is_main: bool,
    pub total_lines: i64,
    pub code_files: u64,
    pub net_lines: i64,
    pub candles: Vec<CodePulseCandle>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseWorktree {
    pub path: String,
    pub branch: Option<String>,
    pub head: String,
    pub is_main: bool,
    pub total_lines: u64,
    pub code_files: u64,
    pub net_lines: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CodePulseMarkerKind {
    Commit,
    Branch,
    Merge,
    Pull,
    Rebase,
    Reset,
    Tag,
    WorktreeAdd,
    WorktreeRemove,
    Surge,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseMarker {
    pub id: String,
    pub kind: CodePulseMarkerKind,
    pub timestamp_ms: i64,
    pub detail: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseSnapshot {
    pub project_id: i64,
    pub project_name: String,
    pub root_path: String,
    pub updated_at_ms: i64,
    pub total_lines: i64,
    pub code_files: u64,
    pub net_lines: i64,
    pub session_added: i64,
    pub session_removed: i64,
    pub worktrees: Vec<CodePulseWorktree>,
    pub series: Vec<CodePulseSeries>,
    pub markers: Vec<CodePulseMarker>,
}

struct SeriesIdentity {
    id: String,
    label: String,
    branch: Option<String>,
    path: Option<String>,
    is_main: bool,
}

struct TrackedSeries {
    meta: SeriesIdentity,
    initial_total: i64,
    total_lines: i64,
    code_files: u64,
    files: HashMap<String, u64>,
    candles: Vec<CodePulseCandle>,
}

impl TrackedSeries {
    fn new(
        meta: SeriesIdentity,
        total_lines: u64,
        code_files: u64,
        files: HashMap<String, u64>,
        now: i64,
    ) -> Self {
        let total = total_lines as i64;
        Self {
            meta,
            initial_total: total,
            total_lines: total,
            code_files,
            files,
            candles: vec![CodePulseCandle {
                timestamp_ms: bucket_start_ms(now),
                open: total,
                close: total,
                low: total,
                high: total,
                added: 0,
                removed: 0,
            }],
        }
    }

    fn update(&mut self, scan: &WorktreeScan, label: String, now: i64) -> (i64, i64) {
        let (added, removed) = diff_file_lines(&self.files, &scan.files);
        self.meta.label = label;
        self.meta.branch = scan.info.branch.clone();
        self.meta.is_main = scan.info.is_main;
        self.total_lines = scan.total_lines as i64;
        self.code_files = scan.code_files;
        self.files.clone_from(&scan.files);
        if added > 0 || removed > 0 {
            let bucket_ts = bucket_start_ms(now);
            push_or_merge_candle(&mut self.candles, bucket_ts, self.total_lines, added, removed);
            trim_candles(&mut self.candles);
        }
        (added, removed)
    }

    fn to_public(&self) -> CodePulseSeries {
        CodePulseSeries {
            id: self.meta.id.clone(),
            label: self.meta.label.clone(),
            branch: self.meta.branch.clone(),
            path: self.meta.path.clone(),
            is_main: self.meta.is_main,
            total_lines: self.total_lines,
            code_files: self.code_files,
            net_lines: self.total_lines - self.initial_total,
            candles: self.candles.clone(),
        }
    }
}

fn diff_file_lines(old: &HashMap<String, u64>, new: &HashMap<String, u64>) -> (i64, i64) {
    let mut added = 0i64;
    let mut removed = 0i64;
    for (path, new_lines) in new {
        let old_lines = old.get(path).copied().unwrap_or(0);
        added += new_lines.saturating_sub(old_lines) as i64;
    }
    for (path, old_lines) in old {
        let new_lines = new.get(path).copied().unwrap_or(0);
        removed += old_lines.saturating_sub(new_lines) as i64;
    }
    (added, removed)
}

fn bucket_start_ms(timestamp_ms: i64) -> i64 {
    timestamp_ms.div_euclid(BUCKET_PERIOD_MS) * BUCKET_PERIOD_MS
}

/// 固定周期 OHLC 桶：同一桶内原地更新 close/累计增删并扩展高低极值（保留桶内瞬时高低点），跨桶才新建。
fn push_or_merge_candle(
    candles: &mut Vec<CodePulseCandle>,
    bucket_ts: i64,
    close: i64,
    added: i64,
    removed: i64,
) {
    if let Some(last) = candles.last_mut() {
        if last.timestamp_ms == bucket_ts {
            last.added += added;
            last.removed += removed;
            last.close = close;
            last.high = last.high.max(last.open + last.added).max(last.close);
            last.low = last.low.min(last.open - last.removed).min(last.close);
            return;
        }
    }
    let open = candles
        .last()
        .map(|c| c.close)
        .unwrap_or(close);
    candles.push(CodePulseCandle {
        timestamp_ms: bucket_ts,
        open,
        close,
        low: (open - removed).min(close),
        high: (open + added).max(close),
        added,
        removed,
    });
}

fn trim_candles(candles: &mut Vec<CodePulseCandle>) {
    if candles.len() > MAX_CANDLES {
        candles.drain(..candles.len() - MAX_CANDLES);
    }
}

fn worktree_label(wt: &GitWorktree) -> String {
    wt.branch.clone().unwrap_or_else(|| {
        Path::new(&wt.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| wt.path.clone())
    })
}

fn aggregate_label() -> String {
    "all".to_string()
}

#[derive(Default)]
struct SeriesStore {
    aggregate: Option<TrackedSeries>,
    worktrees: HashMap<String, TrackedSeries>,
    session_added: i64,
    session_removed: i64,
}

impl SeriesStore {
    /// 返回本次合计序列的毛新增与毛删除行数。
    /// 只对前后两次扫描都存在（按规范化 worktree path 匹配）的 worktree 逐目录 diff 求和，
    /// 新建 worktree 以其当前存量建立初始基线、移除的 worktree 直接退出基线，均不计入增删。
    fn apply(&mut self, scans: &[WorktreeScan]) -> (i64, i64) {
        self.apply_at(scans, now_ms())
    }

    fn apply_at(&mut self, scans: &[WorktreeScan], now: i64) -> (i64, i64) {
        let clean_paths: Vec<String> = scans
            .iter()
            .map(|scan| crate::path_util::clean_str(&scan.info.path))
            .collect();
        let mut aggregate_churn = (0, 0);

        if let Some(series) = self.aggregate.as_mut() {
            let mut added = 0i64;
            let mut removed = 0i64;
            for (scan, path) in scans.iter().zip(clean_paths.iter()) {
                if let Some(prev) = self.worktrees.get(path) {
                    let (a, r) = diff_file_lines(&prev.files, &scan.files);
                    added += a;
                    removed += r;
                }
            }
            let total: u64 = scans.iter().map(|s| s.total_lines).sum();
            series.total_lines = total as i64;
            series.code_files = scans.iter().map(|s| s.code_files).sum();
            if added > 0 || removed > 0 {
                // 汇总蜡烛 close 表达累计净行数口径，按 1 分钟桶原地合并，
                // 不直接写跨 worktree 的 total_lines 总和，避免集合变化导致跳空。
                let prev_close = series
                    .candles
                    .last()
                    .map(|c| c.close)
                    .unwrap_or(series.total_lines);
                let bucket_ts = bucket_start_ms(now);
                push_or_merge_candle(
                    &mut series.candles,
                    bucket_ts,
                    prev_close + added - removed,
                    added,
                    removed,
                );
                trim_candles(&mut series.candles);
            }
            self.session_added += added;
            self.session_removed += removed;
            aggregate_churn = (added, removed);
        }
        if self.aggregate.is_none() {
            let total: u64 = scans.iter().map(|s| s.total_lines).sum();
            self.aggregate = Some(TrackedSeries::new(
                SeriesIdentity {
                    id: aggregate_label(),
                    label: aggregate_label(),
                    branch: None,
                    path: None,
                    is_main: true,
                },
                total,
                scans.iter().map(|s| s.code_files).sum(),
                HashMap::new(),
                now,
            ));
        }
        let active_paths: HashSet<&str> = clean_paths.iter().map(String::as_str).collect();
        self.worktrees
            .retain(|path, _| active_paths.contains(path.as_str()));
        for (scan, path) in scans.iter().zip(clean_paths.iter()) {
            let label = worktree_label(&scan.info);
            if let Some(series) = self.worktrees.get_mut(path) {
                series.update(scan, label, now);
            } else {
                self.worktrees.insert(
                    path.clone(),
                    TrackedSeries::new(
                        SeriesIdentity {
                            id: path.clone(),
                            label,
                            branch: scan.info.branch.clone(),
                            path: Some(path.clone()),
                            is_main: scan.info.is_main,
                        },
                        scan.total_lines,
                        scan.code_files,
                        scan.files.clone(),
                        now,
                    ),
                );
            }
        }
        aggregate_churn
    }

    fn snapshot(&self) -> Vec<CodePulseSeries> {
        let mut series = Vec::with_capacity(self.worktrees.len() + 1);
        if let Some(aggregate) = &self.aggregate {
            let mut public = aggregate.to_public();
            // 汇总 net_lines 与顶层 snapshot.net_lines 统一为会话净变化口径；蜡烛 open/close 仍只描述当前保留窗口的开收盘。
            public.net_lines = self.session_added - self.session_removed;
            series.push(public);
        }
        let mut worktrees: Vec<&TrackedSeries> = self.worktrees.values().collect();
        worktrees.sort_by(|a, b| {
            b.meta
                .is_main
                .cmp(&a.meta.is_main)
                .then_with(|| a.meta.label.cmp(&b.meta.label))
        });
        series.extend(worktrees.into_iter().map(TrackedSeries::to_public));
        series
    }
}

struct PulseData {
    project_id: i64,
    project_name: String,
    root_path: String,
    store: SeriesStore,
    snapshot: CodePulseSnapshot,
    markers: Vec<CodePulseMarker>,
    /// worktree path -> 当前已消费的最新 HEAD reflog 指纹（空串表示当时尚无记录）。
    reflog_tips: HashMap<String, String>,
    tags: HashMap<String, String>,
    worktree_labels: HashMap<String, String>,
    marker_seq: u64,
}

impl PulseData {
    fn initial(project: &Project, root_path: String) -> Self {
        let mut store = SeriesStore::default();
        let scans = collect_worktrees(&root_path)
            .into_iter()
            .map(scan_worktree)
            .collect::<Vec<_>>();
        store.apply(&scans);
        let reflog_tips = scans
            .iter()
            .map(|scan| {
                let tip = open_repo(&scan.info.path)
                    .ok()
                    .flatten()
                    .and_then(|repo| {
                        let reflog = repo.reflog("HEAD").ok()?;
                        reflog.get(0).map(|entry| reflog_entry_key(&entry))
                    })
                    .unwrap_or_default();
                (scan.info.path.clone(), tip)
            })
            .collect();
        let tags = collect_tags(&root_path);
        let worktree_labels = scans
            .iter()
            .map(|scan| (scan.info.path.clone(), worktree_label(&scan.info)))
            .collect();
        let snapshot = build_snapshot(project.id, &project.name, &root_path, &store, &scans, &[]);
        Self {
            project_id: project.id,
            project_name: project.name.clone(),
            root_path,
            store,
            snapshot,
            markers: Vec::new(),
            reflog_tips,
            tags,
            worktree_labels,
            marker_seq: 0,
        }
    }

    fn make_marker(
        &mut self,
        kind: CodePulseMarkerKind,
        timestamp_ms: i64,
        detail: String,
        worktree_path: Option<String>,
        branch: Option<String>,
        key: &str,
    ) -> CodePulseMarker {
        self.marker_seq += 1;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (kind, timestamp_ms, key, self.marker_seq).hash(&mut hasher);
        CodePulseMarker {
            id: format!("{:016x}", hasher.finish()),
            kind,
            timestamp_ms,
            detail,
            worktree_path,
            branch,
        }
    }

    fn collect_git_markers(&mut self, scans: &[WorktreeScan], now: i64) -> Vec<CodePulseMarker> {
        let mut fresh = Vec::new();
        for scan in scans {
            let path = &scan.info.path;
            let prev_tip = self.reflog_tips.get(path).cloned().unwrap_or_default();
            let (tip, events) = collect_reflog_events(path, &prev_tip);
            self.reflog_tips.insert(path.clone(), tip);
            for (timestamp_ms, kind, detail, key) in events {
                fresh.push(self.make_marker(
                    kind,
                    timestamp_ms,
                    detail,
                    Some(path.clone()),
                    scan.info.branch.clone(),
                    &key,
                ));
            }
        }

        // 标签为仓库共享引用，只从主路径读取一次，避免每个 worktree 重复上报。
        let current_tags = collect_tags(&self.root_path);
        for (name, target) in &current_tags {
            if self.tags.get(name) != Some(target) {
                fresh.push(self.make_marker(
                    CodePulseMarkerKind::Tag,
                    now,
                    name.clone(),
                    None,
                    None,
                    &format!("tag:{name}:{target}"),
                ));
            }
        }
        self.tags = current_tags;

        let current_worktrees: HashMap<String, (String, Option<String>)> = scans
            .iter()
            .map(|scan| {
                (
                    scan.info.path.clone(),
                    (worktree_label(&scan.info), scan.info.branch.clone()),
                )
            })
            .collect();
        for (path, (label, branch)) in &current_worktrees {
            if !self.worktree_labels.contains_key(path) {
                fresh.push(self.make_marker(
                    CodePulseMarkerKind::WorktreeAdd,
                    now,
                    label.clone(),
                    Some(path.clone()),
                    branch.clone(),
                    &format!("wt-add:{path}"),
                ));
            }
        }
        let removed_worktrees: Vec<(String, String)> = self
            .worktree_labels
            .iter()
            .filter(|(path, _)| !current_worktrees.contains_key(*path))
            .map(|(path, label)| (path.clone(), label.clone()))
            .collect();
        for (path, label) in removed_worktrees {
            fresh.push(self.make_marker(
                CodePulseMarkerKind::WorktreeRemove,
                now,
                label,
                None,
                None,
                &format!("wt-remove:{path}:{now}"),
            ));
        }
        self.worktree_labels = current_worktrees
            .into_iter()
            .map(|(path, (label, _))| (path, label))
            .collect();
        fresh
    }

    fn refresh(&mut self) -> CodePulseSnapshot {
        let scans = collect_worktrees(&self.root_path)
            .into_iter()
            .map(scan_worktree)
            .collect::<Vec<_>>();
        let now = now_ms();
        let mut fresh = self.collect_git_markers(&scans, now);
        let (added, removed) = self.store.apply(&scans);
        let total_lines = self
            .store
            .aggregate
            .as_ref()
            .map(|series| series.total_lines)
            .unwrap_or_default()
            .max(1);
        let churn = added.saturating_add(removed);
        let has_structural_jump = fresh.iter().any(|marker| {
            !matches!(
                marker.kind,
                CodePulseMarkerKind::Commit | CodePulseMarkerKind::Tag | CodePulseMarkerKind::Surge
            )
        });
        if !has_structural_jump && churn >= (total_lines / 5).max(50) {
            fresh.push(self.make_marker(
                CodePulseMarkerKind::Surge,
                now,
                format!("+{added} / −{removed}"),
                None,
                None,
                "surge",
            ));
        }

        self.markers.extend(fresh);
        self.markers.sort_by_key(|marker| marker.timestamp_ms);
        if self.markers.len() > MAX_MARKERS {
            self.markers.drain(..self.markers.len() - MAX_MARKERS);
        }
        self.snapshot = build_snapshot(
            self.project_id,
            &self.project_name,
            &self.root_path,
            &self.store,
            &scans,
            &self.markers,
        );
        self.snapshot.clone()
    }
}

fn clean_marker_detail(value: &str) -> String {
    // 只折叠空白，不按 120 字截断提交日志；完整展示交由前端弹层换行承担。
    // 仅对超过 16 KiB 的病理超长文本在 UTF-8 字符边界兜底截断，避免切断多字节产生 panic/乱码。
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() <= MAX_MARKER_DETAIL_BYTES {
        return collapsed;
    }
    let mut end = MAX_MARKER_DETAIL_BYTES;
    while !collapsed.is_char_boundary(end) {
        end -= 1;
    }
    collapsed[..end].to_string()
}

fn classify_reflog_message(message: &str) -> Option<(CodePulseMarkerKind, String)> {
    let trimmed = message.trim();
    if trimmed.starts_with("commit:") || trimmed.starts_with("commit (") || trimmed == "commit" {
        let detail = trimmed
            .split_once(':')
            .map(|(_, rest)| rest)
            .unwrap_or("commit");
        return Some((CodePulseMarkerKind::Commit, clean_marker_detail(detail)));
    }
    if let Some(rest) = trimmed.strip_prefix("checkout:") {
        let rest = rest.trim();
        let movement = rest.strip_prefix("moving from ").unwrap_or(rest);
        let detail = movement
            .rsplit_once(" to ")
            .map(|(from, to)| format!("{from} → {to}"))
            .unwrap_or_else(|| movement.to_string());
        return Some((CodePulseMarkerKind::Branch, clean_marker_detail(&detail)));
    }
    if let Some(rest) = trimmed.strip_prefix("rebase") {
        let is_boundary = rest.trim().is_empty()
            || rest.trim_start().starts_with(':')
            || rest.starts_with(" (start)");
        if is_boundary {
            let tail = rest
                .split_once(':')
                .map(|(_, value)| value)
                .unwrap_or(rest)
                .trim();
            let detail = tail.strip_prefix("checkout ").unwrap_or(tail);
            return Some((
                CodePulseMarkerKind::Rebase,
                clean_marker_detail(if detail.is_empty() { "rebase" } else { detail }),
            ));
        }
        return None;
    }
    for (prefix, kind) in [
        ("merge", CodePulseMarkerKind::Merge),
        ("pull", CodePulseMarkerKind::Pull),
        ("reset", CodePulseMarkerKind::Reset),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            if rest.starts_with(':') || rest.starts_with(' ') {
                let tail = rest.trim_start_matches([':', ' ']).trim();
                let detail = match kind {
                    CodePulseMarkerKind::Merge => tail
                        .split_once(':')
                        .map(|(head, _)| head)
                        .unwrap_or(tail)
                        .trim(),
                    CodePulseMarkerKind::Reset => {
                        tail.strip_prefix("moving to ").unwrap_or(tail).trim()
                    }
                    _ => tail,
                };
                return Some((
                    kind,
                    clean_marker_detail(if detail.is_empty() { prefix } else { detail }),
                ));
            }
        }
    }
    None
}

fn reflog_entry_key(entry: &git2::ReflogEntry<'_>) -> String {
    format!(
        "{}:{}:{}:{}",
        entry.id_new(),
        entry.id_old(),
        entry.committer().when().seconds(),
        entry.message().ok().flatten().unwrap_or("")
    )
}

/// 读取自上次游标以来的新 reflog 记录，按时间从旧到新返回。
fn collect_reflog_events(
    path: &str,
    prev_tip: &str,
) -> (String, Vec<(i64, CodePulseMarkerKind, String, String)>) {
    let Ok(Some(repo)) = open_repo(path) else {
        return (prev_tip.to_string(), Vec::new());
    };
    let Ok(reflog) = repo.reflog("HEAD") else {
        return (prev_tip.to_string(), Vec::new());
    };
    let current_tip = reflog
        .get(0)
        .map(|entry| reflog_entry_key(&entry))
        .unwrap_or_default();
    if current_tip == prev_tip {
        return (current_tip, Vec::new());
    }

    let mut events = Vec::new();
    for index in 0..reflog.len().min(MAX_REFLOG_SCAN) {
        let Some(entry) = reflog.get(index) else {
            break;
        };
        let key = reflog_entry_key(&entry);
        if !prev_tip.is_empty() && key == prev_tip {
            break;
        }
        if let Some((kind, fallback_detail)) = entry
            .message()
            .ok()
            .flatten()
            .and_then(classify_reflog_message)
        {
            let detail = if kind == CodePulseMarkerKind::Commit {
                repo.find_commit(entry.id_new())
                    .ok()
                    .and_then(|commit| commit.summary().ok().flatten().map(str::to_owned))
                    .map(|summary| clean_marker_detail(&summary))
                    .filter(|summary| !summary.is_empty())
                    .unwrap_or(fallback_detail)
            } else {
                fallback_detail
            };
            events.push((
                entry.committer().when().seconds().saturating_mul(1_000),
                kind,
                detail,
                key,
            ));
            if events.len() >= MAX_REFLOG_MARKERS_PER_SCAN {
                break;
            }
        }
    }
    events.reverse();
    (current_tip, events)
}

fn collect_tags(path: &str) -> HashMap<String, String> {
    let mut tags = HashMap::new();
    let Ok(Some(repo)) = open_repo(path) else {
        return tags;
    };
    let Ok(refs) = repo.references() else {
        return tags;
    };
    for reference in refs.flatten() {
        let Some(name) = reference.name().ok() else {
            continue;
        };
        let Some(short) = name.strip_prefix("refs/tags/") else {
            continue;
        };
        let target = reference
            .target()
            .map(|oid| oid.to_string())
            .or_else(|| {
                reference
                    .symbolic_target()
                    .ok()
                    .flatten()
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        tags.insert(short.to_string(), target);
    }
    tags
}

fn build_snapshot(
    project_id: i64,
    project_name: &str,
    root_path: &str,
    store: &SeriesStore,
    scans: &[WorktreeScan],
    markers: &[CodePulseMarker],
) -> CodePulseSnapshot {
    let initial_by_path: HashMap<&str, i64> = store
        .worktrees
        .iter()
        .map(|(path, s)| (path.as_str(), s.initial_total))
        .collect();
    let worktrees = scans
        .iter()
        .map(|scan| {
            let clean_path = crate::path_util::clean_str(&scan.info.path);
            CodePulseWorktree {
                path: scan.info.path.clone(),
                branch: scan.info.branch.clone(),
                head: scan.info.head.clone(),
                is_main: scan.info.is_main,
                total_lines: scan.total_lines,
                code_files: scan.code_files,
                net_lines: scan.total_lines as i64
                    - initial_by_path
                        .get(clean_path.as_str())
                        .copied()
                        .unwrap_or(scan.total_lines as i64),
            }
        })
        .collect();
    CodePulseSnapshot {
        project_id,
        project_name: project_name.to_string(),
        root_path: root_path.to_string(),
        updated_at_ms: now_ms(),
        total_lines: store
            .aggregate
            .as_ref()
            .map(|s| s.total_lines)
            .unwrap_or_default(),
        code_files: store
            .aggregate
            .as_ref()
            .map(|s| s.code_files)
            .unwrap_or_default(),
        net_lines: store.session_added - store.session_removed,
        session_added: store.session_added,
        session_removed: store.session_removed,
        worktrees,
        series: store.snapshot(),
        markers: markers.to_vec(),
    }
}

struct PulseSession {
    subscribers: Mutex<HashSet<String>>,
    data: Mutex<PulseData>,
    stop: AtomicBool,
}

/// 首次全量扫描期间的待确认订阅。`token` 用于区分同一 subscriber 的先后两次尝试，
/// 避免旧扫描完成后误删或顶替新订阅的 pending 记录。
struct PendingSubscription {
    project_id: i64,
    token: u64,
}

#[derive(Default)]
struct PulseRegistry {
    sessions: HashMap<i64, Arc<PulseSession>>,
    pending: HashMap<String, PendingSubscription>,
    next_token: u64,
    /// 监听状态事件单调递增序号（全局单调，首值为 1），与状态变更在同一 registry 临界区分配。
    next_monitor_seq: u64,
}

static REGISTRY: OnceLock<Mutex<PulseRegistry>> = OnceLock::new();

/// 全局订阅注册表：sessions 与 pending 共用同一把外层锁，保证登记 pending、窗口销毁清理、
/// 扫描完成核验并插入 sessions 都在同一临界区内互斥，不存在「清理时表空、清理后又插入」的缝隙。
/// 锁顺序恒为 registry → session.subscribers / session.data；worker 只拿 session.data 不碰 registry。
/// `emit_monitor_state_locked` 持锁时只调 Tauri `app.emit`（进程内无 Rust 监听者重入 registry），
/// 使广播发起顺序与 seq 分配顺序严格一致。
fn registry() -> &'static Mutex<PulseRegistry> {
    REGISTRY.get_or_init(|| Mutex::new(PulseRegistry::default()))
}

fn project_for(app: &AppHandle, project_id: i64) -> AppResult<Project> {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    crate::commands::project::get(&conn, project_id)
}

fn emit_snapshot(app: &AppHandle, snapshot: &CodePulseSnapshot) {
    let _ = app.emit(CODE_PULSE_EVENT, snapshot);
}

fn next_monitor_seq_locked(reg: &mut PulseRegistry) -> u64 {
    reg.next_monitor_seq = reg.next_monitor_seq.wrapping_add(1);
    reg.next_monitor_seq
}

/// 必须在持有 registry 锁、且刚完成 subscribers/active 状态变更的同一临界区内调用：
/// 锁内完成「捕获当前 active + 分配单调 seq + 发起 emit」，保证 seq 更大的事件一定对应更新的状态。
/// 锁内串行发起已尽量消除后端乱序；跨 WebView IPC 投递/事件调度仍可能乱序（如测试或重放乱序到达），
/// 因此 `seq` 配合前端忽略 `seq <= lastSeenSeq` 才是最终防乱序保证。
fn emit_monitor_state_locked(
    reg: &mut PulseRegistry,
    app: &AppHandle,
    project_id: i64,
    active: bool,
) {
    let seq = next_monitor_seq_locked(reg);
    let _ = app.emit(
        CODE_PULSE_STATE_EVENT,
        CodePulseMonitorEvent {
            project_id,
            active,
            seq,
        },
    );
}

fn is_project_monitoring_locked(reg: &PulseRegistry, project_id: i64) -> bool {
    reg.sessions
        .get(&project_id)
        .is_some_and(|session| !session.stop.load(Ordering::SeqCst))
}

#[cfg(test)]
fn is_project_monitoring(project_id: i64) -> bool {
    let reg = registry().lock().unwrap();
    is_project_monitoring_locked(&reg, project_id)
}

fn monitoring_info(project_id: i64) -> CodePulseMonitoringInfo {
    let reg = registry().lock().unwrap();
    // 所有状态广播都在 registry 锁内发出，因此 next_monitor_seq 是已发起广播的高水位：
    // seq <= info.seq 的迟到事件不新于本次查询快照（同 seq 事件幂等），seq > info.seq 才代表更新状态。
    let seq = reg.next_monitor_seq;
    if let Some(session) = reg.sessions.get(&project_id) {
        if !session.stop.load(Ordering::SeqCst) {
            let snapshot = session.data.lock().unwrap().snapshot.clone();
            return CodePulseMonitoringInfo {
                active: true,
                snapshot: Some(snapshot),
                seq,
            };
        }
    }
    CodePulseMonitoringInfo {
        active: false,
        snapshot: None,
        seq,
    }
}

fn stop_project_monitoring_locked(reg: &mut PulseRegistry, project_id: i64) {
    reg.pending
        .retain(|_, pending| pending.project_id != project_id);
    if let Some(session) = reg.sessions.remove(&project_id) {
        session.stop.store(true, Ordering::SeqCst);
        session.subscribers.lock().unwrap().clear();
    }
}

/// 用户主动停止 = 停止该项目全局监听：作废该项目 pending 扫描并停止当前会话，
/// 不受其它窗口是否仍持有旧 subscriberId 影响；窗口关闭退订则仍走引用计数。
#[cfg(test)]
fn stop_project_monitoring(project_id: i64) {
    let mut reg = registry().lock().unwrap();
    stop_project_monitoring_locked(&mut reg, project_id);
}

fn insert_subscriber(session: &PulseSession, subscriber: &str) {
    session
        .subscribers
        .lock()
        .unwrap()
        .insert(subscriber.to_string());
}

fn remove_subscriber_locked(reg: &mut PulseRegistry, project_id: i64, subscriber: &str) {
    if reg
        .pending
        .get(subscriber)
        .is_some_and(|pending| pending.project_id == project_id)
    {
        reg.pending.remove(subscriber);
    }
    let should_remove = reg.sessions.get(&project_id).is_some_and(|session| {
        let mut subscribers = session.subscribers.lock().unwrap();
        subscribers.remove(subscriber);
        subscribers.is_empty()
    });
    if should_remove {
        if let Some(session) = reg.sessions.remove(&project_id) {
            session.stop.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
fn remove_subscriber(project_id: i64, subscriber: &str) {
    let mut reg = registry().lock().unwrap();
    remove_subscriber_locked(&mut reg, project_id, subscriber);
}

fn remove_window_subscribers_locked(
    reg: &mut PulseRegistry,
    project_id: i64,
    window_label: &str,
) {
    let prefix = format!("{window_label}:");
    reg.pending
        .retain(|id, pending| !(pending.project_id == project_id && id.starts_with(&prefix)));
    let should_remove = reg.sessions.get(&project_id).is_some_and(|session| {
        let mut subscribers = session.subscribers.lock().unwrap();
        subscribers.retain(|id| !id.starts_with(&prefix));
        subscribers.is_empty()
    });
    if should_remove {
        if let Some(session) = reg.sessions.remove(&project_id) {
            session.stop.store(true, Ordering::SeqCst);
        }
    }
}

fn remove_window_subscribers(project_id: i64, window_label: &str) {
    let mut reg = registry().lock().unwrap();
    remove_window_subscribers_locked(&mut reg, project_id, window_label);
}

fn is_relevant_event(event: &notify::Event, root: &Path) -> bool {
    if matches!(
        event.kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_))
    ) {
        return false;
    }
    if event.paths.is_empty() {
        return true;
    }
    event.paths.iter().any(|path| {
        let relative = path.strip_prefix(root).unwrap_or(path.as_path());
        !relative_has_skipped_dir(relative)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GitWatchKind {
    Head,
    PackedRefs,
    Reflog,
    TagsTree,
}

fn is_git_metadata_event(event: &notify::Event, kind: GitWatchKind) -> bool {
    if matches!(
        event.kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_))
    ) || event.paths.is_empty()
    {
        return false;
    }
    event.paths.iter().any(|path| {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        match kind {
            GitWatchKind::Head | GitWatchKind::Reflog => name == "HEAD",
            GitWatchKind::PackedRefs => name == "packed-refs",
            GitWatchKind::TagsTree => !name.ends_with(".lock"),
        }
    })
}

fn sync_git_watchers(
    worktree_roots: &[String],
    watched: &mut HashMap<String, RecommendedWatcher>,
    tx: &mpsc::SyncSender<()>,
) {
    let mut targets: HashMap<String, (PathBuf, RecursiveMode, GitWatchKind)> = HashMap::new();
    for root in worktree_roots {
        let Ok(Some(repo)) = open_repo(root) else {
            continue;
        };
        let gitdir = repo.path().to_path_buf();
        let common = repo.commondir().to_path_buf();
        for (dir, mode, kind) in [
            (
                gitdir.clone(),
                RecursiveMode::NonRecursive,
                GitWatchKind::Head,
            ),
            (
                common.clone(),
                RecursiveMode::NonRecursive,
                GitWatchKind::PackedRefs,
            ),
            (
                gitdir.join("logs"),
                RecursiveMode::NonRecursive,
                GitWatchKind::Reflog,
            ),
            (
                common.join("refs"),
                RecursiveMode::Recursive,
                GitWatchKind::TagsTree,
            ),
        ] {
            let key = format!("{dir:?}:{kind:?}");
            targets.entry(key).or_insert((dir, mode, kind));
        }
    }

    watched.retain(|key, _| targets.contains_key(key));
    for (key, (dir, mode, kind)) in targets {
        if watched.contains_key(&key) || !dir.is_dir() {
            continue;
        }
        let sender = tx.clone();
        let Ok(mut watcher) =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if res
                    .as_ref()
                    .is_ok_and(|event| is_git_metadata_event(event, kind))
                {
                    let _ = sender.try_send(());
                }
            })
        else {
            continue;
        };
        if watcher.watch(&dir, mode).is_ok() {
            watched.insert(key, watcher);
        }
    }
}

fn sync_watchers(
    roots: &[String],
    watched: &mut HashMap<String, RecommendedWatcher>,
    tx: &mpsc::SyncSender<()>,
) {
    watched.retain(|root, _| roots.iter().any(|candidate| candidate == root));
    for root in roots {
        if watched.contains_key(root) {
            continue;
        }
        let sender = tx.clone();
        let watch_root = PathBuf::from(root);
        let mut watcher =
            match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if res
                    .as_ref()
                    .is_ok_and(|event| is_relevant_event(event, &watch_root))
                {
                    let _ = sender.try_send(());
                }
            }) {
                Ok(watcher) => watcher,
                Err(_) => continue,
            };
        if watcher
            .watch(Path::new(root), RecursiveMode::Recursive)
            .is_ok()
        {
            watched.insert(root.clone(), watcher);
        }
    }
}

fn run_worker(app: AppHandle, session: Arc<PulseSession>) {
    if session.stop.load(Ordering::SeqCst) {
        return;
    }
    let (tx, rx) = mpsc::sync_channel::<()>(1_024);
    let mut watchers: HashMap<String, RecommendedWatcher> = HashMap::new();
    let mut git_watchers: HashMap<String, RecommendedWatcher> = HashMap::new();
    let initial_roots: Vec<String> = session
        .data
        .lock()
        .unwrap()
        .snapshot
        .worktrees
        .iter()
        .map(|w| w.path.clone())
        .collect();
    sync_watchers(&initial_roots, &mut watchers, &tx);
    sync_git_watchers(&initial_roots, &mut git_watchers, &tx);
    let mut first_dirty_at: Option<Instant> = None;
    let mut last_dirty_at = Instant::now();
    let mut last_safety_scan = Instant::now();

    while !session.stop.load(Ordering::SeqCst) {
        let timeout = if let Some(first) = first_dirty_at {
            let quiet_due = last_dirty_at + DEBOUNCE_QUIET;
            let max_due = first + DEBOUNCE_MAX;
            quiet_due
                .min(max_due)
                .saturating_duration_since(Instant::now())
        } else {
            Duration::from_millis(500)
        };
        match rx.recv_timeout(timeout) {
            Ok(()) => {
                let now = Instant::now();
                first_dirty_at.get_or_insert(now);
                last_dirty_at = now;
                // 合并已排队的重复事件，避免保存一次产生几十个积压扫描。
                for _ in 0..128 {
                    if rx.try_recv().is_err() {
                        break;
                    }
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        if session.stop.load(Ordering::SeqCst) {
            break;
        }
        let now = Instant::now();
        let debounce_due = first_dirty_at.is_some_and(|first| {
            (now.duration_since(last_dirty_at) >= DEBOUNCE_QUIET)
                || now.duration_since(first) >= DEBOUNCE_MAX
        });
        let safety_due = now.duration_since(last_safety_scan) >= SAFETY_SCAN_INTERVAL;
        if debounce_due || safety_due {
            first_dirty_at = None;
            last_safety_scan = now;
            let snapshot = {
                let mut data = session.data.lock().unwrap();
                data.refresh()
            };
            let roots: Vec<String> = snapshot.worktrees.iter().map(|w| w.path.clone()).collect();
            sync_watchers(&roots, &mut watchers, &tx);
            sync_git_watchers(&roots, &mut git_watchers, &tx);
            // 文件变更去抖后即时广播；周期兜底扫描也刷新一次状态与监听心跳。
            emit_snapshot(&app, &snapshot);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseMonitorEvent {
    pub project_id: i64,
    pub active: bool,
    pub seq: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePulseMonitoringInfo {
    pub active: bool,
    pub snapshot: Option<CodePulseSnapshot>,
    pub seq: u64,
}

enum SubscribeStart {
    AlreadyActive(CodePulseSnapshot),
    Pending(u64),
}

/// 在锁内检查现有活跃会话；没有则先登记可取消的 pending 订阅，把耗时扫描放到锁外执行。
fn start_subscription(
    app: Option<&AppHandle>,
    project_id: i64,
    subscriber: &str,
) -> SubscribeStart {
    let mut reg = registry().lock().unwrap();
    if let Some(session) = reg.sessions.get(&project_id) {
        if !session.stop.load(Ordering::SeqCst) {
            insert_subscriber(session, subscriber);
            let snapshot = session.data.lock().unwrap().snapshot.clone();
            if let Some(app) = app {
                let active = is_project_monitoring_locked(&reg, project_id);
                emit_monitor_state_locked(&mut reg, app, project_id, active);
            }
            return SubscribeStart::AlreadyActive(snapshot);
        }
    }
    reg.next_token = reg.next_token.wrapping_add(1);
    let token = reg.next_token;
    reg.pending.insert(
        subscriber.to_string(),
        PendingSubscription {
            project_id,
            token,
        },
    );
    SubscribeStart::Pending(token)
}

fn cancel_pending(project_id: i64, subscriber: &str, token: u64) {
    let mut reg = registry().lock().unwrap();
    if reg
        .pending
        .get(subscriber)
        .is_some_and(|pending| pending.project_id == project_id && pending.token == token)
    {
        reg.pending.remove(subscriber);
    }
}

/// 扫描结束后调用：在同一把 registry 锁内核验 pending 仍然存活且 token 匹配，
/// 然后才移除 pending、插入/并入有效 session。已作废的订阅直接返回 Err，绝不启动 worker。
fn finish_pending_subscription(
    app: Option<&AppHandle>,
    project_id: i64,
    subscriber: &str,
    token: u64,
    data: PulseData,
) -> AppResult<(Arc<PulseSession>, bool, CodePulseSnapshot)> {
    let mut reg = registry().lock().unwrap();
    let alive = reg
        .pending
        .get(subscriber)
        .is_some_and(|pending| pending.project_id == project_id && pending.token == token);
    if !alive {
        return Err(cancelled_subscription_error());
    }
    reg.pending.remove(subscriber);

    if let Some(existing) = reg.sessions.get(&project_id).cloned() {
        if !existing.stop.load(Ordering::SeqCst) {
            insert_subscriber(&existing, subscriber);
            let snapshot = existing.data.lock().unwrap().snapshot.clone();
            if let Some(app) = app {
                let active = is_project_monitoring_locked(&reg, project_id);
                emit_monitor_state_locked(&mut reg, app, project_id, active);
            }
            return Ok((existing, false, snapshot));
        }
    }

    let snapshot = data.snapshot.clone();
    let session = Arc::new(PulseSession {
        subscribers: Mutex::new(HashSet::from([subscriber.to_string()])),
        data: Mutex::new(data),
        stop: AtomicBool::new(false),
    });
    reg.sessions.insert(project_id, session.clone());
    if let Some(app) = app {
        emit_monitor_state_locked(&mut reg, app, project_id, true);
    }
    Ok((session, true, snapshot))
}

struct SubscribeOutcome {
    snapshot: CodePulseSnapshot,
    /// 仅当本次新建了有效 session 时返回，调用方据此启动唯一的后台 worker。
    new_session: Option<Arc<PulseSession>>,
}

fn cancelled_subscription_error() -> AppError {
    AppError::coded(
        ErrorCode::IoError,
        "code pulse subscription cancelled before scan completed",
    )
}

fn pending_subscription_active(project_id: i64, subscriber: &str, token: u64) -> bool {
    let reg = registry().lock().unwrap();
    reg.pending
        .get(subscriber)
        .is_some_and(|pending| pending.project_id == project_id && pending.token == token)
}

fn prepare_subscription(
    app: Option<&AppHandle>,
    project_id: i64,
    subscriber: &str,
) -> AppResult<SubscribeStart> {
    if subscriber.trim().is_empty() {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            "empty code pulse subscriber",
        ));
    }
    Ok(start_subscription(app, project_id, subscriber))
}

/// 使用调用线程预先登记的 token 执行扫描与提交。若任务在阻塞队列排队期间窗口已关闭，
/// pending token 已被作废，这里在开始昂贵扫描前直接拒绝；扫描完成提交时还会在同一把 registry 锁下复核。
fn subscribe_pending_with<F>(
    app: Option<&AppHandle>,
    project_id: i64,
    subscriber: &str,
    token: u64,
    scan: F,
) -> AppResult<SubscribeOutcome>
where
    F: FnOnce() -> AppResult<PulseData>,
{
    if !pending_subscription_active(project_id, subscriber, token) {
        return Err(cancelled_subscription_error());
    }
    // 耗时扫描期间不持有 registry 锁，窗口 Destroyed / CloseRequested 与 unsubscribe 可随时作废 pending。
    let data = match scan() {
        Ok(data) => data,
        Err(err) => {
            cancel_pending(project_id, subscriber, token);
            return Err(err);
        }
    };
    let (session, is_new, snapshot) =
        finish_pending_subscription(app, project_id, subscriber, token, data)?;
    Ok(SubscribeOutcome {
        snapshot,
        new_session: is_new.then_some(session),
    })
}

#[cfg(test)]
fn subscribe_with<F>(project_id: i64, subscriber: &str, scan: F) -> AppResult<SubscribeOutcome>
where
    F: FnOnce() -> AppResult<PulseData>,
{
    match prepare_subscription(None, project_id, subscriber)? {
        SubscribeStart::AlreadyActive(snapshot) => Ok(SubscribeOutcome {
            snapshot,
            new_session: None,
        }),
        SubscribeStart::Pending(token) => {
            subscribe_pending_with(None, project_id, subscriber, token, scan)
        }
    }
}

fn finalize_subscribe_outcome(
    app: &AppHandle,
    project_id: i64,
    subscriber: &str,
    outcome: SubscribeOutcome,
) -> AppResult<CodePulseSnapshot> {
    if let Some(session) = outcome.new_session {
        // 扫描刚提交完窗口就关闭时，session.stop 已被置位，worker 启动即退出，不会遗留监听。
        let worker_session = session.clone();
        let app_handle = app.clone();
        if let Err(err) = std::thread::Builder::new()
            .name(format!("code-pulse-{project_id}"))
            .spawn(move || run_worker(app_handle, worker_session))
        {
            let mut reg = registry().lock().unwrap();
            remove_subscriber_locked(&mut reg, project_id, subscriber);
            let active = is_project_monitoring_locked(&reg, project_id);
            emit_monitor_state_locked(&mut reg, app, project_id, active);
            return Err(AppError::coded(ErrorCode::IoError, err.to_string()));
        }
    }
    emit_snapshot(app, &outcome.snapshot);
    Ok(outcome.snapshot)
}

fn subscribe_pending_sync(
    app: &AppHandle,
    project_id: i64,
    subscriber: &str,
    token: u64,
) -> AppResult<CodePulseSnapshot> {
    let outcome = subscribe_pending_with(Some(app), project_id, subscriber, token, || {
        let project = project_for(app, project_id)?;
        if !Path::new(&project.path).is_dir() {
            return Err(AppError::coded(ErrorCode::InvalidPath, project.path));
        }
        let root_path = crate::path_util::clean_str(&project.path);
        Ok(PulseData::initial(&project, root_path))
    })?;
    finalize_subscribe_outcome(app, project_id, subscriber, outcome)
}

#[tauri::command]
pub async fn subscribe_code_pulse(
    app: AppHandle,
    project_id: i64,
    subscriber: String,
) -> AppResult<CodePulseSnapshot> {
    // 必须在投递 spawn_blocking 之前在调用线程登记 pending token：否则窗口在任务排队期间关闭时，
    // 关闭清理看不到尚未登记的订阅，迟到任务会在窗口消失后才登记并遗留无订阅者的会话。
    match prepare_subscription(Some(&app), project_id, &subscriber)? {
        SubscribeStart::AlreadyActive(snapshot) => {
            emit_snapshot(&app, &snapshot);
            Ok(snapshot)
        }
        SubscribeStart::Pending(token) => {
            let cleanup_subscriber = subscriber.clone();
            let task_subscriber = subscriber;
            match tauri::async_runtime::spawn_blocking(move || {
                subscribe_pending_sync(&app, project_id, &task_subscriber, token)
            })
            .await
            {
                Ok(result) => result,
                Err(err) => {
                    cancel_pending(project_id, &cleanup_subscriber, token);
                    Err(AppError::coded(ErrorCode::IoError, err.to_string()))
                }
            }
        }
    }
}

#[tauri::command]
pub fn unsubscribe_code_pulse(app: AppHandle, project_id: i64, subscriber: String) -> AppResult<()> {
    let mut reg = registry().lock().unwrap();
    remove_subscriber_locked(&mut reg, project_id, &subscriber);
    let active = is_project_monitoring_locked(&reg, project_id);
    emit_monitor_state_locked(&mut reg, &app, project_id, active);
    Ok(())
}

/// 查询某项目后端是否正在监听（用于卡片/浮窗初次挂载与被动跟随同步，不新增订阅）。
#[tauri::command]
pub fn get_code_pulse_monitoring_state(project_id: i64) -> AppResult<CodePulseMonitoringInfo> {
    Ok(monitoring_info(project_id))
}

/// 用户主动关闭全局监听：停止后端会话并广播 active=false，让所有窗口同步变为未监听。
#[tauri::command]
pub fn stop_code_pulse_monitoring(app: AppHandle, project_id: i64) -> AppResult<()> {
    let mut reg = registry().lock().unwrap();
    stop_project_monitoring_locked(&mut reg, project_id);
    emit_monitor_state_locked(&mut reg, &app, project_id, false);
    Ok(())
}

/// 打开（或聚焦已有的）代码心跳悬浮窗（全平台无边框透明置顶，无原生交通灯）。
///
/// 必须是 async 命令:同步命令在主线程 WebView2 IPC 回调内同步 build(),
/// 会与控制器初始化内部的消息泵冲突,导致 Chrome_WidgetWin 子窗口停在 0x0 不可见(白屏)。
#[tauri::command]
pub async fn open_code_pulse_window(app: AppHandle, project_id: i64) -> AppResult<()> {
    let project = project_for(&app, project_id)?;
    let label = format!("code-pulse-{project_id}");
    if let Some(window) = app.get_webview_window(&label) {
        let focus_result = window
            .show()
            .and_then(|_| window.unminimize())
            .and_then(|_| window.set_focus());
        // 已存在的悬浮窗不会重新挂载前端：显式通知它恢复监听，不依赖 DOM focus 是否触发。
        let _ = app.emit_to(
            &label,
            CODE_PULSE_OPEN_EVENT,
            serde_json::json!({ "projectId": project_id }),
        );
        focus_result.map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))?;
        return Ok(());
    }
    // 全平台无边框透明浮窗：顶栏拖拽与圆角由前端和窗口圆角适配承担，不启用原生交通灯。
    let window = WebviewWindowBuilder::new(
        &app,
        &label,
        WebviewUrl::App(format!("index.html#/code-pulse/{project_id}").into()),
    )
    .title(format!("RepoMeow · {} · 代码心跳", project.name))
    .inner_size(520.0, 340.0)
    .min_inner_size(280.0, 180.0)
    .decorations(false)
    .resizable(true)
    .maximizable(false)
    .minimizable(true)
    .always_on_top(true)
    .transparent(true)
    .visible(true)
    .build()
    .map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))?;

    configure_code_pulse_window_corners(&window);

    let close_label = label.clone();
    let cleanup_app = app.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }
        ) {
            remove_window_subscribers(project_id, &close_label);
            // active 与 seq 仍在同一锁内实时读取并发起 emit：即使并发新订阅插在移除与广播之间，
            // 这里读到的也是最新 active（或并发新订阅持有更大 seq），不会用旧 false 覆盖新会话。
            let mut reg = registry().lock().unwrap();
            let active = is_project_monitoring_locked(&reg, project_id);
            emit_monitor_state_locked(&mut reg, &cleanup_app, project_id, active);
        }
    });
    Ok(())
}

#[cfg(windows)]
fn configure_code_pulse_window_corners(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    if let Ok(hwnd) = window.hwnd() {
        let preference = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd.0 as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                std::ptr::from_ref(&preference).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(not(windows))]
fn configure_code_pulse_window_corners(_window: &tauri::WebviewWindow) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_worktree(path: &str, branch: &str) -> GitWorktree {
        GitWorktree {
            path: path.to_string(),
            branch: Some(branch.to_string()),
            head: "abc123".to_string(),
            is_main: path == "/repo",
            detached: false,
            missing: false,
            base_branch: None,
            base_behind: None,
        }
    }

    fn fake_scan(path: &str, branch: &str, files: &[(&str, u64)]) -> WorktreeScan {
        let map: HashMap<String, u64> = files.iter().map(|(p, l)| ((*p).to_string(), *l)).collect();
        WorktreeScan {
            info: fake_worktree(path, branch),
            total_lines: map.values().sum(),
            code_files: map.len() as u64,
            files: map,
        }
    }

    fn aligned_base_ms() -> i64 {
        bucket_start_ms(1_700_000_000_000)
    }

    #[test]
    fn candle_uses_net_body_and_gross_wicks() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 10), ("b.ts", 5)])], t0);
        assert_eq!(store.session_added, 0);
        store.apply_at(
            &[fake_scan(
                "/repo",
                "main",
                &[("a.rs", 14), ("b.ts", 2), ("c.py", 3)],
            )],
            t0 + BUCKET_PERIOD_MS,
        );
        let aggregate = store.aggregate.as_ref().unwrap();
        assert_eq!(aggregate.candles.len(), 2);
        let candle = aggregate.candles.last().unwrap();
        assert_eq!(candle.open, 15);
        assert_eq!(candle.close, 19);
        assert_eq!(candle.added, 7);
        assert_eq!(candle.removed, 3);
        assert_eq!(candle.high, 22);
        assert_eq!(candle.low, 12);
    }

    #[test]
    fn multiple_worktrees_form_independent_and_aggregate_series() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(
            &[
                fake_scan("/repo", "main", &[("a.rs", 10)]),
                fake_scan("/wt", "feat/x", &[("a.rs", 20)]),
            ],
            t0,
        );
        store.apply_at(
            &[
                fake_scan("/repo", "main", &[("a.rs", 12)]),
                fake_scan("/wt", "feat/x", &[("a.rs", 18)]),
            ],
            t0 + BUCKET_PERIOD_MS,
        );
        let series = store.snapshot();
        assert_eq!(series.len(), 3);
        assert_eq!(series[0].total_lines, 30);
        assert_eq!(series[0].candles.len(), 2);
        assert_eq!(series[0].candles[1].added, 2);
        assert_eq!(series[0].candles[1].removed, 2);
        assert_eq!(series[0].candles[1].open, series[0].candles[1].close);
        assert_eq!(series[1].label, "main");
        assert_eq!(series[2].net_lines, -2);
    }

    #[test]
    fn same_bucket_merges_in_place_preserving_open_extremes_and_net_lines() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 100)])], t0);
        // 首桶内第一次变更：合并进首桶，open 保持 100。
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 120)])], t0 + 5_000);
        assert_eq!(store.aggregate.as_ref().unwrap().candles.len(), 1);
        // 同桶内第二次变更回落到 95：open 不变，close=95，added/removed 累加，high 保留 120。
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 95)])], t0 + 40_000);

        let aggregate = store.aggregate.as_ref().unwrap();
        assert_eq!(aggregate.candles.len(), 1);
        let candle = &aggregate.candles[0];
        assert_eq!(candle.timestamp_ms, t0);
        assert_eq!(candle.open, 100);
        assert_eq!(candle.close, 95);
        assert_eq!(candle.added, 20);
        assert_eq!(candle.removed, 25);
        assert_eq!(candle.high, 120);
        assert_eq!(candle.low, 75);
        assert_eq!(
            aggregate.candles.last().unwrap().close - aggregate.candles.first().unwrap().open,
            -5,
            "蜡烛窗口开收盘净差保持窗口口径"
        );
        assert_eq!(aggregate.to_public().net_lines, -5);
        let snap = build_snapshot(0, "test", "/repo", &store, &[], &[]);
        assert_eq!(snap.net_lines, -5);
        assert_eq!(snap.series[0].net_lines, -5);
        assert_eq!(snap.session_added, 20);
        assert_eq!(snap.session_removed, 25);
    }

    #[test]
    fn cross_bucket_creates_aligned_candle_and_resets_bucket_churn() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 100)])], t0);
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 110)])], t0 + 10_000);
        store.apply_at(
            &[fake_scan("/repo", "main", &[("a.rs", 106)])],
            t0 + BUCKET_PERIOD_MS + 3_000,
        );
        let aggregate = store.aggregate.as_ref().unwrap();
        assert_eq!(aggregate.candles.len(), 2);
        assert_eq!(aggregate.candles[0].timestamp_ms, t0);
        assert_eq!(aggregate.candles[1].timestamp_ms, t0 + BUCKET_PERIOD_MS);
        assert_eq!(aggregate.candles[0].added, 10);
        assert_eq!(aggregate.candles[1].open, 110);
        assert_eq!(aggregate.candles[1].close, 106);
        assert_eq!(aggregate.candles[1].added, 0);
        assert_eq!(aggregate.candles[1].removed, 4);
        assert_eq!(aggregate.candles[1].high, 110);
        assert_eq!(aggregate.candles[1].low, 106);
        assert!(aggregate
            .candles
            .iter()
            .all(|c| c.timestamp_ms % BUCKET_PERIOD_MS == 0));
    }

    #[test]
    fn high_frequency_scans_retain_hours_of_buckets_and_30m_window_count() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 100)])], t0);
        // 模拟每秒一次扫描持续 65 分钟（3900 次高频变更）：应保留约 65 个 1m 桶。
        for sec in 1..=(65 * 60) {
            let lines = if sec % 2 == 0 { 103 } else { 100 };
            store.apply_at(
                &[fake_scan("/repo", "main", &[("a.rs", lines)])],
                t0 + sec * 1_000,
            );
        }
        let candles = &store.aggregate.as_ref().unwrap().candles;
        let last_ts = candles.last().unwrap().timestamp_ms;
        let in_30m = candles
            .iter()
            .filter(|c| c.timestamp_ms > last_ts - 30 * 60_000)
            .count();
        assert!((65..=67).contains(&candles.len()), "expected ~65 buckets, got {}", candles.len());
        assert!((29..=31).contains(&in_30m), "30m window buckets: {in_30m}");
        assert!(last_ts - candles[0].timestamp_ms >= 60 * 60_000);
        for pair in candles.windows(2) {
            let step = pair[1].timestamp_ms - pair[0].timestamp_ms;
            assert!(step > 0 && step % BUCKET_PERIOD_MS == 0);
        }

        // 再模拟到 7 小时高频变更：受 MAX_CANDLES 截断后仍保留 ≥ 5.5 小时（远超 4h 需求）。
        for sec in (65 * 60 + 1)..=(7 * 60 * 60) {
            let lines = if sec % 3 == 0 { 104 } else { 100 };
            store.apply_at(
                &[fake_scan("/repo", "main", &[("a.rs", lines)])],
                t0 + sec * 1_000,
            );
        }
        let candles = &store.aggregate.as_ref().unwrap().candles;
        assert_eq!(candles.len(), MAX_CANDLES);
        let span = candles.last().unwrap().timestamp_ms - candles[0].timestamp_ms;
        assert!(span >= 350 * BUCKET_PERIOD_MS, "retained span too short: {span}");
    }

    #[test]
    fn adding_worktree_does_not_inflate_aggregate_churn_or_candle() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        assert_eq!(
            store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 100)])], t0),
            (0, 0)
        );
        // 新 worktree 带 1000 行存量代码加入：不计入 added，不生成跳空蜡烛。
        assert_eq!(
            store.apply_at(
                &[
                    fake_scan("/repo", "main", &[("a.rs", 100)]),
                    fake_scan(
                        "/wt",
                        "feat/new",
                        &[("big.rs", 990), ("old.rs", 10)],
                    ),
                ],
                t0 + 10_000,
            ),
            (0, 0)
        );
        {
            let aggregate = store.aggregate.as_ref().unwrap();
            assert_eq!(aggregate.candles.len(), 1, "纯 worktree 新增不应产生净变动蜡烛");
            assert_eq!(store.session_added, 0);
            assert_eq!(store.session_removed, 0);
        }
        let snap = build_snapshot(0, "test", "/repo", &store, &[], &[]);
        assert_eq!(snap.total_lines, 1100, "total_lines 保留当前存量总和语义");
        assert_eq!(snap.net_lines, 0, "顶部净增不受新 worktree 存量影响");
        assert_eq!(snap.session_added, 0);
        let wt_path = crate::path_util::clean_str("/wt");
        let new_wt = snap
            .series
            .iter()
            .find(|s| s.path.as_deref() == Some(wt_path.as_str()))
            .expect("new worktree series");
        assert_eq!(new_wt.net_lines, 0, "新 worktree 自身 net_lines 从基线起算");

        // 同一桶内再发生真实编辑：累计进首桶 added/removed，首桶 close 更新而 open 不变。
        assert_eq!(
            store.apply_at(
                &[
                    fake_scan("/repo", "main", &[("a.rs", 100)]),
                    fake_scan(
                        "/wt",
                        "feat/new",
                        &[("big.rs", 1000), ("old.rs", 8)],
                    ),
                ],
                t0 + 20_000,
            ),
            (10, 2)
        );
        // 跨入下一桶再编辑：新桶独立累计，open 接上一桶 close。
        assert_eq!(
            store.apply_at(
                &[
                    fake_scan("/repo", "main", &[("a.rs", 100)]),
                    fake_scan(
                        "/wt",
                        "feat/new",
                        &[("big.rs", 1005), ("old.rs", 8)],
                    ),
                ],
                t0 + BUCKET_PERIOD_MS,
            ),
            (5, 0)
        );
        let aggregate = store.aggregate.as_ref().unwrap();
        assert_eq!(aggregate.candles.len(), 2);
        let first = &aggregate.candles[0];
        assert_eq!((first.open, first.close, first.added, first.removed), (100, 108, 10, 2));
        let candle = aggregate.candles.last().unwrap();
        assert_eq!(candle.added, 5);
        assert_eq!(candle.removed, 0);
        assert_eq!(candle.open, 108);
        assert_eq!(candle.close, 113);
        assert_eq!(candle.high, candle.open + 5);
        assert_eq!(candle.low, candle.open);
        assert_eq!(store.session_added, 15);
        assert_eq!(store.session_removed, 2);
        let snap2 = build_snapshot(0, "test", "/repo", &store, &[], &[]);
        assert_eq!(snap2.net_lines, 13);
    }

    #[test]
    fn same_round_existing_edit_and_worktree_add_keeps_only_existing_churn() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 100)])], t0);
        assert_eq!(
            store.apply_at(
                &[
                    fake_scan("/repo", "main", &[("a.rs", 105)]),
                    fake_scan("/wt", "feat/new", &[("big.rs", 1000)]),
                ],
                t0 + 10_000,
            ),
            (5, 0)
        );
        let aggregate = store.aggregate.as_ref().unwrap();
        let candle = aggregate.candles.last().unwrap();
        assert_eq!(candle.added, 5);
        assert_eq!(candle.removed, 0);
        assert_eq!(candle.open, 100);
        assert_eq!(candle.close, 105);
        assert_eq!(store.session_added, 5);
        assert_eq!(store.session_removed, 0);
        assert_eq!(
            build_snapshot(0, "test", "/repo", &store, &[], &[]).net_lines,
            5
        );
    }

    #[test]
    fn removing_worktree_does_not_inflate_removed_or_drop_candle_close() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(
            &[
                fake_scan("/repo", "main", &[("a.rs", 100)]),
                fake_scan("/wt", "feat/x", &[("b.rs", 500)]),
            ],
            t0,
        );
        // 主工作区在下一桶 +3，同时旧 worktree 被移除。
        assert_eq!(
            store.apply_at(
                &[fake_scan("/repo", "main", &[("a.rs", 103)])],
                t0 + BUCKET_PERIOD_MS,
            ),
            (3, 0)
        );
        assert!(
            !store
                .worktrees
                .contains_key(&crate::path_util::clean_str("/wt"))
        );
        let aggregate = store.aggregate.as_ref().unwrap();
        assert_eq!(aggregate.candles.len(), 2);
        let candle = aggregate.candles.last().unwrap();
        assert_eq!(candle.open, 600);
        assert_eq!(candle.close, 603);
        assert_eq!(candle.removed, 0);
        assert_eq!(store.session_added, 3);
        assert_eq!(store.session_removed, 0);

        // 无存量退出也不产生删除跳空。
        assert_eq!(
            store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 103)])], t0 + BUCKET_PERIOD_MS + 5_000),
            (0, 0)
        );
        let snap = build_snapshot(0, "test", "/repo", &store, &[], &[]);
        assert_eq!(snap.total_lines, 103);
        assert_eq!(snap.net_lines, 3);
        assert_eq!(snap.session_removed, 0);
    }

    #[test]
    fn candle_truncation_keeps_summary_net_lines_on_session_basis() {
        let t0 = aligned_base_ms();
        let mut store = SeriesStore::default();
        store.apply_at(&[fake_scan("/repo", "main", &[("a.rs", 100)])], t0);
        // 初始占位桶 + 361 个连续 +1 桶 = 362 桶，触发 MAX_CANDLES=360 截断最旧 2 桶。
        for minute in 1..=361 {
            store.apply_at(
                &[fake_scan("/repo", "main", &[("a.rs", 100 + minute)])],
                t0 + minute as i64 * BUCKET_PERIOD_MS,
            );
        }
        let aggregate = store.aggregate.as_ref().unwrap();
        assert_eq!(aggregate.candles.len(), MAX_CANDLES);
        let first = aggregate.candles.first().unwrap();
        let last = aggregate.candles.last().unwrap();
        assert_eq!((first.open, last.close), (101, 461));
        assert_eq!(
            last.close - first.open,
            360,
            "保留窗口内的首尾净差仅为窗口口径"
        );

        let snap = build_snapshot(0, "test", "/repo", &store, &[], &[]);
        assert_eq!(snap.series[0].id, aggregate_label());
        assert_eq!(snap.series[0].net_lines, 361);
        assert_eq!(snap.net_lines, 361);
        assert_eq!(snap.session_added, 361);
        assert_eq!(snap.session_removed, 0);

        // 再混入 -20 行删除，会话净变化为 341，汇总序列与顶层仍保持一致。
        store.apply_at(
            &[fake_scan("/repo", "main", &[("a.rs", 100 + 361 - 20)])],
            t0 + 362 * BUCKET_PERIOD_MS,
        );
        let snap_after_remove = build_snapshot(0, "test", "/repo", &store, &[], &[]);
        assert_eq!(snap_after_remove.net_lines, 341);
        assert_eq!(snap_after_remove.series[0].net_lines, 341);
        assert_eq!(snap_after_remove.session_removed, 20);
    }

    #[test]
    fn subscription_cancelled_while_queued_before_scan_never_scans_or_creates_session() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Barrier;

        let project_id = -98_410_020;
        let window_label = "code-pulse-9420";
        let subscriber = "code-pulse-9420:queued-close";

        // 模拟 async 命令调用线程在投递 spawn_blocking 前完成 pending 登记。
        let token = match prepare_subscription(None, project_id, subscriber).unwrap() {
            SubscribeStart::Pending(token) => token,
            SubscribeStart::AlreadyActive(_) => panic!("expected pending subscription"),
        };
        assert!(registry().lock().unwrap().pending.contains_key(subscriber));

        // 阻塞 barrier 模拟已投递但尚未开始执行扫描的排队任务：只有主线程放行后 worker 才能继续。
        let release_barrier = Arc::new(Barrier::new(2));
        let scanned_count = Arc::new(AtomicUsize::new(0));
        let worker_barrier = release_barrier.clone();
        let worker_scans = scanned_count.clone();
        let worker = std::thread::spawn(move || {
            worker_barrier.wait();
            subscribe_pending_with(None, project_id, subscriber, token, || {
                worker_scans.fetch_add(1, Ordering::SeqCst);
                Ok(dummy_pulse_data())
            })
        });

        // worker 正停在 barrier 上（任务尚未开始）：此时窗口 CloseRequested / Destroyed 触发清理。
        remove_window_subscribers(project_id, window_label);
        assert!(!registry().lock().unwrap().pending.contains_key(subscriber));

        release_barrier.wait();
        let outcome = worker.join().unwrap();
        assert!(outcome.is_err());
        assert_eq!(
            scanned_count.load(Ordering::SeqCst),
            0,
            "作废 token 的迟到排队任务不得再执行全量扫描"
        );
        let reg = registry().lock().unwrap();
        assert!(!reg.sessions.contains_key(&project_id));
        assert!(!reg.pending.contains_key(subscriber));
    }

    #[test]
    fn collects_main_and_linked_worktrees_with_uncommitted_changes() {
        fn git(dir: &Path, args: &[&str]) {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .status()
                .expect("run git");
            assert!(status.success(), "git {args:?} failed");
        }
        let base = std::env::temp_dir().join(format!(
            "repomeow-pulse-worktrees-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        let main_dir = base.join("main");
        let linked_dir = base.join("linked");
        std::fs::create_dir_all(main_dir.join("src")).unwrap();
        git(&base, &["init", main_dir.to_str().unwrap()]);
        git(&main_dir, &["config", "user.email", "pulse@example.com"]);
        git(&main_dir, &["config", "user.name", "Pulse"]);
        std::fs::write(main_dir.join("src/a.rs"), "one\ntwo\nthree\n").unwrap();
        git(&main_dir, &["add", "src/a.rs"]);
        git(&main_dir, &["commit", "-m", "init"]);
        git(
            &main_dir,
            &[
                "worktree",
                "add",
                "-b",
                "feature/pulse-test",
                linked_dir.to_str().unwrap(),
            ],
        );

        std::fs::write(main_dir.join("src/a.rs"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
        std::fs::write(linked_dir.join("src/a.rs"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(linked_dir.join("src/b.ts"), "a\nb\nc\nd\n").unwrap();

        let worktrees = collect_worktrees(&crate::path_util::to_forward_slash(&main_dir));
        assert_eq!(worktrees.len(), 2);
        assert!(worktrees[0].is_main);
        assert_eq!(worktrees[1].branch.as_deref(), Some("feature/pulse-test"));
        let scans: Vec<WorktreeScan> = worktrees.into_iter().map(scan_worktree).collect();
        assert_eq!(scans[0].total_lines, 5);
        assert_eq!(scans[1].total_lines, 7);
        let mut store = SeriesStore::default();
        store.apply(&scans);
        assert_eq!(store.snapshot()[0].total_lines, 12);

        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(&main_dir)
            .args(["worktree", "remove", "--force"])
            .arg(&linked_dir)
            .status();
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn directory_scan_skips_generated_and_dependency_dirs() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-pulse-scan-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "fn a() {}\n\nfn b() {}\n").unwrap();
        std::fs::write(dir.join("README.md"), "# not code\n").unwrap();
        std::fs::write(dir.join("node_modules/pkg/index.js"), "let x = 1;\n").unwrap();
        std::fs::write(dir.join("target/debug/gen.rs"), "fn generated() {}\n").unwrap();
        let mut info = fake_worktree(&crate::path_util::to_forward_slash(&dir), "main");
        info.is_main = true;
        let scan = scan_worktree(info);
        assert_eq!(scan.total_lines, 2);
        assert_eq!(scan.code_files, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn dummy_pulse_session(subscribers: &[&str]) -> Arc<PulseSession> {
        let mut store = SeriesStore::default();
        store.apply(&[]);
        let snapshot = build_snapshot(0, "test", "", &store, &[], &[]);
        Arc::new(PulseSession {
            subscribers: Mutex::new(subscribers.iter().map(|s| (*s).to_string()).collect()),
            data: Mutex::new(PulseData {
                project_id: 0,
                project_name: "test".to_string(),
                root_path: String::new(),
                store,
                snapshot,
                markers: Vec::new(),
                reflog_tips: HashMap::new(),
                tags: HashMap::new(),
                worktree_labels: HashMap::new(),
                marker_seq: 0,
            }),
            stop: AtomicBool::new(false),
        })
    }

    fn session_subscribers(session: &Arc<PulseSession>) -> HashSet<String> {
        session.subscribers.lock().unwrap().clone()
    }

    #[test]
    fn window_close_only_removes_matching_window_subscribers_and_keeps_main_card_alive() {
        // 使用独立负数 project_id 避免与并行测试或真实项目 id 冲突。
        let project_id = -98_410_001;
        let window_session = dummy_pulse_session(&[
            "code-pulse-7:floating-a",
            "code-pulse-7:floating-b",
            "code-pulse-17:other-project-window",
            "main:compact-card",
        ]);
        registry()
            .lock()
            .unwrap()
            .sessions
            .insert(project_id, window_session.clone());

        // 悬浮窗销毁清理：只移除 "code-pulse-7:" 前缀的订阅，保留同窗口其它订阅规则外的会话与主窗口订阅。
        remove_window_subscribers(project_id, "code-pulse-7");

        assert!(!window_session.stop.load(Ordering::SeqCst));
        assert!(registry().lock().unwrap().sessions.contains_key(&project_id));
        assert_eq!(
            session_subscribers(&window_session),
            HashSet::from([
                "code-pulse-17:other-project-window".to_string(),
                "main:compact-card".to_string(),
            ])
        );

        // 主窗口卡片退订后才真正停止并移除会话。
        remove_subscriber(project_id, "code-pulse-17:other-project-window");
        assert!(!window_session.stop.load(Ordering::SeqCst));
        remove_subscriber(project_id, "main:compact-card");
        assert!(window_session.stop.load(Ordering::SeqCst));
        assert!(!registry().lock().unwrap().sessions.contains_key(&project_id));
    }

    #[test]
    fn duplicate_unsubscribe_and_window_cleanup_are_idempotent_and_isolated() {
        let project_id = -98_410_002;
        let session = dummy_pulse_session(&["code-pulse-3:float", "main:compact"]);
        registry()
            .lock()
            .unwrap()
            .sessions
            .insert(project_id, session.clone());

        // 悬浮窗先退订自身（组件卸载与窗口销毁重复触发也不影响主窗口）。
        remove_subscriber(project_id, "code-pulse-3:float");
        remove_subscriber(project_id, "code-pulse-3:float");
        remove_window_subscribers(project_id, "code-pulse-3");

        assert!(!session.stop.load(Ordering::SeqCst));
        assert_eq!(
            session_subscribers(&session),
            HashSet::from(["main:compact".to_string()])
        );

        // 主窗口 compact 卡片仍可正常退订并停止后端 watcher 线程。
        remove_subscriber(project_id, "main:compact");
        assert!(session.stop.load(Ordering::SeqCst));
        assert!(!registry()
            .lock()
            .unwrap()
            .sessions
            .contains_key(&project_id));

        // 窗口 label 相近的项目互不串扰（"code-pulse-1:" 不匹配 "code-pulse-11:..."）。
        let prefix_project_id = -98_410_003;
        let prefix_session = dummy_pulse_session(&["code-pulse-1:one", "code-pulse-11:eleven"]);
        registry()
            .lock()
            .unwrap()
            .sessions
            .insert(prefix_project_id, prefix_session.clone());
        remove_window_subscribers(prefix_project_id, "code-pulse-1");
        assert_eq!(
            session_subscribers(&prefix_session),
            HashSet::from(["code-pulse-11:eleven".to_string()])
        );
        remove_subscriber(prefix_project_id, "code-pulse-11:eleven");
        assert!(prefix_session.stop.load(Ordering::SeqCst));
    }

    fn dummy_pulse_data() -> PulseData {
        let mut store = SeriesStore::default();
        store.apply(&[]);
        let snapshot = build_snapshot(0, "test", "", &store, &[], &[]);
        PulseData {
            project_id: 0,
            project_name: "test".to_string(),
            root_path: String::new(),
            store,
            snapshot,
            markers: Vec::new(),
            reflog_tips: HashMap::new(),
            tags: HashMap::new(),
            worktree_labels: HashMap::new(),
            marker_seq: 0,
        }
    }

    #[test]
    fn initial_scan_cancelled_by_window_destroy_never_registers_or_starts_worker() {
        let project_id = -98_410_010;
        let window_label = "code-pulse-9410";
        let subscriber = "code-pulse-9410:early-close";
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();

        let handle = std::thread::spawn(move || {
            subscribe_with(project_id, subscriber, || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(dummy_pulse_data())
            })
        });

        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(registry().lock().unwrap().pending.contains_key(subscriber));

        // 窗口在首次扫描尚未写入 sessions 前销毁：pending 被作废，sessions 仍为空。
        remove_window_subscribers(project_id, window_label);
        {
            let reg = registry().lock().unwrap();
            assert!(!reg.pending.contains_key(subscriber));
            assert!(!reg.sessions.contains_key(&project_id));
        }

        release_tx.send(()).unwrap();
        let outcome = handle.join().unwrap();
        assert!(outcome.is_err());

        // 模拟窗口关闭后 WebView 迟到到达的 unsubscribe（多次）也必须幂等、无副作用。
        remove_subscriber(project_id, subscriber);
        remove_subscriber(project_id, subscriber);
        remove_window_subscribers(project_id, window_label);

        let reg = registry().lock().unwrap();
        assert!(!reg.sessions.contains_key(&project_id));
        assert!(!reg.pending.contains_key(subscriber));
    }

    #[test]
    fn pending_unsubscribe_without_destroy_also_aborts_commit_and_preserves_other_windows() {
        let project_id = -98_410_011;
        let window_label = "code-pulse-9411";
        let subscriber = "code-pulse-9411:toggle-off";
        let existing = dummy_pulse_session(&["main:compact-card"]);
        registry()
            .lock()
            .unwrap()
            .sessions
            .insert(project_id, existing.clone());
        // 已有其它窗口会话时直接复用，不进入 pending；移除该活跃会话以测试 pending 场景。
        remove_subscriber(project_id, "main:compact-card");
        assert!(existing.stop.load(Ordering::SeqCst));
        assert!(!registry()
            .lock()
            .unwrap()
            .sessions
            .contains_key(&project_id));

        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            subscribe_with(project_id, subscriber, || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(dummy_pulse_data())
            })
        });

        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // 用户在扫描途中关闭监听开关（显式 unsubscribe），不需要窗口 Destroyed 也能取消 pending。
        remove_subscriber(project_id, subscriber);
        release_tx.send(()).unwrap();
        assert!(handle.join().unwrap().is_err());
        assert!(!registry()
            .lock()
            .unwrap()
            .sessions
            .contains_key(&project_id));

        // 同窗口与另一窗口的正常订阅仍可随后建立，且引用计数互不干扰。
        let ok_one = subscribe_with(project_id, subscriber, || Ok(dummy_pulse_data())).unwrap();
        let ok_session = ok_one.new_session.expect("first subscriber spawns worker");
        let other_window_sub = "code-pulse-9422:second-window";
        let ok_two = subscribe_with(project_id, other_window_sub, || Ok(dummy_pulse_data())).unwrap();
        assert!(ok_two.new_session.is_none());
        assert_eq!(
            session_subscribers(&ok_session),
            HashSet::from([
                subscriber.to_string(),
                other_window_sub.to_string(),
            ])
        );
        remove_window_subscribers(project_id, window_label);
        assert!(!ok_session.stop.load(Ordering::SeqCst));
        assert_eq!(
            session_subscribers(&ok_session),
            HashSet::from([other_window_sub.to_string()])
        );
        remove_subscriber(project_id, other_window_sub);
        assert!(ok_session.stop.load(Ordering::SeqCst));
        assert!(!registry()
            .lock()
            .unwrap()
            .sessions
            .contains_key(&project_id));
    }

    #[test]
    fn scan_commit_merges_concurrent_session_and_stale_token_cannot_overwrite_newer_pending() {
        let project_id = -98_410_012;
        let first_sub = "code-pulse-9412:first";
        let second_sub = "main:compact-merge";

        // first 扫描期间另一个窗口先完成并建立了活跃 session：first 提交时并入同一 session，
        // 不覆盖 data/stop 也不重复启动 worker。
        let outcome = subscribe_with(project_id, first_sub, || {
            let inner = subscribe_with(project_id, second_sub, || Ok(dummy_pulse_data())).unwrap();
            assert!(inner.new_session.is_some());
            Ok(dummy_pulse_data())
        })
        .unwrap();
        assert!(outcome.new_session.is_none());
        let merged = registry()
            .lock()
            .unwrap()
            .sessions
            .get(&project_id)
            .cloned()
            .unwrap();
        assert_eq!(
            session_subscribers(&merged),
            HashSet::from([first_sub.to_string(), second_sub.to_string()])
        );
        remove_subscriber(project_id, first_sub);
        remove_subscriber(project_id, second_sub);
        assert!(merged.stop.load(Ordering::SeqCst));

        // 同一 subscriber 的两次并发扫描：旧 token 晚到时不得误删或覆盖新 token 的 pending 记录。
        let stale_project = -98_410_013;
        let token1 = match start_subscription(None, stale_project, "code-pulse-9413:dup") {
            SubscribeStart::Pending(token) => token,
            SubscribeStart::AlreadyActive(_) => panic!("expected pending"),
        };
        let token2 = match start_subscription(None, stale_project, "code-pulse-9413:dup") {
            SubscribeStart::Pending(token) => token,
            SubscribeStart::AlreadyActive(_) => panic!("expected pending"),
        };
        assert_ne!(token1, token2);
        assert!(finish_pending_subscription(
            None,
            stale_project,
            "code-pulse-9413:dup",
            token1,
            dummy_pulse_data(),
        )
        .is_err());
        assert!(registry()
            .lock()
            .unwrap()
            .pending
            .contains_key("code-pulse-9413:dup"));
        assert!(finish_pending_subscription(
            None,
            stale_project,
            "code-pulse-9413:dup",
            token2,
            dummy_pulse_data(),
        )
        .is_ok());
        remove_window_subscribers(stale_project, "code-pulse-9413");
        assert!(!registry()
            .lock()
            .unwrap()
            .sessions
            .contains_key(&stale_project));
    }

    #[test]
    fn line_counter_skips_binary_and_ignores_blank_lines() {
        assert_eq!(
            count_non_empty_lines(b"fn main() {}\n\n  \nlet x = 1;\n"),
            2
        );
        assert_eq!(count_non_empty_lines(b"abc\0def\n"), 0);
        assert!(is_code_file(Path::new("src/lib.rs")));
        assert!(!is_code_file(Path::new("README.md")));
        assert!(relative_has_skipped_dir(Path::new(".git/index")));
        assert!(!relative_has_skipped_dir(Path::new("src/lib.rs")));
    }

    #[test]
    fn global_stop_clears_all_subscribers_and_pending_while_refcount_unsubscribe_keeps_others() {
        let project_id = -98_410_021;
        // 引用计数退订：仅移除本实例 subscriber，不影响另一窗口订阅。
        let s1 = dummy_pulse_session(&["main:card", "code-pulse-30:float"]);
        registry()
            .lock()
            .unwrap()
            .sessions
            .insert(project_id, s1.clone());
        assert!(monitoring_info(project_id).active);
        remove_subscriber(project_id, "code-pulse-30:float");
        assert!(is_project_monitoring(project_id));
        assert_eq!(
            session_subscribers(&s1),
            HashSet::from(["main:card".to_string()])
        );

        // 用户主动全局停止：清空所有订阅者与 pending，状态查询返回未监听。
        stop_project_monitoring(project_id);
        assert!(!is_project_monitoring(project_id));
        assert!(monitoring_info(project_id).snapshot.is_none());
        assert!(s1.stop.load(Ordering::SeqCst));
        assert!(registry()
            .lock()
            .unwrap()
            .pending
            .keys()
            .all(|id| !id.starts_with("code-pulse-30:")));
    }

    #[test]
    fn long_commit_marker_detail_is_not_truncated() {
        let long_subject = format!("feat: {}", "很长的提交说明".repeat(60));
        let (kind, detail) =
            classify_reflog_message(&format!("commit: {long_subject}")).expect("commit marker");
        assert_eq!(kind, CodePulseMarkerKind::Commit);
        assert_eq!(detail, long_subject);
        assert!(!detail.contains('…'));
    }

    #[test]
    fn marker_detail_truncates_only_pathological_overflow_on_char_boundary() {
        let exact = "a".repeat(MAX_MARKER_DETAIL_BYTES);
        assert_eq!(clean_marker_detail(&exact), exact);
        assert_eq!(clean_marker_detail(&exact).len(), MAX_MARKER_DETAIL_BYTES);

        let over_ascii = format!("{exact}bcdef");
        let truncated_ascii = clean_marker_detail(&over_ascii);
        assert_eq!(truncated_ascii.len(), MAX_MARKER_DETAIL_BYTES);
        assert_eq!(truncated_ascii, exact);

        // 中文每字 3 字节：16384 不是 3 的倍数，应回退到 16383（5461 个完整汉字）而不 panic/乱码。
        let chinese = "中".repeat(6000);
        let truncated_cn = clean_marker_detail(&chinese);
        assert_eq!(truncated_cn, "中".repeat(5461));
        assert_eq!(truncated_cn.len(), 16_383);

        // 模拟几百 KB 的病态 commit subject：经 reflog 解析后也不超过 16 KiB。
        let pathological = format!("commit: feat: {}", "x".repeat(512 * 1024));
        let (_, detail) = classify_reflog_message(&pathological).expect("commit marker");
        assert_eq!(detail.len(), MAX_MARKER_DETAIL_BYTES);
    }

    #[test]
    fn monitor_state_payloads_serialize_seq_field() {
        let event = serde_json::to_value(CodePulseMonitorEvent {
            project_id: 7,
            active: true,
            seq: 12,
        })
        .unwrap();
        assert_eq!(event["projectId"], 7);
        assert_eq!(event["active"], true);
        assert_eq!(event["seq"], 12);
        assert!(event.get("project_id").is_none());

        let info = serde_json::to_value(CodePulseMonitoringInfo {
            active: false,
            snapshot: None,
            seq: 12,
        })
        .unwrap();
        assert_eq!(info["active"], false);
        assert_eq!(info["seq"], 12);
    }

    #[test]
    fn monitor_seq_is_monotonic_under_concurrent_transitions_and_in_query_snapshot() {
        let project_id = -98_410_030;
        let (seq_a, info_a) = {
            let mut reg = registry().lock().unwrap();
            let seq = next_monitor_seq_locked(&mut reg);
            (seq, (is_project_monitoring_locked(&reg, project_id), reg.next_monitor_seq))
        };
        assert!(!info_a.0);
        assert_eq!(info_a.1, seq_a);
        assert_eq!(monitoring_info(project_id).seq, seq_a);

        // 8 个线程并发做订阅/退订状态变更并在同一临界区内分配 seq、读取 active，记录顺序即分配顺序。
        let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let recorded = recorded.clone();
                std::thread::spawn(move || {
                    for i in 0..40 {
                        let subscriber = format!("thread-{t}:sub-{i}");
                        let mut reg = registry().lock().unwrap();
                        if i % 2 == 0 {
                            if let Some(session) = reg.sessions.get(&project_id).cloned() {
                                insert_subscriber(&session, &subscriber);
                            } else {
                                let session = dummy_pulse_session(&[&subscriber]);
                                reg.sessions.insert(project_id, session);
                            }
                        } else {
                            remove_subscriber_locked(&mut reg, project_id, &subscriber);
                        }
                        let active = is_project_monitoring_locked(&reg, project_id);
                        let seq = next_monitor_seq_locked(&mut reg);
                        recorded.lock().unwrap().push((seq, active));
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }

        let mut entries = recorded.lock().unwrap().clone();
        assert_eq!(entries.len(), 8 * 40);
        for pair in entries.windows(2) {
            assert!(pair[0].0 < pair[1].0, "seq must strictly increase in critical-section order");
        }
        // 按 seq 重排后最后一条状态必须与后端真实监听状态一致（不受 emit 乱序影响的依据）。
        entries.sort_by_key(|(seq, _)| *seq);
        let last_active = entries.last().unwrap().1;
        assert_eq!(last_active, is_project_monitoring(project_id));

        // 只读 queryState 返回当前高水位 seq 与最新 active；后续变更分配更大 seq。
        let info = monitoring_info(project_id);
        assert_eq!(info.active, last_active);
        assert_eq!(info.seq, entries.last().unwrap().0);
        // 最后在同一临界区全局停止并分配新 seq：queryState 返回的 seq 随之推进且 active=false。
        let next_seq = {
            let mut reg = registry().lock().unwrap();
            stop_project_monitoring_locked(&mut reg, project_id);
            let seq = next_monitor_seq_locked(&mut reg);
            assert!(!is_project_monitoring_locked(&reg, project_id));
            seq
        };
        assert!(next_seq > info.seq);
        let stopped_info = monitoring_info(project_id);
        assert!(!stopped_info.active);
        assert!(stopped_info.seq >= next_seq);
    }

    #[test]
    fn reflog_classification_covers_git_operations_and_skips_rebase_steps() {
        assert_eq!(
            classify_reflog_message("checkout: moving from main to feat/a"),
            Some((CodePulseMarkerKind::Branch, "main → feat/a".to_string()))
        );
        assert_eq!(
            classify_reflog_message("merge origin/feat: Fast-forward"),
            Some((CodePulseMarkerKind::Merge, "origin/feat".to_string()))
        );
        assert_eq!(
            classify_reflog_message("pull origin main: Fast-forward").map(|item| item.0),
            Some(CodePulseMarkerKind::Pull)
        );
        assert_eq!(
            classify_reflog_message("reset: moving to HEAD~2"),
            Some((CodePulseMarkerKind::Reset, "HEAD~2".to_string()))
        );
        assert_eq!(
            classify_reflog_message("rebase (start): checkout main"),
            Some((CodePulseMarkerKind::Rebase, "main".to_string()))
        );
        assert!(classify_reflog_message("rebase (pick): deadbeef message").is_none());
    }

    #[test]
    fn reflog_cursor_and_tags_only_report_events_after_baseline() {
        fn git(dir: &Path, args: &[&str]) -> String {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .expect("run git");
            assert!(output.status.success(), "git {args:?} failed: {output:?}");
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        let dir = std::env::temp_dir().join(format!(
            "repomeow-pulse-markers-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        git(&dir, &["init"]);
        git(&dir, &["config", "user.email", "pulse@example.com"]);
        git(&dir, &["config", "user.name", "Pulse"]);
        std::fs::write(dir.join("src/a.rs"), "one\ntwo\nthree\n").unwrap();
        git(&dir, &["add", "src/a.rs"]);
        git(&dir, &["commit", "-m", "initial commit"]);

        let path_str = crate::path_util::to_forward_slash(&dir);
        let baseline_tip = open_repo(&path_str)
            .unwrap()
            .unwrap()
            .reflog("HEAD")
            .ok()
            .and_then(|reflog| reflog.get(0).map(|entry| reflog_entry_key(&entry)))
            .unwrap_or_default();
        assert_eq!(
            collect_reflog_events(&path_str, &baseline_tip).1,
            Vec::new(),
            "baseline history must not be replayed"
        );

        git(
            &dir,
            &["commit", "--allow-empty", "-m", "empty marker commit"],
        );
        git(&dir, &["checkout", "-b", "feature/pulse-markers"]);
        git(&dir, &["reset", "--hard", "HEAD~1"]);
        git(&dir, &["tag", "v9.9.9"]);

        let (next_tip, events) = collect_reflog_events(&path_str, &baseline_tip);
        let kinds: Vec<CodePulseMarkerKind> = events.iter().map(|(_, kind, _, _)| *kind).collect();
        assert_eq!(
            kinds,
            vec![
                CodePulseMarkerKind::Commit,
                CodePulseMarkerKind::Branch,
                CodePulseMarkerKind::Reset,
            ]
        );
        assert_eq!(events[0].1, CodePulseMarkerKind::Commit);
        assert_eq!(events[0].2, "empty marker commit");
        assert!(events[1].2.ends_with("→ feature/pulse-markers"));
        assert_eq!(events[2].2, "HEAD~1");
        assert!(collect_reflog_events(&path_str, &next_tip).1.is_empty());
        assert_eq!(
            collect_tags(&path_str).get("v9.9.9").map(String::as_str),
            Some(git(&dir, &["rev-parse", "refs/tags/v9.9.9"]).as_str())
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
