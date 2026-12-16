use super::super::*;
use super::helpers::*;
use std::fs;

#[test]
fn commit_files_reports_status_and_line_counts() {
    let dir = temp_dir("commit-files");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a\n").unwrap();
    fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);

    // M: a.txt 由 1 行改为 3 行;D: b.txt;A: 二进制 bin.dat
    fs::write(dir.join("a.txt"), "a1\na2\na3\n").unwrap();
    fs::remove_file(dir.join("b.txt")).unwrap();
    fs::write(dir.join("bin.dat"), [0u8, 159, 146, 150]).unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-m", "second"]);

    let files = commit_files_blocking(dir.to_str().unwrap(), "HEAD").unwrap();
    let by_path = |p: &str| files.iter().find(|f| f.path == p).cloned();
    let a = by_path("a.txt").expect("a.txt 应在清单中");
    assert_eq!(a.status, "M");
    assert_eq!(a.additions, Some(3));
    assert_eq!(a.deletions, Some(1));
    let b = by_path("b.txt").expect("b.txt 应在清单中");
    assert_eq!(b.status, "D");
    assert_eq!(b.deletions, Some(1));
    // 二进制:行数记 None
    let bin = by_path("bin.dat").expect("bin.dat 应在清单中");
    assert_eq!(bin.status, "A");
    assert_eq!(bin.additions, None);
    assert_eq!(bin.deletions, None);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn commit_files_detects_rename_and_merge_returns_empty() {
    let dir = temp_dir("commit-files-rename");
    init_repo(&dir);
    fs::write(dir.join("old.txt"), "same content\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);
    git(&dir, &["mv", "old.txt", "new.txt"]);
    git(&dir, &["commit", "-m", "rename"]);

    let files = commit_files_blocking(dir.to_str().unwrap(), "HEAD").unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, "R");
    assert_eq!(files[0].old_path.as_deref(), Some("old.txt"));
    assert_eq!(files[0].path, "new.txt");

    // 合并提交(多父)返回空,由前端提示
    git(&dir, &["checkout", "-b", "side", "HEAD~1"]);
    fs::write(dir.join("side.txt"), "s\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "side"]);
    git(&dir, &["checkout", "main"]);
    git(&dir, &["merge", "--no-ff", "-m", "merge", "side"]);
    let head = rev_parse(&dir, "HEAD");
    let files = commit_files_blocking(dir.to_str().unwrap(), &head).unwrap();
    assert!(files.is_empty(), "合并提交应返回空清单");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn commit_file_diff_contains_hunks() {
    let dir = temp_dir("commit-diff");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "hello\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);
    fs::write(dir.join("a.txt"), "hello world\n").unwrap();
    git(&dir, &["commit", "-am", "update"]);

    let d = commit_file_diff_blocking(dir.to_str().unwrap(), "HEAD", "a.txt", None, None).unwrap();
    assert!(d.diff.contains("@@"), "应含 hunk 头: {}", d.diff);
    assert!(d.diff.contains("+hello world"), "实际: {}", d.diff);
    assert!(!d.truncated);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn commit_file_diff_add_only_keeps_full_context() {
    // 纯新增提交:hunk 头必须规整且包含全部上下文行(前端按完整文件内容渲染)
    let dir = temp_dir("commit-diff-addonly");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "l1\nl2\nl3\nl4\nl5\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);
    fs::write(dir.join("a.txt"), "l1\nl2\na1\na2\nl3\nl4\nl5\n").unwrap();
    git(&dir, &["commit", "-am", "add"]);

    let d = commit_file_diff_blocking(dir.to_str().unwrap(), "HEAD", "a.txt", None, None).unwrap();
    assert!(
        d.diff.contains("@@ -1,5 +1,7 @@"),
        "hunk 头应覆盖全文件: {}",
        d.diff
    );
    assert!(d.diff.contains("+a1"), "实际: {}", d.diff);
    assert!(d.diff.contains("\n l1\n"), "应保留上下文行: {}", d.diff);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn remotes_list_names_and_urls() {
    let dir = temp_dir("remotes");
    init_repo(&dir);
    git(
        &dir,
        &["remote", "add", "origin", "git@github.com:user/repo.git"],
    );
    git(
        &dir,
        &["remote", "add", "upstream", "https://example.com/a/b.git"],
    );

    let remotes = list_remotes_blocking(dir.to_str().unwrap()).unwrap();
    assert_eq!(remotes.len(), 2);
    assert_eq!(remotes[0].name, "origin");
    assert_eq!(remotes[0].url, "git@github.com:user/repo.git");
    assert_eq!(remotes[1].name, "upstream");
    assert_eq!(remotes[1].url, "https://example.com/a/b.git");

    // 非仓库 → 空列表
    let plain = temp_dir("remotes-plain");
    assert!(list_remotes_blocking(plain.to_str().unwrap())
        .unwrap()
        .is_empty());

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&plain);
}

#[test]
fn non_repo_returns_is_repo_false() {
    let dir = temp_dir("plain");
    let st = status(dir.to_str().unwrap()).unwrap();
    assert!(!st.is_repo);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parses_working_tree_counts() {
    let dir = temp_dir("repo");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a").unwrap();
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-m", "init"]);

    // staged: 新文件 b; modified: a; untracked: c
    fs::write(dir.join("b.txt"), "b").unwrap();
    git(&dir, &["add", "b.txt"]);
    fs::write(dir.join("a.txt"), "changed").unwrap();
    fs::write(dir.join("c.txt"), "c").unwrap();

    let st = status(dir.to_str().unwrap()).unwrap();
    assert!(st.is_repo);
    assert_eq!(st.branch.as_deref(), Some("main"));
    assert_eq!(st.staged, 1);
    assert_eq!(st.modified, 1);
    assert_eq!(st.untracked, 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn worktree_files_cover_modified_staged_and_untracked() {
    let dir = temp_dir("worktree-files");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a").unwrap();
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-m", "init"]);

    fs::write(dir.join("a.txt"), "changed").unwrap(); // 未暂存修改
    fs::write(dir.join("b.txt"), "b").unwrap(); // 未跟踪
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/c.txt"), "c").unwrap(); // 未跟踪(嵌套目录)

    let files = worktree_files_blocking(dir.to_str().unwrap()).unwrap();
    let by_path: HashMap<_, _> = files.iter().map(|f| (f.path.as_str(), f)).collect();
    assert_eq!(by_path.len(), 3, "文件清单: {files:?}");
    assert_eq!(by_path["a.txt"].status, "M");
    assert!(!by_path["a.txt"].untracked);
    assert!(by_path["b.txt"].untracked);
    assert!(by_path["sub/c.txt"].untracked);
    assert!(by_path["b.txt"].additions.unwrap_or(0) > 0);

    // 未跟踪文件的单文件 diff 是全新增补丁
    let d = worktree_file_diff_blocking(dir.to_str().unwrap(), "b.txt", None, None).unwrap();
    assert!(d.diff.contains("+b"), "未跟踪文件 diff: {}", d.diff);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn worktree_files_include_untracked_on_unborn_head() {
    // 新初始化仓库(尚无提交):未跟踪文件必须出现在提交预览里,
    // 否则 GitInitDialog 初始化后的首次提交对话框清单为空
    let dir = temp_dir("worktree-files-unborn");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a").unwrap(); // 未跟踪
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/b.txt"), "b").unwrap(); // 未跟踪(嵌套目录)

    let files = worktree_files_blocking(dir.to_str().unwrap()).unwrap();
    let by_path: HashMap<_, _> = files.iter().map(|f| (f.path.as_str(), f)).collect();
    assert_eq!(by_path.len(), 2, "文件清单: {files:?}");
    assert_eq!(by_path["a.txt"].status, "A");
    assert!(by_path["a.txt"].untracked);
    assert!(by_path["sub/b.txt"].untracked);

    // 暂存后(仍未提交)同样可见:暂存的不再是 untracked 标记
    git(&dir, &["add", "a.txt"]);
    let files = worktree_files_blocking(dir.to_str().unwrap()).unwrap();
    let by_path: HashMap<_, _> = files.iter().map(|f| (f.path.as_str(), f)).collect();
    assert_eq!(by_path.len(), 2, "文件清单: {files:?}");
    assert!(!by_path["a.txt"].untracked);
    assert!(by_path["sub/b.txt"].untracked);

    // 单文件 diff 同样可用
    let d = worktree_file_diff_blocking(dir.to_str().unwrap(), "a.txt", None, None).unwrap();
    assert!(d.diff.contains("+a"), "未出生 HEAD 单文件 diff: {}", d.diff);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn system_schedule_reads_sqlite_integer_and_rejects_negative_interval() {
    use super::super::status_monitor::read_git_system_schedule;

    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE system_schedules (
            id TEXT PRIMARY KEY, enabled INTEGER NOT NULL,
            interval_minutes INTEGER NOT NULL, last_run_at INTEGER
        );
        INSERT INTO system_schedules VALUES ('git_update', 1, 30, NULL);",
    )
    .unwrap();
    let schedule = read_git_system_schedule(&conn).unwrap();
    assert_eq!(schedule.interval_minutes, 30);
    assert!(schedule.enabled);
    assert_eq!(schedule.last_run_at, None);

    conn.execute("UPDATE system_schedules SET interval_minutes = -1", [])
        .unwrap();
    assert!(read_git_system_schedule(&conn).is_err());
}

#[tokio::test]
async fn initial_status_rechecks_remote_config_even_on_cache_hit() {
    let dir = temp_dir("monitor-local");
    init_repo(&dir);
    let path = dir.to_str().unwrap();
    let (local, fetch) = initial_status(path, false, true).await.unwrap();
    assert!(local.is_repo && !fetch);
    assert_eq!(local.last_fetch_at, None);

    fs::write(dir.join("new.txt"), "new").unwrap();
    git(&dir, &["remote", "add", "upstream", "."]);
    let (cached, fetch) = initial_status(path, false, true).await.unwrap();
    assert!(fetch);
    assert_eq!(cached.untracked, 0);
    assert!(!initial_status(path, false, false).await.unwrap().1);

    git(&dir, &["remote", "remove", "upstream"]);
    assert!(!initial_status(path, false, true).await.unwrap().1);
    let (fresh, fetch) = initial_status(path, true, true).await.unwrap();
    assert!(!fetch);
    assert_eq!(fresh.untracked, 1);
    invalidate_status(path);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn file_states_keep_both_sides_even_when_worktree_matches_head() {
    let dir = temp_dir("file-states");
    init_repo(&dir);
    fs::write(dir.join("a"), "base").unwrap();
    fs::write(dir.join("old"), "rename").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);
    fs::write(dir.join("a"), "index").unwrap();
    git(&dir, &["add", "a"]);
    fs::write(dir.join("a"), "base").unwrap();
    git(&dir, &["mv", "old", "new"]);
    fs::create_dir(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/文件"), "new").unwrap();
    let staged = layer_diff(dir.to_str().unwrap(), "a", None, None, true).unwrap();
    let local = layer_diff(dir.to_str().unwrap(), "a", None, None, false).unwrap();
    assert!(staged.diff.contains("+index") && staged.diff.contains("-base"));
    assert!(local.diff.contains("-index") && local.diff.contains("+base"));
    let files = file_states_blocking(dir.to_str().unwrap())
        .unwrap()
        .unwrap();
    let get = |name: &str| files.files.iter().find(|f| f.path == name).unwrap();
    assert_eq!((get("a").index, get("a").worktree), (Some('M'), Some('M')));
    assert_eq!(get("new").old_path.as_deref(), Some("old"));
    assert_eq!(get("sub/文件").worktree, Some('?'));
    assert!(file_states_blocking(dir.join("sub").to_str().unwrap())
        .unwrap()
        .is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn continue_merge_requires_resolution_and_does_not_stage_other_changes() {
    let dir = temp_dir("continue-merge");
    let root = dir.to_str().unwrap();
    init_repo(&dir);
    let write = |text: &str| fs::write(dir.join("冲突 文件"), text).unwrap();
    write("base");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);
    git(&dir, &["checkout", "-b", "side"]);
    write("side");
    git(&dir, &["commit", "-am", "side"]);
    git(&dir, &["checkout", "main"]);
    write("main");
    git(&dir, &["commit", "-am", "main"]);
    assert!(run_git(root, &["merge", "side"]).is_err());
    let snapshot = file_states_blocking(root).unwrap().unwrap();
    assert_eq!(snapshot.operation, Some("merge"));
    assert!(snapshot.files[0].conflicted);
    assert_eq!(unmerged_files(root), ["冲突 文件"]);
    assert!(continue_blocking(root, "merge").is_err());
    write("resolved");
    git(&dir, &["add", "."]);
    fs::write(dir.join("not-staged"), "local").unwrap();
    assert!(continue_blocking(root, "rebase").is_err());
    assert_eq!(continue_blocking(root, "merge").unwrap().untracked, 1);
    assert!(file_states_blocking(root)
        .unwrap()
        .unwrap()
        .operation
        .is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn revert_creates_a_new_commit_and_refuses_a_dirty_or_switched_branch() {
    let dir = temp_dir("revert");
    let root = dir.to_str().unwrap();
    init_repo(&dir);
    fs::write(dir.join("a"), "base").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);
    fs::write(dir.join("a"), "modified").unwrap();
    git(&dir, &["commit", "-am", "edit"]);
    let hash = rev_parse(&dir, "HEAD");
    assert!(revert_blocking(root, &hash, "other").is_err());
    fs::write(dir.join("a"), "local").unwrap();
    assert!(revert_blocking(root, &hash, "main").is_err());
    fs::write(dir.join("a"), "modified").unwrap();
    revert_blocking(root, &hash, "main").unwrap();
    assert_eq!(rev_parse(&dir, "HEAD^"), hash);
    assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "base");
    let _ = fs::remove_dir_all(dir);
}
