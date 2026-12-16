use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "repomeow-staged-commit-{tag}-{}-{}",
        std::process::id(),
        crate::time_util::now_ts_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(dir: &Path, args: &[&str]) {
    let output = git_command(dir.to_str().unwrap())
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(dir: &Path) {
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "test"]);
}

#[test]
fn staged_commit_preserves_unstaged_and_untracked_content() {
    let dir = temp_dir("index-only");
    init_repo(&dir);
    fs::write(dir.join("tracked.txt"), "base\n").unwrap();
    git(&dir, &["add", "tracked.txt"]);
    git(&dir, &["commit", "-m", "base"]);

    fs::write(dir.join("tracked.txt"), "staged\n").unwrap();
    git(&dir, &["add", "tracked.txt"]);
    fs::write(dir.join("tracked.txt"), "unstaged\n").unwrap();
    fs::write(dir.join("untracked.txt"), "leave me\n").unwrap();

    let status = commit_staged_blocking(dir.to_str().unwrap(), "staged only").unwrap();
    assert_eq!(status.staged, 0);
    assert_eq!(status.modified, 1);
    assert_eq!(status.untracked, 1);
    let committed = run_git(dir.to_str().unwrap(), &["show", "HEAD:tracked.txt"]).unwrap();
    assert_eq!(committed.stdout, b"staged\n");
    assert_eq!(fs::read(dir.join("tracked.txt")).unwrap(), b"unstaged\n");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn staged_commit_rejects_empty_index() {
    let dir = temp_dir("empty-index");
    init_repo(&dir);
    fs::write(dir.join("unstaged.txt"), "not staged").unwrap();
    let error = commit_staged_blocking(dir.to_str().unwrap(), "must fail").unwrap_err();
    assert!(error.is_code(ErrorCode::GitPathsRequired));
    assert!(dir.join(".git").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn preflight_reads_index_and_classifies_sensitive_and_large_files() {
    let dir = temp_dir("preflight");
    init_repo(&dir);
    fs::write(dir.join(".env.example"), "PUBLIC_KEY=\n").unwrap();
    fs::write(dir.join(".env.local"), "TOKEN=secret\n").unwrap();
    fs::create_dir(dir.join("keys")).unwrap();
    fs::write(dir.join("keys/service.pem"), "private").unwrap();
    fs::write(dir.join("large.bin"), vec![b'x'; 60]).unwrap();
    fs::write(dir.join("untracked.env"), "not staged").unwrap();
    git(
        &dir,
        &[
            "add",
            ".env.example",
            ".env.local",
            "keys/service.pem",
            "large.bin",
        ],
    );

    let result = staged_commit_preflight_with_threshold(dir.to_str().unwrap(), 50).unwrap();
    assert_eq!(result.files.len(), 4);
    assert!(result.files.iter().all(|file| !file.untracked));
    assert_eq!(
        result.sensitive_files,
        vec![".env.local".to_string(), "keys/service.pem".to_string()]
    );
    assert_eq!(
        result.large_files,
        vec![GitLargeFile {
            path: "large.bin".into(),
            size: 60,
        }]
    );
    assert!(!result.files.iter().any(|file| file.path == "untracked.env"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn preflight_does_not_warn_for_deleted_sensitive_or_large_files() {
    let dir = temp_dir("deleted");
    init_repo(&dir);
    fs::write(dir.join(".env"), "secret").unwrap();
    fs::write(dir.join("large.bin"), b"12345").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);
    git(&dir, &["rm", ".env", "large.bin"]);

    let result = staged_commit_preflight_with_threshold(dir.to_str().unwrap(), 5).unwrap();
    assert_eq!(result.files.len(), 2);
    assert!(result.sensitive_files.is_empty());
    assert!(result.large_files.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn worktree_preflight_honors_untracked_switch_and_selected_paths() {
    let dir = temp_dir("worktree-preflight");
    init_repo(&dir);
    fs::write(dir.join(".env.local"), "BASE=1\n").unwrap();
    git(&dir, &["add", ".env.local"]);
    git(&dir, &["commit", "-m", "base"]);
    fs::write(dir.join(".env.local"), "TOKEN=staged-or-not\n").unwrap();
    fs::write(dir.join("large.bin"), vec![b'x'; 60]).unwrap();

    let all =
        commit_preflight_with_threshold(dir.to_str().unwrap(), false, true, None, 50).unwrap();
    assert_eq!(all.sensitive_files, vec![".env.local".to_string()]);
    assert_eq!(all.large_files.len(), 1);
    assert!(all.files.iter().any(|file| file.untracked));

    let tracked =
        commit_preflight_with_threshold(dir.to_str().unwrap(), false, false, None, 50).unwrap();
    assert!(!tracked.files.iter().any(|file| file.untracked));
    assert!(tracked.large_files.is_empty());

    let selected = commit_preflight_with_threshold(
        dir.to_str().unwrap(),
        false,
        true,
        Some(vec![".env.local".into()]),
        50,
    )
    .unwrap();
    assert_eq!(selected.files.len(), 1);
    assert!(selected.large_files.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn staged_commit_hard_blocks_unresolved_conflicts() {
    let dir = temp_dir("conflict");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "base\n").unwrap();
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-m", "base"]);
    git(&dir, &["checkout", "-b", "side"]);
    fs::write(dir.join("a.txt"), "side\n").unwrap();
    git(&dir, &["commit", "-am", "side"]);
    git(&dir, &["checkout", "main"]);
    fs::write(dir.join("a.txt"), "main\n").unwrap();
    git(&dir, &["commit", "-am", "main"]);
    let before = run_git(dir.to_str().unwrap(), &["rev-parse", "HEAD"]).unwrap();
    let merge = git_command(dir.to_str().unwrap())
        .args(["merge", "side"])
        .output()
        .unwrap();
    assert!(!merge.status.success());

    let preflight = staged_commit_preflight_blocking(dir.to_str().unwrap()).unwrap();
    assert_eq!(preflight.conflicts, vec!["a.txt".to_string()]);
    assert!(commit_staged_blocking(dir.to_str().unwrap(), "must fail").is_err());
    assert!(commit_blocking(dir.to_str().unwrap(), "must also fail", true, None).is_err());
    let after = run_git(dir.to_str().unwrap(), &["rev-parse", "HEAD"]).unwrap();
    assert_eq!(before.stdout, after.stdout);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sensitive_path_policy_covers_common_secrets_without_example_false_positives() {
    for path in [
        ".env",
        ".env.production",
        "config/production.env",
        ".npmrc",
        ".ssh/id_ed25519",
        "keys/server.pem",
        "credentials.json",
        "certificate.pfx",
    ] {
        assert!(sensitive_path(path), "should warn: {path}");
    }
    for path in [
        ".env.example",
        ".env.sample",
        ".env.template",
        "src/environment.ts",
        "docs/secret-management.md",
        "public.crt",
    ] {
        assert!(!sensitive_path(path), "should not warn: {path}");
    }
}
