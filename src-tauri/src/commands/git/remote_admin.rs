use super::*;

/// 已有仓库的 remote 与分支 upstream 管理。
///
/// 写操作继续走本机 git CLI,与 push/fetch 共用凭证、insteadOf 等用户配置;
/// 所有参数均以独立 argv 传递,并在进入 CLI 前拒绝空值与选项注入。

fn remote_name(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_control) {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "remote name is required and must not start with '-' or contain control characters",
        ));
    }
    Ok(name)
}

fn remote_url(url: &str) -> AppResult<&str> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_control) {
        return Err(AppError::coded(ErrorCode::GitCloneUrlRequired, ""));
    }
    validate_clone_url(url)?;
    Ok(url)
}

fn branch_name(branch: &str) -> AppResult<&str> {
    let branch = branch.trim();
    if branch.is_empty() || branch.starts_with('-') || branch.chars().any(char::is_control) {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    Ok(branch)
}

fn ensure_repo(path: &str) -> AppResult<()> {
    if open_repo(path)?.is_none() {
        return Err(not_a_repo());
    }
    Ok(())
}

fn mutation_status(path: &str) -> AppResult<GitStatus> {
    let status = status(path)?;
    cache_status(path, &status);
    Ok(status)
}

pub(super) fn remote_add_blocking(path: &str, name: &str, url: &str) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let name = remote_name(name)?;
    let url = remote_url(url)?;
    run_git(path, &["remote", "add", "--", name, url])?;
    mutation_status(path)
}

pub(super) fn remote_set_url_blocking(path: &str, name: &str, url: &str) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let name = remote_name(name)?;
    let url = remote_url(url)?;
    run_git(path, &["remote", "set-url", "--", name, url])?;
    mutation_status(path)
}

pub(super) fn remote_remove_blocking(path: &str, name: &str) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let name = remote_name(name)?;
    run_git(path, &["remote", "remove", "--", name])?;
    mutation_status(path)
}

pub(super) fn branch_set_upstream_blocking(
    path: &str,
    branch: &str,
    remote: &str,
    remote_branch: &str,
) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let branch = branch_name(branch)?;
    let remote = remote_name(remote)?;
    let remote_branch = branch_name(remote_branch)?;
    let upstream = format!("{remote}/{remote_branch}");
    run_git(
        path,
        &[
            "branch",
            &format!("--set-upstream-to={upstream}"),
            "--",
            branch,
        ],
    )?;
    mutation_status(path)
}

pub(super) fn branch_unset_upstream_blocking(path: &str, branch: &str) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let branch = branch_name(branch)?;
    run_git(path, &["branch", "--unset-upstream", "--", branch])?;
    mutation_status(path)
}

async fn finish_mutation(
    app: AppHandle,
    path: String,
    source: &'static str,
    operation: impl FnOnce(&str) -> AppResult<GitStatus> + Send + 'static,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || operation(&path)).await?;
    publish_write_status(&app, &event_path, &status, source, false);
    Ok(status)
}

/// 添加远端。name/url 均去除首尾空白,不会发起网络请求。
#[tauri::command]
pub async fn git_remote_add(
    app: AppHandle,
    path: String,
    name: String,
    url: String,
) -> AppResult<GitStatus> {
    finish_mutation(app, path, "remote_add", move |path| {
        remote_add_blocking(path, &name, &url)
    })
    .await
}

/// 修改远端 fetch URL;pushurl 若单独配置则保持 Git 原有语义不变。
#[tauri::command]
pub async fn git_remote_set_url(
    app: AppHandle,
    path: String,
    name: String,
    url: String,
) -> AppResult<GitStatus> {
    finish_mutation(app, path, "remote_set_url", move |path| {
        remote_set_url_blocking(path, &name, &url)
    })
    .await
}

/// 删除远端及其远程跟踪引用;Git 会同步清理相关 remote 配置。
#[tauri::command]
pub async fn git_remote_remove(app: AppHandle, path: String, name: String) -> AppResult<GitStatus> {
    finish_mutation(app, path, "remote_remove", move |path| {
        remote_remove_blocking(path, &name)
    })
    .await
}

/// 设置任意本地分支的 upstream,不要求该分支当前被检出。
#[tauri::command]
pub async fn git_branch_set_upstream(
    app: AppHandle,
    path: String,
    branch: String,
    remote: String,
    remote_branch: String,
) -> AppResult<GitStatus> {
    finish_mutation(app, path, "branch_set_upstream", move |path| {
        branch_set_upstream_blocking(path, &branch, &remote, &remote_branch)
    })
    .await
}

/// 取消本地分支的 upstream,不删除本地或远程分支。
#[tauri::command]
pub async fn git_branch_unset_upstream(
    app: AppHandle,
    path: String,
    branch: String,
) -> AppResult<GitStatus> {
    finish_mutation(app, path, "branch_unset_upstream", move |path| {
        branch_unset_upstream_blocking(path, &branch)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-remote-admin-{tag}-{}-{}",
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
        fs::write(dir.join("README.md"), "test").unwrap();
        git(&dir, &["add", "README.md"]);
        git(&dir, &["commit", "-m", "initial"]);
        dir
    }

    fn config(dir: &Path, key: &str) -> String {
        let output = git_command(dir.to_str().unwrap())
            .args(["config", "--get", key])
            .output()
            .unwrap();
        assert!(output.status.success(), "missing config {key}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    #[test]
    fn adds_updates_and_removes_remote() {
        let dir = repo("crud");
        let path = dir.to_str().unwrap();

        remote_add_blocking(path, " origin ", " https://example.com/old.git ").unwrap();
        remote_add_blocking(path, "upstream", "git@example.com:team/repo.git").unwrap();
        let remotes = list_remotes_blocking(path).unwrap();
        assert_eq!(remotes.len(), 2);
        assert_eq!(remotes[0].name, "origin");
        assert_eq!(remotes[0].url, "https://example.com/old.git");

        remote_set_url_blocking(path, "origin", "ssh://git@example.com/new/repo.git").unwrap();
        assert_eq!(
            config(&dir, "remote.origin.url"),
            "ssh://git@example.com/new/repo.git"
        );

        remote_remove_blocking(path, "upstream").unwrap();
        let remotes = list_remotes_blocking(path).unwrap();
        assert_eq!(remotes.len(), 1);
        assert_eq!(remotes[0].name, "origin");
    }

    #[test]
    fn sets_and_unsets_upstream_without_checking_out_branch() {
        let dir = repo("upstream");
        let path = dir.to_str().unwrap();
        git(&dir, &["branch", "topic"]);
        git(
            &dir,
            &["remote", "add", "origin", "https://example.com/repo.git"],
        );
        git(&dir, &["update-ref", "refs/remotes/origin/topic", "HEAD"]);

        branch_set_upstream_blocking(path, "topic", "origin", "topic").unwrap();
        assert_eq!(config(&dir, "branch.topic.remote"), "origin");
        assert_eq!(config(&dir, "branch.topic.merge"), "refs/heads/topic");
        assert_eq!(status(path).unwrap().branch.as_deref(), Some("main"));

        branch_unset_upstream_blocking(path, "topic").unwrap();
        let output = git_command(path)
            .args(["config", "--get", "branch.topic.remote"])
            .output()
            .unwrap();
        assert!(!output.status.success());
    }

    #[test]
    fn rejects_missing_and_option_like_arguments() {
        let dir = repo("validation");
        let path = dir.to_str().unwrap();
        for name in ["", "  ", "--upload-pack=bad", "bad\nname"] {
            assert!(remote_add_blocking(path, name, "https://example.com/repo.git").is_err());
        }
        for url in [
            "",
            " ",
            "--upload-pack=bad",
            "https://token@example.com/project.git",
        ] {
            assert!(remote_add_blocking(path, "origin", url).is_err());
        }
        assert!(list_remotes_blocking(path).unwrap().is_empty());
        assert!(branch_set_upstream_blocking(path, "main", "origin", "--bad").is_err());
        assert!(branch_unset_upstream_blocking(path, "-main").is_err());
    }

    #[test]
    fn rejects_non_repository_before_mutating_config() {
        let dir = temp_dir("not-repo");
        let error = remote_add_blocking(
            dir.to_str().unwrap(),
            "origin",
            "https://example.com/repo.git",
        )
        .unwrap_err();
        assert!(error.is_code(ErrorCode::NotGitRepository));
    }
}
