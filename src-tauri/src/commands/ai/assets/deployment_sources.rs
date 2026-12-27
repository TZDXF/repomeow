//! 全局及本地资源来源的解析与内容读取。
use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceChoice {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) group_ids: Vec<String>,
    pub(super) supported_agents: Vec<String>,
    /// 市场技能来源(owner/repo);手动创建技能与 MCP 无此字段,前端按来源附加分组。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) source: Option<String>,
    /// 本地来源技能的全部来源目录(含主来源,按 Agent 目标顺序);非本地技能无此字段。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) source_dirs: Option<Vec<String>>,
    /// 本地直管来源信息;库资源为 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) local_source: Option<LocalSourceInfo>,
}
pub(super) enum Source {
    Skill(Skill),
    Mcp(McpServer),
    /// 本地技能及解析后的实际来源目录（项目内或项目专属存储）。
    LocalSkill(LocalResource, PathBuf),
    /// 本地来源 MCP:附带来源配置解析出的通用定义。
    LocalMcp(LocalResource, Box<McpServer>, Value),
}
impl Source {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::Skill(s) => &s.id,
            Self::Mcp(s) => &s.id,
            Self::LocalSkill(l, _) | Self::LocalMcp(l, ..) => &l.id,
        }
    }
    pub(super) fn choice(&self) -> ResourceChoice {
        match self {
            Self::Skill(s) => ResourceChoice {
                id: s.id.clone(),
                name: s.name.clone(),
                description: s.description.clone(),
                group_ids: s.group_ids.clone(),
                supported_agents: TARGETS.iter().map(|t| t.id.to_string()).collect(),
                source: s.marketplace.as_ref().map(|m| m.source.clone()),
                source_dirs: None,
                local_source: None,
            },
            Self::Mcp(s) => ResourceChoice {
                id: s.id.clone(),
                name: s.name.clone(),
                description: s.description.clone().unwrap_or_default(),
                group_ids: vec![],
                supported_agents: MCP_TARGETS
                    .iter()
                    .filter(|t| definition(s, t).is_ok())
                    .flat_map(|t| t.agents.iter().map(|a| a.to_string()))
                    .collect(),
                source: None,
                source_dirs: None,
                local_source: None,
            },
            Self::LocalSkill(l, path) => ResourceChoice {
                id: l.id.clone(),
                name: l.name.clone(),
                description: l.description.clone(),
                group_ids: vec![],
                supported_agents: TARGETS.iter().map(|t| t.id.to_string()).collect(),
                source: None,
                source_dirs: Some(l.source_dirs()),
                local_source: Some(LocalSourceInfo {
                    stored: l.stored_hash.is_some(),
                    stored_skill_dir: l
                        .stored_hash
                        .as_ref()
                        .map(|_| crate::path_util::clean_str(&path.to_string_lossy())),
                    source_path: l.source_path.clone(),
                    source_dirs: l.source_dirs(),
                    origin_agent: l.origin_agent.clone(),
                    name: l.name.clone(),
                }),
            },
            Self::LocalMcp(l, server, _) => ResourceChoice {
                id: l.id.clone(),
                name: l.name.clone(),
                description: server.description.clone().unwrap_or_default(),
                group_ids: vec![],
                supported_agents: MCP_TARGETS
                    .iter()
                    .filter(|t| definition(server, t).is_ok())
                    .flat_map(|t| t.agents.iter().map(|a| a.to_string()))
                    .collect(),
                source: None,
                source_dirs: None,
                local_source: Some(LocalSourceInfo {
                    stored: l.stored_hash.is_some(),
                    stored_skill_dir: None,
                    source_path: l.source_path.clone(),
                    source_dirs: l.source_dirs(),
                    origin_agent: l.origin_agent.clone(),
                    name: l.name.clone(),
                }),
            },
        }
    }
}
pub(super) fn sources(library: &Library, kind: &str) -> RlResult<(Vec<SkillGroup>, Vec<Source>)> {
    if kind == "skills" {
        if !library.root().join(FILE_SKILLS).is_file() {
            return Ok((vec![], vec![]));
        }
        let mut data: SkillLibrary = library.read_plain_json(FILE_SKILLS)?;
        data.groups.sort_by_key(|g| g.sort);
        data.skills.sort_by_key(|s| s.sort_order);
        Ok((
            data.groups,
            data.skills.into_iter().map(Source::Skill).collect(),
        ))
    } else {
        if !library.root().join(FILE_MCP).is_file() {
            return Ok((vec![], vec![]));
        }
        let data: Vec<McpServer> = library.read_mcp_json()?;
        Ok((vec![], data.into_iter().map(Source::Mcp).collect()))
    }
}

pub(super) enum Content {
    Skill(SkillTree),
    Mcp(Value),
}
impl Content {
    pub(super) fn fingerprint(&self) -> String {
        match self {
            Self::Skill(tree) => tree_hash(tree),
            Self::Mcp(value) => json_hash(value),
        }
    }
}
pub(super) fn source_content(library: &Library, source: &Source, agent: &str) -> RlResult<Content> {
    match source {
        Source::Skill(skill) => {
            if !is_safe_directory(&skill.directory) {
                return Err(problem(&skill.directory));
            }
            let path = safe_path(library.root(), &format!("{DIR_SKILLS}/{}", skill.directory))?;
            let tree = read_tree(&path)?;
            if !tree.contains_key("SKILL.md") {
                return Err(problem("SKILL.md missing"));
            }
            Ok(Content::Skill(tree))
        }
        Source::Mcp(server) => Ok(Content::Mcp(definition(server, mcp_target(agent)?)?)),
        Source::LocalSkill(local, path) => {
            let tree = read_tree(path)?;
            if local
                .stored_hash
                .as_ref()
                .is_some_and(|h| *h != tree_hash(&tree))
            {
                return Err(problem("project skill copy changed"));
            }
            if !tree.contains_key("SKILL.md") {
                return Err(problem("SKILL.md missing"));
            }
            Ok(Content::Skill(tree))
        }
        Source::LocalMcp(local, _, value)
            if local.stored_hash.is_some() && target(agent)?.mcp_path == local.source_path =>
        {
            Ok(Content::Mcp(value.clone()))
        }
        Source::LocalMcp(_, server, _) => Ok(Content::Mcp(definition(server, mcp_target(agent)?)?)),
    }
}

/// 本地来源(非托管认领)解析为与库资源同构的 Source;来源缺失/不可解析时跳过(状态落 sourceMissing)。
pub(super) fn local_sources(
    library: &Library,
    root: &Path,
    manifest: &Manifest,
    kind: &str,
) -> Vec<Source> {
    manifest
        .locals
        .iter()
        .filter(|l| l.kind == kind)
        .filter_map(|local| local_source(library, root, local))
        .collect()
}

pub(super) fn local_source(
    library: &Library,
    root: &Path,
    local: &LocalResource,
) -> Option<Source> {
    if local.kind == "skills" {
        let path = if local.stored_hash.is_some() {
            stored_path(library, root, local).ok()?
        } else {
            safe_path(root, &local.source_path).ok()?
        };
        if !path.is_dir() {
            return None;
        }
        let mut local = local.clone();
        if let Ok(content) = safe_path(&path, "SKILL.md")
            .and_then(|file| fs::read_to_string(file).map_err(Into::into))
        {
            local.description = super::super::parse_skill_frontmatter(&content)
                .1
                .unwrap_or_default();
        }
        Some(Source::LocalSkill(local, path))
    } else {
        let target = mcp_target(&local.origin_agent).ok()?;
        let value = if let Some(expected) = &local.stored_hash {
            let bytes = fs::read(stored_path(library, root, local).ok()?).ok()?;
            let value = serde_json::from_slice(&bytes).ok()?;
            if json_hash(&value) != *expected {
                return None;
            }
            value
        } else {
            McpDocument::read(root, target)
                .ok()?
                .entry(target, &local.name)
                .ok()??
        };
        let server = local_mcp_server(&local.id, target, &local.name, &value).ok()?;
        Some(Source::LocalMcp(local.clone(), Box::new(server), value))
    }
}

pub(super) fn find_source(
    library: &Library,
    root: &Path,
    state: &Manifest,
    kind: &str,
    id: &str,
) -> RlResult<Option<Source>> {
    if id.starts_with(LOCAL_PREFIX) {
        Ok(state
            .locals
            .iter()
            .find(|l| l.kind == kind && l.id == id)
            .and_then(|l| local_source(library, root, l)))
    } else {
        Ok(sources(library, kind)?.1.into_iter().find(|s| s.id() == id))
    }
}

/// 本地 MCP 配置值转换为跨 Agent 通用定义(附带来源 local id,不进库)。
pub(super) fn local_mcp_server(
    id: &str,
    target: &McpTarget,
    name: &str,
    value: &Value,
) -> RlResult<McpServer> {
    let input = parse_server_value(target, name, value)?;
    Ok(McpServer {
        id: id.to_string(),
        name: input.name,
        description: input.description,
        transport: input.transport,
        command: input.command,
        args: input.args,
        env: input.env,
        url: input.url,
        headers: input.headers,
        enabled: input.enabled,
        created_at: 0,
        updated_at: 0,
    })
}

/// 目录和文件名只由项目路径和资源 ID 的摘要决定，不使用用户输入的相对路径。
pub(super) fn stored_path(
    library: &Library,
    root: &Path,
    local: &LocalResource,
) -> RlResult<PathBuf> {
    let manifest = manifest_file(library, root);
    let project = manifest.file_stem().unwrap().to_string_lossy();
    let key = hash(local.id.as_bytes());
    safe_path(
        manifest.parent().unwrap(),
        &format!("{project}/{}/{key}", local.kind),
    )
}

pub(super) fn store_source(
    library: &Library,
    root: &Path,
    local: &mut LocalResource,
    source: &Source,
    baseline: Option<&str>,
) -> RlResult<()> {
    let path = stored_path(library, root, local)?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    let content = match source {
        Source::LocalSkill(_, dir) => {
            let tree = read_tree(dir)?;
            if !tree.contains_key("SKILL.md") {
                return Err(problem("SKILL.md missing"));
            }
            Content::Skill(tree)
        }
        Source::LocalMcp(_, _, value) => Content::Mcp(value.clone()),
        _ => return Err(problem("expected local source")),
    };
    let fingerprint = content.fingerprint();
    if baseline.is_some_and(|h| h != fingerprint) {
        return Err(problem(
            "local source modified; refresh or repair before disabling",
        ));
    }
    match content {
        Content::Skill(tree) => replace_tree(parent, &hash(local.id.as_bytes()), Some(&tree))?,
        Content::Mcp(value) => atomic_write(
            &path,
            &serde_json::to_vec(&value).map_err(|e| problem(e.to_string()))?,
        )?,
    }
    local.stored_hash = Some(fingerprint);
    Ok(())
}

pub(super) fn discard_copy(library: &Library, root: &Path, local: &LocalResource) -> RlResult<()> {
    let path = stored_path(library, root, local)?;
    if !path.try_exists()? {
        return Ok(());
    }
    if local.kind == "skills" {
        replace_tree(path.parent().unwrap(), &hash(local.id.as_bytes()), None)
    } else {
        fs::remove_file(path)?;
        Ok(())
    }
}
