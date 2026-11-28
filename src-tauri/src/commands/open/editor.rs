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

/// 通过编辑器 CLI 打开目录(命令需在 PATH 中)
pub(super) fn open_editor(cli: &str, path: &str) -> AppResult<()> {
    #[cfg(windows)]
    validate_cmd_path(path)?;
    #[cfg(windows)]
    hidden(Command::new("cmd"))
        .args(["/C", cli, path])
        .spawn()?;
    #[cfg(not(windows))]
    Command::new(cli).arg(path).spawn()?;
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
        EditorKind::Terminal => spawn_terminal(&path, "Terminal", None, resolve_shell(&app)),
        other => match macos_open(other, &path) {
            Some(result) => result,
            None => match cli_command(other) {
                Some(cli) => open_editor(cli, &path),
                None => Err(AppError::coded(
                    ErrorCode::OpenMethodUnknown,
                    format!("{other:?}"),
                )),
            },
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
            spawn_terminal(dir, "Terminal", None, resolve_shell(&app))
        }
        other => match cli_command(other) {
            // macOS:CLI 不在 PATH 时按 bundle 打开(行号语法只对 CLI 成立,退化为仅打开文件)
            Some(cli) if cfg!(target_os = "macos") && !command_on_path(cli) => {
                match macos_app_bundle(other) {
                    Some(bundle) => open_via_bundle(&bundle, &path),
                    None => Err(AppError::coded(
                        ErrorCode::OpenMethodUnknown,
                        format!("{other:?}"),
                    )),
                }
            }
            Some(cli) => {
                let args = editor_open_args(other, &path, line);
                #[cfg(windows)]
                {
                    validate_cmd_path(&path)?;
                    let mut full = vec!["/C".to_string(), cli.to_string()];
                    full.extend(args);
                    hidden(Command::new("cmd")).args(&full).spawn()?;
                }
                #[cfg(not(windows))]
                Command::new(cli).args(&args).spawn()?;
                Ok(())
            }
            None => Err(AppError::coded(
                ErrorCode::OpenMethodUnknown,
                format!("{other:?}"),
            )),
        },
    }
}

/// 编辑器 CLI 的打开参数:带行号时按各 CLI 语法拼接,无行号时仅传路径。
/// VSCode 系用 `-g file:line`(-g 复用已有窗口);Zed / Sublime 直接 `file:line`;
/// JetBrains 系启动器用 `--line <n> <path>`
pub(super) fn editor_open_args(kind: EditorKind, path: &str, line: Option<u32>) -> Vec<String> {
    match line {
        Some(n) if n > 0 => match kind {
            EditorKind::Vscode
            | EditorKind::Cursor
            | EditorKind::Windsurf
            | EditorKind::Trae
            | EditorKind::Vscodium => vec!["-g".into(), format!("{path}:{n}")],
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
#[cfg(any(target_os = "macos", test))]
pub(super) fn detect_editors_macos(env_app_dirs: Option<&str>) -> HashMap<String, bool> {
    let mut bundles = macos_app_bundles(env_app_dirs);
    let mut map = HashMap::new();
    for (kind, id, cli) in EDITOR_CLI_TABLE {
        // 应用目录优先:先看有没有 bundle;没有再看 PATH 上的 CLI;
        // 都没有时再用 AppleScript 问系统(最慢,只在前面都失败时跑);
        // AppleScript 命中的 bundle 并入清单,供后续 kind 复用(同一目录下的多个 IDE)
        let found = if macos_apps::bundle_for_kind(*kind, &bundles).is_some() {
            true
        } else if command_on_path(cli) {
            true
        } else if let Some(bundle) = applescript_app_bundle(*kind) {
            bundles = macos_apps::merge_bundles(&bundles, vec![bundle]);
            true
        } else {
            false
        };
        map.insert(id.to_string(), found);
    }
    map
}

/// 枚举本机应用 bundle(标准目录 + `REPOMEOW_MAC_APP_DIRS` 追加目录)。
/// 探测与「打开」共用这一个入口,避免两处目录清单不一致。
#[cfg(any(target_os = "macos", test))]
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

/// macOS:优先 CLI(PATH 上),否则按应用目录里的 bundle 打开。
/// 返回 None 表示两条路都不可用(由调用方报「未知的打开方式」)。
#[cfg(target_os = "macos")]
fn macos_open(kind: EditorKind, path: &str) -> Option<AppResult<()>> {
    if let Some(cli) = cli_command(kind) {
        if command_on_path(cli) {
            return Some(open_editor(cli, path));
        }
    }
    macos_app_bundle(kind).map(|bundle| open_via_bundle(&bundle, path))
}

/// 非 macOS:沿用原有纯 CLI 路径(没有 bundle 概念)
#[cfg(not(target_os = "macos"))]
fn macos_open(_kind: EditorKind, _path: &str) -> Option<AppResult<()>> {
    None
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

/// 非 macOS 没有 AppleScript 兜底
#[cfg(not(target_os = "macos"))]
fn applescript_app_bundle(_kind: EditorKind) -> Option<std::path::PathBuf> {
    None
}

/// 探测所有命令类编辑器的可用性,结果以 JSON 缓存进 settings(仅首次真实探测)。
/// macOS 走 `detect_editors_macos`(应用目录优先);其他平台沿用纯 PATH 探测。
#[tauri::command]
pub fn detect_editors(db: State<'_, Db>) -> AppResult<HashMap<String, bool>> {
    let conn = db.0.lock().unwrap();
    if let Some(cached) = db::get_setting(&conn, EDITORS_SETTING_KEY)? {
        if let Ok(map) = serde_json::from_str::<HashMap<String, bool>>(&cached) {
            return Ok(map);
        }
    }
    #[cfg(target_os = "macos")]
    let map: HashMap<String, bool> =
        detect_editors_macos(std::env::var(macos_apps::APP_DIRS_ENV).ok().as_deref());
    #[cfg(not(target_os = "macos"))]
    let map: HashMap<String, bool> = EDITOR_CLI_TABLE
        .iter()
        .map(|(_, id, cli)| (id.to_string(), command_on_path(cli)))
        .collect();
    let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
    db::set_setting(&conn, EDITORS_SETTING_KEY, &json)?;
    Ok(map)
}
