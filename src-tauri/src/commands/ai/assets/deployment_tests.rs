use super::*;
use serde_json::json;

struct Fixture {
    base: PathBuf,
    library: Library,
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "repomeow-deploy-{}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let root = base.join("project");
        fs::create_dir_all(&root).unwrap();
        let library = Library::new(base.join("data/resource-library"));
        library.ensure().unwrap();
        Self {
            root: fs::canonicalize(root).unwrap(),
            base,
            library,
        }
    }
    fn skill(&self, id: &str, directory: &str, body: &str) {
        let mut skills: SkillLibrary = self.library.read_plain_json(FILE_SKILLS).unwrap();
        skills.skills.retain(|s| s.id != id);
        skills.skills.push(serde_json::from_value(json!({ "id": id, "directory": directory, "name": directory, "description": "", "groupIds": [], "createdAt": 0, "updatedAt": 0 })).unwrap());
        self.library.write_plain_json(FILE_SKILLS, &skills).unwrap();
        self.library.write_body(directory, body).unwrap();
    }
    fn mcp(&self) {
        self.library.write_mcp_json(&vec![json!({ "id": "m1", "name": "context", "description": null, "transport": "stdio", "command": "node", "args": ["server.js"], "env": {"KEY":"secret"}, "url": null, "headers": {}, "enabled": true, "createdAt":0,"updatedAt":0 })]).unwrap();
    }
    fn apply(&self, kind: &str, agent: &str, ids: &[&str]) -> ApplyResult {
        apply(
            &self.library,
            &self.root,
            kind,
            agent,
            &ids.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // 测试只删除明确创建的临时根,解析后验证仍处于系统 TEMP 下。
        if let (Ok(base), Ok(temp)) = (
            fs::canonicalize(&self.base),
            fs::canonicalize(std::env::temp_dir()),
        ) {
            if base.starts_with(&temp) && base != temp {
                let _ = fs::remove_dir_all(base);
            }
        }
    }
}

#[test]
fn skills_copy_all_files_deduplicate_and_update_manually() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    fs::create_dir_all(f.library.root().join("skills/review/references")).unwrap();
    fs::write(
        f.library
            .root()
            .join("skills/review/references/example.bin"),
        [0, 255, 2],
    )
    .unwrap();
    let result = f.apply("skills", "claude", &["s1", "s1"]);
    assert_eq!(result.applied, 1);
    assert!(result.failures.is_empty());
    assert_eq!(
        fs::read(f.root.join(".claude/skills/review/references/example.bin")).unwrap(),
        [0, 255, 2]
    );
    assert_eq!(f.apply("skills", "claude", &["s1"]).applied, 0);
    f.skill("s1", "review", "v2");
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "update"
    );
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/review/SKILL.md")).unwrap(),
        "v1"
    );
    assert_eq!(f.apply("skills", "claude", &["s1"]).applied, 1);
    assert_eq!(f.apply("skills", "claude", &[]).applied, 1);
    assert!(!f.root.join(".claude/skills/review").exists());
    assert!(f.library.root().join("skills/review/SKILL.md").exists());
}

#[test]
fn refuses_unmanaged_and_modified_resources() {
    let f = Fixture::new();
    f.skill("s1", "review", "library");
    fs::create_dir_all(f.root.join(".claude/skills/review")).unwrap();
    fs::write(f.root.join(".claude/skills/review/SKILL.md"), "user").unwrap();
    assert_eq!(f.apply("skills", "claude", &["s1"]).failures.len(), 1);
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/review/SKILL.md")).unwrap(),
        "user"
    );
    assert_eq!(f.apply("skills", "codex", &["s1"]).applied, 1);
    fs::write(f.root.join(".agents/skills/review/SKILL.md"), "local").unwrap();
    assert_eq!(f.apply("skills", "codex", &[]).failures.len(), 1);
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "modified"
    );
}

#[test]
fn source_deletion_keeps_deployment_until_explicit_removal() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    f.apply("skills", "claude", &["s1"]);
    f.library
        .write_plain_json(FILE_SKILLS, &SkillLibrary::default())
        .unwrap();
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "sourceMissing"
    );
    assert_eq!(f.apply("skills", "claude", &["s1"]).applied, 0);
    assert_eq!(f.apply("skills", "claude", &[]).applied, 1);
}

#[test]
fn mcp_preserves_other_settings_and_does_not_persist_secrets_in_manifest() {
    let f = Fixture::new();
    f.mcp();
    fs::create_dir_all(f.root.join(".gemini")).unwrap();
    fs::write(
        f.root.join(".gemini/settings.json"),
        r#"{"theme":"dark","mcpServers":{"existing":{"command":"other"}}}"#,
    )
    .unwrap();
    assert_eq!(f.apply("mcp", "gemini", &["m1"]).applied, 1);
    let file = f.root.join(".gemini/settings.json");
    let before: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(before["theme"], "dark");
    assert_eq!(before["mcpServers"]["context"]["env"]["KEY"], "secret");
    assert!(!fs::read_to_string(manifest_file(&f.library, &f.root))
        .unwrap()
        .contains("secret"));
    assert_eq!(f.apply("mcp", "gemini", &[]).applied, 1);
    let after: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(
        after["mcpServers"]["existing"],
        before["mcpServers"]["existing"]
    );
    assert!(after["mcpServers"].get("context").is_none());
}

#[test]
fn corrupt_mcp_is_not_overwritten_and_toml_comments_survive() {
    let f = Fixture::new();
    f.mcp();
    fs::write(f.root.join(".mcp.json"), "{broken").unwrap();
    assert_eq!(f.apply("mcp", "claude", &["m1"]).failures.len(), 1);
    assert_eq!(
        fs::read_to_string(f.root.join(".mcp.json")).unwrap(),
        "{broken"
    );
    fs::create_dir_all(f.root.join(".codex")).unwrap();
    fs::write(
        f.root.join(".codex/config.toml"),
        "# keep this\nmodel = \"test\"\n[mcp_servers.existing]\ncommand = \"other\"\n",
    )
    .unwrap();
    assert_eq!(f.apply("mcp", "codex", &["m1"]).applied, 1);
    assert_eq!(f.apply("mcp", "codex", &["m1"]).applied, 0);
    assert_eq!(f.apply("mcp", "codex", &[]).applied, 1);
    let text = fs::read_to_string(f.root.join(".codex/config.toml")).unwrap();
    assert!(text.contains("# keep this"));
    assert!(text.contains("mcp_servers.existing"));
}

#[test]
fn rejects_path_escape_and_stable_json_hash_ignores_key_order() {
    let f = Fixture::new();
    assert!(safe_path(&f.root, "../outside").is_err());
    assert!(safe_path(&f.root, "C:/outside").is_err());
    assert!(safe_path(&f.root, ".claude/file:stream").is_err());
    assert_eq!(
        json_hash(&serde_json::from_str::<Value>(r#"{"b":2,"a":{"x":1,"z":2}}"#).unwrap()),
        json_hash(&json!({"a":{"z":2,"x":1},"b":2}))
    );
}

#[test]
fn unsupported_sse_and_shared_reference_removal_are_safe() {
    let f = Fixture::new();
    f.mcp();
    let mut servers: Vec<McpServer> = f.library.read_mcp_json().unwrap();
    servers[0].transport = "sse".into();
    servers[0].url = Some("https://example.test/sse".into());
    assert!(definition(&servers[0], mcp_target("codex").unwrap()).is_err());
    assert_eq!(
        definition(&servers[0], mcp_target("gemini").unwrap()).unwrap()["url"],
        "https://example.test/sse"
    );
    f.skill("s1", "review", "v1");
    f.apply("skills", "claude", &["s1"]);
    // 直接覆盖内存记录构造共享路径,验证删除逻辑不破坏其他引用。
    let state_path = manifest_file(&f.library, &f.root);
    let mut state = read_manifest(&state_path, &f.root).unwrap();
    let mut peer = state.entries[0].clone();
    peer.agent_id = "other".into();
    state.entries.push(peer);
    assert!(apply_one(
        &f.library,
        &f.root,
        &state_path,
        &mut state,
        "skills",
        "claude",
        "s1",
        false,
        None,
        false
    )
    .unwrap());
    assert!(f.root.join(".claude/skills/review/SKILL.md").exists());
    assert_eq!(state.entries.len(), 1);
}

#[test]
fn all_agent_targets_roundtrip_and_preserve_unrelated_mcp_entries() {
    let f = Fixture::new();
    f.mcp();
    for agent in TARGETS.iter().filter(|agent| !agent.mcp_path.is_empty()) {
        let target = mcp_target(agent.id).unwrap();
        if !matches!(target.dialect, "codex" | "dsh") {
            let path = safe_path(&f.root, target.path).unwrap();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, r#"{"keep":{"value":42}}"#).unwrap();
        }
        let added = f.apply("mcp", agent.id, &["m1"]);
        assert!(
            added.failures.is_empty(),
            "{}: {:?}",
            agent.id,
            added
                .failures
                .iter()
                .map(|e| &e.message)
                .collect::<Vec<_>>()
        );
        assert_eq!(added.applied, 1);
        let doc = McpDocument::read(&f.root, target).unwrap();
        let value = doc.entry(target, "context").unwrap().unwrap();
        if agent.id == "opencode" {
            assert_eq!(value["command"], json!(["node", "server.js"]));
            assert_eq!(value["environment"]["KEY"], "secret");
        } else {
            assert_eq!(value["command"], "node");
        }
        assert_eq!(f.apply("mcp", agent.id, &["m1"]).applied, 0);
        assert_eq!(f.apply("mcp", agent.id, &[]).applied, 1);
        if !matches!(target.dialect, "codex" | "dsh") {
            let text = fs::read_to_string(f.root.join(target.path)).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&text).unwrap()["keep"]["value"],
                42,
                "agent={} target.path={} entry.path={} text={text}",
                agent.id,
                target.path,
                mcp_target(agent.id).map(|t| t.path).unwrap_or("?"),
            );
        }
    }
}

#[test]
fn minimax_shares_claude_mcp_config_and_reference_removal() {
    let f = Fixture::new();
    f.mcp();
    assert_eq!(target("minimax").unwrap().mcp_path, ".mcp.json");
    assert_eq!(
        target("minimax").unwrap().mcp_path,
        target("claude").unwrap().mcp_path
    );

    assert_eq!(f.apply("mcp", "claude", &["m1"]).applied, 1);
    assert_eq!(f.apply("mcp", "minimax", &["m1"]).applied, 1);
    let target = mcp_target("minimax").unwrap();
    let doc = McpDocument::read(&f.root, target).unwrap();
    let value = doc.entry(target, "context").unwrap().unwrap();
    assert_eq!(value["type"], "stdio");
    assert_eq!(value["command"], "node");
    let assets = super::super::scan_assets(&f.root.to_string_lossy()).unwrap();
    assert_eq!(assets.mcp[0].agents, ["claude", "minimax"]);

    // 同一文件被两个 Agent 引用时,解除一个不能删除另一个仍在使用的配置。
    assert_eq!(f.apply("mcp", "minimax", &[]).applied, 1);
    let doc = McpDocument::read(&f.root, target).unwrap();
    assert!(doc.entry(target, "context").unwrap().is_some());
    assert_eq!(f.apply("mcp", "claude", &[]).applied, 1);
    let doc = McpDocument::read(&f.root, target).unwrap();
    assert!(doc.entry(target, "context").unwrap().is_none());
}

#[test]
fn invalid_manifest_and_project_local_mcp_changes_fail_closed() {
    let f = Fixture::new();
    f.mcp();
    f.apply("mcp", "claude", &["m1"]);
    let before = snapshot(&f.library, &f.root, "mcp").unwrap().revision;
    let path = f.root.join(".mcp.json");
    fs::write(
        &path,
        r#"{"mcpServers":{"context":{"command":"user-command"}}}"#,
    )
    .unwrap();
    assert_eq!(f.apply("mcp", "claude", &[]).failures.len(), 1);
    assert_eq!(
        snapshot(&f.library, &f.root, "mcp").unwrap().deployments[0].status,
        "modified"
    );
    f.skill("s1", "review", "v1");
    f.apply("skills", "claude", &["s1"]);
    assert_ne!(
        snapshot(&f.library, &f.root, "mcp").unwrap().revision,
        before
    );
    let state_path = manifest_file(&f.library, &f.root);
    let mut state = read_manifest(&state_path, &f.root).unwrap();
    state.entries[0].path = "../outside".into();
    save_manifest(&state_path, &state).unwrap();
    assert!(read_manifest(&state_path, &f.root).is_err());
}

#[test]
fn corrupt_mcp_library_does_not_block_skills_or_remove_existing_mcp() {
    let f = Fixture::new();
    f.mcp();
    f.apply("mcp", "claude", &["m1"]);
    fs::write(f.library.root().join("mcp.json"), b"not json").unwrap();
    let state = snapshot(&f.library, &f.root, "mcp").unwrap();
    assert_eq!(
        state.source_error.as_deref(),
        Some("resource_library_corrupt")
    );
    assert_eq!(state.deployments[0].status, "sourceUnavailable");
    assert_eq!(f.apply("mcp", "claude", &["m1"]).applied, 0);
    f.skill("s1", "review", "v1");
    assert_eq!(f.apply("skills", "claude", &["s1"]).applied, 1);
    assert_eq!(f.apply("mcp", "claude", &[]).applied, 1);
}

#[test]
fn partial_batch_keeps_successful_resources_and_reports_each_failure() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    let result = f.apply("skills", "claude", &["s1", "unknown"]);
    assert_eq!(result.applied, 1);
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].resource_id, "unknown");
    assert!(f.root.join(".claude/skills/review/SKILL.md").exists());
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_escape_source_or_project() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    let outside = f.base.join("outside");
    fs::create_dir_all(&outside).unwrap();
    symlink(&outside, f.root.join(".claude")).unwrap();
    assert_eq!(f.apply("skills", "claude", &["s1"]).failures.len(), 1);
    symlink(&outside, f.library.root().join("skills/review/link")).unwrap();
    assert_eq!(f.apply("skills", "codex", &["s1"]).failures.len(), 1);
}

#[test]
fn shortlist_add_assign_remove_flow() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    // 添加仅登记项目列表,不产生任何部署文件。
    let added = add(&f.library, &f.root, "skills", &["s1".to_string()]).unwrap();
    assert_eq!(added.applied, 1);
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.shortlist, vec!["s1".to_string()]);
    assert!(snap.deployments.is_empty());
    assert!(!f.root.join(".claude/skills/review").exists());
    // 重复添加幂等;未知来源按条目报错。
    assert_eq!(
        add(&f.library, &f.root, "skills", &["s1".to_string()])
            .unwrap()
            .applied,
        0
    );
    let bad = add(&f.library, &f.root, "skills", &["ghost".to_string()]).unwrap();
    assert_eq!(bad.failures.len(), 1);
    assert_eq!(bad.failures[0].code, "resource_library_skill_not_found");
    // 配置到两个 Agent,shortlist 保持不变。
    let assigned = assign(
        &f.library,
        &f.root,
        "skills",
        "s1",
        &["claude".to_string(), "cursor".to_string()],
    )
    .unwrap();
    assert_eq!(assigned.applied, 2);
    assert!(f.root.join(".claude/skills/review/SKILL.md").exists());
    assert!(f.root.join(".cursor/skills/review/SKILL.md").exists());
    // 取消全部 Agent 后仍保留在列表中。
    let cleared = assign(&f.library, &f.root, "skills", "s1", &[]).unwrap();
    assert_eq!(cleared.applied, 2);
    assert!(!f.root.join(".claude/skills/review").exists());
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.shortlist, vec!["s1".to_string()]);
    assert!(snap.deployments.is_empty());
    // 移除出列表;已部署资源移除时会先解除全部 Agent 配置。
    assign(&f.library, &f.root, "skills", "s1", &["claude".to_string()]).unwrap();
    remove_resource(&f.library, &f.root, "skills", "s1").unwrap();
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert!(snap.shortlist.is_empty());
    assert!(snap.deployments.is_empty());
    assert!(!f.root.join(".claude/skills/review").exists());
}

#[test]
fn assign_auto_enlists_deployed_resource_and_rejects_unknown_agent() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    // 未先添加、直接配置:自动加入项目列表。
    assign(&f.library, &f.root, "skills", "s1", &["claude".to_string()]).unwrap();
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().shortlist,
        vec!["s1".to_string()]
    );
    assert!(assign(&f.library, &f.root, "skills", "s1", &["ghost".to_string()]).is_err());
}

#[test]
fn skill_choice_carries_marketplace_source() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    f.skill("s2", "local", "v1");
    let mut skills: SkillLibrary = f.library.read_plain_json(FILE_SKILLS).unwrap();
    let skill = skills.skills.iter_mut().find(|s| s.id == "s1").unwrap();
    skill.marketplace = Some(crate::commands::ai::resource_library::MarketplaceSource {
        source: "owner/repo".to_string(),
        ..Default::default()
    });
    f.library.write_plain_json(FILE_SKILLS, &skills).unwrap();
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    let by_id = |id: &str| snap.resources.iter().find(|r| r.id == id).unwrap();
    assert_eq!(by_id("s1").source.as_deref(), Some("owner/repo"));
    assert_eq!(by_id("s2").source, None);
}
#[test]
fn import_unmanaged_skill_enlists_with_current_content() {
    let f = Fixture::new();
    // 项目里手写的技能(非托管):含 SKILL.md 之外的文件
    let dir = f.root.join(".claude/skills/manual");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: manual\ndescription: 手写\n---\nbody",
    )
    .unwrap();
    fs::write(dir.join("extra.txt"), "x").unwrap();
    let outcome = import_skill(&f.library, &f.root, ".claude/skills/manual").unwrap();
    assert!(!outcome.existed);
    // 收入资源库(含全部文件)
    let skills: SkillLibrary = f.library.read_plain_json(FILE_SKILLS).unwrap();
    let skill = skills
        .skills
        .iter()
        .find(|s| s.id == outcome.resource_id)
        .unwrap();
    assert!(f
        .library
        .root()
        .join(DIR_SKILLS)
        .join(&skill.directory)
        .join("extra.txt")
        .exists());
    // 认领为托管且指纹取现状 → configured
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.shortlist, vec![outcome.resource_id.clone()]);
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(snap.deployments[0].status, "configured");
    assert_eq!(snap.deployments[0].entry.agent_id, "claude");
    // 另一个 Agent 目录下同名技能:复用库中已有条目,内容不同 → 可更新
    let dir2 = f.root.join(".cursor/skills/other");
    fs::create_dir_all(&dir2).unwrap();
    fs::write(dir2.join("SKILL.md"), "---\nname: manual\n---\nother body").unwrap();
    let outcome2 = import_skill(&f.library, &f.root, ".cursor/skills/other").unwrap();
    assert!(outcome2.existed);
    assert_eq!(outcome2.resource_id, outcome.resource_id);
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    let cursor = snap
        .deployments
        .iter()
        .find(|d| d.entry.agent_id == "cursor")
        .unwrap();
    assert_eq!(cursor.status, "update");
    // 目录归属不明或穿越路径一律拒绝
    assert!(import_skill(&f.library, &f.root, ".claude/skills/..").is_err());
    assert!(import_skill(&f.library, &f.root, "docs/guide").is_err());
}

#[test]
fn import_unmanaged_mcp_enlists_with_current_value() {
    let f = Fixture::new();
    fs::write(
        f.root.join(".mcp.json"),
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "context": {"type": "stdio", "command": "node", "args": ["server.js"], "env": {"KEY": "secret"}}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let outcome = import_mcp(&f.library, &f.root, ".mcp.json", "context").unwrap();
    assert!(!outcome.existed);
    let list: Vec<McpServer> = f.library.read_mcp_json().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].command.as_deref(), Some("node"));
    assert_eq!(list[0].env.get("KEY").map(String::as_str), Some("secret"));
    let snap = snapshot(&f.library, &f.root, "mcp").unwrap();
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(snap.deployments[0].status, "configured");
    assert_eq!(snap.deployments[0].entry.agent_id, "claude");
    assert_eq!(snap.shortlist, vec![outcome.resource_id.clone()]);
    // 不存在的服务器/未知文件一律报错
    assert!(import_mcp(&f.library, &f.root, ".mcp.json", "ghost").is_err());
    assert!(import_mcp(&f.library, &f.root, "mcp.json", "context").is_err());
}

#[test]
fn parse_server_value_covers_project_dialects() {
    let claude = &MCP_TARGETS[0];
    let def = parse_server_value(
        claude,
        "s",
        &json!({"type": "sse", "url": "https://x", "headers": {"A": "b"}}),
    )
    .unwrap();
    assert_eq!(def.transport, "sse");
    assert_eq!(def.url.as_deref(), Some("https://x"));
    assert_eq!(def.headers.get("A").map(String::as_str), Some("b"));
    let opencode = MCP_TARGETS
        .iter()
        .find(|t| t.dialect == "opencode")
        .unwrap();
    let def = parse_server_value(
        opencode,
        "s",
        &json!({"type": "local", "command": ["npx", "srv", "--x"], "environment": {"K": "v"}}),
    )
    .unwrap();
    assert_eq!(def.command.as_deref(), Some("npx"));
    assert_eq!(def.args, vec!["srv".to_string(), "--x".to_string()]);
    assert_eq!(def.env.get("K").map(String::as_str), Some("v"));
    let codex = MCP_TARGETS.iter().find(|t| t.dialect == "codex").unwrap();
    let def = parse_server_value(
        codex,
        "s",
        &json!({"url": "https://x", "http_headers": {"A": "b"}}),
    )
    .unwrap();
    assert_eq!(def.transport, "http");
    assert_eq!(def.headers.get("A").map(String::as_str), Some("b"));
    let gemini = MCP_TARGETS.iter().find(|t| t.dialect == "gemini").unwrap();
    let def = parse_server_value(gemini, "s", &json!({"httpUrl": "https://x"})).unwrap();
    assert_eq!(def.transport, "http");
    let def = parse_server_value(gemini, "s", &json!({"url": "https://x"})).unwrap();
    assert_eq!(def.transport, "sse");
    // 既无 command 也无 url 的定义拒绝
    assert!(parse_server_value(claude, "s", &json!({})).is_err());
    assert!(parse_server_value(opencode, "s", &json!({"type": "local"})).is_err());
}

#[test]
fn claim_local_skill_configures_agents_without_library_import() {
    let f = Fixture::new();
    let dir = f.root.join(".zcode/skills/release-tagger");
    fs::create_dir_all(&dir).unwrap();
    let body = "---\nname: release-tagger\ndescription: 打 tag\n---\nv1\n";
    fs::write(dir.join("SKILL.md"), body).unwrap();

    // 认领:不入库,来源 Agent(zcode)按现状登记为已配置。
    let outcome = claim_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/release-tagger",
        None,
    )
    .unwrap();
    assert_eq!(
        outcome.resource_id,
        "local:skills:.zcode/skills/release-tagger"
    );
    let data: SkillLibrary = f.library.read_plain_json(FILE_SKILLS).unwrap();
    assert!(data.skills.is_empty());
    // 幂等:重复认领返回同一 ID,不产生重复记录。
    let again = claim_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/release-tagger",
        None,
    )
    .unwrap();
    assert_eq!(again.resource_id, outcome.resource_id);
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.resources.len(), 1);
    assert_eq!(snap.resources[0].name, "release-tagger");
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(snap.deployments[0].entry.agent_id, "zcode");
    assert_eq!(snap.deployments[0].status, "configured");

    // 配置到 claude:复制内容;解除 claude:删除副本,来源不动。
    let r = assign(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        &["zcode".to_string(), "claude".to_string()],
    )
    .unwrap();
    assert!(r.failures.is_empty());
    assert_eq!(r.applied, 1);
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/release-tagger/SKILL.md")).unwrap(),
        body
    );

    // 来源编辑后:来源 Agent 显示 modified,其他 Agent 显示 update,重新 assign 应用更新。
    let body_v2 = body.replace("v1", "v2");
    fs::write(dir.join("SKILL.md"), &body_v2).unwrap();
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    let status = |agent: &str| {
        snap.deployments
            .iter()
            .find(|d| d.entry.agent_id == agent)
            .unwrap()
            .status
            .clone()
    };
    assert_eq!(status("zcode"), "modified");
    assert_eq!(status("claude"), "update");
    let r = assign(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        &["zcode".to_string(), "claude".to_string()],
    )
    .unwrap();
    assert_eq!(r.applied, 1);
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/release-tagger/SKILL.md")).unwrap(),
        body_v2
    );

    let r = assign(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        &["zcode".to_string()],
    )
    .unwrap();
    assert_eq!(r.applied, 1);
    assert!(!f.root.join(".claude/skills/release-tagger").exists());
    assert!(dir.join("SKILL.md").exists());

    // 解除来源 Agent:仅删记录保留文件;最后一个部署解除后仍可在项目列表重新选择。
    let r = assign(&f.library, &f.root, "skills", &outcome.resource_id, &[]).unwrap();
    assert_eq!(r.applied, 1);
    assert!(dir.join("SKILL.md").exists());
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert!(snap.deployments.is_empty());
    assert_eq!(snap.resources.len(), 1);
    assert_eq!(snap.shortlist, [outcome.resource_id]);
}

#[test]
fn claim_local_skill_merges_same_name_copies_across_agent_dirs() {
    let f = Fixture::new();
    let body_v1 = "---\nname: release-tagger\ndescription: 发版\n---\nv1\n";
    let zcode_dir = f.root.join(".zcode/skills/release-tagger");
    let codex_dir = f.root.join(".agents/skills/release-tagger");
    fs::create_dir_all(&zcode_dir).unwrap();
    fs::create_dir_all(&codex_dir).unwrap();
    fs::write(zcode_dir.join("SKILL.md"), body_v1).unwrap();
    fs::write(codex_dir.join("SKILL.md"), body_v1).unwrap();

    // 认领视为一体:同名副本一并登记,各按现状指纹;来源目录按 Agent 目标顺序展示。
    let outcome = claim_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/release-tagger",
        None,
    )
    .unwrap();
    assert_eq!(
        outcome.resource_id,
        "local:skills:.zcode/skills/release-tagger"
    );
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.resources.len(), 1);
    assert_eq!(
        snap.resources[0].source_dirs,
        Some(vec![
            ".agents/skills/release-tagger".to_string(),
            ".zcode/skills/release-tagger".to_string(),
        ])
    );
    assert_eq!(snap.deployments.len(), 2);
    let status = |snap: &ProjectResourceSnapshot, agent: &str| {
        snap.deployments
            .iter()
            .find(|d| d.entry.agent_id == agent)
            .unwrap()
            .status
            .clone()
    };
    assert_eq!(status(&snap, "codex"), "configured");
    assert_eq!(status(&snap, "zcode"), "configured");

    // 从另一个副本目录重复认领:合并到同一资源,不产生重复记录。
    let again = claim_local(
        &f.library,
        &f.root,
        "skills",
        ".agents/skills/release-tagger",
        None,
    )
    .unwrap();
    assert_eq!(again.resource_id, outcome.resource_id);
    assert_eq!(
        snapshot(&f.library, &f.root, "skills")
            .unwrap()
            .deployments
            .len(),
        2
    );

    // 副本本地编辑 → modified;副本不是主来源,reapply 以主来源内容覆盖统一。
    let body_v2 = body_v1.replace("v1", "v2");
    fs::write(codex_dir.join("SKILL.md"), &body_v2).unwrap();
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(status(&snap, "codex"), "modified");
    repair(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        "codex",
        "reapply",
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(codex_dir.join("SKILL.md")).unwrap(),
        body_v1
    );
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(status(&snap, "codex"), "configured");

    // 主来源编辑:主来源落 modified,副本落 update;assign 把主来源内容传播到副本。
    let body_v3 = body_v1.replace("v1", "v3");
    fs::write(zcode_dir.join("SKILL.md"), &body_v3).unwrap();
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(status(&snap, "zcode"), "modified");
    assert_eq!(status(&snap, "codex"), "update");
    let r = assign(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        &["zcode".to_string(), "codex".to_string()],
    )
    .unwrap();
    assert!(r.failures.is_empty());
    assert_eq!(r.applied, 1);
    assert_eq!(
        fs::read_to_string(codex_dir.join("SKILL.md")).unwrap(),
        body_v3
    );

    // 解除副本 Agent:仅删记录保留文件,本地来源记录仍在(主来源条目还在)。
    let r = assign(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        &["zcode".to_string()],
    )
    .unwrap();
    assert_eq!(r.applied, 1);
    assert!(codex_dir.join("SKILL.md").exists());
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(snap.resources.len(), 1);

    // 认领第三个目录新出现的同名副本:合并进既有资源;磁盘上仍在的副本一并补登记。
    let claude_dir = f.root.join(".claude/skills/release-tagger");
    fs::create_dir_all(&claude_dir).unwrap();
    fs::write(claude_dir.join("SKILL.md"), body_v1).unwrap();
    let merged = claim_local(
        &f.library,
        &f.root,
        "skills",
        ".claude/skills/release-tagger",
        None,
    )
    .unwrap();
    assert_eq!(merged.resource_id, outcome.resource_id);
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.deployments.len(), 3);
    assert_eq!(
        snap.resources[0].source_dirs,
        Some(vec![
            ".claude/skills/release-tagger".to_string(),
            ".agents/skills/release-tagger".to_string(),
            ".zcode/skills/release-tagger".to_string(),
        ])
    );

    // 导入资源库:任一副本路径都能匹配迁移,部署记录改挂库资源 ID,本地来源记录清除。
    let imported = import_skill(&f.library, &f.root, ".agents/skills/release-tagger").unwrap();
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.resources.len(), 1);
    assert!(snap.resources[0].source_dirs.is_none());
    assert_eq!(snap.deployments.len(), 3);
    assert!(snap
        .deployments
        .iter()
        .all(|d| d.entry.resource_id == imported.resource_id));
}

#[test]
fn claim_local_mcp_deploys_translated_and_preserves_origin() {
    let f = Fixture::new();
    fs::create_dir_all(f.root.join(".zcode")).unwrap();
    fs::write(
        f.root.join(".zcode/config.json"),
        json!({ "mcp": { "servers": { "ctx": { "command": "node", "args": ["s.js"] } } } })
            .to_string(),
    )
    .unwrap();
    let outcome = claim_local(
        &f.library,
        &f.root,
        "mcp",
        ".zcode/config.json",
        Some("ctx"),
    )
    .unwrap();
    assert_eq!(outcome.resource_id, "local:mcp:.zcode/config.json#ctx");
    // 不入库
    let servers: Vec<McpServer> = f.library.read_mcp_json().unwrap();
    assert!(servers.is_empty());

    let r = assign(
        &f.library,
        &f.root,
        "mcp",
        &outcome.resource_id,
        &["zcode".to_string(), "claude".to_string()],
    )
    .unwrap();
    assert!(r.failures.is_empty());
    let doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(f.root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["ctx"]["command"], "node");

    // 移除:副本删除,来源文件保持原样,本地记录清理。
    let r = remove_resource(&f.library, &f.root, "mcp", &outcome.resource_id).unwrap();
    assert!(r.failures.is_empty());
    let doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(f.root.join(".mcp.json")).unwrap()).unwrap();
    assert!(doc["mcpServers"].get("ctx").is_none());
    let origin: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(f.root.join(".zcode/config.json")).unwrap())
            .unwrap();
    assert_eq!(origin["mcp"]["servers"]["ctx"]["command"], "node");
    let snap = snapshot(&f.library, &f.root, "mcp").unwrap();
    assert!(snap.deployments.is_empty());
    assert!(snap.resources.is_empty());
}

#[test]
fn delete_unmanaged_removes_files_and_rejects_managed() {
    let f = Fixture::new();
    // skills:未托管目录整体删除
    fs::create_dir_all(f.root.join(".claude/skills/local-skill")).unwrap();
    fs::write(f.root.join(".claude/skills/local-skill/SKILL.md"), "body").unwrap();
    delete_unmanaged(
        &f.library,
        &f.root,
        "skills",
        ".claude/skills/local-skill",
        None,
    )
    .unwrap();
    assert!(!f.root.join(".claude/skills/local-skill").exists());
    // 路径不在任何 Agent skills 目录下 → 拒绝
    assert!(delete_unmanaged(&f.library, &f.root, "skills", "docs/guide", None).is_err());
    // mcp:仅从配置文件中移除指定条目,其余保留
    fs::write(
        f.root.join(".mcp.json"),
        json!({"mcpServers": {"orphan": {"command": "node"}, "keep": {"command": "node"}}})
            .to_string(),
    )
    .unwrap();
    delete_unmanaged(&f.library, &f.root, "mcp", ".mcp.json", Some("orphan")).unwrap();
    let text = fs::read_to_string(f.root.join(".mcp.json")).unwrap();
    assert!(!text.contains("orphan"));
    assert!(text.contains("keep"));
    // 已部署(托管)的路径/条目 → 拒绝
    f.skill("s1", "review", "v1");
    f.apply("skills", "claude", &["s1"]);
    assert!(
        delete_unmanaged(&f.library, &f.root, "skills", ".claude/skills/review", None).is_err()
    );
    f.mcp();
    f.apply("mcp", "claude", &["m1"]);
    assert!(delete_unmanaged(&f.library, &f.root, "mcp", ".mcp.json", Some("context")).is_err());
}

#[test]
fn repair_reapply_overwrites_local_modifications() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    f.apply("skills", "claude", &["s1"]);
    // 本地手工改动 → modified,常规解除被拒。
    fs::write(f.root.join(".claude/skills/review/SKILL.md"), "local edit").unwrap();
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "modified"
    );
    assert_eq!(f.apply("skills", "claude", &[]).failures.len(), 1);
    repair(&f.library, &f.root, "skills", "s1", "claude", "reapply").unwrap();
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/review/SKILL.md")).unwrap(),
        "v1"
    );
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "configured"
    );
}

#[test]
fn repair_detach_keeps_files_and_releases_record() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    f.apply("skills", "claude", &["s1"]);
    let edited = "---\nname: review\n---\nlocal edit";
    fs::write(f.root.join(".claude/skills/review/SKILL.md"), edited).unwrap();
    repair(&f.library, &f.root, "skills", "s1", "claude", "detach").unwrap();
    // 文件保留、记录解除;路径回到非托管,可重新认领。
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/review/SKILL.md")).unwrap(),
        edited
    );
    assert!(snapshot(&f.library, &f.root, "skills")
        .unwrap()
        .deployments
        .is_empty());
    claim_local(&f.library, &f.root, "skills", ".claude/skills/review", None).unwrap();
    // 未部署的记录不允许修复;未知动作报错。
    assert!(repair(&f.library, &f.root, "skills", "s1", "gemini", "detach").is_err());
    assert!(repair(&f.library, &f.root, "skills", "s1", "claude", "bogus").is_err());
}

#[test]
fn repair_reapply_adopts_local_origin_baseline() {
    let f = Fixture::new();
    fs::create_dir_all(f.root.join(".claude/skills/mine")).unwrap();
    fs::write(
        f.root.join(".claude/skills/mine/SKILL.md"),
        "---\nname: mine\n---\nv1",
    )
    .unwrap();
    let outcome = claim_local(&f.library, &f.root, "skills", ".claude/skills/mine", None).unwrap();
    // 本地修改来源文件本身 → modified;来源 Agent 的 reapply 认领现状为新基线。
    fs::write(
        f.root.join(".claude/skills/mine/SKILL.md"),
        "---\nname: mine\n---\nv2",
    )
    .unwrap();
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "modified"
    );
    repair(
        &f.library,
        &f.root,
        "skills",
        &outcome.resource_id,
        "claude",
        "reapply",
    )
    .unwrap();
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().deployments[0].status,
        "configured"
    );
    assert_eq!(
        fs::read_to_string(f.root.join(".claude/skills/mine/SKILL.md")).unwrap(),
        "---\nname: mine\n---\nv2"
    );
}

#[test]
fn opencode_v2_mcp_uses_nested_servers_and_jsonc() {
    let f = Fixture::new();
    f.mcp();
    fs::write(
        f.root.join("opencode.jsonc"),
        r#"{
  "$schema": "https://opencode.ai/config.json",
  // OpenCode 2 将服务器放在 mcp.servers 下。
  "mcp": {
    "timeout": { "startup": 45000 },
    "servers": {
      "existing": { "type": "local", "command": ["other"] },
    },
  },
}
"#,
    )
    .unwrap();

    let target = mcp_target("opencode").unwrap();
    assert_eq!(target.path, "opencode.jsonc");
    assert_eq!(target.key, "mcp.servers");
    assert_eq!(f.apply("mcp", "opencode", &["m1"]).applied, 1);
    let doc: Value = serde_json::from_slice(&fs::read(f.root.join(target.path)).unwrap()).unwrap();
    assert_eq!(doc["$schema"], "https://opencode.ai/config.json");
    assert_eq!(doc["mcp"]["timeout"]["startup"], 45000);
    assert_eq!(
        doc["mcp"]["servers"]["existing"]["command"],
        json!(["other"])
    );
    assert_eq!(
        doc["mcp"]["servers"]["context"]["command"],
        json!(["node", "server.js"])
    );
    let assets = super::super::scan_assets(&f.root.to_string_lossy()).unwrap();
    assert!(assets
        .files
        .iter()
        .any(|item| item.path == "opencode.jsonc"));
    assert_eq!(
        assets
            .mcp
            .iter()
            .find(|item| item.path == target.path)
            .unwrap()
            .servers
            .len(),
        2
    );

    assert_eq!(f.apply("mcp", "opencode", &[]).applied, 1);
    let doc: Value = serde_json::from_slice(&fs::read(f.root.join(target.path)).unwrap()).unwrap();
    assert!(doc["mcp"]["servers"].get("context").is_none());
    assert_eq!(
        doc["mcp"]["servers"]["existing"]["command"],
        json!(["other"])
    );
}

#[test]
fn vscode_mcp_jsonc_is_readable_and_deployable() {
    let f = Fixture::new();
    f.mcp();
    fs::create_dir_all(f.root.join(".vscode")).unwrap();
    // VS Code 官方允许注释与尾逗号;此前整体解析失败落 conflict。
    fs::write(
        f.root.join(".vscode/mcp.json"),
        "{\n  // 已有服务器\n  \"servers\": {\n    \"existing\": { \"command\": \"other\" },\n  },\n}\n",
    )
    .unwrap();
    assert_eq!(f.apply("mcp", "copilot", &["m1"]).applied, 1);
    let file = f.root.join(".vscode/mcp.json");
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["servers"]["existing"]["command"], "other");
    assert_eq!(doc["servers"]["context"]["command"], "node");
    assert_eq!(
        snapshot(&f.library, &f.root, "mcp").unwrap().deployments[0].status,
        "configured"
    );
    assert_eq!(f.apply("mcp", "copilot", &[]).applied, 1);
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(doc["servers"].get("context").is_none());
    assert_eq!(doc["servers"]["existing"]["command"], "other");
    // 纯 JSON 目标仍拒绝注释(不扩大方言)。
    fs::write(f.root.join(".mcp.json"), "{ // nope\n}").unwrap();
    assert_eq!(f.apply("mcp", "claude", &["m1"]).failures.len(), 1);
}

#[test]
fn repair_reapply_restores_modified_mcp_entry() {
    let f = Fixture::new();
    f.mcp();
    f.apply("mcp", "claude", &["m1"]);
    // 本地改端口等字段 → modified;常规更新/解除均被拒。
    let file = f.root.join(".mcp.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    doc["mcpServers"]["context"]["command"] = json!("deno");
    fs::write(&file, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    assert_eq!(
        snapshot(&f.library, &f.root, "mcp").unwrap().deployments[0].status,
        "modified"
    );
    repair(&f.library, &f.root, "mcp", "m1", "claude", "reapply").unwrap();
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["context"]["command"], "node");
    assert_eq!(
        snapshot(&f.library, &f.root, "mcp").unwrap().deployments[0].status,
        "configured"
    );
    // detach:条目保留在文件中,记录解除。
    let mut doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    doc["mcpServers"]["context"]["command"] = json!("deno");
    fs::write(&file, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    repair(&f.library, &f.root, "mcp", "m1", "claude", "detach").unwrap();
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["context"]["command"], "deno");
    assert!(snapshot(&f.library, &f.root, "mcp")
        .unwrap()
        .deployments
        .is_empty());
}

#[test]
fn parse_jsonc_strips_comments_and_trailing_commas_but_keeps_strings() {
    use super::super::mcp_formats::parse_jsonc;
    let value = parse_jsonc(
        "{\n  \"url\": \"https://a.test//keep\", // tail\n  \"esc\": \"a\\\"/*b*/\",\n  /* block\n  comment */\n  \"list\": [1, 2,],\n}\n",
    )
    .unwrap();
    assert_eq!(value["url"], "https://a.test//keep");
    assert_eq!(value["esc"], "a\"/*b*/");
    assert_eq!(value["list"], json!([1, 2]));
    assert!(parse_jsonc("{ broken").is_err());
}

#[test]
fn new_agents_skills_roundtrip() {
    let f = Fixture::new();
    f.skill(
        "s1",
        "review",
        "---\nname: review\ndescription: Review\n---\nReview",
    );
    for id in ["kimi", "dsh", "minimax", "pi"] {
        let agent = target(id).unwrap();
        assert_eq!(f.apply("skills", id, &["s1"]).applied, 1);
        let dir = format!("{}/review", agent.skill_path);
        assert!(f.root.join(&dir).join("SKILL.md").exists());
        assert!(super::super::scan_project_skills(&f.root)
            .iter()
            .any(|s| s.dir == dir));
        assert_eq!(f.apply("skills", id, &[]).applied, 1);
        assert!(!f.root.join(&dir).exists());
        if agent.mcp_path.is_empty() {
            f.mcp();
            assert!(!f.apply("mcp", id, &["m1"]).failures.is_empty());
        }
    }
}

#[test]
fn kimi_mcp_transport_roundtrip() {
    let target = mcp_target("kimi").unwrap();
    for transport in ["http", "sse"] {
        let input = parse_server_value(
            target,
            "remote",
            &json!({
                "url": "https://example.com/mcp", "transport": transport
            }),
        )
        .unwrap();
        assert_eq!(input.transport, transport);
        let server: McpServer = serde_json::from_value(json!({
            "id": "remote", "name": "remote", "transport": transport,
            "url": "https://example.com/mcp", "enabled": true,
            "args": [], "env": {}, "headers": {}, "createdAt": 0, "updatedAt": 0
        }))
        .unwrap();
        let value = definition(&server, target).unwrap();
        assert_eq!(value["transport"], transport);
        assert!(value.get("type").is_none());
    }
}

#[test]
fn pi_mcp_deploy_scan_and_remove_preserves_existing_config() {
    let f = Fixture::new();
    f.mcp();
    fs::create_dir_all(f.root.join(".pi")).unwrap();
    let file = f.root.join(".pi/mcp.json");
    let original = json!({"custom": true, "mcpServers": {
        "existing": {"url": "https://example.com/mcp", "oauth": {"enabled": true}}
    }});
    fs::write(&file, original.to_string()).unwrap();
    assert_eq!(target("pi").unwrap().mcp_path, ".pi/mcp.json");
    let result = f.apply("mcp", "pi", &["m1"]);
    assert!(result.failures.is_empty());
    assert_eq!(result.applied, 1);
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["context"]["command"], "node");
    assert_eq!(doc["mcpServers"]["context"]["type"], "stdio");
    assert_eq!(f.apply("mcp", "pi", &["m1"]).applied, 0);
    let snap = snapshot(&f.library, &f.root, "mcp").unwrap();
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(f.apply("mcp", "pi", &[]).applied, 1);
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc, original);
}

#[test]
fn pi_mcp_transport_roundtrip_and_validation() {
    let target = mcp_target("pi").unwrap();
    for (transport, config) in [
        (
            "stdio",
            json!({"command": "node", "args": ["server.js"], "env": {"TOKEN": "${TOKEN}"}}),
        ),
        (
            "http",
            json!({"url": "https://example.com/mcp", "type": "streamable-http", "headers": {"Authorization": "Bearer ${TOKEN}"}}),
        ),
    ] {
        let input = parse_server_value(target, "my-server", &config).unwrap();
        assert_eq!(input.transport, transport);
        let mut value = serde_json::to_value(&input).unwrap();
        value["id"] = json!("m1");
        value["createdAt"] = json!(0);
        value["updatedAt"] = json!(0);
        let server: McpServer = serde_json::from_value(value).unwrap();
        let generated = definition(&server, target).unwrap();
        let parsed = parse_server_value(target, "my-server", &generated).unwrap();
        assert_eq!(parsed.transport, transport);
        assert_eq!(parsed.env, input.env);
        assert_eq!(parsed.headers, input.headers);
        assert_eq!(parsed.args, input.args);
        assert_eq!(parsed.url, input.url);
        let mut unsupported = server.clone();
        unsupported.transport = "sse".into();
        assert!(definition(&unsupported, target).is_err());
        unsupported = server;
        unsupported.name = "invalid.name".into();
        assert!(definition(&unsupported, target).is_err());
    }
    assert!(parse_server_value(
        target,
        "remote",
        &json!({"type":"sse", "url":"https://example.com/sse"})
    )
    .is_err());
    assert!(parse_server_value(target, "invalid.name", &json!({"command":"node"})).is_err());
    assert!(
        parse_server_value(target, "remote", &json!({"type":"http", "command":"node"})).is_err()
    );
}

#[test]
fn pi_mcp_rejects_normalized_name_collision() {
    let f = Fixture::new();
    fs::create_dir_all(f.root.join(".pi")).unwrap();
    let file = f.root.join(".pi/mcp.json");
    let original = json!({"mcpServers": {"my_server": {"command": "node"}}}).to_string();
    fs::write(&file, &original).unwrap();
    let target = mcp_target("pi").unwrap();
    let doc = super::super::deployment_mcp::McpDocument::read(&f.root, target).unwrap();
    assert!(doc
        .edit(target, "my-server", Some(&json!({"command": "node"})))
        .is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn pi_mcp_scan_claim_and_assign() {
    let f = Fixture::new();
    fs::create_dir_all(f.root.join(".pi")).unwrap();
    let file = f.root.join(".pi/mcp.json");
    let original = json!({"mcpServers": {"docs": {"url": "https://example.com/mcp", "type": "streamable-http"}}}).to_string();
    fs::write(&file, &original).unwrap();
    let entries = super::super::read_mcp_servers(&file, mcp_target("pi").unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "docs");
    let outcome = claim_local(&f.library, &f.root, "mcp", ".pi/mcp.json", Some("docs")).unwrap();
    assert_eq!(outcome.resource_id, "local:mcp:.pi/mcp.json#docs");
    let result = assign(
        &f.library,
        &f.root,
        "mcp",
        &outcome.resource_id,
        &["pi".into(), "claude".into()],
    )
    .unwrap();
    assert!(result.failures.is_empty());
    let doc: Value = serde_json::from_slice(&fs::read(f.root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["docs"]["type"], "http");
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn dsh_mcp_deploy_scan_and_remove_preserves_existing_patch() {
    let f = Fixture::new();
    f.mcp();
    fs::create_dir_all(f.root.join(".dsh")).unwrap();
    let file = f.root.join(".dsh/mcp.cordis.yml");
    let original = r#"- insert:
    - id: existing
      name: '@deepseek-ai/dsh-mcp-client'
      config:
        serverName: existing
        transport: streamable-http
        url: https://example.com/mcp
- id: unrelated
  disabled: true
"#;
    fs::write(&file, original).unwrap();
    assert_eq!(target("dsh").unwrap().mcp_path, ".dsh/mcp.cordis.yml");
    let result = f.apply("mcp", "dsh", &["m1"]);
    assert!(result.failures.is_empty());
    assert_eq!(result.applied, 1);
    let target = mcp_target("dsh").unwrap();
    let doc = McpDocument::read(&f.root, target).unwrap();
    let value = doc.entry(target, "context").unwrap().unwrap();
    assert_eq!(value["serverName"], "context");
    assert_eq!(value["transport"], "stdio");
    assert_eq!(value["command"], "node");
    assert_eq!(value["args"], json!(["server.js"]));
    assert_eq!(value["env"]["KEY"], "secret");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("repomeow-mcp-context"));
    let assets = super::super::scan_assets(&f.root.to_string_lossy()).unwrap();
    let mcp = assets
        .mcp
        .iter()
        .find(|item| item.path == target.path)
        .unwrap();
    assert_eq!(mcp.agents, ["dsh"]);
    assert_eq!(mcp.servers.len(), 2);
    assert_eq!(f.apply("mcp", "dsh", &["m1"]).applied, 0);
    assert_eq!(f.apply("mcp", "dsh", &[]).applied, 1);
    let after =
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&fs::read_to_string(&file).unwrap())
            .unwrap();
    let before = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(original).unwrap();
    assert_eq!(after, before);
}

#[test]
fn dsh_mcp_transport_roundtrip_claim_and_validation() {
    let target = mcp_target("dsh").unwrap();
    for (transport, config) in [
        (
            "stdio",
            json!({"serverName": "my-server", "transport": "stdio", "command": "node", "args": ["server.js"], "env": {"TOKEN": "${TOKEN}"}}),
        ),
        (
            "http",
            json!({"serverName": "my-server", "transport": "streamable-http", "url": "https://example.com/mcp", "headers": {"Authorization": "Bearer ${TOKEN}"}}),
        ),
    ] {
        let input = parse_server_value(target, "my-server", &config).unwrap();
        assert_eq!(input.transport, transport);
        let mut value = serde_json::to_value(&input).unwrap();
        value["id"] = json!("m1");
        value["createdAt"] = json!(0);
        value["updatedAt"] = json!(0);
        let server: McpServer = serde_json::from_value(value).unwrap();
        let generated = definition(&server, target).unwrap();
        let parsed = parse_server_value(target, "my-server", &generated).unwrap();
        assert_eq!(parsed.transport, transport);
        assert_eq!(parsed.env, input.env);
        assert_eq!(parsed.headers, input.headers);
        assert_eq!(parsed.args, input.args);
        assert_eq!(parsed.url, input.url);
        let mut unsupported = server.clone();
        unsupported.transport = "sse".into();
        assert!(definition(&unsupported, target).is_err());
        unsupported = server;
        unsupported.name = "invalid.name".into();
        assert!(definition(&unsupported, target).is_err());
    }
    assert!(parse_server_value(
        target,
        "remote",
        &json!({"serverName":"other", "transport":"streamable-http", "url":"https://example.com/mcp"})
    )
    .is_err());
    assert!(parse_server_value(
        target,
        "remote",
        &json!({"serverName":"remote", "transport":"sse", "url":"https://example.com/sse"})
    )
    .is_err());

    let f = Fixture::new();
    fs::create_dir_all(f.root.join(".dsh")).unwrap();
    let file = f.root.join(".dsh/mcp.cordis.yml");
    let original = r#"- insert:
    - id: docs
      name: '@deepseek-ai/dsh-mcp-client'
      config:
        serverName: docs
        transport: streamable-http
        url: https://example.com/mcp
"#;
    fs::write(&file, original).unwrap();
    let outcome = claim_local(
        &f.library,
        &f.root,
        "mcp",
        ".dsh/mcp.cordis.yml",
        Some("docs"),
    )
    .unwrap();
    assert_eq!(outcome.resource_id, "local:mcp:.dsh/mcp.cordis.yml#docs");
    let result = assign(
        &f.library,
        &f.root,
        "mcp",
        &outcome.resource_id,
        &["dsh".into(), "claude".into()],
    )
    .unwrap();
    assert!(result.failures.is_empty());
    let doc: Value =
        serde_json::from_str(&fs::read_to_string(f.root.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["docs"]["type"], "http");
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn dsh_mcp_top_level_entry_scan_update_and_remove() {
    let f = Fixture::new();
    f.mcp();
    fs::create_dir_all(f.root.join(".dsh")).unwrap();
    let file = f.root.join(".dsh/mcp.cordis.yml");
    let original = r#"- id: base-context
  name: '@deepseek-ai/dsh-mcp-client'
  inject: [credentials]
  config:
    serverName: context
    transport: stdio
    command: old-command
- insert:
    - id: existing
      name: '@deepseek-ai/dsh-mcp-client'
      config:
        serverName: existing
        transport: streamable-http
        url: https://example.com/mcp
"#;
    fs::write(&file, original).unwrap();
    let target = mcp_target("dsh").unwrap();
    let doc = McpDocument::read(&f.root, target).unwrap();
    assert_eq!(
        doc.entry(target, "context").unwrap().unwrap()["command"],
        "old-command"
    );
    assert_eq!(
        super::super::deployment_mcp::read_dsh_servers(&file).len(),
        2
    );

    let updated = json!({
        "serverName": "context",
        "transport": "stdio",
        "command": "node",
        "args": ["server.js"],
        "env": {"KEY": "secret"}
    });
    let bytes = doc.edit(target, "context", Some(&updated)).unwrap();
    fs::write(&file, bytes).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text.matches("serverName: context").count(), 1, "{text}");
    assert!(text.contains("id: base-context"));
    let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).unwrap();
    assert_eq!(yaml[0]["inject"][0], "credentials");
    assert!(!text.contains("repomeow-mcp-context"));
    let doc = McpDocument::read(&f.root, target).unwrap();
    assert_eq!(doc.entry(target, "context").unwrap().unwrap(), updated);

    let bytes = doc.edit(target, "context", None).unwrap();
    fs::write(&file, bytes).unwrap();
    let doc = McpDocument::read(&f.root, target).unwrap();
    assert!(doc.entry(target, "context").unwrap().is_none());
    assert!(doc.entry(target, "existing").unwrap().is_some());
}

#[test]
fn dsh_mcp_preserves_js_and_roundtrips_dynamic_env_and_headers() {
    let f = Fixture::new();
    f.mcp();
    fs::create_dir_all(f.root.join(".dsh")).unwrap();
    let file = f.root.join(".dsh/mcp.cordis.yml");
    let original = r#"- id: existing
  name: '@deepseek-ai/dsh-mcp-client'
  config:
    serverName: existing
    transport: streamable-http
    url: https://example.com/mcp
    headers:
      Authorization: !!js '`Bearer ${process.env.MCP_TOKEN}`'
- id: unrelated
  disabled: !!js process.env.DSH_DISABLED === '1'
  config:
    literal: "!!js stays text"
    block: |
      !!js also stays text
    jsBlock: !!js |
      !!js nested stays text
"#;
    fs::write(&file, original).unwrap();
    let target = mcp_target("dsh").unwrap();
    let dynamic = json!({
        "serverName": "dynamic",
        "transport": "stdio",
        "command": "node",
        "args": [],
        "env": {"TOKEN": "${TOKEN}", "MIXED": "Bearer ${TOKEN}"}
    });
    let doc = McpDocument::read(&f.root, target).unwrap();
    let bytes = doc.edit(target, "dynamic", Some(&dynamic)).unwrap();
    fs::write(&file, bytes).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("Authorization: !!js '`Bearer ${process.env.MCP_TOKEN}`'"),
        "{text}"
    );
    assert!(text.contains("disabled: !!js process.env.DSH_DISABLED === '1'"));
    assert!(text.contains("literal: '!!js stays text'"));
    assert!(text.contains("      !!js also stays text"));
    assert!(text.contains("jsBlock: !!js |"));
    assert!(text.contains("      !!js nested stays text"));
    assert!(text.contains("TOKEN: !!js process.env.TOKEN"));
    assert!(text.contains("MIXED: !!js '`Bearer ${process.env.TOKEN}`'"));
    assert!(!text.contains("!repomeow-js"));

    let doc = McpDocument::read(&f.root, target).unwrap();
    assert_eq!(doc.entry(target, "dynamic").unwrap().unwrap(), dynamic);
    let existing = doc.entry(target, "existing").unwrap().unwrap();
    assert_eq!(existing["headers"]["Authorization"], "Bearer ${MCP_TOKEN}");

    let remote = json!({
        "serverName": "remote",
        "transport": "streamable-http",
        "url": "https://example.com/mcp",
        "headers": {"Authorization": "Bearer ${MCP_TOKEN}"}
    });
    let bytes = doc.edit(target, "remote", Some(&remote)).unwrap();
    fs::write(&file, bytes).unwrap();
    let doc = McpDocument::read(&f.root, target).unwrap();
    assert_eq!(doc.entry(target, "remote").unwrap().unwrap(), remote);
}

#[test]
fn manifest_round_trip_preserves_shortlist_and_revision() {
    let f = Fixture::new();
    f.skill("s1", "review", "# Review");
    let before = snapshot(&f.library, &f.root, "skills").unwrap();
    let result = add(&f.library, &f.root, "skills", &["s1".to_string()]).unwrap();
    assert_eq!(result.applied, 1);
    assert!(result.failures.is_empty());

    let path = manifest_file(&f.library, &f.root);
    let state = read_manifest(&path, &f.root).unwrap();
    let revision = manifest_revision(&state).unwrap();
    assert_ne!(revision, before.revision);
    save_manifest(&path, &state).unwrap();
    let loaded = read_manifest(&path, &f.root).unwrap();
    assert_eq!(manifest_revision(&loaded).unwrap(), revision);
    assert_eq!(
        snapshot(&f.library, &f.root, "skills").unwrap().shortlist,
        vec!["s1"]
    );
}


#[test]
fn project_import_manifest_failure_rolls_back_library_manifest_and_git() {
    use crate::commands::git::git_command;

    fn git_text(dir: &Path, args: &[&str]) -> String {
        let out = git_command(&dir.to_string_lossy())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    let f = Fixture::new();
    for (dir, name) in [
        (".claude/skills/first-skill", "first-skill"),
        (".claude/skills/second-skill", "second-skill"),
    ] {
        fs::create_dir_all(f.root.join(dir)).unwrap();
        fs::write(
            f.root.join(dir).join("SKILL.md"),
            format!("---\nname: {name}\ndescription: demo\n---\nbody-{name}"),
        )
        .unwrap();
    }
    fs::write(
        f.root.join(".mcp.json"),
        json!({
            "mcpServers": {
                "first-mcp": {"type": "stdio", "command": "node", "args": ["first.js"]},
                "second-mcp": {"type": "stdio", "command": "node", "args": ["second.js"]}
            }
        })
        .to_string(),
    )
    .unwrap();

    // 先正常导入一项,让库 git 与项目清单都有已提交基线。
    let first_skill = import_skill(&f.library, &f.root, ".claude/skills/first-skill").unwrap();
    let first_mcp = import_mcp(&f.library, &f.root, ".mcp.json", "first-mcp").unwrap();

    let state_path = manifest_file(&f.library, &f.root);
    let skills_json_before = fs::read(f.library.root().join(FILE_SKILLS)).unwrap();
    let mcp_json_before = fs::read(f.library.root().join("mcp.json")).unwrap();
    let manifest_before = fs::read(&state_path).unwrap();
    let head_before = git_text(f.library.root(), &["rev-parse", "HEAD"]);
    let dirs_before = {
        let mut names: Vec<_> = fs::read_dir(f.library.root().join(DIR_SKILLS))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    };

    // 模拟落盘器先写坏文件再报错:库与清单都必须恢复到操作前逐字节一致。
    let corrupt_then_fail = |path: &Path, _: &super::Manifest| {
        atomic_write(path, b"{broken-partial-manifest").unwrap();
        Err(problem("simulated manifest save failure"))
    };
    assert!(
        import_skill_with_writer(
            &f.library,
            &f.root,
            ".claude/skills/second-skill",
            corrupt_then_fail,
        )
        .is_err()
    );
    assert_eq!(
        fs::read(&state_path).unwrap(),
        manifest_before,
        "skill import manifest must be restored byte-for-byte"
    );
    assert_eq!(fs::read(f.library.root().join(FILE_SKILLS)).unwrap(), skills_json_before);
    assert_eq!(
        git_text(f.library.root(), &["rev-parse", "HEAD"]),
        head_before
    );
    assert!(git_text(f.library.root(), &["status", "--porcelain"]).is_empty());

    assert!(
        import_mcp_with_writer(&f.library, &f.root, ".mcp.json", "second-mcp", corrupt_then_fail)
            .is_err()
    );
    assert_eq!(fs::read(&state_path).unwrap(), manifest_before);
    assert_eq!(fs::read(f.library.root().join("mcp.json")).unwrap(), mcp_json_before);
    assert_eq!(
        git_text(f.library.root(), &["rev-parse", "HEAD"]),
        head_before
    );
    assert!(git_text(f.library.root(), &["status", "--porcelain"]).is_empty());

    let dirs_after = {
        let mut names: Vec<_> = fs::read_dir(f.library.root().join(DIR_SKILLS))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    assert_eq!(dirs_after, dirs_before, "no leftover skill directory allowed");
    let mcp_list: Vec<McpServer> = f.library.read_mcp_json().unwrap();
    assert_eq!(mcp_list.len(), 1);
    assert_eq!(mcp_list[0].id, first_mcp.resource_id);
    let skills: SkillLibrary = f.library.read_plain_json(FILE_SKILLS).unwrap();
    assert_eq!(skills.skills.len(), 1);
    assert_eq!(skills.skills[0].id, first_skill.resource_id);

    // 正常导入路径不受影响,仍一次成功并落快照。
    let second_skill =
        import_skill(&f.library, &f.root, ".claude/skills/second-skill").unwrap();
    assert!(!second_skill.existed);
    let second_mcp = import_mcp(&f.library, &f.root, ".mcp.json", "second-mcp").unwrap();
    assert!(!second_mcp.existed);
    assert_ne!(git_text(f.library.root(), &["rev-parse", "HEAD"]), head_before);
    assert!(git_text(f.library.root(), &["status", "--porcelain"]).is_empty());
}

// ── 本地来源直接管理(不导入资源库)回归测试 ─────────────────────────────

fn library_disk_snapshot(library: &Library) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_name() == ".git" {
                continue;
            }
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path.strip_prefix(base).unwrap().to_string_lossy().to_string();
                out.insert(rel, fs::read(path).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    if library.root().is_dir() {
        walk(library.root(), library.root(), &mut out);
    }
    out
}

fn commit_library(repo: &git2::Repository) -> git2::Oid {
    let mut index = repo.index().unwrap();
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree_id = index.write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::now("test", "test@example.com").unwrap();
    let parents: Vec<git2::Commit> = repo
        .head()
        .ok()
        .and_then(|h| h.peel_to_commit().ok())
        .into_iter()
        .collect();
    let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, "baseline", &tree, &parent_refs)
        .unwrap()
}

fn assert_library_untouched(
    library: &Library,
    repo: &git2::Repository,
    head: git2::Oid,
    files: &std::collections::BTreeMap<String, Vec<u8>>,
) {
    assert_eq!(repo.head().unwrap().target().unwrap(), head, "HEAD 不应移动");
    assert!(repo.statuses(None).unwrap().is_empty(), "资源库 git 工作区/索引不应变脏");
    assert_eq!(&library_disk_snapshot(library), files, "资源库文件内容/目录不应变化");
}

fn initial_revision(library: &Library, root: &Path) -> String {
    let manifest = read_manifest(&manifest_file(library, root), root).unwrap();
    manifest_revision(&manifest).unwrap()
}

#[test]
fn direct_local_skill_assign_preserves_source_and_library_repo() {
    let f = Fixture::new();
    f.skill("lib-skill", "lib-review", "library body");
    let repo = git2::Repository::init(f.library.root()).unwrap();
    let head = commit_library(&repo);
    let lib_files = library_disk_snapshot(&f.library);

    let src = f.root.join(".zcode/skills/direct-skill");
    fs::create_dir_all(src.join("scripts")).unwrap();
    fs::create_dir_all(src.join("references")).unwrap();
    let body = "---\nname: direct-skill\ndescription: 直接部署\n---\nhello v1\n";
    fs::write(src.join("SKILL.md"), body).unwrap();
    fs::write(src.join("scripts/run.sh"), b"#!/bin/sh\necho ok\n").unwrap();
    fs::write(src.join("references/note.md"), b"reference\n").unwrap();

    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/direct-skill",
        None,
        &["zcode".into(), "claude".into(), "codex".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty(), "unexpected failures: {:?}", r.failures.len());
    assert_eq!(r.applied, 3);

    for target in [".claude/skills/direct-skill", ".agents/skills/direct-skill"] {
        assert_eq!(
            fs::read_to_string(f.root.join(target).join("SKILL.md")).unwrap(),
            body
        );
        assert_eq!(
            fs::read(f.root.join(target).join("scripts/run.sh")).unwrap(),
            b"#!/bin/sh\necho ok\n"
        );
        assert_eq!(
            fs::read(f.root.join(target).join("references/note.md")).unwrap(),
            b"reference\n"
        );
    }
    // 原来源目录文件不变
    assert_eq!(fs::read_to_string(src.join("SKILL.md")).unwrap(), body);
    assert!(src.join("scripts/run.sh").is_file());
    assert_library_untouched(&f.library, &repo, head, &lib_files);

    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    let local = snap
        .resources
        .iter()
        .find(|r| r.local_source.is_some())
        .expect("local resource present");
    assert_eq!(local.local_source.as_ref().unwrap().source_path, ".zcode/skills/direct-skill");
    assert_eq!(
        snap.deployments
            .iter()
            .filter(|d| d.entry.resource_id == local.id && d.status == "configured")
            .count(),
        3
    );
}

#[test]
fn direct_local_assign_does_not_initialize_missing_library_files() {
    let f = Fixture::new();
    let bare_library = Library::new(f.base.join("data/bare-resource-library"));
    assert!(!bare_library.root().exists());
    let src = f.root.join(".claude/skills/local-only");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("SKILL.md"),
        "---\nname: local-only\ndescription: x\n---\nbody\n",
    )
    .unwrap();
    let r = assign_local(
        &bare_library,
        &f.root,
        "skills",
        ".claude/skills/local-only",
        None,
        &["codex".to_string()],
        &initial_revision(&bare_library, &f.root),
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 1);
    assert!(!bare_library.root().exists(), "直接本地管理不得创建资源库目录/索引文件");
    assert!(f.root.join(".agents/skills/local-only/SKILL.md").is_file());
    assert!(src.join("SKILL.md").is_file());
}

#[test]
fn direct_local_mcp_cross_format_jsonc_and_source_preserved() {
    let f = Fixture::new();
    f.mcp();
    let repo = git2::Repository::init(f.library.root()).unwrap();
    let head = commit_library(&repo);
    let lib_files = library_disk_snapshot(&f.library);

    fs::create_dir_all(f.root.join(".zcode")).unwrap();
    let source_text = json!({
        "mcp": { "servers": {
            "ctx": { "command": "node", "args": ["srv.js"], "env": { "A": "b" } },
            "keep": { "url": "https://keep.example/mcp" }
        } },
        "otherSetting": true
    })
    .to_string();
    fs::write(f.root.join(".zcode/config.json"), &source_text).unwrap();
    fs::write(
        f.root.join("opencode.jsonc"),
        "// jsonc 注释读取容忍\n{\n  \"$schema\": \"https://opencode.ai/config.json\",\n  \"mcp\": { \"servers\": { \"existing\": { \"type\": \"local\", \"command\": [\"echo\"] } } }\n}\n",
    )
    .unwrap();
    fs::create_dir_all(f.root.join(".codex")).unwrap();
    fs::write(
        f.root.join(".codex/config.toml"),
        "# user toml comment\nmodel = \"gpt-5\"\n",
    )
    .unwrap();

    let r = assign_local(
        &f.library,
        &f.root,
        "mcp",
        ".zcode/config.json",
        Some("ctx"),
        &["zcode".into(), "opencode".into(), "codex".into()],
        &initial_revision(&f.library, &f.root),
    )
    .unwrap();
    assert!(r.failures.is_empty());
    assert_eq!(r.applied, 3);

    assert_eq!(fs::read_to_string(f.root.join(".zcode/config.json")).unwrap(), source_text);
    let jsonc = fs::read_to_string(f.root.join("opencode.jsonc")).unwrap();
    assert!(jsonc.contains("existing"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&jsonc).unwrap()["$schema"],
        json!("https://opencode.ai/config.json")
    );
    let opencode_target = MCP_TARGETS.iter().find(|t| t.path == "opencode.jsonc").unwrap();
    let entry = McpDocument::read(&f.root, opencode_target)
        .unwrap()
        .entry(opencode_target, "ctx")
        .unwrap()
        .expect("ctx deployed to opencode");
    assert_eq!(entry["command"], json!(["node", "srv.js"]));

    let codex_target = MCP_TARGETS.iter().find(|t| t.path == ".codex/config.toml").unwrap();
    let codex_entry = McpDocument::read(&f.root, codex_target)
        .unwrap()
        .entry(codex_target, "ctx")
        .unwrap()
        .expect("ctx deployed to codex toml");
    assert_eq!(codex_entry["command"], json!("node"));
    let codex_raw = fs::read_to_string(f.root.join(".codex/config.toml")).unwrap();
    assert!(codex_raw.contains("# user toml comment") && codex_raw.contains("gpt-5"));
    assert_library_untouched(&f.library, &repo, head, &lib_files);
}

#[test]
fn direct_local_unassign_persists_project_copy_and_restores_origin() {
    let f = Fixture::new();
    let src = f.root.join(".zcode/skills/keepme");
    fs::create_dir_all(&src).unwrap();
    let body = "---\nname: keepme\ndescription: d\n---\noriginal\n";
    fs::write(src.join("SKILL.md"), body).unwrap();
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/keepme",
        None,
        &["zcode".into(), "claude".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 2);

    // 解除来源 Agent 后项目专属副本接替原目录，另一个 Agent 部署保留
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/keepme",
        None,
        &["claude".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 1);
    assert!(!src.exists());

    // 模拟重启/重新 list:重新读盘 manifest 后状态一致,local 记录仍在且只有一个托管部署
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(snap.deployments[0].entry.agent_id, "claude");
    assert_eq!(snap.deployments[0].status, "configured");
    assert_eq!(snap.resources.iter().filter(|r| r.local_source.is_some()).count(), 1);

    // 再次读取(跨实例 manifest)不重复部署
    let state = read_manifest(&manifest_file(&f.library, &f.root), &f.root).unwrap();
    assert_eq!(state.entries.len(), 1);
    assert_eq!(state.locals.len(), 1);

    // 全部解除后保留可重新部署的本地来源
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/keepme",
        None,
        &[],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 1);
    assert!(!f.root.join(".claude/skills/keepme").exists());
    assert!(!src.exists());
    let state = read_manifest(&manifest_file(&f.library, &f.root), &f.root).unwrap();
    assert!(state.entries.is_empty() && state.locals.len() == 1);
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert!(snap.deployments.is_empty());
    assert_eq!(snap.shortlist, [state.locals[0].id.clone()]);
    let stored = sources::stored_path(&f.library, &f.root, &state.locals[0]).unwrap();
    assert_eq!(fs::read_to_string(stored.join("SKILL.md")).unwrap(), body);
    let r = assign_local(&f.library, &f.root, "skills", ".zcode/skills/keepme", None, &["zcode".into()], &snap.revision).unwrap();
    assert!(r.failures.is_empty());
    assert_eq!(fs::read_to_string(src.join("SKILL.md")).unwrap(), body);
    remove_resource(&f.library, &f.root, "skills", &state.locals[0].id).unwrap();
    assert!(!stored.exists());

    // MCP 直接只分配到非来源 Agent(来源 Agent 不进入托管记录),再全部解除
    fs::create_dir_all(f.root.join(".zcode")).unwrap();
    let mcp_src = json!({"mcp": {"servers": {"ctx": {"command": "node"}, "keep": {"command": "sh"}}}});
    fs::write(f.root.join(".zcode/config.json"), mcp_src.to_string()).unwrap();
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "mcp",
        ".zcode/config.json",
        Some("ctx"),
        &["codex".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 1);
    let codex_toml = fs::read_to_string(f.root.join(".codex/config.toml")).unwrap();
    assert!(codex_toml.contains("mcp_servers"));
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "mcp",
        ".zcode/config.json",
        Some("ctx"),
        &[],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 1);
    let codex_toml_after = fs::read_to_string(f.root.join(".codex/config.toml")).unwrap();
    assert!(!codex_toml_after.contains("mcp_servers.ctx"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &fs::read_to_string(f.root.join(".zcode/config.json")).unwrap()
        )
        .unwrap(),
        mcp_src
    );

    // MCP 来源 Agent 先纳入托管再停用:只移除选中服务，保留无关项,
    // 其他 Agent 的部署保留,重新 list 状态一致。
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "mcp",
        ".zcode/config.json",
        Some("ctx"),
        &["zcode".into(), "claude".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty());
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "mcp",
        ".zcode/config.json",
        Some("ctx"),
        &["claude".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty() && r.applied == 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &fs::read_to_string(f.root.join(".zcode/config.json")).unwrap()
        )
        .unwrap(),
        json!({"mcp": {"servers": {"keep": {"command": "sh"}}}})
    );
    let snap = snapshot(&f.library, &f.root, "mcp").unwrap();
    let mcp_local_entries: Vec<_> = snap
        .deployments
        .iter()
        .filter(|d| d.entry.resource_id.starts_with(LOCAL_PREFIX))
        .collect();
    assert_eq!(mcp_local_entries.len(), 1);
    assert_eq!(mcp_local_entries[0].entry.agent_id, "claude");
    assert_eq!(mcp_local_entries[0].status, "configured");
}

#[test]
fn direct_local_conflict_modified_revision_and_path_safety() {
    let f = Fixture::new();
    let src = f.root.join(".claude/skills/foo");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("SKILL.md"), "---\nname: foo\n---\nsource body\n").unwrap();

    // 过期 revision 拒绝且不产生任何文件
    let err = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".claude/skills/foo",
        None,
        &["codex".to_string()],
        "stale-revision",
    )
    .unwrap_err();
    assert!(err.message().contains("configuration changed"));
    assert!(!f.root.join(".agents/skills/foo").exists());

    // 目标已有未托管同名目录:不覆盖,报冲突,且不残留 local 认领记录
    let target = f.root.join(".agents/skills/foo");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("SKILL.md"), "user unmanaged").unwrap();
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".claude/skills/foo",
        None,
        &["codex".to_string()],
        &rev,
    )
    .unwrap();
    assert_eq!(r.failures.len(), 1);
    assert_eq!(r.failures[0].code, "project_ai_conflict");
    assert_eq!(
        fs::read_to_string(target.join("SKILL.md")).unwrap(),
        "user unmanaged"
    );
    let state = read_manifest(&manifest_file(&f.library, &f.root), &f.root).unwrap();
    assert!(state.locals.is_empty() && state.entries.is_empty());

    // 已部署副本被本地手改后,普通解除拒绝删除手改文件;detach 保留手改文件
    let codex_dir = f.root.join(".zcode/skills/foo");
    assert!(!codex_dir.exists());
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".claude/skills/foo",
        None,
        &["zcode".to_string()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty());
    let zcode_file = f.root.join(".zcode/skills/foo/SKILL.md");
    fs::write(&zcode_file, "manual edit").unwrap();
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".claude/skills/foo",
        None,
        &[],
        &rev,
    )
    .unwrap();
    assert_eq!(r.failures.len(), 1);
    assert_eq!(fs::read_to_string(&zcode_file).unwrap(), "manual edit");
    let local_id = format!("{LOCAL_PREFIX}skills:.claude/skills/foo");
    repair(
        &f.library,
        &f.root,
        "skills",
        &local_id,
        "zcode",
        "detach",
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&zcode_file).unwrap(), "manual edit");
    assert_eq!(fs::read_to_string(src.join("SKILL.md")).unwrap(), "---\nname: foo\n---\nsource body\n");

    // 越界/非法目录名拒绝
    for bad in ["../outside/foo", ".claude/skills/../foo", ".claude/skills/.hidden", "skills/foo"] {
        assert!(assign_local(
            &f.library,
            &f.root,
            "skills",
            bad,
            None,
            &["codex".to_string()],
            &initial_revision(&f.library, &f.root),
        )
        .is_err(), "should reject {bad}");
    }
    assert!(assign_local(
        &f.library,
        &f.root,
        "mcp",
        ".claude/settings.json",
        Some("x"),
        &["codex".to_string()],
        &initial_revision(&f.library, &f.root),
    )
    .is_err());

    // 链接边界:源目录内符号链接被拒绝,链接源目录被拒绝
    #[cfg(unix)]
    {
        let link_src = f.root.join(".zcode/skills/link-skill");
        fs::create_dir_all(&link_src).unwrap();
        fs::write(link_src.join("SKILL.md"), "---\nname: link-skill\n---\nx\n").unwrap();
        std::os::unix::fs::symlink(src.join("SKILL.md"), link_src.join("link.md")).unwrap();
        assert!(assign_local(
            &f.library,
            &f.root,
            "skills",
            ".zcode/skills/link-skill",
            None,
            &["codex".to_string()],
            &initial_revision(&f.library, &f.root),
        )
        .is_err());
        fs::create_dir_all(f.root.join(".cursor")).unwrap();
        std::os::unix::fs::symlink(f.root.join(".claude/skills"), f.root.join(".cursor/skills")).unwrap();
        assert!(assign_local(
            &f.library,
            &f.root,
            "skills",
            ".cursor/skills/foo",
            None,
            &["codex".to_string()],
            &initial_revision(&f.library, &f.root),
        )
        .is_err());
    }
}

#[test]
fn direct_local_conflicting_copy_protected_and_origin_detach_same_batch() {
    let f = Fixture::new();
    let c = f.root.join(".claude/skills/twin");
    let z = f.root.join(".zcode/skills/twin");
    fs::create_dir_all(&c).unwrap();
    fs::create_dir_all(&z).unwrap();
    fs::write(c.join("SKILL.md"), "---\nname: twin\n---\nclaude user copy\n").unwrap();
    fs::write(z.join("SKILL.md"), "---\nname: twin\n---\nzcode main\n").unwrap();
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/twin",
        None,
        &["zcode".into()],
        &rev,
    )
    .unwrap();
    assert!(r.failures.is_empty());

    // 同一批解除 origin(zcode)并部署到 codex + 冲突的 claude:
    // zcode 先解除记录也不会让批次内后续 codex 丢失本地来源;claude 手改/未托管目录不被覆盖。
    let rev = initial_revision(&f.library, &f.root);
    let r = assign_local(
        &f.library,
        &f.root,
        "skills",
        ".zcode/skills/twin",
        None,
        &["codex".into(), "claude".into()],
        &rev,
    )
    .unwrap();
    assert_eq!(r.applied, 2);
    assert_eq!(r.failures.len(), 1);
    assert_eq!(r.failures[0].agent_id, "claude");
    assert_eq!(
        fs::read_to_string(c.join("SKILL.md")).unwrap(),
        "---\nname: twin\n---\nclaude user copy\n"
    );
    assert_eq!(
        fs::read_to_string(f.root.join(".agents/skills/twin/SKILL.md")).unwrap(),
        "---\nname: twin\n---\nzcode main\n"
    );
    assert!(!z.exists());
    // 来源已移入项目专属存储，其他 Agent 仍能解析到原内容。
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.deployments.len(), 1);
    assert_eq!(snap.deployments[0].entry.agent_id, "codex");
    assert_eq!(snap.deployments[0].status, "configured");
}

#[test]
fn direct_local_last_agent_restores_full_tree_and_single_mcp_without_library() {
    let f = Fixture::new();
    let original = library_disk_snapshot(&f.library);
    let src = ".agents/skills/solo";
    let dir = f.root.join(src);
    fs::create_dir_all(dir.join("assets")).unwrap();
    fs::write(dir.join("SKILL.md"), "---\nname: solo\n---\nbody").unwrap();
    fs::write(dir.join("assets/binary"), [0, 255, 1]).unwrap();
    let service = json!({"command":"node","env":{"TOKEN":"private-value"},"custom":true});
    let file = f.root.join(".mcp.json");
    fs::write(
        &file,
        json!({"mcpServers":{"solo":service,"keep":{"command":"sh"}}}).to_string(),
    )
    .unwrap();
    for (kind, path, name, agent) in [
        ("skills", src, None, "codex"),
        ("mcp", ".mcp.json", Some("solo"), "claude"),
    ] {
        let toggle = |ids: &[String]| {
            let result = assign_local(
                &f.library,
                &f.root,
                kind,
                path,
                name,
                ids,
                &initial_revision(&f.library, &f.root),
            )
            .unwrap();
            assert!(result.failures.is_empty());
        };
        toggle(&[]);
        let snap = snapshot(&f.library, &f.root, kind).unwrap();
        assert_eq!(snap.shortlist.len(), 1);
        assert!(snap.deployments.is_empty());
        assert!(snap.resources[0].local_source.as_ref().unwrap().stored);
        assert!(!fs::read_to_string(manifest_file(&f.library, &f.root))
            .unwrap()
            .contains("private-value"));
        if kind == "skills" {
            assert!(!dir.exists());
        } else {
            assert_eq!(
                serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap(),
                json!({"mcpServers":{"keep":{"command":"sh"}}})
            );
        }
        toggle(&["cursor".into()]);
        toggle(&[]);
        toggle(&[agent.into()]);
    }
    assert_eq!(fs::read(dir.join("assets/binary")).unwrap(), [0, 255, 1]);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap()["mcpServers"]["solo"],
        service
    );
    assert_eq!(library_disk_snapshot(&f.library), original);
}

#[test]
fn direct_local_two_identical_copies_survive_zero_deployments() {
    let f = Fixture::new();
    let src = ".agents/skills/solo";
    let second = ".zcode/skills/solo";
    for path in [src, second] {
        fs::create_dir_all(f.root.join(path)).unwrap();
        fs::write(
            f.root.join(path).join("SKILL.md"),
            "---\nname: solo\n---\nbody",
        )
        .unwrap();
    }
    let toggle = |ids: &[String]| {
        let result = assign_local(
            &f.library,
            &f.root,
            "skills",
            src,
            None,
            ids,
            &initial_revision(&f.library, &f.root),
        )
        .unwrap();
        assert!(result.failures.is_empty());
    };
    toggle(&["zcode".into()]);
    assert!(!f.root.join(src).exists());
    assert!(f.root.join(second).exists());
    toggle(&[]);
    assert!(!f.root.join(second).exists());
    let snap = snapshot(&f.library, &f.root, "skills").unwrap();
    assert_eq!(snap.resources.len(), 1);
    assert_eq!(snap.shortlist.len(), 1);
    toggle(&["zcode".into(), "codex".into()]);
    assert!(f.root.join(src).exists() && f.root.join(second).exists());
    let stored = snap.resources[0]
        .local_source
        .as_ref()
        .unwrap()
        .stored_skill_dir
        .as_ref()
        .unwrap();
    fs::write(Path::new(stored).join("SKILL.md"), "corrupted").unwrap();
    assert!(assign_local(
        &f.library,
        &f.root,
        "skills",
        src,
        None,
        &[],
        &initial_revision(&f.library, &f.root)
    )
    .is_err());
    assert!(f.root.join(src).exists() && f.root.join(second).exists());
}

#[test]
fn deleted_library_source_becomes_project_only_on_last_uncheck() {
    let f = Fixture::new();
    f.skill("s1", "review", "v1");
    f.mcp();
    for (kind, id, index) in [("skills", "s1", FILE_SKILLS), ("mcp", "m1", FILE_MCP)] {
        assign(&f.library, &f.root, kind, id, &["claude".into()]).unwrap();
        fs::remove_file(f.library.root().join(index)).unwrap();
        let r = assign(&f.library, &f.root, kind, id, &[]).unwrap();
        assert_eq!(r.applied, 1);
        let snap = snapshot(&f.library, &f.root, kind).unwrap();
        assert!(snap.deployments.is_empty());
        assert_eq!(snap.shortlist, [snap.resources[0].id.clone()]);
        let local = snap.resources[0].local_source.as_ref().unwrap();
        assert!(local.stored);
        let r = assign_local(
            &f.library,
            &f.root,
            kind,
            &local.source_path,
            Some(&local.name),
            &["codex".into()],
            &snap.revision,
        )
        .unwrap();
        assert_eq!(r.applied, 1);
        assert!(!f.library.root().join(index).exists());
    }
}
