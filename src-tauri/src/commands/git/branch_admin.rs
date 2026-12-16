use super::*;

/// 重命名本地分支并返回最新状态。Git 会同步分支 reflog 与 branch.<name> 配置;
/// 当前分支或其他 worktree 中检出的分支均可重命名,远端分支不在这里处理。
#[tauri::command]
pub async fn git_branch_rename(
    app: AppHandle,
    path: String,
    branch: String,
    new_name: String,
) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || branch_rename_blocking(&path, &branch, &new_name)).await?;
    publish_write_status(&app, &event_path, &status, "branch_rename", false);
    Ok(status)
}

pub(super) fn branch_rename_blocking(
    path: &str,
    branch: &str,
    new_name: &str,
) -> AppResult<GitStatus> {
    let branch = branch.trim();
    let new_name = new_name.trim();
    if branch.is_empty()
        || new_name.is_empty()
        || branch.starts_with('-')
        || new_name.starts_with('-')
    {
        return Err(AppError::coded(ErrorCode::GitBranchNameRequired, ""));
    }
    run_git(path, &["branch", "-m", "--", branch, new_name])?;
    let st = status(path)?;
    cache_status(path, &st);
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-branch-admin-{tag}-{}-{}",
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
        fs::write(dir.join("a.txt"), "a").unwrap();
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-m", "init"]);
        dir
    }

    fn branch_exists(dir: &Path, name: &str) -> bool {
        git_command(dir.to_str().unwrap())
            .args(["show-ref", "--verify", "--quiet"])
            .arg(format!("refs/heads/{name}"))
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn renames_non_current_branch_and_preserves_tracking_config() {
        let dir = repo("non-current");
        git(&dir, &["branch", "feature/old"]);
        git(&dir, &["config", "branch.feature/old.remote", "origin"]);
        git(
            &dir,
            &["config", "branch.feature/old.merge", "refs/heads/main"],
        );

        branch_rename_blocking(dir.to_str().unwrap(), "feature/old", "feature/new").unwrap();

        assert!(!branch_exists(&dir, "feature/old"));
        assert!(branch_exists(&dir, "feature/new"));
        let config = git_command(dir.to_str().unwrap())
            .args(["config", "--get", "branch.feature/new.remote"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&config.stdout).trim(), "origin");
        assert!(status(dir.to_str().unwrap()).unwrap().branch.as_deref() == Some("main"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renames_current_branch_and_returns_updated_status() {
        let dir = repo("current");
        let status = branch_rename_blocking(dir.to_str().unwrap(), "main", "trunk").unwrap();

        assert_eq!(status.branch.as_deref(), Some("trunk"));
        assert!(!branch_exists(&dir, "main"));
        assert!(branch_exists(&dir, "trunk"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_empty_option_like_and_duplicate_names() {
        let dir = repo("invalid");
        git(&dir, &["branch", "topic"]);
        for (old, new) in [
            ("", "next"),
            ("main", " "),
            ("--force", "next"),
            ("main", "-D"),
        ] {
            let error = branch_rename_blocking(dir.to_str().unwrap(), old, new).unwrap_err();
            assert!(
                error.is_code(ErrorCode::GitBranchNameRequired),
                "{old:?} -> {new:?}"
            );
        }
        assert!(branch_rename_blocking(dir.to_str().unwrap(), "main", "topic").is_err());
        assert!(branch_exists(&dir, "main"));
        assert!(branch_exists(&dir, "topic"));

        let _ = fs::remove_dir_all(&dir);
    }
}
