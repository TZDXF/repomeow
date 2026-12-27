//! 项目资源的登记、部署、认领与删除操作。
use super::*;

/// 命令入口公共前置:库与项目校验、manifest revision 并发检查(防多视图互相覆盖)。
pub(super) fn prepare(
    app: &AppHandle,
    path: &str,
    kind: &str,
    expected_revision: &str,
) -> RlResult<(Library, PathBuf)> {
    let library = Library::app(app)?;
    let root = project_root(path)?;
    validate_kind(kind)?;
    let manifest = read_manifest(&manifest_file(&library, &root), &root)?;
    if manifest_revision(&manifest)? != expected_revision {
        return Err(problem(
            "configuration changed in another view; refresh before applying",
        ));
    }
    Ok((library, root))
}

pub(super) fn add(
    library: &Library,
    root: &Path,
    kind: &str,
    ids: &[String],
) -> RlResult<ApplyResult> {
    validate_kind(kind)?;
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    let (_, sources) = sources(library, kind)?;
    let not_found = if kind == "skills" {
        "resource_library_skill_not_found"
    } else {
        "resource_library_mcp_not_found"
    };
    let mut result = ApplyResult::default();
    for id in ids {
        if state
            .entries
            .iter()
            .any(|e| e.kind == kind && &e.resource_id == id)
            || state
                .shortlist
                .iter()
                .any(|s| s.kind == kind && &s.resource_id == id)
        {
            continue;
        }
        if !sources.iter().any(|s| s.id() == id) {
            result.failures.push(ApplyFailure {
                resource_id: id.clone(),
                code: not_found.to_string(),
                message: id.clone(),
            });
            continue;
        }
        state.shortlist.push(ShortlistEntry {
            kind: kind.to_string(),
            resource_id: id.clone(),
        });
        result.applied += 1;
    }
    if result.applied > 0 {
        save_manifest(&state_path, &state)?;
    }
    Ok(result)
}

/// 资源库已删除该条目，但项目里仍有部署。最后一次取消时把现存内容转为项目来源。
fn preserve_orphan(
    library: &Library,
    root: &Path,
    state: &mut Manifest,
    entry: &Deployment,
) -> RlResult<String> {
    let id = if entry.kind == "skills" {
        format!("{LOCAL_PREFIX}skills:{}", entry.path)
    } else {
        format!("{LOCAL_PREFIX}mcp:{}#{}", entry.path, entry.name)
    };
    if state.locals.iter().any(|l| l.id == id) {
        return Err(problem(format!("resource collision: {}", entry.path)));
    }
    let mut local = LocalResource {
        id: id.clone(),
        kind: entry.kind.clone(),
        name: entry.name.clone(),
        source_path: entry.path.clone(),
        origin_agent: entry.agent_id.clone(),
        description: String::new(),
        source_paths: vec![],
        stored_hash: None,
    };
    let source = sources::local_source(library, root, &local)
        .ok_or_else(|| problem("local source missing"))?;
    sources::store_source(library, root, &mut local, &source, Some(&entry.fingerprint))?;
    state.locals.push(local);
    for e in &mut state.entries {
        if e.kind == entry.kind && e.resource_id == entry.resource_id {
            e.resource_id.clone_from(&id);
        }
    }
    state
        .shortlist
        .retain(|s| s.kind != entry.kind || s.resource_id != entry.resource_id);
    save_manifest(&manifest_file(library, root), state)?;
    Ok(id)
}

pub(super) fn assign(
    library: &Library,
    root: &Path,
    kind: &str,
    id: &str,
    agent_ids: &[String],
) -> RlResult<AssignResult> {
    validate_kind(kind)?;
    for agent in agent_ids {
        target(agent)?;
    }
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    // 来源被删除/损坏时仍允许解除配置;新增配置由 apply_one 拒绝。
    let resolved = sources::find_source(library, root, &state, kind, id);
    // 仅在成功读取库索引且确定资源已删除时转换，锁定或损坏的资源库不改变归属。
    if agent_ids.is_empty() && !id.starts_with(LOCAL_PREFIX) && matches!(resolved, Ok(None)) {
        if let Some(entry) = state
            .entries
            .iter()
            .find(|e| e.kind == kind && e.resource_id == id)
            .cloned()
        {
            let local_id = preserve_orphan(library, root, &mut state, &entry)?;
            return assign(library, root, kind, &local_id, agent_ids);
        }
    }
    let resolved = resolved.ok().flatten();
    let source = resolved.as_ref();
    if let Some(local) = state
        .locals
        .iter()
        .find(|l| l.kind == kind && l.id == id && l.stored_hash.is_some())
    {
        // 项目副本损坏或丢失时不可继续删除仅存的部署。
        let source = source.ok_or_else(|| problem("project copy missing"))?;
        source_content(library, source, &local.origin_agent)?;
    }
    let wanted: HashSet<&str> = agent_ids.iter().map(String::as_str).collect();
    let mut result = AssignResult::default();
    for agent in TARGETS {
        let existing = state
            .entries
            .iter()
            .any(|e| e.kind == kind && e.agent_id == agent.id && e.resource_id == id);
        let selected = wanted.contains(agent.id);
        if !selected && !existing {
            continue;
        }
        match apply_one(
            library,
            root,
            &state_path,
            &mut state,
            kind,
            agent.id,
            id,
            selected,
            source,
            false,
        ) {
            Ok(changed) => result.applied += usize::from(changed),
            Err(e) => result.failures.push(AssignFailure {
                agent_id: agent.id.to_string(),
                code: e.code().to_string(),
                message: e.message(),
            }),
        }
    }
    // 配置过的资源视为已加入项目列表(本地来源由 locals 记录,不进 shortlist)。
    if source.is_some()
        && !id.starts_with(LOCAL_PREFIX)
        && !state
            .shortlist
            .iter()
            .any(|s| s.kind == kind && s.resource_id == id)
    {
        state.shortlist.push(ShortlistEntry {
            kind: kind.to_string(),
            resource_id: id.to_string(),
        });
        save_manifest(&state_path, &state)?;
    }
    Ok(result)
}

pub(super) fn remove_resource(
    library: &Library,
    root: &Path,
    kind: &str,
    id: &str,
) -> RlResult<AssignResult> {
    validate_kind(kind)?;
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    let agents: Vec<String> = state
        .entries
        .iter()
        .filter(|e| e.kind == kind && e.resource_id == id)
        .map(|e| e.agent_id.clone())
        .collect();
    let mut result = AssignResult::default();
    for agent in agents {
        match apply_one(
            library,
            root,
            &state_path,
            &mut state,
            kind,
            &agent,
            id,
            false,
            None,
            false,
        ) {
            Ok(changed) => result.applied += usize::from(changed),
            Err(e) => result.failures.push(AssignFailure {
                agent_id: agent,
                code: e.code().to_string(),
                message: e.message(),
            }),
        }
    }
    if result.failures.is_empty() {
        let before = state.shortlist.len();
        state
            .shortlist
            .retain(|s| !(s.kind == kind && s.resource_id == id));
        let stored = state
            .locals
            .iter()
            .find(|l| l.kind == kind && l.id == id && l.stored_hash.is_some())
            .cloned();
        let before_locals = state.locals.len();
        state.locals.retain(|l| !(l.kind == kind && l.id == id));
        if state.shortlist.len() != before || state.locals.len() != before_locals {
            save_manifest(&state_path, &state)?;
            if let Some(local) = stored {
                sources::discard_copy(library, root, &local)?;
            }
        }
    }
    Ok(result)
}

pub(super) fn repair(
    library: &Library,
    root: &Path,
    kind: &str,
    id: &str,
    agent: &str,
    action: &str,
) -> RlResult<()> {
    validate_kind(kind)?;
    target(agent)?;
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    if !state
        .entries
        .iter()
        .any(|e| e.kind == kind && e.agent_id == agent && e.resource_id == id)
    {
        return Err(problem(format!("not deployed: {agent} / {id}")));
    }
    match action {
        "detach" => {
            let mut next = state.clone();
            next.entries
                .retain(|e| !(e.kind == kind && e.agent_id == agent && e.resource_id == id));
            save_manifest(&state_path, &next)
        }
        "reapply" => {
            // 本地来源的主来源 Agent:来源即文件本身,修复 = 把现状认领为新基线;
            // skills 同名副本不在此列,走下方 force 部署以主来源内容覆盖统一。
            if let Some(local) = state
                .locals
                .iter()
                .find(|l| l.kind == kind && l.id == id)
                .cloned()
            {
                if agent == local.origin_agent && local.stored_hash.is_none() {
                    let mut next = state.clone();
                    let entry = next
                        .entries
                        .iter_mut()
                        .find(|e| e.kind == kind && e.agent_id == agent && e.resource_id == id)
                        .ok_or_else(|| problem(id))?;
                    entry.fingerprint = current_hash(root, entry)?
                        .ok_or_else(|| problem("local source missing"))?;
                    return save_manifest(&state_path, &next);
                }
            }
            let source = sources::find_source(library, root, &state, kind, id)?
                .ok_or_else(|| problem("source unavailable; cannot reapply"))?;
            apply_one(
                library,
                root,
                &state_path,
                &mut state,
                kind,
                agent,
                id,
                true,
                Some(&source),
                true,
            )?;
            Ok(())
        }
        _ => Err(problem(format!("unknown repair action: {action}"))),
    }
}

/// 认领入库:纯内存合并部署记录(保留原认领冲突与去重语义),落盘由调用方统一完成。
fn apply_enlist(state: &mut Manifest, entry: Deployment) -> RlResult<()> {
    let collided = state.entries.iter().any(|e| {
        e.kind == entry.kind
            && e.path == entry.path
            && (e.kind == "skills" || e.name == entry.name)
            && e.resource_id != entry.resource_id
    });
    if collided {
        return Err(problem(format!("resource collision: {}", entry.path)));
    }
    state.entries.retain(|e| {
        !(e.kind == entry.kind
            && e.agent_id == entry.agent_id
            && e.resource_id == entry.resource_id)
    });
    if !state
        .shortlist
        .iter()
        .any(|s| s.kind == entry.kind && s.resource_id == entry.resource_id)
    {
        state.shortlist.push(ShortlistEntry {
            kind: entry.kind.clone(),
            resource_id: entry.resource_id.clone(),
        });
    }
    state.entries.push(entry);
    Ok(())
}

fn apply_migrate_local(
    state: &mut Manifest,
    kind: &str,
    source_path: &str,
    name: Option<&str>,
    new_id: &str,
) {
    let Some(pos) = state.locals.iter().position(|l| {
        l.kind == kind
            && l.source_dirs().iter().any(|d| d == source_path)
            && (kind == "skills" || l.name == name.unwrap_or_default())
    }) else {
        return;
    };
    let local = state.locals.remove(pos);
    for entry in &mut state.entries {
        if entry.kind == kind && entry.resource_id == local.id {
            entry.resource_id = new_id.to_string();
        }
    }
}

fn build_import_manifest(state_path: &Path, root: &Path, entry: &Deployment) -> RlResult<Manifest> {
    let mut next = read_manifest(state_path, root)?;
    let migrate_name = (entry.kind == "mcp").then_some(entry.name.as_str());
    apply_migrate_local(
        &mut next,
        &entry.kind,
        &entry.path,
        migrate_name,
        &entry.resource_id,
    );
    apply_enlist(&mut next, entry.clone())?;
    Ok(next)
}

fn read_optional_bytes(path: &Path) -> RlResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn restore_manifest_file(path: &Path, original: Option<&[u8]>) -> RlResult<()> {
    match original {
        Some(bytes) => {
            if fs::read(path).ok().as_deref() != Some(bytes) {
                atomic_write(path, bytes)?;
            }
            Ok(())
        }
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        },
    }
}

pub(super) fn import_skill(
    library: &Library,
    root: &Path,
    source: &str,
) -> RlResult<ImportOutcome> {
    import_skill_with_writer(library, root, source, save_manifest)
}

pub(super) fn import_skill_with_writer(
    library: &Library,
    root: &Path,
    source: &str,
    write_manifest: impl Fn(&Path, &Manifest) -> RlResult<()>,
) -> RlResult<ImportOutcome> {
    // source 必须是某个 Agent skills 目录下的安全目录名,据此归属 Agent。
    let agent = TARGETS
        .iter()
        .find_map(|t| {
            let prefix = format!("{}/", t.skill_path);
            source
                .strip_prefix(&prefix)
                .filter(|rest| is_safe_directory(rest))
                .map(|_| t)
        })
        .ok_or_else(|| problem(source))?;
    let tree = read_tree(&safe_path(root, source)?)?;
    let body = tree
        .get("SKILL.md")
        .ok_or_else(|| problem("SKILL.md missing"))?;
    let body = std::str::from_utf8(&body.bytes).map_err(|e| problem(e.to_string()))?;
    let (name, description) = super::super::parse_skill_frontmatter(body);
    let name = name
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| problem(source))?;
    let state_path = manifest_file(library, root);
    let original_manifest = read_optional_bytes(&state_path)?;
    let result = crate::commands::ai::resource_library::import_skill(
        library,
        &name,
        description,
        body,
        &tree,
        |skill| {
            let entry = Deployment {
                kind: "skills".to_string(),
                agent_id: agent.id.to_string(),
                resource_id: skill.id.clone(),
                name: skill.name.clone(),
                path: source.to_string(),
                fingerprint: tree_hash(&tree),
            };
            let next = build_import_manifest(&state_path, root, &entry)?;
            write_manifest(&state_path, &next)
        },
    );
    let (skill, existed) = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            restore_manifest_file(&state_path, original_manifest.as_deref())?;
            return Err(error);
        }
    };
    Ok(ImportOutcome {
        resource_id: skill.id,
        existed,
    })
}

pub(super) fn import_mcp(
    library: &Library,
    root: &Path,
    source: &str,
    name: &str,
) -> RlResult<ImportOutcome> {
    import_mcp_with_writer(library, root, source, name, save_manifest)
}

pub(super) fn import_mcp_with_writer(
    library: &Library,
    root: &Path,
    source: &str,
    name: &str,
    write_manifest: impl Fn(&Path, &Manifest) -> RlResult<()>,
) -> RlResult<ImportOutcome> {
    let target = MCP_TARGETS
        .iter()
        .find(|t| t.path == source)
        .ok_or_else(|| problem(source))?;
    // 共享配置(如 Claude / MiniMax 的 .mcp.json)以首个 Agent 作为导入来源。
    let agent = target.agents[0];
    let value = McpDocument::read(root, target)?
        .entry(target, name)?
        .ok_or_else(|| problem(name))?;
    let def = parse_server_value(target, name, &value)?;
    let list: Vec<McpServer> = library.read_mcp_json()?;
    let state_path = manifest_file(library, root);
    let original_manifest = read_optional_bytes(&state_path)?;
    let write_entry = |resource_id: &str| -> RlResult<()> {
        let entry = Deployment {
            kind: "mcp".to_string(),
            agent_id: agent.to_string(),
            resource_id: resource_id.to_string(),
            name: name.to_string(),
            path: target.path.to_string(),
            fingerprint: json_hash(&value),
        };
        let next = build_import_manifest(&state_path, root, &entry)?;
        write_manifest(&state_path, &next)
    };
    let result = if let Some(existing) = list.iter().find(|m| m.name == def.name) {
        write_entry(&existing.id).map(|()| (existing.clone(), true))
    } else {
        crate::commands::ai::resource_library::import_mcp(library, &def, |server| {
            write_entry(&server.id)
        })
        .map(|server| (server, false))
    };
    let (server, existed) = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            restore_manifest_file(&state_path, original_manifest.as_deref())?;
            return Err(error);
        }
    };
    Ok(ImportOutcome {
        resource_id: server.id,
        existed,
    })
}

/// 本地来源的来源目录(含主来源 Agent 与 skills 同名副本所在 Agent):只登记/解除记录,
/// 选中时认领现状指纹(不写文件),解除时保留原始文件;空的 locals 清理由调用方在批次结束后统一处理。
pub(super) fn apply_local_origin(
    root: &Path,
    state_path: &Path,
    state: &mut Manifest,
    local: &LocalResource,
    agent: &str,
    path: &str,
    selected: bool,
) -> RlResult<bool> {
    let existed = state
        .entries
        .iter()
        .any(|e| e.kind == local.kind && e.agent_id == agent && e.resource_id == local.id);
    if selected == existed {
        return Ok(false);
    }
    if selected
        && state.entries.iter().any(|e| {
            e.kind == local.kind
                && e.path == path
                && (local.kind == "skills" || e.name == local.name)
                && e.resource_id != local.id
        })
    {
        return Err(problem(format!("resource collision: {path}")));
    }
    let mut next = state.clone();
    next.entries
        .retain(|e| !(e.kind == local.kind && e.agent_id == agent && e.resource_id == local.id));
    if selected {
        let mut entry = Deployment {
            kind: local.kind.clone(),
            agent_id: agent.to_string(),
            resource_id: local.id.clone(),
            name: local.name.clone(),
            path: path.to_string(),
            fingerprint: String::new(),
        };
        entry.fingerprint =
            current_hash(root, &entry)?.ok_or_else(|| problem("local source missing"))?;
        next.entries.push(entry);
    }
    save_manifest(state_path, &next)?;
    *state = next;
    Ok(true)
}

pub(super) fn claim_local(
    library: &Library,
    root: &Path,
    kind: &str,
    source: &str,
    name: Option<&str>,
) -> RlResult<ClaimOutcome> {
    validate_kind(kind)?;
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    if kind == "skills" {
        // source 必须是某个 Agent skills 目录下的安全目录名,据此归属来源 Agent。
        let origin = TARGETS
            .iter()
            .find_map(|t| {
                let prefix = format!("{}/", t.skill_path);
                source
                    .strip_prefix(&prefix)
                    .filter(|rest| is_safe_directory(rest))
                    .map(|_| t)
            })
            .ok_or_else(|| problem(source))?;
        let tree = read_tree(&safe_path(root, source)?)?;
        let body = tree
            .get("SKILL.md")
            .ok_or_else(|| problem("SKILL.md missing"))?;
        let body = std::str::from_utf8(&body.bytes).map_err(|e| problem(e.to_string()))?;
        let (name, description) = super::super::parse_skill_frontmatter(body);
        let name = name
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| problem(source))?;
        // 同名技能散落在多个 Agent 目录时视为一体:认领时扫描全部同名副本,逐目录按现状登记。
        let dir_name = Path::new(source)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| problem(source))?;
        let mut copies: Vec<(String, String, String)> = vec![];
        for t in TARGETS {
            let dir = format!("{}/{}", t.skill_path, dir_name);
            let Ok(path) = safe_path(root, &dir) else {
                continue;
            };
            if !path.is_dir() || !path.join("SKILL.md").is_file() {
                continue;
            }
            let Ok(copy_tree) = read_tree(&path) else {
                continue;
            };
            copies.push((t.id.to_string(), dir, tree_hash(&copy_tree)));
        }
        let local = LocalResource {
            stored_hash: None,
            kind: kind.to_string(),
            id: format!("{LOCAL_PREFIX}skills:{source}"),
            name,
            description: description.unwrap_or_default(),
            source_path: source.to_string(),
            source_paths: order_source_dirs(copies.iter().map(|(_, dir, _)| dir.clone()).collect()),
            origin_agent: origin.id.to_string(),
        };
        return claim_local_skill(&state_path, &mut state, local, copies);
    }
    let (entry, local) = {
        let name = name.ok_or_else(|| problem("MCP server name required"))?;
        let target = MCP_TARGETS
            .iter()
            .find(|t| t.path == source)
            .ok_or_else(|| problem(source))?;
        let value = McpDocument::read(root, target)?
            .entry(target, name)?
            .ok_or_else(|| problem(name))?;
        // 认领时校验可转换为通用定义,之后才能部署到其他 Agent。
        parse_server_value(target, name, &value)?;
        let id = format!("{LOCAL_PREFIX}mcp:{source}#{name}");
        (
            Deployment {
                kind: kind.to_string(),
                agent_id: target.agents[0].to_string(),
                resource_id: id.clone(),
                name: name.to_string(),
                path: source.to_string(),
                fingerprint: json_hash(&value),
            },
            LocalResource {
                stored_hash: None,
                kind: kind.to_string(),
                id,
                name: name.to_string(),
                description: String::new(),
                source_path: source.to_string(),
                source_paths: vec![],
                origin_agent: target.agents[0].to_string(),
            },
        )
    };
    // 幂等:已认领直接返回,由调用方继续 assign 目标 Agent。
    if state
        .locals
        .iter()
        .any(|l| l.kind == kind && l.id == local.id)
    {
        return Ok(ClaimOutcome {
            resource_id: local.id,
        });
    }
    if state.entries.iter().any(|e| {
        e.kind == kind && e.path == entry.path && (kind == "skills" || e.name == entry.name)
    }) {
        return Err(problem(format!("resource collision: {}", entry.path)));
    }
    let resource_id = local.id.clone();
    state.locals.push(local);
    state.entries.push(entry);
    save_manifest(&state_path, &state)?;
    Ok(ClaimOutcome { resource_id })
}

/// skills 认领落库:同名(跨 Agent 目录)已认领时并入既有来源记录并补登记新副本,
/// 否则新建本地来源;每个已存在副本按各自现状指纹登记部署,来源 Agent 不写文件。
/// copies = (agent_id, 目录, 目录现状指纹),按 TARGETS 顺序。
pub(super) fn claim_local_skill(
    state_path: &Path,
    state: &mut Manifest,
    local: LocalResource,
    copies: Vec<(String, String, String)>,
) -> RlResult<ClaimOutcome> {
    let existing = state
        .locals
        .iter()
        .position(|l| l.kind == "skills" && l.name == local.name);
    let id = existing
        .map(|pos| state.locals[pos].id.clone())
        .unwrap_or_else(|| local.id.clone());
    // 冲突:副本目录已被其他资源托管。
    for (_, dir, _) in &copies {
        if state
            .entries
            .iter()
            .any(|e| e.kind == "skills" && e.path == *dir && e.resource_id != id)
        {
            return Err(problem(format!("resource collision: {dir}")));
        }
    }
    // 补登记尚未登记的副本(各副本指纹独立,内容分叉时自然落 modified/update)。
    for (agent, dir, fingerprint) in &copies {
        if state
            .entries
            .iter()
            .any(|e| e.kind == "skills" && e.agent_id == *agent && e.resource_id == id)
        {
            continue;
        }
        state.entries.push(Deployment {
            kind: "skills".to_string(),
            agent_id: agent.clone(),
            resource_id: id.clone(),
            name: local.name.clone(),
            path: dir.clone(),
            fingerprint: fingerprint.clone(),
        });
    }
    if let Some(pos) = existing {
        let merged = &mut state.locals[pos];
        let mut dirs = merged.source_dirs();
        for (_, dir, _) in &copies {
            if !dirs.contains(dir) {
                dirs.push(dir.clone());
            }
        }
        merged.source_paths = order_source_dirs(dirs);
        if merged.description.is_empty() {
            merged.description = local.description.clone();
        }
    } else {
        state.locals.push(local);
    }
    save_manifest(state_path, state)?;
    Ok(ClaimOutcome { resource_id: id })
}

pub(super) fn delete_unmanaged(
    library: &Library,
    root: &Path,
    kind: &str,
    source: &str,
    name: Option<&str>,
) -> RlResult<()> {
    let state = read_manifest(&manifest_file(library, root), root)?;
    if kind == "skills" {
        // source 必须位于某个 Agent skills 目录下,且目录名为安全名(与认领同一套校验)。
        let valid = TARGETS.iter().any(|t| {
            let prefix = format!("{}/", t.skill_path);
            source
                .strip_prefix(&prefix)
                .filter(|rest| is_safe_directory(rest))
                .is_some()
        });
        if !valid {
            return Err(problem(source));
        }
        if state
            .entries
            .iter()
            .any(|e| e.kind == kind && e.path == source)
        {
            return Err(problem(format!("managed resource: {source}")));
        }
        replace_tree(root, source, None)
    } else {
        let name = name.ok_or_else(|| problem("MCP server name required"))?;
        let target = MCP_TARGETS
            .iter()
            .find(|t| t.path == source)
            .ok_or_else(|| problem(source))?;
        if state
            .entries
            .iter()
            .any(|e| e.kind == kind && e.path == source && e.name == name)
        {
            return Err(problem(format!("managed resource: {name}")));
        }
        let doc = McpDocument::read(root, target)?;
        if doc.entry(target, name)?.is_none() {
            return Err(problem(name));
        }
        let bytes = doc.edit(target, name, None)?;
        atomic_write(&safe_path(root, source)?, &bytes)
    }
}

/// selectedIds 是指定 Agent/种类的完整选择集;仅测试引用,命令面为 add/assign/remove。
#[cfg(test)]
pub(super) fn apply(
    library: &Library,
    root: &Path,
    kind: &str,
    agent: &str,
    selected: &[String],
) -> RlResult<ApplyResult> {
    validate_kind(kind)?;
    target(agent)?;
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    let source_result = sources(library, kind);
    let selected: HashSet<_> = selected.iter().cloned().collect();
    let mut ids: Vec<_> = state
        .entries
        .iter()
        .filter(|e| e.kind == kind && e.agent_id == agent)
        .map(|e| e.resource_id.clone())
        .chain(selected.iter().cloned())
        .collect();
    ids.sort();
    ids.dedup();
    ids.sort_by_key(|id| selected.contains(id)); // 同批先移除,再处理同名来源替换。
    let mut result = ApplyResult::default();
    for id in ids {
        let source = source_result
            .as_ref()
            .ok()
            .and_then(|(_, list)| list.iter().find(|s| s.id() == id));
        let outcome = apply_one(
            library,
            root,
            &state_path,
            &mut state,
            kind,
            agent,
            &id,
            selected.contains(&id),
            source,
            false,
        );
        match outcome {
            Ok(changed) => result.applied += usize::from(changed),
            Err(e) => result.failures.push(ApplyFailure {
                resource_id: id,
                code: e.code().to_string(),
                message: e.message(),
            }),
        }
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_one(
    library: &Library,
    root: &Path,
    state_path: &Path,
    state: &mut Manifest,
    kind: &str,
    agent: &str,
    id: &str,
    selected: bool,
    source: Option<&Source>,
    force: bool,
) -> RlResult<bool> {
    let existing = state
        .entries
        .iter()
        .find(|e| e.kind == kind && e.agent_id == agent && e.resource_id == id)
        .cloned();
    // 本地来源(非托管认领):主来源 Agent 只登记/解除(来源即文件本身,认领/编辑取现状,
    // 解除保留文件);skills 同名副本所在 Agent 解除同样只删记录保留文件,
    // 但选中时走正常部署管线——以主来源内容写入,分叉副本由此可「应用更新」统一。
    if let Some(local) = state
        .locals
        .iter()
        .find(|l| l.kind == kind && l.id == id)
        .cloned()
    {
        if agent == local.origin_agent && local.stored_hash.is_none() {
            let dir = if local.kind == "skills" {
                local
                    .source_dir_for(agent)
                    .unwrap_or_else(|| local.source_path.clone())
            } else {
                local.source_path.clone()
            };
            return apply_local_origin(root, state_path, state, &local, agent, &dir, selected);
        }
        if local.stored_hash.is_none() && local.kind == "skills" && !selected {
            if let Some(dir) = local.source_dir_for(agent) {
                return apply_local_origin(root, state_path, state, &local, agent, &dir, false);
            }
        }
    }
    // 来源被删除/损坏时保留已配置项,不把空来源列表当成卸载指令。
    if selected && source.is_none() {
        return if existing.is_some() {
            Ok(false)
        } else {
            Err(problem("resource unavailable; unlock or refresh library"))
        };
    }
    let mut entry = if let Some(entry) = existing.clone() {
        entry
    } else {
        let source = source.ok_or_else(|| problem(id))?;
        let path = match source {
            Source::Skill(skill) => {
                if !is_safe_directory(&skill.directory) {
                    return Err(problem(&skill.directory));
                }
                format!("{}/{}", target(agent)?.skill_path, skill.directory)
            }
            Source::Mcp(_) | Source::LocalMcp(..) => target(agent)?.mcp_path.to_string(),
            Source::LocalSkill(local, _) => {
                let dir = local
                    .source_path
                    .rsplit('/')
                    .next()
                    .filter(|d| is_safe_directory(d))
                    .ok_or_else(|| problem(&local.source_path))?;
                format!("{}/{}", target(agent)?.skill_path, dir)
            }
        };
        Deployment {
            kind: kind.to_string(),
            agent_id: agent.to_string(),
            resource_id: id.to_string(),
            name: source.choice().name,
            path,
            fingerprint: String::new(),
        }
    };
    let peers: Vec<_> = state
        .entries
        .iter()
        .filter(|e| {
            e.kind == kind
                && e.path == entry.path
                && (kind == "skills" || e.name == entry.name)
                && !(e.agent_id == agent && e.resource_id == id)
        })
        .collect();
    if peers.iter().any(|e| e.resource_id != id) {
        return Err(problem(format!("resource collision: {}", entry.path)));
    }
    // 共享目录仍有其他目标引用时只解除当前关联,不能删除实际内容。
    if !selected && !peers.is_empty() {
        let mut next = state.clone();
        next.entries
            .retain(|e| !(e.kind == kind && e.agent_id == agent && e.resource_id == id));
        save_manifest(state_path, &next)?;
        *state = next;
        return Ok(true);
    }
    let current = current_hash(root, &entry)?;
    let baseline = existing.as_ref().or_else(|| peers.first().copied());
    // force(repair 的覆盖更新)跳过基线校验:用户显式确认丢弃本地修改。
    if !force {
        if let Some(current) = &current {
            if baseline.is_none_or(|previous| previous.fingerprint != *current) {
                return Err(problem(format!(
                    "unmanaged or locally modified: {} / {}",
                    entry.path, entry.name
                )));
            }
        }
    }
    let content = if selected {
        Some(source_content(library, source.unwrap(), agent)?)
    } else {
        None
    };
    let desired = content.as_ref().map(Content::fingerprint);
    if existing.is_some() && selected && current == desired {
        return Ok(false);
    }
    entry.fingerprint = desired.clone().unwrap_or_default();
    let mut next = state.clone();
    next.entries
        .retain(|e| !(e.kind == kind && e.agent_id == agent && e.resource_id == id));
    if selected {
        for peer in &mut next.entries {
            if peer.kind == kind
                && peer.path == entry.path
                && (kind == "skills" || peer.name == entry.name)
            {
                peer.fingerprint = entry.fingerprint.clone();
            }
        }
        next.entries.push(entry.clone());
    }
    // 添加/更新先持久化意图,崩溃后旧内容会标记 modified 而非被误认领。
    // 移除先清理文件再解除记录,崩溃后会标记 missing,再次移除幂等。
    if selected {
        save_manifest(state_path, &next)?;
    }
    let write_result: RlResult<()> = (|| {
        if current_hash(root, &entry)? != current {
            return Err(problem("project changed during apply; refresh"));
        }
        if kind == "skills" {
            let tree = match &content {
                Some(Content::Skill(tree)) => Some(tree),
                _ => None,
            };
            if current.is_some() || tree.is_some() {
                replace_tree(root, &entry.path, tree)?;
            }
        } else if current.is_some() || selected {
            let t = mcp_target(agent)?;
            let doc = McpDocument::read(root, t)?;
            if doc.entry(t, &entry.name)?.as_ref().map(json_hash) != current
                || !doc.unchanged(root, t)?
            {
                return Err(problem("MCP changed during apply; refresh"));
            }
            let value = match &content {
                Some(Content::Mcp(value)) => Some(value),
                _ => None,
            };
            let bytes = doc.edit(t, &entry.name, value)?;
            atomic_write(&safe_path(root, &entry.path)?, &bytes)?;
        }
        Ok(())
    })();
    if let Err(e) = write_result {
        if selected {
            save_manifest(state_path, state)?;
        }
        return Err(e);
    }
    if !selected {
        save_manifest(state_path, &next)?;
    }
    *state = next;
    Ok(true)
}

/// 直接管理本地来源资源:在同一互斥锁与单次 revision 校验内解析来源、登记/更新 locals、
/// 取消来源 Agent 时先把内容转存至项目数据目录。零部署仍保留本地资源，显式移除才清理。
pub(super) fn assign_local(
    library: &Library,
    root: &Path,
    kind: &str,
    source_path: &str,
    name: Option<&str>,
    agent_ids: &[String],
    expected_revision: &str,
) -> RlResult<AssignResult> {
    validate_kind(kind)?;
    for agent in agent_ids {
        target(agent)?;
    }
    let state_path = manifest_file(library, root);
    let mut state = read_manifest(&state_path, root)?;
    if manifest_revision(&state)? != expected_revision {
        return Err(problem(
            "configuration changed in another view; refresh before applying",
        ));
    }
    let previous = state.locals.iter().find(|l| {
        l.kind == kind
            && l.source_path == source_path
            && (kind == "skills" || Some(l.name.as_str()) == name)
    });
    if let Some(local) = previous.filter(|l| l.stored_hash.is_some()) {
        return assign(library, root, kind, &local.id, agent_ids);
    }
    let is_new = previous.is_none();
    let original = state.clone();
    let (mut local, source) = if kind == "skills" {
        let origin = TARGETS
            .iter()
            .find_map(|t| {
                let prefix = format!("{}/", t.skill_path);
                source_path
                    .strip_prefix(&prefix)
                    .filter(|rest| is_safe_directory(rest))
                    .map(|_| t)
            })
            .ok_or_else(|| problem(source_path))?;
        let tree = read_tree(&safe_path(root, source_path)?)?;
        let body = tree
            .get("SKILL.md")
            .ok_or_else(|| problem("SKILL.md missing"))?;
        let body = std::str::from_utf8(&body.bytes).map_err(|e| problem(e.to_string()))?;
        let (skill_name, description) = super::super::parse_skill_frontmatter(body);
        let skill_name = skill_name
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| problem(source_path))?;
        let existing_pos = state
            .locals
            .iter()
            .position(|l| l.kind == "skills" && l.source_dirs().iter().any(|d| d == source_path));
        // source_paths 只保留既有/主来源目录:后续部署生成的目标副本绝不并入来源清单,
        // 否则解除目标 Agent 时会把托管副本误判成原始来源而残留在磁盘上。
        let local = if let Some(pos) = existing_pos {
            let mut existing = state.locals[pos].clone();
            if existing.description.is_empty() {
                existing.description = description.clone().unwrap_or_default();
            }
            existing
        } else {
            LocalResource {
                stored_hash: None,
                kind: kind.to_string(),
                id: format!("{LOCAL_PREFIX}skills:{source_path}"),
                name: skill_name,
                description: description.unwrap_or_default(),
                source_path: source_path.to_string(),
                source_paths: vec![],
                origin_agent: origin.id.to_string(),
            }
        };
        let source = Source::LocalSkill(local.clone(), safe_path(root, source_path)?);
        (local, source)
    } else {
        let target_mcp = MCP_TARGETS
            .iter()
            .find(|t| t.path == source_path)
            .ok_or_else(|| problem(source_path))?;
        let name = name
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| problem("MCP server name required"))?;
        let value = McpDocument::read(root, target_mcp)?
            .entry(target_mcp, name)?
            .ok_or_else(|| problem(name))?;
        let id = format!("{LOCAL_PREFIX}mcp:{source_path}#{name}");
        let server = local_mcp_server(&id, target_mcp, name, &value)?;
        let existing = state
            .locals
            .iter()
            .find(|l| l.kind == "mcp" && l.source_path == source_path && l.name == name);
        let local = if let Some(existing) = existing {
            existing.clone()
        } else {
            LocalResource {
                stored_hash: None,
                kind: kind.to_string(),
                id,
                name: name.to_string(),
                description: server.description.clone().unwrap_or_default(),
                source_path: source_path.to_string(),
                source_paths: vec![],
                origin_agent: target_mcp.agents[0].to_string(),
            }
        };
        let mut server = server;
        server.id = local.id.clone();
        let source = Source::LocalMcp(local.clone(), Box::new(server), value);
        (local, source)
    };
    // 来源位置已被其他资源托管时拒绝抢占(本资源自身的记录除外)。
    let source_busy = state.entries.iter().any(|e| {
        e.kind == kind
            && e.resource_id != local.id
            && if kind == "skills" {
                local.source_dirs().contains(&e.path)
            } else {
                e.path == local.source_path && e.name == local.name
            }
    });
    if source_busy {
        return Err(problem(format!("resource collision: {source_path}")));
    }
    // 同名技能只接管用户选中且内容完全一致的副本，分叉副本走冲突保护。
    let mut matched_copy = false;
    if is_new && kind == "skills" {
        let dir = source_path.rsplit('/').next().unwrap();
        let fingerprint = tree_hash(&read_tree(&safe_path(root, source_path)?)?);
        for agent in agent_ids.iter().filter(|id| **id != local.origin_agent) {
            let path = format!("{}/{dir}", target(agent)?.skill_path);
            if state.entries.iter().any(|e| e.path == path) {
                continue;
            }
            let entry = Deployment {
                kind: kind.to_string(),
                agent_id: agent.clone(),
                resource_id: local.id.clone(),
                name: local.name.clone(),
                path,
                fingerprint: fingerprint.clone(),
            };
            if current_hash(root, &entry).ok().flatten().as_ref() == Some(&fingerprint) {
                state.entries.push(entry);
                matched_copy = true;
            }
        }
    }
    let origin = state
        .entries
        .iter()
        .find(|e| e.kind == kind && e.resource_id == local.id && e.agent_id == local.origin_agent);
    // 未托管行的来源已在磁盘生效，首次点击取消时尚无部署记录。
    let first_disable = is_new && (agent_ids.is_empty() || matched_copy);
    if (first_disable || origin.is_some()) && !agent_ids.contains(&local.origin_agent) {
        sources::store_source(
            library,
            root,
            &mut local,
            &source,
            origin.map(|e| e.fingerprint.as_str()),
        )?;
        if first_disable {
            let fingerprint = local.stored_hash.clone().unwrap();
            state.entries.push(Deployment {
                kind: kind.to_string(),
                agent_id: local.origin_agent.clone(),
                resource_id: local.id.clone(),
                name: local.name.clone(),
                path: local.source_path.clone(),
                fingerprint,
            });
        }
        state.locals.retain(|l| l.id != local.id);
        state.locals.push(local.clone());
        // 先提交可恢复的来源，再走常规部署流程（含冲突校验、共享路径和 MCP 单项编辑）。
        save_manifest(&state_path, &state)?;
        return assign(library, root, kind, &local.id, agent_ids);
    }
    if let Some(pos) = state
        .locals
        .iter()
        .position(|l| l.kind == kind && l.id == local.id)
    {
        state.locals[pos] = local.clone();
    } else {
        state.locals.push(local.clone());
    }
    let wanted: HashSet<&str> = agent_ids.iter().map(String::as_str).collect();
    let mut result = AssignResult::default();
    for agent in TARGETS {
        let existing = state
            .entries
            .iter()
            .any(|e| e.kind == kind && e.agent_id == agent.id && e.resource_id == local.id);
        let selected = wanted.contains(agent.id);
        if !selected && !existing {
            continue;
        }
        match apply_one(
            library,
            root,
            &state_path,
            &mut state,
            kind,
            agent.id,
            &local.id,
            selected,
            Some(&source),
            false,
        ) {
            Ok(changed) => result.applied += usize::from(changed),
            Err(e) => result.failures.push(AssignFailure {
                agent_id: agent.id.to_string(),
                code: e.code().to_string(),
                message: e.message(),
            }),
        }
    }
    if is_new && !matched_copy && result.applied == 0 && !result.failures.is_empty() {
        state
            .locals
            .retain(|l| !(l.kind == kind && l.id == local.id));
    }
    if manifest_revision(&state)? != manifest_revision(&original)? {
        save_manifest(&state_path, &state)?;
    }
    Ok(result)
}
