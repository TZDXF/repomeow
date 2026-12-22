//! 路径风格统一辅助:全仓路径只在此处做规范化,禁止各处 ad-hoc `replace('\\', "/")`。
//!
//! 三种形态约定:
//! - **clean(落库/缓存 key)**:平台原生分隔符(Windows `\`,其他 `/`)、无尾随分隔符;
//!   同一目录的不同写法(正反斜杠、尾斜杠)归一为同一字符串,保证 SQLite UNIQUE 与
//!   各类 HashMap key 一致。不做大小写折叠:Windows 比较处另行 `eq_ignore_ascii_case`,
//!   避免破坏 Linux 大小写敏感语义。
//! - **forward(IPC/git)**:恒为 `/` 分隔,与 libgit2 delta path、git pathspec 一致;
//!   跨 IPC 边界传给前端的仓库内路径一律走此形态。
//! - 前端展示路径保持用户输入原样,仅入库/比较/缓存时归一化。

use std::path::{Path, PathBuf};

/// 去掉尾随分隔符,但保留根(盘符根 `C:` → `C:\`、`/` 本身)
fn trim_trailing_seps(s: &str, sep: char) -> String {
    if s.is_empty() {
        return String::new();
    }
    let t = s.trim_end_matches(sep);
    if t.len() == 2 && t.ends_with(':') {
        // Windows 盘符根:`C:` 是盘符相对路径,与 `C:\` 语义不同,必须补回
        format!("{t}{sep}")
    } else if t.is_empty() {
        // 输入全是分隔符(如 `\\` 或 `//`)→ 归一为根
        sep.to_string()
    } else {
        t.to_string()
    }
}

/// 归一化为平台原生分隔符、无尾随分隔符的字符串形式(落库/缓存 key 用)。
/// Windows 下 `/` 统一转 `\`;非 Windows 下 `\` 是合法文件名字符,原样保留。
pub fn clean_str(s: &str) -> String {
    let s = s.trim();
    #[cfg(windows)]
    {
        trim_trailing_seps(&s.replace('/', "\\"), '\\')
    }
    #[cfg(not(windows))]
    {
        trim_trailing_seps(s, '/')
    }
}

/// 项目身份不能随进程工作目录变化。允许查询已经移走的目录，不要求路径存在。
/// 对现存的 Unix `..` 由文件系统解析，避免词法折叠跨符号链接时指向另一项目。
pub(crate) fn absolute_project_path(input: &str) -> std::io::Result<String> {
    let input = clean_str(input);
    if input.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "empty project path",
        ));
    }
    let path = std::path::absolute(input)?;
    #[cfg(unix)]
    let path = if path
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        path.canonicalize()?
    } else {
        path
    };
    Ok(clean_str(&path.to_string_lossy()))
}

/// canonicalize 后归一为 clean 形态；Windows 剥掉 `\\?\\` / `\\?\\UNC\` verbatim 前缀。
/// 避免落库的普通绝对路径与 canonical 结果因前缀不同而无法匹配，或传给 Git CLI 变成 `//?/`。
pub(crate) fn canonical_clean(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return clean_str(&format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return clean_str(rest);
        }
    }
    clean_str(text.as_ref())
}

/// `clean_str` 的 PathBuf 形式(HashMap key、路径比较用)
pub fn clean(path: &Path) -> PathBuf {
    PathBuf::from(clean_str(&path.to_string_lossy()))
}

/// 仅用于已校验的工作目录。PowerShell 7 在 verbatim 路径下无法可靠地执行相对 cd。
/// 保留服务注册表中的 canonical 路径，只在交给 Shell 和终端界面时转换。
pub(crate) fn shell_cwd(cwd: &str) -> std::borrow::Cow<'_, str> {
    #[cfg(windows)]
    if let Some(rest) = cwd.strip_prefix(r"\\?\") {
        // 普通 Win32 路径会折叠末尾的点和空格，不能让 Shell 误入其他目录。
        if !rest.split('\\').any(|part| part.ends_with(['.', ' '])) {
            if let Some(share) = rest.strip_prefix(r"UNC\") {
                return format!(r"\\{share}").into();
            }
            if matches!(
                rest.as_bytes(),
                [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
            ) {
                return rest.into();
            }
        }
    }
    cwd.into()
}

/// 仅转换分隔符，不裁剪空格或尾部分隔符。
pub fn forward_separators(s: &str) -> String {
    s.replace('\\', "/")
}

/// 仅转换为 Windows 分隔符，不改变其他字符。
pub fn windows_separators(s: &str) -> String {
    s.replace('/', "\\")
}

/// 归一化为 `/` 分隔字符串(IPC 输出、git pathspec、与 libgit2 输出对齐用)。
/// 输入已是 `/` 分隔时仅去尾随分隔符
pub fn to_forward_slash(path: &Path) -> String {
    to_forward_slash_str(&path.to_string_lossy())
}

/// `to_forward_slash` 的字符串形式
pub fn to_forward_slash_str(s: &str) -> String {
    trim_trailing_seps(&s.trim().replace('\\', "/"), '/')
}

/// 归一化 LLM 产出的仓库相对路径:`/` 分隔、去 `./` 与 `/` 前缀。
/// wiki 大纲校验与页面 sources 条目共用;前端对应 `src/lib/wiki-parse.ts` 的
/// normalizeFilePath
pub fn repo_relative_str(s: &str) -> String {
    to_forward_slash_str(s)
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

/// Windows: 转 `\` 分隔字符串(explorer `/select,` 等只认反斜杠的下游消费者)
#[cfg(windows)]
pub fn to_native_separator(s: &str) -> String {
    s.replace('/', "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn canonical_clean_strips_verbatim_prefix() {
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let raw = dir.to_string_lossy();
        assert!(raw.starts_with(r"\\?\"));
        let cleaned = canonical_clean(&dir);
        assert!(!cleaned.starts_with(r"\\?\"));
        assert_eq!(cleaned, clean_str(raw.strip_prefix(r"\\?\").unwrap()));
    }

    #[cfg(windows)]
    #[test]
    fn shell_cwd_converts_only_regular_disk_and_unc_paths() {
        assert_eq!(shell_cwd(r"\\?\D:\射箭\service"), r"D:\射箭\service");
        assert_eq!(shell_cwd(r"\\?\C:\"), r"C:\");
        assert_eq!(shell_cwd(r"\\?\UNC\host\share\app"), r"\\host\share\app");
        for path in [
            r"D:\app",
            r"\\host\share",
            r"\\?\Volume{abc}\app",
            r"\\?\D:\app.\dir",
        ] {
            assert_eq!(shell_cwd(path), path);
        }
    }

    #[test]
    fn separator_only_conversion_preserves_whitespace_and_trailing_slashes() {
        assert_eq!(forward_separators("  a\\b\\  "), "  a/b/  ");
        assert_eq!(forward_separators(""), "");
        assert_eq!(windows_separators("  a/b/  "), "  a\\b\\  ");
    }

    #[test]
    fn forward_slash_normalizes_and_trims() {
        assert_eq!(to_forward_slash_str("C:\\repo\\sub"), "C:/repo/sub");
        assert_eq!(to_forward_slash_str("C:/repo/sub/"), "C:/repo/sub");
        assert_eq!(to_forward_slash_str("repo\\sub\\"), "repo/sub");
        // 已是目标形态时不变
        assert_eq!(to_forward_slash_str("a/b/c"), "a/b/c");
    }

    #[test]
    fn forward_slash_preserves_roots() {
        // Unix 根与盘符根不能丢尾随分隔符后变成相对路径
        assert_eq!(to_forward_slash_str("/"), "/");
        assert_eq!(to_forward_slash_str("C:\\"), "C:/");
        assert_eq!(to_forward_slash_str("C:/"), "C:/");
    }

    #[test]
    #[cfg(windows)]
    fn clean_str_unifies_separators_on_windows() {
        assert_eq!(clean_str("C:/repo/sub"), "C:\\repo\\sub");
        assert_eq!(clean_str("C:\\repo\\sub\\"), "C:\\repo\\sub");
        assert_eq!(clean_str("C:/repo/sub/"), "C:\\repo\\sub");
        // 同一目录两种写法归一为同一字符串(缓存 key / UNIQUE 一致)
        assert_eq!(clean_str("D:/code/proj/"), clean_str("D:\\code\\proj"));
        // 盘符根保留
        assert_eq!(clean_str("C:/"), "C:\\");
        assert_eq!(clean_str("C:\\"), "C:\\");
        // 首尾空白
        assert_eq!(clean_str("  D:\\repo  "), "D:\\repo");
    }

    #[test]
    #[cfg(not(windows))]
    fn clean_str_trims_trailing_sep_on_unix() {
        assert_eq!(clean_str("/repo/sub/"), "/repo/sub");
        assert_eq!(clean_str("/"), "/");
        // 反斜杠是合法文件名字符,不替换
        assert_eq!(clean_str("/repo/a\\b"), "/repo/a\\b");
    }

    #[test]
    fn repo_relative_strips_prefixes() {
        assert_eq!(repo_relative_str("src/foo.rs"), "src/foo.rs");
        assert_eq!(repo_relative_str("./src/foo.rs"), "src/foo.rs");
        assert_eq!(repo_relative_str("././src/foo.rs"), "src/foo.rs");
        assert_eq!(repo_relative_str("/src/foo.rs"), "src/foo.rs");
        assert_eq!(repo_relative_str("src\\foo.rs"), "src/foo.rs");
        assert_eq!(repo_relative_str("src/foo.rs/"), "src/foo.rs");
    }

    #[test]
    fn clean_pathbuf_roundtrip() {
        let p = clean(Path::new(&to_forward_slash_str("x/y/")));
        assert_eq!(p, clean(Path::new("x/y")));
    }

    #[test]
    #[cfg(windows)]
    fn native_separator_for_explorer() {
        assert_eq!(to_native_separator("C:/repo/sub"), r"C:\repo\sub");
        assert_eq!(to_native_separator(r"C:\repo"), r"C:\repo");
    }
}
