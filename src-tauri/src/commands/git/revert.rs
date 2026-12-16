use super::*;

/// 仅还原当前分支历史中的普通提交，不重写历史、不自动推送。
#[tauri::command]
pub async fn git_revert_commit(
    app: AppHandle,
    path: String,
    hash: String,
    branch: String,
) -> AppResult<GitStatus> {
    let root = path.clone();
    let state = run_blocking(move || revert_blocking(&root, &hash, &branch)).await?;
    publish_write_status(&app, &path, &state, "revert", true);
    Ok(state)
}

pub(super) fn revert_blocking(path: &str, hash: &str, branch: &str) -> AppResult<GitStatus> {
    let repo = open_repo(path)?.ok_or_else(not_a_repo)?;
    let head = repo.head().map_err(git_err)?;
    if !head.is_branch()
        || head.shorthand().ok() != Some(branch)
        || repo.state() != git2::RepositoryState::Clean
        || !repo.statuses(None).map_err(git_err)?.is_empty()
    {
        return Err(git_err(
            "Revert requires a clean worktree on the selected branch",
        ));
    }
    let current = head.peel_to_commit().map_err(git_err)?;
    let commit = repo
        .find_commit(git2::Oid::from_str(hash).map_err(git_err)?)
        .map_err(git_err)?;
    if commit.parent_count() != 1
        || (current.id() != commit.id()
            && !repo
                .graph_descendant_of(current.id(), commit.id())
                .map_err(git_err)?)
    {
        return Err(git_err("Choose a non-merge commit on the current branch"));
    }
    // 先在内存预演，避免将用户留在未解决冲突的工作区。
    let plan = repo
        .revert_commit(&commit, &current, 0, None)
        .map_err(git_err)?;
    if plan.has_conflicts()
        || repo
            .diff_tree_to_index(Some(&current.tree().map_err(git_err)?), Some(&plan), None)
            .map_err(git_err)?
            .deltas()
            .len()
            == 0
    {
        return Err(git_err("Revert would conflict or produce no changes"));
    }
    run_git(path, &["revert", "--no-edit", &commit.id().to_string()])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}
