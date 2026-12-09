//! 文件树变更监听:递归 notify 监听根目录,变更去抖后 emit `files://tree-changed`。
//! 与 walk.rs 的资产缓存监听相互独立:那里只关心 package.json/yaml/ignore 规则,
//! 这里关心目录结构的任意增删(前端文件树局部刷新用)。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use notify::event::{EventKind, ModifyKind};
use notify::Watcher;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error::{AppError, AppResult, ErrorCode};

/// 变更去抖窗口:git checkout / npm install 等批量变更合并为一次刷新事件
const DEBOUNCE: Duration = Duration::from_millis(400);
/// 单次上报的相对路径上限:超过即视为大规模变更,前端改为全量刷新
const MAX_REPORT_PATHS: usize = 200;
/// 限制同时保活的递归监听器，避免资源无限增长。
const MAX_TREE_WATCHERS: usize = 64;

fn watcher_limit_reached(current: usize, already_watched: bool) -> bool {
    !already_watched && current >= MAX_TREE_WATCHERS
}

pub const TREE_CHANGED_EVENT: &str = "files://tree-changed";

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TreeChangedPayload {
    /// 监听根目录(`/` 分隔,已归一化)
    root: String,
    /// 变更的仓库相对路径(`/` 分隔,去重);空数组表示事件过多/丢失,前端全量刷新
    paths: Vec<String>,
}

#[derive(Default)]
struct PendingChanges {
    paths: Vec<PathBuf>,
    /// 事件缓冲区溢出(paths 为空)或累计超限:放弃明细,上报全量刷新
    overflow: bool,
}

struct WatchState {
    /// 仅持有保活:drop 即注销递归监听
    _watcher: notify::RecommendedWatcher,
}

static TREE_WATCHERS: OnceLock<Mutex<HashMap<PathBuf, WatchState>>> = OnceLock::new();

/// 为根目录安装(幂等)文件树变更监听。
/// 安装失败返回 Err,前端静默降级为不自动刷新;重复调用同一根目录不叠加监听。
pub(super) fn watch_project_files(app: AppHandle, root: String) -> AppResult<()> {
    let root_path = crate::path_util::clean(Path::new(&root));
    if !root_path.is_dir() {
        return Err(AppError::coded(ErrorCode::InvalidPath, root));
    }
    let watchers = TREE_WATCHERS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = watchers.lock().unwrap();
    let already_watched = map.contains_key(&root_path);
    if watcher_limit_reached(map.len(), already_watched) {
        return Err(AppError::coded(ErrorCode::IoError, "文件监听器数量已达上限"));
    }
    if already_watched {
        return Ok(());
    }

    let pending = Arc::new(Mutex::new(PendingChanges::default()));
    let scheduled = Arc::new(AtomicBool::new(false));
    let cb_pending = Arc::clone(&pending);
    let cb_scheduled = Arc::clone(&scheduled);
    let cb_root = root_path.clone();
    let cb_app = app.clone();

    let mut watcher = notify::recommended_watcher(move |res| {
        let Ok(event) = res else { return };
        record_event(&cb_pending, &cb_root, &event);
        // 去抖:窗口内首个事件安排一次延迟 flush,期间事件只累积;
        // store(false) 先于取 pending,窗口后到达的事件会再排一轮,不会丢
        if !cb_scheduled.swap(true, Ordering::SeqCst) {
            let flush_pending = Arc::clone(&cb_pending);
            let flush_scheduled = Arc::clone(&cb_scheduled);
            let flush_root = cb_root.clone();
            let flush_app = cb_app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(DEBOUNCE);
                flush_scheduled.store(false, Ordering::SeqCst);
                flush(&flush_app, &flush_root, &flush_pending);
            });
        }
    })
    .map_err(|e| AppError::coded(ErrorCode::IoError, format!("创建文件监听器失败: {e}")))?;

    watcher
        .watch(&root_path, notify::RecursiveMode::Recursive)
        .map_err(|e| AppError::coded(ErrorCode::IoError, format!("监听安装失败: {e}")))?;
    map.insert(root_path, WatchState { _watcher: watcher });
    Ok(())
}

/// 注销根目录的文件树监听(幂等,未监听时为空操作)
pub(super) fn unwatch_project_files(root: String) -> AppResult<()> {
    let root_path = crate::path_util::clean(Path::new(&root));
    if let Some(watchers) = TREE_WATCHERS.get() {
        // watcher 随条目移除 drop,递归监听随之注销
        watchers.lock().unwrap().remove(&root_path);
    }
    Ok(())
}

/// 事件是否属于「目录结构级」变更(会改变文件树的可视结构)。
/// `path` 为事件涉及的变更路径;`None` 表示事件没有路径(缓冲区溢出/丢失),无法逐路径判定。
///
/// - 访问类(打开/关闭句柄)与元数据(权限/时间戳)永不影响层级结构 → 丢弃,
///   避免「每保存一次正文就刷新整层文件树」。
/// - 正文写入(`Modify(Data)`)通常只改文件内容,唯一例外是 ignore 规则文件
///   (`.gitignore` / `.ignore`,含嵌套目录下的同名文件):它决定条目是否被排除
///   (`list_project_files` 的 `ignored` 口径),等于文件树的**可视结构**变了,必须上报;
///   无路径时无法判定,按内容写入处理(放弃这次刷新)。
/// - 创建/删除/改名/`Any`/`Other`/未知种类一律保留:宁可多报一次(前端结构签名比对
///   会丢弃无变化的一轮),也不能漏掉真实的结构变化。
///
/// 注意各平台的 kind 映射差异(直接影响上面这条判定的有效性):
/// - Linux inotify:`IN_MODIFY`→`Modify(Data)`、`IN_CLOSE_WRITE`→`Access(Close)`、
///   `IN_ATTRIB`→`Modify(Metadata)`,正文保存过滤后完全消音。
/// - macOS FSEvents:正文保存会额外报一个 `Create(File)`,过滤不干净。
/// - Windows `ReadDirectoryChangesW`:`FILE_ACTION_MODIFIED`→`Modify(ModifyKind::Any)`
///   (不是 `Data`),所以正文保存仍按结构级上报。
///
/// macOS/Windows 这两类多报出的重列由前端「重列后先比结构签名、相同就不 setState」兜底,
/// 两者缺一不可。
fn is_structure_event(kind: &EventKind, path: Option<&Path>) -> bool {
    match kind {
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => false,
        EventKind::Modify(ModifyKind::Data(_)) => path.is_some_and(is_ignore_rule_path),
        _ => true,
    }
}

/// 是否是 ignore 规则文件(项目根或任意嵌套目录下的 `.gitignore` / `.ignore`);
/// 这两个文件的正文决定了同目录及以下条目的 `ignored`(灰显)口径
fn is_ignore_rule_path(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some(".gitignore" | ".ignore")
    )
}

/// 累积单条事件:只记录 `.git` 之外的、会改变文件树可视结构的事件;
/// paths 为空(缓冲区溢出)或累计超限时转 overflow,明细不再有意义,
/// flush 时上报空 paths 让前端全量刷新
fn record_event(pending: &Mutex<PendingChanges>, root: &Path, event: &notify::Event) {
    let mut p = pending.lock().unwrap();
    if p.overflow {
        return;
    }
    if event.paths.is_empty() {
        // 无路径可判:只有绝不会改变结构的种类(访问/元数据/正文写入)才可丢弃
        if !is_structure_event(&event.kind, None) {
            return;
        }
        p.overflow = true;
        p.paths.clear();
        return;
    }
    for path in &event.paths {
        if is_inside_git(path) || !is_structure_event(&event.kind, Some(path)) {
            continue;
        }
        if p.paths.len() >= MAX_REPORT_PATHS {
            p.overflow = true;
            p.paths.clear();
            return;
        }
        p.paths
            .push(path.strip_prefix(root).unwrap_or(path).to_path_buf());
    }
}

/// 路径是否位于 .git 内:树不展示 .git(list_project_files 跳过),其内部变更无需刷新
fn is_inside_git(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, Component::Normal(name) if name == ".git"))
}

/// 去抖窗口结束后上报:相对路径统一为 `/` 分隔并去重;overflow 时 paths 为空
fn flush(app: &AppHandle, root: &Path, pending: &Mutex<PendingChanges>) {
    let taken = {
        let mut p = pending.lock().unwrap();
        std::mem::take(&mut *p)
    };
    let mut paths: Vec<String> = taken
        .paths
        .iter()
        .map(|p| crate::path_util::to_forward_slash(p))
        .collect();
    paths.sort();
    paths.dedup();
    let payload = TreeChangedPayload {
        root: crate::path_util::to_forward_slash(root),
        paths: if taken.overflow { Vec::new() } else { paths },
    };
    let _ = app.emit(TREE_CHANGED_EVENT, payload);
}

#[cfg(test)]
mod hardening_tests {
    use super::*;
    use notify::event::{
        AccessKind, AccessMode, CreateKind, DataChange, EventKind, MetadataKind, ModifyKind,
        RemoveKind, RenameMode,
    };

    #[test]
    fn watcher_limit_preserves_idempotency() {
        assert!(!watcher_limit_reached(MAX_TREE_WATCHERS - 1, false));
        assert!(watcher_limit_reached(MAX_TREE_WATCHERS, false));
        assert!(!watcher_limit_reached(MAX_TREE_WATCHERS, true));
    }

    #[test]
    fn large_single_event_is_bounded() {
        let pending = Mutex::new(PendingChanges::default());
        let mut event = notify::Event::new(notify::EventKind::Any);
        event.paths = (0..MAX_REPORT_PATHS + 1).map(|i| PathBuf::from(format!("/root/{i}"))).collect();
        record_event(&pending, Path::new("/root"), &event);
        let pending = pending.lock().unwrap();
        assert!(pending.overflow);
        assert!(pending.paths.is_empty());
    }

    fn event_with(kind: EventKind, path: &str) -> notify::Event {
        let mut event = notify::Event::new(kind);
        event.paths = vec![PathBuf::from(path)];
        event
    }

    /// 保存正文只产生 Data/元数据/访问事件:一条路径都不上报(树不刷新)
    #[test]
    fn content_writes_are_not_reported() {
        for kind in [
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
        ] {
            let pending = Mutex::new(PendingChanges::default());
            record_event(
                &pending,
                Path::new("/root"),
                &event_with(kind, "/root/src/main.rs"),
            );
            let pending = pending.lock().unwrap();
            assert!(pending.paths.is_empty(), "{kind:?} 不应上报路径");
            assert!(!pending.overflow);
        }
    }

    /// 增删改名仍要上报:结构变更必须能体现到文件树
    #[test]
    fn structure_events_are_reported() {
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Remove(RemoveKind::Folder),
            EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
            EventKind::Any,
        ] {
            let pending = Mutex::new(PendingChanges::default());
            record_event(
                &pending,
                Path::new("/root"),
                &event_with(kind, "/root/src/new.rs"),
            );
            let pending = pending.lock().unwrap();
            assert_eq!(
                pending.paths,
                vec![PathBuf::from("src/new.rs")],
                "{kind:?} 应上报"
            );
        }
    }

    /// ignore 规则文件的正文写入会改条目的 ignored 口径(可视结构变了):必须上报,
    /// 包括任意嵌套目录下的 .gitignore / .ignore
    #[test]
    fn ignore_rule_content_writes_are_reported() {
        for path in [
            "/root/.gitignore",
            "/root/.ignore",
            "/root/pkg/sub/.gitignore",
            "/root/pkg/sub/.ignore",
        ] {
            let pending = Mutex::new(PendingChanges::default());
            record_event(
                &pending,
                Path::new("/root"),
                &event_with(EventKind::Modify(ModifyKind::Data(DataChange::Any)), path),
            );
            let pending = pending.lock().unwrap();
            assert_eq!(
                pending.paths,
                vec![PathBuf::from(path.strip_prefix("/root/").unwrap())],
                "{path} 的正文写入应上报"
            );
        }
    }

    /// 相名的非规则文件(如 .gitignore.bak / gitignore / .gitignore/ 下的普通文件)
    /// 以及普通文件正文写入继续被过滤
    #[test]
    fn non_rule_content_writes_stay_filtered() {
        for path in [
            "/root/src/main.rs",
            "/root/.gitignore.bak",
            "/root/gitignore",
            "/root/.gitignore/child.txt",
        ] {
            let pending = Mutex::new(PendingChanges::default());
            record_event(
                &pending,
                Path::new("/root"),
                &event_with(
                    EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                    path,
                ),
            );
            let pending = pending.lock().unwrap();
            assert!(pending.paths.is_empty(), "{path} 的正文写入应被过滤");
        }
    }

    /// 无路径(缓冲区溢出/丢失)的事件:访问/元数据/正文写入不触发全量刷新,其余照旧
    #[test]
    fn pathless_events_follow_structure_semantics() {
        let non_structural = [
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
            EventKind::Access(AccessKind::Any),
        ];
        for kind in non_structural {
            let pending = Mutex::new(PendingChanges::default());
            record_event(&pending, Path::new("/root"), &notify::Event::new(kind));
            let pending = pending.lock().unwrap();
            assert!(!pending.overflow, "{kind:?} 无路径时不应转全量刷新");
        }

        let pending = Mutex::new(PendingChanges::default());
        record_event(
            &pending,
            Path::new("/root"),
            &notify::Event::new(EventKind::Any),
        );
        let pending = pending.lock().unwrap();
        assert!(pending.overflow, "无路径的 Any 仍按全量刷新处理");
    }
}
