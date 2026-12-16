use super::*;

/// 本地 Git 标签。oid 为剥离 annotated tag 后的 commit；非 commit 标签保留原对象 OID。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitTagInfo {
    pub name: String,
    pub oid: String,
    pub short_oid: String,
    pub annotated: bool,
}

fn ensure_repo(path: &str) -> AppResult<Repository> {
    open_repo(path)?.ok_or_else(not_a_repo)
}

fn tag_name<'a>(path: &str, name: &'a str) -> AppResult<&'a str> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || name.chars().any(char::is_control) {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "tag name is required and must not start with '-' or contain control characters",
        ));
    }
    // 由 Git 自己执行完整 ref 规则校验，覆盖空格、..、~、^、反斜杠等边界。
    let full_ref = format!("refs/tags/{name}");
    run_git(path, &["check-ref-format", &full_ref]).map_err(|_| {
        AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("invalid tag name: {name}"),
        )
    })?;
    Ok(name)
}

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

fn resolve_commit(repo: &Repository, commit: Option<&str>) -> AppResult<String> {
    let revision = commit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("HEAD");
    if revision.chars().any(char::is_control) {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            "invalid commit",
        ));
    }
    let object = repo.revparse_single(revision).map_err(git_err)?;
    let commit = object.peel_to_commit().map_err(git_err)?;
    Ok(commit.id().to_string())
}

/// 列出本地标签，annotated tag 显示其指向的 commit，而不是 tag 对象自身。
#[tauri::command]
pub async fn list_git_tags(path: String) -> AppResult<Vec<GitTagInfo>> {
    run_blocking(move || list_tags_blocking(&path)).await
}

pub(crate) fn list_tags_blocking(path: &str) -> AppResult<Vec<GitTagInfo>> {
    let repo = ensure_repo(path)?;
    let mut tags = Vec::new();
    for reference in repo.references().map_err(git_err)? {
        let reference = reference.map_err(git_err)?;
        let Ok(full_name) = reference.name() else {
            continue;
        };
        let Some(name) = full_name.strip_prefix("refs/tags/") else {
            continue;
        };
        let direct_oid = reference.target();
        let annotated = direct_oid.is_some_and(|oid| repo.find_tag(oid).is_ok());
        let commit = reference.peel_to_commit().ok();
        let Some(oid) = commit.as_ref().map(git2::Commit::id).or(direct_oid) else {
            continue;
        };
        let short_oid = repo
            .find_object(oid, None)
            .and_then(|object| object.short_id())
            .map(|id| String::from_utf8_lossy(&id).to_string())
            .unwrap_or_else(|_| oid.to_string());
        tags.push(GitTagInfo {
            name: name.to_string(),
            oid: oid.to_string(),
            short_oid,
            annotated,
        });
    }
    tags.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(tags)
}

/// 在 HEAD 或指定 commit 创建轻量标签；已有同名标签由 Git 拒绝，不覆盖。
#[tauri::command]
pub async fn git_tag_create(
    app: AppHandle,
    path: String,
    name: String,
    commit: Option<String>,
) -> AppResult<GitStatus> {
    finish_tag_mutation(app, path, "tag_create", move |path| {
        tag_create_blocking(path, &name, commit.as_deref())
    })
    .await
}

pub(crate) fn tag_create_blocking(
    path: &str,
    name: &str,
    commit: Option<&str>,
) -> AppResult<GitStatus> {
    let repo = ensure_repo(path)?;
    let name = tag_name(path, name)?;
    let oid = resolve_commit(&repo, commit)?;
    run_git(path, &["tag", "--", name, &oid])?;
    mutation_status(path)
}

/// 推送指定本地标签。显式 tag refspec 且没有 + / --force，远端同名不同值会被拒绝。
#[tauri::command]
pub async fn git_tag_push(
    app: AppHandle,
    path: String,
    remote: String,
    name: String,
) -> AppResult<GitStatus> {
    finish_tag_mutation(app, path, "tag_push", move |path| {
        tag_push_blocking(path, &remote, &name)
    })
    .await
}

pub(crate) fn tag_push_blocking(path: &str, remote: &str, name: &str) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let remote = remote_name(remote)?;
    let name = tag_name(path, name)?;
    let full_ref = format!("refs/tags/{name}");
    let refspec = format!("{full_ref}:{full_ref}");
    run_git(path, &["push", "--", remote, &refspec])?;
    mutation_status(path)
}

/// 只删除本地标签，不联动删除任何远端标签。
#[tauri::command]
pub async fn git_tag_delete_local(
    app: AppHandle,
    path: String,
    name: String,
) -> AppResult<GitStatus> {
    finish_tag_mutation(app, path, "tag_delete_local", move |path| {
        tag_delete_local_blocking(path, &name)
    })
    .await
}

pub(crate) fn tag_delete_local_blocking(path: &str, name: &str) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let name = tag_name(path, name)?;
    run_git(path, &["tag", "--delete", "--", name])?;
    mutation_status(path)
}

/// 只删除指定远端的标签，不删除本地标签，也不使用强制推送。
#[tauri::command]
pub async fn git_tag_delete_remote(
    app: AppHandle,
    path: String,
    remote: String,
    name: String,
) -> AppResult<GitStatus> {
    finish_tag_mutation(app, path, "tag_delete_remote", move |path| {
        tag_delete_remote_blocking(path, &remote, &name)
    })
    .await
}

pub(crate) fn tag_delete_remote_blocking(
    path: &str,
    remote: &str,
    name: &str,
) -> AppResult<GitStatus> {
    ensure_repo(path)?;
    let remote = remote_name(remote)?;
    let name = tag_name(path, name)?;
    let full_ref = format!("refs/tags/{name}");
    run_git(path, &["push", "--delete", "--", remote, &full_ref])?;
    mutation_status(path)
}

fn mutation_status(path: &str) -> AppResult<GitStatus> {
    let status = status(path)?;
    cache_status(path, &status);
    Ok(status)
}

async fn finish_tag_mutation(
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-git-tag-admin-{tag}-{}-{}",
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

    fn commit(dir: &Path, name: &str, content: &str, message: &str) -> String {
        fs::write(dir.join(name), content).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-m", message]);
        head(dir)
    }

    fn head(dir: &Path) -> String {
        let output = run_git(dir.to_str().unwrap(), &["rev-parse", "HEAD"]).unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn remote_tag_oid(origin: &Path, name: &str) -> Option<String> {
        let full_ref = format!("refs/tags/{name}");
        run_git(origin.to_str().unwrap(), &["rev-parse", &full_ref])
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    fn setup_origin(tag: &str) -> (PathBuf, PathBuf) {
        let origin = temp_dir(&format!("{tag}-origin"));
        git(&origin, &["init", "--bare", "-b", "main"]);
        let repo = temp_dir(&format!("{tag}-repo"));
        init_repo(&repo);
        commit(&repo, "a.txt", "one", "c1");
        git(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        (origin, repo)
    }

    #[test]
    fn creates_tags_at_head_or_specific_commit_and_lists_annotated_tags() {
        let dir = temp_dir("create-list");
        init_repo(&dir);
        let first = commit(&dir, "a.txt", "one", "c1");
        let second = commit(&dir, "a.txt", "two", "c2");
        let root = dir.to_str().unwrap();

        tag_create_blocking(root, "v1.0.0", Some(&first)).unwrap();
        tag_create_blocking(root, "latest", None).unwrap();
        git(&dir, &["tag", "-a", "annotated", "-m", "release", &first]);
        let tags = list_tags_blocking(root).unwrap();
        assert_eq!(
            tags.iter().map(|tag| tag.name.as_str()).collect::<Vec<_>>(),
            ["annotated", "latest", "v1.0.0"]
        );
        let v1 = tags.iter().find(|tag| tag.name == "v1.0.0").unwrap();
        assert_eq!(v1.oid, first);
        assert!(!v1.annotated);
        let latest = tags.iter().find(|tag| tag.name == "latest").unwrap();
        assert_eq!(latest.oid, second);
        let annotated = tags.iter().find(|tag| tag.name == "annotated").unwrap();
        assert_eq!(annotated.oid, first);
        assert!(annotated.annotated);

        // 同名创建与非法 ref 都不会移动已有标签。
        assert!(tag_create_blocking(root, "v1.0.0", Some(&second)).is_err());
        assert!(tag_create_blocking(root, "bad..name", None).is_err());
        assert!(tag_create_blocking(root, "-option", None).is_err());
        assert_eq!(
            run_git(root, &["rev-parse", "refs/tags/v1.0.0"])
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
                .unwrap(),
            first
        );

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn create_requires_a_commit_including_on_unborn_head() {
        let dir = temp_dir("create-unborn");
        init_repo(&dir);
        assert!(tag_create_blocking(dir.to_str().unwrap(), "v1", None).is_err());
        fs::write(dir.join("a.txt"), "content").unwrap();
        git(&dir, &["add", "a.txt"]);
        assert!(tag_create_blocking(dir.to_str().unwrap(), "v1", None).is_err());
        assert!(list_tags_blocking(dir.to_str().unwrap())
            .unwrap()
            .is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn push_never_overwrites_remote_tag_and_remote_delete_preserves_local() {
        let (origin, repo) = setup_origin("push-no-force");
        let root = repo.to_str().unwrap();
        let first = head(&repo);
        tag_create_blocking(root, "v1", Some(&first)).unwrap();
        tag_push_blocking(root, "origin", "v1").unwrap();
        assert_eq!(
            remote_tag_oid(&origin, "v1").as_deref(),
            Some(first.as_str())
        );

        let second = commit(&repo, "a.txt", "two", "c2");
        tag_delete_local_blocking(root, "v1").unwrap();
        tag_create_blocking(root, "v1", Some(&second)).unwrap();
        assert!(tag_push_blocking(root, "origin", "v1").is_err());
        assert_eq!(
            remote_tag_oid(&origin, "v1").as_deref(),
            Some(first.as_str())
        );

        tag_delete_remote_blocking(root, "origin", "v1").unwrap();
        assert_eq!(remote_tag_oid(&origin, "v1"), None);
        assert_eq!(
            list_tags_blocking(root)
                .unwrap()
                .iter()
                .find(|tag| tag.name == "v1")
                .map(|tag| tag.oid.as_str()),
            Some(second.as_str())
        );

        fs::remove_dir_all(repo).unwrap();
        fs::remove_dir_all(origin).unwrap();
    }

    #[test]
    fn local_delete_does_not_touch_remote_and_validates_remote() {
        let (origin, repo) = setup_origin("local-delete");
        let root = repo.to_str().unwrap();
        let commit = head(&repo);
        tag_create_blocking(root, "release/test", Some(&commit)).unwrap();
        tag_push_blocking(root, "origin", "release/test").unwrap();
        tag_delete_local_blocking(root, "release/test").unwrap();
        assert!(list_tags_blocking(root).unwrap().is_empty());
        assert_eq!(
            remote_tag_oid(&origin, "release/test").as_deref(),
            Some(commit.as_str())
        );
        assert!(tag_push_blocking(root, "-bad-remote", "release/test").is_err());
        assert!(tag_delete_remote_blocking(root, "", "release/test").is_err());
        assert_eq!(
            remote_tag_oid(&origin, "release/test").as_deref(),
            Some(commit.as_str())
        );

        fs::remove_dir_all(repo).unwrap();
        fs::remove_dir_all(origin).unwrap();
    }
}
