use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::path_util::{clean_str, to_forward_slash_str};

/// 交给系统默认处理程序等于直接执行的扩展名(Windows 上 .js/.vbs/.lnk 等双击
/// 即运行),拒绝用默认程序打开;文档/图片/源码等数据类文件不受影响。项目源码
/// 应经编辑器打开(`open_in_editor`),不走这里。
///
/// 跨平台共享这一份,是因为这些扩展名被误交出去之后在哪个平台都不安全
/// (`.js`/`.jar` 跨平台可执行,`.bat`/`.ps1` 在装了 wine/mono 的机器上同样能跑);
/// 平台专有的危险类型在下面 `BLOCKED_MACOS_EXTENSIONS` 里追加。
const BLOCKED_OPEN_EXTENSIONS: [&str; 30] = [
    "exe",
    "msi",
    "msix",
    "appx",
    "appxbundle",
    "bat",
    "cmd",
    "com",
    "scr",
    "pif",
    "ps1",
    "psd1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "ws",
    "wsf",
    "wsh",
    "hta",
    "lnk",
    "url",
    "jar",
    "cpl",
    "msc",
    "reg",
    "chm",
    "application",
    "appref-ms",
];

/// macOS 专属的「交给默认处理程序就可能执行」扩展名。
///
/// 分两类,两类都必须在黑名单里:
/// 1. **目录形态的 bundle** —— `.app` / `.workflow` / 目录形态的 `.command`。
///    它们双击由 LaunchServices 执行包内可执行文件,与打开单个 `.exe` 等价。
///    它们之所以曾经被放行,是因为旧实现把扩展名检查包在 `if !path.is_dir()`
///    里、把目录整体豁免了 —— 这是本组要堵的绕过分支。
/// 2. **文件形态的脚本 / 配置** —— `.scpt` / `.applescript` / `.terminal`
///    / 文件形态的 `.command` / `.pkg`。它们不是 bundle,所以从来没走上面那个
///    `is_dir()` 分支;它们没被拦住纯粹是因为**不在黑名单里**。
///    注意 `.command` 两种形态都会登记,所以判定按**扩展名**而不是 `is_dir()`。
///
/// ## 威胁模型:三类并不等价(2026-12 非锁屏真机实测,勿再统一表述)
///
/// **放行即执行** —— `.app` / `.command` / `.terminal`(三者实测双击确实执行):
/// - `.app` / `.command`:LaunchServices 直接执行包内/脚本内容;
/// - `.terminal`:是 plist,Terminal.app 按 `CommandString` 执行 shell 命令
///   (已用 `plutil -lint` 验证构造有效)。**注意 `RunCommandAsShell` 的语义反直觉**:
///   `false` 才执行,`true` 反而不执行 —— 写测试数据时别按直觉填。
///
/// **有条件执行** —— 仍要拦,但不是「放行即执行」:
/// - `.scpt` / `.applescript`:双击**默认只拉起 Script Editor 打开文档、不执行**
///   (非锁屏真机连测 3 次一致)。只有用户在 Script Editor 里开启「打开时运行」
///   偏好才会执行,而一旦执行,`do shell script "..."` 就能跑任意命令。
///   拦它是不给用户留「某天开了那个选项就中招」的口子 —— **保守拦截在安全上
///   正确,但不能因此把威胁模型写成「已实测双击执行」**。
/// - `.pkg`:双击拉起 Installer,仍需人工确认才装,同样不是「放行即执行」。
///
/// 一句话判据:黑名单的取舍是「**可能执行就不放行**」,注释里的威胁描述必须
/// 与真机行为一致 —— 否则后来者会按错误的威胁模型判断该不该放宽某个扩展名。
///
/// **经评估不列入**的 macOS 类型(写在这里,免得后续审查者以为漏了):
/// - `.dmg`:双击只是**挂载**卷,挂载后仍需用户再点里面的 `.app` 才会执行,
///   不是「放行即执行」,与 `.exe` 的威胁等级不同;
/// - `.webloc`:只是一个 URL 书签,打开只跳转网址,不在本地执行代码;
/// - `.tool`:`/usr/bin` 等处的可执行工具**不带扩展名**,`.tool` 并非
///   LaunchServices 注册的可执行 bundle 类型,双击不出执行行为。
///
/// 不放进 `BLOCKED_OPEN_EXTENSIONS`:那些是「任何平台都不该交给默认程序」的,
/// 这份只在 macOS 上追加,避免在 Windows 上误拒正常目录名或文件(比如源码
/// 目录恰好叫 `something.app`、或有个 `x.scpt` 文本文件)。
#[cfg(any(target_os = "macos", test))]
const BLOCKED_MACOS_EXTENSIONS: [&str; 7] = [
    "app",
    "workflow",
    "command",
    "applescript",
    "pkg",
    "scpt",
    "terminal",
];

/// 路径的扩展名(小写),无扩展名或非 UTF-8 时为 None。
fn lower_extension(path: &std::path::Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
}

/// 该路径是否属于「交给默认处理程序即执行」的类型。**目录也要查**:
/// macOS 的 `.app` 等是目录形态的程序包,用 `is_dir()` 豁免会正好放过它们;
/// 而 `.scpt` / `.terminal` 是文件形态的同类风险(见 `BLOCKED_MACOS_EXTENSIONS`)。
pub(crate) fn is_blocked_open_target(path: &std::path::Path) -> bool {
    let Some(ext) = lower_extension(path) else {
        return false;
    };
    // 用 `||` 而不是连续 `return true` 的 `if`:Windows 上 macOS 那份黑名单被
    // `#[cfg]` 裁掉后,剩下的「`if` 返回字面量 true 再跟一个 `... ; false`」
    // 会被 clippy 的 `if_same_then_else`/冗余判定报错(CI 的 Windows clippy 抓到的
    // 就是这个);合成单一表达式后两边形态一致,不再依赖 cfg 组合。
    let blocked = BLOCKED_OPEN_EXTENSIONS.contains(&ext.as_str());
    #[cfg(any(target_os = "macos", test))]
    let blocked = blocked || BLOCKED_MACOS_EXTENSIONS.contains(&ext.as_str());
    blocked
}

/// 校验用系统默认程序打开的本地路径:拒绝空路径、`..` 穿越组件、设备路径
/// (`\\.\` / `\\?\`)与可执行/脚本类扩展名。
/// 扩展名检查对目录同样生效,只跳过「无扩展名」与「扩展名不在黑名单」的目录
/// —— 因为 macOS 的 `.app` 等程序包本身就是目录(见 `is_blocked_open_target`)。
/// 取代 opener 插件的 `opener:allow-open-path` 通配授权——那是唯一把
/// "webview 内任意路径交给默认程序"升级为任意程序执行的入口。
///
/// **本函数是唯一闸口,不得绕过**:全仓它的生产调用点只有 `open_path` 一处,
/// 前端统一走 `cmd("open_path")`(`src/lib/open-with.ts` 的 `openLocalPath`)。
/// 这意味着「只堵这一处就够」,也意味着**任何新增的「交给系统默认程序」入口
/// 都必须复用本函数校验**;一旦新开一条前端直连 `opener` 的路径(例如给
/// capability 加 `allow-open-path`、或在 Rust 侧直接调 `app.opener()`),
/// 就会静默绕过这里的黑名单与路径穿越检查。
pub(crate) fn validate_open_path(raw: &str) -> AppResult<String> {
    // 空白输入直接拒绝(clean_str 会把纯分隔符输入归一为根,不能再靠 clean 判空)
    if raw.trim().is_empty() {
        return Err(AppError::coded(ErrorCode::InvalidPath, raw.to_string()));
    }
    let clean = clean_str(raw);
    let forward = to_forward_slash_str(&clean);
    if forward.split('/').any(|part| part == "..")
        || forward.starts_with("//")
    {
        return Err(AppError::coded(ErrorCode::InvalidPath, raw.to_string()));
    }
    // 扩展名检查**不再按 is_dir() 豁免**:macOS 的 `.app`/`.workflow`/`.command`
    // 是目录形态的程序包,`is_dir()` 豁免正好把它们放过去(本项目此前的真实绕过)。
    // 目录名里含点的普通目录不受影响 —— 只看最后一段的扩展名,且只有出现在
    // 黑名单里的才拒绝。
    let path = std::path::Path::new(&clean);
    if is_blocked_open_target(path) {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            "executable files cannot be opened by the system default handler",
        ));
    }
    Ok(clean)
}

/// 以系统默认处理程序打开本地文件/目录(Markdown 链接、文件抽屉、技能目录)。
/// 走 Rust 侧 opener API,不经前端 capability 授权;可执行类扩展名在
/// `validate_open_path` 拒绝。
#[tauri::command]
pub fn open_path(app: AppHandle, path: String) -> AppResult<()> {
    let clean = validate_open_path(&path)?;
    app.opener()
        .open_path(&clean, None::<&str>)
        .map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))
}
