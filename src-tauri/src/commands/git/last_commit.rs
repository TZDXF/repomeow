use super::*;

/// 所有操作共用的阻止原因。根提交只阻止撤销,未暂存更改只阻止追加,
/// 因此这两个原因不进此枚举,由具体操作单独判断。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitLastCommitBlockReason {
    NoCommit,
    DetachedHead,
    OperationInProgress,
    UnresolvedConflicts,
    MergeCommit,
    ShallowRepository,
    Pushed,
    NoUpstream,
    Diverged,
}

impl GitLastCommitBlockReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::NoCommit => "no_commit",
            Self::DetachedHead => "detached_head",
            Self::OperationInProgress => "operation_in_progress",
            Self::UnresolvedConflicts => "unresolved_conflicts",
            Self::MergeCommit => "merge_commit",
            Self::ShallowRepository => "shallow_repository",
            Self::Pushed => "pushed",
            Self::NoUpstream => "no_upstream",
            Self::Diverged => "diverged",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GitLastCommitSnapshot {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
    /// 完整提交信息,保留正文与换行,供重述编辑器使用。
    pub message: String,
    pub parent_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitLastCommitInfo {
    /// 无提交仓库返回 None,而不是把正常的空仓库状态当成命令错误。
    pub commit: Option<GitLastCommitSnapshot>,
    pub block_reason: Option<GitLastCommitBlockReason>,
    pub upstream: Option<String>,
    /// 追加只接受已经暂存的内容,不自动 add 工作区或未跟踪文件。
    pub has_staged_changes: bool,
}

#[derive(Debug, Clone, Copy)]
enum LastCommitOperation {
    Undo,
    Reword,
    Amend,
}

/// 给独立弹窗识别的稳定技术标记;不新增共享 ErrorCode。
/// 前端从 SerializedAppError.message 读取并映射到自己的 locale。
fn last_commit_blocked(reason: &str) -> AppError {
    AppError::coded(
        ErrorCode::GitCommandFailed,
        format!("last_commit_blocked:{reason}"),
    )
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn repository_has_head(path: &str) -> AppResult<bool> {
    // 先区分非仓库与 unborn HEAD;后者是有效的空仓库检查状态。
    run_git(path, &["rev-parse", "--is-inside-work-tree"])?;
    let output = git_command(path)
        .args(["rev-parse", "--verify", "HEAD^{commit}"])
        .output()?;
    Ok(output.status.success())
}

fn upstream_of_head(path: &str) -> AppResult<Option<String>> {
    let output = git_command(path)
        .args([
            "rev-parse",
            "--symbolic-full-name",
            "--verify",
            "@{upstream}",
        ])
        .output()?;
    if !output.status.success() {
        return Ok(None);
    }
    let full_name = stdout_text(&output);
    // 本地分支也能被配置成 upstream,但它不能证明远端推送状态。
    Ok(full_name.strip_prefix("refs/remotes/").map(str::to_string))
}

fn remote_contains(path: &str, oid: &str) -> AppResult<bool> {
    let output = run_git(
        path,
        &[
            "for-each-ref",
            "--contains",
            oid,
            "--format=%(refname)",
            "refs/remotes",
        ],
    )?;
    Ok(!stdout_text(&output).is_empty())
}

fn has_any_remote(path: &str) -> AppResult<bool> {
    Ok(!stdout_text(&run_git(path, &["remote"])?).is_empty())
}

fn has_unresolved_conflicts(path: &str) -> AppResult<bool> {
    Ok(!stdout_text(&run_git(path, &["ls-files", "-u"])?).is_empty())
}

fn has_staged_changes(path: &str) -> AppResult<bool> {
    let output = git_command(path)
        .args(["diff", "--cached", "--quiet", "HEAD", "--"])
        .output()?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            stdout_text(&output),
        )),
    }
}

fn snapshot(path: &str) -> AppResult<GitLastCommitSnapshot> {
    // NUL 分隔避免提交正文中的换行破坏解析;Git 提交信息不允许 NUL。
    let output = run_git(
        path,
        &["show", "-s", "--format=%H%x00%h%x00%s%x00%B", "HEAD"],
    )?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.splitn(4, '\0');
    let oid = fields.next().unwrap_or_default().trim().to_string();
    let short_oid = fields.next().unwrap_or_default().trim().to_string();
    let subject = fields.next().unwrap_or_default().trim().to_string();
    let message = fields.next().unwrap_or_default().trim().to_string();
    if oid.is_empty() || fields.next().is_some() {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "last_commit_info_parse_failed",
        ));
    }

    let parents = stdout_text(&run_git(
        path,
        &["rev-list", "--parents", "-n", "1", "HEAD"],
    )?);
    let parent_count = parents.split_whitespace().count().saturating_sub(1);
    Ok(GitLastCommitSnapshot {
        oid,
        short_oid,
        subject,
        message,
        parent_count,
    })
}

pub(crate) fn last_commit_info_blocking(path: &str) -> AppResult<GitLastCommitInfo> {
    if !repository_has_head(path)? {
        return Ok(GitLastCommitInfo {
            commit: None,
            block_reason: Some(GitLastCommitBlockReason::NoCommit),
            upstream: None,
            has_staged_changes: false,
        });
    }

    let commit = snapshot(path)?;
    let upstream = upstream_of_head(path)?;
    let has_staged_changes = has_staged_changes(path)?;
    let repository = Repository::open(path)
        .map_err(|e| AppError::coded(ErrorCode::GitCommandFailed, e.to_string()))?;
    let detached = git_command(path)
        .args(["symbolic-ref", "--quiet", "HEAD"])
        .output()?
        .status
        .code()
        != Some(0);

    let block_reason = if repository.state() != git2::RepositoryState::Clean {
        Some(GitLastCommitBlockReason::OperationInProgress)
    } else if detached {
        Some(GitLastCommitBlockReason::DetachedHead)
    } else if has_unresolved_conflicts(path)? {
        Some(GitLastCommitBlockReason::UnresolvedConflicts)
    } else if commit.parent_count > 1 {
        Some(GitLastCommitBlockReason::MergeCommit)
    } else if repository.is_shallow() {
        // 浅克隆边界提交的真实父提交不可见,不能把它误当根提交或改写。
        Some(GitLastCommitBlockReason::ShallowRepository)
    } else if remote_contains(path, &commit.oid)? {
        Some(GitLastCommitBlockReason::Pushed)
    } else if upstream.is_none() && has_any_remote(path)? {
        // 有远端却没有上游时,本地 remote-tracking refs 不能完整回答“是否推过”。
        Some(GitLastCommitBlockReason::NoUpstream)
    } else if let Some(upstream_name) = upstream.as_deref() {
        let counts = stdout_text(&run_git(
            path,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("HEAD...{upstream_name}"),
            ],
        )?);
        let behind = counts
            .split_whitespace()
            .nth(1)
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(1);
        (behind > 0).then_some(GitLastCommitBlockReason::Diverged)
    } else {
        None
    };

    Ok(GitLastCommitInfo {
        commit: Some(commit),
        block_reason,
        upstream,
        has_staged_changes,
    })
}

fn ensure_operation_allowed(
    info: &GitLastCommitInfo,
    expected_oid: &str,
    operation: LastCommitOperation,
) -> AppResult<()> {
    if let Some(reason) = info.block_reason {
        return Err(last_commit_blocked(reason.as_str()));
    }
    let commit = info
        .commit
        .as_ref()
        .ok_or_else(|| last_commit_blocked("no_commit"))?;
    if commit.oid != expected_oid {
        return Err(last_commit_blocked("head_changed"));
    }
    match operation {
        LastCommitOperation::Undo if commit.parent_count == 0 => {
            Err(last_commit_blocked("root_commit"))
        }
        LastCommitOperation::Amend if !info.has_staged_changes => {
            Err(last_commit_blocked("no_staged_changes"))
        }
        _ => Ok(()),
    }
}

fn finish_write(path: &str) -> AppResult<GitStatus> {
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

#[tauri::command]
pub async fn git_last_commit_info(path: String) -> AppResult<GitLastCommitInfo> {
    run_blocking(move || last_commit_info_blocking(&path)).await
}

pub(crate) fn undo_last_commit_blocking(path: &str, expected_oid: &str) -> AppResult<()> {
    let info = last_commit_info_blocking(path)?;
    ensure_operation_allowed(&info, expected_oid, LastCommitOperation::Undo)?;
    let commit = info.commit.as_ref().expect("allowed info has a commit");
    let parent = stdout_text(&run_git(path, &["rev-parse", &format!("{}^", commit.oid)])?);
    // soft 只移动 HEAD:提交内容进入索引,原有索引(含部分暂存)与工作区不变;
    // 未跟踪文件同样不受 reset 影响。
    run_git(path, &["reset", "--soft", &parent])?;
    Ok(())
}

pub(crate) fn reword_last_commit_blocking(
    path: &str,
    expected_oid: &str,
    message: &str,
) -> AppResult<()> {
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::coded(ErrorCode::GitCommitMessageRequired, ""));
    }
    let info = last_commit_info_blocking(path)?;
    ensure_operation_allowed(&info, expected_oid, LastCommitOperation::Reword)?;
    // --only 在没有 pathspec 的 amend 中表示只改提交信息,不带入已暂存更改。
    run_git(path, &["commit", "--amend", "--only", "-m", message])?;
    Ok(())
}

pub(crate) fn amend_last_commit_blocking(path: &str, expected_oid: &str) -> AppResult<()> {
    let info = last_commit_info_blocking(path)?;
    ensure_operation_allowed(&info, expected_oid, LastCommitOperation::Amend)?;
    // 只追加索引内容;不自动暂存未暂存或未跟踪文件,也不改提交信息。
    run_git(path, &["commit", "--amend", "--no-edit"])?;
    Ok(())
}

#[tauri::command]
pub async fn git_undo_last_commit(
    app: AppHandle,
    path: String,
    expected_oid: String,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || {
        undo_last_commit_blocking(&path, &expected_oid)?;
        finish_write(&path)
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "undo_last_commit", true);
    Ok(status)
}

#[tauri::command]
pub async fn git_reword_last_commit(
    app: AppHandle,
    path: String,
    expected_oid: String,
    message: String,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || {
        reword_last_commit_blocking(&path, &expected_oid, &message)?;
        finish_write(&path)
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "reword_last_commit", true);
    Ok(status)
}

#[tauri::command]
pub async fn git_amend_last_commit(
    app: AppHandle,
    path: String,
    expected_oid: String,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || {
        amend_last_commit_blocking(&path, &expected_oid)?;
        finish_write(&path)
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "amend_last_commit", true);
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-last-commit-test-{tag}-{}-{}",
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
            "git {args:?} 失败: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(dir: &Path) {
        git(dir, &["init", "-b", "main"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "test"]);
    }

    fn rev_parse(dir: &Path, rev: &str) -> String {
        stdout_text(&run_git(dir.to_str().unwrap(), &["rev-parse", rev]).unwrap())
    }

    fn clone_with_config(tag: &str, origin: &Path) -> PathBuf {
        let dir = temp_dir(tag);
        git(&dir, &["clone", origin.to_str().unwrap(), "."]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "test"]);
        dir
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) {
        fs::write(dir.join(name), content).unwrap();
        git(dir, &["add", name]);
        git(dir, &["commit", "-m", message]);
    }

    fn assert_blocked<T: std::fmt::Debug>(result: AppResult<T>, reason: &str) {
        let error = result.unwrap_err();
        assert!(error.is_code(ErrorCode::GitCommandFailed));
        assert_eq!(
            error.to_string(),
            format!("code=GitCommandFailed message=last_commit_blocked:{reason}")
        );
    }

    #[test]
    fn undo_keeps_commit_and_preexisting_changes_in_worktree() {
        let dir = temp_dir("last-commit-undo");
        init_repo(&dir);
        commit_file(&dir, "a.txt", "one", "first");
        commit_file(&dir, "a.txt", "two", "second");
        let first = rev_parse(&dir, "HEAD^");
        fs::write(dir.join("a.txt"), "three").unwrap();
        fs::write(dir.join("new.txt"), "new").unwrap();
        git(&dir, &["add", "new.txt"]);
        let index_before = rev_parse(&dir, ":a.txt");

        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(info.block_reason, None);
        assert!(info.has_staged_changes);
        let oid = info.commit.unwrap().oid;
        undo_last_commit_blocking(dir.to_str().unwrap(), &oid).unwrap();

        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(info.block_reason, None);
        assert_eq!(rev_parse(&dir, "HEAD"), first);
        assert_eq!(rev_parse(&dir, ":a.txt"), index_before);
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "three");
        assert_eq!(fs::read_to_string(dir.join("new.txt")).unwrap(), "new");
        let status = stdout_text(&run_git(dir.to_str().unwrap(), &["status", "--short"]).unwrap());
        assert!(status.contains("MM a.txt"), "{status}");
        assert!(status.contains("A  new.txt"), "{status}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reword_excludes_staged_changes_and_preserves_tree() {
        let dir = temp_dir("last-commit-reword");
        init_repo(&dir);
        commit_file(&dir, "a.txt", "one", "first");
        commit_file(&dir, "a.txt", "two", "old subject\n\nold body");
        let tree = rev_parse(&dir, "HEAD^{tree}");
        fs::write(dir.join("a.txt"), "staged").unwrap();
        git(&dir, &["add", "a.txt"]);

        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        let oid = info.commit.as_ref().unwrap().oid.clone();
        reword_last_commit_blocking(dir.to_str().unwrap(), &oid, "new subject\n\nnew body")
            .unwrap();

        assert_ne!(rev_parse(&dir, "HEAD"), oid);
        assert_eq!(rev_parse(&dir, "HEAD^{tree}"), tree);
        assert_eq!(
            stdout_text(&run_git(dir.to_str().unwrap(), &["log", "-1", "--format=%B"]).unwrap()),
            "new subject\n\nnew body"
        );
        assert!(
            last_commit_info_blocking(dir.to_str().unwrap())
                .unwrap()
                .has_staged_changes
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn amend_adds_only_staged_changes_and_keeps_message() {
        let dir = temp_dir("last-commit-amend-clean");
        init_repo(&dir);
        commit_file(&dir, "a.txt", "one", "keep message");
        fs::write(dir.join("a.txt"), "staged").unwrap();
        fs::write(dir.join("b.txt"), "unstaged").unwrap();
        fs::write(dir.join("c.txt"), "untracked").unwrap();
        git(&dir, &["add", "a.txt"]);
        let old = rev_parse(&dir, "HEAD");
        amend_last_commit_blocking(dir.to_str().unwrap(), &old).unwrap();

        assert_ne!(rev_parse(&dir, "HEAD"), old);
        assert_eq!(rev_parse(&dir, "HEAD:a.txt"), rev_parse(&dir, ":a.txt"));
        assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "unstaged");
        assert!(fs::metadata(dir.join("c.txt")).is_ok());
        assert_eq!(
            stdout_text(&run_git(dir.to_str().unwrap(), &["log", "-1", "--format=%B"]).unwrap()),
            "keep message"
        );
        assert!(
            !last_commit_info_blocking(dir.to_str().unwrap())
                .unwrap()
                .has_staged_changes
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn root_commit_only_blocks_undo() {
        let dir = temp_dir("last-commit-root");
        init_repo(&dir);
        commit_file(&dir, "a.txt", "one", "root");
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        let oid = info.commit.as_ref().unwrap().oid.clone();
        assert_blocked(
            ensure_operation_allowed(&info, &oid, LastCommitOperation::Undo),
            "root_commit",
        );
        assert_blocked(
            ensure_operation_allowed(&info, &oid, LastCommitOperation::Amend),
            "no_staged_changes",
        );
        ensure_operation_allowed(&info, &oid, LastCommitOperation::Reword).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pushed_diverged_and_unknown_upstream_are_blocked() {
        let origin = temp_dir("last-commit-origin");
        git(&origin, &["init", "--bare", "-b", "main"]);
        let dir = clone_with_config("last-commit-pushed", &origin);
        commit_file(&dir, "a.txt", "one", "first");
        git(&dir, &["push", "-u", "origin", "main"]);
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(info.block_reason, Some(GitLastCommitBlockReason::Pushed));

        commit_file(&dir, "a.txt", "two", "local");
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(info.block_reason, None);

        // 制造 upstream 新增提交,形成 ahead=1/behind=1。
        let other = clone_with_config("last-commit-other", &origin);
        commit_file(&other, "remote.txt", "remote", "remote");
        git(&other, &["push", "origin", "main"]);
        git(&dir, &["fetch", "origin"]);
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(info.block_reason, Some(GitLastCommitBlockReason::Diverged));

        git(&dir, &["branch", "--unset-upstream"]);
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(
            info.block_reason,
            Some(GitLastCommitBlockReason::NoUpstream)
        );
        fs::remove_dir_all(origin).unwrap();
        fs::remove_dir_all(other).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn detached_head_and_in_progress_operation_are_blocked() {
        let dir = temp_dir("last-commit-special");
        init_repo(&dir);
        commit_file(&dir, "a.txt", "one", "first");
        commit_file(&dir, "a.txt", "two", "second");
        git(&dir, &["checkout", "--detach", "HEAD"]);
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(
            info.block_reason,
            Some(GitLastCommitBlockReason::DetachedHead)
        );
        git(&dir, &["checkout", "main"]);

        // CHERRY_PICK_HEAD 是 Git 自身的状态依据;写入它可模拟进行中的拣选。
        let git_dir = dir.join(".git");
        fs::write(git_dir.join("CHERRY_PICK_HEAD"), rev_parse(&dir, "HEAD")).unwrap();
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_eq!(
            info.block_reason,
            Some(GitLastCommitBlockReason::OperationInProgress)
        );
        fs::remove_file(git_dir.join("CHERRY_PICK_HEAD")).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_commit_and_head_change_are_protected() {
        let dir = temp_dir("last-commit-empty");
        init_repo(&dir);
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert!(info.commit.is_none());
        assert_eq!(info.block_reason, Some(GitLastCommitBlockReason::NoCommit));

        commit_file(&dir, "a.txt", "one", "first");
        let info = last_commit_info_blocking(dir.to_str().unwrap()).unwrap();
        assert_blocked(
            ensure_operation_allowed(&info, "not-current-head", LastCommitOperation::Reword),
            "head_changed",
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
