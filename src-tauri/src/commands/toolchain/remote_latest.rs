//! 远端「最新版本」查询:工具链更新检测的第二个通道。
//!
//! 第一通道(`update_check` 里的 winget / brew / rustup / uv 自查)只在
//! 「这个工具由那个包管理器装的」时才有结论。用安装脚本装的 fnm / nvm / uv、
//! 用 pkg 装的 .NET、用官方安装器装的 vp、以及 brew 本体,来源不是 winget/brew
//! 时第一通道只能回答「没有通道」—— 于是这些行在设置页里永远看不出有没有更新。
//!
//! 本模块把这些「没有包管理器通道」的情形统一接到**公开的发行元数据**上:
//!
//! - 官方元数据 JSON:Node.js 版本索引(含 LTS 标记)、go.dev 的下载清单、
//!   .NET 的 release-metadata
//! - GitHub `/releases/latest` 的 302 跳转(URL 末段就是最新稳定 tag):
//!   vp / Homebrew / uv / fnm / nvm / gh / pwsh
//!
//! **不用 `api.github.com`**:未认证配额是 60 次/小时/IP,面板一次「重新检测」
//! 就会打 7 个仓库,共用出口 IP 时极容易整片降级成「检测失败」。`/releases/latest`
//! 走的是普通网页跳转,只需读 `Location` 头,不占 API 配额。
//!
//! 判据统一是「远端最新版 > 本地版本」;本地版本由前端把**页面上显示的那个**
//! 版本传进来(`check_toolchain_update` 的 `current`),避免后端再探测一遍造成
//! 「页面显示 22.11、结论却按另一个版本算」。远端拿到但本地版本未知时返回
//! `NoChannel`(无从比较,绝不猜「已是最新」)。
//!
//! 联网约束:连接 5s / 整体 8s 超时,失败不算结论;成功结果在进程内缓存 30 分钟,
//! 失败只缓存 30 秒(用户点「重试」要能真的再查一次),面板反复开关不重复打远端。

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::redirect;
use reqwest::StatusCode;
use serde_json::Value;

/// 一次更新检测的三种结论(与 `ToolchainUpdateState` 的映射在 `update_check`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Verdict {
    UpToDate,
    /// 可更新;包管理器通道拿不到目标版本时为 None
    Available(Option<String>),
    /// 该工具/安装来源没有可用的查询通道
    NoChannel,
    /// 通道存在但本次查询失败(网络/超时/解析不出)
    Failed,
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// 成功结果缓存 30 分钟:同一次会话里反复「重新检测」、来回切页都不再打远端
const SUCCESS_TTL: Duration = Duration::from_secs(30 * 60);
/// 失败只缓存 30 秒:重试是真实的重试,不是把失败结果再念一遍
const FAILURE_TTL: Duration = Duration::from_secs(30);
/// 响应体上限:Node 的全版本索引约 1 MB,留一倍余量
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// GitHub 跳转链上限(改名仓库会先 301 到规范名,再 302 到 tag)
const MAX_REDIRECTS: usize = 4;

const NODE_INDEX: &str = "https://nodejs.org/dist/index.json";
const GO_DL: &str = "https://go.dev/dl/?mode=json";
const DOTNET_INDEX: &str =
    "https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json";

/// 远端来源:一个 URL + 一个纯解析函数
enum Source {
    Json {
        url: &'static str,
        extract: fn(&str) -> Option<String>,
    },
    /// GitHub 的 `/releases/latest` 跳转,取路末段做 tag
    GithubLatest(&'static str),
}

/// 工具 → 远端来源。`None` = 已知没有可用通道(原因写在 `update_check` 的注释里)。
fn source_for(tool: &str) -> Option<Source> {
    let github = |repo: &'static str| {
        Some(Source::GithubLatest(
            match repo {
                "vite-plus" => GITHUB_LATEST_VITE_PLUS,
                "homebrew" => GITHUB_LATEST_BREW,
                "uv" => GITHUB_LATEST_UV,
                "fnm" => GITHUB_LATEST_FNM,
                "nvm" => NVM_SH_LATEST,
                "gh" => GITHUB_LATEST_GH,
                "pwsh" => GITHUB_LATEST_PWSH,
                _ => return None,
            },
        ))
    };
    match tool {
        "node" => Some(Source::Json {
            url: NODE_INDEX,
            extract: node_latest_from_index,
        }),
        "go" => Some(Source::Json {
            url: GO_DL,
            extract: go_latest_from_dl,
        }),
        "dotnet" => Some(Source::Json {
            url: DOTNET_INDEX,
            extract: dotnet_latest_sdk,
        }),
        // vp 的 `upgrade` 没有只读预检,官方也没有版本清单接口;发行 tag 在 GitHub
        "vp" => github("vite-plus"),
        // brew 本体的「是否有新版本」判的是 brew 自己,`brew outdated` 判的是
        // 已装 formulae,语义不同,只能读 brew 自己的发行 tag
        "brew" => github("homebrew"),
        "uv" => github("uv"),
        "fnm" => github("fnm"),
        // nvm 在 unix 上不是可执行文件(是 shell 函数),Windows 是另一个仓库
        "nvm" => {
            if cfg!(windows) {
                Some(Source::GithubLatest(NVM_WINDOWS_LATEST))
            } else {
                github("nvm")
            }
        }
        "gh" => github("gh"),
        "glab" => Some(Source::Json {
            url: "https://gitlab.com/api/v4/projects/gitlab-org%2Fcli/releases/permalink/latest",
            extract: |body| {
                let release: serde_json::Value = serde_json::from_str(body).ok()?;
                super::version::extract_semver(release["tag_name"].as_str()?)
            },
        }),
        "pwsh" => github("pwsh"),
        // git / rustup / rustc / cargo / xcode 没有这里的通道:
        // git 由命令行工具(CLT)或发行版管理,rustup 系以 `rustup check` 为准,
        // xcode 只能走 App Store(见 update_check 的说明)
        _ => None,
    }
}

const GITHUB_LATEST_VITE_PLUS: &str = "https://github.com/voidzero-dev/vite-plus/releases/latest";
const GITHUB_LATEST_BREW: &str = "https://github.com/Homebrew/brew/releases/latest";
const GITHUB_LATEST_UV: &str = "https://github.com/astral-sh/uv/releases/latest";
const GITHUB_LATEST_FNM: &str = "https://github.com/Schniz/fnm/releases/latest";
const GITHUB_LATEST_GH: &str = "https://github.com/cli/cli/releases/latest";
const GITHUB_LATEST_PWSH: &str = "https://github.com/PowerShell/PowerShell/releases/latest";
const NVM_SH_LATEST: &str = "https://github.com/nvm-sh/nvm/releases/latest";
const NVM_WINDOWS_LATEST: &str = "https://github.com/nvm-windows/nvm/releases/latest";

static CLIENT: LazyLock<Option<Client>> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        // 手动跟跳转:GitHub 的「最新 tag」只在 Location 头里,不需要落地的页面
        .redirect(redirect::Policy::none())
        .user_agent("repomeow-toolchain-update-check")
        .build()
        .ok()
});

/// 进程内结果缓存;`latest: None` 表示这次查询失败
struct CacheEntry {
    at: Instant,
    latest: Option<String>,
}

static CACHE: LazyLock<Mutex<HashMap<String, CacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 缓存条目能否复用。
///
/// - 成功结果 30 分钟内直接复用(远端版本不会秒变,重复点也不该重复打远端);
/// - 失败结果只在**非显式重试**时复用 30 秒:用户点「重试」/「重新检测」就是
///   「刚才那次不算,再查一遍」,这时必须真的发出请求,否则网络恢复后点重试
///   看到的还是上一次的失败结论(徽标闪一下又回「检测失败」)。
pub(super) fn should_reuse(latest: Option<&str>, age: Duration, refresh: bool) -> bool {
    match latest {
        Some(_) => age < SUCCESS_TTL,
        None => !refresh && age < FAILURE_TTL,
    }
}

/// 查该工具的远端最新版本;`None` = 查询失败。成功/失败都进缓存(时长不同)。
/// `refresh` = 用户显式要求重查时绕过**失败**缓存(成功缓存仍然复用)。
pub(super) fn latest_version(tool: &str, refresh: bool) -> Option<String> {
    let source = source_for(tool)?;
    let cached = {
        let cache = CACHE.lock().ok()?;
        cache.get(tool).and_then(|entry| {
            should_reuse(entry.latest.as_deref(), entry.at.elapsed(), refresh)
                .then(|| entry.latest.clone())
        })
    };
    if let Some(value) = cached {
        return value;
    }
    let value = fetch(&source);
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert(
            tool.to_string(),
            CacheEntry {
                at: Instant::now(),
                latest: value.clone(),
            },
        );
    }
    value
}

/// 该工具的更新结论。`installed` 是页面上展示的本地版本(未安装/取不到时 None);
/// `refresh` 表示这次是用户显式触发的重查(绕过失败缓存)。
pub(super) fn verdict(tool: &str, installed: Option<&str>, refresh: bool) -> Verdict {
    if source_for(tool).is_none() {
        return Verdict::NoChannel;
    }
    evaluate(installed, latest_version(tool, refresh))
}

/// 结论判定本体(纯函数:远端结果由参数传入,单测可钉住三种路径)
pub(super) fn evaluate(installed: Option<&str>, latest: Option<String>) -> Verdict {
    let Some(latest) = latest else {
        return Verdict::Failed;
    };
    let Some(current) = installed.map(str::trim).filter(|value| !value.is_empty()) else {
        // 远端拿到了但本地版本未知:无从比较,不猜「已是最新」
        return Verdict::NoChannel;
    };
    if is_newer(&latest, current) {
        Verdict::Available(Some(latest))
    } else {
        Verdict::UpToDate
    }
}

/// `latest` 是否比 `current` 新。按段比较数字,缺段当 0
/// (`22.11` 与 `22.11.0` 视为同版本,不因写法差异误报「有更新」)。
pub(super) fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(latest), Some(current)) = (numeric_parts(latest), numeric_parts(current)) else {
        return false;
    };
    for index in 0..latest.len().max(current.len()) {
        let left = latest.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

fn numeric_parts(version: &str) -> Option<Vec<u64>> {
    let bare = version.trim().trim_start_matches('v');
    // 后缀(`1.2.3-rc1` / `1.2.3+build`)不参与比较
    let core = bare.split(['-', '+']).next()?;
    let parts: Vec<u64> = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<u64>>>()?;
    (!parts.is_empty()).then_some(parts)
}

/// 单次请求 + 一次快速重试:公网端点偶发失败很常见(实测 go.dev 有过一次
/// 空响应),失败后 30 秒缓存期内不会重查,所以这里先多给一次机会再落「检测失败」。
fn fetch(source: &Source) -> Option<String> {
    fetch_once(source).or_else(|| {
        std::thread::sleep(Duration::from_millis(300));
        fetch_once(source)
    })
}

fn fetch_once(source: &Source) -> Option<String> {
    match source {
        Source::Json { url, extract } => {
            let body = http_get(url)?.body;
            extract(&body)
        }
        Source::GithubLatest(url) => github_latest_tag(url),
    }
}

struct RawResponse {
    body: String,
    location: Option<String>,
}

fn http_get(url: &str) -> Option<RawResponse> {
    let client = CLIENT.as_ref()?;
    let response = client.get(url).send().ok()?;
    let status = response.status();
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    // JSON 源要求 2xx;GitHub 的「最新 tag」以 3xx 表达,交给 github_latest_tag 判
    let usable = status.is_success()
        || (status == StatusCode::MOVED_PERMANENTLY
            || status == StatusCode::FOUND
            || status == StatusCode::SEE_OTHER
            || status == StatusCode::TEMPORARY_REDIRECT
            || status == StatusCode::PERMANENT_REDIRECT);
    if !usable {
        return None;
    }
    if response.content_length().unwrap_or(0) as usize > MAX_BODY_BYTES {
        return None;
    }
    Some(RawResponse {
        body: response.text().unwrap_or_default(),
        location,
    })
}

/// 跟着跳转链读到 `/releases/tag/<tag>`,返回该 tag(已去掉前缀 v)
fn github_latest_tag(url: &str) -> Option<String> {
    let mut next = url.to_string();
    for _ in 0..MAX_REDIRECTS {
        let response = http_get(&next)?;
        let location = response.location.filter(|value| !value.is_empty())?;
        let absolute = resolve_location(&next, &location);
        if let Some(tag) = tag_from_location(&absolute) {
            return Some(normalize_tag(tag));
        }
        next = absolute;
    }
    None
}

/// Location 可能是绝对 URL(常见),也可能是站内相对路径(改名仓库的 301)
pub(super) fn resolve_location(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    let origin = base.find("://").map(|index| {
        let rest = &base[index + 3..];
        let path_start = rest.find('/').unwrap_or(rest.len());
        &base[..index + 3 + path_start]
    });
    match origin {
        Some(origin) if location.starts_with('/') => format!("{origin}{location}"),
        Some(origin) => format!("{origin}/{location}"),
        None => location.to_string(),
    }
}

pub(super) fn tag_from_location(location: &str) -> Option<&str> {
    let tail = location.split("/releases/tag/").nth(1)?;
    let tag = tail.split(['?', '#']).next()?.trim_end_matches('/');
    (!tag.is_empty()).then_some(tag)
}

fn normalize_tag(tag: &str) -> String {
    match tag.strip_prefix('v') {
        Some(rest) if rest.starts_with(|character: char| character.is_ascii_digit()) => {
            rest.to_string()
        }
        _ => tag.to_string(),
    }
}

/// Node 版本索引:`[{"version":"v26.15.0","lts":...}, ...]`,最新的排在最前。
/// 预发布(带 `-` 段,如 `v27.0.0-alpha.0`)不算「最新稳定版」。
pub(super) fn node_latest_from_index(body: &str) -> Option<String> {
    let rows: Vec<Value> = serde_json::from_str(body).ok()?;
    rows.iter().find_map(|row| {
        let version = row.get("version")?.as_str()?;
        (!version.contains('-'))
            .then(|| version.trim_start_matches('v').to_string())
            .filter(|value| !value.is_empty())
    })
}

/// go.dev 下载清单:`[{"version":"go1.27.5","stable":true}, ...]`(最新在前)
pub(super) fn go_latest_from_dl(body: &str) -> Option<String> {
    let rows: Vec<Value> = serde_json::from_str(body).ok()?;
    rows.iter()
        .filter(|row| row.get("stable").and_then(Value::as_bool).unwrap_or(false))
        .find_map(|row| {
            row.get("version")?
                .as_str()?
                .strip_prefix("go")
                .map(str::to_string)
        })
}

/// .NET release-metadata:`{"releases-index":[{"latest-sdk":"11.0.101", ...}]}`,
/// 取各通道里的最大 `latest-sdk`(与「已装 SDK 里最高的大版本」同口径)
pub(super) fn dotnet_latest_sdk(body: &str) -> Option<String> {
    let document: Value = serde_json::from_str(body).ok()?;
    let rows = document.get("releases-index")?.as_array()?;
    rows.iter()
        .filter_map(|row| row.get("latest-sdk")?.as_str().map(str::to_string))
        .max_by(|left, right| {
            super::version::natural_version_cmp(left, right)
        })
}

/// 该工具是否有本条远端通道(单测用:钉住「有意没有通道」的名单)
#[cfg(test)]
pub(super) fn has_source(tool: &str) -> bool {
    source_for(tool).is_some()
}

/// 单测入口:跳转 Location → tag
#[cfg(test)]
pub(super) fn tag_for_test(location: &str) -> Option<String> {
    tag_from_location(location).map(normalize_tag)
}
