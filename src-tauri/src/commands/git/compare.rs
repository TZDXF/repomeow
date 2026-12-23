use super::history_diff::{apply_display_opts, truncate_chars, COMMIT_DIFF_MAX_CHARS};
use super::*;

/// 构造两个 tree-ish(分支、提交、Tag 均可)之间的有向 diff:left 为旧版本,right 为新版本。
fn compare_diff<'r>(
    repo: &'r Repository,
    left: &str,
    right: &str,
    configure: impl FnOnce(&mut DiffOptions),
) -> AppResult<git2::Diff<'r>> {
    let left = left.trim();
    let right = right.trim();
    if left.is_empty() || right.is_empty() {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    let old_tree = repo
        .revparse_single(left)
        .and_then(|object| object.peel_to_tree())
        .map_err(git_err)?;
    let new_tree = repo
        .revparse_single(right)
        .and_then(|object| object.peel_to_tree())
        .map_err(git_err)?;
    let mut opts = DiffOptions::new();
    opts.include_typechange(true);
    configure(&mut opts);
    let mut diff = repo
        .diff_tree_to_tree(Some(&old_tree), Some(&new_tree), Some(&mut opts))
        .map_err(git_err)?;
    diff.find_similar(Some(&mut DiffFindOptions::new().renames(true)))
        .map_err(git_err)?;
    Ok(diff)
}

/// 两个 tree-ish 间的文件清单;路径、状态和增删行数与提交详情一致。
#[tauri::command]
pub async fn git_compare_files(
    path: String,
    left: String,
    right: String,
) -> AppResult<Vec<GitCommitFile>> {
    run_blocking(move || compare_files_blocking(&path, &left, &right)).await
}

pub(super) fn compare_files_blocking(
    path: &str,
    left: &str,
    right: &str,
) -> AppResult<Vec<GitCommitFile>> {
    let Some(repo) = open_repo(path)? else {
        return Err(not_a_repo());
    };
    let diff = compare_diff(&repo, left, right, |_| {})?;
    let mut files = Vec::new();
    for (index, delta) in diff.deltas().enumerate() {
        let status = match delta.status() {
            Delta::Added => 'A',
            Delta::Copied => 'C',
            Delta::Deleted => 'D',
            Delta::Modified => 'M',
            Delta::Renamed => 'R',
            Delta::Typechange => 'T',
            _ => continue,
        };
        let file_path = delta
            .new_file()
            .path()
            .map(|path| crate::path_util::to_forward_slash_str(&path.to_string_lossy()))
            .unwrap_or_default();
        if file_path.is_empty() {
            continue;
        }
        let old_path = if matches!(status, 'R' | 'C') {
            delta
                .old_file()
                .path()
                .map(|path| crate::path_util::to_forward_slash_str(&path.to_string_lossy()))
        } else {
            None
        };
        // 与提交详情一致:先加载 patch 再判断二进制标志;纯模式变化记 0/0。
        let patch = Patch::from_diff(&diff, index).ok().flatten();
        let is_binary = diff
            .get_delta(index)
            .map(|delta| delta.flags().is_binary())
            .unwrap_or(false);
        let (additions, deletions) = if is_binary {
            (None, None)
        } else {
            match patch {
                None => (Some(0), Some(0)),
                Some(patch) => patch
                    .line_stats()
                    .ok()
                    .map(|(_, added, deleted)| (Some(added as u32), Some(deleted as u32)))
                    .unwrap_or((None, None)),
            }
        };
        files.push(GitCommitFile {
            path: file_path,
            old_path,
            status: status.to_string(),
            additions,
            deletions,
        });
    }
    Ok(files)
}

/// 单个文件的有向 diff。重命名同时传入新旧 pathspec;输出直接供 DiffViewer 使用。
#[tauri::command]
pub async fn git_compare_file_diff(
    path: String,
    left: String,
    right: String,
    file_path: String,
    old_path: Option<String>,
    ignore_ws: Option<String>,
) -> AppResult<GitCommitFileDiff> {
    run_blocking(move || {
        compare_file_diff_blocking(
            &path,
            &left,
            &right,
            &file_path,
            old_path.as_deref(),
            ignore_ws.as_deref(),
        )
    })
    .await
}

pub(super) fn compare_file_diff_blocking(
    path: &str,
    left: &str,
    right: &str,
    file_path: &str,
    old_path: Option<&str>,
    ignore_ws: Option<&str>,
) -> AppResult<GitCommitFileDiff> {
    let Some(repo) = open_repo(path)? else {
        return Err(not_a_repo());
    };
    let diff = compare_diff(&repo, left, right, |opts| {
        // 文件名按字面匹配:防止 a[1].txt / star*.txt 等被当作 glob 命中其他文件。
        opts.disable_pathspec_match(true);
        opts.pathspec(file_path);
        if let Some(old_path) = old_path {
            opts.pathspec(old_path);
        }
        apply_display_opts(opts, ignore_ws);
    })?;
    let mut text = String::new();
    for (index, _) in diff.deltas().enumerate() {
        if let Ok(Some(mut patch)) = Patch::from_diff(&diff, index) {
            if let Ok(buf) = patch.to_buf() {
                text.push_str(&String::from_utf8_lossy(&buf));
            }
        }
    }
    let (diff, truncated) = truncate_chars(&text, COMMIT_DIFF_MAX_CHARS);
    Ok(GitCommitFileDiff { diff, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-compare-{tag}-{}-{}",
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

    fn repo(tag: &str) -> PathBuf {
        let dir = temp_dir(tag);
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "test"]);
        fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-m", "initial"]);
        dir
    }

    #[test]
    fn compares_branch_and_commit_in_both_directions() {
        let dir = repo("direction");
        git(&dir, &["checkout", "-b", "feature"]);
        fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(dir.join("feature.txt"), "feature\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-m", "feature"]);
        let feature = {
            let output = git_command(dir.to_str().unwrap())
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        };
        let path = dir.to_str().unwrap();

        let files = compare_files_blocking(path, "main", "feature").unwrap();
        assert_eq!(files.len(), 2);
        assert!(files
            .iter()
            .any(|file| file.path == "a.txt" && file.status == "M"));
        assert!(files
            .iter()
            .any(|file| file.path == "feature.txt" && file.status == "A"));
        let by_hash = compare_files_blocking(path, "main", &feature).unwrap();
        assert_eq!(format!("{by_hash:?}"), format!("{files:?}"));

        let reverse = compare_files_blocking(path, "feature", "main").unwrap();
        assert!(reverse
            .iter()
            .any(|file| file.path == "feature.txt" && file.status == "D"));
        let diff =
            compare_file_diff_blocking(path, "main", "feature", "a.txt", None, None).unwrap();
        assert!(diff.diff.contains("+two"));
        assert!(!diff.truncated);
        assert!(compare_files_blocking(path, "feature", "feature")
            .unwrap()
            .is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn accepts_annotated_tags_and_detects_renames() {
        let dir = repo("tag-rename");
        git(&dir, &["tag", "-a", "v1", "-m", "version 1"]);
        git(&dir, &["mv", "a.txt", "renamed.txt"]);
        git(&dir, &["commit", "-m", "rename"]);
        let path = dir.to_str().unwrap();

        let files = compare_files_blocking(path, "v1", "HEAD").unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, "R");
        assert_eq!(files[0].old_path.as_deref(), Some("a.txt"));
        assert_eq!(files[0].path, "renamed.txt");
        let diff =
            compare_file_diff_blocking(path, "v1", "HEAD", "renamed.txt", Some("a.txt"), None)
                .unwrap();
        assert!(diff.diff.contains("rename from a.txt"));
        assert!(diff.diff.contains("rename to renamed.txt"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn honors_ignore_whitespace_for_single_file() {
        let dir = repo("whitespace");
        fs::write(dir.join("a.txt"), "one  \n").unwrap();
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-m", "whitespace"]);
        let path = dir.to_str().unwrap();

        let normal =
            compare_file_diff_blocking(path, "HEAD~1", "HEAD", "a.txt", None, None).unwrap();
        assert!(!normal.diff.is_empty());
        let ignored =
            compare_file_diff_blocking(path, "HEAD~1", "HEAD", "a.txt", None, Some("all")).unwrap();
        assert!(ignored.diff.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_file_diff_treats_glob_characters_literally() {
        let dir = repo("literal-pathspec");
        // Windows 文件名不允许 * 和 ?,跨平台主断言用合法的 [] 通配语法,
        // 星号与问号变体仅在非 Windows 平台补充覆盖。
        #[cfg(windows)]
        let pairs = [("a[1].txt", "a1.txt")];
        #[cfg(not(windows))]
        let pairs = [
            ("a[1].txt", "a1.txt"),
            ("star*.txt", "starX.txt"),
            ("what?.txt", "whatX.txt"),
        ];
        for (index, (literal, wildcard_match)) in pairs.iter().enumerate() {
            fs::write(dir.join(literal), format!("literal-old-{index}\n")).unwrap();
            fs::write(dir.join(wildcard_match), format!("wildcard-old-{index}\n")).unwrap();
        }
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-m", "add literal and wildcard names"]);
        for (index, (literal, wildcard_match)) in pairs.iter().enumerate() {
            fs::write(dir.join(literal), format!("literal-new-{index}\n")).unwrap();
            fs::write(dir.join(wildcard_match), format!("wildcard-new-{index}\n")).unwrap();
        }
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-m", "edit literal and wildcard names"]);
        let path = dir.to_str().unwrap();

        for (index, (literal, _)) in pairs.iter().enumerate() {
            let diff =
                compare_file_diff_blocking(path, "HEAD~1", "HEAD", literal, None, None).unwrap();
            assert!(
                diff.diff.contains(&format!("+literal-new-{index}")),
                "missing literal change for {literal}: {}",
                diff.diff
            );
            assert!(
                !diff.diff.contains(&format!("+wildcard-new-{index}")),
                "matched wildcard distractor for {literal}: {}",
                diff.diff
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_missing_and_unknown_refs() {
        let dir = repo("invalid");
        let path = dir.to_str().unwrap();
        for (left, right) in [("", "HEAD"), ("HEAD", " "), ("missing-ref", "HEAD")] {
            assert!(
                compare_files_blocking(path, left, right).is_err(),
                "{left:?} -> {right:?}"
            );
        }
        assert!(
            compare_file_diff_blocking(path, "HEAD", "missing-ref", "a.txt", None, None).is_err()
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
