//! macOS 应用目录枚举:从 `/Applications`、`~/Applications`、`/System/Applications`
//! 的 `.app` bundle 里识别已安装的打开方式。
//!
//! 为什么需要它:GUI 应用(从 Finder / Dock 启动)继承的 PATH 只有
//! `/usr/bin:/bin:/usr/sbin:/sbin`,Homebrew 安装的编辑器 CLI(`code` / `cursor` …)
//! 或只装了 `.app` 的编辑器在那里都查不到,`detect_editors` 于是把整排队列判成
//! 「未安装」,打开方式列表几乎空着。这里改为「先把应用目录里的 bundle 枚举出来」,
//! PATH 上的 CLI 与 AppleScript 只作为补充与兜底。
//!
//! 纯逻辑(目录清单、bundle 结构判定、名称匹配、去重)与平台无关,
//! 因此按 `macos` 或 `test` 编译,Windows/Linux CI 也能跑这些单测。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::models::EditorKind;

/// 允许通过环境变量追加应用目录(多段用平台路径分隔符,';'/'、' 之外用 `:` 与 `,` 也接受)。
/// 用途:应用装在非常规位置(如外置盘上的 `/Volumes/Work/Applications`)时不必改代码。
pub const APP_DIRS_ENV: &str = "REPOMEOW_MAC_APP_DIRS";

/// 本应用自身的 bundle 名(枚举时排除,避免「用 RepoMeow 打开 RepoMeow」)
pub const OWN_APP_BUNDLE_NAMES: [&str; 2] = ["repomeow.app", "repomeow-cli.app"];

/// 标准应用目录(顺序即优先级:Xcode/用户目录优先于系统目录)
pub fn bundle_search_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Some(home) = home {
        dirs.push(home.join("Applications"));
    }
    dirs.push(PathBuf::from("/System/Applications"));
    dirs.push(PathBuf::from("/System/Applications/Utilities"));
    dirs
}

/// 追加环境变量里的目录(去重,保持「标准目录优先」顺序)
pub fn extend_with_env_dirs(dirs: &mut Vec<PathBuf>, env_value: Option<&str>) {
    let Some(raw) = env_value else { return };
    for part in raw.split([':', ',', ';']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let dir = PathBuf::from(trimmed);
        if !is_duplicate_dir(dirs, &dir) {
            dirs.push(dir);
        }
    }
}

fn is_duplicate_dir(dirs: &[PathBuf], candidate: &Path) -> bool {
    let target = normalize_key(candidate);
    dirs.iter().any(|dir| normalize_key(dir) == target)
}

/// 目录比较用的归一化 key:去掉尾随分隔符并小写(macOS 默认大小写不敏感)
fn normalize_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['/', '\\']);
    trimmed.to_lowercase()
}

/// 是否是「有 bundle 结构的 `.app`」:名字以 `.app` 结尾、是目录、且有 `Contents/Info.plist`。
/// 只看名字会命中 `X.app` 的空壳或纯文本占位,那些打不开,必须跳过。
pub fn is_app_bundle(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
        return false;
    };
    if !name.to_lowercase().ends_with(".app") {
        return false;
    }
    path.is_dir() && path.join("Contents").join("Info.plist").is_file()
}

/// bundle 名(小写,用于去重与匹配)
pub fn bundle_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    if !name.to_lowercase().ends_with(".app") {
        return None;
    }
    Some(name.to_lowercase())
}

/// 枚举若干目录下的应用 bundle。
///
/// - 跳过非 bundle 结构(`is_app_bundle`)、自身应用(`OWN_APP_BUNDLE_NAMES`)、
///   以及名字重复的 bundle(同名以先出现的目录为准,即 /Applications 优先于系统目录);
/// - 结果按小写名字排序,保证同一台机器上多次调用顺序稳定。
pub fn collect_app_bundles(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut by_name: BTreeMap<String, PathBuf> = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            // 目录不存在 / 无权限:跳过,不影响其它目录
            continue;
        };
        let mut names_in_dir: Vec<_> = entries.filter_map(|entry| entry.ok()).collect();
        // 目录内顺序不保证稳定,排序后同名取第一个才是确定的
        names_in_dir.sort_by_key(|entry| entry.file_name());
        for entry in names_in_dir {
            let path = entry.path();
            if !is_app_bundle(&path) {
                continue;
            }
            let Some(name) = bundle_name(&path) else {
                continue;
            };
            if OWN_APP_BUNDLE_NAMES.contains(&name.as_str()) {
                continue;
            }
            // 同一目录里名字相同(大小写差异)也算重复
            by_name.entry(name).or_insert(path);
        }
    }
    by_name.into_values().collect()
}

/// 某打开方式对应的 bundle 名候选(小写)。
/// 顺序即优先级:官方名在前,短名/别名兜底(如 VS Code 的 `Code.app`)。
pub fn app_name_candidates(kind: EditorKind) -> &'static [&'static str] {
    match kind {
        EditorKind::Vscode => &["visual studio code.app", "code.app"],
        EditorKind::Cursor => &["cursor.app"],
        EditorKind::Windsurf => &["windsurf.app"],
        EditorKind::Trae => &["trae.app", "trae cn.app"],
        EditorKind::Vscodium => &["vscodium.app"],
        EditorKind::Zed => &["zed.app", "zed preview.app"],
        EditorKind::Sublime => &["sublime text.app"],
        EditorKind::Idea => &[
            "intellij idea.app",
            "intellij idea ultimate.app",
            "intellij idea ce.app",
        ],
        EditorKind::Webstorm => &["webstorm.app"],
        EditorKind::Goland => &["goland.app"],
        EditorKind::Pycharm => &["pycharm.app", "pycharm ce.app"],
        EditorKind::Clion => &["clion.app"],
        EditorKind::Rustrover => &["rustrover.app"],
        EditorKind::Xcode => &["xcode.app"],
        EditorKind::Chatgpt => &["chatgpt.app", "codex.app"],
        EditorKind::Zcode => &["zcode.app"],
        EditorKind::Kiro => &["kiro.app"],
        EditorKind::Devin => &["devin.app", "devin desktop.app"],
        EditorKind::Claude => &["claude.app"],
        _ => &[],
    }
}

/// 去掉 `.app` 后缀的 bundle 名(小写),前缀匹配用。
fn bundle_stem(path: &Path) -> Option<String> {
    let name = bundle_name(path)?;
    Some(name.trim_end_matches(".app").to_string())
}

/// 裸名是否以给定前缀开头且前缀后是词边界。
/// 例:("intellij idea 2024.1", "intellij idea") → true;
/// ("codebuddy", "code") → false(前缀后接字母,是另一个产品)。
fn name_matches_prefix(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix) else {
        return false;
    };
    match rest.chars().next() {
        None => true,
        Some(c) => !c.is_alphanumeric(),
    }
}

/// 在已枚举的 bundle 里找该打开方式的应用。
///
/// 匹配分两步,前缀一律用**裸名**(去掉 `.app`):
/// 1. 精确匹配候选名(含 `.app`);
/// 2. 裸名做前缀匹配,取最短的一个。
///
/// 第 2 步必须按裸名而不是「候选名含 `.app`」做前缀:否则 `PyCharm Professional.app`
/// 不以 `pycharm.app` 开头、`IntelliJ IDEA 2024.1.app` 也不以 `intellij idea.app`
/// 开头,凡是候选表里没逐个列出的后缀命名(Professional / 年份版本 / Nightly /
/// `- Insiders`)全会回落 None —— 这正是旧 `editor_icon::find_app_by_prefix` 用裸前缀
/// 能命中、而只看候选名会漏掉的部分(TZD-169 复审 B1)。
pub fn bundle_for_kind(kind: EditorKind, bundles: &[PathBuf]) -> Option<PathBuf> {
    let candidates = app_name_candidates(kind);
    if candidates.is_empty() {
        return None;
    }
    for candidate in candidates {
        if let Some(found) = bundles
            .iter()
            .find(|path| bundle_name(path).as_deref() == Some(*candidate))
        {
            return Some(found.clone());
        }
    }
    // 前缀匹配:候选名去 `.app` 后做前缀,取最短名字(最贴近官方安装名,
    // 如 "Zed.app" 优于 "Zed Preview.app")。
    // 前缀之后必须是词边界(空格 / `-` / `_` / `.` / `(` 或名字结束),否则
    // `code` 会误命中 `CodeBuddy.app`、`zed` 会误命中 `Zednik.app` 这类无关应用。
    let stems: Vec<&str> = candidates
        .iter()
        .map(|candidate| candidate.trim_end_matches(".app"))
        .collect();
    let mut prefixed: Vec<PathBuf> = bundles
        .iter()
        .filter(|path| {
            bundle_stem(path).is_some_and(|stem| {
                stems
                    .iter()
                    .any(|prefix| name_matches_prefix(&stem, prefix))
            })
        })
        .cloned()
        .collect();
    prefixed.sort_by_key(|path| path.as_os_str().len());
    prefixed.into_iter().next()
}

/// 各打开方式的显示名(AppleScript / LaunchServices 兜底查询用)。
/// 与 `app_name_candidates` 不同:这里是人读名字,不带 `.app`。
pub fn display_names(kind: EditorKind) -> &'static [&'static str] {
    match kind {
        EditorKind::Vscode => &["Visual Studio Code"],
        EditorKind::Cursor => &["Cursor"],
        EditorKind::Windsurf => &["Windsurf"],
        EditorKind::Trae => &["Trae", "Trae CN"],
        EditorKind::Vscodium => &["VSCodium"],
        EditorKind::Zed => &["Zed", "Zed Preview"],
        EditorKind::Sublime => &["Sublime Text"],
        EditorKind::Idea => &[
            "IntelliJ IDEA",
            "IntelliJ IDEA Ultimate",
            "IntelliJ IDEA CE",
        ],
        EditorKind::Webstorm => &["WebStorm"],
        EditorKind::Goland => &["GoLand"],
        EditorKind::Pycharm => &["PyCharm", "PyCharm CE"],
        EditorKind::Clion => &["CLion"],
        EditorKind::Rustrover => &["RustRover"],
        EditorKind::Xcode => &["Xcode"],
        EditorKind::Chatgpt => &["ChatGPT", "Codex"],
        EditorKind::Zcode => &["ZCode"],
        EditorKind::Kiro => &["Kiro"],
        EditorKind::Devin => &["Devin", "Devin Desktop"],
        EditorKind::Claude => &["Claude"],
        _ => &[],
    }
}

/// 从 osascript 的输出解析 bundle 路径。
/// 脚本固定用 `POSIX path of (path to application "X")`,输出形如
/// `/Applications/Visual Studio Code.app/`(带尾斜杠);这里取第一条绝对路径并去掉尾斜杠,
/// 让它能直接喂给 `open -a`、`merge_bundles` 与图标提取。
/// 应用不存在时 osascript 以非零退出码失败,由调用方判失败。
pub fn parse_applescript_bundle_path(stdout: &str) -> Option<PathBuf> {
    stdout
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with('/'))
        .map(|line| PathBuf::from(line.trim_end_matches('/')))
}

/// 判定「同一份安装」:同一路径或同一 bundle 标识(CFBundleIdentifier)。
/// 用于把 CLI 反推的 bundle 与目录枚举的 bundle 去重。
pub fn same_bundle(a: &Path, b: &Path) -> bool {
    if normalize_key(a) == normalize_key(b) {
        return true;
    }
    match (bundle_identifier(a), bundle_identifier(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// 读 `Contents/Info.plist` 的 CFBundleIdentifier(读不到返回 None)
pub fn bundle_identifier(bundle: &Path) -> Option<String> {
    let bytes = std::fs::read(bundle.join("Contents").join("Info.plist")).ok()?;
    let value = plist::Value::from_reader(std::io::Cursor::new(bytes)).ok()?;
    let identifier = value
        .as_dictionary()?
        .get("CFBundleIdentifier")?
        .as_string()?
        .trim()
        .to_string();
    if identifier.is_empty() {
        None
    } else {
        Some(identifier)
    }
}

/// 合并两组 bundle:保持现有顺序,跳过重复(路径或 bundle 标识相同)。
pub fn merge_bundles(existing: &[PathBuf], extra: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut merged: Vec<PathBuf> = existing.to_vec();
    let mut seen: HashSet<String> = merged.iter().filter_map(|path| bundle_name(path)).collect();
    for candidate in extra {
        if merged.iter().any(|path| same_bundle(path, &candidate)) {
            continue;
        }
        let Some(name) = bundle_name(&candidate) else {
            continue;
        };
        if !seen.insert(name) {
            continue;
        }
        merged.push(candidate);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个「有 bundle 结构」的假 app:Contents/Info.plist + 可选标识
    fn make_bundle(root: &Path, name: &str, identifier: Option<&str>) -> PathBuf {
        let bundle = root.join(name);
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        let plist = match identifier {
            Some(identifier) => format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{identifier}</string></dict></plist>"
            ),
            None => "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict/></plist>".to_string(),
        };
        std::fs::write(bundle.join("Contents").join("Info.plist"), plist).unwrap();
        bundle
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "repomeow-macapps-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn standard_dirs_cover_home_and_system() {
        let dirs = bundle_search_dirs(Some(Path::new("/Users/me")));
        assert_eq!(dirs[0], PathBuf::from("/Applications"));
        assert_eq!(dirs[1], PathBuf::from("/Users/me/Applications"));
        assert!(dirs.contains(&PathBuf::from("/System/Applications")));
        assert!(dirs.contains(&PathBuf::from("/System/Applications/Utilities")));
        // 没有 home 时不产生 "Applications" 相对路径
        let dirs = bundle_search_dirs(None);
        assert!(!dirs.iter().any(|dir| dir == Path::new("Applications")));
    }

    #[test]
    fn env_var_name_is_stable() {
        // 环境变量名是外部契约(用户文档与排障都会用到),同时保证该常量
        // 在非 macOS 的 lib-test 目标里也有引用(否则 `-D warnings` 判 dead_code)。
        assert_eq!(APP_DIRS_ENV, "REPOMEOW_MAC_APP_DIRS");
        assert!(APP_DIRS_ENV.starts_with("REPOMEOW_"));
    }

    #[test]
    fn env_dirs_are_appended_and_deduped() {
        let mut dirs = bundle_search_dirs(Some(Path::new("/Users/me")));
        extend_with_env_dirs(
            &mut dirs,
            Some("/Volumes/Work/Applications:/Applications/:  :/Users/me/Applications"),
        );
        assert!(dirs.contains(&PathBuf::from("/Volumes/Work/Applications")));
        // 重复项(含尾斜杠、大小写差异、空白段)不追加
        assert_eq!(
            dirs.iter()
                .filter(|dir| normalize_key(dir) == "/applications")
                .count(),
            1
        );
        assert_eq!(
            dirs.iter()
                .filter(|dir| normalize_key(dir) == "/users/me/applications")
                .count(),
            1
        );
        assert!(!dirs.iter().any(|dir| dir.as_os_str().is_empty()));
    }

    #[test]
    fn bundle_structure_is_required() {
        let root = temp_root("structure");
        let real = make_bundle(&root, "Real.app", None);
        assert!(is_app_bundle(&real));
        // 只有名字的目录不算
        let shell = root.join("Shell.app");
        std::fs::create_dir_all(&shell).unwrap();
        assert!(!is_app_bundle(&shell));
        // 有 Contents 但没有 Info.plist 也不算
        let no_plist = root.join("NoPlist.app");
        std::fs::create_dir_all(no_plist.join("Contents")).unwrap();
        assert!(!is_app_bundle(&no_plist));
        // 普通目录/文件不算
        assert!(!is_app_bundle(&root));
        let file = root.join("Notes.app");
        std::fs::write(&file, "not a bundle").unwrap();
        assert!(!is_app_bundle(&file));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn collect_skips_non_bundles_own_app_and_duplicates() {
        let root = temp_root("collect");
        let system_dir = root.join("System");
        let user_dir = root.join("User");
        std::fs::create_dir_all(&system_dir).unwrap();
        std::fs::create_dir_all(&user_dir).unwrap();
        // /Applications 优先:同名 bundle 取第一个目录里的
        let preferred = make_bundle(&user_dir, "Visual Studio Code.app", None);
        make_bundle(&system_dir, "Visual Studio Code.app", None);
        // 自身应用要排除
        make_bundle(&user_dir, "RepoMeow.app", None);
        // 无 bundle 结构的条目要跳过
        std::fs::create_dir_all(user_dir.join("Broken.app")).unwrap();
        // 正常项
        make_bundle(&user_dir, "Cursor.app", None);
        make_bundle(&system_dir, "Terminal.app", None);

        let bundles = collect_app_bundles(&[user_dir.clone(), system_dir.clone()]);
        // 结果按 bundle 名(小写)升序:Cursor < Terminal < Visual Studio Code;
        // 同名重复项保留先出现的目录(/Applications 即这里的 user_dir)
        assert_eq!(
            bundles,
            vec![
                user_dir.join("Cursor.app"),
                system_dir.join("Terminal.app"),
                preferred,
            ]
        );
        // 结果稳定排序(按小写名字),重复调用一致
        assert_eq!(
            bundles,
            collect_app_bundles(&[user_dir.clone(), system_dir.clone()])
        );
        // 不存在的目录直接跳过,不报错
        let extra = collect_app_bundles(&[root.join("missing")]);
        assert!(extra.is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn kind_matching_handles_aliases_and_toolbox_names() {
        let root = temp_root("match");
        let y = root.join("Applications");
        std::fs::create_dir_all(&y).unwrap();
        let code = make_bundle(&y, "Visual Studio Code.app", None);
        let toolbox = make_bundle(&y, "IntelliJ IDEA Ultimate.app", None);
        let pycharm = make_bundle(&y, "PyCharm CE.app", None);
        let zed_preview = make_bundle(&y, "Zed Preview.app", None);
        let xcode = make_bundle(&y, "Xcode.app", None);
        let bundles = collect_app_bundles(std::slice::from_ref(&y));

        assert_eq!(bundle_for_kind(EditorKind::Vscode, &bundles), Some(code));
        // Toolbox / CE 后缀走前缀匹配
        assert_eq!(bundle_for_kind(EditorKind::Idea, &bundles), Some(toolbox));
        assert_eq!(
            bundle_for_kind(EditorKind::Pycharm, &bundles),
            Some(pycharm)
        );
        // 别名(官方名缺失时):Zed.app 与 Zed Preview.app 都算 Zed
        assert_eq!(
            bundle_for_kind(EditorKind::Zed, &bundles),
            Some(zed_preview)
        );
        assert_eq!(bundle_for_kind(EditorKind::Xcode, &bundles), Some(xcode));
        // explorer / terminal / 未安装的都不返回 bundle
        assert_eq!(bundle_for_kind(EditorKind::Explorer, &bundles), None);
        assert_eq!(bundle_for_kind(EditorKind::Goland, &bundles), None);
        std::fs::remove_dir_all(&root).ok();
    }

    /// B1 回归:Toolbox / 年份版本 / Nightly / Insiders 命名必须与旧
    /// `editor_icon::find_app_by_prefix`(裸名前缀)一致地命中,
    /// 同时不能把无关的同前缀应用误命中。
    #[test]
    fn prefix_matching_covers_toolbox_and_nightly_names() {
        let root = temp_root("prefix");
        let dir = root.join("Applications");
        std::fs::create_dir_all(&dir).unwrap();
        // 五个旧实现能命中、而「候选名含 .app」前缀会漏掉的名字
        let pycharm_pro = make_bundle(&dir, "PyCharm Professional.app", None);
        let idea_2024 = make_bundle(&dir, "IntelliJ IDEA 2024.1.app", None);
        let cursor_nightly = make_bundle(&dir, "Cursor Nightly.app", None);
        let vscode_insiders = make_bundle(&dir, "Visual Studio Code - Insiders.app", None);
        let goland_2024 = make_bundle(&dir, "GoLand 2024.2.app", None);
        // 反例:前缀之后直接接字母,属另一个产品,不能命中
        let codebuddy = make_bundle(&dir, "CodeBuddy.app", None);
        let zednik = make_bundle(&dir, "Zednik.app", None);
        let pycharmless = make_bundle(&dir, "PyCharmless.app", None);
        let bundles = collect_app_bundles(std::slice::from_ref(&dir));

        assert_eq!(
            bundle_for_kind(EditorKind::Pycharm, &bundles),
            Some(pycharm_pro)
        );
        assert_eq!(bundle_for_kind(EditorKind::Idea, &bundles), Some(idea_2024));
        assert_eq!(
            bundle_for_kind(EditorKind::Cursor, &bundles),
            Some(cursor_nightly)
        );
        assert_eq!(
            bundle_for_kind(EditorKind::Vscode, &bundles),
            Some(vscode_insiders)
        );
        assert_eq!(
            bundle_for_kind(EditorKind::Goland, &bundles),
            Some(goland_2024)
        );
        // 反例逐个断言:同前缀但接了字母的不算
        for (kind, wrong) in [
            (EditorKind::Vscode, &codebuddy),
            (EditorKind::Zed, &zednik),
            (EditorKind::Pycharm, &pycharmless),
        ] {
            let found = bundle_for_kind(kind, &bundles);
            assert_ne!(found.as_ref(), Some(wrong), "{kind:?} 误命中 {wrong:?}");
        }
        // 词边界判定本身
        assert!(name_matches_prefix("pycharm professional", "pycharm"));
        assert!(name_matches_prefix(
            "visual studio code - insiders",
            "visual studio code"
        ));
        assert!(name_matches_prefix("goland", "goland"));
        assert!(!name_matches_prefix("codebuddy", "code"));
        assert!(!name_matches_prefix("zednik", "zed"));
        assert!(!name_matches_prefix("pycharmless", "pycharm"));
        std::fs::remove_dir_all(&root).ok();
    }

    /// 精确命中优先于前缀命中:同时装了 `Zed.app` 与 `Zed Preview.app` 时取官方名;
    /// 只有 Preview 时仍能命中(前缀 + 词边界)。
    #[test]
    fn exact_name_wins_over_prefix() {
        let root = temp_root("exact-first");
        let dir_a = root.join("A");
        let dir_b = root.join("B");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let preview = make_bundle(&dir_a, "Zed Preview.app", None);
        let zed = make_bundle(&dir_a, "Zed.app", None);
        let bundles = collect_app_bundles(std::slice::from_ref(&dir_a));
        assert_eq!(bundle_for_kind(EditorKind::Zed, &bundles), Some(zed));

        // 另一目录里只放 Preview:没有精确命中项,前缀分支必须兜住
        let only_preview = make_bundle(&dir_b, "Zed Preview.app", None);
        let bundles = collect_app_bundles(std::slice::from_ref(&dir_b));
        assert_eq!(
            bundle_for_kind(EditorKind::Zed, &bundles),
            Some(only_preview)
        );
        // 两个目录一起时仍是 /A 的官方名(精确命中优先于前缀,与目录顺序无关)
        let bundles = collect_app_bundles(&[dir_a.clone(), dir_b.clone()]);
        assert_eq!(
            bundle_for_kind(EditorKind::Zed, &bundles),
            Some(dir_a.join("Zed.app"))
        );
        assert!(preview.exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn merge_dedupes_by_path_and_bundle_identifier() {
        let root = temp_root("merge");
        let dir_a = root.join("A");
        let dir_b = root.join("B");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let same_id_a = make_bundle(&dir_a, "Cursor.app", Some("com.todesktop.230313mzl4w4u92"));
        // 同一份安装的另一路径(如 CLI 反推的 symlink 目标):bundle 标识相同 → 去重
        let same_id_b = make_bundle(&dir_b, "Cursor.app", Some("com.todesktop.230313mzl4w4u92"));
        let extra = make_bundle(&dir_b, "Zed.app", None);

        let merged = merge_bundles(
            std::slice::from_ref(&same_id_a),
            vec![same_id_b, extra.clone()],
        );
        assert_eq!(merged, vec![same_id_a, extra]);
        // 路径归一化后相同(尾斜杠)也去重
        let merged = merge_bundles(
            std::slice::from_ref(&dir_a.join("Cursor.app")),
            vec![dir_a.join("Cursor.app/")],
        );
        assert_eq!(merged.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    // 下面两项必须留在本模块内(而不是 tests.rs 的 macOS 专用用例):
    // `macos_apps` 在 `cfg(any(target_os="macos", test))` 下编译,Windows/Linux 的
    // lib-test 目标(CI 的 clippy --all-targets)里这两个函数没有任何非测试调用方,
    // 若没有模块内测试覆盖就会变成 dead_code,`-D warnings` 直接报错。
    #[test]
    fn display_names_match_bundle_candidates() {
        // 显示名(AppleScript 查询用)必须与 bundle 候选名一一对应,
        // 否则「探测说没有、打开也找不到」这类不一致会重新出现
        assert_eq!(display_names(EditorKind::Vscode), &["Visual Studio Code"]);
        assert!(display_names(EditorKind::Idea).contains(&"IntelliJ IDEA Ultimate"));
        assert_eq!(display_names(EditorKind::Explorer), &[] as &[&str]);
        assert_eq!(display_names(EditorKind::Terminal), &[] as &[&str]);
        // 每个显示名都能在候选名里找到对应项(大小写无关)
        for kind in [
            EditorKind::Vscode,
            EditorKind::Cursor,
            EditorKind::Windsurf,
            EditorKind::Trae,
            EditorKind::Vscodium,
            EditorKind::Zed,
            EditorKind::Sublime,
            EditorKind::Idea,
            EditorKind::Webstorm,
            EditorKind::Goland,
            EditorKind::Pycharm,
            EditorKind::Clion,
            EditorKind::Rustrover,
        ] {
            let candidates = app_name_candidates(kind);
            assert!(!candidates.is_empty(), "{kind:?} 缺少 bundle 候选名");
            for name in display_names(kind) {
                let expected = format!("{}.app", name.to_lowercase());
                assert!(
                    candidates.contains(&expected.as_str()),
                    "{kind:?}: {expected} 不在候选名里"
                );
            }
        }
    }

    #[test]
    fn applescript_path_parsing_variants() {
        // osascript 的 `POSIX path of (path to application ...)` 带尾斜杠
        assert_eq!(
            parse_applescript_bundle_path("/Applications/Visual Studio Code.app/\n"),
            Some(PathBuf::from("/Applications/Visual Studio Code.app"))
        );
        // 多行输出里取第一条绝对路径(忽略警告与空行)
        assert_eq!(
            parse_applescript_bundle_path("warning: x\n\n/Volumes/Work/Apps/Zed.app/"),
            Some(PathBuf::from("/Volumes/Work/Apps/Zed.app"))
        );
        // 只有错误文本 → None
        assert_eq!(
            parse_applescript_bundle_path("execution error: -1728"),
            None
        );
    }

    #[test]
    fn same_bundle_rejects_unrelated_apps() {
        let root = temp_root("same");
        let a = make_bundle(&root, "A.app", Some("com.example.a"));
        let b = make_bundle(&root, "B.app", Some("com.example.b"));
        assert!(same_bundle(&a, &a));
        assert!(!same_bundle(&a, &b));
        // 没有 bundle 标识时只能按路径比较
        let c = make_bundle(&root, "C.app", None);
        let d = make_bundle(&root, "D.app", None);
        assert!(!same_bundle(&c, &d));
        std::fs::remove_dir_all(&root).ok();
    }
}
