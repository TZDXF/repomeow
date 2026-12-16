use super::*;
use std::fs::OpenOptions;
use std::io::Write;

/// 暂存指定文件的新增、修改与删除。目录和嵌套仓库拒绝整目录展开。
/// 冲突默认拒绝；allow_conflicts=true 时才通过 add 标记为已解决。
#[tauri::command]
pub async fn git_stage_files(
    app: AppHandle,
    path: String,
    paths: Vec<String>,
    allow_conflicts: Option<bool>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status =
        run_blocking(move || stage_files_blocking(&path, &paths, allow_conflicts.unwrap_or(false)))
            .await?;
    publish_write_status(&app, &event_path, &status, "stage_files", false);
    Ok(status)
}

/// 取消暂存指定路径，保留工作区内容。无 HEAD 的仓库使用默认 reset 的空树语义。
#[tauri::command]
pub async fn git_unstage_files(
    app: AppHandle,
    path: String,
    paths: Vec<String>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || unstage_files_blocking(&path, &paths)).await?;
    publish_write_status(&app, &event_path, &status, "unstage_files", false);
    Ok(status)
}

/// 从索引恢复指定已跟踪路径，只丢弃未暂存修改；未跟踪文件不会被删除。
#[tauri::command]
pub async fn git_discard_files(
    app: AppHandle,
    path: String,
    paths: Vec<String>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || discard_files_blocking(&path, &paths)).await?;
    publish_write_status(&app, &event_path, &status, "discard_files", false);
    Ok(status)
}

/// 将指定路径作为根目录锚定的字面规则追加到 .gitignore，不改动索引。
#[tauri::command]
pub async fn git_ignore_files(
    app: AppHandle,
    path: String,
    paths: Vec<String>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || ignore_files_blocking(&path, &paths)).await?;
    publish_write_status(&app, &event_path, &status, "ignore_files", false);
    Ok(status)
}

pub(crate) fn stage_files_blocking(
    path: &str,
    paths: &[String],
    allow_conflicts: bool,
) -> AppResult<GitStatus> {
    let (root, paths) = prepare_file_action(path, paths)?;
    reject_directories(&root, &paths)?;
    if allow_conflicts {
        // “标记为已解决”只能作用于仍处于冲突状态的文件。拒绝把 Git 生成的标记原样暂存。
        let repo = open_repo(&root)?.ok_or_else(not_a_repo)?;
        let index = repo.index().map_err(git_err)?;
        for name in &paths {
            index.conflict_get(Path::new(name)).map_err(git_err)?;
            let target = Path::new(&root).join(name);
            if std::fs::symlink_metadata(&target).is_ok_and(|m| m.is_file()) {
                use std::io::{BufRead, BufReader};
                let reader = BufReader::new(std::fs::File::open(target)?);
                for line in reader.split(b'\n') {
                    let line = line?;
                    if line.starts_with(b"<<<<<<< ") || line.starts_with(b">>>>>>> ") {
                        return Err(git_err(format!("{name}: unresolved conflict markers")));
                    }
                }
            }
        }
    } else {
        reject_conflicts(&root, &paths)?;
    }
    let mut args = vec!["--literal-pathspecs", "add", "-A", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(&root, &args)?;
    finish_file_action(path)
}

pub(crate) fn unstage_files_blocking(path: &str, paths: &[String]) -> AppResult<GitStatus> {
    let (root, paths) = prepare_file_action(path, paths)?;
    reject_directories(&root, &paths)?;
    reject_conflicts(&root, &paths)?;
    // 不显式传 HEAD：首次提交时 HEAD 尚不存在，reset 会按空树移除索引条目。
    let mut args = vec!["--literal-pathspecs", "reset", "-q", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(&root, &args)?;
    finish_file_action(path)
}

pub(crate) fn discard_files_blocking(path: &str, paths: &[String]) -> AppResult<GitStatus> {
    let (root, paths) = prepare_file_action(path, paths)?;
    reject_directories(&root, &paths)?;
    reject_conflicts(&root, &paths)?;

    // diff 只列已跟踪路径的未暂存变化。禁用 rename 检测，确保恢复旧路径，
    // 不会把未跟踪的新名字误交给 restore；未跟踪路径因此自然被过滤。
    let mut diff_args = vec![
        "--literal-pathspecs",
        "diff",
        "--name-only",
        "--no-renames",
        "-z",
        "--",
    ];
    diff_args.extend(paths.iter().map(String::as_str));
    let changed = run_git(&root, &diff_args)?;
    let changed = parse_nul_paths(&changed.stdout)?;
    if !changed.is_empty() {
        let mut restore_args = vec!["--literal-pathspecs", "restore", "--worktree", "--"];
        restore_args.extend(changed.iter().map(String::as_str));
        run_git(&root, &restore_args)?;
    }
    finish_file_action(path)
}

pub(crate) fn ignore_files_blocking(path: &str, paths: &[String]) -> AppResult<GitStatus> {
    let (root, paths) = prepare_file_action(path, paths)?;
    let ignore_path = Path::new(&root).join(".gitignore");
    // 不跟随符号链接写文件，避免把看似仓库内的 .gitignore 写到仓库外。
    if std::fs::symlink_metadata(&ignore_path)
        .is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            ignore_path.to_string_lossy(),
        ));
    }

    let existing = match std::fs::read_to_string(&ignore_path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let mut additions = String::new();
    for path in &paths {
        let rule = gitignore_literal_rule(path)?;
        if existing.lines().any(|line| line == rule) || additions.lines().any(|line| line == rule) {
            continue;
        }
        additions.push_str(&rule);
        additions.push('\n');
    }
    if !additions.is_empty() {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&ignore_path)?;
        if !existing.is_empty() && !existing.ends_with('\n') {
            file.write_all(b"\n")?;
        }
        file.write_all(additions.as_bytes())?;
    }
    finish_file_action(path)
}

/// 校验并规范化仓库内路径，同时解析真正的 worktree 根目录。
/// Git 参数统一从根目录执行，避免调用方传入子目录时 pathspec 基准发生变化。
fn prepare_file_action(path: &str, paths: &[String]) -> AppResult<(String, Vec<String>)> {
    if paths.is_empty() {
        return Err(AppError::coded(ErrorCode::GitPathsRequired, ""));
    }
    let paths = paths
        .iter()
        .map(|path| normalize_repo_file_path(path))
        .collect::<AppResult<Vec<_>>>()?;
    let Some(repo) = open_repo(path)? else {
        return Err(not_a_repo());
    };
    let root = repo
        .workdir()
        .ok_or_else(|| AppError::coded(ErrorCode::InvalidPath, "repository has no worktree"))?;
    let root = root
        .to_str()
        .ok_or_else(|| AppError::coded(ErrorCode::InvalidPath, root.to_string_lossy()))?;
    Ok((root.to_string(), paths))
}

/// 只接受仓库根目录相对路径。保留合法的首尾空格，不裁剪用户文件名。
fn normalize_repo_file_path(input: &str) -> AppResult<String> {
    let invalid = || AppError::coded(ErrorCode::InvalidPath, input);
    if input.is_empty() || input.contains('\0') {
        return Err(invalid());
    }
    let forwarded = crate::path_util::forward_separators(input);
    if forwarded.starts_with('/')
        || matches!(forwarded.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', ..])
    {
        return Err(invalid());
    }

    let mut parts = Vec::new();
    for part in forwarded.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(invalid()),
            _ if part.eq_ignore_ascii_case(".git") => return Err(invalid()),
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err(invalid());
    }
    Ok(parts.join("/"))
}

/// reset/restore 会移除冲突索引阶段；要求用户先解决冲突，不能静默丢掉冲突信息。
fn reject_conflicts(root: &str, paths: &[String]) -> AppResult<()> {
    let mut args = vec![
        "--literal-pathspecs",
        "diff",
        "--name-only",
        "--diff-filter=U",
        "--no-renames",
        "-z",
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    let output = run_git(root, &args)?;
    let conflicts = parse_nul_paths(&output.stdout)?;
    if conflicts.is_empty() {
        Ok(())
    } else {
        Err(AppError::coded(
            ErrorCode::GitLocalChangesConflict,
            conflicts.join(", "),
        ))
    }
}

/// 文件级写操作不接受目录：即使目录已删除、磁盘上不存在，也不能让
/// Git pathspec 把 dir 展开成 dir/*。嵌套仓库本身是目录，同样在这里拒绝。
fn reject_directories(root: &str, paths: &[String]) -> AppResult<()> {
    for path in paths {
        if std::fs::symlink_metadata(Path::new(root).join(path))
            .is_ok_and(|metadata| metadata.is_dir())
        {
            return Err(AppError::coded(ErrorCode::InvalidPath, path));
        }
    }

    // 已删除目录在磁盘上不存在，检查索引中的后代路径补足这一场景。
    let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
    args.extend(paths.iter().map(String::as_str));
    let output = run_git(root, &args)?;
    let indexed = parse_nul_paths(&output.stdout)?;
    for selected in paths {
        let descendant_prefix = format!("{selected}/");
        if indexed
            .iter()
            .any(|candidate| candidate.starts_with(&descendant_prefix))
        {
            return Err(AppError::coded(ErrorCode::InvalidPath, selected));
        }
    }
    Ok(())
}

fn parse_nul_paths(bytes: &[u8]) -> AppResult<Vec<String>> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| {
            std::str::from_utf8(path)
                .map(str::to_string)
                .map_err(|error| AppError::coded(ErrorCode::GitCommandFailed, error.to_string()))
        })
        .collect()
}

/// 生成只匹配仓库根目录下该路径的 gitignore 规则。
/// 换行无法被单行 gitignore 规则字面表达，拒绝而不是注入额外规则。
fn gitignore_literal_rule(path: &str) -> AppResult<String> {
    if path.contains(['\n', '\r']) {
        return Err(AppError::coded(ErrorCode::InvalidPath, path));
    }
    let mut rule = String::from("/");
    for character in path.chars() {
        if matches!(character, '\\' | ' ' | '#' | '!' | '*' | '?' | '[' | ']') {
            rule.push('\\');
        }
        rule.push(character);
    }
    Ok(rule)
}

fn finish_file_action(path: &str) -> AppResult<GitStatus> {
    let status = status(path)?;
    cache_status(path, &status);
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-git-file-actions-{tag}-{}-{}",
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
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(dir: &Path) {
        git(dir, &["init", "-b", "main"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "test"]);
    }

    fn commit_all(dir: &Path, message: &str) {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-m", message]);
    }

    fn index_blob(dir: &Path, path: &str) -> Option<Vec<u8>> {
        run_git(dir.to_str().unwrap(), &["show", &format!(":{path}")])
            .ok()
            .map(|output| output.stdout)
    }

    #[test]
    fn stage_and_unstage_support_unborn_head_and_literal_paths() {
        let dir = temp_dir("unborn-literal");
        init_repo(&dir);
        fs::write(dir.join("[id].txt"), "brackets").unwrap();
        fs::write(dir.join("i.txt"), "other").unwrap();
        fs::write(dir.join("-leading"), "dash").unwrap();

        let root = dir.to_str().unwrap();
        let status = stage_files_blocking(
            root,
            &["./[id].txt".into(), "-leading".into(), "[id].txt".into()],
            false,
        )
        .unwrap();
        assert_eq!(status.staged, 2);
        assert_eq!(status.untracked, 1);
        assert_eq!(index_blob(&dir, "[id].txt").unwrap(), b"brackets");
        assert_eq!(index_blob(&dir, "i.txt"), None);

        let status = unstage_files_blocking(root, &["[id].txt".into()]).unwrap();
        assert_eq!(status.staged, 1);
        assert_eq!(status.untracked, 2);
        assert_eq!(index_blob(&dir, "[id].txt"), None);
        assert_eq!(fs::read(dir.join("[id].txt")).unwrap(), b"brackets");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unstage_preserves_worktree_and_other_staged_paths() {
        let dir = temp_dir("unstage-preserve");
        init_repo(&dir);
        fs::write(dir.join("a.txt"), "base").unwrap();
        fs::write(dir.join("b.txt"), "base").unwrap();
        commit_all(&dir, "base");
        fs::write(dir.join("a.txt"), "staged").unwrap();
        fs::write(dir.join("b.txt"), "staged").unwrap();
        git(&dir, &["add", "a.txt", "b.txt"]);
        fs::write(dir.join("a.txt"), "worktree").unwrap();

        let root = dir.to_str().unwrap();
        let status = unstage_files_blocking(root, &["a.txt".into()]).unwrap();
        assert_eq!(status.staged, 1);
        assert_eq!(status.modified, 1);
        assert_eq!(index_blob(&dir, "a.txt").unwrap(), b"base");
        assert_eq!(index_blob(&dir, "b.txt").unwrap(), b"staged");
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"worktree");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn discard_restores_only_unstaged_tracked_changes() {
        let dir = temp_dir("discard");
        init_repo(&dir);
        fs::write(dir.join("a.txt"), "base").unwrap();
        fs::write(dir.join("deleted.txt"), "delete me").unwrap();
        commit_all(&dir, "base");
        fs::write(dir.join("a.txt"), "staged").unwrap();
        git(&dir, &["add", "a.txt"]);
        fs::write(dir.join("a.txt"), "worktree").unwrap();
        fs::remove_file(dir.join("deleted.txt")).unwrap();
        fs::write(dir.join("untracked.txt"), "keep").unwrap();

        let root = dir.to_str().unwrap();
        let status = discard_files_blocking(
            root,
            &["a.txt".into(), "deleted.txt".into(), "untracked.txt".into()],
        )
        .unwrap();
        assert_eq!(status.staged, 1);
        assert_eq!(status.modified, 0);
        assert_eq!(status.untracked, 1);
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"staged");
        assert_eq!(index_blob(&dir, "a.txt").unwrap(), b"staged");
        assert_eq!(fs::read(dir.join("deleted.txt")).unwrap(), b"delete me");
        assert_eq!(fs::read(dir.join("untracked.txt")).unwrap(), b"keep");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn conflicts_are_protected_and_stage_marks_resolution() {
        let dir = temp_dir("conflicts");
        init_repo(&dir);
        fs::write(dir.join("a.txt"), "base\n").unwrap();
        commit_all(&dir, "base");
        git(&dir, &["checkout", "-b", "other"]);
        fs::write(dir.join("a.txt"), "other\n").unwrap();
        commit_all(&dir, "other");
        git(&dir, &["checkout", "main"]);
        fs::write(dir.join("a.txt"), "main\n").unwrap();
        commit_all(&dir, "main");
        assert!(run_git(dir.to_str().unwrap(), &["merge", "other"]).is_err());
        let conflicted = fs::read(dir.join("a.txt")).unwrap();
        assert!(stage_files_blocking(dir.to_str().unwrap(), &["a.txt".into()], true).is_err());

        let root = dir.to_str().unwrap();
        assert!(stage_files_blocking(root, &["a.txt".into()], false)
            .unwrap_err()
            .is_code(ErrorCode::GitLocalChangesConflict));
        for result in [
            unstage_files_blocking(root, &["a.txt".into()]),
            discard_files_blocking(root, &["a.txt".into()]),
        ] {
            assert!(result
                .unwrap_err()
                .is_code(ErrorCode::GitLocalChangesConflict));
        }
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), conflicted);
        assert_eq!(status(root).unwrap().conflicted, 1);

        fs::write(dir.join("a.txt"), "resolved\n").unwrap();
        let status = stage_files_blocking(root, &["a.txt".into()], true).unwrap();
        assert_eq!(status.conflicted, 0);
        assert_eq!(status.staged, 1);
        assert_eq!(index_blob(&dir, "a.txt").unwrap(), b"resolved\n");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stage_and_discard_reject_directories_and_nested_repositories() {
        let dir = temp_dir("directories");
        init_repo(&dir);
        fs::create_dir(dir.join("dir")).unwrap();
        fs::write(dir.join("dir/a.txt"), "base a").unwrap();
        fs::write(dir.join("dir/b.txt"), "base b").unwrap();
        commit_all(&dir, "base");
        fs::write(dir.join("dir/a.txt"), "changed a").unwrap();
        fs::write(dir.join("dir/b.txt"), "changed b").unwrap();

        let nested = dir.join("nested");
        fs::create_dir(&nested).unwrap();
        init_repo(&nested);
        fs::write(nested.join("nested.txt"), "nested").unwrap();
        commit_all(&nested, "nested base");

        let root = dir.to_str().unwrap();
        for selected in ["dir", "nested"] {
            let paths = [selected.to_string()];
            assert!(stage_files_blocking(root, &paths, false)
                .unwrap_err()
                .is_code(ErrorCode::InvalidPath));
            assert!(discard_files_blocking(root, &paths)
                .unwrap_err()
                .is_code(ErrorCode::InvalidPath));
        }
        assert_eq!(fs::read(dir.join("dir/a.txt")).unwrap(), b"changed a");
        assert_eq!(fs::read(dir.join("dir/b.txt")).unwrap(), b"changed b");
        assert_eq!(status(root).unwrap().staged, 0);
        assert_eq!(status(root).unwrap().modified, 2);

        // 删除后磁盘上不再存在 dir，也不能借 pathspec 恢复整个目录。
        fs::remove_file(dir.join("dir/a.txt")).unwrap();
        fs::remove_file(dir.join("dir/b.txt")).unwrap();
        fs::remove_dir(dir.join("dir")).unwrap();
        assert!(discard_files_blocking(root, &["dir".into()])
            .unwrap_err()
            .is_code(ErrorCode::InvalidPath));
        assert!(!dir.join("dir/a.txt").exists());
        assert!(!dir.join("dir/b.txt").exists());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_empty_absolute_parent_and_git_internal_paths() {
        let dir = temp_dir("path-safety");
        init_repo(&dir);
        fs::write(dir.join("a.txt"), "safe").unwrap();
        let root = dir.to_str().unwrap();
        let absolute = dir.join("a.txt").to_string_lossy().to_string();
        for paths in [
            vec![],
            vec![String::new()],
            vec![absolute],
            vec!["../outside".into()],
            vec!["dir/../../outside".into()],
            vec![r"..\outside".into()],
            vec![".git/config".into()],
            vec!["sub/.GIT/config".into()],
        ] {
            assert!(
                stage_files_blocking(root, &paths, false).is_err(),
                "{paths:?}"
            );
        }
        assert!(stage_files_blocking(root, &[], false).is_err());
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"safe");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ignore_uses_anchored_literal_rules_and_is_idempotent() {
        let dir = temp_dir("ignore-literal");
        init_repo(&dir);
        fs::create_dir(dir.join("build")).unwrap();
        // Windows 文件名不允许 * ? 等字符，这里用两侧都合法的特殊字符验证转义。
        let name = "build/[id] #1!.txt";
        fs::write(dir.join(name), "ignored").unwrap();
        fs::write(dir.join(".gitignore"), "# existing without newline").unwrap();

        let root = dir.to_str().unwrap();
        ignore_files_blocking(root, &[name.into(), name.into()]).unwrap();
        ignore_files_blocking(root, &[name.into()]).unwrap();
        let content = fs::read_to_string(dir.join(".gitignore")).unwrap();
        assert_eq!(
            content,
            "# existing without newline\n/build/\\[id\\]\\ \\#1\\!.txt\n"
        );
        // check-ignore 不支持 --literal-pathspecs；这里仅验证生成规则确实命中。
        let output = git_command(root)
            .args(["check-ignore", "-q", "--", name])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(content.matches("/build/").count(), 1);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ignore_does_not_untrack_and_rejects_rule_injection() {
        let dir = temp_dir("ignore-tracked");
        init_repo(&dir);
        fs::write(dir.join("tracked.txt"), "base").unwrap();
        commit_all(&dir, "base");
        fs::write(dir.join("tracked.txt"), "changed").unwrap();

        let root = dir.to_str().unwrap();
        ignore_files_blocking(root, &["tracked.txt".into()]).unwrap();
        assert_eq!(status(root).unwrap().modified, 1);
        assert_eq!(index_blob(&dir, "tracked.txt").unwrap(), b"base");
        assert!(ignore_files_blocking(root, &["safe.txt\n!important.txt".into()]).is_err());
        assert!(!fs::read_to_string(dir.join(".gitignore"))
            .unwrap()
            .contains("important"));

        fs::remove_dir_all(dir).unwrap();
    }
}
