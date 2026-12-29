//! 资源库到各智能体用户级配置的部署。
//!
//! 与项目部署共用技能树、MCP 方言转换和原子写；部署基线独立保存，
//! 不写入资源库 git 仓库，也不会把某个 Agent 的全量配置覆盖成资源库快照。
use super::super::resource_library::codes;
use super::super::resource_library::{
    store::{is_safe_directory, lock_op_for_library, Library, DIR_SKILLS, FILE_SKILLS},
    McpServer, RlError, RlResult, SkillLibrary,
};
use super::deployment_io::{
    atomic_write, json_hash, problem, read_tree, replace_tree, safe_path, tree_hash,
};
use super::deployment_mcp::{definition, parse_server_value, McpDocument};
use super::McpTarget;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, Manager};

struct GlobalTarget {
    id: &'static str,
    name: &'static str,
    skill_path: &'static str,
    mcp: Option<McpTarget>,
}
const fn mcp(
    path: &'static str,
    dialect: &'static str,
    key: &'static str,
    _agent: &'static str,
) -> Option<McpTarget> {
    Some(McpTarget {
        path,
        dialect,
        key,
        agents: &[],
    })
}
// 默认用户级路径与 CC Switch 的应用支持表一致；只声明明确有用户级配置入口的工具。
static TARGETS: &[GlobalTarget] = &[
    GlobalTarget {
        id: "claude",
        name: "Claude Code",
        skill_path: ".claude/skills",
        mcp: mcp(".claude.json", "claude", "mcpServers", "claude"),
    },
    GlobalTarget {
        id: "codex",
        name: "Codex",
        skill_path: ".codex/skills",
        mcp: mcp(".codex/config.toml", "codex", "mcp_servers", "codex"),
    },
    GlobalTarget {
        id: "gemini",
        name: "Gemini CLI",
        skill_path: ".gemini/skills",
        mcp: mcp(".gemini/settings.json", "gemini", "mcpServers", "gemini"),
    },
    GlobalTarget {
        id: "copilot",
        name: "GitHub Copilot",
        skill_path: ".copilot/skills",
        mcp: mcp(
            ".copilot/mcp-config.json",
            "claude",
            "mcpServers",
            "copilot",
        ),
    },
    GlobalTarget {
        id: "cursor",
        name: "Cursor",
        skill_path: ".cursor/skills",
        mcp: mcp(".cursor/mcp.json", "claude", "mcpServers", "cursor"),
    },
    GlobalTarget {
        id: "opencode",
        name: "OpenCode",
        skill_path: ".config/opencode/skills",
        mcp: mcp(
            ".config/opencode/opencode.jsonc",
            "opencode",
            "mcp",
            "opencode",
        ),
    },
    GlobalTarget {
        id: "zcode",
        name: "ZCode",
        skill_path: ".zcode/skills",
        mcp: mcp(".zcode/config.json", "claude", "mcp.servers", "zcode"),
    },
    GlobalTarget {
        id: "kimi",
        name: "Kimi Code CLI",
        skill_path: ".kimi/skills",
        mcp: mcp(".kimi/config.toml", "codex", "mcp_servers", "kimi"),
    },
    GlobalTarget {
        id: "dsh",
        name: "DeepSeek Harness",
        skill_path: ".dsh/skills",
        // 经 dsh --patch ~/.dsh/mcp.cordis.yml 加载的用户级 Cordis overlay。
        mcp: mcp(".dsh/mcp.cordis.yml", "dsh", "", "dsh"),
    },
    GlobalTarget {
        id: "minimax",
        name: "MiniMax Code",
        skill_path: ".minimax/skills",
        mcp: mcp(".minimax/mcp.json", "claude", "mcpServers", "minimax"),
    },
    GlobalTarget {
        id: "pi",
        name: "Pi",
        skill_path: ".pi/agent/skills",
        mcp: Some(McpTarget {
            path: ".pi/agent/mcp.json",
            dialect: "claude",
            key: "mcpServers",
            agents: &["pi"],
        }),
    },
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalResourceTarget {
    id: &'static str,
    name: &'static str,
    skill_path: String,
    mcp_path: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlobalDeployment {
    kind: String,
    agent_id: String,
    resource_id: String,
    name: String,
    path: String,
    fingerprint: String,
    /// 认领的技能保留原目录。旧清单没有此字段，另按名称和文件系统身份保护。
    #[serde(default)]
    pinned: Option<bool>,
    /// 即使认领后链接被替换或失效，也不能把外部配置当普通部署写回。
    #[serde(default)]
    read_only: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalDeploymentStatus {
    kind: String,
    agent_id: String,
    resource_id: String,
    name: String,
    path: String,
    fingerprint: String,
    status: String,
    local: bool,
    linked: bool,
}
impl GlobalDeployment {
    fn keeps_path(&self, name: &str) -> bool {
        self.kind == "skills" && self.pinned.unwrap_or(self.name == name)
    }

    fn linked(&self, root: &Path) -> bool {
        self.read_only || path_has_link(root, &self.path)
    }

    fn local(&self) -> bool {
        self.resource_id.starts_with("local:")
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct GlobalState {
    version: u32,
    deployments: Vec<GlobalDeployment>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalResourceSnapshot {
    revision: String,
    targets: Vec<GlobalResourceTarget>,
    deployments: Vec<GlobalDeploymentStatus>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalResourceFailure {
    resource_id: String,
    name: String,
    path: String,
    agent_id: String,
    code: String,
    message: String,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalAssignResult {
    applied: usize,
    failures: Vec<GlobalResourceFailure>,
}

fn home(app: &AppHandle) -> RlResult<PathBuf> {
    app.path().home_dir().map_err(|e| problem(e.to_string()))
}
fn target(id: &str) -> RlResult<&'static GlobalTarget> {
    TARGETS
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| problem(format!("unknown agent: {id}")))
}
fn mcp_target(target: &GlobalTarget) -> RlResult<&McpTarget> {
    target
        .mcp
        .as_ref()
        .ok_or_else(|| problem(format!("{}: MCP not supported", target.name)))
}
fn state_path(library: &Library) -> PathBuf {
    library
        .root()
        .parent()
        .unwrap_or_else(|| library.root())
        .join("global-ai-resources.json")
}
fn read_state(path: &Path, _root: &Path) -> RlResult<GlobalState> {
    let state = match fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice::<GlobalState>(&bytes).map_err(|e| problem(e.to_string()))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => GlobalState {
            version: 1,
            deployments: vec![],
        },
        Err(e) => return Err(e.into()),
    };
    if state.version != 1 {
        return Err(problem("invalid global deployment manifest"));
    }
    for entry in &state.deployments {
        let target = target(&entry.agent_id)?;
        let valid = if entry.kind == "skills" {
            let path = Path::new(&entry.path);
            path.parent() == Some(Path::new(target.skill_path))
                // 本机技能目录可能含空格或非 ASCII 字符；路径分量与链接安全由 safe_path 保证。
                && path.file_name().is_some()
        } else {
            entry.kind == "mcp"
                && target
                    .mcp
                    .as_ref()
                    .is_some_and(|mcp| mcp.path == entry.path)
                && !entry.name.is_empty()
        };
        if !valid {
            return Err(problem("invalid global deployment record"));
        }
        // 清单路径已被上面的 parent == skill_path / mcp.path 精确约束；
        // 已认领链接或非普通父目录读取时不再因 symlink 让整份清单失效，
        // 所有写入操作(apply_one/replace_tree)仍逐次执行 safe_path 检查。
    }
    Ok(state)
}
fn save_state(path: &Path, state: &GlobalState) -> RlResult<()> {
    atomic_write(
        path,
        &serde_json::to_vec_pretty(state).map_err(|e| problem(e.to_string()))?,
    )
}
// 两类资源会并行扫描并登记，互相独立的变更不能使另一类快照失效。
fn revision(state: &GlobalState, kind: &str) -> RlResult<String> {
    let entries: Vec<_> = state
        .deployments
        .iter()
        .filter(|e| e.kind == kind)
        .collect();
    Ok(super::deployment_io::hash(
        &serde_json::to_vec(&entries).map_err(|e| problem(e.to_string()))?,
    ))
}
/// 资源当前应部署的名称、目标路径与配置指纹；名称/目录变化也会影响部署状态。
fn source_deployment(
    library: &Library,
    target: &GlobalTarget,
    kind: &str,
    id: &str,
) -> RlResult<Option<(String, String, String)>> {
    match kind {
        "skills" => {
            let data: SkillLibrary = library.read_plain_json(FILE_SKILLS)?;
            let Some(skill) = data.skills.into_iter().find(|s| s.id == id) else {
                return Ok(None);
            };
            if !is_safe_directory(&skill.directory) {
                return Err(problem(skill.directory));
            }
            let tree = read_tree(&safe_path(
                library.root(),
                &format!("{DIR_SKILLS}/{}", skill.directory),
            )?)?;
            if !tree.contains_key("SKILL.md") {
                return Err(problem("SKILL.md missing"));
            }
            let path = format!("{}/{}", target.skill_path, skill.directory);
            Ok(Some((skill.name, path, tree_hash(&tree))))
        }
        "mcp" => {
            let servers: Vec<McpServer> = library.read_mcp_json()?;
            let Some(server) = servers.into_iter().find(|s| s.id == id) else {
                return Ok(None);
            };
            let hash = json_hash(&definition(&server, mcp_target(target)?)?);
            Ok(Some((
                server.name,
                mcp_target(target)?.path.to_string(),
                hash,
            )))
        }
        _ => Err(problem(kind)),
    }
}
/// 路径任意分量(技能目录本身或 skills 父目录)是否为符号链接。
fn path_has_link(root: &Path, relative: &str) -> bool {
    if fs::symlink_metadata(root).is_ok_and(|meta| super::deployment_io::is_link(&meta)) {
        return true;
    }
    let mut current = root.to_path_buf();
    for component in Path::new(relative).components() {
        let std::path::Component::Normal(part) = component else {
            return false;
        };
        current.push(part);
        if fs::symlink_metadata(&current).is_ok_and(|m| super::deployment_io::is_link(&m)) {
            return true;
        }
    }
    false
}

/// 读取已登记的静态 MCP 目标中的单个服务器定义；配置文件为链接时只读跟随，不做写入。
fn read_global_mcp_entry(root: &Path, target: &McpTarget, name: &str) -> RlResult<Option<Value>> {
    if safe_path(root, target.path).is_ok() {
        return McpDocument::read(root, target)?.entry(target, name);
    }
    Ok(super::read_mcp_servers(&root.join(target.path), target)
        .into_iter()
        .find(|server| server.name == name)
        .map(|server| server.config))
}

fn current_hash(root: &Path, entry: &GlobalDeployment) -> RlResult<Option<String>> {
    if entry.kind == "skills" {
        if entry.local() {
            safe_path(root, target(&entry.agent_id)?.skill_path)?;
            let path = root.join(&entry.path);
            if let Ok(link) = fs::read_link(path) {
                return Ok(Some(format!(
                    "link:{}",
                    super::deployment_io::hash(link.as_os_str().as_encoded_bytes())
                )));
            }
        } else if path_has_link(root, &entry.path) {
            // 已认领为库资源的本地链接条目：读取解析后的真实目录树计算内容哈希，
            // 原链接保持原样，与库内副本做内容级对比。
            let resolved = match fs::canonicalize(root.join(&entry.path)) {
                Ok(path) => path,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            if !resolved.is_dir() {
                return Ok(None);
            }
            let tree = read_tree(&resolved)?;
            return Ok(Some(tree_hash(&tree)));
        }
        let path = safe_path(root, &entry.path)?;
        if !path.exists() {
            return Ok(None);
        }
        let tree = read_tree(&path)?;
        if !tree.contains_key("SKILL.md") {
            return Err(problem("SKILL.md missing"));
        }
        Ok(Some(tree_hash(&tree)))
    } else {
        let target = mcp_target(target(&entry.agent_id)?)?;
        Ok(read_global_mcp_entry(root, target, &entry.name)?
            .as_ref()
            .map(json_hash))
    }
}
fn same_skill_dir(root: &Path, old: &str, new: &str) -> RlResult<bool> {
    let old = safe_path(root, old)?;
    let new = safe_path(root, new)?;
    if !old.try_exists()? || !new.try_exists()? {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = fs::metadata(old)?;
        let b = fs::metadata(new)?;
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(fs::canonicalize(old)? == fs::canonicalize(new)?)
    }
}

fn status(library: &Library, root: &Path, entry: &GlobalDeployment) -> String {
    match current_hash(root, entry) {
        Err(_) => "conflict",
        Ok(None) => "missing",
        Ok(Some(hash)) if hash != entry.fingerprint => "modified",
        Ok(Some(_)) if entry.local() => "configured",
        Ok(Some(_)) => match source_deployment(
            library,
            target(&entry.agent_id).unwrap(),
            &entry.kind,
            &entry.resource_id,
        ) {
            Ok(None) => "sourceMissing",
            Ok(Some((name, path, hash)))
                if name == entry.name
                    && (entry.keeps_path(&name)
                        || path == entry.path
                        || (entry.kind == "skills"
                            && same_skill_dir(root, &entry.path, &path).unwrap_or(false)))
                    && hash == entry.fingerprint =>
            {
                "configured"
            }
            Ok(Some(_)) => "update",
            Err(_) => "conflict",
        },
    }
    .to_string()
}
fn snapshot(library: &Library, root: &Path, kind: &str) -> RlResult<GlobalResourceSnapshot> {
    global_resource_snapshot(library, root, kind, true)
}

pub(crate) fn global_resource_snapshot(
    library: &Library,
    root: &Path,
    kind: &str,
    persist_discovered: bool,
) -> RlResult<GlobalResourceSnapshot> {
    if !matches!(kind, "skills" | "mcp") {
        return Err(problem(kind));
    }
    let path = state_path(library);
    let mut state = read_state(&path, root)?;
    let before = state.deployments.len();
    let linked_locals = enlist_existing(root, &mut state, kind);
    if persist_discovered && state.deployments.len() != before {
        save_state(&path, &state)?;
    }
    let deployments = state
        .deployments
        .iter()
        .chain(&linked_locals)
        .filter(|entry| entry.kind == kind)
        .map(|entry| GlobalDeploymentStatus {
            kind: entry.kind.clone(),
            agent_id: entry.agent_id.clone(),
            resource_id: entry.resource_id.clone(),
            name: entry.name.clone(),
            path: entry.path.clone(),
            fingerprint: entry.fingerprint.clone(),
            status: status(library, root, entry),
            local: entry.local(),
            linked: entry.linked(root),
        })
        .collect();
    let targets = TARGETS
        .iter()
        .filter(|target| kind == "skills" || target.mcp.is_some())
        .map(|target| GlobalResourceTarget {
            id: target.id,
            name: target.name,
            skill_path: format!("~/{}", target.skill_path),
            mcp_path: target
                .mcp
                .as_ref()
                .map(|mcp| format!("~/{}", mcp.path))
                .unwrap_or_default(),
        })
        .collect();
    Ok(GlobalResourceSnapshot {
        revision: revision(&state, kind)?,
        targets,
        deployments,
    })
}

/// 以 Agent、路径和 MCP 键确定归属。本机资源只登记指纹，避免将配置或密钥同步到资源库。
fn enlist_existing(root: &Path, state: &mut GlobalState, kind: &str) -> Vec<GlobalDeployment> {
    // 链接仅在快照中展示为可认领的本机资源，解除管理后刷新也不重新写入清单。
    let mut linked_locals = Vec::new();
    for target in TARGETS {
        let mut enlist = |name: String, path: String| {
            if (kind == "mcp" && name.is_empty())
                || state.deployments.iter().any(|e| {
                    e.kind == kind
                        && e.agent_id == target.id
                        && e.path == path
                        && (kind == "skills" || e.name == name)
                })
            {
                return;
            }
            let key = if kind == "skills" { "" } else { &name };
            let mut entry = GlobalDeployment {
                kind: kind.into(),
                agent_id: target.id.into(),
                resource_id: format!(
                    "local:{}",
                    super::deployment_io::hash(
                        format!("{}\0{kind}\0{path}\0{key}", target.id).as_bytes()
                    )
                ),
                name,
                path,
                fingerprint: String::new(),
                pinned: Some(false),
                read_only: false,
            };
            // 无法安全读取的配置也登记，状态显示冲突，禁止写入。
            if let Ok(Some(hash)) = current_hash(root, &entry) {
                entry.fingerprint = hash;
            }
            if entry.linked(root) {
                linked_locals.push(entry);
            } else {
                state.deployments.push(entry);
            }
        };
        if kind == "skills" {
            for skill in super::scan_skill_dirs(root, &[target.skill_path]) {
                enlist(skill.name, skill.dir);
            }
        } else if let Some(mcp) = &target.mcp {
            for server in super::read_mcp_servers(&root.join(mcp.path), mcp) {
                enlist(server.name, mcp.path.into());
            }
        }
    }
    linked_locals
}

#[tauri::command]
pub async fn global_ai_resources(app: AppHandle, kind: String) -> RlResult<GlobalResourceSnapshot> {
    tokio::task::spawn_blocking(move || {
        let library = Library::app(&app)?;
        let _guard = lock_op_for_library(&library)?;
        library.ensure()?;
        snapshot(&library, &home(&app)?, &kind)
    })
    .await
    .map_err(|e| problem(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalImportOutcome {
    resource_id: String,
    /// 资源库已存在同名条目(直接认领,未新建)。
    existed: bool,
}

/// 把 Agent 本地已有的 Skills / MCP 收入资源库,并把该条本地登记改挂到库资源 ID。
/// 原目录或配置项保持原样:库条目按现状复制,部署指纹取当前内容;同名库条目直接复用,
/// 与项目非托管「导入」语义一致。重复点击由 `local()` 状态与 revision 共同拦截。
fn import_problem(message: impl Into<String>) -> RlError {
    RlError::coded(codes::GLOBAL_IMPORT_CONFLICT, message)
}

/// 提取底层错误可展示的上下文;部分库错误 message 为空时用错误码兜底,避免空冒号。
fn error_reason(err: &RlError) -> String {
    let message = err.message();
    if message.trim().is_empty() {
        err.code().to_string()
    } else {
        message
    }
}

/// 本机技能相对路径必须是目标 skills 目录的直接子目录,防止清单异常时越界。
fn validate_local_skill_path(target: &GlobalTarget, path: &str) -> RlResult<()> {
    let rel = Path::new(path);
    let valid_name = rel
        .file_name()
        .is_some_and(|name| !name.to_string_lossy().contains(':'));
    if rel.parent() != Some(Path::new(target.skill_path)) || !valid_name {
        return Err(import_problem(path));
    }
    Ok(())
}

fn import_local(
    library: &Library,
    root: &Path,
    path: &Path,
    state: &mut GlobalState,
    kind: &str,
    agent: &str,
    id: &str,
) -> RlResult<GlobalImportOutcome> {
    import_local_with_writer(library, root, path, state, kind, agent, id, save_state)
}

#[allow(clippy::too_many_arguments)] // 与 import_local 参数一致,额外注入可测试的状态落盘函数
fn import_local_with_writer(
    library: &Library,
    root: &Path,
    path: &Path,
    state: &mut GlobalState,
    kind: &str,
    agent: &str,
    id: &str,
    write_state: impl Fn(&Path, &GlobalState) -> RlResult<()>,
) -> RlResult<GlobalImportOutcome> {
    // 回滚必须写回原始字节(不经测试注入的失败落盘器),确保状态文件逐字节恢复。
    let original_state_file = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let restore_state_file = || -> RlResult<()> {
        match &original_state_file {
            Some(bytes) => {
                if fs::read(path).ok().as_deref() != Some(bytes.as_slice()) {
                    atomic_write(path, bytes)?;
                }
            }
            None => match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            },
        }
        Ok(())
    };
    if !matches!(kind, "skills" | "mcp") {
        return Err(import_problem(kind));
    }
    let target = target(agent)?;
    let matches =
        |e: &GlobalDeployment| e.kind == kind && e.agent_id == agent && e.resource_id == id;
    let index = state.deployments.iter().position(matches);
    let local = if let Some(i) = index {
        state.deployments[i].clone()
    } else {
        // 未认领链接不持久化。仅接受重新扫描仍属于该 Agent 的同一项。
        enlist_existing(root, &mut state.clone(), kind)
            .into_iter()
            .find(matches)
            .ok_or_else(|| import_problem(format!("{agent}: local record {id} not found")))?
    };
    if !local.local() || (kind == "mcp" && target.mcp.is_none()) {
        return Err(import_problem(format!(
            "{} [{}] is already managed",
            local.path, local.name
        )));
    }

    if kind == "skills" {
        validate_local_skill_path(target, &local.path)?;
        // 本机技能目录常为指向中央仓库/CC Switch 的符号链接:解析到真实目录读取内容,
        // 库内仍存普通副本,不触碰原链接也不触碰链接目标;嵌套链接/超限由 read_tree 拒绝并报具体路径。
        let resolved = fs::canonicalize(root.join(&local.path))
            .map_err(|e| import_problem(format!("{}: {e}", local.path)))?;
        if !resolved.is_dir() {
            return Err(import_problem(format!("{}: not a directory", local.path)));
        }
        let tree = read_tree(&resolved)
            .map_err(|e| import_problem(format!("{}: {}", local.path, error_reason(&e))))?;
        let body_file = tree
            .get("SKILL.md")
            .ok_or_else(|| import_problem(format!("{}/SKILL.md missing", local.path)))?;
        let body = std::str::from_utf8(&body_file.bytes)
            .map_err(|e| import_problem(format!("{} SKILL.md: {e}", local.path)))?;
        let (frontmatter_name, description) = super::parse_skill_frontmatter(body);
        // 扫描登记在前缀名为空时回退目录名,认领导入同样回退目录名(skill_create 会自动补 frontmatter)。
        let name = frontmatter_name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .or_else(|| {
                Path::new(&local.path)
                    .file_name()
                    .map(|n| n.to_string_lossy().trim().to_string())
                    .filter(|n| !n.is_empty())
            })
            .ok_or_else(|| import_problem(format!("{}: missing skill name", local.path)))?;
        let data: SkillLibrary = library.read_plain_json(FILE_SKILLS)?;
        let existing = data.skills.iter().find(|s| s.name == name).cloned();
        let collision_id = existing.as_ref().map(|s| s.id.as_str());
        ensure_no_peer_collision(state, kind, agent, id, collision_id, &local)?;

        let mut next = None;
        let result = crate::commands::ai::resource_library::import_skill(
            library,
            &name,
            description,
            body,
            &tree,
            |skill| {
                let adopted = adopted_state(
                    state,
                    index,
                    GlobalDeployment {
                        kind: kind.into(),
                        agent_id: agent.into(),
                        resource_id: skill.id.clone(),
                        name: skill.name.clone(),
                        pinned: Some(true),
                        read_only: local.linked(root),
                        path: local.path,
                        fingerprint: tree_hash(&tree),
                    },
                );
                write_state(path, &adopted)?;
                next = Some(adopted);
                Ok(())
            },
        );
        let (skill, existed) = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                // 清单写完后若快照提交失败，库侧已回滚，此处同步恢复原登记。
                if next.is_some() {
                    restore_state_file()?;
                }
                return Err(import_problem(format!(
                    "{}: {}",
                    name,
                    error_reason(&error)
                )));
            }
        };
        *state = next.expect("successful skill import saved its deployment");
        return Ok(GlobalImportOutcome {
            resource_id: skill.id,
            existed,
        });
    }

    let mcp = mcp_target(target)?;
    let value = read_global_mcp_entry(root, mcp, &local.name)
        .map_err(|e| {
            import_problem(format!(
                "{} [{}]: {}",
                mcp.path,
                local.name,
                error_reason(&e)
            ))
        })?
        .ok_or_else(|| {
            import_problem(format!(
                "{} (server key {} not found)",
                mcp.path, local.name
            ))
        })?;
    let def = parse_server_value(mcp, &local.name, &value).map_err(|e| {
        import_problem(format!(
            "{} [{}]: {}",
            mcp.path,
            local.name,
            error_reason(&e)
        ))
    })?;
    let list: Vec<McpServer> = library.read_mcp_json()?;
    let existing = list.iter().find(|m| m.name == def.name.trim()).cloned();
    ensure_no_peer_collision(
        state,
        kind,
        agent,
        id,
        existing.as_ref().map(|s| s.id.as_str()),
        &local,
    )?;
    // MCP 的 current_hash 按配置键名定位,必须保留本地实际键名(local.name)。
    let fingerprint = json_hash(&value);
    let mut next = None;
    let result: RlResult<(McpServer, bool)> = match existing {
        Some(server) => {
            let adopted = adopted_state(
                state,
                index,
                GlobalDeployment {
                    kind: kind.into(),
                    agent_id: agent.into(),
                    resource_id: server.id.clone(),
                    pinned: Some(false),
                    read_only: local.linked(root),
                    name: local.name.clone(),
                    path: local.path.clone(),
                    fingerprint,
                },
            );
            next = Some(adopted.clone());
            write_state(path, &adopted).map(|()| (server, true))
        }
        None => crate::commands::ai::resource_library::import_mcp(library, &def, |server| {
            let adopted = adopted_state(
                state,
                index,
                GlobalDeployment {
                    kind: kind.into(),
                    agent_id: agent.into(),
                    resource_id: server.id.clone(),
                    pinned: Some(false),
                    read_only: local.linked(root),
                    name: local.name.clone(),
                    path: local.path.clone(),
                    fingerprint: fingerprint.clone(),
                },
            );
            next = Some(adopted.clone());
            write_state(path, &adopted)
        })
        .map(|server| (server, false)),
    };
    match result {
        Ok((server, existed)) => {
            if let Some(next) = next {
                *state = next;
            }
            Ok(GlobalImportOutcome {
                resource_id: server.id,
                existed,
            })
        }
        Err(error) => {
            // 状态清单写完后若库快照提交失败,恢复操作前的全局登记;库侧已自行回滚。
            if next.is_some() {
                restore_state_file()?;
            }
            Err(import_problem(format!(
                "{} [{}]: {}",
                mcp.path,
                local.name,
                error_reason(&error)
            )))
        }
    }
}
fn ensure_no_peer_collision(
    state: &GlobalState,
    kind: &str,
    agent: &str,
    local_id: &str,
    library_id: Option<&str>,
    local: &GlobalDeployment,
) -> RlResult<()> {
    let peer = state.deployments.iter().find(|peer| {
        peer.kind == kind
            && peer.agent_id == agent
            && peer.resource_id != local_id
            && (library_id.is_some_and(|lib_id| peer.resource_id == lib_id)
                || (peer.path == local.path && (kind == "skills" || peer.name == local.name)))
    });
    if let Some(peer) = peer {
        return Err(import_problem(format!(
            "{agent}: local {} [key={}] conflicts with {} [key={}, id={}]",
            local.path, local.name, peer.path, peer.name, peer.resource_id
        )));
    }
    Ok(())
}

fn adopted_state(
    state: &GlobalState,
    index: Option<usize>,
    entry: GlobalDeployment,
) -> GlobalState {
    let mut next = state.clone();
    if let Some(index) = index {
        next.deployments[index] = entry;
    } else {
        next.deployments.push(entry);
    }
    next
}

#[tauri::command]
pub async fn global_ai_import(
    app: AppHandle,
    kind: String,
    resource_id: String,
    agent_id: String,
    expected_revision: String,
) -> RlResult<GlobalImportOutcome> {
    tokio::task::spawn_blocking(move || {
        let library = Library::app(&app)?;
        let root = home(&app)?;
        global_import_core(
            &library,
            &root,
            &kind,
            &resource_id,
            &agent_id,
            &expected_revision,
        )
    })
    .await
    .map_err(|e| problem(e.to_string()))?
}

pub(crate) fn global_import_core(
    library: &Library,
    home_root: &Path,
    kind: &str,
    resource_id: &str,
    agent_id: &str,
    expected_revision: &str,
) -> RlResult<GlobalImportOutcome> {
    let _guard = lock_op_for_library(library)?;
    library.ensure()?;
    let path = state_path(library);
    let mut state = read_state(&path, home_root)?;
    if revision(&state, kind)? != expected_revision {
        return Err(RlError::coded(codes::GLOBAL_IMPORT_STALE, ""));
    }
    import_local(
        library,
        home_root,
        &path,
        &mut state,
        kind,
        agent_id,
        resource_id,
    )
}

fn read_optional_file(path: &Path) -> RlResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn remove_file_if_exists(path: &Path) -> RlResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

// 上下文与项目部署管线保持一致；跨函数只传递完整部署状态，不拆分易失配的组合参数。
#[allow(clippy::too_many_arguments)]
fn apply_one(
    library: &Library,
    root: &Path,
    path: &Path,
    state: &mut GlobalState,
    kind: &str,
    agent: &str,
    id: &str,
    selected: bool,
    force: bool,
) -> RlResult<bool> {
    let target = target(agent)?;
    if kind == "mcp" {
        mcp_target(target)?;
    }
    let existing = state
        .deployments
        .iter()
        .find(|e| e.kind == kind && e.agent_id == agent && e.resource_id == id)
        .cloned();
    // 包括父目录中的重解析点。解除管理无需解析目标，也不会 unlink 共享目录中的叶链接。
    if existing.as_ref().is_some_and(|old| old.linked(root)) {
        if selected {
            return Err(RlError::coded(codes::GLOBAL_LINK_READ_ONLY, agent));
        }
        let mut next = state.clone();
        next.deployments
            .retain(|e| !(e.kind == kind && e.agent_id == agent && e.resource_id == id));
        save_state(path, &next)?;
        *state = next;
        return Ok(true);
    }
    let (name, resource_path, desired) = if selected {
        let missing = || {
            missing_source(
                if kind == "skills" {
                    "resource_library_skill_not_found"
                } else {
                    "resource_library_mcp_not_found"
                },
                id,
            )
        };
        let (name, path, fingerprint) =
            source_deployment(library, target, kind, id)?.ok_or_else(missing)?;
        (name, path, Some(fingerprint))
    } else {
        let entry = existing
            .as_ref()
            .ok_or_else(|| problem("resource not deployed"))?;
        (entry.name.clone(), entry.path.clone(), None)
    };
    let mut entry = GlobalDeployment {
        kind: kind.to_string(),
        agent_id: agent.to_string(),
        resource_id: id.to_string(),
        pinned: Some(existing.as_ref().is_some_and(|old| old.keeps_path(&name))),
        name,
        path: resource_path,
        read_only: false,
        fingerprint: String::new(),
    };
    // 读取旧位置判断本地修改与并发变更；目标位置单独校验，避免迁移时覆盖外部配置。
    let old_location = existing.clone().unwrap_or_else(|| entry.clone());
    if kind == "skills"
        && old_location.path != entry.path
        && (old_location.keeps_path(&entry.name)
            || same_skill_dir(root, &old_location.path, &entry.path)?)
    {
        entry.path.clone_from(&old_location.path);
    }
    let placement_changed = if kind == "skills" {
        old_location.path != entry.path
    } else {
        old_location.name != entry.name || old_location.path != entry.path
    };
    let manifest_location_changed =
        old_location.name != entry.name || old_location.path != entry.path;
    if selected {
        let collides = state.deployments.iter().any(|peer| {
            peer.kind == kind
                && peer.agent_id == agent
                && peer.resource_id != id
                && peer.path == entry.path
                && (kind == "skills" || peer.name == entry.name)
        });
        if collides {
            return Err(problem(format!(
                "resource collision: {} ({})",
                entry.path, entry.name
            )));
        }
    }
    let current = current_hash(root, &old_location)?;
    let destination_current = if placement_changed {
        current_hash(root, &entry)?
    } else {
        current.clone()
    };
    // force 只能覆盖本次明确选中的已有对象，不能认领新位置或覆盖其他配置键。
    if (placement_changed && destination_current.is_some())
        || current.as_ref().is_some_and(|hash| {
            existing
                .as_ref()
                .is_none_or(|old| !force && old.fingerprint != *hash)
        })
    {
        return Err(problem("unmanaged or locally modified global resource"));
    }
    if selected
        && existing.is_some()
        && !manifest_location_changed
        && current.as_ref() == desired.as_ref()
    {
        return Ok(false);
    }
    let mut next = state.clone();
    next.deployments
        .retain(|e| !(e.kind == kind && e.agent_id == agent && e.resource_id == id));
    entry.fingerprint = desired.clone().unwrap_or_default();
    if selected {
        next.deployments.push(entry.clone());
        save_state(path, &next)?;
    }
    let result = (|| {
        if current_hash(root, &old_location)? != current {
            return Err(problem("global configuration changed during apply"));
        }
        if placement_changed && current_hash(root, &entry)? != destination_current {
            return Err(problem("global configuration changed during apply"));
        }
        if kind == "skills" {
            let tree = if selected {
                let data: SkillLibrary = library.read_plain_json(FILE_SKILLS)?;
                let skill = data
                    .skills
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| problem(id))?;
                Some(read_tree(&safe_path(
                    library.root(),
                    &format!("{DIR_SKILLS}/{}", skill.directory),
                )?)?)
            } else {
                None
            };
            if placement_changed {
                // 已确认新位置为空；回滚时只清理本次创建的目录。
                if safe_path(root, &entry.path)?.try_exists()? {
                    return Err(problem("global skill destination occupied"));
                }
                replace_tree(root, &entry.path, tree.as_ref())?;
                if current.is_some() {
                    if let Err(error) = replace_tree(root, &old_location.path, None) {
                        replace_tree(root, &entry.path, None)?;
                        return Err(error);
                    }
                }
            } else if current.is_some() || tree.is_some() {
                replace_tree(root, &entry.path, tree.as_ref())?;
            }
        } else if current.is_some() || selected {
            let mcp = mcp_target(target)?;
            let config_file = safe_path(root, &entry.path)?;
            let doc = McpDocument::read(root, mcp)?;
            if doc.entry(mcp, &old_location.name)?.as_ref().map(json_hash) != current
                || !doc.unchanged(root, mcp)?
                || (placement_changed
                    && doc.entry(mcp, &entry.name)?.as_ref().map(json_hash) != destination_current)
            {
                return Err(problem("global MCP configuration changed during apply"));
            }
            let value = if selected {
                let servers: Vec<McpServer> = library.read_mcp_json()?;
                let server = servers
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| problem(id))?;
                Some(definition(&server, mcp)?)
            } else {
                None
            };
            if placement_changed {
                // 分两步复用方言 edit；第二步失败则把原始字节整体写回，避免新旧键同时缺失或残留。
                let original_bytes = read_optional_file(&config_file)?;
                let removed = doc.edit(mcp, &old_location.name, None)?;
                atomic_write(&config_file, &removed)?;
                let migrated: RlResult<()> = (|| {
                    let doc = McpDocument::read(root, mcp)?;
                    if read_optional_file(&config_file)?.as_ref() != Some(&removed)
                        || doc.entry(mcp, &entry.name)?.as_ref().map(json_hash)
                            != destination_current
                    {
                        return Err(problem("global MCP configuration changed during apply"));
                    }
                    let bytes = doc.edit(mcp, &entry.name, value.as_ref())?;
                    atomic_write(&config_file, &bytes)
                })();
                if let Err(error) = migrated {
                    // 仅在文件仍是本流程写入的中间态时回滚，避免覆盖并发外部修改。
                    if read_optional_file(&config_file)?.as_ref() == Some(&removed) {
                        match &original_bytes {
                            Some(bytes) => atomic_write(&config_file, bytes)?,
                            None => remove_file_if_exists(&config_file)?,
                        }
                    }
                    return Err(error);
                }
            } else {
                let bytes = doc.edit(mcp, &entry.name, value.as_ref())?;
                atomic_write(&config_file, &bytes)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        if selected {
            save_state(path, state)?;
        }
        return Err(error);
    }
    if !selected {
        save_state(path, &next)?;
    }
    *state = next;
    Ok(true)
}

// 保留领域错误码，前端与项目资源使用相同 i18n 通道。
fn missing_source(code: &'static str, message: &str) -> super::super::resource_library::RlError {
    super::super::resource_library::RlError::coded(code, message)
}

#[derive(Default)]
struct GlobalAssignOptions<'a> {
    kind: &'a str,
    resource_id: &'a str,
    agent_ids: &'a [String],
    force_agent_id: Option<&'a str>,
    preserve_existing: bool,
    target_agent_id: Option<&'a str>,
    /// 未提供时先返回冲突；空数组表示仅处理当前 Agent。
    overwrite_agent_ids: Option<&'a [String]>,
    /// 删除库资源时显式列出已确认撤销的全部部署，不复用同步逻辑。
    remove_agent_ids: Option<&'a [String]>,
}

fn deployment_failure(entry: &GlobalDeployment, error: RlError) -> GlobalResourceFailure {
    GlobalResourceFailure {
        agent_id: entry.agent_id.clone(),
        resource_id: entry.resource_id.clone(),
        name: entry.name.clone(),
        path: entry.path.clone(),
        code: error.code().into(),
        message: error.message(),
    }
}

fn overwrite_required(entry: &GlobalDeployment) -> GlobalResourceFailure {
    deployment_failure(
        entry,
        RlError::coded(codes::GLOBAL_OVERWRITE_REQUIRED, &entry.path),
    )
}

fn assign_global(
    library: &Library,
    root: &Path,
    path: &Path,
    state: &mut GlobalState,
    options: GlobalAssignOptions<'_>,
) -> RlResult<GlobalAssignResult> {
    let existing: Vec<_> = state
        .deployments
        .iter()
        .filter(|e| e.kind == options.kind && e.resource_id == options.resource_id)
        .collect();
    let mut result = GlobalAssignResult::default();
    let mut plan = Vec::new();
    let invalid = || problem("invalid global assignment scope");
    if let Some(agent) = options.target_agent_id {
        target(agent)?;
        if options.preserve_existing
            || options.remove_agent_ids.is_some()
            || options.force_agent_id.is_some_and(|id| id != agent)
            || options.agent_ids.iter().any(|id| id != agent)
        {
            return Err(invalid());
        }
        let selected = !options.agent_ids.is_empty();
        plan.push((agent, selected));
        // 只读部署只允许解除管理。手工修改过的其他 Agent 仍须单独修复，不能借用当前 Agent 的 force。
        let detach = !selected
            && existing
                .iter()
                .any(|e| e.agent_id == agent && e.linked(root));
        let peers: Vec<_> = existing
            .iter()
            .copied()
            .filter(|e| {
                !detach
                    && e.agent_id != agent
                    && !e.linked(root)
                    && status(library, root, e) == "update"
            })
            .collect();
        if let Some(authorized) = options.overwrite_agent_ids {
            if authorized
                .iter()
                .any(|id| !peers.iter().any(|e| e.agent_id == *id))
            {
                return Err(invalid());
            }
            for peer in peers {
                if authorized.contains(&peer.agent_id) {
                    plan.push((target(&peer.agent_id)?.id, true));
                }
            }
        } else if !peers.is_empty() {
            result.failures = peers.into_iter().map(overwrite_required).collect();
            return Ok(result);
        }
    } else if let Some(remove) = options.remove_agent_ids {
        if options.preserve_existing
            || options.force_agent_id.is_some()
            || !options.agent_ids.is_empty()
            || options.overwrite_agent_ids.is_some()
            || remove.len() != existing.len()
            || existing.iter().any(|e| !remove.contains(&e.agent_id))
        {
            return Err(invalid());
        }
        // 批量删除先核验全部可写条目，避免遇到本地修改时其他部署已被撤销。
        for entry in existing {
            if !entry.linked(root) {
                let check = current_hash(root, entry).and_then(|current| {
                    if current.is_some_and(|hash| hash != entry.fingerprint) {
                        return Err(problem(&entry.path));
                    }
                    Ok(())
                });
                if let Err(error) = check {
                    result.failures.push(deployment_failure(entry, error));
                }
            }
            plan.push((target(&entry.agent_id)?.id, false));
        }
        if !result.failures.is_empty() {
            return Ok(result);
        }
    } else {
        // 旧版全量期望集合无法区分保留、覆盖与删除。已有部署时整次拒绝，避免部分写入。
        if !options.preserve_existing && !existing.is_empty() {
            result.failures = existing.into_iter().map(overwrite_required).collect();
            return Ok(result);
        }
        if options.force_agent_id.is_some() || options.overwrite_agent_ids.is_some() {
            return Err(invalid());
        }
        for agent in options.agent_ids {
            let id = target(agent)?.id;
            if !existing.iter().any(|e| e.agent_id == id) && !plan.contains(&(id, true)) {
                plan.push((id, true));
            }
        }
    }
    for (agent, selected) in plan {
        match apply_one(
            library,
            root,
            path,
            state,
            options.kind,
            agent,
            options.resource_id,
            selected,
            options.force_agent_id == Some(agent),
        ) {
            Ok(changed) => result.applied += usize::from(changed),
            Err(e) => {
                result.failures.push(GlobalResourceFailure {
                    agent_id: agent.to_string(),
                    resource_id: options.resource_id.to_string(),
                    name: String::new(),
                    path: String::new(),
                    code: e.code().to_string(),
                    message: e.message(),
                });
                if options.target_agent_id == Some(agent) {
                    break;
                }
            }
        }
    }
    Ok(result)
}

// 保留既有 Tauri 命令的扁平参数，并显式隔离单目标、跨 Agent 授权与移除范围。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn global_ai_assign(
    app: AppHandle,
    kind: String,
    resource_id: String,
    agent_ids: Vec<String>,
    expected_revision: String,
    force_agent_id: Option<String>,
    preserve_existing: Option<bool>,
    target_agent_id: Option<String>,
    overwrite_agent_ids: Option<Vec<String>>,
    remove_agent_ids: Option<Vec<String>>,
) -> RlResult<GlobalAssignResult> {
    tokio::task::spawn_blocking(move || {
        let library = Library::app(&app)?;
        let root = home(&app)?;
        global_assign_core(
            &library,
            &root,
            &kind,
            &resource_id,
            &agent_ids,
            &expected_revision,
            force_agent_id.as_deref(),
            preserve_existing.unwrap_or(false),
            target_agent_id.as_deref(),
            overwrite_agent_ids.as_deref(),
            remove_agent_ids.as_deref(),
        )
    })
    .await
    .map_err(|e| problem(e.to_string()))?
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn global_assign_core(
    library: &Library,
    home_root: &Path,
    kind: &str,
    resource_id: &str,
    agent_ids: &[String],
    expected_revision: &str,
    force_agent_id: Option<&str>,
    preserve_existing: bool,
    target_agent_id: Option<&str>,
    overwrite_agent_ids: Option<&[String]>,
    remove_agent_ids: Option<&[String]>,
) -> RlResult<GlobalAssignResult> {
    let _guard = lock_op_for_library(library)?;
    library.ensure()?;
    let path = state_path(library);
    let mut state = read_state(&path, home_root)?;
    if revision(&state, kind)? != expected_revision {
        return Err(problem(
            "configuration changed in another view; refresh before applying",
        ));
    }
    assign_global(
        library,
        home_root,
        &path,
        &mut state,
        GlobalAssignOptions {
            kind,
            resource_id,
            agent_ids,
            force_agent_id,
            preserve_existing,
            target_agent_id,
            overwrite_agent_ids,
            remove_agent_ids,
        },
    )
}

#[cfg(test)]
mod safety_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::ai::resource_library::store::FILE_MCP;
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub(super) fn test_dir() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "repomeow-global-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    #[test]
    fn global_paths_match_native_agent_locations() {
        assert_eq!(target("claude").unwrap().skill_path, ".claude/skills");
        assert_eq!(
            target("codex").unwrap().mcp.as_ref().unwrap().path,
            ".codex/config.toml"
        );
        assert_eq!(
            target("opencode").unwrap().skill_path,
            ".config/opencode/skills"
        );
        assert_eq!(
            target("copilot").unwrap().mcp.as_ref().unwrap().path,
            ".copilot/mcp-config.json"
        );
        assert_eq!(target("dsh").unwrap().skill_path, ".dsh/skills");
        assert_eq!(
            target("dsh").unwrap().mcp.as_ref().unwrap().path,
            ".dsh/mcp.cordis.yml"
        );
        assert_eq!(target("pi").unwrap().skill_path, ".pi/agent/skills");
    }
    #[test]
    fn manifest_rejects_non_target_paths() {
        let dir = test_dir();
        let path = dir.as_path().join("state.json");
        let state = GlobalState {
            version: 1,
            deployments: vec![GlobalDeployment {
                kind: "skills".into(),
                agent_id: "codex".into(),
                resource_id: "skill".into(),
                name: "skill".into(),
                path: ".claude/skills/skill".into(),
                fingerprint: String::new(),
                pinned: Some(false),
                read_only: false,
            }],
        };
        save_state(&path, &state).unwrap();
        assert!(read_state(&path, dir.as_path()).is_err());
    }

    #[test]
    fn enlists_existing_global_skills_and_mcp_once() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir_all(home.join(".codex/skills/existing")).unwrap();
        fs::write(
            home.join(".codex/skills/existing/SKILL.md"),
            "---\nname: existing-skill\ndescription: Already installed\n---\n",
        )
        .unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"mcpServers":{"existing-mcp":{"command":"existing"}}}"#,
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();

        let skills = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(skills.deployments[0].status, "configured");
        assert_eq!(skills.deployments.len(), 1);
        assert_eq!(skills.deployments[0].agent_id, "codex");
        assert_eq!(skills.deployments[0].name, "existing-skill");
        assert_eq!(skills.deployments[0].path, ".codex/skills/existing");
        assert!(!skills.deployments[0].linked);

        let mcp = snapshot(&library, &home, "mcp").unwrap();
        assert_eq!(mcp.deployments[0].status, "configured");
        assert_eq!(mcp.deployments.len(), 1);
        assert_eq!(mcp.deployments[0].agent_id, "claude");
        assert_eq!(mcp.deployments[0].name, "existing-mcp");
        assert_eq!(mcp.deployments[0].path, ".claude.json");
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        assert_eq!(state.deployments.len(), 2);
        assert_eq!(
            snapshot(&library, &home, "skills").unwrap().revision,
            skills.revision
        );
        assert_eq!(
            snapshot(&library, &home, "mcp").unwrap().revision,
            mcp.revision
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("command"));
        apply_one(
            &library,
            &home,
            &path,
            &mut state,
            "mcp",
            "claude",
            &mcp.deployments[0].resource_id,
            false,
            false,
        )
        .unwrap();
        assert!(snapshot(&library, &home, "mcp")
            .unwrap()
            .deployments
            .is_empty());
        fs::write(home.join(".codex/skills/existing/SKILL.md"), "changed").unwrap();
        assert_eq!(
            snapshot(&library, &home, "skills").unwrap().deployments[0].status,
            "modified"
        );
        assert!(apply_one(
            &library,
            &home,
            &path,
            &mut state,
            "skills",
            "codex",
            &skills.deployments[0].resource_id,
            false,
            false
        )
        .is_err());
    }

    #[test]
    fn local_skills_with_the_same_name_are_managed_by_location() {
        let dir = test_dir();
        let home = dir.join("home");
        let library = Library::new(dir.join("library"));
        library.ensure().unwrap();
        for folder in [
            ".codex/skills/本机",
            ".codex/skills/demo",
            ".claude/skills/demo",
        ] {
            let skill = home.join(folder);
            fs::create_dir_all(&skill).unwrap();
            fs::write(skill.join("SKILL.md"), "---\nname: demo\n---\n").unwrap();
        }
        let skills = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(skills.deployments.len(), 3);
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        let local = skills
            .deployments
            .iter()
            .find(|e| e.path == ".codex/skills/本机")
            .unwrap();
        assert!(local.local);
        apply_one(
            &library,
            &home,
            &path,
            &mut state,
            "skills",
            "codex",
            &local.resource_id,
            false,
            false,
        )
        .unwrap();
        assert!(!home.join(".codex/skills/本机").exists());
        assert!(home.join(".codex/skills/demo/SKILL.md").exists());
        assert!(home.join(".claude/skills/demo/SKILL.md").exists());
        assert_eq!(
            snapshot(&library, &home, "skills")
                .unwrap()
                .deployments
                .len(),
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn linked_skill_enlistment_and_removal_preserve_target() {
        use std::os::unix::fs::symlink;
        let dir = test_dir();
        let home = dir.as_path().join("home");
        let external = dir.as_path().join("external");
        fs::create_dir_all(&external).unwrap();
        fs::write(external.join("SKILL.md"), "---\nname: linked\n---\n").unwrap();
        fs::create_dir_all(home.join(".codex/skills")).unwrap();
        symlink(&external, home.join(".codex/skills/linked")).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();

        let snapshot = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(snapshot.deployments.len(), 1);
        assert_eq!(snapshot.deployments[0].name, "linked");
        assert!(snapshot.deployments[0].linked);
        assert!(fs::symlink_metadata(home.join(".codex/skills/linked"))
            .unwrap()
            .file_type()
            .is_symlink());
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        assert!(state.deployments.is_empty());
        assert!(apply_one(
            &library,
            &home,
            &path,
            &mut state,
            "skills",
            "codex",
            &snapshot.deployments[0].resource_id,
            false,
            false,
        )
        .is_err());
        assert_eq!(
            fs::read_link(home.join(".codex/skills/linked")).unwrap(),
            external
        );
        assert!(external.join("SKILL.md").exists());
    }

    #[test]
    fn skill_deploy_tracks_changes_and_never_overwrites_unmanaged_content() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        fs::create_dir_all(library.root().join("skills/demo")).unwrap();
        fs::write(
            library.root().join("skills/demo/SKILL.md"),
            "---\nname: demo\ndescription: Demo\n---\nUse demo.\n",
        )
        .unwrap();
        library.write_plain_json(FILE_SKILLS, &serde_json::json!({"groups": [], "skills": [{"id": "skill-1", "directory": "demo", "name": "demo", "description": "Demo", "sortOrder": 0, "createdAt": 0, "updatedAt": 0}]})).unwrap();
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library, &home, &path, &mut state, "skills", "claude", "skill-1", true, false,
        )
        .unwrap();
        let deployed = home.join(".claude/skills/demo/SKILL.md");
        assert!(deployed.is_file());
        assert_eq!(state.deployments.len(), 1);
        assert_eq!(status(&library, &home, &state.deployments[0]), "configured");
        assert_eq!(
            snapshot(&library, &home, "skills")
                .unwrap()
                .deployments
                .len(),
            1
        );
        fs::write(&deployed, "locally changed").unwrap();
        assert_eq!(status(&library, &home, &state.deployments[0]), "modified");
        assert!(apply_one(
            &library, &home, &path, &mut state, "skills", "claude", "skill-1", true, false
        )
        .is_err());
        assert_eq!(fs::read_to_string(&deployed).unwrap(), "locally changed");
        apply_one(
            &library, &home, &path, &mut state, "skills", "claude", "skill-1", true, true,
        )
        .unwrap();
        assert!(fs::read_to_string(&deployed).unwrap().contains("Use demo."));
        apply_one(
            &library, &home, &path, &mut state, "skills", "claude", "skill-1", false, false,
        )
        .unwrap();
        assert!(!deployed.exists());
        assert!(state.deployments.is_empty());
    }

    #[test]
    fn mcp_deploy_only_changes_its_server_entry() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"theme":"dark","mcpServers":{"keep":{"command":"keep"}}}"#,
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        library.write_plain_json(FILE_MCP, &serde_json::json!([{"id": "mcp-1", "name": "docs", "transport": "stdio", "command": "npx", "args": ["-y", "docs-mcp"], "env": {}, "headers": {}, "enabled": true, "createdAt": 0, "updatedAt": 0}])).unwrap();
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library, &home, &path, &mut state, "mcp", "claude", "mcp-1", true, false,
        )
        .unwrap();
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
        assert_eq!(config["theme"], "dark");
        assert_eq!(config["mcpServers"]["keep"]["command"], "keep");
        assert_eq!(config["mcpServers"]["docs"]["command"], "npx");
        apply_one(
            &library, &home, &path, &mut state, "mcp", "claude", "mcp-1", false, false,
        )
        .unwrap();
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
        assert!(config["mcpServers"].get("docs").is_none());
        assert_eq!(config["mcpServers"]["keep"]["command"], "keep");
    }

    #[test]
    fn dsh_mcp_deploys_to_user_cordis_overlay() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        library.write_plain_json(FILE_MCP, &serde_json::json!([{"id": "mcp-1", "name": "docs", "transport": "stdio", "command": "npx", "args": ["-y", "docs-mcp"], "env": {}, "headers": {}, "enabled": true, "createdAt": 0, "updatedAt": 0}])).unwrap();
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();

        let snapshot = snapshot(&library, &home, "mcp").unwrap();
        let dsh = snapshot
            .targets
            .iter()
            .find(|target| target.id == "dsh")
            .unwrap();
        assert_eq!(dsh.skill_path, "~/.dsh/skills");
        assert_eq!(dsh.mcp_path, "~/.dsh/mcp.cordis.yml");

        apply_one(
            &library, &home, &path, &mut state, "mcp", "dsh", "mcp-1", true, false,
        )
        .unwrap();
        let target = mcp_target(target("dsh").unwrap()).unwrap();
        let doc = McpDocument::read(&home, target).unwrap();
        let entry = doc.entry(target, "docs").unwrap().unwrap();
        assert_eq!(entry["serverName"], "docs");
        assert_eq!(entry["command"], "npx");
        assert_eq!(status(&library, &home, &state.deployments[0]), "configured");

        apply_one(
            &library, &home, &path, &mut state, "mcp", "dsh", "mcp-1", false, false,
        )
        .unwrap();
        let doc = McpDocument::read(&home, target).unwrap();
        assert!(doc.entry(target, "docs").unwrap().is_none());
        assert!(state.deployments.is_empty());
    }

    fn write_test_mcp(library: &Library, name: &str, command: &str) {
        library
            .write_plain_json(
                FILE_MCP,
                &serde_json::json!([{
                    "id": "mcp-1",
                    "name": name,
                    "transport": "stdio",
                    "command": command,
                    "args": ["-y", "docs-mcp"],
                    "env": {},
                    "headers": {},
                    "enabled": true,
                    "createdAt": 0,
                    "updatedAt": 0
                }]),
            )
            .unwrap();
    }

    #[test]
    fn mcp_rename_with_unchanged_config_hash_migrates_target_key() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"mcpServers":{"keep":{"command":"keep"}}}"#,
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        write_test_mcp(&library, "docs", "npx");
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library, &home, &path, &mut state, "mcp", "claude", "mcp-1", true, false,
        )
        .unwrap();
        let original_fingerprint = state.deployments[0].fingerprint.clone();

        write_test_mcp(&library, "docs-renamed", "npx");
        assert_eq!(status(&library, &home, &state.deployments[0]), "update");
        assert!(apply_one(
            &library, &home, &path, &mut state, "mcp", "claude", "mcp-1", true, false,
        )
        .unwrap());
        assert_eq!(state.deployments[0].name, "docs-renamed");
        assert_eq!(state.deployments[0].path, ".claude.json");
        assert_eq!(state.deployments[0].fingerprint, original_fingerprint);
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
        assert!(config["mcpServers"].get("docs").is_none());
        assert_eq!(config["mcpServers"]["docs-renamed"]["command"], "npx");
        assert_eq!(config["mcpServers"]["keep"]["command"], "keep");
        assert_eq!(status(&library, &home, &state.deployments[0]), "configured");
        assert!(snapshot(&library, &home, "mcp")
            .unwrap()
            .deployments
            .iter()
            .all(|item| item.name != "docs"));

        write_test_mcp(&library, "docs-final", "npx");
        assert_eq!(status(&library, &home, &state.deployments[0]), "update");
        assert!(apply_one(
            &library, &home, &path, &mut state, "mcp", "claude", "mcp-1", true, true,
        )
        .unwrap());
        let config: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
        assert!(config["mcpServers"].get("docs-renamed").is_none());
        assert_eq!(config["mcpServers"]["docs-final"]["command"], "npx");
        assert_eq!(state.deployments[0].name, "docs-final");
        assert_eq!(status(&library, &home, &state.deployments[0]), "configured");
    }

    #[test]
    fn skill_directory_change_migrates_directory_and_removes_old_path() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        fs::create_dir_all(library.root().join("skills/demo-old")).unwrap();
        fs::write(
            library.root().join("skills/demo-old/SKILL.md"),
            "---\nname: demo\ndescription: Demo\n---\nUse demo.\n",
        )
        .unwrap();
        library.write_plain_json(FILE_SKILLS, &serde_json::json!({"groups": [], "skills": [{"id": "skill-1", "directory": "demo-old", "name": "demo", "description": "Demo", "sortOrder": 0, "createdAt": 0, "updatedAt": 0}]})).unwrap();
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library, &home, &path, &mut state, "skills", "claude", "skill-1", true, false,
        )
        .unwrap();
        let fingerprint = state.deployments[0].fingerprint.clone();

        fs::rename(
            library.root().join("skills/demo-old"),
            library.root().join("skills/demo-new"),
        )
        .unwrap();
        library.write_plain_json(FILE_SKILLS, &serde_json::json!({"groups": [], "skills": [{"id": "skill-1", "directory": "demo-new", "name": "demo-new", "description": "Demo", "sortOrder": 0, "createdAt": 0, "updatedAt": 0}]})).unwrap();
        assert_eq!(status(&library, &home, &state.deployments[0]), "update");
        assert!(apply_one(
            &library, &home, &path, &mut state, "skills", "claude", "skill-1", true, false,
        )
        .unwrap());
        assert!(!home.join(".claude/skills/demo-old").exists());
        assert!(home.join(".claude/skills/demo-new/SKILL.md").is_file());
        assert_eq!(state.deployments[0].path, ".claude/skills/demo-new");
        assert_eq!(state.deployments[0].name, "demo-new");
        assert_eq!(state.deployments[0].fingerprint, fingerprint);
        assert_eq!(status(&library, &home, &state.deployments[0]), "configured");
        assert_eq!(
            snapshot(&library, &home, "skills")
                .unwrap()
                .deployments
                .len(),
            1
        );
    }

    #[test]
    fn batch_add_preserves_other_agents_existing_old_deployments() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        write_test_mcp(&library, "docs", "old-cmd");
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        let initial = vec!["claude".to_string()];
        assign_global(
            &library,
            &home,
            &path,
            &mut state,
            GlobalAssignOptions {
                kind: "mcp",
                resource_id: "mcp-1",
                agent_ids: &initial,
                force_agent_id: None,
                ..Default::default()
            },
        )
        .unwrap();
        let claude_old = state
            .deployments
            .iter()
            .find(|entry| entry.agent_id == "claude")
            .unwrap()
            .fingerprint
            .clone();

        write_test_mcp(&library, "docs", "new-cmd");
        let additions = vec!["claude".to_string(), "codex".to_string()];
        let result = assign_global(
            &library,
            &home,
            &path,
            &mut state,
            GlobalAssignOptions {
                kind: "mcp",
                resource_id: "mcp-1",
                agent_ids: &additions,
                force_agent_id: None,
                preserve_existing: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(result.applied, 1);
        assert!(result.failures.is_empty());
        assert_eq!(state.deployments.len(), 2);

        let claude_target = mcp_target(target("claude").unwrap()).unwrap();
        let claude_doc = McpDocument::read(&home, claude_target).unwrap();
        assert_eq!(
            claude_doc.entry(claude_target, "docs").unwrap().unwrap()["command"],
            "old-cmd"
        );
        let codex_target = mcp_target(target("codex").unwrap()).unwrap();
        let codex_doc = McpDocument::read(&home, codex_target).unwrap();
        assert_eq!(
            codex_doc.entry(codex_target, "docs").unwrap().unwrap()["command"],
            "new-cmd"
        );
        assert_eq!(
            state
                .deployments
                .iter()
                .find(|entry| entry.agent_id == "claude")
                .unwrap()
                .fingerprint,
            claude_old
        );

        // 未列入 agent_ids 的既有部署同样保留；单项同步必须显式指定目标。
        let gemini_only = vec!["gemini".to_string()];
        assign_global(
            &library,
            &home,
            &path,
            &mut state,
            GlobalAssignOptions {
                kind: "mcp",
                resource_id: "mcp-1",
                agent_ids: &gemini_only,
                force_agent_id: None,
                preserve_existing: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(state.deployments.len(), 3);
        let claude_entry = state
            .deployments
            .iter()
            .find(|entry| entry.agent_id == "claude")
            .unwrap();
        assert_eq!(status(&library, &home, claude_entry), "update");

        let synced = assign_global(
            &library,
            &home,
            &path,
            &mut state,
            GlobalAssignOptions {
                kind: "mcp",
                resource_id: "mcp-1",
                agent_ids: &initial,
                target_agent_id: Some("claude"),
                force_agent_id: None,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(synced.applied, 1);
        assert!(synced.failures.is_empty());
        assert!(state
            .deployments
            .iter()
            .all(|entry| status(&library, &home, entry) == "configured"));
    }

    #[test]
    fn mcp_rename_failure_restores_config_and_manifest() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir(&home).unwrap();
        // 预建父目录，确保原子写路径与正常运行一致。
        fs::create_dir_all(home.join(".pi/agent")).unwrap();
        fs::write(
            home.join(".pi/agent/mcp.json"),
            r#"{"mcpServers":{"keep":{"command":"keep"}}}"#,
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        write_test_mcp(&library, "docs-old", "npx");
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library, &home, &path, &mut state, "mcp", "pi", "mcp-1", true, false,
        )
        .unwrap();
        let manifest_before = fs::read(&path).unwrap();
        let config_before = fs::read(home.join(".pi/agent/mcp.json")).unwrap();

        // Pi 的合法名称只允许字母数字、下划线和连字符；目标定义预校验失败时配置与 manifest 均保持原样。
        write_test_mcp(&library, "bad name!", "npx");
        assert!(
            apply_one(&library, &home, &path, &mut state, "mcp", "pi", "mcp-1", true, false,)
                .is_err()
        );
        assert_eq!(
            fs::read(home.join(".pi/agent/mcp.json")).unwrap(),
            config_before
        );
        assert_eq!(fs::read(&path).unwrap(), manifest_before);
        assert_eq!(state.deployments[0].name, "docs-old");
    }

    #[test]
    fn import_local_skill_copies_to_library_and_keeps_original_folder() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        let skill_dir = home.join(".codex/skills/existing");
        fs::create_dir_all(skill_dir.join("scripts")).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: existing\ndescription: Local skill\n---\nRun it.\n",
        )
        .unwrap();
        fs::write(skill_dir.join("scripts/run.sh"), "#!/bin/sh\necho ok\n").unwrap();
        let skill_md_before = fs::read(skill_dir.join("SKILL.md")).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);

        let before = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(before.deployments.len(), 1);
        assert!(before.deployments[0].local);
        let revision_before = before.revision;
        let local_id = before.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        let outcome = import_local(
            &library, &home, &path, &mut state, "skills", "codex", &local_id,
        )
        .unwrap();
        assert!(!outcome.existed);
        assert_ne!(revision(&state, "skills").unwrap(), revision_before);
        assert_eq!(
            fs::read(skill_dir.join("SKILL.md")).unwrap(),
            skill_md_before
        );
        assert_eq!(
            fs::read_to_string(skill_dir.join("scripts/run.sh")).unwrap(),
            "#!/bin/sh\necho ok\n"
        );

        let skills: SkillLibrary = library.read_plain_json(FILE_SKILLS).unwrap();
        assert_eq!(skills.skills.len(), 1);
        let dest = library
            .root()
            .join(DIR_SKILLS)
            .join(&skills.skills[0].directory);
        assert_eq!(
            fs::read_to_string(dest.join("scripts/run.sh")).unwrap(),
            "#!/bin/sh\necho ok\n"
        );

        // 再次扫描不会把同一路径重新登记为本地未托管项;清单落盘后可正常重读。
        let after = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(after.deployments.len(), 1);
        assert!(!after.deployments[0].local);
        assert_eq!(after.deployments[0].resource_id, outcome.resource_id);
        assert_eq!(after.deployments[0].status, "configured");
        assert_eq!(read_state(&path, &home).unwrap().deployments.len(), 1);

        // 重复点击(旧 local id 或新库 id)均被拒绝且幂等,不新增库条目或部署记录。
        assert!(
            import_local(&library, &home, &path, &mut state, "skills", "codex", &local_id,)
                .is_err()
        );
        assert!(import_local(
            &library,
            &home,
            &path,
            &mut state,
            "skills",
            "codex",
            &outcome.resource_id,
        )
        .is_err());
        assert_eq!(
            library
                .read_plain_json::<SkillLibrary>(FILE_SKILLS)
                .unwrap()
                .skills
                .len(),
            1
        );
        assert_eq!(state.deployments.len(), 1);
    }

    #[test]
    fn import_local_skill_with_space_in_directory_reloads_manifest() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        let skill_dir = home.join(".claude/skills/my local");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: my local\n---\nbody\n",
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "skills").unwrap();
        let local_id = snap.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        import_local(
            &library, &home, &path, &mut state, "skills", "claude", &local_id,
        )
        .unwrap();
        assert!(skill_dir.join("SKILL.md").is_file());
        let reloaded = read_state(&path, &home).unwrap();
        assert_eq!(reloaded.deployments.len(), 1);
        assert!(!reloaded.deployments[0].local());
        assert_eq!(reloaded.deployments[0].path, ".claude/skills/my local");
    }

    #[test]
    fn import_local_mcp_preserves_configs_and_reuses_same_name_library_entry() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(home.join(".cursor")).unwrap();
        let claude_raw = r#"{"mcpServers":{"context":{"command":"node","args":["srv.js"],"env":{"KEY":"secret"}},"keep":{"command":"other"}}}"#;
        let cursor_raw = r#"{"mcpServers":{"context":{"command":"node","args":["srv.js"],"env":{"KEY":"secret"}}}}"#;
        fs::write(home.join(".claude.json"), claude_raw).unwrap();
        fs::write(home.join(".cursor/mcp.json"), cursor_raw).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "mcp").unwrap();
        assert_eq!(snap.deployments.len(), 3); // context(claude) + keep(claude) + context(cursor)
        let mut state = read_state(&path, &home).unwrap();

        let claude_local = snap
            .deployments
            .iter()
            .find(|d| d.agent_id == "claude" && d.name == "context")
            .unwrap()
            .resource_id
            .clone();
        let first = import_local(
            &library,
            &home,
            &path,
            &mut state,
            "mcp",
            "claude",
            &claude_local,
        )
        .unwrap();
        assert!(!first.existed);
        assert_eq!(
            fs::read_to_string(home.join(".claude.json")).unwrap(),
            claude_raw
        );

        let cursor_local = state
            .deployments
            .iter()
            .find(|d| d.agent_id == "cursor" && d.local())
            .unwrap()
            .resource_id
            .clone();
        let second = import_local(
            &library,
            &home,
            &path,
            &mut state,
            "mcp",
            "cursor",
            &cursor_local,
        )
        .unwrap();
        assert!(second.existed);
        assert_eq!(second.resource_id, first.resource_id);
        assert_eq!(
            fs::read_to_string(home.join(".cursor/mcp.json")).unwrap(),
            cursor_raw
        );

        let servers: Vec<McpServer> = library.read_mcp_json().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].command.as_deref(), Some("node"));
        assert_eq!(
            servers[0].env.get("KEY").map(String::as_str),
            Some("secret")
        );
        // 同名库条目已复用到两个不同 Agent,同一 Agent 下没有重复部署记录。
        let after = snapshot(&library, &home, "mcp").unwrap();
        assert_eq!(after.deployments.len(), 3); // context x2 + keep
        assert_eq!(
            after
                .deployments
                .iter()
                .filter(|d| d.resource_id == first.resource_id)
                .count(),
            2
        );
        assert!(after
            .deployments
            .iter()
            .filter(|d| d.name == "context")
            .all(|d| !d.local));
    }

    #[test]
    fn import_local_rejects_same_agent_library_collision_without_side_effects() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir_all(home.join(".codex/skills/same-copy")).unwrap();
        fs::write(
            home.join(".codex/skills/same-copy/SKILL.md"),
            "---\nname: same\n---\nlocal copy\n",
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        library
            .write_plain_json(
                FILE_SKILLS,
                &serde_json::json!({
                    "groups": [],
                    "skills": [{"id": "skill-1", "directory": "same", "name": "same", "description": "", "sortOrder": 0, "createdAt": 0, "updatedAt": 0}]
                }),
            )
            .unwrap();
        fs::create_dir_all(library.root().join(DIR_SKILLS).join("same")).unwrap();
        fs::write(
            library.root().join(DIR_SKILLS).join("same/SKILL.md"),
            "---\nname: same\n---\nmanaged\n",
        )
        .unwrap();
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        // 先把库资源部署到 codex 的规范目录,再扫描出 same-copy 本地目录。
        apply_one(
            &library, &home, &path, &mut state, "skills", "codex", "skill-1", true, false,
        )
        .unwrap();
        snapshot(&library, &home, "skills").unwrap();
        let mut state = read_state(&path, &home).unwrap();
        let local_id = state
            .deployments
            .iter()
            .find(|d| d.local())
            .unwrap()
            .resource_id
            .clone();
        let before = fs::read(&path).unwrap();

        assert!(
            import_local(&library, &home, &path, &mut state, "skills", "codex", &local_id,)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            fs::read_to_string(home.join(".codex/skills/same-copy/SKILL.md")).unwrap(),
            "---\nname: same\n---\nlocal copy\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn import_local_symlinked_skill_keeps_link_target_and_becomes_configured() {
        use std::os::unix::fs::symlink;
        let dir = test_dir();
        let home = dir.as_path().join("home");
        let external = dir.as_path().join("central-skills/linked-skill");
        fs::create_dir_all(external.join("scripts")).unwrap();
        fs::write(
            external.join("SKILL.md"),
            "---\nname: linked-skill\ndescription: linked\n---\nbody\n",
        )
        .unwrap();
        fs::write(external.join("scripts/run.sh"), "echo linked\n").unwrap();
        fs::create_dir_all(home.join(".codex/skills")).unwrap();
        symlink(&external, home.join(".codex/skills/linked-skill")).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "skills").unwrap();
        assert!(snap.deployments[0].local && snap.deployments[0].linked);
        let local_id = snap.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        let outcome = import_local(
            &library, &home, &path, &mut state, "skills", "codex", &local_id,
        )
        .unwrap();
        // 原链接与外部源目录均保持不变。
        assert!(
            fs::symlink_metadata(home.join(".codex/skills/linked-skill"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(external.join("scripts/run.sh")).unwrap(),
            "echo linked\n"
        );
        let skills: SkillLibrary = library.read_plain_json(FILE_SKILLS).unwrap();
        assert_eq!(skills.skills.len(), 1);
        let lib_dir = library
            .root()
            .join(DIR_SKILLS)
            .join(&skills.skills[0].directory);
        assert_eq!(
            fs::read_to_string(lib_dir.join("scripts/run.sh")).unwrap(),
            "echo linked\n"
        );

        // 转托管后再次扫描不重复登记,read_state 可正常加载,状态为 configured。
        let after = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(after.deployments.len(), 1);
        assert!(!after.deployments[0].local);
        assert_eq!(after.deployments[0].resource_id, outcome.resource_id);
        assert_eq!(after.deployments[0].status, "configured");
        assert!(read_state(&path, &home).is_ok());

        // 之后从 Agent 解除管理时保留链接和外部源目录。
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library,
            &home,
            &path,
            &mut state,
            "skills",
            "codex",
            &outcome.resource_id,
            false,
            false,
        )
        .unwrap();
        assert_eq!(
            fs::read_link(home.join(".codex/skills/linked-skill")).unwrap(),
            external
        );
        assert!(external.join("SKILL.md").is_file());
        assert!(state.deployments.is_empty());
    }

    #[test]
    fn import_local_skill_without_frontmatter_name_uses_directory_name() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        let skill_dir = home.join(".claude/skills/plain-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "Just plain instructions without frontmatter.\n",
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(snap.deployments[0].name, "plain-skill");
        let local_id = snap.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        let outcome = import_local(
            &library, &home, &path, &mut state, "skills", "claude", &local_id,
        )
        .unwrap();
        let skills: SkillLibrary = library.read_plain_json(FILE_SKILLS).unwrap();
        assert_eq!(skills.skills.len(), 1);
        assert_eq!(skills.skills[0].id, outcome.resource_id);
        assert_eq!(skills.skills[0].name, "plain-skill");
        let lib_body = fs::read_to_string(
            library
                .root()
                .join(DIR_SKILLS)
                .join(&skills.skills[0].directory)
                .join("SKILL.md"),
        )
        .unwrap();
        assert_eq!(
            super::super::parse_skill_frontmatter(&lib_body)
                .0
                .as_deref(),
            Some("plain-skill")
        );
        // 原文件不补写、不改动。
        assert_eq!(
            fs::read_to_string(skill_dir.join("SKILL.md")).unwrap(),
            "Just plain instructions without frontmatter.\n"
        );
        let after = snapshot(&library, &home, "skills").unwrap();
        assert_eq!(after.deployments.len(), 1);
        assert!(!after.deployments[0].local);
    }

    #[cfg(unix)]
    #[test]
    fn import_local_mcp_with_symlinked_config_keeps_config_bytes() {
        use std::os::unix::fs::symlink;
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir_all(&home).unwrap();
        let external_cfg = dir.as_path().join("external-claude.json");
        let raw =
            r#"{"mcpServers":{"context":{"type":"stdio","command":"node","args":["srv.js"]}}}"#;
        fs::write(&external_cfg, raw).unwrap();
        symlink(&external_cfg, home.join(".claude.json")).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "mcp").unwrap();
        assert_eq!(snap.deployments.len(), 1);
        assert!(snap.deployments[0].local);
        let local_id = snap.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        import_local(
            &library, &home, &path, &mut state, "mcp", "claude", &local_id,
        )
        .unwrap();
        assert!(fs::symlink_metadata(home.join(".claude.json"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(&external_cfg).unwrap(), raw);
        let after = snapshot(&library, &home, "mcp").unwrap();
        assert_eq!(after.deployments.len(), 1);
        assert!(!after.deployments[0].local);
        assert_eq!(after.deployments[0].status, "configured");
    }

    #[test]
    fn import_local_opencode_mcp_without_explicit_type_imports_command_array() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir_all(home.join(".config/opencode")).unwrap();
        fs::write(
            home.join(".config/opencode/opencode.jsonc"),
            r#"{
  // local MCP without explicit type
  "mcp": { "untyped": { "command": ["npx", "-y", "srv"], "environment": { "A": "b" } } },
}"#,
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "mcp").unwrap();
        assert_eq!(snap.deployments.len(), 1);
        let local_id = snap.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        import_local(
            &library, &home, &path, &mut state, "mcp", "opencode", &local_id,
        )
        .unwrap();
        let servers: Vec<McpServer> = library.read_mcp_json().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].transport, "stdio");
        assert_eq!(servers[0].command.as_deref(), Some("npx"));
        assert_eq!(servers[0].args, vec!["-y", "srv"]);
        assert_eq!(servers[0].env.get("A").map(String::as_str), Some("b"));
    }

    #[test]
    fn import_local_conflict_error_carries_code_and_concrete_peer_context() {
        let dir = test_dir();
        let home = dir.as_path().join("home");
        fs::create_dir_all(home.join(".codex/skills/same-copy")).unwrap();
        fs::write(
            home.join(".codex/skills/same-copy/SKILL.md"),
            "---\nname: same\n---\nlocal copy\n",
        )
        .unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        library
            .write_plain_json(
                FILE_SKILLS,
                &serde_json::json!({
                    "groups": [],
                    "skills": [{"id": "skill-1", "directory": "same", "name": "same", "description": "", "sortOrder": 0, "createdAt": 0, "updatedAt": 0}]
                }),
            )
            .unwrap();
        fs::create_dir_all(library.root().join(DIR_SKILLS).join("same")).unwrap();
        fs::write(
            library.root().join(DIR_SKILLS).join("same/SKILL.md"),
            "---\nname: same\n---\nmanaged\n",
        )
        .unwrap();
        let path = state_path(&library);
        let mut state = read_state(&path, &home).unwrap();
        apply_one(
            &library, &home, &path, &mut state, "skills", "codex", "skill-1", true, false,
        )
        .unwrap();
        snapshot(&library, &home, "skills").unwrap();
        let mut state = read_state(&path, &home).unwrap();
        let local_id = state
            .deployments
            .iter()
            .find(|d| d.local())
            .unwrap()
            .resource_id
            .clone();

        let err = import_local(
            &library, &home, &path, &mut state, "skills", "codex", &local_id,
        )
        .err()
        .expect("expected conflict error");
        assert_eq!(err.code(), "resource_library_global_import_conflict");
        let msg = err.message();
        assert!(
            msg.contains(".codex/skills/same-copy"),
            "missing local path: {msg}"
        );
        assert!(
            msg.contains("skill-1"),
            "missing conflicting library id: {msg}"
        );
        assert!(
            msg.contains(".codex/skills/same"),
            "missing peer path: {msg}"
        );
    }

    #[test]
    fn import_local_mcp_state_failure_rolls_back_library_and_state_file() {
        let dir = test_dir();
        let home = dir.join("home");
        fs::create_dir_all(&home).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"mcpServers":{"seed-srv":{"command":"node","args":["seed.js"]},"target-srv":{"command":"node","args":["target.js"]}}}"#,
        )
        .unwrap();
        let library = Library::new(dir.join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);

        let snap = snapshot(&library, &home, "mcp").unwrap();
        let seed_id = snap
            .deployments
            .iter()
            .find(|d| d.name == "seed-srv")
            .unwrap()
            .resource_id
            .clone();
        let mut state = read_state(&path, &home).unwrap();
        import_local(
            &library, &home, &path, &mut state, "mcp", "claude", &seed_id,
        )
        .unwrap();

        let snap = snapshot(&library, &home, "mcp").unwrap();
        let target_local_id = snap
            .deployments
            .iter()
            .find(|d| d.name == "target-srv")
            .unwrap()
            .resource_id
            .clone();
        let mut state = read_state(&path, &home).unwrap();
        let state_json_before = serde_json::to_value(&state).unwrap();
        let state_file_before = fs::read(&path).unwrap();
        let mcp_json_before = fs::read(library.root().join("mcp.json")).unwrap();
        let git_head = |lib: &Library| {
            let out = crate::commands::git::git_command(&lib.root().to_string_lossy())
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let git_status = |lib: &Library| {
            let out = crate::commands::git::git_command(&lib.root().to_string_lossy())
                .args(["status", "--porcelain"])
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let head_before = git_head(&library);
        assert!(git_status(&library).is_empty());

        let fail_writer = |p: &Path, _: &GlobalState| {
            atomic_write(p, b"{corrupted-by-mock").unwrap();
            Err(import_problem("simulated global state save failure"))
        };
        assert!(import_local_with_writer(
            &library,
            &home,
            &path,
            &mut state,
            "mcp",
            "claude",
            &target_local_id,
            fail_writer,
        )
        .is_err());

        assert_eq!(serde_json::to_value(&state).unwrap(), state_json_before);
        assert_eq!(fs::read(&path).unwrap(), state_file_before);
        assert_eq!(
            fs::read(library.root().join("mcp.json")).unwrap(),
            mcp_json_before
        );
        assert_eq!(git_head(&library), head_before);
        assert!(git_status(&library).is_empty());
        let list: Vec<McpServer> = library.read_mcp_json().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "seed-srv");

        let outcome = import_local(
            &library,
            &home,
            &path,
            &mut state,
            "mcp",
            "claude",
            &target_local_id,
        )
        .unwrap();
        assert!(!outcome.existed);
        assert_ne!(git_head(&library), head_before);
        assert!(git_status(&library).is_empty());
        assert_eq!(library.read_mcp_json::<Vec<McpServer>>().unwrap().len(), 2);
    }
}
