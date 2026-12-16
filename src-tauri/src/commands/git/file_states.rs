use super::*;

/// 文件浏览器只需要两列状态，不为每个文件构造补丁或统计行数。
#[derive(Debug, Serialize)]
pub struct GitFileState {
    pub path: String,
    pub old_path: Option<String>,
    pub index: Option<char>,
    pub worktree: Option<char>,
    pub conflicted: bool,
}

fn delta_code(delta: Delta) -> Option<char> {
    match delta {
        Delta::Added => Some('A'),
        Delta::Untracked => Some('?'),
        Delta::Deleted => Some('D'),
        Delta::Modified => Some('M'),
        Delta::Renamed => Some('R'),
        Delta::Typechange => Some('T'),
        _ => None,
    }
}

#[derive(Serialize)]
pub struct GitChangeSet {
    pub files: Vec<GitFileState>,
    pub operation: Option<&'static str>,
}

fn integration(repo: &Repository) -> Option<&'static str> {
    use git2::RepositoryState::*;
    match repo.state() {
        Merge => Some("merge"),
        Rebase | RebaseMerge | RebaseInteractive => Some("rebase"),
        _ => None,
    }
}

#[tauri::command]
pub async fn git_file_states(path: String) -> AppResult<Option<GitChangeSet>> {
    run_blocking(move || file_states_blocking(&path)).await
}

pub(super) fn file_states_blocking(path: &str) -> AppResult<Option<GitChangeSet>> {
    let Some(repo) = open_repo(path)? else {
        return Ok(None);
    };
    // 项目可登记为仓库子目录，不能把仓库相对路径当作子目录内路径执行写操作。
    let Some(root) = repo.workdir() else {
        return Ok(None);
    };
    if root.canonicalize()? != Path::new(path).canonicalize()? {
        return Ok(None);
    }
    let mut options = StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(false)
        .renames_head_to_index(true);
    let entries = repo.statuses(Some(&mut options)).map_err(git_err)?;
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries.iter() {
        let staged = entry.head_to_index();
        let unstaged = entry.index_to_workdir();
        let Some(name) = unstaged
            .as_ref()
            .or(staged.as_ref())
            .and_then(|d| d.new_file().path())
            .and_then(Path::to_str)
        else {
            continue;
        };
        if name.ends_with('/')
            || name.contains('\\')
            || staged.iter().chain(unstaged.iter()).any(|d| {
                d.new_file().mode() == git2::FileMode::Commit
                    || d.old_file().mode() == git2::FileMode::Commit
            })
        {
            continue;
        }
        let index = staged.as_ref().and_then(|d| delta_code(d.status()));
        let worktree = unstaged.as_ref().and_then(|d| delta_code(d.status()));
        let conflicted = entry.status().contains(Git2Status::CONFLICTED);
        if index.is_none() && worktree.is_none() && !conflicted {
            continue;
        }
        let old_path = staged
            .as_ref()
            .filter(|d| d.status() == Delta::Renamed)
            .and_then(|d| d.old_file().path())
            .and_then(Path::to_str)
            .map(crate::path_util::forward_separators);
        files.push(GitFileState {
            path: crate::path_util::forward_separators(name),
            old_path,
            index,
            worktree,
            conflicted,
        });
    }
    Ok(Some(GitChangeSet {
        files,
        operation: integration(&repo),
    }))
}

/// 使用 Git 生成的提交说明继续，不自动暂存工作区，也不打开阻塞 GUI 的编辑器。
#[tauri::command]
pub async fn git_integration_continue(
    app: AppHandle,
    path: String,
    operation: String,
) -> AppResult<GitStatus> {
    let root = path.clone();
    let status = run_blocking(move || continue_blocking(&root, &operation)).await?;
    publish_write_status(&app, &path, &status, "integration_continue", true);
    Ok(status)
}

pub(super) fn continue_blocking(path: &str, operation: &str) -> AppResult<GitStatus> {
    let repo = open_repo(path)?.ok_or_else(not_a_repo)?;
    if integration(&repo) != Some(operation) || repo.index().map_err(git_err)?.has_conflicts() {
        return Err(AppError::coded(ErrorCode::GitLocalChangesConflict, ""));
    }
    run_git(path, &["-c", "core.editor=true", operation, "--continue"])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}
