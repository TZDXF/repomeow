use super::*;

/// 单仓库仅快进拉取。由前端批量调度,逐项目调用并展示结果。
/// --no-autostash 显式覆盖 pull.rebase autoStash 等用户配置,不创建储藏;
/// 此命令没有任何 push 分支。
#[tauri::command]
pub async fn git_ff_only_pull(app: AppHandle, path: String) -> AppResult<GitStatus> {
    let event_path = path.clone();
    let status = run_blocking(move || ff_only_pull_blocking(&path)).await?;
    publish_write_status(&app, &event_path, &status, "ff_only_pull", true);
    Ok(status)
}

pub(crate) fn ff_only_pull_blocking(path: &str) -> AppResult<GitStatus> {
    run_git(path, &["pull", "--ff-only", "--no-autostash"])?;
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
            "repomeow-batch-sync-{tag}-{}-{}",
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

    fn init_config(dir: &Path) {
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "test"]);
    }

    fn clone(tag: &str, origin: &Path) -> PathBuf {
        let dir = temp_dir(tag);
        git(&dir, &["clone", origin.to_str().unwrap(), "."]);
        init_config(&dir);
        dir
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) {
        fs::write(dir.join(name), content).unwrap();
        git(dir, &["add", name]);
        git(dir, &["commit", "-m", message]);
    }

    fn head(dir: &Path) -> String {
        let output = run_git(dir.to_str().unwrap(), &["rev-parse", "HEAD"]).unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// 建立带 main 上游的 origin,以及同为初始提交的两个 clone。
    fn setup_origin(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let origin = temp_dir(&format!("{tag}-origin"));
        git(&origin, &["init", "--bare", "-b", "main"]);
        let seed = clone(&format!("{tag}-seed"), &origin);
        commit_file(&seed, "a.txt", "base", "base");
        git(&seed, &["push", "-u", "origin", "main"]);
        let local = clone(&format!("{tag}-local"), &origin);
        let other = clone(&format!("{tag}-other"), &origin);
        (origin, local, other)
    }

    #[test]
    fn ff_only_pull_advances_head_and_worktree() {
        let (origin, local, other) = setup_origin("success");
        commit_file(&other, "remote.txt", "remote", "remote update");
        git(&other, &["push", "origin", "main"]);
        let expected = head(&other);

        let status = ff_only_pull_blocking(local.to_str().unwrap()).unwrap();

        assert_eq!(head(&local), expected);
        assert_eq!(
            fs::read_to_string(local.join("remote.txt")).unwrap(),
            "remote"
        );
        assert_eq!(status.behind, 0);
        for dir in [origin, local, other] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn diverged_pull_fails_without_moving_head_or_creating_stash() {
        let (origin, local, other) = setup_origin("diverged");
        commit_file(&other, "remote.txt", "remote", "remote update");
        git(&other, &["push", "origin", "main"]);
        commit_file(&local, "local.txt", "local", "local update");
        let before = head(&local);

        assert!(ff_only_pull_blocking(local.to_str().unwrap()).is_err());

        assert_eq!(head(&local), before);
        assert_eq!(
            fs::read_to_string(local.join("local.txt")).unwrap(),
            "local"
        );
        let stash = run_git(local.to_str().unwrap(), &["stash", "list"]).unwrap();
        assert!(stash.stdout.is_empty());
        for dir in [origin, local, other] {
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn pull_never_autostashes_even_when_user_enables_it() {
        let (origin, local, other) = setup_origin("no-autostash");
        commit_file(&other, "remote.txt", "remote", "remote update");
        git(&other, &["push", "origin", "main"]);
        fs::write(local.join("a.txt"), "dirty local").unwrap();
        git(&local, &["config", "pull.autoStash", "true"]);
        git(&local, &["config", "rebase.autoStash", "true"]);

        ff_only_pull_blocking(local.to_str().unwrap()).unwrap();

        assert_eq!(head(&local), head(&other));
        assert_eq!(
            fs::read_to_string(local.join("a.txt")).unwrap(),
            "dirty local"
        );
        let stash = run_git(local.to_str().unwrap(), &["stash", "list"]).unwrap();
        assert!(stash.stdout.is_empty());
        for dir in [origin, local, other] {
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
