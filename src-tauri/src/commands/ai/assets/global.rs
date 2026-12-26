//! 资源库到各智能体用户级配置的部署。
//!
//! 与项目部署共用技能树、MCP 方言转换和原子写；部署基线独立保存，
//! 不写入资源库 git 仓库，也不会把某个 Agent 的全量配置覆盖成资源库快照。
use super::super::resource_library::{
    store::{is_safe_directory, lock_op, Library, DIR_SKILLS, FILE_SKILLS},
    McpServer, RlResult, SkillLibrary,
};
use super::deployment_io::{
    atomic_write, json_hash, problem, read_tree, replace_tree, safe_path, tree_hash,
};
use super::deployment_mcp::{definition, parse_server_value, McpDocument};
use super::McpTarget;
use serde::{Deserialize, Serialize};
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
fn read_state(path: &Path, root: &Path) -> RlResult<GlobalState> {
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
        // 本机资源可能是链接。读清单只验证位置，实际操作仍逐次检查路径。
        if !entry.local() {
            safe_path(root, &entry.path)?;
        }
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
        }
        let path = safe_path(root, &entry.path)?;
        if !path.exists() {
            return Ok(None);
        }
        let tree = read_tree(&path)?;
        if entry.local() && !tree.contains_key("SKILL.md") {
            return Err(problem("SKILL.md missing"));
        }
        Ok(Some(tree_hash(&tree)))
    } else {
        let target = mcp_target(target(&entry.agent_id)?)?;
        Ok(McpDocument::read(root, target)?
            .entry(target, &entry.name)?
            .as_ref()
            .map(json_hash))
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
                if name == entry.name && path == entry.path && hash == entry.fingerprint =>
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
    if !matches!(kind, "skills" | "mcp") {
        return Err(problem(kind));
    }
    let path = state_path(library);
    let mut state = read_state(&path, root)?;
    let before = state.deployments.len();
    enlist_existing(root, &mut state, kind);
    if state.deployments.len() != before {
        save_state(&path, &state)?;
    }
    let deployments = state
        .deployments
        .iter()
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
            linked: fs::symlink_metadata(root.join(&entry.path))
                .is_ok_and(|meta| super::deployment_io::is_link(&meta)),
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
fn enlist_existing(root: &Path, state: &mut GlobalState, kind: &str) {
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
            };
            // 无法安全读取的配置也登记，状态显示冲突，禁止写入。
            if let Ok(Some(hash)) = current_hash(root, &entry) {
                entry.fingerprint = hash;
            }
            state.deployments.push(entry);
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
}

#[tauri::command]
pub async fn global_ai_resources(app: AppHandle, kind: String) -> RlResult<GlobalResourceSnapshot> {
    tokio::task::spawn_blocking(move || {
        let _guard = lock_op();
        let library = Library::app(&app)?;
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
fn import_local(
    library: &Library,
    root: &Path,
    path: &Path,
    state: &mut GlobalState,
    kind: &str,
    agent: &str,
    id: &str,
) -> RlResult<GlobalImportOutcome> {
    if !matches!(kind, "skills" | "mcp") {
        return Err(problem(kind));
    }
    let target = target(agent)?;
    let index = state
        .deployments
        .iter()
        .position(|e| e.kind == kind && e.agent_id == agent && e.resource_id == id)
        .ok_or_else(|| problem("local global resource not found"))?;
    let local = state.deployments[index].clone();
    if !local.local() || (kind == "mcp" && target.mcp.is_none()) {
        return Err(problem("resource is already managed"));
    }
    // safe_path 拒绝符号链接与越界路径;失败的导入不会触碰原文件或清单。
    safe_path(root, &local.path)?;

    if kind == "skills" {
        let tree = read_tree(&safe_path(root, &local.path)?)?;
        let body = tree
            .get("SKILL.md")
            .ok_or_else(|| problem("SKILL.md missing"))?;
        let body = std::str::from_utf8(&body.bytes).map_err(|e| problem(e.to_string()))?;
        let (name, description) = super::parse_skill_frontmatter(body);
        let name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| problem(&local.path))?;
        let data: SkillLibrary = library.read_plain_json(FILE_SKILLS)?;
        let existing = data.skills.iter().find(|s| s.name == name).cloned();
        let collision_id = existing.as_ref().map(|s| s.id.as_str());
        ensure_no_peer_collision(state, kind, agent, id, collision_id, &local)?;

        let (skill, existed) = if let Some(skill) = existing {
            (skill, true)
        } else {
            let skill = crate::commands::ai::resource_library::import_skill(
                library,
                &name,
                description,
                body.to_string(),
            )?;
            let dest = safe_path(library.root(), &format!("{DIR_SKILLS}/{}", skill.directory))?;
            let mut extra_written = false;
            for (rel, file) in &tree {
                if rel == "SKILL.md" {
                    continue;
                }
                let target = safe_path(&dest, rel)?;
                atomic_write(&target, &file.bytes)?;
                fs::set_permissions(&target, file.permissions.clone())?;
                extra_written = true;
            }
            if extra_written {
                crate::commands::ai::resource_library::commit_library_changes(
                    library,
                    &format!("导入技能附加文件:{}", skill.name),
                )?;
            }
            (skill, false)
        };
        let fingerprint = tree_hash(&tree);
        commit_adopted_local(
            path,
            state,
            index,
            GlobalDeployment {
                kind: kind.into(),
                agent_id: agent.into(),
                resource_id: skill.id.clone(),
                name: skill.name,
                path: local.path,
                fingerprint,
            },
        )?;
        return Ok(GlobalImportOutcome {
            resource_id: skill.id,
            existed,
        });
    }

    let mcp = mcp_target(target)?;
    let value = McpDocument::read(root, mcp)?
        .entry(mcp, &local.name)?
        .ok_or_else(|| problem(&local.name))?;
    let def = parse_server_value(mcp, &local.name, &value)?;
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
    let (server, existed) = if let Some(server) = existing {
        (server, true)
    } else {
        (
            crate::commands::ai::resource_library::import_mcp(library, &def)?,
            false,
        )
    };
    // MCP 的 current_hash 按配置键名定位,必须保留本地实际键名(local.name)。
    let fingerprint = json_hash(&value);
    commit_adopted_local(
        path,
        state,
        index,
        GlobalDeployment {
            kind: kind.into(),
            agent_id: agent.into(),
            resource_id: server.id.clone(),
            name: local.name,
            path: local.path,
            fingerprint,
        },
    )?;
    Ok(GlobalImportOutcome {
        resource_id: server.id,
        existed,
    })
}

fn ensure_no_peer_collision(
    state: &GlobalState,
    kind: &str,
    agent: &str,
    local_id: &str,
    library_id: Option<&str>,
    local: &GlobalDeployment,
) -> RlResult<()> {
    let collides = state.deployments.iter().any(|peer| {
        peer.kind == kind
            && peer.agent_id == agent
            && peer.resource_id != local_id
            && (library_id.is_some_and(|lib_id| peer.resource_id == lib_id)
                || (peer.path == local.path && (kind == "skills" || peer.name == local.name)))
    });
    if collides {
        return Err(problem(format!(
            "resource collision: {} ({})",
            local.path, local.name
        )));
    }
    Ok(())
}

fn commit_adopted_local(
    path: &Path,
    state: &mut GlobalState,
    index: usize,
    entry: GlobalDeployment,
) -> RlResult<()> {
    let mut next = state.clone();
    next.deployments[index] = entry;
    save_state(path, &next)?;
    *state = next;
    Ok(())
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
        let _guard = lock_op();
        let library = Library::app(&app)?;
        library.ensure()?;
        let root = home(&app)?;
        let path = state_path(&library);
        let mut state = read_state(&path, &root)?;
        if revision(&state, &kind)? != expected_revision {
            return Err(problem(
                "configuration changed in another view; refresh before applying",
            ));
        }
        import_local(
            &library,
            &root,
            &path,
            &mut state,
            &kind,
            &agent_id,
            &resource_id,
        )
    })
    .await
    .map_err(|e| problem(e.to_string()))?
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
        name,
        path: resource_path,
        fingerprint: String::new(),
    };
    // 读取旧位置判断本地修改与并发变更；目标位置单独校验，避免迁移时覆盖外部配置。
    let old_location = existing.clone().unwrap_or_else(|| entry.clone());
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
    if !force
        && (current
            .as_ref()
            .is_some_and(|hash| existing.as_ref().is_none_or(|old| old.fingerprint != *hash))
            || (placement_changed && destination_current.is_some()))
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
        if !selected
            && old_location.local()
            && current
                .as_deref()
                .is_some_and(|hash| hash.starts_with("link:"))
        {
            // 只解除技能目录链接，绝不递归删除链接目标。
            let link = root.join(&old_location.path);
            #[cfg(windows)]
            fs::remove_dir(link)?;
            #[cfg(not(windows))]
            fs::remove_file(link)?;
        } else if kind == "skills" {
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
                // 先写入新目录再移除旧目录；失败时恢复目标位置原内容并保留旧目录。
                let destination = safe_path(root, &entry.path)?;
                let previous_destination = if destination.exists() {
                    Some(read_tree(&destination)?)
                } else {
                    None
                };
                replace_tree(root, &entry.path, tree.as_ref())?;
                if current.is_some() {
                    if let Err(error) = replace_tree(root, &old_location.path, None) {
                        replace_tree(root, &entry.path, previous_destination.as_ref())?;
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

struct GlobalAssignOptions<'a> {
    kind: &'a str,
    resource_id: &'a str,
    agent_ids: &'a [String],
    force_agent_id: Option<&'a str>,
    /// 仅添加尚未部署的 Agent，跳过所有已有部署（不更新也不移除）。
    preserve_existing: bool,
}

fn assign_global(
    library: &Library,
    root: &Path,
    path: &Path,
    state: &mut GlobalState,
    options: GlobalAssignOptions<'_>,
) -> RlResult<GlobalAssignResult> {
    let wanted: std::collections::HashSet<&str> =
        options.agent_ids.iter().map(String::as_str).collect();
    let mut result = GlobalAssignResult::default();
    for target in TARGETS
        .iter()
        .filter(|target| options.kind == "skills" || target.mcp.is_some())
    {
        let existing = state.deployments.iter().any(|e| {
            e.kind == options.kind
                && e.agent_id == target.id
                && e.resource_id == options.resource_id
        });
        let selected = wanted.contains(target.id);
        if options.preserve_existing {
            if !selected || existing {
                continue;
            }
        } else if !selected && !existing {
            continue;
        }
        match apply_one(
            library,
            root,
            path,
            state,
            options.kind,
            target.id,
            options.resource_id,
            selected,
            options.force_agent_id == Some(target.id),
        ) {
            Ok(changed) => result.applied += usize::from(changed),
            Err(e) => result.failures.push(GlobalResourceFailure {
                agent_id: target.id.to_string(),
                code: e.code().to_string(),
                message: e.message(),
            }),
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn global_ai_assign(
    app: AppHandle,
    kind: String,
    resource_id: String,
    agent_ids: Vec<String>,
    expected_revision: String,
    force_agent_id: Option<String>,
    preserve_existing: Option<bool>,
) -> RlResult<GlobalAssignResult> {
    tokio::task::spawn_blocking(move || {
        let _guard = lock_op();
        let library = Library::app(&app)?;
        library.ensure()?;
        let root = home(&app)?;
        let path = state_path(&library);
        let mut state = read_state(&path, &root)?;
        if revision(&state, &kind)? != expected_revision {
            return Err(problem(
                "configuration changed in another view; refresh before applying",
            ));
        }
        assign_global(
            &library,
            &root,
            &path,
            &mut state,
            GlobalAssignOptions {
                kind: &kind,
                resource_id: &resource_id,
                agent_ids: &agent_ids,
                force_agent_id: force_agent_id.as_deref(),
                preserve_existing: preserve_existing.unwrap_or(false),
            },
        )
    })
    .await
    .map_err(|e| problem(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::ai::resource_library::store::FILE_MCP;
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn test_dir() -> PathBuf {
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
        apply_one(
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
        .unwrap();
        assert!(!home.join(".codex/skills/linked").exists());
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
                preserve_existing: false,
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

        // 未列入 agent_ids 的既有部署同样保留；普通全量指派仍可按需同步。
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

        let sync_all = vec![
            "claude".to_string(),
            "codex".to_string(),
            "gemini".to_string(),
        ];
        let synced = assign_global(
            &library,
            &home,
            &path,
            &mut state,
            GlobalAssignOptions {
                kind: "mcp",
                resource_id: "mcp-1",
                agent_ids: &sync_all,
                force_agent_id: None,
                preserve_existing: false,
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
    fn import_local_linked_skill_is_rejected_without_touching_link_or_target() {
        use std::os::unix::fs::symlink;
        let dir = test_dir();
        let home = dir.as_path().join("home");
        let external = dir.as_path().join("external-skill");
        fs::create_dir_all(&external).unwrap();
        fs::create_dir_all(home.join(".codex/skills")).unwrap();
        fs::write(
            external.join("SKILL.md"),
            "---\nname: linked-skill\n---\nlinked\n",
        )
        .unwrap();
        symlink(&external, home.join(".codex/skills/linked-skill")).unwrap();
        let library = Library::new(dir.as_path().join("library"));
        library.ensure().unwrap();
        let path = state_path(&library);
        let snap = snapshot(&library, &home, "skills").unwrap();
        assert!(snap.deployments[0].linked);
        let local_id = snap.deployments[0].resource_id.clone();
        let mut state = read_state(&path, &home).unwrap();

        assert!(
            import_local(&library, &home, &path, &mut state, "skills", "codex", &local_id,)
                .is_err()
        );
        assert!(
            fs::symlink_metadata(home.join(".codex/skills/linked-skill"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(library
            .read_plain_json::<SkillLibrary>(FILE_SKILLS)
            .unwrap()
            .skills
            .is_empty());
        assert_eq!(state.deployments.len(), 1);
        assert!(state.deployments[0].local());
    }
}
