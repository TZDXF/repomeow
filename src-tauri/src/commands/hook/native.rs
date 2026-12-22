//! 原生 Git hooks 探测(区分 RepoMeow 应用事件 Hook 与 Git 自身 hooks)。

use std::path::{Path, PathBuf};

use crate::commands::git::git_command;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{NativeGitHookEntry, NativeGitHooksInfo};
use crate::path_util::clean_str;

const COMMON_HOOK_NAMES: [&str; 14] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-push",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "post-rewrite",
    "pre-applypatch",
    "post-applypatch",
    "applypatch-msg",
    "pre-auto-gc",
    "post-update",
];

/// 探测 path 所在仓库的 Git hooks 目录、core.hooksPath 与常见 hook 文件的存在/可执行状态。
pub(crate) fn native_git_hooks(path: &str) -> AppResult<NativeGitHooksInfo> {
    let base_clean = clean_str(path);
    let base = Path::new(&base_clean);
    if !base.is_dir() {
        return Err(AppError::coded(ErrorCode::InvalidPath, base_clean));
    }

    // 未处于 Git 仓库时静默返回空态,避免项目页探测时弹错误 toast。
    let inside_repo = git_command(&base_clean)
        .args(["rev-parse", "--git-dir"])
        .output()
        .is_ok_and(|out| out.status.success());
    if !inside_repo {
        return Ok(NativeGitHooksInfo {
            hooks_dir: String::new(),
            core_hooks_path: None,
            hooks: build_entries("", base),
        });
    }

    let core_hooks_path = git_command(&base_clean)
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| {
            let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if value.is_empty() {
                None
            } else {
                Some(value)
            }
        });

    // `rev-parse --git-path hooks` 已按 core.hooksPath 语义解析,相对路径相对 `-C` 目录拼接。
    let hooks_dir_path = git_command(&base_clean)
        .args(["rev-parse", "--git-path", "hooks"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| {
            let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if raw.is_empty() {
                return None;
            }
            let candidate = PathBuf::from(&raw);
            let candidate = if candidate.is_absolute() {
                candidate
            } else {
                base.join(candidate)
            };
            Some(normalize_dir_string(&candidate))
        })
        .unwrap_or_default();

    let hooks = build_entries(&hooks_dir_path, base);
    Ok(NativeGitHooksInfo {
        hooks_dir: hooks_dir_path,
        core_hooks_path,
        hooks,
    })
}

fn normalize_dir_string(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    // Windows canonicalize 会加 `\\?\` 前缀,返回给前端前剥掉。
    clean_str(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn build_entries(hooks_dir: &str, base: &Path) -> Vec<NativeGitHookEntry> {
    COMMON_HOOK_NAMES
        .iter()
        .map(|name| {
            let hook_path = if hooks_dir.is_empty() {
                base.join(".git").join("hooks").join(name)
            } else {
                Path::new(hooks_dir).join(name)
            };
            let exists = hook_path.is_file();
            NativeGitHookEntry {
                name: (*name).to_string(),
                path: clean_str(&hook_path.to_string_lossy()),
                exists,
                executable: exists && is_executable(&hook_path),
            }
        })
        .collect()
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "repomeow-native-hooks-{label}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let out = git_command(&dir.to_string_lossy())
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {:?}",
            out.stderr
        );
    }

    fn write_hook(path: &Path) {
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn detects_default_and_custom_hooks_dir() {
        let dir = temp_dir("repo");
        let path_str = dir.to_string_lossy().to_string();
        run_git(&dir, &["init", "-q"]);

        let initial = native_git_hooks(&path_str).unwrap();
        assert!(initial.core_hooks_path.is_none());
        assert!(
            initial.hooks_dir.ends_with(".git/hooks") || initial.hooks_dir.ends_with(".git\\hooks")
        );
        let pre_commit = initial
            .hooks
            .iter()
            .find(|h| h.name == "pre-commit")
            .unwrap();
        assert!(!pre_commit.exists);
        assert!(!pre_commit.executable);

        let default_hook = Path::new(&initial.hooks_dir).join("pre-commit");
        write_hook(&default_hook);
        let with_default = native_git_hooks(&path_str).unwrap();
        let pre_commit = with_default
            .hooks
            .iter()
            .find(|h| h.name == "pre-commit")
            .unwrap();
        assert!(pre_commit.exists);
        assert!(pre_commit.executable);

        fs::create_dir_all(dir.join("custom-hooks")).unwrap();
        write_hook(&dir.join("custom-hooks").join("pre-push"));
        run_git(&dir, &["config", "core.hooksPath", "custom-hooks"]);
        let custom = native_git_hooks(&path_str).unwrap();
        assert_eq!(custom.core_hooks_path.as_deref(), Some("custom-hooks"));
        assert!(custom.hooks_dir.ends_with("custom-hooks"));
        let pre_push = custom.hooks.iter().find(|h| h.name == "pre-push").unwrap();
        assert!(pre_push.exists);
        assert!(pre_push.executable);
        let canonical_dir = dir.canonicalize().unwrap();
        assert_eq!(
            pre_push.path,
            clean_str(
                &canonical_dir
                    .join("custom-hooks")
                    .join("pre-push")
                    .to_string_lossy()
            )
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_repo_is_empty_and_missing_dir_is_invalid() {
        let dir = temp_dir("plain");
        let info = native_git_hooks(&dir.to_string_lossy()).unwrap();
        assert!(info.hooks_dir.is_empty());
        assert!(info.core_hooks_path.is_none());
        assert!(info.hooks.iter().all(|h| !h.exists && !h.executable));

        let missing = dir.join("missing");
        let err = native_git_hooks(&missing.to_string_lossy()).unwrap_err();
        assert!(err.is_code(ErrorCode::InvalidPath));
        let _ = fs::remove_dir_all(&dir);
    }
}
