use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "repomeow-cli-resource-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(temp: &TempRoot, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_repomeow-cli"));
    cmd.args(args)
        .env("REPOMEOW_DATA_DIR", temp.data())
        .env("HOME", temp.home())
        .env("USERPROFILE", temp.home())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn run(temp: &TempRoot, args: &[&str]) -> Output {
    command(temp, args).output().unwrap()
}

fn run_stdin(temp: &TempRoot, args: &[&str], input: &[u8]) -> Output {
    let mut child = command(temp, args).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn ok_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "expected success, got {:?}; stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "unexpected stderr on success");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn err_json(output: &Output, expected_code: &str, exit: i32) {
    assert_eq!(
        output.status.code(),
        Some(exit),
        "stderr={} stdout={}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        output.stdout.is_empty(),
        "stdout must stay empty on failure"
    );
    let value: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(value["code"], expected_code, "stderr={value}");
}

fn import_skill(temp: &TempRoot, name: &str) -> Value {
    let folder = temp.0.join(format!("src-{name}"));
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: test skill {name}\n---\n# {name}\n"),
    )
    .unwrap();
    let path = folder.to_string_lossy().into_owned();
    let out = run(temp, &["resource", "skill", "import", "--folder", &path]);
    ok_json(&out)["imported"][0].clone()
}

#[test]
fn builtin_skill_bootstrap_and_path_status_are_isolated_and_idempotent() {
    let temp = TempRoot::new("bootstrap");
    fs::create_dir_all(temp.home()).unwrap();
    let status = ok_json(&run(&temp, &["cli", "path-status"]));
    assert_eq!(status["platform"], std::env::consts::OS);
    assert!(status["directory"].is_string());
    assert!(status["manualHint"].is_string());

    let first = ok_json(&run(&temp, &["cli", "install-skill", "--name", "repomeow"]));
    assert_eq!(first["installed"], json!(["repomeow"]));
    let second = ok_json(&run(&temp, &["cli", "install-skill", "--name", "repomeow"]));
    assert_eq!(second["updated"], json!(["repomeow"]));

    let skills = ok_json(&run(&temp, &["resource", "skill", "list"]));
    assert_eq!(skills.as_array().unwrap().len(), 1);
    let revisions: Value =
        serde_json::from_slice(&fs::read(temp.data().join("cli-revisions.json")).unwrap()).unwrap();
    assert!(revisions["resource"].is_string());
    assert!(temp.data().join("resource-op.lock").is_file());

    let unknown = run(&temp, &["cli", "install-skill", "--name", "not-builtin"]);
    err_json(&unknown, "invalid_arguments", 2);

    #[cfg(not(windows))]
    {
        let set = ok_json(&run(&temp, &["cli", "set-path", "--enabled", "false"]));
        assert_eq!(set["supported"], false);
        assert!(set["manualHint"].as_str().unwrap().contains("shell"));
    }
}

#[test]
fn mcp_crud_supports_file_and_stdin_and_validates_limits() {
    let temp = TempRoot::new("mcp");
    let file = temp.0.join("mcp.json");
    fs::write(
        &file,
        r#"{"name":"demo-mcp","transport":"stdio","command":"node","args":["server.js"],"env":{"API_TOKEN":"secret"}}"#,
    )
    .unwrap();
    let file_arg = file.to_string_lossy().into_owned();
    let created = ok_json(&run(
        &temp,
        &["resource", "mcp", "create", "--file", &file_arg],
    ));
    let id = created["id"].as_str().unwrap().to_string();

    let dup = run(&temp, &["resource", "mcp", "create", "--file", &file_arg]);
    err_json(&dup, "resource_library_mcp_name_conflict", 1);

    let list = ok_json(&run(&temp, &["resource", "mcp", "list"]));
    assert_eq!(list[0]["env"]["API_TOKEN"], "***");
    assert_eq!(list[0]["command"], "***");

    let update_body = r#"{"name":"demo-mcp-updated","transport":"http","url":"https://127.0.0.1/mcp","headers":{"Authorization":"Bearer x"}}"#;
    let updated = ok_json(&run_stdin(
        &temp,
        &["resource", "mcp", "update", "--id", &id, "--stdin"],
        update_body.as_bytes(),
    ));
    assert_eq!(updated["name"], "demo-mcp-updated");
    assert_eq!(updated["transport"], "http");

    let bad = run_stdin(&temp, &["resource", "mcp", "create", "--stdin"], b"{bad");
    err_json(&bad, "invalid_arguments", 2);
    let huge = vec![b' '; 1024 * 1024 + 1];
    let over = run_stdin(&temp, &["resource", "mcp", "create", "--stdin"], &huge);
    err_json(&over, "invalid_arguments", 2);

    let deleted = ok_json(&run(&temp, &["resource", "mcp", "delete", "--id", &id]));
    assert_eq!(deleted["deleted"], id);
    let get = run(&temp, &["resource", "mcp", "get", "--id", &id]);
    err_json(&get, "resource_library_mcp_not_found", 1);
}

#[test]
fn project_deployments_enforce_revision_and_remove_selected_agents() {
    let temp = TempRoot::new("project");
    fs::create_dir_all(temp.home()).unwrap();
    let skill = import_skill(&temp, "demo-skill");
    let id = skill["id"].as_str().unwrap().to_string();
    let project = temp.0.join("project");
    fs::create_dir_all(&project).unwrap();
    let dir = project.to_string_lossy().into_owned();

    let snap = ok_json(&run(
        &temp,
        &["resource", "project", "-d", &dir, "--kind", "skills"],
    ));
    let rev1 = snap["skills"]["revision"].as_str().unwrap().to_string();
    let added = ok_json(&run(
        &temp,
        &[
            "resource",
            "project",
            "add",
            "-d",
            &dir,
            "--kind",
            "skills",
            "--ids",
            &id,
            "--revision",
            &rev1,
        ],
    ));
    assert_eq!(added["applied"], 1);

    let snap = ok_json(&run(
        &temp,
        &["resource", "project", "-d", &dir, "--kind", "skills"],
    ));
    let rev2 = snap["skills"]["revision"].as_str().unwrap().to_string();
    assert_ne!(rev1, rev2);
    let assigned = ok_json(&run(
        &temp,
        &[
            "resource",
            "project",
            "assign",
            "-d",
            &dir,
            "--id",
            &id,
            "--kind",
            "skills",
            "--agents",
            "claude,codex",
            "--revision",
            &rev2,
        ],
    ));
    assert_eq!(assigned["applied"], 2, "assign={assigned}");
    let dir_name = skill["directory"].as_str().unwrap();
    assert!(project
        .join(format!(".claude/skills/{dir_name}/SKILL.md"))
        .is_file());
    assert!(project
        .join(format!(".agents/skills/{dir_name}/SKILL.md"))
        .is_file());

    // 旧 revision 必须报业务冲突退出 1,不能变成 invalid_arguments(退出 2)。
    let stale = run(
        &temp,
        &[
            "resource",
            "project",
            "assign",
            "-d",
            &dir,
            "--id",
            &id,
            "--kind",
            "skills",
            "--agents",
            "claude",
            "--revision",
            &rev1,
        ],
    );
    err_json(&stale, "project_ai_conflict", 1);

    let snap = ok_json(&run(
        &temp,
        &["resource", "project", "-d", &dir, "--kind", "skills"],
    ));
    let rev3 = snap["skills"]["revision"].as_str().unwrap().to_string();
    ok_json(&run(
        &temp,
        &[
            "resource",
            "project",
            "remove",
            "-d",
            &dir,
            "--id",
            &id,
            "--kind",
            "skills",
            "--agents",
            "claude",
            "--revision",
            &rev3,
        ],
    ));
    assert!(!project.join(format!(".claude/skills/{dir_name}")).exists());
    assert!(project
        .join(format!(".agents/skills/{dir_name}/SKILL.md"))
        .is_file());

    // 全局分配/解除也走同一跨进程锁与 revision 校验,落在隔离的 HOME。
    let global = ok_json(&run(&temp, &["resource", "global", "--kind", "skills"]));
    let grev = global["skills"]["revision"].as_str().unwrap().to_string();
    let gassign = ok_json(&run(
        &temp,
        &[
            "resource",
            "global",
            "assign",
            "--agent",
            "claude",
            "--kind",
            "skills",
            "--resource",
            &id,
            "--revision",
            &grev,
        ],
    ));
    assert_eq!(gassign["applied"], 1, "global assign={gassign}");
    assert!(temp
        .home()
        .join(format!(".claude/skills/{dir_name}/SKILL.md"))
        .is_file());
}

#[test]
fn two_concurrent_project_writers_cannot_both_pass_same_revision() {
    let temp = TempRoot::new("race");
    fs::create_dir_all(temp.home()).unwrap();
    let a = import_skill(&temp, "race-a");
    let b = import_skill(&temp, "race-b");
    let id_a = a["id"].as_str().unwrap().to_string();
    let id_b = b["id"].as_str().unwrap().to_string();
    let project = temp.0.join("race-project");
    fs::create_dir_all(&project).unwrap();
    let dir = project.to_string_lossy().into_owned();
    let snap = ok_json(&run(
        &temp,
        &["resource", "project", "-d", &dir, "--kind", "skills"],
    ));
    let rev = snap["skills"]["revision"].as_str().unwrap().to_string();

    let spawn_add = |id: &str| {
        command(
            &temp,
            &[
                "resource",
                "project",
                "add",
                "-d",
                &dir,
                "--kind",
                "skills",
                "--ids",
                id,
                "--revision",
                &rev,
            ],
        )
        .spawn()
        .unwrap()
    };
    let c1 = spawn_add(&id_a);
    let c2 = spawn_add(&id_b);
    let o1 = c1.wait_with_output().unwrap();
    let o2 = c2.wait_with_output().unwrap();
    let successes = [o1.status.success(), o2.status.success()]
        .into_iter()
        .filter(|v| *v)
        .count();
    assert_eq!(successes, 1, "o1={:?} o2={:?}", o1, o2);
    for out in [&o1, &o2] {
        if !out.status.success() {
            err_json(out, "project_ai_conflict", 1);
        }
    }
    let after = ok_json(&run(
        &temp,
        &["resource", "project", "-d", &dir, "--kind", "skills"],
    ));
    assert_eq!(after["skills"]["shortlist"].as_array().unwrap().len(), 1);
}
