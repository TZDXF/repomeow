use super::*;
use crate::db::{self, Db};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::EditorKind;
use std::collections::HashMap;
use std::process::Command;
use tauri::{AppHandle, State};
/// 拒绝会被 cmd.exe 二次解释的路径。
#[cfg(windows)]
pub(super) fn validate_cmd_path(path: &str) -> AppResult<()> {
    if path.chars().any(|c| {
        matches!(
            c,
            '"' | '%' | '!' | '&' | '|' | '<' | '>' | '^' | '\r' | '\n'
        )
    }) {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            "path contains cmd metacharacters",
        ));
    }
    Ok(())
}

pub(crate) fn open_explorer(path: &str) -> AppResult<()> {
    #[cfg(windows)]
    Command::new("explorer").arg(path).spawn()?;
    #[cfg(target_os = "macos")]
    Command::new("open").arg(path).spawn()?;
    #[cfg(all(not(windows), not(target_os = "macos")))]
    return Err(AppError::coded(ErrorCode::FileManagerNotSupported, ""));
    Ok(())
}

/// 渲染用户配置的打开命令。{path} 经环境变量(REPOMEOW_OPEN_PATH)传入 shell,
/// 文本中只保留对应的引用占位符,避免直接拼接用户路径;
/// {line} 走文本内插(参数类型 u32,无注入面)。
/// 未使用 {path} 时在命令末尾追加引用后的路径占位符,保留简洁配置方式。
pub(super) fn render_custom_open_command(command: &str, line: Option<u32>) -> String {
    let path_var = if cfg!(windows) {
        "\"%REPOMEOW_OPEN_PATH%\""
    } else {
        "\"$REPOMEOW_OPEN_PATH\""
    };
    let line = line
        .filter(|n| *n > 0)
        .map_or_else(String::new, |n| n.to_string());
    let has_path = command.contains("{path}");
    let rendered = command.replace("{path}", path_var).replace("{line}", &line);
    if has_path {
        rendered
    } else {
        format!("{rendered} {path_var}")
    }
}

#[cfg(windows)]
pub(super) fn custom_open_cmdline(rendered: &str) -> String {
    format!("/C {rendered}")
}

/// 用用户配置的 shell 命令打开文件或目录。命令模板支持 {path} 与 {line};
/// 不含 {path} 时自动在末尾追加目标路径(以 %REPOMEOW_OPEN_PATH% 占位符引用,
/// 实际路径在子进程 env 中)。
/// 入口用 path_util::clean 归一化(去尾斜杠、统一分隔符),与 STATUS_CACHE / WALK_CACHE
/// 等共享 key 规范,避免 ad-hoc 路径写法绕过 exists 校验。
#[tauri::command]
pub fn open_with_custom_command(path: String, command: String, line: Option<u32>) -> AppResult<()> {
    // 路径归一化后再校验存在性;空串、纯空白、未归一化形态都进同一闸口
    let normalized = crate::path_util::clean_str(&path);
    if normalized.is_empty() || !std::path::Path::new(&normalized).exists() {
        return Err(AppError::coded(ErrorCode::InvalidPath, path));
    }
    let command = command.trim();
    if command.is_empty() {
        return Err(AppError::coded(ErrorCode::CustomOpenCommandRequired, ""));
    }
    let rendered = render_custom_open_command(command, line);
    #[cfg(windows)]
    {
        validate_cmd_path(&normalized)?;
        // `args(["/C", &rendered])` 会把整条 `code "路径"` 再包成一个参数,
        // cmd 随后按自己的首尾引号规则重解释,导致裸 CLI 命令收不到路径。
        // raw_arg 保留 `/C <完整命令>` 的原始命令尾部,与用户在 cmd 中手动输入一致。
        hidden(Command::new("cmd"))
            .raw_arg(custom_open_cmdline(&rendered))
            .env("REPOMEOW_OPEN_PATH", &normalized)
            .spawn()?;
    }
    #[cfg(not(windows))]
    {
        Command::new("sh")
            .args(["-c", &rendered])
            .env("REPOMEOW_OPEN_PATH", &normalized)
            .spawn()?;
    }
    Ok(())
}

/// 纯 PATH 探测:Windows 用 where,其他平台用 which。
/// 不用 `<cli> --version` —— JetBrains 系启动器收到 --version 可能直接拉起 GUI。
pub(super) fn command_on_path(cli: &str) -> bool {
    #[cfg(windows)]
    let probe = hidden(Command::new("where")).arg(cli).output();
    #[cfg(not(windows))]
    let probe = Command::new("which").arg(cli).output();
    matches!(probe, Ok(out) if out.status.success())
}

#[tauri::command]
pub fn open_with(app: AppHandle, path: String, kind: EditorKind) -> AppResult<()> {
    if !std::path::Path::new(&path).is_dir() {
        return Err(AppError::coded(ErrorCode::InvalidPath, path));
    }
    match kind {
        EditorKind::Explorer => open_explorer(&path),
        EditorKind::Terminal => spawn_terminal(&app, &path, "Terminal", None, resolve_shell(&app)),
        EditorKind::Chatgpt | EditorKind::Zcode => {
            open_deep_link_editor(kind, &path).ok_or_else(|| deep_link_unknown_error(kind))?
        }
        EditorKind::Claude => open_claude_desktop(&path),
        other => match open_in_kind(other, &path, None) {
            Some(result) => result,
            None => Err(AppError::coded(
                ErrorCode::OpenMethodUnknown,
                format!("{other:?}"),
            )),
        },
    }
}

/// 用指定编辑器打开文件(可选行号定位)或目录,提交详情"在 IDE 打开"用。
/// 与 open_with 的区别:允许文件路径;行号语法按各编辑器 CLI 约定构造,
/// 不支持行号的编辑器降级为仅打开文件;explorer 选中文件、terminal 在父目录开终端
#[tauri::command]
pub fn open_in_editor(
    app: AppHandle,
    path: String,
    kind: EditorKind,
    line: Option<u32>,
) -> AppResult<()> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(AppError::coded(ErrorCode::InvalidPath, path));
    }
    match kind {
        EditorKind::Explorer => {
            if p.is_file() {
                open_explorer_reveal(&path)
            } else {
                open_explorer(&path)
            }
        }
        EditorKind::Terminal => {
            let dir = if p.is_dir() {
                path.as_str()
            } else {
                p.parent().and_then(|d| d.to_str()).unwrap_or(&path)
            };
            spawn_terminal(&app, dir, "Terminal", None, resolve_shell(&app))
        }
        EditorKind::Chatgpt | EditorKind::Zcode => {
            let dir = workspace_dir_for_gui(p, &path);
            open_deep_link_editor(kind, dir).ok_or_else(|| deep_link_unknown_error(kind))?
        }
        EditorKind::Claude => open_claude_desktop(&path),
        other => match open_in_kind(other, &path, line) {
            Some(result) => result,
            None => Err(AppError::coded(
                ErrorCode::OpenMethodUnknown,
                format!("{other:?}"),
            )),
        },
    }
}

/// 编辑器 CLI 的打开参数:带行号时按各 CLI 语法拼接,无行号时仅传路径。
/// VSCode 系用 `-g file:line`(-g 复用已有窗口);Zed / Sublime 直接 `file:line`;
/// JetBrains 系启动器与 Xcode 的 `xed` 用 `--line <n> <path>`
pub(super) fn editor_open_args(kind: EditorKind, path: &str, line: Option<u32>) -> Vec<String> {
    match line {
        Some(n) if n > 0 => match kind {
            EditorKind::Vscode
            | EditorKind::Cursor
            | EditorKind::Windsurf
            | EditorKind::Trae
            | EditorKind::Vscodium
            | EditorKind::Kiro
            | EditorKind::Devin => vec!["-g".into(), format!("{path}:{n}")],
            EditorKind::Zed | EditorKind::Sublime => vec![format!("{path}:{n}")],
            _ => vec!["--line".into(), n.to_string(), path.into()],
        },
        _ => vec![path.into()],
    }
}

/// 在文件管理器中选中文件(而非仅打开所在目录)
#[cfg(windows)]
pub(super) fn open_explorer_reveal(path: &str) -> AppResult<()> {
    // explorer /select, 对正斜杠路径处理不佳,统一为反斜杠(前端拼接 git 相对路径用的是 "/")
    Command::new("explorer")
        .arg(format!(
            "/select,{}",
            crate::path_util::to_native_separator(path)
        ))
        .spawn()?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn open_explorer_reveal(path: &str) -> AppResult<()> {
    Command::new("open").arg("-R").arg(path).spawn()?;
    Ok(())
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub(super) fn open_explorer_reveal(path: &str) -> AppResult<()> {
    // 无通用"选中文件"语义,退化为打开所在目录
    let dir = std::path::Path::new(path)
        .parent()
        .and_then(|d| d.to_str())
        .unwrap_or(path);
    open_explorer(dir)
}

/// macOS:应用目录枚举 + CLI(PATH)探测 + AppleScript 兜底,合并成一份可用性表。
/// 三个来源互补:应用目录覆盖「只装了 .app、CLI 不在 GUI 的 PATH」的绝大多数情况;
/// CLI 覆盖 Homebrew/自定义安装且已在 PATH 的情况;AppleScript 覆盖装在非常规目录
/// (外置盘、`~/Downloads` 里拖过的 app)。任一命中即视为可用。
#[cfg(target_os = "macos")]
pub(super) fn detect_editors_macos(env_app_dirs: Option<&str>) -> HashMap<String, bool> {
    let mut bundles = macos_app_bundles(env_app_dirs);
    let mut map = HashMap::new();
    for (kind, id, cli) in EDITOR_CLI_TABLE {
        // 应用目录优先:先看有没有 bundle;没有再看 PATH 上的 CLI;
        // 都没有时再用 AppleScript 问系统(最慢,只在前面都失败时跑);
        // AppleScript 命中的 bundle 并入清单,供后续 kind 复用(同一目录下的多个 IDE)
        let found =
            if macos_apps::bundle_for_kind(*kind, &bundles).is_some() || command_on_path(cli) {
                true
            } else if let Some(bundle) = applescript_app_bundle(*kind) {
                bundles = macos_apps::merge_bundles(&bundles, vec![bundle]);
                true
            } else {
                false
            };
        map.insert(id.to_string(), found);
    }
    for (kind, id, _) in DEEP_LINK_EDITOR_TABLE {
        let found = if macos_apps::bundle_for_kind(*kind, &bundles).is_some() {
            true
        } else if let Some(bundle) = applescript_app_bundle(*kind) {
            bundles = macos_apps::merge_bundles(&bundles, vec![bundle]);
            true
        } else {
            false
        };
        map.insert(id.to_string(), found);
    }
    map.insert("claude".to_string(), claude_cli_path().is_some());
    map
}

/// 枚举本机应用 bundle(标准目录 + `REPOMEOW_MAC_APP_DIRS` 追加目录)。
/// 探测与「打开」共用这一个入口,避免两处目录清单不一致。
#[cfg(target_os = "macos")]
fn macos_app_bundles(env_app_dirs: Option<&str>) -> Vec<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let mut dirs = macos_apps::bundle_search_dirs(home.as_deref());
    macos_apps::extend_with_env_dirs(&mut dirs, env_app_dirs);
    macos_apps::collect_app_bundles(&dirs)
}

/// 某打开方式在本机应用目录里的 .app(没有返回 None)。
/// 供探测与「CLI 不在 PATH 时直接按 bundle 打开」使用。
#[cfg(target_os = "macos")]
pub(crate) fn macos_app_bundle(kind: EditorKind) -> Option<std::path::PathBuf> {
    let env = std::env::var(macos_apps::APP_DIRS_ENV).ok();
    let bundles = macos_app_bundles(env.as_deref());
    if let Some(bundle) = macos_apps::bundle_for_kind(kind, &bundles) {
        return Some(bundle);
    }
    // 标准目录里没有:交给 AppleScript(LaunchServices 知道装在哪),并用
    // `merge_bundles` 按 bundle 标识确认它与已知清单不是同一份安装
    let fallback = applescript_app_bundle(kind)?;
    let merged = macos_apps::merge_bundles(&bundles, vec![fallback.clone()]);
    merged
        .iter()
        .find(|path| macos_apps::same_bundle(path, &fallback))
        .cloned()
        .or(Some(fallback))
}

/// macOS 打开:CLI 不可用时直接 `open -a <bundle>`(只有 .app 的编辑器必须能打开)。
#[cfg(target_os = "macos")]
fn open_via_bundle(bundle: &std::path::Path, path: &str) -> AppResult<()> {
    Command::new("open")
        .arg("-a")
        .arg(bundle)
        .arg(path)
        .spawn()?;
    Ok(())
}

/// 打开文件/目录的落地动作(explorer / terminal 之外)。
///
/// **平台分流必须是编译期 `#[cfg]`,不能用 `cfg!()`**:`cfg!()` 是运行时布尔值,
/// 两个分支都会参与编译,于是只在 macOS 存在的 `macos_app_bundle` / `open_via_bundle`
/// 会在 Windows 目标上变成未解析符号(CI 的 Rust job 正是在这里失败)。
///
/// macOS:CLI 在 PATH 上时走 CLI;否则按应用目录里的 bundle 打开
/// (行号语法只对 CLI 成立,此时退化为仅打开文件)。
/// 返回 None 表示该 kind 没有任何 CLI 登记(调用方报「未知的打开方式」)。
fn deep_link_unknown_error(kind: EditorKind) -> AppError {
    AppError::coded(ErrorCode::OpenMethodUnknown, format!("{kind:?}"))
}

/// 深链 / 桌面 GUI 打开方式只接工作区目录:传文件路径时取其所在目录。
fn workspace_dir_for_gui<'a>(p: &'a std::path::Path, raw: &'a str) -> &'a str {
    if p.is_dir() {
        raw
    } else {
        p.parent().and_then(|d| d.to_str()).unwrap_or(raw)
    }
}

/// 用 Claude Code CLI 的 `--desktop` 在 Claude Desktop GUI 中打开当前目录。
/// 官方约定:只传 `--desktop`(不带 prompt 与位置参数),目标目录通过子进程 cwd 传入,
/// 交给 Claude Desktop 后 CLI 进程自行退出。不支持行号定位,文件路径落到所在目录。
fn open_claude_desktop(path: &str) -> AppResult<()> {
    let dir = std::path::Path::new(path);
    let dir = workspace_dir_for_gui(dir, path);
    let exe = claude_cli_path()
        .ok_or_else(|| AppError::coded(ErrorCode::OpenMethodUnknown, "claude".to_string()))?;
    let mut cmd = hidden(Command::new(exe));
    cmd.arg("--desktop")
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::commands::toolchain::apply_child_path(&mut cmd);
    cmd.spawn()?;
    Ok(())
}

fn open_deep_link_editor(kind: EditorKind, path: &str) -> Option<AppResult<()>> {
    let url = deep_link_url(kind, path)?;
    Some(open_deep_link_url(&url))
}

#[cfg(target_os = "macos")]
fn open_in_kind(kind: EditorKind, path: &str, line: Option<u32>) -> Option<AppResult<()>> {
    if kind == EditorKind::Claude {
        return Some(open_claude_desktop(path));
    }
    if deep_link_editor_scheme(kind).is_some() {
        return open_deep_link_editor(kind, path);
    }
    if let Some(cli) = cli_command(kind) {
        if command_on_path(cli) {
            return Some(open_editor_cli(kind, cli, path, line));
        }
    }
    Some(match macos_app_bundle(kind) {
        Some(bundle) => open_via_bundle(&bundle, path),
        None => Err(AppError::coded(
            ErrorCode::OpenMethodUnknown,
            format!("{kind:?}"),
        )),
    })
}

/// 非 macOS:行为与修复前完全一致 —— 只用 CLI 直接 spawn,不探测应用目录。
#[cfg(not(target_os = "macos"))]
fn open_in_kind(kind: EditorKind, path: &str, line: Option<u32>) -> Option<AppResult<()>> {
    if kind == EditorKind::Claude {
        return Some(open_claude_desktop(path));
    }
    if deep_link_editor_scheme(kind).is_some() {
        return open_deep_link_editor(kind, path);
    }
    cli_command(kind).map(|cli| open_editor_cli(kind, cli, path, line))
}

/// 按 CLI 打开:Windows 经 `cmd /C` 且先校验路径,Unix 直接 spawn。
fn open_editor_cli(kind: EditorKind, cli: &str, path: &str, line: Option<u32>) -> AppResult<()> {
    let args = editor_open_args(kind, path, line);
    #[cfg(windows)]
    {
        validate_cmd_path(path)?;
        let mut full = vec!["/C".to_string(), cli.to_string()];
        full.extend(args);
        hidden(Command::new("cmd")).args(&full).spawn()?;
    }
    #[cfg(not(windows))]
    Command::new(cli).args(&args).spawn()?;
    Ok(())
}

/// AppleScript 兜底:问系统「这个 app 装在哪」,返回 bundle 路径。
/// 覆盖装在非常规目录(外置盘、`~/Downloads` 里拖过的 app)且不登记在标准目录的情况。
/// 只在应用目录枚举未命中时调用,避免每个 kind 都起一个子进程拖慢探测。
#[cfg(target_os = "macos")]
fn applescript_app_bundle(kind: EditorKind) -> Option<std::path::PathBuf> {
    macos_apps::display_names(kind).iter().find_map(|name| {
        let script = format!(
            "POSIX path of (path to application \"{}\")",
            name.replace('\"', "")
        );
        let output = Command::new("osascript")
            .args(["-e", &script])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        macos_apps::parse_applescript_bundle_path(&String::from_utf8_lossy(&output.stdout))
            .filter(|bundle| macos_apps::is_app_bundle(bundle))
    })
}

/// 缓存完整性校验:当前所有内置非平台固有 kind 的键都必须存在。
/// 即使缓存键版本号相同(如开发期同版本连续加了新 kind),缺键的部分缓存
/// 也不能直接用——前端对缺失键无法区分「未安装」与「未探测」。
fn editor_availability_keys_complete(map: &HashMap<String, bool>) -> bool {
    EDITOR_CLI_TABLE
        .iter()
        .map(|(_, id, _)| *id)
        .chain(DEEP_LINK_EDITOR_TABLE.iter().map(|(_, id, _)| *id))
        .chain(std::iter::once("claude"))
        .all(|id| map.contains_key(id))
}

/// 探测所有命令类编辑器的可用性,结果以 JSON 缓存进 settings(仅首次真实探测)。
/// macOS 走 `detect_editors_macos`(应用目录优先);其他平台沿用纯 PATH 探测。
#[tauri::command]
pub async fn detect_editors(db: State<'_, Db>) -> AppResult<HashMap<String, bool>> {
    detect_editors_with(&db, real_editor_probe).await
}

/// 仅串行化编辑器探测。首次探测可能启动多个系统进程，不能占用 UI 线程或数据库锁。
pub(super) async fn detect_editors_with(
    db: &Db,
    probe: impl FnOnce() -> HashMap<String, bool> + Send + 'static,
) -> AppResult<HashMap<String, bool>> {
    static PROBE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = PROBE.lock().await;
    {
        let conn = db.0.lock().unwrap();
        for legacy in LEGACY_EDITORS_SETTING_KEYS {
            conn.execute("DELETE FROM settings WHERE key = ?1", [legacy])?;
        }
        if let Some(cached) = db::get_setting(&conn, EDITORS_SETTING_KEY)? {
            if let Ok(map) = serde_json::from_str::<HashMap<String, bool>>(&cached) {
                if editor_availability_keys_complete(&map) {
                    return Ok(map);
                }
            }
        }
    }
    let map = tokio::task::spawn_blocking(probe)
        .await
        .map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))?;
    let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
    db::set_setting(&db.0.lock().unwrap(), EDITORS_SETTING_KEY, &json)?;
    Ok(map)
}

/// 真实探测:macOS 应用目录优先,其他平台只看 PATH
fn real_editor_probe() -> HashMap<String, bool> {
    #[cfg(target_os = "macos")]
    {
        detect_editors_macos(std::env::var(macos_apps::APP_DIRS_ENV).ok().as_deref())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut map: HashMap<String, bool> = EDITOR_CLI_TABLE
            .iter()
            .map(|(_, id, cli)| (id.to_string(), command_on_path(cli)))
            .collect();
        for (kind, id, scheme) in DEEP_LINK_EDITOR_TABLE {
            let found = url_scheme_handler_registered(scheme)
                || cli_command(*kind).is_some_and(command_on_path);
            map.insert(id.to_string(), found);
        }
        map.insert("claude".to_string(), claude_cli_path().is_some());
        map
    }
}

/// 深链打开方式在本机是否可用:Windows 查 URL 协议注册的打开命令键;
/// Linux 查 xdg-mime 是否有关联 handler。Windows 不依赖 exe 固定安装路径,
/// 也不启动 GUI 进程(与 cli_command 的 where/which 探测同样零副作用)。
#[cfg(windows)]
fn url_scheme_handler_registered(scheme: &str) -> bool {
    ["HKCU\\Software\\Classes", "HKLM\\Software\\Classes"]
        .iter()
        .any(|root| {
            hidden(Command::new("reg"))
                .args(["query", &format!("{root}\\{scheme}\\shell\\open\\command")])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn url_scheme_handler_registered(scheme: &str) -> bool {
    Command::new("xdg-mime")
        .args(["query", "default", &format!("x-scheme-handler/{scheme}")])
        .output()
        .is_ok_and(|out| {
            out.status.success() && !out.stdout.is_empty() && {
                out.stdout.iter().any(|b| !b.is_ascii_whitespace())
            }
        })
}

/// Windows:从 URL 协议注册的 shell/open/command 解析目标 exe 路径(供图标提取)。
#[cfg(windows)]
pub(crate) fn protocol_handler_exe_path(scheme: &str) -> Option<std::path::PathBuf> {
    for root in ["HKCU\\Software\\Classes", "HKLM\\Software\\Classes"] {
        let output = hidden(Command::new("reg"))
            .args([
                "query",
                &format!("{root}\\{scheme}\\shell\\open\\command"),
                "/ve",
            ])
            .output();
        let Ok(out) = output else { continue };
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(command) = text
            .lines()
            .find_map(|line| line.split_once("REG_SZ").map(|(_, v)| v.trim()))
        {
            if let Some(exe) = exe_path_from_command_line(command) {
                return Some(exe);
            }
        }
    }
    None
}

/// 从协议命令行提取 exe:优先取双引号包裹段,否则截取到首个 `.exe`(大小写不敏感)。
#[cfg(any(windows, test))]
pub(crate) fn exe_path_from_command_line(command: &str) -> Option<std::path::PathBuf> {
    let trimmed = command.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some((quoted, _)) = rest.split_once('"') {
            if quoted.to_ascii_lowercase().ends_with(".exe") {
                return Some(std::path::PathBuf::from(quoted));
            }
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    let pos = lower.find(".exe")?;
    Some(std::path::PathBuf::from(&trimmed[..pos + 4]))
}
