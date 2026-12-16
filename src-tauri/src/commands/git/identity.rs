use super::*;

/// 仓库 Git 身份。effective 是提交实际使用的值,local 仅表示当前仓库覆盖;
/// inherited 预先给出删除 local 后会恢复的值,便于界面明确展示后果。
#[derive(Debug, Clone, Serialize)]
pub struct GitIdentity {
    pub name: GitIdentityField,
    pub email: GitIdentityField,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitIdentityField {
    pub effective: Option<GitIdentityValue>,
    pub local: Option<String>,
    pub inherited: Option<GitIdentityValue>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GitIdentityValue {
    pub value: String,
    /// Git 原始 scope:system/global/local/worktree/command;保留字符串以兼容未来作用域。
    pub scope: String,
    /// --show-origin 输出,通常是配置文件路径,也可能是 command line 等描述。
    pub origin: String,
}

fn ensure_identity_repo(path: &str) -> AppResult<()> {
    if open_repo(path)?.is_none() {
        return Err(not_a_repo());
    }
    Ok(())
}

fn identity_output_error(output: &Output, args: &[&str]) -> AppError {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if stderr.is_empty() { stdout } else { stderr };
    if detail.is_empty() {
        AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("args={} status={}", args.join(" "), output.status),
        )
    } else {
        friendly_git_error(&detail)
    }
}

/// 读取 user.name/email 的全部作用域。Git 对单值配置取最后一条,顺序本身即优先级。
fn read_config_values<F>(path: &str, key: &str, command: &F) -> AppResult<Vec<GitIdentityValue>>
where
    F: Fn(&str) -> Command,
{
    let args = ["config", "--show-origin", "--show-scope", "--get-all", key];
    let output = command(path).args(args).output()?;
    // git config --get 在未配置时退出 1,这不是读取失败。
    if output.status.code() == Some(1) {
        return Ok(Vec::new());
    }
    if !output.status.success() {
        return Err(identity_output_error(&output, &args));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut values = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let mut parts = line.splitn(3, '\t');
        let (Some(scope), Some(origin), Some(value)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(AppError::coded(
                ErrorCode::GitCommandFailed,
                format!("unexpected git config record for {key}: {line}"),
            ));
        };
        values.push(GitIdentityValue {
            value: value.to_string(),
            scope: scope.to_string(),
            origin: origin.to_string(),
        });
    }
    Ok(values)
}

fn identity_field(values: Vec<GitIdentityValue>) -> GitIdentityField {
    let local = values
        .iter()
        .rev()
        .find(|value| value.scope == "local")
        .map(|value| value.value.clone());
    let inherited = values
        .iter()
        .rev()
        .find(|value| value.scope != "local")
        .cloned();
    GitIdentityField {
        effective: values.last().cloned(),
        local,
        inherited,
    }
}

fn get_identity_with<F>(path: &str, command: &F) -> AppResult<GitIdentity>
where
    F: Fn(&str) -> Command,
{
    ensure_identity_repo(path)?;
    Ok(GitIdentity {
        name: identity_field(read_config_values(path, "user.name", command)?),
        email: identity_field(read_config_values(path, "user.email", command)?),
    })
}

pub(super) fn get_identity_blocking(path: &str) -> AppResult<GitIdentity> {
    get_identity_with(path, &git_command)
}

fn identity_input<'a>(value: &'a str, key: &str) -> AppResult<&'a str> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(AppError::coded(
            ErrorCode::GitCommandFailed,
            format!("{key} must be non-empty and contain no control characters; unset the local override instead"),
        ));
    }
    Ok(value)
}

fn set_identity_with<F>(
    path: &str,
    name: Option<&str>,
    email: Option<&str>,
    command: &F,
) -> AppResult<GitIdentity>
where
    F: Fn(&str) -> Command,
{
    ensure_identity_repo(path)?;
    // 先验证全部输入,避免第二个字段校验失败时第一个字段已被写入。
    let name = name
        .map(|value| identity_input(value, "user.name"))
        .transpose()?;
    let email = email
        .map(|value| identity_input(value, "user.email"))
        .transpose()?;
    for (key, value) in [("user.name", name), ("user.email", email)] {
        let Some(value) = value else {
            continue;
        };
        // 唯一写入口:显式 --local,不得退化为修改 global。
        let args = ["config", "--local", "--replace-all", key, value];
        let output = command(path).args(args).output()?;
        if !output.status.success() {
            return Err(identity_output_error(&output, &args));
        }
    }
    get_identity_with(path, command)
}

pub(super) fn set_identity_blocking(
    path: &str,
    name: Option<&str>,
    email: Option<&str>,
) -> AppResult<GitIdentity> {
    set_identity_with(path, name, email, &git_command)
}

fn unset_identity_with<F>(
    path: &str,
    name: bool,
    email: bool,
    command: &F,
) -> AppResult<GitIdentity>
where
    F: Fn(&str) -> Command,
{
    ensure_identity_repo(path)?;
    for (enabled, key) in [(name, "user.name"), (email, "user.email")] {
        if !enabled {
            continue;
        }
        // --unset-all 同时清理误配置的多个本地值;不存在时退出 5,按幂等成功处理。
        let args = ["config", "--local", "--unset-all", key];
        let output = command(path).args(args).output()?;
        if !output.status.success() && output.status.code() != Some(5) {
            return Err(identity_output_error(&output, &args));
        }
    }
    get_identity_with(path, command)
}

pub(super) fn unset_identity_blocking(
    path: &str,
    name: bool,
    email: bool,
) -> AppResult<GitIdentity> {
    unset_identity_with(path, name, email, &git_command)
}

#[tauri::command]
pub async fn get_git_identity(path: String) -> AppResult<GitIdentity> {
    run_blocking(move || get_identity_blocking(&path)).await
}

/// 仅设置传入的字段;None 表示保持原配置/继承关系,不会顺手创建另一字段的本地覆盖。
#[tauri::command]
pub async fn set_git_identity(
    path: String,
    name: Option<String>,
    email: Option<String>,
) -> AppResult<GitIdentity> {
    run_blocking(move || set_identity_blocking(&path, name.as_deref(), email.as_deref())).await
}

/// 删除选中的本地覆盖并返回最新继承状态;不修改 system/global/worktree 配置。
#[tauri::command]
pub async fn unset_git_identity(path: String, name: bool, email: bool) -> AppResult<GitIdentity> {
    run_blocking(move || unset_identity_blocking(&path, name, email)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct Fixture {
        root: PathBuf,
        global: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "repomeow-identity-{tag}-{}-{}",
                std::process::id(),
                crate::time_util::now_ts_nanos()
            ));
            fs::create_dir_all(&root).unwrap();
            let global = root.join("global.gitconfig");
            fs::write(
                &global,
                "[user]\n\tname = Global User\n\temail = global@example.com\n",
            )
            .unwrap();
            let repo = root.join("repo");
            fs::create_dir(&repo).unwrap();
            let output = git_command(repo.to_str().unwrap())
                .args(["init", "-b", "main"])
                .output()
                .unwrap();
            assert!(output.status.success());
            Self { root: repo, global }
        }

        fn command(&self) -> impl Fn(&str) -> Command + '_ {
            move |path| {
                let mut command = git_command(path);
                command
                    .env("GIT_CONFIG_GLOBAL", &self.global)
                    .env("GIT_CONFIG_NOSYSTEM", "1");
                command
            }
        }

        fn path(&self) -> &str {
            self.root.to_str().unwrap()
        }

        fn get(&self) -> AppResult<GitIdentity> {
            get_identity_with(self.path(), &self.command())
        }

        fn set(&self, name: Option<&str>, email: Option<&str>) -> AppResult<GitIdentity> {
            set_identity_with(self.path(), name, email, &self.command())
        }

        fn unset(&self, name: bool, email: bool) -> AppResult<GitIdentity> {
            unset_identity_with(self.path(), name, email, &self.command())
        }
    }

    fn effective(field: &GitIdentityField) -> &GitIdentityValue {
        field.effective.as_ref().unwrap()
    }

    #[test]
    fn reports_scope_origin_and_local_override() {
        let fixture = Fixture::new("sources");
        let initial = fixture.get().unwrap();
        assert_eq!(effective(&initial.name).value, "Global User");
        assert_eq!(effective(&initial.name).scope, "global");
        assert!(effective(&initial.name).origin.contains("global.gitconfig"));
        assert_eq!(initial.name.local, None);

        let local = fixture.set(Some("Repo User"), None).unwrap();
        assert_eq!(local.name.local.as_deref(), Some("Repo User"));
        assert_eq!(effective(&local.name).scope, "local");
        assert_eq!(local.name.inherited.unwrap().value, "Global User");
        // 未修改的 email 继续保持全局继承,不被保存操作顺带变成本地覆盖。
        assert_eq!(local.email.local, None);
        assert_eq!(effective(&local.email).scope, "global");
    }

    #[test]
    fn unset_restores_inheritance_without_touching_global() {
        let fixture = Fixture::new("inheritance");
        let before = fs::read(&fixture.global).unwrap();
        fixture
            .set(Some("Repo User"), Some("repo@example.com"))
            .unwrap();
        assert_eq!(
            fixture.get().unwrap().email.local.as_deref(),
            Some("repo@example.com")
        );

        let restored_name = fixture.unset(true, false).unwrap();
        assert_eq!(restored_name.name.local, None);
        assert_eq!(effective(&restored_name.name).value, "Global User");
        assert_eq!(effective(&restored_name.name).scope, "global");
        assert_eq!(
            restored_name.email.local.as_deref(),
            Some("repo@example.com")
        );

        let restored_all = fixture.unset(false, true).unwrap();
        assert_eq!(effective(&restored_all.email).value, "global@example.com");
        assert_eq!(restored_all.email.local, None);
        assert_eq!(fs::read(&fixture.global).unwrap(), before);
        // 重复删除保持幂等,仍不得写全局。
        fixture.unset(true, true).unwrap();
        assert_eq!(fs::read(&fixture.global).unwrap(), before);
    }

    #[test]
    fn validates_all_values_before_any_write() {
        let fixture = Fixture::new("validation");
        let before = fs::read(&fixture.global).unwrap();
        assert!(fixture.set(Some("Valid"), Some("")).is_err());
        assert_eq!(fixture.get().unwrap().name.local, None);
        assert_eq!(fixture.get().unwrap().email.local, None);
        assert!(fixture.set(Some("bad\nname"), None).is_err());
        assert_eq!(fs::read(&fixture.global).unwrap(), before);
    }

    #[test]
    fn rejects_non_repository() {
        let root = std::env::temp_dir().join(format!(
            "repomeow-identity-not-repo-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let error = get_identity_blocking(root.to_str().unwrap()).unwrap_err();
        assert!(error.is_code(ErrorCode::NotGitRepository));
    }

    #[test]
    fn local_config_path_is_repository_owned() {
        let fixture = Fixture::new("local-path");
        fixture.set(Some("Repo User"), None).unwrap();
        let local = fixture.root.join(".git").join("config");
        let text = fs::read_to_string(local).unwrap();
        assert!(text.contains("Repo User"));
        assert!(!fs::read_to_string(&fixture.global)
            .unwrap()
            .contains("Repo User"));
    }
}
