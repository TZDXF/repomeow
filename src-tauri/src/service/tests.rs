use super::*;
use crate::error::ErrorCode;
use std::fs;
use std::path::{Path, PathBuf};

fn temp_dir(label: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "repomeow-service-test-{label}-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos()
    ));
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let db = crate::db::Db::open(&root.join("projects.db")).unwrap();
    db.0.lock().unwrap().execute("INSERT INTO projects(id, path, name, created_at, updated_at) VALUES(7, ?1, 'demo', 0, 0)", [project.to_string_lossy()]).unwrap();
    (root, project)
}

fn spec_for(project: &Path, name: &str, command: &str) -> ServiceSpec {
    ServiceSpec {
        kind: String::new(),
        java_home: None,
        project_id: 7,
        project_path: project.to_string_lossy().into_owned(),
        project_name: "demo".into(),
        name: name.into(),
        command: command.into(),
        cwd: String::new(),
        label: String::new(),
        shell: None,
        source: "test".into(),
        replace: false,
    }
}

fn insert_entry(root: &Path, spec: &ServiceSpec, status: ServiceStatus, pid: Option<u32>) -> u64 {
    let spec = validate_spec(spec.clone()).unwrap();
    let key = Registry::key(&spec.project_path, &spec.name);
    registry::with_registry(root, |registry| {
        let id = registry.allocate_id();
        let log_path = registry::log_file_path(root, id)
            .to_string_lossy()
            .into_owned();
        let mut entry = ServiceEntry::new(id, &spec, log_path);
        entry.generation = 1;
        entry.status = status;
        entry.pid = pid;
        entry.runner_pid = pid;
        registry.services.insert(key, entry);
        Ok(id)
    })
    .unwrap()
}

#[test]
fn ensure_reuses_running_service_and_keeps_id() {
    let (root, project) = temp_dir("reuse");
    let spec = spec_for(&project, "dev", "pnpm dev");
    let id = insert_entry(
        &root,
        &spec,
        ServiceStatus::Running,
        Some(std::process::id()),
    );
    let outcome = ensure(&root, spec.clone()).unwrap();
    assert!(outcome.reused);
    assert!(!outcome.created);
    assert!(!outcome.restarted);
    assert_eq!(outcome.session.id, id);
    assert_eq!(outcome.session.status, ServiceStatus::Running);

    // 再 ensure 一次仍是同一 id
    let again = ensure(&root, spec).unwrap();
    assert_eq!(again.session.id, id);
    assert!(again.reused);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn ensure_conflicts_when_running_command_differs() {
    let (root, project) = temp_dir("conflict");
    let spec = spec_for(&project, "dev", "pnpm dev");
    insert_entry(
        &root,
        &spec,
        ServiceStatus::Running,
        Some(std::process::id()),
    );
    let mut changed = spec_for(&project, "dev", "pnpm build");
    changed.replace = false;
    let error = ensure(&root, changed).unwrap_err();
    assert!(error.is_code(ErrorCode::ServiceConflict), "{error}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn remove_for_project_drops_only_matching_services() {
    let (root, project) = temp_dir("remove-project");
    let spec = spec_for(&project, "dev", "pnpm dev");
    let first = insert_entry(&root, &spec, ServiceStatus::Exited, None);
    let mut other = spec_for(&project, "api", "pnpm api");
    other.project_id = 8;
    let second = insert_entry(&root, &other, ServiceStatus::Exited, None);

    remove_for_project(&root, 7).unwrap();
    let entries = list(&root, None).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, second);
    assert_ne!(first, second);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn stale_running_entry_is_reconciled_as_exited() {
    let (root, project) = temp_dir("reconcile");
    let spec = spec_for(&project, "dev", "pnpm dev");
    insert_entry(&root, &spec, ServiceStatus::Running, None);
    let entries = list(&root, Some(7)).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, ServiceStatus::Exited);
    assert!(entries[0].finished_at.is_some());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn validate_spec_rejects_cwd_outside_project() {
    let (root, project) = temp_dir("cwd");
    let mut spec = spec_for(&project, "dev", "echo ok");
    spec.cwd = root.to_string_lossy().into_owned();
    let error = validate_spec(spec).unwrap_err();
    assert!(error.is_code(ErrorCode::InvalidPath), "{error}");
    let _ = fs::remove_dir_all(root);
}

#[cfg(windows)]
#[test]
fn shell_cwd_from_registry_preserves_project_and_script_directories() {
    let (root, project) = temp_dir("shell-cwd");
    let project = project.join("射箭 demo");
    let service = project.join("service");
    fs::create_dir_all(&service).unwrap();
    for (kind, dir) in [("shell", &project), ("npm", &service)] {
        let mut spec = spec_for(&project, "dev", "pnpm dev");
        spec.kind = kind.into();
        spec.shell = Some("powershell".into());
        spec.cwd = dir.to_string_lossy().into_owned();
        let spec = validate_spec(spec).unwrap();
        let entry = ServiceEntry::new(1, &spec, String::new());
        let (cmd, _) = crate::commands::terminal::runner_command(&entry);
        let cwd = Path::new(cmd.get_cwd().unwrap());
        assert!(!cwd.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(cwd.canonicalize().unwrap(), dir.canonicalize().unwrap());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn runner_records_output_exit_code_and_history() {
    let (root, project) = temp_dir("runner");
    let mut spec = spec_for(&project, "dev", "echo REPOMEOW_SERVICE_OK");
    spec.kind = "custom".into();
    let id = insert_entry(&root, &spec, ServiceStatus::Starting, None);
    // 让注册表条目处于可被 runner 认领的 Starting + generation 1 状态,
    // 并补一条与本 generation 对应的历史记录(start_locked 在真实链路里会写入)
    registry::with_registry(&root, |registry| {
        let entry = registry.find_by_id_mut(id).unwrap();
        entry.generation = 1;
        entry.log_path.clear();
        entry.status = ServiceStatus::Starting;
        entry.runner_pid = Some(std::process::id());
        entry.history.push(ServiceHistoryRecord {
            generation: 1,
            command: "echo REPOMEOW_SERVICE_OK".into(),
            cwd: entry.cwd.clone(),
            source: "test".into(),
            started_at: crate::time_util::now_ts(),
            finished_at: None,
            exit_code: None,
        });
        Ok(())
    })
    .unwrap();

    let runs = registry::runs_dir(&root);
    fs::create_dir_all(&runs).unwrap();
    let spec_path = runs.join("runner-test.json");
    let body = serde_json::json!({
        "data_root": root.to_string_lossy(),
        "id": id,
        "generation": 1,
        "command": "echo REPOMEOW_SERVICE_OK",
        "cwd": project.to_string_lossy(),
        "shell": null,
    });
    fs::write(&spec_path, serde_json::to_vec(&body).unwrap()).unwrap();

    let code = run_hidden_runner(&spec_path.to_string_lossy());
    assert_eq!(code, 0);
    let entry = get(&root, id).unwrap();
    assert_eq!(entry.status, ServiceStatus::Exited);
    assert_eq!(entry.exit_code, Some(0));
    assert!(!entry.history.is_empty());
    let record = entry.history.last().unwrap();
    assert_eq!(record.exit_code, Some(0));
    assert!(record.finished_at.is_some());

    let logs = logs(&root, id, None, None, LOG_READ_MAX_BYTES).unwrap();
    assert!(
        logs.content.contains("REPOMEOW_SERVICE_OK"),
        "{}",
        logs.content
    );
    assert!(!registry::log_file_path(&root, id).exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn resize_writes_size_for_current_generation() {
    let (root, project) = temp_dir("resize");
    let spec = spec_for(&project, "dev", "pnpm dev");
    let id = insert_entry(
        &root,
        &spec,
        ServiceStatus::Running,
        Some(std::process::id()),
    );
    registry::with_registry(&root, |registry| {
        registry.find_by_id_mut(id).unwrap().pty = true;
        Ok(())
    })
    .unwrap();

    resize(&root, id, 100, 40).unwrap();
    let path = registry::size_file_path(&root, id, 1);
    assert_eq!(fs::read_to_string(path).unwrap(), "100 40");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn pty_output_reads_raw_bytes_as_base64() {
    use base64::Engine as _;
    let (root, project) = temp_dir("pty-output");
    let spec = spec_for(&project, "dev", "pnpm dev");
    let id = insert_entry(&root, &spec, ServiceStatus::Exited, None);
    let entry = get(&root, id).unwrap();
    let raw = b"hello\x1b[31mred\x1b[0m\n";
    let log_path = PathBuf::from(&entry.log_path);
    fs::create_dir_all(log_path.parent().unwrap()).unwrap();
    fs::write(&log_path, raw).unwrap();

    let output = pty_output(&root, id, None, LOG_READ_MAX_BYTES).unwrap();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(output.content.as_bytes())
        .unwrap();
    assert_eq!(decoded, raw);
    assert_eq!(output.offset, 0);
    assert_eq!(output.next_offset, raw.len() as u64);
    assert!(!output.running);

    let later = pty_output(&root, id, Some(5), LOG_READ_MAX_BYTES).unwrap();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(later.content.as_bytes())
        .unwrap();
    assert_eq!(decoded, &raw[5..]);
    assert_eq!(later.offset, 5);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn stale_runner_write_is_ignored_after_generation_bump() {
    let (root, project) = temp_dir("generation");
    let spec = spec_for(&project, "dev", "pnpm dev");
    let id = insert_entry(&root, &spec, ServiceStatus::Starting, None);
    // 模拟服务已被 stop/restart 推进到 generation 2
    registry::with_registry(&root, |registry| {
        let entry = registry.find_by_id_mut(id).unwrap();
        entry.generation = 2;
        Ok(())
    })
    .unwrap();
    let updated = mark_finished(&root, id, 1, Some(9)).unwrap();
    assert!(!updated);
    let entry = get(&root, id).unwrap();
    assert_eq!(entry.generation, 2);
    assert_eq!(entry.exit_code, None);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn relocate_preserves_service_id_relative_cwd_and_other_workspace() {
    let (root, project) = temp_dir("move");
    fs::create_dir(project.join("web")).unwrap();
    let mut spec = spec_for(&project, "dev", "pnpm dev");
    spec.cwd = "web".into();
    let id = insert_entry(&root, &spec, ServiceStatus::Stopped, None);
    let other = root.join("other-worktree");
    fs::create_dir(&other).unwrap();
    let other_id = insert_entry(
        &root,
        &spec_for(&other, "dev", "pnpm dev"),
        ServiceStatus::Stopped,
        None,
    );
    let before = get(&root, id).unwrap();
    let src = project.canonicalize().unwrap();
    let dst = root.join("moved");
    fs::rename(&project, &dst).unwrap();
    let fail = || Err::<(), _>(AppError::coded(ErrorCode::InvalidPath, "test"));
    assert!(relocate_project(&root, 7, &src, &dst, fail).is_err());
    assert_eq!(get(&root, id).unwrap().cwd, before.cwd);
    relocate_project(&root, 7, &src, &dst, || Ok(())).unwrap();
    let after = get(&root, id).unwrap();
    assert_eq!(
        after.cwd,
        dst.join("web").canonicalize().unwrap().to_string_lossy()
    );
    assert_eq!(after.generation, before.generation);
    assert_eq!(after.log_path, before.log_path);
    let registry = registry::load(&root).unwrap();
    assert!(!registry
        .services
        .contains_key(&Registry::key(&before.project_path, "dev")));
    assert_eq!(
        registry.services[&Registry::key(&after.project_path, "dev")].id,
        id
    );
    assert_eq!(
        get(&root, other_id).unwrap().project_path,
        other.canonicalize().unwrap().to_string_lossy()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn relocate_refuses_active_service_or_occupied_key_and_restart_rejects_reused_path() {
    let (root, project) = temp_dir("move-conflict");
    let spec = spec_for(&project, "dev", "echo ok");
    let id = insert_entry(
        &root,
        &spec,
        ServiceStatus::Running,
        Some(std::process::id()),
    );
    let src = project.canonicalize().unwrap();
    let dst = root.join("new");
    fs::create_dir(&dst).unwrap();
    let attempt = || relocate_project(&root, 7, &src, &dst, || Ok(()));
    assert!(attempt().unwrap_err().is_code(ErrorCode::MoveServiceActive));
    registry::with_registry(&root, |reg| {
        let entry = reg.find_by_id_mut(id).unwrap();
        entry.status = ServiceStatus::Stopped;
        entry.pid = None;
        entry.runner_pid = None;
        Ok(())
    })
    .unwrap();
    let mut other = spec_for(&dst, "dev", "echo other");
    other.project_id = 8;
    insert_entry(&root, &other, ServiceStatus::Stopped, None);
    assert!(attempt()
        .unwrap_err()
        .is_code(ErrorCode::ProjectPathConflict));
    let conn = rusqlite::Connection::open(root.join("projects.db")).unwrap();
    conn.execute(
        "UPDATE projects SET path = ?1 WHERE id = 7",
        [dst.to_string_lossy()],
    )
    .unwrap();
    drop(conn);
    assert!(restart(&root, id, "test")
        .unwrap_err()
        .is_code(ErrorCode::ProjectPathConflict));
    assert_eq!(get(&root, id).unwrap().generation, 1);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn default_name_is_workspace_relative_and_distinguishes_packages() {
    assert_eq!(command_name("/repo", "/repo", "dev"), "dev");
    assert_eq!(command_name("/repo", "/repo/apps/ui", "dev"), "apps/ui:dev");
    assert_ne!(
        command_name("/repo", "/repo/apps/ui", "dev"),
        command_name("/repo", "/repo/apps/api", "dev")
    );
}
#[test]
fn desktop_reuses_named_cli_service_and_old_quit_request_cannot_stop_new_run() {
    let (root, project) = temp_dir("desktop-alias");
    let mut spec = spec_for(&project, "web", "pnpm run dev");
    spec.kind = "npm".into();
    let id = insert_entry(
        &root,
        &spec,
        ServiceStatus::Running,
        Some(std::process::id()),
    );
    spec.name = "dev".into();
    spec.source = "gui".into();
    let outcome = ensure(&root, spec).unwrap();
    assert!(outcome.reused);
    assert_eq!(outcome.session.id, id);
    assert!(stop_generation(&root, id, Some(0))
        .unwrap_err()
        .is_code(ErrorCode::ServiceConflict));
    assert_eq!(get(&root, id).unwrap().status, ServiceStatus::Running);
    let _ = fs::remove_dir_all(root);
}
#[test]
fn current_runner_uses_memory_for_output_input_and_resize() {
    let (root, project) = temp_dir("ipc");
    let spec = spec_for(&project, "dev", "demo");
    let id = insert_entry(
        &root,
        &spec,
        ServiceStatus::Running,
        Some(std::process::id()),
    );
    registry::with_registry(&root, |reg| {
        let entry = reg.find_by_id_mut(id).unwrap();
        entry.pty = true;
        entry.log_path.clear();
        Ok(())
    })
    .unwrap();
    fs::create_dir_all(registry::runs_dir(&root)).unwrap();
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    let ring = output::serve(&root, id, 1, tx).unwrap();
    ring.lock().unwrap().push(b"first\r\nsecond\r\n");
    let tail = logs(&root, id, Some(1), None, 4096).unwrap();
    assert_eq!(tail.content, "second\n");
    ring.lock().unwrap().push(b"more");
    assert_eq!(
        logs(&root, id, None, Some(tail.next_offset), 4096)
            .unwrap()
            .content,
        "more"
    );
    input(&root, id, "key").unwrap();
    resize(&root, id, 100, 40).unwrap();
    assert!(matches!(rx.try_recv(),Ok(output::Control::Input(bytes)) if bytes==b"key"));
    assert!(matches!(
        rx.try_recv(),
        Ok(output::Control::Resize(100, 40))
    ));
    assert!(!registry::input_file_path(&root, id, 1).exists());
    assert!(!registry::size_file_path(&root, id, 1).exists());
    assert!(!registry::log_file_path(&root, id).exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn rename_updates_label_and_rejects_blank_label() {
    let (root, project) = temp_dir("rename");
    let mut spec = spec_for(&project, "shell-test", "Shell");
    spec.label = "Shell".into();
    let id = insert_entry(&root, &spec, ServiceStatus::Running, None);

    let renamed = rename(&root, id, "  构建终端  ").unwrap();
    assert_eq!(renamed.label, "构建终端");
    assert_eq!(get(&root, id).unwrap().label, "构建终端");
    assert_eq!(get(&root, id).unwrap().name, "shell-test");

    assert!(rename(&root, id, "   ").is_err());
    assert_eq!(get(&root, id).unwrap().label, "构建终端");
    let _ = fs::remove_dir_all(root);
}
