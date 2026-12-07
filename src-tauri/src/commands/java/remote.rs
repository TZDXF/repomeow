use std::collections::HashSet;
use std::time::Duration;
use std::io::Read;

use serde::Deserialize;

use crate::commands::toolchain::{process_arch, ProcessArch};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::{JdkVendor, RemoteJdkRelease};

/// Zulu 全量列表一次拉取的条数:按最新在前排序,前 200 条覆盖近几个大版本的
/// 全部变体;jdk 8/11 靠后,由 list_zulu_releases 的兜底探测补齐
const ZULU_LIST_PAGE_SIZE: u32 = 200;
/// 下拉里要展示的 Zulu LTS 主版本(与 Adoptium 的 available_lts_releases 对齐)
const ZULU_LTS_MAJORS: [u32; 5] = [8, 11, 17, 21, 25];

/// 解析到的一个可下载发行包
pub(super) struct RemoteAsset {
    pub(super) url: String,
    pub(super) file_name: String,
    checksum: ChecksumSource,
    /// Windows 两个源都有 zip;非 Windows 的 Adoptium 只有 tar.gz(用系统 tar 解)
    pub(super) is_zip: bool,
    /// 展示用完整版本串(如 "17.0.20+8")
    version: String,
}

enum ChecksumSource {
    Value(Option<String>),
    Zulu(String),
    Sidecar(String),
}

// -- API 响应结构(只建模用到的字段) --

/// Adoptium `/v3/info/available_releases`
#[derive(Deserialize)]
struct AdoptiumAvailable {
    available_lts_releases: Vec<u32>,
    most_recent_feature_release: u32,
}

/// Adoptium `/v3/assets/feature_releases/{major}/ga` 的单条发布
#[derive(Deserialize)]
struct AdoptiumRelease {
    /// 如 "jdk-17.0.20+8"
    release_name: String,
    #[serde(default)]
    binaries: Vec<AdoptiumBinary>,
}

#[derive(Deserialize)]
struct AdoptiumBinary {
    #[serde(default)]
    package: Option<AdoptiumPackage>,
}

#[derive(Deserialize)]
struct AdoptiumPackage {
    name: String,
    link: String,
    #[serde(default)]
    checksum: Option<String>,
}

/// Azul `/metadata/v1/zulu/packages/` 的单条包
#[derive(Deserialize)]
struct ZuluPackage {
    name: String,
    #[serde(default)]
    java_version: Vec<u64>,
    download_url: String,
    #[serde(default)]
    package_uuid: String,
}

#[derive(Deserialize)]
struct ZuluDetails {
    name: String,
    download_url: String,
    sha256_hash: String,
}

pub(super) fn http_client(timeout: Option<Duration>) -> AppResult<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .build()
        .map_err(|e| AppError::coded(ErrorCode::JdkInstallFailed, e.to_string()))
}

/// GET 一个 JSON 元数据端点,网络/状态码/解析错误统一映射 JdkInstallFailed,
/// message 携带 URL 与原因(前端经 GENERIC_DETAIL_CODES 附带展示)
fn http_json<T: serde::de::DeserializeOwned>(url: &str) -> AppResult<T> {
    let client = http_client(Some(Duration::from_secs(20)))?;
    let resp = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::coded(ErrorCode::JdkInstallFailed, format!("{url}: {e}")))?;
    resp.json::<T>()
        .map_err(|e| AppError::coded(ErrorCode::JdkInstallFailed, format!("{url}: {e}")))
}

fn adoptium_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

/// Adoptium 的架构段:**运行期**进程架构,不是编译期 `target_arch`。
///
/// Apple Silicon 上跑 x64 安装包(Rosetta 翻译)时编译期 `target_arch` 也是
/// `x86_64`,两者一致但不是「运行期判定」——用户换了原生包、或机器被迁移到
/// 不同架构时,编译期常量会一直是构建时的值。走向量化的 `_for` + 一个取值点,
/// 所以两种架构都能在本机被测到(判据 3)。
///
/// **下载目标不变**:架构必须匹配运行环境,Rosetta 下就该拿 x64 包;
/// 「用户在 Rosetta 下」这件事只影响 UI 提示,不参与选包。
fn adoptium_arch() -> &'static str {
    adoptium_arch_for(process_arch())
}

/// 接线断言的锚点:`adoptium_arch()` 实际用的架构取值点 + 它算出来的段值。
///
/// `adoptium_arch_for` 的纯函数用例只能证明「给定架构算得对」,证明不了
/// 「`adoptium_arch` 真的取了运行期架构」——把它硬编码成 `ProcessArch::Arm64`
/// 时纯函数用例全绿。
///
/// **注意局限**:在本机(arm64 原生)上即使硬编码也不会被下面的断言抓到,
/// 因为运行期架构与硬编码值相同。这一类的判据是**跨架构实跑**
/// (`cargo test --target x86_64-apple-darwin`),已在交付说明里记为一等验证手段。
#[cfg(test)]
pub(super) fn adoptium_arch_wiring() -> (ProcessArch, &'static str) {
    (process_arch(), adoptium_arch())
}

/// `ProcessArch` → Adoptium API 的 architecture 取值(纯函数,便于交叉断言)
pub(super) fn adoptium_arch_for(arch: ProcessArch) -> &'static str {
    match arch {
        ProcessArch::Arm64 => "aarch64",
        ProcessArch::X64 => "x64",
    }
}

fn zulu_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macosx"
    } else {
        "linux"
    }
}

fn zulu_arch() -> &'static str {
    zulu_arch_for(process_arch())
}

/// 同 `adoptium_arch_wiring`,钉住 Zulu 这一侧的架构接线
#[cfg(test)]
pub(super) fn zulu_arch_wiring() -> (ProcessArch, &'static str) {
    (process_arch(), zulu_arch())
}

/// `ProcessArch` → Zulu API 的 arch 取值(纯函数,便于交叉断言)
pub(super) fn zulu_arch_for(arch: ProcessArch) -> &'static str {
    match arch {
        ProcessArch::Arm64 => "aarch64",
        ProcessArch::X64 => "x64",
    }
}

/// Zulu 包名里「纯 JDK zip」的判定:`-ca-jdk` 排除 fx(含 JavaFX)/crac/jre 变体,
/// `.zip` 结尾排除 msi/deb/rpm/tar.gz(安装到用户目录只接受解压即用的 zip)
pub(super) fn is_zulu_jdk_zip(name: &str) -> bool {
    name.contains("-ca-jdk") && name.ends_with(".zip")
}

/// Zulu 的 java_version 数组([17, 0, 20])拼成点分版本串
pub(super) fn zulu_version_label(parts: &[u64]) -> String {
    parts
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

/// 解析 Adoptium 某主版本最新 GA 发布的发行包
fn resolve_adoptium_asset(major: u32) -> AppResult<RemoteAsset> {
    let url = format!(
        "https://api.adoptium.net/v3/assets/feature_releases/{major}/ga?architecture={}&image_type=jdk&os={}&page_size=1",
        adoptium_arch(),
        adoptium_os(),
    );
    let releases: Vec<AdoptiumRelease> = http_json(&url)?;
    let release = releases.into_iter().next().ok_or_else(|| {
        AppError::coded(
            ErrorCode::JdkInstallFailed,
            format!("java {major}: no GA release"),
        )
    })?;
    // Windows 用 zip 解压安装;非 Windows 的 package 资产是 tar.gz
    let want_zip = cfg!(windows);
    let package = release
        .binaries
        .iter()
        .filter_map(|b| b.package.as_ref())
        .find(|p| {
            if want_zip {
                p.name.ends_with(".zip")
            } else {
                p.name.ends_with(".tar.gz")
            }
        })
        .ok_or_else(|| {
            AppError::coded(
                ErrorCode::JdkInstallFailed,
                format!("java {major}: no archive asset"),
            )
        })?;
    let version = release
        .release_name
        .strip_prefix("jdk-")
        .unwrap_or(&release.release_name)
        .to_string();
    Ok(RemoteAsset {
        checksum: ChecksumSource::Value(package.checksum.clone()),
        url: package.link.clone(),
        file_name: package.name.clone(),
        is_zip: want_zip,
        version,
    })
}

/// 解析 Zulu 某主版本最新 GA 的纯 JDK zip
fn resolve_zulu_asset(major: u32) -> AppResult<RemoteAsset> {
    let url = format!(
        "https://api.azul.com/metadata/v1/zulu/packages/?java_version={major}&os={}&arch={}&package_type=jdk&release_status=ga&availability=ready_for_download&javafx=false&page=1&page_size=50",
        zulu_os(),
        zulu_arch(),
    );
    let packages: Vec<ZuluPackage> = http_json(&url)?;
    // 响应按新到旧排序,首个命中即该主版本最新
    let package = packages
        .iter()
        .find(|p| is_zulu_jdk_zip(&p.name) && !p.java_version.is_empty())
        .ok_or_else(|| {
            AppError::coded(
                ErrorCode::JdkInstallFailed,
                format!("java {major}: no jdk zip asset"),
            )
        })?;
    Ok(RemoteAsset {
        checksum: ChecksumSource::Zulu(package.package_uuid.clone()),
        url: package.download_url.clone(),
        file_name: package.name.clone(),
        is_zip: true,
        version: zulu_version_label(&package.java_version),
    })
}

/// OpenJDK 官方参考实现(RI)发布表:(主版本, GA 构建号)。RI 每个主版本只发一次
/// GA、无后续安全更新,download.java.net 也无元数据 API/目录列表,只能维护常量;
/// 新主版本发布时在此追加一行
const OPENJDK_RI_BUILDS: [(u32, u32); 7] = [
    (26, 35),
    (25, 36),
    (24, 36),
    (23, 37),
    (22, 36),
    (21, 35),
    (17, 35),
];

/// RI 包名的平台段:(os-arch, 扩展名)。RI 只发布 Windows/Linux x64 构建,
/// macOS 与 aarch64 无包。
///
/// 架构同样按运行期判定:Windows/Linux 上 `uname -m` 不存在(`machine` 为 None),
/// 于是退回编译期,行为与改动前一致;只有 macOS 会真的拿到运行期值,而 macOS 的
/// x86_64 无论原生还是 Rosetta 都仍然没有 RI 包(仍然 `None`)。
/// RI 包名的平台段(生产入口)。
///
/// **测试直接调这个函数**而不是重算一遍 `Platform::current()`:重算属于平行
/// 计算,把 `Platform::Linux` 写死在这里时平行计算仍然是 `Platform::current()`,
/// 用例看不见(实测 20 条全绿)。直接断言生产函数的返回值,任何写错的平台值都会
/// 在除「恰好等于当前平台」以外的所有情况下当场红。
pub(super) fn openjdk_platform() -> Option<(&'static str, &'static str)> {
    let (platform, arch) = openjdk_platform_wiring();
    openjdk_platform_for(platform, arch)
}

/// 生产用的平台 × 架构实参。
///
/// 单独成函数是为了让「实参从哪来」可被用例直接读:用例断言它的平台值等于
/// 当前构建目标。若平台值被写死成别的平台(如 macOS 上写 `Platform::Linux`),
/// 这条断言当场红——**这是唯一在单平台上能抓到的形态**。
///
/// **单平台不可见的部分**:架构检查(`arch != X64 → None`)在平台分支之前,所以
/// arm64 上「平台值写错」的最终返回值也是 `None`,与正确值同为 `None`。因此
/// 平台段选择的完整判据是**跨架构实跑**(`cargo test --target x86_64-apple-darwin`,
/// 让运行期架构为 X64),不是本机单架构运行。
fn openjdk_platform_wiring() -> (Platform, ProcessArch) {
    (Platform::current(), process_arch())
}

/// 判据用的运行平台(枚举,**单实参**)。
///
/// 之前这里传给纯函数的是两个 bool(`windows` / `linux`),这是**结构性错误**:
/// 在 macOS 上两者都是 false,把它们对调在语义上完全不可区分——QA 实测把两个
/// bool 对调后 `java::` 25 条全绿,而且这个缺陷在 macOS 与 CI 的 Windows job
/// 两侧都不可见(macOS 两边都 false;Windows 上没有任何平台段断言)。
/// 换成单枚举后「对调」在类型层面就不可能写出来:只有一个实参。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Platform {
    Windows,
    Linux,
    Macos,
}

impl Platform {
    /// 当前构建目标对应的平台。这是全仓唯一把 `cfg!` 转成平台值的地方。
    pub(super) fn current() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "linux") {
            Platform::Linux
        } else {
            Platform::Macos
        }
    }
}

/// 平台 × 架构 → RI 包名段:判据全参数化,三平台 × 两架构的六个格子都能在本机
/// 逐个断言(判据 4 的两两交叉)。RI 只发布 Windows/Linux x64 构建,
/// macOS 与 aarch64 无包。
pub(super) fn openjdk_platform_for(
    platform: Platform,
    arch: ProcessArch,
) -> Option<(&'static str, &'static str)> {
    if arch != ProcessArch::X64 {
        return None;
    }
    match platform {
        Platform::Windows => Some(("windows-x64", "zip")),
        Platform::Linux => Some(("linux-x64", "tar.gz")),
        Platform::Macos => None,
    }
}

/// 接线断言的锚点(测试专用):读生产自己的取值函数,不是平行重算
#[cfg(test)]
pub(super) fn openjdk_platform_wiring_for_test() -> (Platform, ProcessArch) {
    openjdk_platform_wiring()
}

/// RI 发行包名:openjdk-{major}+{build}_{platform}_bin.{ext}
pub(super) fn openjdk_file_name(major: u32, build: u32, platform: &str, ext: &str) -> String {
    format!("openjdk-{major}+{build}_{platform}_bin.{ext}")
}

fn openjdk_ri_build(major: u32) -> Option<u32> {
    OPENJDK_RI_BUILDS
        .iter()
        .find(|(m, _)| *m == major)
        .map(|(_, b)| *b)
}

/// 解析 OpenJDK RI 某主版本的发行包(URL 由常量表直接拼出,无需请求元数据)
fn resolve_openjdk_asset(major: u32) -> AppResult<RemoteAsset> {
    let unsupported = || {
        AppError::coded(
            ErrorCode::JdkInstallFailed,
            format!("java {major}: no OpenJDK RI build for this version/platform"),
        )
    };
    let build = openjdk_ri_build(major).ok_or_else(unsupported)?;
    let (platform, ext) = openjdk_platform().ok_or_else(unsupported)?;
    let file_name = openjdk_file_name(major, build, platform, ext);
    Ok(RemoteAsset {
        checksum: ChecksumSource::Sidecar(format!("https://download.java.net/openjdk/jdk{major}/ri/{file_name}.sha256")),
        url: format!("https://download.java.net/openjdk/jdk{major}/ri/{file_name}"),
        is_zip: ext == "zip",
        version: format!("{major}+{build}"),
        file_name,
    })
}

/// 获取发行商提供的 SHA-256；缺失、格式错误或元数据不匹配均拒绝安装。
pub(super) fn asset_checksum(asset: &RemoteAsset) -> AppResult<String> {
    let checksum = match &asset.checksum {
        ChecksumSource::Value(value) => value.clone().unwrap_or_default(),
        ChecksumSource::Zulu(uuid) => {
            if uuid.len() != 36 || !uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
                return Err(AppError::coded(ErrorCode::JdkInstallFailed, "invalid Zulu package UUID"));
            }
            let details: ZuluDetails = http_json(&format!("https://api.azul.com/metadata/v1/zulu/packages/{uuid}"))?;
            if details.name != asset.file_name || details.download_url != asset.url {
                return Err(AppError::coded(ErrorCode::JdkInstallFailed, "Zulu package metadata mismatch"));
            }
            details.sha256_hash
        }
        ChecksumSource::Sidecar(url) => {
            let mut response = http_client(Some(Duration::from_secs(20)))?.get(url).send()
                .and_then(|r| r.error_for_status())
                .map_err(|e| AppError::coded(ErrorCode::JdkInstallFailed, format!("checksum: {e}")))?;
            let mut bytes = Vec::new();
            response.by_ref().take(1025).read_to_end(&mut bytes)?;
            if bytes.len() > 1024 {
                return Err(AppError::coded(ErrorCode::JdkInstallFailed, "checksum response too large"));
            }
            String::from_utf8(bytes).map_err(|e| AppError::coded(ErrorCode::JdkInstallFailed, e.to_string()))?
        }
    };
    let checksum = checksum.trim();
    if checksum.len() != 64 || !checksum.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::coded(ErrorCode::JdkInstallFailed, "missing or invalid SHA-256 checksum"));
    }
    Ok(checksum.to_ascii_lowercase())
}

/// OpenJDK RI 可安装的大版本:常量表全量(已按新到旧排序),版本串为 "{major}+{build}"
pub(super) fn list_openjdk_releases() -> AppResult<Vec<RemoteJdkRelease>> {
    if openjdk_platform().is_none() {
        return Err(AppError::coded(
            ErrorCode::JdkInstallFailed,
            "OpenJDK RI builds are only published for Windows/Linux x64",
        ));
    }
    Ok(OPENJDK_RI_BUILDS
        .iter()
        .map(|(major, build)| RemoteJdkRelease {
            major: *major,
            version: format!("{major}+{build}"),
        })
        .collect())
}

pub(super) fn resolve_asset(vendor: JdkVendor, major: u32) -> AppResult<RemoteAsset> {
    match vendor {
        JdkVendor::Adoptium => resolve_adoptium_asset(major),
        JdkVendor::Zulu => resolve_zulu_asset(major),
        JdkVendor::Openjdk => resolve_openjdk_asset(major),
    }
}

/// Adoptium 可安装的大版本:LTS 全集 + 最新 feature 版(EA-only 的主版本查 ga 会落空,
/// 单项失败跳过不阻塞整个列表)
pub(super) fn list_adoptium_releases() -> AppResult<Vec<RemoteJdkRelease>> {
    let available: AdoptiumAvailable =
        http_json("https://api.adoptium.net/v3/info/available_releases")?;
    let mut majors = available.available_lts_releases;
    let latest = available.most_recent_feature_release;
    if !majors.contains(&latest) {
        majors.push(latest);
    }
    majors.sort_unstable_by(|a, b| b.cmp(a));
    let mut out = Vec::new();
    for major in majors {
        if let Ok(asset) = resolve_adoptium_asset(major) {
            out.push(RemoteJdkRelease {
                major,
                version: asset.version,
            });
        }
    }
    Ok(out)
}

/// Zulu 可安装的大版本:一次全量列表按主版本去重(取各自最新),下拉只保留
/// LTS 主版本 + 最新的两个非 LTS;jdk 8/11 排不进前 200 条时单独探测兜底
pub(super) fn list_zulu_releases() -> AppResult<Vec<RemoteJdkRelease>> {
    let url = format!(
        "https://api.azul.com/metadata/v1/zulu/packages/?os={}&arch={}&package_type=jdk&release_status=ga&availability=ready_for_download&javafx=false&page=1&page_size={ZULU_LIST_PAGE_SIZE}",
        zulu_os(),
        zulu_arch(),
    );
    let packages: Vec<ZuluPackage> = http_json(&url)?;
    let mut seen: HashSet<u32> = HashSet::new();
    let mut all: Vec<RemoteJdkRelease> = Vec::new();
    for package in &packages {
        if !is_zulu_jdk_zip(&package.name) || package.java_version.is_empty() {
            continue;
        }
        let major = package.java_version[0] as u32;
        if seen.insert(major) {
            all.push(RemoteJdkRelease {
                major,
                version: zulu_version_label(&package.java_version),
            });
        }
    }
    for major in ZULU_LTS_MAJORS {
        if seen.contains(&major) {
            continue;
        }
        if let Ok(asset) = resolve_zulu_asset(major) {
            all.push(RemoteJdkRelease {
                major,
                version: asset.version,
            });
        }
    }
    all.sort_unstable_by_key(|r| std::cmp::Reverse(r.major));
    // 下拉降噪:与 Adoptium 列表规模对齐(LTS + 最近两个大版本)
    let newest = all.first().map(|r| r.major).unwrap_or(0);
    let second = all.get(1).map(|r| r.major).unwrap_or(0);
    Ok(all
        .into_iter()
        .filter(|r| ZULU_LTS_MAJORS.contains(&r.major) || r.major == newest || r.major == second)
        .collect())
}

/// 列出某安装源可在线安装的 JDK 大版本(设置页在线安装对话框的版本下拉)
pub(super) async fn list_remote_jdks(vendor: JdkVendor) -> AppResult<Vec<RemoteJdkRelease>> {
    tokio::task::spawn_blocking(move || match vendor {
        JdkVendor::Adoptium => list_adoptium_releases(),
        JdkVendor::Zulu => list_zulu_releases(),
        JdkVendor::Openjdk => list_openjdk_releases(),
    })
    .await
    .map_err(|e| AppError::coded(ErrorCode::IoError, e.to_string()))?
}

#[cfg(test)]
mod checksum_tests {
    use super::*;

    fn asset(checksum: Option<&str>) -> RemoteAsset {
        RemoteAsset {
            url: "https://example.invalid/jdk.zip".into(),
            file_name: "jdk.zip".into(),
            checksum: ChecksumSource::Value(checksum.map(str::to_owned)),
            is_zip: true,
            version: "1".into(),
        }
    }

    #[test]
    fn checksum_metadata_is_required_and_validated() {
        assert!(asset_checksum(&asset(None)).is_err());
        assert!(asset_checksum(&asset(Some("bad"))).is_err());
        assert!(asset_checksum(&asset(Some(&"x".repeat(64)))).is_err());
        assert_eq!(asset_checksum(&asset(Some(&"A".repeat(64)))).unwrap(), "a".repeat(64));
    }
}
