//! 资源库存储层:文件布局、进程内互斥、原子写、JSON 读写。
//!
//! 互斥:进程内 `Mutex` + 数据根下 `resource-op.lock` 的 OS 文件锁跨进程互斥
//! (崩溃由 OS 释放锁,固定先 Mutex 后文件锁)。git 网络操作另有 `mod.rs`
//! 里的异步 `SYNC_LOCK` 串行化,避免并发 fetch/push 争抢 refs。
//!
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use serde::de::DeserializeOwned;
use tauri::AppHandle;

use super::super::assets::deployment_io::{SkillTree, atomic_write, safe_path};
use super::errors::{RlError, RlResult, codes};
use super::models::{LibraryMeta, LibraryState, McpServer, SkillLibrary};

pub const LIBRARY_DIR_NAME: &str = "resource-library";
pub const FILE_LIBRARY: &str = "library.json";
pub const FILE_SKILLS: &str = "skills.json";
pub const FILE_MCP: &str = "mcp.json";
pub const DIR_SKILLS: &str = "skills";
pub const SKILL_BODY_FILE: &str = "SKILL.md";
/// 同步状态文件名后缀:存于库目录**之外**(root 的父目录),不入 git,
/// 否则同步一结束工作区立即变脏
pub const STATE_FILE_SUFFIX: &str = "-state.json";

/// 技能目录名安全规则:1~64 字符,首字符字母数字或下划线,余下仅字母数字与 - _ .
/// (禁止路径分隔符/`.` 开头/`.` `..`,防目录穿越与隐藏目录)
pub fn is_safe_directory(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == '_')
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// 仓库内相对路径白名单(`/` 分隔):拒绝空段、`.`/`..`、绝对路径与首尾分隔符,
/// 组件级校验防目录穿越;市场下载与 write_skill_files 共用
pub fn is_safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.ends_with('/')
        && path
            .split('/')
            .all(|part| part != ".." && part != "." && is_safe_directory_component(part))
}

fn is_safe_directory_component(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 100
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// 进程内互斥:与跨进程 OS 文件锁固定按「先进程内 Mutex、后 OS 文件锁」顺序获取。
static OP_LOCK: Mutex<()> = Mutex::new(());

/// 同时持有进程内互斥与 `<data_root>/resource-op.lock` 文件锁的临界区 guard。
/// OS 锁在进程崩溃时由系统释放;文件本身保留,无需删除。
pub struct ResourceOpGuard {
    _process: MutexGuard<'static, ()>,
    _file: File,
}

/// 对指定数据根获取跨进程资源操作锁。临界区内只做本地落盘与 revision 校验,
/// git fetch/push、URL 克隆等网络操作必须在释放本 guard 后执行。
pub(crate) fn lock_op_at(data_root: &Path) -> RlResult<ResourceOpGuard> {
    let process = OP_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let file = crate::data_sync::lock_file(&data_root.join("resource-op.lock"))?;
    Ok(ResourceOpGuard {
        _process: process,
        _file: file,
    })
}

/// 以资源库目录的父目录作为数据根,保证库写与项目/全局部署写使用同一把跨进程锁。
pub(crate) fn lock_op_for_library(library: &Library) -> RlResult<ResourceOpGuard> {
    let data_root = library.root().parent().unwrap_or_else(|| library.root());
    lock_op_at(data_root)
}

/// 全局资源库:所有命令经 `Library::app` 拿到 `~/.repomeow/resource-library`
#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    /// 应用级资源库根目录(`~/.repomeow/resource-library`)
    pub fn app(app: &AppHandle) -> RlResult<Self> {
        let root =
            crate::app_data_dir(app).map_err(|e| RlError::coded("io_error", e.to_string()))?;
        Ok(Self::new(root.join(LIBRARY_DIR_NAME)))
    }

    /// 任意根目录(测试用)
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// CLI 只读访问，不调用 ensure，避免创建目录、索引或 Git 仓库。
    pub(crate) fn from_data_dir(data: &Path) -> Self {
        Self::new(data.join(LIBRARY_DIR_NAME))
    }

    fn index_or_empty<T: DeserializeOwned + Default>(&self, file: &str) -> RlResult<T> {
        safe_path(&self.root, file)?;
        match self.read_plain_json(file) {
            Err(RlError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
            result => result,
        }
    }

    pub(crate) fn skills(&self) -> RlResult<SkillLibrary> {
        self.index_or_empty(FILE_SKILLS)
    }

    pub(crate) fn servers(&self) -> RlResult<Vec<McpServer>> {
        self.index_or_empty(FILE_MCP)
    }

    pub(crate) fn skill_files(&self, directory: &str) -> RlResult<Vec<(String, usize)>> {
        let root = self.skill_dir(directory)?;
        if !root.try_exists()? {
            return Ok(Vec::new());
        }
        let tree = super::super::assets::deployment_io::read_tree(&root)?;
        Ok(tree
            .into_iter()
            .map(|(path, file)| (path, file.bytes.len()))
            .collect())
    }

    pub(crate) fn skill_text(&self, directory: &str, path: &str) -> RlResult<String> {
        if path.is_empty()
            || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            || path.contains('\\')
        {
            return Err(RlError::coded(codes::DIRECTORY_INVALID, path));
        }
        let target = safe_path(&self.skill_dir(directory)?, path)?;
        let meta = fs::metadata(&target)?;
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            return Err(RlError::coded(
                "invalid_file",
                "仅支持 1 MiB 以内的文本文件",
            ));
        }
        Ok(fs::read_to_string(target)?)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 目录是否存在且非空(import 冲突判定用)
    #[cfg(test)]
    pub fn has_content(&self) -> bool {
        fs::read_dir(&self.root)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false)
    }

    /// 建目录并播种默认文件(library.json / skills.json / mcp.json / skills/)
    pub fn ensure(&self) -> RlResult<()> {
        for rel in [
            DIR_SKILLS,
            FILE_LIBRARY,
            FILE_SKILLS,
            FILE_MCP,
            ".git",
            ".gitignore",
        ] {
            safe_path(&self.root, rel)?;
        }
        fs::create_dir_all(self.root.join(DIR_SKILLS))?;
        if !self.root.join(FILE_LIBRARY).exists() {
            self.write_meta(&LibraryMeta::default())?;
        }
        if !self.root.join(FILE_SKILLS).exists() {
            self.write_plain_json(FILE_SKILLS, &SkillLibrary::default())?;
        }
        if !self.root.join(FILE_MCP).exists() {
            self.write_plain_json(FILE_MCP, &Vec::<McpServer>::new())?;
        }
        Ok(())
    }

    // ── meta(library.json,git 跟踪)───────────────────────────

    pub fn meta(&self) -> RlResult<LibraryMeta> {
        let bytes = fs::read(self.root.join(FILE_LIBRARY))?;
        let text = std::str::from_utf8(&bytes).map_err(|e| RlError::corrupt(FILE_LIBRARY, e))?;
        serde_json::from_str(text).map_err(|e| RlError::corrupt(FILE_LIBRARY, e))
    }

    pub fn write_meta(&self, meta: &LibraryMeta) -> RlResult<()> {
        let mut text =
            serde_json::to_string_pretty(meta).map_err(|e| RlError::corrupt(FILE_LIBRARY, e))?;
        text.push('\n');
        atomic_write(&safe_path(&self.root, FILE_LIBRARY)?, text.as_bytes())
    }

    // ── 同步状态(仓库外,不入 git)──────────────────────────────────────

    /// 状态文件路径:`<库目录父目录>/<库目录名>-state.json`
    /// (应用侧即 `~/.repomeow/resource-library-state.json`)
    pub fn state_path(&self) -> PathBuf {
        let name = self
            .root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(LIBRARY_DIR_NAME);
        self.root
            .parent()
            .unwrap_or(&self.root)
            .join(format!("{name}{STATE_FILE_SUFFIX}"))
    }

    /// 读取同步状态;文件缺失/损坏时容错回默认(状态仅为提示性)
    pub fn read_state(&self) -> LibraryState {
        let path = self.state_path();
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("[resource-library] 状态文件解析失败({e}),回退默认");
                LibraryState::default()
            }),
            Err(_) => LibraryState::default(),
        }
    }

    /// 记录最近一次同步结果(写仓库外状态文件,不触碰 git 跟踪内容)
    pub fn record_sync(&self, record: &super::models::SyncRecord) -> RlResult<()> {
        let state = LibraryState {
            last_sync: Some(record.clone()),
        };
        let mut text =
            serde_json::to_string_pretty(&state).map_err(|e| RlError::corrupt("state.json", e))?;
        text.push('\n');
        atomic_write(&self.state_path(), text.as_bytes())
    }

    // ── JSON──────────────────────

    pub fn read_plain_json<T: DeserializeOwned>(&self, rel: &str) -> RlResult<T> {
        let bytes = fs::read(self.root.join(rel))?;
        let text = std::str::from_utf8(&bytes).map_err(|e| RlError::corrupt(rel, e))?;
        serde_json::from_str(text).map_err(|e| RlError::corrupt(rel, e))
    }

    pub fn write_plain_json<T: Serialize>(&self, rel: &str, value: &T) -> RlResult<()> {
        let mut text = serde_json::to_string_pretty(value).map_err(|e| RlError::corrupt(rel, e))?;
        text.push('\n');
        atomic_write(&safe_path(&self.root, rel)?, text.as_bytes())
    }

    /// 读取本地 MCP 定义。
    pub fn read_mcp_json<T: DeserializeOwned>(&self) -> RlResult<T> {
        self.read_plain_json(FILE_MCP)
    }

    /// 以JSON 保存 MCP 定义。
    pub fn write_mcp_json<T: Serialize>(&self, value: &T) -> RlResult<()> {
        self.write_plain_json(FILE_MCP, value)
    }

    // ── 技能正文(skills/<directory>/SKILL.md)───────────────────

    /// 正文路径;directory 必须是安全目录名(调用方校验后传入)
    pub fn body_path(&self, directory: &str) -> RlResult<PathBuf> {
        if !is_safe_directory(directory) {
            return Err(RlError::coded(
                codes::DIRECTORY_INVALID,
                directory.to_string(),
            ));
        }
        safe_path(
            &self.root,
            &format!("{DIR_SKILLS}/{directory}/{SKILL_BODY_FILE}"),
        )
    }

    pub fn read_body(&self, directory: &str) -> RlResult<Vec<u8>> {
        let path = self.body_path(directory)?;
        match fs::read(&path) {
            Ok(data) => Ok(data),
            // 未写正文 = 空内容(技能创建时可不带正文)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn write_body(&self, directory: &str, content: &str) -> RlResult<()> {
        let path = self.body_path(directory)?;
        atomic_write(&path, content.as_bytes())
    }

    /// 技能目录根(skills/<directory>):严格校验单层安全目录名并拒绝符号链接父链/越界。
    /// 所有删除、重命名、迁移与替换库目录的入口都必须经此解析,禁止直接 join 索引字符串。
    pub fn skill_dir(&self, directory: &str) -> RlResult<PathBuf> {
        if !is_safe_directory(directory) {
            return Err(RlError::coded(
                codes::DIRECTORY_INVALID,
                directory.to_string(),
            ));
        }
        safe_path(&self.root, &format!("{DIR_SKILLS}/{directory}"))
    }

    /// 分配新目录时不能只看索引。目录、空目录和悬空链接均属于占用。
    pub(super) fn vacant_skill_dir(&self, directory: &str) -> RlResult<PathBuf> {
        let path = self.skill_dir(directory)?;
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
            Err(e) => Err(e.into()),
            Ok(_) => Err(RlError::coded(codes::DIRECTORY_CONFLICT, directory)),
        }
    }

    /// 完整预检之后才在同一文件系统暂存；独占创建，杜绝覆盖别名或已存在的对象。
    pub(super) fn publish_skill(
        &self,
        directory: &str,
        body: &str,
        tree: &SkillTree,
    ) -> RlResult<()> {
        use std::io::Write;
        let dest = self.vacant_skill_dir(directory)?;
        safe_path(&self.root, FILE_SKILLS)?;
        safe_path(&dest, SKILL_BODY_FILE)?;
        for rel in tree.keys() {
            safe_path(&dest, rel)?;
        }
        let stage = safe_path(
            &self.root,
            &format!("{DIR_SKILLS}/.{}", super::ops::new_id("stage")),
        )?;
        fs::create_dir(&stage)?;
        let result = (|| {
            atomic_write(&safe_path(&stage, SKILL_BODY_FILE)?, body.as_bytes())?;
            for (rel, file) in tree {
                if rel == SKILL_BODY_FILE {
                    continue;
                }
                let path = safe_path(&stage, rel)?;
                fs::create_dir_all(path.parent().expect("skill file has parent"))?;
                let mut out = fs::File::create_new(&path)?;
                out.write_all(&file.bytes)?;
                out.set_permissions(file.permissions.clone())?;
            }
            self.vacant_skill_dir(directory)?;
            fs::rename(&stage, dest)?;
            Ok(())
        })();
        if result.is_err() {
            remove_dir_tolerating_readonly(&stage)?;
        }
        result
    }

    /// 市场技能的多文件写入:在 skills/<directory>/ 下按相对路径逐文件原子落盘,
    /// 路径经 is_safe_relative_path 白名单校验,防目录穿越
    pub fn write_skill_files(&self, directory: &str, files: &[(String, String)]) -> RlResult<()> {
        if !is_safe_directory(directory) {
            return Err(RlError::coded(
                codes::DIRECTORY_INVALID,
                directory.to_string(),
            ));
        }
        for (path, contents) in files {
            if !is_safe_relative_path(path) {
                return Err(RlError::coded(codes::DIRECTORY_INVALID, path.clone()));
            }
            let target = safe_path(&self.root, &format!("{DIR_SKILLS}/{directory}/{path}"))?;
            atomic_write(&target, contents.as_bytes())?;
        }
        Ok(())
    }

    pub fn write_skill_bytes(&self, directory: &str, files: &[(String, Vec<u8>)]) -> RlResult<()> {
        if !is_safe_directory(directory) {
            return Err(RlError::coded(
                codes::DIRECTORY_INVALID,
                directory.to_string(),
            ));
        }
        for (path, contents) in files {
            if !is_safe_relative_path(path) {
                return Err(RlError::coded(codes::DIRECTORY_INVALID, path.clone()));
            }
            let target = safe_path(&self.root, &format!("{DIR_SKILLS}/{directory}/{path}"))?;
            atomic_write(&target, contents)?;
        }
        Ok(())
    }

    /// 技能目录重命名(directory 变化时迁移正文):旧/新名均校验为单层安全目录,
    /// 经 safe_path 解析(拒绝符号链接与越界),且目标必须未被任何已有目录或文件占用。
    pub fn rename_skill_dir(&self, from: &str, to: &str) -> RlResult<()> {
        let from_path = self.skill_dir(from)?;
        let to_path = self.skill_dir(to)?;
        if from == to {
            return Ok(());
        }
        if !from_path.exists() {
            return Ok(());
        }
        self.vacant_skill_dir(to)?;
        fs::create_dir_all(to_path.parent().expect("skills 目录恒有父级"))?;
        fs::rename(&from_path, &to_path)?;
        Ok(())
    }

    pub fn remove_skill_dir(&self, directory: &str) -> RlResult<()> {
        let dir = self.skill_dir(directory)?;
        remove_dir_tolerating_readonly(&dir)
    }

    // ── 备份 / 整库清除 ────────────────────────────────────────────────

    /// 整库备份目录(父目录下):`<库目录名>.backup-<ts>`
    #[cfg(test)]
    pub fn backup_dir(&self, ts: i64) -> PathBuf {
        let name = self
            .root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(LIBRARY_DIR_NAME);
        self.root
            .parent()
            .unwrap_or(&self.root)
            .join(format!("{name}.backup-{ts}"))
    }

    #[cfg(test)]
    pub fn clear_all(&self) -> RlResult<()> {
        if self.root.exists() {
            remove_dir_tolerating_readonly(&self.root)?;
        }
        fs::create_dir_all(&self.root)?;
        Ok(())
    }
}

#[cfg(windows)]
fn clear_readonly_recursive(root: &Path) {
    fn visit(path: &Path) {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return;
        };
        if super::super::assets::deployment_io::is_link(&meta) {
            return;
        }
        if meta.is_dir() {
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    visit(&entry.path());
                }
            }
        }
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)] // 仅 Windows:清只读位以便删除
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
    visit(root);
}

#[cfg(not(windows))]
fn clear_readonly_recursive(_root: &Path) {}

/// 删除目录;Windows 下 git 对象文件只读,先清只读位再删(照抄 wiki 语义)
pub fn remove_dir_tolerating_readonly(dir: &Path) -> RlResult<()> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => {
            clear_readonly_recursive(dir);
            match fs::remove_dir_all(dir) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time_util::now_ts_nanos;

    fn temp_lib(name: &str) -> (Library, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "repomeow-rl-store-{name}-{}-{}",
            std::process::id(),
            now_ts_nanos()
        ));
        let lib = Library::new(root.clone());
        lib.ensure().unwrap();
        (lib, root)
    }

    #[test]
    fn ensure_seeds_plaintext_defaults() {
        let (lib, root) = temp_lib("seed");
        let meta = lib.meta().unwrap();
        assert_eq!(meta.version, 1);
        let skills: SkillLibrary = lib.read_plain_json(FILE_SKILLS).unwrap();
        assert!(skills.groups.is_empty() && skills.skills.is_empty());
        let mcp: Vec<McpServer> = lib.read_mcp_json().unwrap();
        assert!(mcp.is_empty());
        assert!(root.join(DIR_SKILLS).is_dir());
    }

    #[test]
    fn safe_directory_rules() {
        assert!(is_safe_directory("sk_ab12"));
        assert!(is_safe_directory("my-skill.v2"));
        assert!(is_safe_directory("_x"));
        assert!(!is_safe_directory(""));
        assert!(!is_safe_directory("."));
        assert!(!is_safe_directory(".."));
        assert!(!is_safe_directory(".hidden"));
        assert!(!is_safe_directory("a/b"));
        assert!(!is_safe_directory("a\\b"));
        assert!(!is_safe_directory("空格"));
        assert!(!is_safe_directory(&"x".repeat(65)));
    }

    #[test]
    fn state_file_lives_outside_repo_and_records_sync() {
        let (lib, root) = temp_lib("state");
        let state_path = lib.state_path();
        assert_eq!(state_path.parent().unwrap(), root.parent().unwrap());
        assert_ne!(state_path, root.join("library.json"));
        // 初始无文件 → 默认
        assert!(lib.read_state().last_sync.is_none());
        let record = super::super::models::SyncRecord {
            at: 123,
            ok: true,
            error_code: None,
            error_message: None,
            ahead: 1,
            behind: 0,
            diverged: false,
        };
        lib.record_sync(&record).unwrap();
        assert!(state_path.exists());
        assert_eq!(lib.read_state().last_sync.unwrap().at, 123);
        // 损坏容错
        fs::write(&state_path, b"{broken").unwrap();
        assert!(lib.read_state().last_sync.is_none());
    }

    #[test]
    fn atomic_write_replaces_existing_file_repeatedly() {
        let (lib, root) = temp_lib("atomic");
        for i in 0..5 {
            let data: SkillLibrary = serde_json::from_str(&format!(
                r#"{{"groups":[],"skills":[{{"id":"s{i}","directory":"s{i}","name":"第{i}次","groupIds":[],"sortOrder":0,"createdAt":1,"updatedAt":1}}]}}"#
            ))
            .unwrap();
            lib.write_plain_json(FILE_SKILLS, &data).unwrap();
        }
        let back: SkillLibrary = lib.read_plain_json(FILE_SKILLS).unwrap();
        assert_eq!(back.skills[0].name, "第4次");
        // 无 tmp/bak 残留
        for entry in fs::read_dir(&root).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            assert!(!name.contains("repomeow-tmp") && !name.contains("repomeow-bak"));
        }
    }

    #[test]
    fn body_roundtrip_via_directory_plaintext() {
        let (lib, root) = temp_lib("body");
        lib.write_body("sk1", "# 你好\n技能正文").unwrap();
        assert_eq!(
            String::from_utf8(lib.read_body("sk1").unwrap()).unwrap(),
            "# 你好\n技能正文"
        );
        assert_eq!(
            fs::read_to_string(root.join("skills/sk1/SKILL.md")).unwrap(),
            "# 你好\n技能正文"
        );
        // 不存在的正文 = 空
        assert_eq!(lib.read_body("nope").unwrap(), b"");
        // 非法目录名拒绝
        assert!(lib.write_body("../evil", "x").is_err());
    }

    #[test]
    fn clear_all_removes_content() {
        let (lib, root) = temp_lib("clear");
        lib.write_body("sk1", "x").unwrap();
        lib.clear_all().unwrap();
        assert!(root.exists() && !root.join(DIR_SKILLS).join("sk1").exists());
    }
    #[test]
    fn cross_process_guard_excludes_independent_file_handles() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-resource-lock-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let guard = lock_op_at(&dir).unwrap();
        let probe = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("resource-op.lock"))
            .unwrap();
        assert!(probe.try_lock().is_err());
        drop(guard);
        assert!(probe.try_lock().is_ok());
        drop(probe);
        fs::remove_dir_all(dir).unwrap();
    }
}
