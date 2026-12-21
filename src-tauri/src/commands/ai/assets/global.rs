//! 资源库到各智能体用户级配置的部署。
//!
//! 与项目部署共用技能树、MCP 方言转换和原子写；部署基线独立保存，
//! 不写入资源库 git 仓库，也不会把某个 Agent 的全量配置覆盖成资源库快照。
use super::super::resource_library::{
    McpServer, RlResult, SkillLibrary,
    store::{DIR_SKILLS, FILE_SKILLS, Library, is_safe_directory, lock_op},
};
use super::McpTarget;
use super::deployment_io::{
    atomic_write, json_hash, problem, read_tree, replace_tree, safe_path, tree_hash,
};
use super::deployment_mcp::{McpDocument, definition};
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
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalDiscoveredResource {
    kind: String,
    agent_id: String,
    name: String,
    path: String,
    /// 目录是否为符号链接/重解析点;仅用于展示,扫描不会修改链接或其目标。
    linked: bool,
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
    /// Agent 目录/配置里已存在、但未登记到喵库部署清单的资源。
    discovered: Vec<GlobalDiscoveredResource>,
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
                && path
                    .file_name()
                    .is_some_and(|name| is_safe_directory(&name.to_string_lossy()))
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
        safe_path(root, &entry.path)?;
    }
    Ok(state)
}
fn save_state(path: &Path, state: &GlobalState) -> RlResult<()> {
    atomic_write(
        path,
        &serde_json::to_vec_pretty(state).map_err(|e| problem(e.to_string()))?,
    )
}
fn revision(state: &GlobalState) -> RlResult<String> {
    Ok(super::deployment_io::hash(
        &serde_json::to_vec(state).map_err(|e| problem(e.to_string()))?,
    ))
}
fn source_hash(
    library: &Library,
    target: &GlobalTarget,
    kind: &str,
    id: &str,
) -> RlResult<Option<String>> {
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
            Ok(Some(tree_hash(&tree)))
        }
        "mcp" => {
            let servers: Vec<McpServer> = library.read_mcp_json()?;
            let Some(server) = servers.into_iter().find(|s| s.id == id) else {
                return Ok(None);
            };
            Ok(Some(json_hash(&definition(&server, mcp_target(target)?)?)))
        }
        _ => Err(problem(kind)),
    }
}
fn current_hash(root: &Path, entry: &GlobalDeployment) -> RlResult<Option<String>> {
    if entry.kind == "skills" {
        let path = safe_path(root, &entry.path)?;
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(tree_hash(&read_tree(&path)?)))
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
        Ok(Some(_)) => match source_hash(
            library,
            target(&entry.agent_id).unwrap(),
            &entry.kind,
            &entry.resource_id,
        ) {
            Ok(None) => "sourceMissing",
            Ok(Some(hash)) if hash == entry.fingerprint => "configured",
            Ok(Some(_)) => "update",
            Err(_) => "conflict",
        },
    }
    .to_string()
}
fn snapshot(library: &Library, root: &Path, kind: &str) -> RlResult<GlobalResourceSnapshot> {
    let state = read_state(&state_path(library), root)?;
    let discovered = discover_existing(root, &state, kind);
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
        revision: revision(&state)?,
        targets,
        deployments,
        discovered,
    })
}

/// 只读发现用户已有配置。与项目 AI 资源的“未托管”扫描一致:不按名称猜测归属,
/// 只有部署清单里的精确路径(及 MCP 名称)才排除,避免把同名外部目录误认为已托管。
fn discover_existing(
    root: &Path,
    state: &GlobalState,
    kind: &str,
) -> Vec<GlobalDiscoveredResource> {
    let mut found = Vec::new();
    for target in TARGETS
        .iter()
        .filter(|target| kind == "skills" || target.mcp.is_some())
    {
        if kind == "skills" {
            for skill in super::scan_skill_dirs(root, &[target.skill_path]) {
                if state.deployments.iter().any(|entry| {
                    entry.kind == kind && entry.agent_id == target.id && entry.path == skill.dir
                }) {
                    continue;
                }
                let linked = fs::symlink_metadata(root.join(&skill.dir))
                    .map(|meta| super::deployment_io::is_link(&meta))
                    .unwrap_or(false);
                found.push(GlobalDiscoveredResource {
                    kind: kind.to_string(),
                    agent_id: target.id.to_string(),
                    name: skill.name,
                    path: skill.dir,
                    linked,
                });
            }
        } else if let Some(mcp) = &target.mcp {
            for server in super::read_mcp_servers(&root.join(mcp.path), mcp) {
                if state.deployments.iter().any(|entry| {
                    entry.kind == kind
                        && entry.agent_id == target.id
                        && entry.path == mcp.path
                        && entry.name == server.name
                }) {
                    continue;
                }
                let linked = fs::symlink_metadata(root.join(mcp.path))
                    .map(|meta| super::deployment_io::is_link(&meta))
                    .unwrap_or(false);
                found.push(GlobalDiscoveredResource {
                    kind: kind.to_string(),
                    agent_id: target.id.to_string(),
                    name: server.name,
                    path: mcp.path.to_string(),
                    linked,
                });
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    found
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
        let (name, path, fingerprint) = match kind {
            "skills" => {
                let data: SkillLibrary = library.read_plain_json(FILE_SKILLS)?;
                let skill = data
                    .skills
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| missing_source("resource_library_skill_not_found", id))?;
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
                (
                    skill.name,
                    format!("{}/{}", target.skill_path, skill.directory),
                    tree_hash(&tree),
                )
            }
            "mcp" => {
                let servers: Vec<McpServer> = library.read_mcp_json()?;
                let server = servers
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| missing_source("resource_library_mcp_not_found", id))?;
                (
                    server.name.clone(),
                    mcp_target(target)?.path.to_string(),
                    json_hash(&definition(&server, mcp_target(target)?)?),
                )
            }
            _ => return Err(problem(kind)),
        };
        (name, path, Some(fingerprint))
    } else {
        let entry = existing
            .as_ref()
            .ok_or_else(|| problem("resource not deployed"))?;
        (entry.name.clone(), entry.path.clone(), None)
    };
    let mut entry = existing.clone().unwrap_or(GlobalDeployment {
        kind: kind.to_string(),
        agent_id: agent.to_string(),
        resource_id: id.to_string(),
        name,
        path: resource_path,
        fingerprint: String::new(),
    });
    let current = current_hash(root, &entry)?;
    if !force
        && current
            .as_ref()
            .is_some_and(|hash| existing.as_ref().is_none_or(|old| old.fingerprint != *hash))
    {
        return Err(problem("unmanaged or locally modified global resource"));
    }
    if selected && existing.is_some() && current.as_ref() == desired.as_ref() {
        return Ok(false);
    }
    let mut next = state.clone();
    next.deployments
        .retain(|e| !(e.kind == kind && e.agent_id == agent && e.resource_id == id));
    entry.fingerprint = desired.clone().unwrap_or_default();
    if selected {
        next.deployments.push(entry.clone());
    }
    if selected {
        save_state(path, &next)?;
    }
    let result = (|| {
        if current_hash(root, &entry)? != current {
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
            if current.is_some() || tree.is_some() {
                replace_tree(root, &entry.path, tree.as_ref())?;
            }
        } else if current.is_some() || selected {
            let mcp = mcp_target(target)?;
            let doc = McpDocument::read(root, mcp)?;
            if doc.entry(mcp, &entry.name)?.as_ref().map(json_hash) != current
                || !doc.unchanged(root, mcp)?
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
            let bytes = doc.edit(mcp, &entry.name, value.as_ref())?;
            atomic_write(&safe_path(root, &entry.path)?, &bytes)?;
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

#[tauri::command]
pub async fn global_ai_assign(
    app: AppHandle,
    kind: String,
    resource_id: String,
    agent_ids: Vec<String>,
    expected_revision: String,
    force_agent_id: Option<String>,
) -> RlResult<GlobalAssignResult> {
    tokio::task::spawn_blocking(move || {
        let _guard = lock_op();
        let library = Library::app(&app)?;
        library.ensure()?;
        let root = home(&app)?;
        let path = state_path(&library);
        let mut state = read_state(&path, &root)?;
        if revision(&state)? != expected_revision {
            return Err(problem(
                "configuration changed in another view; refresh before applying",
            ));
        }
        let wanted: std::collections::HashSet<&str> =
            agent_ids.iter().map(String::as_str).collect();
        let mut result = GlobalAssignResult::default();
        for target in TARGETS
            .iter()
            .filter(|target| kind == "skills" || target.mcp.is_some())
        {
            let existing = state
                .deployments
                .iter()
                .any(|e| e.kind == kind && e.agent_id == target.id && e.resource_id == resource_id);
            let selected = wanted.contains(target.id);
            if !selected && !existing {
                continue;
            }
            match apply_one(
                &library,
                &root,
                &path,
                &mut state,
                &kind,
                target.id,
                &resource_id,
                selected,
                force_agent_id.as_deref() == Some(target.id),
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
    fn discovers_existing_global_skills_and_mcp_without_enlisting() {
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
        assert!(skills.deployments.is_empty());
        assert_eq!(skills.discovered.len(), 1);
        assert_eq!(skills.discovered[0].agent_id, "codex");
        assert_eq!(skills.discovered[0].name, "existing-skill");
        assert_eq!(skills.discovered[0].path, ".codex/skills/existing");
        assert!(!skills.discovered[0].linked);

        let mcp = snapshot(&library, &home, "mcp").unwrap();
        assert!(mcp.deployments.is_empty());
        assert_eq!(mcp.discovered.len(), 1);
        assert_eq!(mcp.discovered[0].agent_id, "claude");
        assert_eq!(mcp.discovered[0].name, "existing-mcp");
        assert_eq!(mcp.discovered[0].path, ".claude.json");
        assert!(!state_path(&library).exists());
    }

    #[cfg(unix)]
    #[test]
    fn discovery_reads_linked_skills_without_changing_the_link() {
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
        assert_eq!(snapshot.discovered.len(), 1);
        assert_eq!(snapshot.discovered[0].name, "linked");
        assert!(snapshot.discovered[0].linked);
        assert!(
            fs::symlink_metadata(home.join(".codex/skills/linked"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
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
        assert!(
            snapshot(&library, &home, "skills")
                .unwrap()
                .discovered
                .is_empty()
        );
        fs::write(&deployed, "locally changed").unwrap();
        assert_eq!(status(&library, &home, &state.deployments[0]), "modified");
        assert!(
            apply_one(
                &library, &home, &path, &mut state, "skills", "claude", "skill-1", true, false
            )
            .is_err()
        );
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
}
