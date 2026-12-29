//! glab 可能同时登录多个实例。负数 ID 在进程内按实例和用户名分配，
//! 不接受前端传入的 hostname，也不缓存令牌。
use super::*;
use std::{path::PathBuf, sync::Mutex, time::Duration};

static IDENTITIES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn failure(code: ErrorCode) -> AppError {
    AppError::coded(code, "")
}

fn binary() -> AppResult<PathBuf> {
    crate::commands::toolchain::cli_hits_on_path("glab")
        .into_iter()
        .next()
        .ok_or_else(|| failure(ErrorCode::GlabCliNotFound))
}

// glab auth status 把状态写到 stderr。--show-token 时两个管道都不能进入错误信息。
fn run(bin: &std::path::Path, args: &[&str], host: Option<&str>) -> AppResult<gh::GhOutput> {
    let mut command = gh::cli_command(bin);
    command
        .env("GLAB_CHECK_UPDATE", "false")
        .env("GLAB_PROMPT_DISABLED", "1");
    if let Some(host) = host {
        // glab api --hostname 拒绝带端口的实例。隔离当前仓库与环境中的仓库覆盖，
        // 避免 glab 依据 RepoMeow 的启动目录选择另一个实例。
        command.env("GITLAB_HOST", host).env_remove("GITLAB_REPO");
        if let Some(root) = bin.ancestors().last().filter(|p| p.is_absolute()) {
            command.current_dir(root);
        }
    }
    gh::run_cli_raw(command, args, Duration::from_secs(20)).map_err(|err| {
        failure(match err {
            gh::GhError::Timeout { .. } => ErrorCode::GlabCliTimeout,
            _ => ErrorCode::GlabCliFailed,
        })
    })
}

pub(crate) fn glab_logins(output: &str) -> impl Iterator<Item = (&str, &str)> {
    output.lines().filter_map(|line| {
        let (_, login) = line.split_once("Logged in to ")?;
        let (host, rest) = login.split_once(" as ")?;
        let user = rest.split_whitespace().next()?;
        let url = reqwest::Url::parse(&format!("https://{host}")).ok()?;
        if url.authority() != host || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        Some((host, user))
    })
}

fn auth_error(output: &str) -> AppError {
    let lower = output.to_ascii_lowercase();
    failure(
        if gh::looks_not_logged_in(output)
            || [
                "no gitlab instances have been authenticated",
                "has not been authenticated",
                "no token found",
                "401 unauthorized",
                "not authenticated",
            ]
            .iter()
            .any(|s| lower.contains(s))
        {
            ErrorCode::GlabCliNotLoggedIn
        } else {
            ErrorCode::GlabCliFailed
        },
    )
}

fn accounts(output: &str) -> AppResult<Vec<GitAccount>> {
    let mut ids = IDENTITIES.lock().unwrap_or_else(|e| e.into_inner());
    let mut result = Vec::new();
    for (host, user) in glab_logins(output) {
        let key = (host.to_string(), user.to_string());
        let index = ids.iter().position(|pair| pair == &key).unwrap_or_else(|| {
            ids.push(key);
            ids.len() - 1
        });
        result.push(GitAccount {
            id: -(index as i64) - 1,
            provider: "gitlab".into(),
            label: format!("GitLab CLI · {host}"),
            base_url: format!("https://{host}"),
            username: user.into(),
            token_preview: String::new(),
            token_invalid: false,
            created_at: 0,
            updated_at: 0,
        });
    }
    if result.is_empty() {
        return Err(auth_error(output));
    }
    Ok(result)
}

fn identity(id: i64) -> AppResult<(String, String)> {
    let index = usize::try_from(id.unsigned_abs())
        .ok()
        .and_then(|n| n.checked_sub(1));
    let ids = IDENTITIES.lock().unwrap_or_else(|e| e.into_inner());
    index
        .filter(|_| id < 0)
        .and_then(|i| ids.get(i))
        .cloned()
        .ok_or_else(|| failure(ErrorCode::AccountNotFound))
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GlabCliLogin {
    pub host: String,
    pub username: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GlabCliProbe {
    pub installed: bool,
    pub logged_in: bool,
    pub state: String,
    pub path: String,
    pub version: String,
    pub accounts: Vec<GlabCliLogin>,
    pub error: String,
}

fn probe_glab_blocking() -> GlabCliProbe {
    let bin = match binary() {
        Ok(bin) => bin,
        Err(_) => {
            return GlabCliProbe {
                installed: false,
                logged_in: false,
                state: "not_found".into(),
                path: String::new(),
                version: String::new(),
                accounts: Vec::new(),
                error: "glab not found on PATH".into(),
            }
        }
    };
    let path = bin.display().to_string();
    let version = run(&bin, &["--version"], None)
        .ok()
        .and_then(|out| out.stdout.lines().next().map(str::trim).map(str::to_string))
        .unwrap_or_default();
    let auth = run(&bin, &["auth", "status", "--all"], None).and_then(|out| {
        if !out.success && out.stderr.contains("unknown flag: --all") {
            run(&bin, &["auth", "status"], None)
        } else {
            Ok(out)
        }
    });
    match auth {
        Ok(out) => {
            let logins: Vec<GlabCliLogin> = glab_logins(&format!("{}\n{}", out.stdout, out.stderr))
                .map(|(host, username)| GlabCliLogin {
                    host: host.to_string(),
                    username: username.to_string(),
                })
                .collect();
            let logged_in = !logins.is_empty();
            GlabCliProbe {
                installed: true,
                logged_in,
                state: if logged_in { "available" } else { "logged_out" }.to_string(),
                path,
                version,
                accounts: logins,
                error: if logged_in {
                    String::new()
                } else {
                    "glab auth status reported no authenticated instance".into()
                },
            }
        }
        Err(error) => GlabCliProbe {
            installed: true,
            logged_in: false,
            state: if error.code() == "glab_cli_timeout" {
                "timeout"
            } else {
                "failed"
            }
            .to_string(),
            path,
            version,
            accounts: Vec::new(),
            error: match &error {
                AppError::Coded { message, .. } if !message.is_empty() => message.clone(),
                _ => error.code().to_string(),
            },
        },
    }
}

/// CLI `account cli-status` 专用 glab 探测:不写 GUI 缓存或 settings,外层 10 秒超时。
pub(crate) async fn probe_glab_status_for_cli() -> GlabCliProbe {
    match tokio::time::timeout(
        Duration::from_secs(10),
        tokio::task::spawn_blocking(probe_glab_blocking),
    )
    .await
    {
        Ok(Ok(probe)) => probe,
        Ok(Err(error)) => GlabCliProbe {
            installed: true,
            logged_in: false,
            state: "failed".into(),
            path: String::new(),
            version: String::new(),
            accounts: Vec::new(),
            error: error.to_string(),
        },
        Err(_) => GlabCliProbe {
            installed: true,
            logged_in: false,
            state: "timeout".into(),
            path: String::new(),
            version: String::new(),
            accounts: Vec::new(),
            error: "glab status probe timed out after 10s".into(),
        },
    }
}

#[tauri::command]
pub async fn list_glab_cli_accounts() -> AppResult<Vec<GitAccount>> {
    tokio::task::spawn_blocking(|| {
        let bin = binary()?;
        let mut out = run(&bin, &["auth", "status", "--all"], None)?;
        // 旧版默认检查所有实例，不认识 --all。
        if !out.success && out.stderr.contains("unknown flag: --all") {
            out = run(&bin, &["auth", "status"], None)?;
        }
        // 一个实例失效时命令也会退出非零，仍保留其余成功的实例。
        accounts(&format!("{}\n{}", out.stdout, out.stderr))
    })
    .await
    .map_err(|_| failure(ErrorCode::GlabCliFailed))?
}

pub(super) async fn repos(id: i64) -> AppResult<Vec<RemoteRepo>> {
    let (host, _) = identity(id)?;
    tokio::task::spawn_blocking(move || fetch_projects(&binary()?, &host))
        .await
        .map_err(|_| failure(ErrorCode::GlabCliFailed))?
}

fn fetch_projects(bin: &std::path::Path, host: &str) -> AppResult<Vec<RemoteRepo>> {
    let mut all = Vec::new();
    // 由 glab 处理 OAuth 刷新、API 端点与证书配置，分页上限与普通账号一致。
    for page in 1..=10 {
        let endpoint = format!(
            "projects?membership=true&order_by=updated_at&sort=desc&per_page=100&page={page}"
        );
        let out = run(bin, &["api", &endpoint], Some(host))?;
        if !out.success {
            return Err(auth_error(&out.stderr));
        }
        let items: Vec<serde_json::Value> =
            serde_json::from_str(&out.stdout).map_err(|_| failure(ErrorCode::GlabCliFailed))?;
        all.extend(parse_repos("gitlab", &items));
        if items.len() < 100 {
            break;
        }
    }
    Ok(all)
}

fn clone_matches(url: &str, host: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.authority() == host)
}

fn clone_token(output: &str, host: &str, user: &str) -> AppResult<String> {
    let mut logins = glab_logins(output);
    if logins.next() != Some((host, user)) || logins.next().is_some() {
        return Err(auth_error(output));
    }
    output
        .lines()
        .find_map(|line| {
            let (_, source) = line.split_once("Token found in ")?;
            let token = source.rsplit_once(": ")?.1.trim();
            (!token.is_empty() && !token.contains('*') && !token.contains(char::is_whitespace))
                .then(|| token.to_string())
        })
        .ok_or_else(|| failure(ErrorCode::GlabCliNotLoggedIn))
}

pub(crate) async fn glab_git_credentials(
    id: i64,
    url: &str,
) -> AppResult<(String, String, String)> {
    let (host, user) = identity(id)?;
    if !clone_matches(url, &host) {
        return Err(failure(ErrorCode::GlabCliHostMismatch));
    }
    tokio::task::spawn_blocking(move || {
        let out = run(
            &binary()?,
            &["auth", "status", "--hostname", &host, "--show-token"],
            None,
        )?;
        if !out.success {
            return Err(auth_error(&out.stderr));
        }
        let token = clone_token(&format!("{}\n{}", out.stdout, out.stderr), &host, &user)?;
        Ok(("gitlab".into(), user, token))
    })
    .await
    .map_err(|_| failure(ErrorCode::GlabCliFailed))?
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "gitlab.com\n  ✓ Logged in to gitlab.com as alice (keyring)\n  ✓ Token found in keyring: test-token";
    #[test]
    fn multiple_hosts_have_stable_distinct_ids_without_credentials() {
        let rows = accounts(&format!(
            "{STATUS}\n  ✓ Logged in to lab.example:8443 as bob (file)"
        ))
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].id < 0 && rows[1].id < 0);
        assert_ne!(rows[0].id, rows[1].id);
        assert_eq!(accounts(STATUS).unwrap()[0].id, rows[0].id);
        assert_eq!(
            identity(rows[1].id).unwrap(),
            ("lab.example:8443".into(), "bob".into())
        );
        assert!(!serde_json::to_string(&rows).unwrap().contains("test-token"));
        assert!(accounts(
            "no GitLab instances have been authenticated with glab; run glab auth login"
        )
        .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn projects_use_selected_port_and_paginate() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("repomeow-glab-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let bin = dir.join("glab");
        let page = serde_json::to_string(&vec![serde_json::json!({"id":1}); 100]).unwrap();
        let script = r#"#!/bin/sh
[ "$GITLAB_HOST" = "lab.example:8443" ] && [ "$1" = "api" ] || exit 1
case "$2" in
  projects*membership=true*'&page=1') echo 'FIRST_PAGE' ;;
  projects*membership=true*'&page=2') echo '[{"id":2,"path_with_namespace":"team/sub/repo","namespace":{"full_path":"team/sub"}}]' ;;
  *) exit 1 ;;
esac
"#;
        std::fs::write(&bin, script.replace("FIRST_PAGE", &page)).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let result = fetch_projects(&bin, "lab.example:8443");
        std::fs::remove_dir_all(dir).unwrap();
        let repos = result.unwrap();
        assert_eq!(repos.len(), 101);
        assert_eq!(repos[100].owner, "team/sub");
    }

    #[test]
    fn clone_requires_matching_https_host_port_and_login() {
        assert!(clone_matches(
            "https://lab.example:8443/team/r.git",
            "lab.example:8443"
        ));
        for url in [
            "https://lab.example/team/r.git",
            "https://lab.example.evil:8443/r",
            "http://lab.example:8443/r",
        ] {
            assert!(!clone_matches(url, "lab.example:8443"));
        }
        assert_eq!(
            clone_token(STATUS, "gitlab.com", "alice").unwrap(),
            "test-token"
        );
        assert!(clone_token(STATUS, "gitlab.com", "bob").is_err());
        assert!(clone_token(&STATUS.replace("test-token", "****"), "gitlab.com", "alice").is_err());
        assert!(clone_token(&format!("{STATUS}\n{STATUS}"), "gitlab.com", "alice").is_err());
    }
}
