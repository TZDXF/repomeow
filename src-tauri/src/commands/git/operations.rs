use super::*;

/// 在项目目录初始化 git 仓库,返回最新状态。
/// branch 为初始分支名(空回退 main);`git init -b` 需要 git 2.28+,
/// 旧版本回退到不带 -b 的 init 后用 `checkout -b` 改名未出生分支。
/// remote_url 非空时将其绑定为 origin,重复调用时:
/// - origin 已存在 → `git remote set-url` 覆盖(原 `add` 第二次会失败)
/// - 不存在 → `git remote add`
/// 让"绑定仓库 → 改仓库地址"这种二次操作不会因 git 拒绝而抛错
#[tauri::command]
pub async fn git_init(
    app: AppHandle,
    path: String,
    branch: String,
    remote_url: Option<String>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || {
        let branch = {
            let b = branch.trim();
            if b.is_empty() {
                "main"
            } else {
                b
            }
        };
        if branch.starts_with('-') {
            return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
        }
        if let Err(e) = run_git(&path, &["init", "-b", branch]) {
            let msg = e.to_string();
            if msg.contains("unknown switch") || msg.contains("unrecognized option") {
                run_git(&path, &["init"])?;
                run_git(&path, &["checkout", "-b", branch])?;
            } else {
                return Err(e);
            }
        }
        if let Some(url) = remote_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            if url.starts_with('-') {
                return Err(AppError::coded(ErrorCode::GitCloneUrlRequired, ""));
            }
            validate_clone_url(url)?;
            // 先查 origin 是否存在:已存在走 set-url,不存在走 add,保证幂等
            if run_git(&path, &["remote", "get-url", "origin"]).is_ok() {
                run_git(&path, &["remote", "set-url", "origin", url])?;
            } else {
                run_git(&path, &["remote", "add", "origin", url])?;
            }
        }
        let st = status(&path)?;
        cache_status(&path, &st);
        Ok(st)
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "init", true);
    Ok(status)
}

/// 切换分支;create 为 true 时创建并切换(`git checkout -b`),
/// start_point 非空时以其为基点创建(可为本地分支或 origin/xxx 形式的远程分支)。
/// remote 为 true 时 branch 形如 "origin/feature":本地已有同名分支则直接切换,
/// 否则创建跟踪分支(`git checkout -b feature --track origin/feature`)
#[tauri::command]
pub async fn git_checkout(
    app: AppHandle,
    path: String,
    branch: String,
    create: bool,
    remote: bool,
    start_point: Option<String>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let pre_path = path.clone();
    let (branch_before, head_before) = run_blocking(move || {
        Ok((
            current_branch(&pre_path),
            status_monitor::head_sha(&pre_path),
        ))
    })
    .await
    .unwrap_or((None, None));
    let status = run_blocking(move || {
        checkout_blocking(&path, &branch, create, remote, start_point.as_deref())
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "checkout", true);
    let branch_after = status.branch.clone();
    if branch_switched(&branch_before, &branch_after) {
        let diff_path = event_path.clone();
        let old_for_diff = head_before.clone();
        let (head_after, changed_files) = run_blocking(move || {
            let head_after = status_monitor::head_sha(&diff_path);
            let changed = match (old_for_diff.as_deref(), head_after.as_deref()) {
                (Some(old), Some(new)) if old != new => {
                    changed_files_between(&diff_path, Some(old), new)
                }
                _ => Vec::new(),
            };
            Ok((head_after, changed))
        })
        .await
        .unwrap_or((None, Vec::new()));
        let mut ctx = crate::commands::hook::runner::build_trigger_context(
            &app,
            &event_path,
            "branch_switch",
            "manual",
        );
        ctx.work_dir = Some(crate::path_util::clean_str(&event_path));
        ctx.branch = branch_after;
        ctx.old_head = head_before;
        ctx.new_head = head_after;
        ctx.changed_files = changed_files;
        crate::commands::hook::runner::spawn_stage_hooks_with_context(&app, ctx);
    }
    Ok(status)
}

pub(super) fn checkout_blocking(
    path: &str,
    branch: &str,
    create: bool,
    remote: bool,
    start_point: Option<&str>,
) -> AppResult<GitStatus> {
    let branch = branch.trim();
    if branch.is_empty()
        || branch.starts_with('-')
        || start_point
            .map(str::trim)
            .is_some_and(|s| s.starts_with('-'))
    {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    if create {
        match start_point.map(str::trim).filter(|s| !s.is_empty()) {
            Some(base) => run_git(path, &["checkout", "-b", branch, base])?,
            None => run_git(path, &["checkout", "-b", branch])?,
        };
    } else if remote {
        let short = branch.split_once('/').map(|(_, s)| s).unwrap_or(branch);
        if local_branch_names(path)?.iter().any(|b| b == short) {
            run_git(path, &["checkout", short])?;
        } else {
            run_git(path, &["checkout", "-b", short, "--track", branch])?;
        }
    } else {
        run_git(path, &["checkout", branch])?;
    }
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

/// 提交更改,返回最新状态。
/// 判断未跟踪条目是否为嵌套 git 仓库:
/// git 对含 .git 的未跟踪目录只列目录本身(以 / 结尾);.git 可能是目录或 worktree gitfile
pub(super) fn is_nested_repo(path: &str, entry: &str) -> bool {
    entry.ends_with('/')
        && Path::new(path)
            .join(entry.trim_end_matches('/'))
            .join(".git")
            .exists()
}

/// 在当前调用内缓存已确认的嵌套仓库目录。
/// 仅缓存命中项,避免重复检查同一目录的 `.git` 路径。
pub(super) fn is_nested_repo_cached(
    path: &str,
    entry: &str,
    cache: &mut std::collections::HashSet<String>,
) -> bool {
    if cache.contains(entry) {
        return true;
    }
    let result = is_nested_repo(path, entry);
    if result {
        cache.insert(entry.to_string());
    }
    result
}

/// 列出未跟踪目录中的嵌套 git 仓库(返回不带结尾 / 的相对路径)。
/// 嵌套仓库是独立项目,不算本仓库的未提交内容
fn nested_repo_dirs(path: &str) -> AppResult<Vec<String>> {
    // -z 返回原始路径，保留中文、空格与换行。扫描失败不能退化成 add -A。
    let out = run_git(path, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    let mut dirs = Vec::new();
    for raw in out.stdout.split(|&b| b == 0).filter(|p| p.ends_with(b"/")) {
        let entry = std::str::from_utf8(raw)
            .map_err(|e| AppError::coded(ErrorCode::GitCommandFailed, e.to_string()))?;
        if is_nested_repo(path, entry) {
            dirs.push(entry.trim_end_matches('/').to_string());
        }
    }
    Ok(dirs)
}

/// 参考 IDEA 提交模型:已暂存内容与未暂存修改(含已解决的冲突文件)始终提交;
/// 仅未跟踪文件需要显式勾选(include_untracked)才纳入;
/// 嵌套 git 仓库始终排除,避免被误加成 embedded gitlink(只存 commit 指针)。
/// paths 非空时走部分提交:仅暂存并提交指定路径(用 `commit --only`),
/// 不在 paths 中的已暂存文件不进入本次提交(分批/挑选提交场景)
#[tauri::command]
pub async fn git_commit(
    app: AppHandle,
    path: String,
    message: String,
    include_untracked: bool,
    paths: Option<Vec<String>>,
    staged_only: Option<bool>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let pre_path = path.clone();
    let head_before = run_blocking(move || Ok(status_monitor::head_sha(&pre_path)))
        .await
        .ok()
        .flatten();
    let status = run_blocking(move || {
        if staged_only.unwrap_or(false) {
            commit_staged_blocking(&path, &message)
        } else {
            commit_blocking(&path, &message, include_untracked, paths)
        }
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "commit", true);
    let diff_path = event_path.clone();
    let old_for_diff = head_before.clone();
    let (head_after, changed_files) = run_blocking(move || {
        let head_after = status_monitor::head_sha(&diff_path);
        let changed = head_after
            .as_deref()
            .filter(|new| old_for_diff.as_deref() != Some(*new))
            .map(|new| changed_files_between(&diff_path, old_for_diff.as_deref(), new))
            .unwrap_or_default();
        Ok((head_after, changed))
    })
    .await
    .unwrap_or((None, Vec::new()));
    if let Some(new_head) = head_after
        .clone()
        .filter(|new| head_before.as_deref() != Some(new.as_str()))
    {
        let mut ctx = crate::commands::hook::runner::build_trigger_context(
            &app,
            &event_path,
            "commit",
            "manual",
        );
        ctx.work_dir = Some(crate::path_util::clean_str(&event_path));
        ctx.branch = status.branch.clone().or(ctx.branch);
        ctx.old_head = head_before;
        ctx.new_head = Some(new_head);
        ctx.changed_files = changed_files;
        crate::commands::hook::runner::spawn_stage_hooks_with_context(&app, ctx);
    }
    Ok(status)
}

/// 仅提交当前索引，不读取工作区来补暂存，也不接受路径子集。
/// 冲突检查必须放在写入口：前端提示可能被绕过，且预览后索引仍可能变化。
pub(crate) fn commit_staged_blocking(path: &str, message: &str) -> AppResult<GitStatus> {
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::coded(ErrorCode::GitCommitMessageRequired, ""));
    }
    if open_repo(path)?
        .ok_or_else(not_a_repo)?
        .index()
        .map_err(git_err)?
        .has_conflicts()
    {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "Unresolved merge conflicts must be resolved and staged before committing.",
        ));
    }
    let repo = open_repo(path)?.ok_or_else(not_a_repo)?;
    if commit_diff(&repo, true, false, None)?.deltas().len() == 0 {
        return Err(AppError::coded(ErrorCode::GitPathsRequired, ""));
    }
    run_git(path, &["commit", "-m", message])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

/// 超大文件提示阈值；仅暂存模式读索引 blob，普通模式读将提交的工作区文件。
pub(crate) const COMMIT_LARGE_FILE_THRESHOLD: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GitLargeFile {
    pub path: String,
    pub size: u64,
}

/// 提交对话框的一次性范围快照：文件清单与风险提示来自同一轮检查。
#[derive(Debug, Clone, Serialize)]
pub struct GitCommitPreflight {
    pub files: Vec<GitWorktreeFile>,
    pub conflicts: Vec<String>,
    pub sensitive_files: Vec<String>,
    pub large_files: Vec<GitLargeFile>,
    pub large_file_threshold: u64,
}

#[tauri::command]
pub async fn git_commit_preflight(
    path: String,
    staged_only: Option<bool>,
    include_untracked: Option<bool>,
    paths: Option<Vec<String>>,
) -> AppResult<GitCommitPreflight> {
    run_blocking(move || {
        commit_preflight_with_threshold(
            &path,
            staged_only.unwrap_or(false),
            include_untracked.unwrap_or(false),
            paths,
            COMMIT_LARGE_FILE_THRESHOLD,
        )
    })
    .await
}

fn commit_diff<'a>(
    repo: &'a Repository,
    staged_only: bool,
    include_untracked: bool,
    paths: Option<&[String]>,
) -> AppResult<git2::Diff<'a>> {
    if paths.is_some_and(<[String]>::is_empty) {
        return Err(AppError::coded(ErrorCode::GitPathsRequired, ""));
    }
    let head_tree = repo.head().ok().and_then(|head| head.peel_to_tree().ok());
    let mut opts = DiffOptions::new();
    opts.include_typechange(true);
    if !staged_only {
        opts.include_untracked(include_untracked)
            .recurse_untracked_dirs(include_untracked)
            .show_untracked_content(include_untracked);
    }
    if let Some(paths) = paths {
        opts.disable_pathspec_match(true);
        for path in paths {
            opts.pathspec(path);
        }
    }
    let mut diff = if staged_only {
        repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut opts))
    } else {
        repo.diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut opts))
    }
    .map_err(git_err)?;
    diff.find_similar(Some(&mut DiffFindOptions::new().renames(true)))
        .map_err(git_err)?;
    Ok(diff)
}

fn sensitive_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if matches!(
        name.as_str(),
        ".env"
            | ".npmrc"
            | ".pypirc"
            | ".netrc"
            | ".git-credentials"
            | "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
            | "credentials"
            | "credentials.json"
            | "secret.json"
            | "secrets.json"
    ) {
        return true;
    }
    if (name.starts_with(".env.")
        && !matches!(
            name.as_str(),
            ".env.example" | ".env.sample" | ".env.template"
        ))
        || name.ends_with(".env")
    {
        return true;
    }
    [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".kdbx"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

fn commit_preflight_with_threshold(
    path: &str,
    staged_only: bool,
    include_untracked: bool,
    paths: Option<Vec<String>>,
    large_file_threshold: u64,
) -> AppResult<GitCommitPreflight> {
    let Some(repo) = open_repo(path)? else {
        return Err(not_a_repo());
    };
    let diff = commit_diff(&repo, staged_only, include_untracked, paths.as_deref())?;
    let index = repo.index().map_err(git_err)?;
    let workdir = repo
        .workdir()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    let mut nested_cache = HashSet::new();
    let mut files = Vec::new();
    let mut sensitive_files = Vec::new();
    let mut large_files = Vec::new();
    let odb = repo.odb().map_err(git_err)?;

    for (idx, delta) in diff.deltas().enumerate() {
        let status = match delta.status() {
            Delta::Added | Delta::Untracked => 'A',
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
            .or_else(|| delta.old_file().path())
            .map(|value| crate::path_util::forward_separators(&value.to_string_lossy()))
            .unwrap_or_default();
        if file_path.is_empty() {
            continue;
        }
        if !staged_only && is_nested_repo_cached(&workdir, &file_path, &mut nested_cache) {
            continue;
        }
        let untracked =
            !staged_only && status == 'A' && index.get_path(Path::new(&file_path), 0).is_none();
        let old_path = if matches!(status, 'R' | 'C') {
            delta
                .old_file()
                .path()
                .map(|value| crate::path_util::forward_separators(&value.to_string_lossy()))
        } else {
            None
        };
        // 预检不读取大文件内容。普通模式已经有工作区预览，只有暂存模式需要行数。
        let mut line_counts = (None, None);
        let mut large = false;
        // 删除敏感/大文件是在降低风险，不再对即将移除的内容报警。
        if status != 'D' {
            if sensitive_path(&file_path) {
                sensitive_files.push(file_path.clone());
            }
            let size = if staged_only {
                odb.read_header(delta.new_file().id())
                    .ok()
                    .map(|(size, _)| size as u64)
                    .unwrap_or_else(|| delta.new_file().size())
            } else {
                std::fs::symlink_metadata(Path::new(&workdir).join(&file_path))
                    .map(|metadata| metadata.len())
                    .unwrap_or_else(|_| delta.new_file().size())
            };
            large = size >= large_file_threshold;
            if large {
                large_files.push(GitLargeFile {
                    path: file_path.clone(),
                    size,
                });
            }
        }
        if staged_only && !large {
            if let Ok(Some(patch)) = Patch::from_diff(&diff, idx) {
                if let Ok((_, added, deleted)) = patch.line_stats() {
                    line_counts = (Some(added as u32), Some(deleted as u32));
                }
            }
        }
        let (additions, deletions) = line_counts;
        files.push(GitWorktreeFile {
            path: file_path,
            old_path,
            status: status.to_string(),
            additions,
            deletions,
            untracked,
        });
    }
    Ok(GitCommitPreflight {
        files,
        conflicts: unmerged_files(path),
        sensitive_files,
        large_files,
        large_file_threshold,
    })
}

#[cfg(test)]
pub(crate) fn staged_commit_preflight_blocking(path: &str) -> AppResult<GitCommitPreflight> {
    commit_preflight_with_threshold(path, true, false, None, COMMIT_LARGE_FILE_THRESHOLD)
}

#[cfg(test)]
fn staged_commit_preflight_with_threshold(
    path: &str,
    large_file_threshold: u64,
) -> AppResult<GitCommitPreflight> {
    commit_preflight_with_threshold(path, true, false, None, large_file_threshold)
}

pub(crate) fn commit_blocking(
    path: &str,
    message: &str,
    include_untracked: bool,
    paths: Option<Vec<String>>,
) -> AppResult<GitStatus> {
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::coded(ErrorCode::GitCommitMessageRequired, ""));
    }
    if open_repo(path)?
        .ok_or_else(not_a_repo)?
        .index()
        .map_err(git_err)?
        .has_conflicts()
    {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "Unresolved merge conflicts must be resolved before committing.",
        ));
    }
    if let Some(paths) = paths {
        // 部分提交(提交对话框勾选了文件子集):只暂存并提交这些路径,
        // 重命名的新旧路径由前端一并传入;commit --only 取这些路径的工作区内容,
        // 此前已暂存但未选中的文件不进入本次提交(合并进行中 git 会拒绝,错误透传)
        if paths.is_empty() {
            return Err(AppError::coded(ErrorCode::GitPathsRequired, ""));
        }
        let mut add_args: Vec<&str> = vec!["--literal-pathspecs", "add", "-A", "--"];
        // 已暂存的删除/重命名旧路径已不在索引中，add 会报 pathspec 不匹配。
        // commit --only 仍需收到这些路径，也会直接记录尚未暂存的删除。
        for selected in &paths {
            match std::fs::symlink_metadata(Path::new(path).join(selected)) {
                Ok(_) => add_args.push(selected),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
        }
        if add_args.len() > 4 {
            run_git(path, &add_args)?;
        }
        let mut commit_args: Vec<&str> = vec![
            "--literal-pathspecs",
            "commit",
            "-m",
            message,
            "--only",
            "--",
        ];
        commit_args.extend(paths.iter().map(String::as_str));
        run_git(path, &commit_args)?;
    } else if include_untracked {
        let nested = nested_repo_dirs(path)?;
        if nested.is_empty() {
            run_git(path, &["add", "-A"])?;
        } else {
            let mut args: Vec<String> = vec!["add".into(), "-A".into(), "--".into(), ".".into()];
            for dir in &nested {
                args.push(format!(":(exclude,literal){dir}"));
            }
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            run_git(path, &arg_refs)?;
        }
        run_git(path, &["commit", "-m", message])?;
    } else {
        run_git(path, &["add", "-u"])?;
        run_git(path, &["commit", "-m", message])?;
    }
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

/// 拉取远端。产生合并冲突时不算失败:返回冲突文件列表,由前端引导用户解决。
/// branch 指定拉取目标分支:为当前检出分支(或缺省)时走 `git pull`;
/// 为其他本地分支时不切换工作区,经 `git fetch <remote> <src>:<branch>` 快进更新引用
/// (分叉或分支被其他 worktree 占用时由 git 报错透传)
#[tauri::command]
pub async fn git_pull(
    app: AppHandle,
    path: String,
    branch: Option<String>,
) -> AppResult<GitPullResult> {
    let event_path = path.clone();
    // 手动 pull 成功且当前 HEAD 真的前进了才触发「代码更新」Hook
    // (其他分支快进更新引用、无新提交或产生未解决冲突时 HEAD 不变,不触发)
    let pre_path = path.clone();
    let (branch_before, head_before) = run_blocking(move || {
        Ok((
            current_branch(&pre_path),
            status_monitor::head_sha(&pre_path),
        ))
    })
    .await
    .unwrap_or((None, None));
    let mut pre_ctx =
        crate::commands::hook::runner::build_trigger_context(&app, &path, "before_pull", "manual");
    pre_ctx.work_dir = Some(crate::path_util::clean_str(&path));
    pre_ctx.branch = branch_before;
    pre_ctx.old_head = head_before.clone();
    pre_ctx.new_head = head_before.clone();
    crate::commands::hook::runner::run_pre_stage_hooks(&app, &pre_ctx).await?;

    let result = run_blocking(move || match branch {
        Some(b) if !b.is_empty() && current_branch(&path).as_deref() != Some(b.as_str()) => {
            pull_branch_blocking(&path, &b)
        }
        _ => pull_blocking(&path),
    })
    .await?;
    publish_write_status(&app, &event_path, &result.status, "pull", true);
    let diff_path = event_path.clone();
    let old_for_diff = head_before.clone();
    let (head_after, changed_files) = run_blocking(move || {
        let head_after = status_monitor::head_sha(&diff_path);
        let changed = match (old_for_diff.as_deref(), head_after.as_deref()) {
            (Some(old), Some(new)) if old != new => {
                changed_files_between(&diff_path, Some(old), new)
            }
            _ => Vec::new(),
        };
        Ok((head_after, changed))
    })
    .await
    .unwrap_or((None, Vec::new()));
    if head_before.is_some() && head_after != head_before {
        let mut ctx = crate::commands::hook::runner::build_trigger_context(
            &app,
            &event_path,
            "code_update",
            "manual",
        );
        ctx.work_dir = Some(crate::path_util::clean_str(&event_path));
        ctx.branch = result.status.branch.clone().or(ctx.branch);
        ctx.old_head = head_before;
        ctx.new_head = head_after;
        ctx.changed_files = changed_files;
        crate::commands::hook::runner::spawn_stage_hooks_with_context(&app, ctx);
    }
    Ok(result)
}

pub(super) fn pull_blocking(path: &str) -> AppResult<GitPullResult> {
    let result = git_command(path).arg("pull").output()?;
    let conflicts = unmerged_files(path);
    if !result.status.success() && conflicts.is_empty() {
        let stderr = String::from_utf8_lossy(&result.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&result.stdout).trim().to_string();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(if detail.is_empty() {
            AppError::coded(ErrorCode::GitPullFailed, "")
        } else {
            friendly_git_error(&detail)
        });
    }
    let st = status(path)?;
    cache_status(path, &st);
    Ok(GitPullResult {
        status: st,
        conflicts,
    })
}

/// 拉取非当前检出的本地分支:不切换工作区,用 fetch refspec 快进更新本地引用。
/// 远端与源分支取该分支的 upstream;未配置 upstream 时回退到默认远端(优先 origin)
/// 的同名分支。非快进(分叉)或被其他 worktree 检出时 git 报错,经 friendly_git_error 透传
pub(super) fn pull_branch_blocking(path: &str, branch: &str) -> AppResult<GitPullResult> {
    if branch.trim().starts_with('-') {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    let (remote, src) = match upstream_of(path, branch) {
        Some(pair) => pair,
        None => {
            let remote = default_push_remote(path)
                .ok_or_else(|| AppError::coded(ErrorCode::GitPullFailed, ""))?;
            (remote, branch.to_string())
        }
    };
    run_git(path, &["fetch", "--", &remote, &format!("{src}:{branch}")])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(GitPullResult {
        status: st,
        conflicts: Vec::new(),
    })
}

/// 当前检出分支名;detached HEAD 或命令失败时返回 None
pub(super) fn current_branch(path: &str) -> Option<String> {
    let out = git_command(path)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!name.is_empty() && name != "HEAD").then_some(name)
}

/// 解析本地分支的 upstream,返回 (远端名, 远端分支名);未配置或已失效时返回 None
pub(super) fn upstream_of(path: &str, branch: &str) -> Option<(String, String)> {
    let out = git_command(path)
        .args([
            "rev-parse",
            "--abbrev-ref",
            &format!("{branch}@{{upstream}}"),
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    split_remote_branch(String::from_utf8_lossy(&out.stdout).trim())
}

/// 将 "origin/feature/x" 拆为 ("origin", "feature/x");不含 '/' 时无法判定远端,返回 None
pub(super) fn split_remote_branch(name: &str) -> Option<(String, String)> {
    let (remote, branch) = name.split_once('/')?;
    if remote.is_empty() || branch.is_empty() {
        return None;
    }
    Some((remote.to_string(), branch.to_string()))
}

/// 首推回退时的目标远端:优先 origin,否则取列表第一个远端;
/// 一个都没有返回 None(此时 `git push` 会先报无推送目标,走不到这里)
pub(super) fn default_push_remote(path: &str) -> Option<String> {
    let out = git_command(path).arg("remote").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let names: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if names.iter().any(|n| n == "origin") {
        Some("origin".to_string())
    } else {
        names.into_iter().next()
    }
}

/// 推送分支;branch 缺省或为当前检出分支时推送 HEAD,无 upstream(如新建分支首推)
/// 自动回退 `git push -u <remote> HEAD`,remote 优先 origin、否则取第一个远端。
/// branch 为其他本地分支时推送该分支:有 upstream 推到 upstream 对应分支,
/// 无 upstream 回退 `git push -u <默认远端> <branch>` 并建立跟踪
#[tauri::command]
pub async fn git_push(
    app: AppHandle,
    path: String,
    branch: Option<String>,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let branch_arg = branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_string);
    // 在任何 git 调用(含 Hook 上下文计算)前拦截选项式分支名。
    if branch_arg.as_deref().is_some_and(|b| b.starts_with('-')) {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    let pre_path = path.clone();
    let pre_branch = branch_arg.clone();
    let (target_branch, head_before, unpushed_files) = run_blocking(move || {
        let target = pre_branch.or_else(|| current_branch(&pre_path));
        let head = status_monitor::head_sha(&pre_path);
        let files = unpushed_files(&pre_path, target.as_deref());
        Ok((target, head, files))
    })
    .await
    .unwrap_or((None, None, Vec::new()));
    let mut pre_ctx =
        crate::commands::hook::runner::build_trigger_context(&app, &path, "before_push", "manual");
    pre_ctx.work_dir = Some(crate::path_util::clean_str(&path));
    pre_ctx.branch = target_branch.clone();
    pre_ctx.old_head = None;
    pre_ctx.new_head = head_before.clone();
    pre_ctx.changed_files = unpushed_files.clone();
    crate::commands::hook::runner::run_pre_stage_hooks(&app, &pre_ctx).await?;

    let push_branch = target_branch.clone();
    let status = run_blocking(move || match push_branch.as_deref() {
        Some(b) if current_branch(&path).as_deref() != Some(b) => push_branch_blocking(&path, b),
        _ => push_blocking(&path),
    })
    .await?;
    publish_write_status(&app, &event_path, &status, "push", false);
    let post_path = event_path.clone();
    let head_after = run_blocking(move || Ok(status_monitor::head_sha(&post_path)))
        .await
        .ok()
        .flatten();
    let mut ctx =
        crate::commands::hook::runner::build_trigger_context(&app, &event_path, "push", "manual");
    ctx.work_dir = Some(crate::path_util::clean_str(&event_path));
    ctx.branch = target_branch.or_else(|| status.branch.clone());
    ctx.old_head = head_before;
    ctx.new_head = head_after;
    ctx.changed_files = unpushed_files;
    crate::commands::hook::runner::spawn_stage_hooks_with_context(&app, ctx);
    Ok(status)
}

/// 推送非当前检出的本地分支(不影响工作区)
pub(super) fn push_branch_blocking(path: &str, branch: &str) -> AppResult<GitStatus> {
    if branch.trim().starts_with('-') {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    match upstream_of(path, branch) {
        Some((remote, src)) => {
            run_git(path, &["push", "--", &remote, &format!("{branch}:{src}")])?;
        }
        None => {
            let remote = default_push_remote(path)
                .ok_or_else(|| AppError::coded(ErrorCode::GitNoTracking, ""))?;
            run_git(path, &["push", "-u", "--", &remote, branch])?;
        }
    }
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

/// 删除本地分支。force=false 用 -d(仅已合并分支,未合并报 git_branch_not_merged);
/// force=true 用 -D 强删。当前检出或被其他 worktree 占用的分支由 git 拒绝,错误透传
#[tauri::command]
pub async fn git_branch_delete(
    app: AppHandle,
    path: String,
    branch: String,
    force: bool,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || branch_delete_blocking(&path, &branch, force)).await?;
    publish_write_status(&app, &event_path, &status, "branch_delete", false);
    Ok(status)
}

pub(super) fn branch_delete_blocking(
    path: &str,
    branch: &str,
    force: bool,
) -> AppResult<GitStatus> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    let flag = if force { "-D" } else { "-d" };
    run_git(path, &["branch", flag, "--", branch])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

/// 删除远程分支。branch 形如 "origin/feature/x",拆出远端名与短名后执行
/// `git push <remote> --delete <short>`;名称不含远端前缀时报 git_branch_name_required,
/// 远端不存在或分支不存在等由 git 报错,经 friendly_git_error 透传
#[tauri::command]
pub async fn git_remote_branch_delete(
    app: AppHandle,
    path: String,
    branch: String,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || remote_branch_delete_blocking(&path, &branch)).await?;
    publish_write_status(&app, &event_path, &status, "remote_branch_delete", false);
    Ok(status)
}

pub(super) fn remote_branch_delete_blocking(path: &str, branch: &str) -> AppResult<GitStatus> {
    let (remote, short) = split_remote_branch(branch.trim())
        .ok_or_else(|| AppError::coded(ErrorCode::GitBranchNameRequired, ""))?;
    run_git(path, &["push", "--delete", "--", &remote, &short])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

pub(super) fn push_blocking(path: &str) -> AppResult<GitStatus> {
    match run_git(path, &["push"]) {
        Ok(_) => {}
        Err(e) => {
            let no_upstream = e.to_string().contains("no upstream branch")
                || e.to_string().contains("has no upstream branch");
            if !no_upstream {
                return Err(e);
            }
            let Some(remote) = default_push_remote(path) else {
                return Err(e);
            };
            run_git(path, &["push", "-u", "--", &remote, "HEAD"])?;
        }
    }
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

/// 补全浅克隆历史及所选远端的所有分支,不修改工作区或合并远端提交。
#[tauri::command]
pub async fn git_unshallow(app: AppHandle, path: String) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || unshallow_blocking(&path)).await?;
    publish_write_status(&app, &event_path, &status, "unshallow", true);
    Ok(status)
}

pub(super) fn unshallow_blocking(path: &str) -> AppResult<GitStatus> {
    let mut args = vec!["fetch", "--tags"];
    if status(path)?.is_shallow {
        args.push("--unshallow");
    }
    let remote = current_branch(path)
        .and_then(|branch| upstream_of(path, &branch))
        .map(|(remote, _)| remote)
        .filter(|remote| remote != ".")
        .or_else(|| default_push_remote(path))
        .ok_or_else(|| AppError::coded(ErrorCode::GitNoTracking, ""))?;
    let refspec = format!("+refs/heads/*:refs/remotes/{remote}/*");
    args.extend(["--", remote.as_str(), refspec.as_str()]);
    run_git(path, &args)?;
    // depth 隐含 single-branch,补全后也让后续 fetch 跟踪所有远端分支。
    run_git(
        path,
        &[
            "config",
            "--replace-all",
            &format!("remote.{remote}.fetch"),
            &refspec,
        ],
    )?;
    let st = status(path)?;
    if st.is_shallow {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "The remote repository is shallow; full history is unavailable.",
        ));
    }
    cache_status(path, &st);
    Ok(st)
}

const MAX_HOOK_CHANGED_FILES: usize = 5000;

/// 解析 `git diff --name-only -z` 输出:统一 '/' 分隔、保序去重并限制最大条数。
pub(super) fn parse_changed_files_output(stdout: &[u8]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut files = Vec::new();
    for raw in stdout.split(|b| *b == 0) {
        if raw.is_empty() {
            continue;
        }
        let path = crate::path_util::repo_relative_str(&String::from_utf8_lossy(raw));
        if !path.is_empty() && seen.insert(path.clone()) {
            files.push(path);
            if files.len() >= MAX_HOOK_CHANGED_FILES {
                break;
            }
        }
    }
    files
}

pub(super) fn changed_files_between(path: &str, old: Option<&str>, new: &str) -> Vec<String> {
    let output = match old {
        Some(old) => run_git(path, &["diff", "--name-only", "-z", old, new]),
        None => run_git(
            path,
            &[
                "diff-tree",
                "--no-commit-id",
                "--name-only",
                "-z",
                "-r",
                "--root",
                new,
            ],
        ),
    };
    output
        .ok()
        .map(|out| parse_changed_files_output(&out.stdout))
        .unwrap_or_default()
}

fn unpushed_files(path: &str, branch: Option<&str>) -> Vec<String> {
    if branch.is_some_and(|b| b.is_empty() || b.starts_with('-')) {
        return Vec::new();
    }
    let branch_ref = branch.map(|b| format!("refs/heads/{b}"));
    let target_spec = branch_ref.as_deref().unwrap_or("HEAD");
    let Some(target_oid) = commit_oid(path, target_spec) else {
        return Vec::new();
    };

    // 有 upstream 时按目标分支自己的 upstream 计算,不使用会随检出分支变化的 @{u}/HEAD。
    if let Some(branch) = branch {
        if let Some(upstream_oid) = commit_oid(path, &format!("{branch}@{{upstream}}")) {
            return diff_files_between(path, &upstream_oid, &target_oid);
        }
    }

    // 无 upstream(首次推送)时依次尝试:同名远端跟踪分支、默认远端的默认分支;
    // 相对与目标分支的 merge-base 取差异,避免把远端其他提交混入目标分支改动。
    if let Some(remote) = default_push_remote(path).filter(|remote| remote != ".") {
        if let Some(branch) = branch {
            let remote_branch = format!("refs/remotes/{remote}/{branch}");
            if let Some(base_oid) = commit_oid(path, &remote_branch) {
                return unpushed_diff_from_base(path, &base_oid, &target_oid);
            }
        }
        for base_rev in [
            format!("refs/remotes/{remote}/HEAD"),
            format!("refs/remotes/{remote}/main"),
            format!("refs/remotes/{remote}/master"),
        ] {
            if let Some(base_oid) = commit_oid(path, &base_rev) {
                return unpushed_diff_from_base(path, &base_oid, &target_oid);
            }
        }
    }

    // 空远端或本地尚无远端跟踪引用时,相对空树列出目标分支的全部文件。
    branch_tree_files(path, &target_oid)
}

fn hex_oid_from_stdout(stdout: &[u8]) -> Option<String> {
    let oid = String::from_utf8_lossy(stdout).trim().to_owned();
    (oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit())).then_some(oid)
}

fn commit_oid(path: &str, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    let out = git_command(path)
        .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
        .arg(spec)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    hex_oid_from_stdout(&out.stdout)
}

fn merge_base_oid(path: &str, base: &str, target: &str) -> Option<String> {
    let out = git_command(path)
        .args(["merge-base", "--", base, target])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    hex_oid_from_stdout(&out.stdout)
}

fn unpushed_diff_from_base(path: &str, base_oid: &str, target_oid: &str) -> Vec<String> {
    match merge_base_oid(path, base_oid, target_oid) {
        Some(merge_base) => diff_files_between(path, &merge_base, target_oid),
        // 历史不相交时没有共同祖先,直接按目标分支内容相对空树计算。
        None => branch_tree_files(path, target_oid),
    }
}

fn diff_files_between(path: &str, old: &str, new: &str) -> Vec<String> {
    run_git(path, &["diff", "--name-only", "-z", old, new, "--"])
        .ok()
        .map(|out| parse_changed_files_output(&out.stdout))
        .unwrap_or_default()
}

fn branch_tree_files(path: &str, target_oid: &str) -> Vec<String> {
    run_git(
        path,
        &["ls-tree", "-r", "--name-only", "-z", target_oid, "--"],
    )
    .ok()
    .map(|out| parse_changed_files_output(&out.stdout))
    .unwrap_or_default()
}

pub(super) fn branch_switched(before: &Option<String>, after: &Option<String>) -> bool {
    before != after
}

#[cfg(test)]
mod hook_trigger_tests {
    use super::*;

    #[test]
    fn changed_files_normalize_dedup_and_truncate() {
        let mut input = b"./src/a.rs\0src\\b.rs\0src/a.rs\0\0".to_vec();
        // `src\\b.rs` 与 `src/b.rs` 归一后相同,再补一个重复项验证保序。
        input.extend_from_slice(b"src/b.rs\0");
        let parsed = parse_changed_files_output(&input);
        assert_eq!(parsed, vec!["src/a.rs", "src/b.rs"]);

        let large = (0..5100)
            .map(|i| format!("src/{i}.rs\0"))
            .collect::<String>();
        assert_eq!(parse_changed_files_output(large.as_bytes()).len(), 5000);
    }

    #[test]
    fn branch_switch_compares_both_states() {
        assert!(branch_switched(&Some("main".into()), &Some("dev".into())));
        assert!(branch_switched(&Some("main".into()), &None));
        assert!(!branch_switched(&Some("main".into()), &Some("main".into())));
        assert!(!branch_switched(&None, &None));
    }

    fn git_ok(dir: &std::path::Path, args: &[&str]) {
        let out = git_command(dir.to_str().unwrap())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn temp_git_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-push-hook-{tag}-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn setup_push_clone(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let origin = temp_git_dir(&format!("{tag}-origin"));
        git_ok(&origin, &["init", "--bare", "-b", "main"]);
        let clone = temp_git_dir(&format!("{tag}-clone"));
        git_ok(&clone, &["clone", origin.to_str().unwrap(), "."]);
        git_ok(&clone, &["config", "user.email", "test@example.com"]);
        git_ok(&clone, &["config", "user.name", "test"]);
        std::fs::write(clone.join("base.txt"), "base\n").unwrap();
        git_ok(&clone, &["add", "base.txt"]);
        git_ok(&clone, &["commit", "-m", "base"]);
        git_ok(&clone, &["push", "-u", "origin", "main"]);
        (origin, clone)
    }

    #[test]
    fn unpushed_files_uses_target_branch_upstream_when_non_current() {
        let (origin, clone) = setup_push_clone("non-current");
        let root = clone.to_str().unwrap();

        git_ok(&clone, &["checkout", "-b", "topic"]);
        std::fs::write(clone.join("topic-committed.txt"), "pushed\n").unwrap();
        git_ok(&clone, &["add", "topic-committed.txt"]);
        git_ok(&clone, &["commit", "-m", "pushed topic file"]);
        git_ok(&clone, &["push", "-u", "origin", "topic"]);
        std::fs::write(clone.join("topic-unpushed.txt"), "unpushed\n").unwrap();
        git_ok(&clone, &["add", "topic-unpushed.txt"]);
        git_ok(&clone, &["commit", "-m", "unpushed topic file"]);

        git_ok(&clone, &["checkout", "main"]);
        std::fs::write(clone.join("current-only.txt"), "current\n").unwrap();
        git_ok(&clone, &["add", "current-only.txt"]);
        git_ok(&clone, &["commit", "-m", "unpushed current file"]);
        assert_eq!(current_branch(root).as_deref(), Some("main"));

        let files = unpushed_files(root, Some("topic"));
        assert_eq!(files, vec!["topic-unpushed.txt"]);
        assert_eq!(unpushed_files(root, Some("main")), vec!["current-only.txt"]);
        assert!(unpushed_files(root, Some("-option-like")).is_empty());

        let _ = std::fs::remove_dir_all(&origin);
        let _ = std::fs::remove_dir_all(&clone);
    }

    #[test]
    fn unpushed_files_without_upstream_uses_remote_base_or_branch_tree() {
        let (origin, clone) = setup_push_clone("no-upstream");
        let root = clone.to_str().unwrap();

        git_ok(&clone, &["checkout", "-b", "fresh"]);
        std::fs::write(clone.join("fresh-only.txt"), "fresh\n").unwrap();
        git_ok(&clone, &["add", "fresh-only.txt"]);
        git_ok(&clone, &["commit", "-m", "fresh file"]);
        git_ok(&clone, &["checkout", "main"]);
        std::fs::write(clone.join("current-only.txt"), "current\n").unwrap();
        git_ok(&clone, &["add", "current-only.txt"]);
        git_ok(&clone, &["commit", "-m", "current branch file"]);

        // fresh 无 upstream:相对 origin/main 的 merge-base 得到 fresh-only.txt,不受当前分支影响。
        assert_eq!(unpushed_files(root, Some("fresh")), vec!["fresh-only.txt"]);

        // 空远端、本地没有任何远端跟踪引用时回退空树,列出目标分支全部文件。
        let empty_origin = temp_git_dir("empty-origin");
        git_ok(&empty_origin, &["init", "--bare", "-b", "main"]);
        let empty_clone = temp_git_dir("empty-clone");
        git_ok(&empty_clone, &["init", "-b", "local-main"]);
        git_ok(&empty_clone, &["config", "user.email", "test@example.com"]);
        git_ok(&empty_clone, &["config", "user.name", "test"]);
        git_ok(
            &empty_clone,
            &["remote", "add", "origin", empty_origin.to_str().unwrap()],
        );
        std::fs::write(empty_clone.join("first.txt"), "one\n").unwrap();
        std::fs::create_dir_all(empty_clone.join("dir")).unwrap();
        std::fs::write(empty_clone.join("dir/literal[1].txt"), "two\n").unwrap();
        git_ok(&empty_clone, &["add", "-A"]);
        git_ok(&empty_clone, &["commit", "-m", "root commit"]);
        let mut expected = vec!["dir/literal[1].txt".to_string(), "first.txt".to_string()];
        expected.sort();
        let mut actual = unpushed_files(empty_clone.to_str().unwrap(), Some("local-main"));
        actual.sort();
        assert_eq!(actual, expected);

        let _ = std::fs::remove_dir_all(&origin);
        let _ = std::fs::remove_dir_all(&clone);
        let _ = std::fs::remove_dir_all(&empty_origin);
        let _ = std::fs::remove_dir_all(&empty_clone);
    }
}

#[cfg(test)]
#[path = "operations_staged_commit_tests.rs"]
mod staged_commit_tests;
