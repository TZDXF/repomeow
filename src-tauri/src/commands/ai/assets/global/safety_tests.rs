use super::tests::test_dir;
use super::*;

struct Fixture {
    lib: Library,
    home: PathBuf,
    path: PathBuf,
    state: GlobalState,
}

impl Fixture {
    fn new() -> Self {
        let dir = test_dir();
        let lib = Library::new(dir.join("library"));
        lib.ensure().unwrap();
        let home = dir.join("home");
        fs::create_dir(&home).unwrap();
        let path = state_path(&lib);
        let state = read_state(&path, &home).unwrap();
        Self {
            lib,
            home,
            path,
            state,
        }
    }

    fn skill(&self, agent: &str, name: &str, body: &str) -> PathBuf {
        let dir = self.home.join(target(agent).unwrap().skill_path).join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\n---\n{body}"),
        )
        .unwrap();
        dir
    }

    fn import(&mut self, kind: &str, agent: &str) -> RlResult<String> {
        let snap = snapshot(&self.lib, &self.home, kind)?;
        self.state = read_state(&self.path, &self.home)?;
        let local = snap
            .deployments
            .iter()
            .find(|d| d.agent_id == agent && d.local)
            .unwrap();
        import_local(
            &self.lib,
            &self.home,
            &self.path,
            &mut self.state,
            kind,
            agent,
            &local.resource_id,
        )
        .map(|result| result.resource_id)
    }

    fn apply(&mut self, kind: &str, agent: &str, id: &str, selected: bool) -> RlResult<bool> {
        apply_one(
            &self.lib,
            &self.home,
            &self.path,
            &mut self.state,
            kind,
            agent,
            id,
            selected,
            true,
        )
    }

    fn index(&self) -> Vec<u8> {
        fs::read(self.lib.root().join(FILE_SKILLS)).unwrap()
    }
}

#[test]
fn legacy_assignment_cannot_rewrite_a_peer_or_partially_remove_the_target() {
    let mut f = Fixture::new();
    let claude = f.home.join(".claude.json");
    let cursor = f.home.join(".cursor/mcp.json");
    fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    let a = r#"{"mcpServers":{"docs":{"command":"a","env":{"KEY":"one"}}}}"#;
    let b = r#"{ "mcpServers":{"docs":{"command":"b","env":{"KEY":"two"}}}}"#;
    fs::write(&claude, a).unwrap();
    fs::write(&cursor, b).unwrap();
    let id = f.import("mcp", "claude").unwrap();
    assert_eq!(f.import("mcp", "cursor").unwrap(), id);
    let before = fs::read(&f.path).unwrap();
    let result = assign_global(
        &f.lib,
        &f.home,
        &f.path,
        &mut f.state,
        GlobalAssignOptions {
            kind: "mcp",
            resource_id: &id,
            agent_ids: &["cursor".into()],
            force_agent_id: Some("cursor"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(fs::read(&cursor).unwrap(), b.as_bytes());
    assert_eq!(fs::read(&claude).unwrap(), a.as_bytes());
    assert_eq!(fs::read(&f.path).unwrap(), before);
    assert_eq!(result.applied, 0);
    assert!(result
        .failures
        .iter()
        .any(|e| e.agent_id == "cursor" && e.code == "resource_library_global_overwrite_required"));
    let make_request = |ids| GlobalAssignOptions {
        kind: "mcp",
        resource_id: &id,
        target_agent_id: Some("claude"),
        overwrite_agent_ids: ids,
        ..Default::default()
    };
    let prompt = assign_global(&f.lib, &f.home, &f.path, &mut f.state, make_request(None)).unwrap();
    let serialized = serde_json::to_value(prompt).unwrap();
    assert_eq!(serialized["applied"], 0);
    assert_eq!(serialized["failures"][0]["agentId"], "cursor");
    assert_eq!(serialized["failures"][0]["resourceId"], id);
    assert_eq!(serialized["failures"][0]["name"], "docs");
    assert_eq!(serialized["failures"][0]["path"], ".cursor/mcp.json");
    assert_eq!(fs::read(&f.path).unwrap(), before);
    let result = assign_global(
        &f.lib,
        &f.home,
        &f.path,
        &mut f.state,
        make_request(Some(&[])),
    )
    .unwrap();
    assert_eq!(result.applied, 1);
    assert!(result.failures.is_empty());
    assert_eq!(fs::read(&cursor).unwrap(), b.as_bytes());
    assert_eq!(f.state.deployments.len(), 1);
    assert_eq!(f.state.deployments[0].agent_id, "cursor");
    let result = assign_global(
        &f.lib,
        &f.home,
        &f.path,
        &mut f.state,
        GlobalAssignOptions {
            kind: "mcp",
            resource_id: &id,
            agent_ids: &["claude".into()],
            target_agent_id: Some("claude"),
            overwrite_agent_ids: Some(&["cursor".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.failures.is_empty());
    assert_eq!(result.applied, 2);
    let updated: Value = serde_json::from_slice(&fs::read(cursor).unwrap()).unwrap();
    assert_eq!(updated["mcpServers"]["docs"]["command"], "a");
    assert_eq!(updated["mcpServers"]["docs"]["env"]["KEY"], "one");
}

#[test]
fn adopted_skill_keeps_original_case_on_repair() {
    let mut f = Fixture::new();
    let dir = f.skill("codex", "MyTool", "before");
    let id = f.import("skills", "codex").unwrap();
    assert_eq!(
        status(&f.lib, &f.home, &f.state.deployments[0]),
        "configured"
    );
    fs::write(f.lib.root().join("skills/mytool/SKILL.md"), "updated").unwrap();
    f.apply("skills", "codex", &id, true).unwrap();
    assert_eq!(fs::read(dir.join("SKILL.md")).unwrap(), b"updated");
    assert_eq!(f.state.deployments[0].path, ".codex/skills/MyTool");
}

#[test]
fn force_cannot_replace_unmanaged_directory_on_add_or_migration() {
    let mut f = Fixture::new();
    f.skill("claude", "foo", "source");
    let id = f.import("skills", "claude").unwrap();
    let occupied = f.home.join(".codex/skills/foo");
    fs::create_dir_all(&occupied).unwrap();
    fs::write(occupied.join("private"), "keep").unwrap();
    assert!(f.apply("skills", "codex", &id, true).is_err());
    assert_eq!(fs::read(occupied.join("private")).unwrap(), b"keep");
    fs::rename(&occupied, occupied.with_file_name("bar")).unwrap();
    f.apply("skills", "codex", &id, true).unwrap();
    let mut data: SkillLibrary = f.lib.read_plain_json(FILE_SKILLS).unwrap();
    data.skills[0].directory = "bar".into();
    data.skills[0].name = "bar".into();
    fs::rename(
        f.lib.root().join("skills/foo"),
        f.lib.root().join("skills/bar"),
    )
    .unwrap();
    f.lib.write_plain_json(FILE_SKILLS, &data).unwrap();
    assert!(f.apply("skills", "codex", &id, true).is_err());
    assert!(occupied.join("SKILL.md").exists());
    assert_eq!(
        fs::read(occupied.with_file_name("bar").join("private")).unwrap(),
        b"keep"
    );
}

#[cfg(unix)]
#[test]
fn linked_library_destination_fails_before_any_write() {
    let mut f = Fixture::new();
    let src = f.skill("codex", "foo", "source");
    fs::write(src.join("extra"), "new").unwrap();
    let external = f.home.join("external");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("SKILL.md"), "sentinel").unwrap();
    std::os::unix::fs::symlink(&external, f.lib.root().join("skills/foo")).unwrap();
    let before = f.index();
    assert!(f.import("skills", "codex").is_err());
    assert_eq!(fs::read(external.join("SKILL.md")).unwrap(), b"sentinel");
    assert!(!external.join("extra").exists());
    assert_eq!(before, f.index());
    assert!(!f.lib.root().join(".git").exists());
}

#[test]
fn unindexed_library_directory_is_not_reused() {
    let mut f = Fixture::new();
    f.skill("codex", "foo", "source");
    let dest = f.lib.root().join("skills/foo");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("private"), "keep").unwrap();
    let before = f.index();
    assert!(f.import("skills", "codex").is_err());
    assert_eq!(fs::read(dest.join("private")).unwrap(), b"keep");
    assert!(!dest.join("SKILL.md").exists());
    assert_eq!(before, f.index());
}

#[cfg(unix)]
#[test]
fn invalid_attachment_never_commits_a_partial_skill_and_retry_copies_all_files() {
    let mut f = Fixture::new();
    let src = f.skill("codex", "foo", "source");
    fs::write(src.join("a"), "first").unwrap();
    fs::write(src.join("z:invalid"), "last").unwrap();
    let before = f.index();
    assert!(f.import("skills", "codex").is_err());
    assert_eq!(before, f.index());
    assert!(!f.lib.root().join(".git").exists());
    assert_eq!(
        fs::read_dir(f.lib.root().join("skills")).unwrap().count(),
        0
    );
    assert!(f.import("skills", "codex").is_err());
    fs::rename(src.join("z:invalid"), src.join("z")).unwrap();
    f.import("skills", "codex").unwrap();
    let dest = f.lib.root().join("skills/foo");
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"first");
    assert_eq!(fs::read(dest.join("z")).unwrap(), b"last");
}

#[cfg(unix)]
#[test]
fn linked_parent_and_leaf_are_both_preserved_on_detach() {
    use std::os::unix::fs::symlink;
    let mut f = Fixture::new();
    let shared = f.home.join("shared");
    let external = f.home.join("external");
    fs::create_dir(&shared).unwrap();
    fs::create_dir(&external).unwrap();
    fs::create_dir(f.home.join(".codex")).unwrap();
    fs::write(external.join("SKILL.md"), "---\nname: foo\n---\nexternal").unwrap();
    symlink(&external, shared.join("foo")).unwrap();
    symlink(&shared, f.home.join(".codex/skills")).unwrap();
    let id = f.import("skills", "codex").unwrap();
    f.apply("skills", "codex", &id, false).unwrap();
    assert_eq!(fs::read_link(shared.join("foo")).unwrap(), external);
    assert_eq!(
        fs::read(external.join("SKILL.md")).unwrap(),
        b"---\nname: foo\n---\nexternal"
    );
    assert!(read_state(&f.path, &f.home).unwrap().deployments.is_empty());
}

#[cfg(unix)]
#[test]
fn linked_mcp_is_read_only_and_can_be_detached() {
    let mut f = Fixture::new();
    let external = f.home.join("external.json");
    let raw = r#"{"mcpServers":{"docs":{"command":"a"}}}"#;
    fs::write(&external, raw).unwrap();
    let config = f.home.join(".claude.json");
    std::os::unix::fs::symlink(&external, &config).unwrap();
    let id = f.import("mcp", "claude").unwrap();
    f.apply("mcp", "claude", &id, false).unwrap();
    assert_eq!(fs::read_link(config).unwrap(), external);
    assert_eq!(fs::read(external).unwrap(), raw.as_bytes());
    assert!(read_state(&f.path, &f.home).unwrap().deployments.is_empty());
}

#[cfg(unix)]
#[test]
fn library_root_base_index_and_body_links_are_rejected() {
    use std::os::unix::fs::symlink;
    for rel in ["", "skills", "skills.json", "skills/foo/SKILL.md"] {
        let f = Fixture::new();
        let link = if rel.is_empty() {
            f.lib.root().to_owned()
        } else {
            f.lib.root().join(rel)
        };
        let external = f.home.join("external");
        if rel.ends_with("SKILL.md") {
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            fs::write(&external, "sentinel").unwrap();
        } else {
            fs::rename(&link, &external).unwrap();
        }
        symlink(&external, &link).unwrap();
        if rel.ends_with("SKILL.md") {
            assert!(f.lib.write_body("foo", "changed").is_err());
            assert_eq!(fs::read(&external).unwrap(), b"sentinel");
        } else {
            assert!(f.lib.ensure().is_err(), "{rel}");
        }
        assert_eq!(fs::read_link(link).unwrap(), external);
    }
}

#[cfg(unix)]
#[test]
fn linked_parent_alone_marks_skill_read_only() {
    use std::os::unix::fs::symlink;
    let mut f = Fixture::new();
    let shared = f.home.join("shared");
    fs::create_dir_all(shared.join("foo")).unwrap();
    fs::create_dir(f.home.join(".codex")).unwrap();
    fs::write(shared.join("foo/SKILL.md"), "---\nname: foo\n---\nexternal").unwrap();
    symlink(&shared, f.home.join(".codex/skills")).unwrap();
    let id = f.import("skills", "codex").unwrap();
    let snap = snapshot(&f.lib, &f.home, "skills").unwrap();
    assert!(snap.deployments[0].linked);
    assert!(f.apply("skills", "codex", &id, true).is_err());
    f.apply("skills", "codex", &id, false).unwrap();
    assert!(shared.join("foo/SKILL.md").exists());
}

#[test]
fn retry_cannot_claim_a_body_only_copy_with_missing_attachments() {
    let mut f = Fixture::new();
    let src = f.skill("claude", "foo", "source");
    fs::write(src.join("extra"), "attachment").unwrap();
    f.import("skills", "claude").unwrap();
    fs::remove_file(f.lib.root().join("skills/foo/extra")).unwrap();
    let src = f.skill("codex", "foo", "source");
    fs::write(src.join("extra"), "attachment").unwrap();
    assert!(f.import("skills", "codex").is_err());
    assert!(f
        .state
        .deployments
        .iter()
        .any(|d| d.agent_id == "codex" && d.local()));
}

#[test]
fn skill_repair_confirms_before_writing_and_only_changes_authorized_peers() {
    let mut f = Fixture::new();
    let a = f.skill("claude", "foo", "source").join("SKILL.md");
    let b = f.skill("codex", "foo", "other").join("SKILL.md");
    let c = f.skill("cursor", "foo", "third").join("SKILL.md");
    let id = f.import("skills", "claude").unwrap();
    assert_eq!(id, f.import("skills", "codex").unwrap());
    assert_eq!(id, f.import("skills", "cursor").unwrap());
    let source = fs::read(&a).unwrap();
    let before_b = fs::read(&b).unwrap();
    let before_c = fs::read(&c).unwrap();
    fs::write(&a, "local edit").unwrap();
    let mut request = |ids: Option<&[String]>| {
        assign_global(
            &f.lib,
            &f.home,
            &f.path,
            &mut f.state,
            GlobalAssignOptions {
                kind: "skills",
                resource_id: &id,
                agent_ids: &["claude".into()],
                target_agent_id: Some("claude"),
                force_agent_id: Some("claude"),
                overwrite_agent_ids: ids,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let prompt = request(None);
    assert_eq!(prompt.applied, 0);
    assert_eq!(prompt.failures.len(), 2);
    assert_eq!(fs::read(&a).unwrap(), b"local edit");
    assert_eq!(fs::read(&b).unwrap(), before_b);
    assert_eq!(fs::read(&c).unwrap(), before_c);
    assert_eq!(request(Some(&[])).applied, 1);
    assert_eq!(fs::read(&a).unwrap(), source);
    assert_eq!(fs::read(&b).unwrap(), before_b);
    assert_eq!(fs::read(&c).unwrap(), before_c);
    assert_eq!(request(Some(&["codex".into()])).applied, 1);
    assert_eq!(fs::read(&b).unwrap(), source);
    assert_eq!(fs::read(&c).unwrap(), before_c);
}

#[test]
fn manifest_write_failure_does_not_publish_or_commit_a_new_skill() {
    let f = Fixture::new();
    f.skill("claude", "foo", "body");
    let snap = snapshot(&f.lib, &f.home, "skills").unwrap();
    let mut state = read_state(&f.path, &f.home).unwrap();
    let before = f.index();
    fs::remove_file(&f.path).unwrap();
    fs::create_dir(&f.path).unwrap();
    assert!(import_local(
        &f.lib,
        &f.home,
        &f.path,
        &mut state,
        "skills",
        "claude",
        &snap.deployments[0].resource_id
    )
    .is_err());
    assert_eq!(before, f.index());
    assert!(state.deployments[0].local());
    assert!(!f.lib.root().join("skills/foo").exists());
    assert!(!f.lib.root().join(".git").exists());
}

#[test]
fn force_never_removes_a_directory_that_no_longer_contains_a_skill() {
    let mut f = Fixture::new();
    let dir = f.skill("codex", "foo", "source");
    let id = f.import("skills", "codex").unwrap();
    fs::remove_file(dir.join("SKILL.md")).unwrap();
    fs::write(dir.join("unrelated"), "keep").unwrap();
    assert!(f.apply("skills", "codex", &id, true).is_err());
    assert!(f.apply("skills", "codex", &id, false).is_err());
    assert_eq!(fs::read(dir.join("unrelated")).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn explicit_removal_detaches_linked_configuration_even_after_external_changes() {
    let mut f = Fixture::new();
    let external = f.home.join("shared.json");
    fs::write(&external, r#"{"mcpServers":{"docs":{"command":"a"}}}"#).unwrap();
    let link = f.home.join(".claude.json");
    std::os::unix::fs::symlink(&external, &link).unwrap();
    let id = f.import("mcp", "claude").unwrap();
    let raw = r#"{"mcpServers":{"docs":{"command":"b"}}}"#;
    fs::write(&external, raw).unwrap();
    assert!(f.apply("mcp", "claude", &id, true).is_err());
    let result = assign_global(
        &f.lib,
        &f.home,
        &f.path,
        &mut f.state,
        GlobalAssignOptions {
            kind: "mcp",
            resource_id: &id,
            remove_agent_ids: Some(&["claude".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.failures.is_empty());
    assert_eq!(result.applied, 1);
    let snap = snapshot(&f.lib, &f.home, "mcp").unwrap();
    assert!(snap.deployments.iter().all(|d| d.local && d.linked));
    assert!(read_state(&f.path, &f.home).unwrap().deployments.is_empty());
    assert_eq!(fs::read_link(link).unwrap(), external);
    assert_eq!(fs::read(external).unwrap(), raw.as_bytes());
}

#[test]
fn migration_of_a_regular_deployment_still_checks_a_directory_only_change() {
    let mut f = Fixture::new();
    f.skill("claude", "foo", "source");
    let id = f.import("skills", "claude").unwrap();
    f.apply("skills", "codex", &id, true).unwrap();
    let mut data: SkillLibrary = f.lib.read_plain_json(FILE_SKILLS).unwrap();
    data.skills[0].directory = "renamed".into();
    fs::rename(
        f.lib.root().join("skills/foo"),
        f.lib.root().join("skills/renamed"),
    )
    .unwrap();
    f.lib.write_plain_json(FILE_SKILLS, &data).unwrap();
    let entry = f
        .state
        .deployments
        .iter()
        .find(|d| d.agent_id == "codex")
        .unwrap();
    assert_eq!(status(&f.lib, &f.home, entry), "update");
    f.apply("skills", "codex", &id, true).unwrap();
    assert!(f.home.join(".codex/skills/renamed/SKILL.md").is_file());
    assert!(!f.home.join(".codex/skills/foo").exists());
}

#[test]
fn attachment_write_failure_removes_stage_and_keeps_the_git_snapshot_clean() {
    use super::super::deployment_io::SkillFile;
    let mut f = Fixture::new();
    f.skill("codex", "base", "source");
    f.import("skills", "codex").unwrap();
    let repo = git2::Repository::open(f.lib.root()).unwrap();
    let head = repo.head().unwrap().target();
    let before = f.index();
    let src = f.skill("claude", "foo", "body");
    fs::write(src.join("a"), "file").unwrap();
    let mut tree = read_tree(&src).unwrap();
    // 文件和同名父目录冲突模拟暂存中途的写入失败，不依赖当前用户的写权限。
    tree.insert(
        "a/child".into(),
        SkillFile {
            bytes: vec![42],
            permissions: fs::metadata(src.join("a")).unwrap().permissions(),
        },
    );
    let result = crate::commands::ai::resource_library::import_skill(
        &f.lib,
        "foo",
        None,
        "---\nname: foo\n---\nbody",
        &tree,
        |_| Ok(()),
    );
    assert!(result.is_err());
    assert_eq!(f.index(), before);
    assert_eq!(
        fs::read_dir(f.lib.root().join("skills")).unwrap().count(),
        1
    );
    assert_eq!(repo.head().unwrap().target(), head);
    assert!(repo.statuses(None).unwrap().is_empty());
}

#[test]
fn a_case_alias_cannot_remove_the_directory_just_written() {
    let mut f = Fixture::new();
    f.skill("claude", "foo", "body");
    let id = f.import("skills", "claude").unwrap();
    f.apply("skills", "codex", &id, true).unwrap();
    let dir = f.home.join(".codex/skills/foo");
    let alias = f.home.join(".codex/skills/Foo");
    let same = alias.exists();
    let mut data: SkillLibrary = f.lib.read_plain_json(FILE_SKILLS).unwrap();
    data.skills[0].directory = "Foo".into();
    data.skills[0].name = "Foo".into();
    fs::rename(
        f.lib.root().join("skills/foo"),
        f.lib.root().join("skills/Foo"),
    )
    .unwrap();
    fs::write(f.lib.root().join("skills/Foo/SKILL.md"), "updated").unwrap();
    f.lib.write_plain_json(FILE_SKILLS, &data).unwrap();
    f.apply("skills", "codex", &id, true).unwrap();
    assert_eq!(fs::read(alias.join("SKILL.md")).unwrap(), b"updated");
    assert_eq!(dir.exists(), same);
    let entry = f
        .state
        .deployments
        .iter()
        .find(|d| d.agent_id == "codex")
        .unwrap();
    assert_eq!(status(&f.lib, &f.home, entry), "configured");
}

#[test]
fn explicit_removal_refuses_mismatched_scope_and_preflights_local_changes() {
    let mut f = Fixture::new();
    let a = f.skill("claude", "foo", "a").join("SKILL.md");
    let b = f.skill("cursor", "foo", "b").join("SKILL.md");
    let id = f.import("skills", "claude").unwrap();
    f.import("skills", "cursor").unwrap();
    fs::write(&b, "edited").unwrap();
    let before = fs::read(&f.path).unwrap();
    let mut remove = |agents: &[String]| {
        assign_global(
            &f.lib,
            &f.home,
            &f.path,
            &mut f.state,
            GlobalAssignOptions {
                kind: "skills",
                resource_id: &id,
                remove_agent_ids: Some(agents),
                ..Default::default()
            },
        )
    };
    assert!(remove(&["claude".into()]).is_err());
    let result = remove(&["claude".into(), "cursor".into()]).unwrap();
    assert_eq!(result.applied, 0);
    assert_eq!(result.failures[0].agent_id, "cursor");
    assert_eq!(fs::read(&f.path).unwrap(), before);
    assert!(a.exists());
    assert_eq!(fs::read(&b).unwrap(), b"edited");
}
