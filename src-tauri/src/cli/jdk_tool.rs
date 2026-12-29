//! JDK 列表与远端发行版只读查询 CLI(绝不触发下载或安装)。

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use clap::Subcommand;
use serde_json::{json, Value};

use crate::commands::java::{detect_jdks, list_remote_jdks};
use crate::models::{JdkCandidate, JdkVendor};
use crate::path_util::clean_str;

use super::settings_tool::{read_jdk_settings, NormalizedJdkSettings};
use super::util::{data_root_or_default, ToolFailure};

const DETECT_TIMEOUT: Duration = Duration::from_secs(30);
const REMOTE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Subcommand)]
pub(super) enum JdkCommands {
    /// 返回 settings.json 中配置的 JDK 与系统探测 JDK(分组+合并,含 configured 标记;只读,绝不安装)
    List {
        /// 将合并列表 items 限定为系统探测候选(configured 与 detected 分组仍完整返回)
        #[arg(long)]
        detected: bool,
    },
    /// 只读查询远端可下载的 JDK 发行版本列表(联网最长 60s;绝不下载或安装)
    Remote {
        /// JDK 发行源:adoptium(Temurin,默认)/ zulu / openjdk(官方 RI 常量列表,仅 Win/Linux x64)
        #[arg(long, value_parser = ["adoptium", "zulu", "openjdk"], default_value = "adoptium")]
        vendor: String,
    },
}

pub(super) async fn execute(command: JdkCommands) -> Result<Value, ToolFailure> {
    match command {
        JdkCommands::List { detected } => {
            let root = data_root_or_default(None)?;
            list_impl(&root, detected).await
        }
        JdkCommands::Remote { vendor } => {
            let (vendor_enum, label) = match vendor.as_str() {
                "adoptium" => (JdkVendor::Adoptium, "adoptium"),
                "zulu" => (JdkVendor::Zulu, "zulu"),
                "openjdk" => (JdkVendor::Openjdk, "openjdk"),
                _ => {
                    return Err(ToolFailure::new(
                        "invalid_arguments",
                        format!("不支持的 vendor: {vendor}"),
                    ))
                }
            };
            let releases = tokio::time::timeout(REMOTE_TIMEOUT, list_remote_jdks(vendor_enum))
                .await
                .map_err(|_| {
                    ToolFailure::new(
                        "jdk_remote_timeout",
                        format!("查询远端 JDK 列表超过 {} 秒超时", REMOTE_TIMEOUT.as_secs()),
                    )
                })?
                .map_err(|error| ToolFailure::from_app("查询远端 JDK 列表失败", error))?;
            Ok(json!({ "vendor": label, "releases": releases }))
        }
    }
}

pub(super) async fn list_impl(
    root: &Path,
    detected_only_items: bool,
) -> Result<Value, ToolFailure> {
    let configured = read_jdk_settings(root);
    let detected = tokio::time::timeout(DETECT_TIMEOUT, detect_jdks())
        .await
        .map_err(|_| {
            ToolFailure::new(
                "jdk_detect_timeout",
                format!("自动探测本机 JDK 超过 {} 秒超时", DETECT_TIMEOUT.as_secs()),
            )
        })?
        .map_err(|error| ToolFailure::from_app("自动探测本机 JDK 失败", error))?;
    Ok(build_jdk_list_json(
        configured,
        &detected,
        detected_only_items,
    ))
}

fn build_jdk_list_json(
    configured: NormalizedJdkSettings,
    detected: &[JdkCandidate],
    detected_only_items: bool,
) -> Value {
    let version_by_path: HashMap<String, String> = detected
        .iter()
        .map(|item| (clean_str(&item.path), item.version.clone()))
        .collect();
    let configured_paths: Vec<String> = configured
        .jdk_list
        .iter()
        .map(|item| clean_str(&item.path))
        .collect();

    let configured_json: Vec<Value> = configured
        .jdk_list
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "name": item.name,
                "path": item.path,
                "version": version_by_path.get(&clean_str(&item.path)),
                "configured": true,
                "source": "settings",
            })
        })
        .collect();
    let detected_json: Vec<Value> = detected
        .iter()
        .map(|item| {
            json!({
                "path": item.path,
                "version": item.version,
                "configured": configured_paths.contains(&clean_str(&item.path)),
                "source": "system",
            })
        })
        .collect();

    let mut merged: Vec<Value> = configured
        .jdk_list
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "name": item.name,
                "path": item.path,
                "version": version_by_path.get(&clean_str(&item.path)),
                "configured": true,
                "source": "configured",
            })
        })
        .collect();
    for item in detected {
        if !configured_paths.contains(&clean_str(&item.path)) {
            merged.push(json!({
                "id": null,
                "name": null,
                "path": item.path,
                "version": item.version,
                "configured": false,
                "source": "system",
            }));
        }
    }
    let items = if detected_only_items {
        detected_json.clone()
    } else {
        merged
    };

    json!({
        "defaultJdkId": configured.default_jdk_id,
        "projectJdkMap": configured.project_jdk_map,
        "configured": configured_json,
        "detected": detected_json,
        "items": items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::settings_tool::{default_jdk_settings, JdkEntry};

    #[test]
    fn merges_configured_and_detected_without_duplicates() {
        let mut cfg = default_jdk_settings();
        cfg.jdk_list = vec![JdkEntry {
            id: "j17".into(),
            name: "JDK 17".into(),
            path: "/jdks/17".into(),
        }];
        cfg.default_jdk_id = "j17".into();
        let detected = vec![
            JdkCandidate {
                path: "/jdks/17".into(),
                version: "17.0.12".into(),
            },
            JdkCandidate {
                path: "/jdks/21".into(),
                version: "21.0.4".into(),
            },
        ];
        let value = build_jdk_list_json(cfg, &detected, false);
        assert_eq!(value["configured"].as_array().unwrap().len(), 1);
        assert_eq!(value["detected"][0]["configured"], true);
        assert_eq!(value["detected"][1]["configured"], false);
        assert_eq!(value["items"].as_array().unwrap().len(), 2);
        assert_eq!(value["items"][0]["version"], "17.0.12");
        let only_detected = build_jdk_list_json(default_jdk_settings(), &detected, true);
        assert_eq!(only_detected["items"][0]["configured"], false);
    }
}
