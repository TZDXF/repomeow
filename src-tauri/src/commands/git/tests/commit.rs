use super::super::*;
use super::helpers::*;
use std::fs;

#[test]
fn commit_stages_all_and_cleans_worktree() {
    let dir = temp_dir("commit");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a").unwrap();

    let st = commit_blocking(dir.to_str().unwrap(), "init", true, None).unwrap();
    assert!(st.is_repo);
    assert_eq!(st.branch.as_deref(), Some("main"));
    assert_eq!(st.staged, 0);
    assert_eq!(st.modified, 0);
    assert_eq!(st.untracked, 0);

    // 空提交信息被拒绝
    assert!(commit_blocking(dir.to_str().unwrap(), "  ", true, None).is_err());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn commit_untracked_is_opt_in() {
    let dir = temp_dir("commit-untracked");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a").unwrap();
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-m", "init"]);

    fs::write(dir.join("a.txt"), "changed").unwrap(); // 未暂存修改
    fs::write(dir.join("b.txt"), "b").unwrap(); // 未跟踪

    // 不勾选:未暂存修改照常提交,未跟踪文件保留
    let st = commit_blocking(dir.to_str().unwrap(), "tracked only", false, None).unwrap();
    assert_eq!(st.staged, 0);
    assert_eq!(st.modified, 0);
    assert_eq!(st.untracked, 1);

    // 勾选:未跟踪文件一并提交,工作区干净
    let st = commit_blocking(dir.to_str().unwrap(), "with untracked", true, None).unwrap();
    assert_eq!(st.staged, 0);
    assert_eq!(st.modified, 0);
    assert_eq!(st.untracked, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn commit_paths_partial_selection() {
    let dir = temp_dir("commit-paths");
    init_repo(&dir);
    fs::write(dir.join("a.txt"), "a").unwrap();
    fs::write(dir.join("b.txt"), "b").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);

    fs::write(dir.join("a.txt"), "changed").unwrap(); // 未暂存修改
    fs::write(dir.join("b.txt"), "changed").unwrap(); // 未暂存修改
    fs::write(dir.join("c.txt"), "c").unwrap(); // 未跟踪

    // 空路径清单被拒绝
    assert!(commit_blocking(dir.to_str().unwrap(), "none", true, Some(Vec::new())).is_err());

    // 只提交 a.txt 与未跟踪的 c.txt:b.txt 修改保留在工作区
    let st = commit_blocking(
        dir.to_str().unwrap(),
        "partial",
        true,
        Some(vec!["a.txt".into(), "c.txt".into()]),
    )
    .unwrap();
    assert_eq!(st.staged, 0);
    assert_eq!(st.modified, 1);
    assert_eq!(st.untracked, 0);
    // 提交内容只含选中的两个文件
    let out = run_git(
        dir.to_str().unwrap(),
        &["show", "--name-status", "--format=", "HEAD"],
    )
    .unwrap();
    let names = String::from_utf8_lossy(&out.stdout);
    assert!(names.contains("M\ta.txt"));
    assert!(names.contains("A\tc.txt"));
    assert!(!names.contains("b.txt"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn partial_commit_treats_selected_names_as_literals() {
    let dir = temp_dir("literal-commit");
    init_repo(&dir);
    for name in ["[id].vue", "i.vue"] {
        fs::write(dir.join(name), "base").unwrap();
    }
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);
    fs::write(dir.join("[id].vue"), "selected").unwrap();
    fs::write(dir.join("i.vue"), "staged").unwrap();
    git(&dir, &["add", "i.vue"]);
    fs::write(dir.join("i.vue"), "unstaged").unwrap();
    let path = dir.to_str().unwrap();
    commit_blocking(path, "partial", true, Some(vec!["[id].vue".into()])).unwrap();
    assert_eq!(
        run_git(path, &["show", "HEAD:i.vue"]).unwrap().stdout,
        b"base"
    );
    assert_eq!(
        run_git(path, &["show", ":i.vue"]).unwrap().stdout,
        b"staged"
    );
    assert_eq!(
        run_git(path, &["show", "HEAD:[id].vue"]).unwrap().stdout,
        b"selected"
    );
    git(&dir, &["mv", "[id].vue", "[new].vue"]);
    commit_blocking(
        path,
        "rename",
        true,
        Some(vec!["[id].vue".into(), "[new].vue".into()]),
    )
    .unwrap();
    assert_eq!(
        run_git(path, &["show", "HEAD:[new].vue"]).unwrap().stdout,
        b"selected"
    );
    assert!(run_git(path, &["cat-file", "-e", "HEAD:[id].vue"]).is_err());
    fs::remove_file(dir.join("[new].vue")).unwrap();
    commit_blocking(path, "delete", true, Some(vec!["[new].vue".into()])).unwrap();
    assert!(run_git(path, &["cat-file", "-e", "HEAD:[new].vue"]).is_err());
    assert_eq!(
        run_git(path, &["show", ":i.vue"]).unwrap().stdout,
        b"staged"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn personal_report_never_matches_everyone_or_partial_names() {
    let dir = temp_dir("me");
    init_repo(&dir);
    let path = dir.to_str().unwrap();
    git(&dir, &["config", "user.name", ""]);
    git(&dir, &["config", "user.email", ""]);
    assert!(current_author(path)
        .unwrap_err()
        .is_code(ErrorCode::ReportIdentityMissing));
    git(&dir, &["config", "user.name", "Ann"]);
    let by_name = current_author(path).unwrap();
    assert!(!author_matches(&by_name, "Anna", "other@example.com"));
    assert!(author_matches(&by_name, "Ann", "other@example.com"));
    git(&dir, &["config", "user.email", "me@example.com"]);
    let by_email = current_author(path).unwrap();
    assert!(!author_matches(&by_email, "Ann", "other@example.com"));
    assert!(author_matches(&by_email, "Anna", "me@example.com"));
    fs::remove_dir_all(dir).unwrap();
}
