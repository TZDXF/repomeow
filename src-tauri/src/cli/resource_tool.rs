use clap::Subcommand;
use serde_json::{json, Value};

use super::util::{home_dir, repomeow_data_root, ToolFailure};
use crate::commands::ai::{self, codes, Library, McpServer, RlError, RlResult};

#[derive(Debug, Subcommand)]
pub(super) enum ResourceCommands {
    /// 资源库技能与分组
    #[command(subcommand)]
    Skill(SkillCommands),
    /// 资源库 MCP 服务器
    #[command(subcommand)]
    Mcp(McpCommands),
    /// 项目资源、候选列表和部署状态
    Project {
        #[arg(short = 'd', long, visible_short_alias = 'p', value_parser = crate::path_util::absolute_project_path)]
        directory: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: Option<String>,
    },
    /// 用户主目录中的全局部署状态
    Global {
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(super) enum SkillCommands {
    /// 列出技能元数据
    List,
    /// 列出技能分组
    Groups,
    /// 获取单个技能元数据
    Get {
        #[arg(long)]
        id: String,
    },
    /// 读取完整 SKILL.md
    Read {
        #[arg(long)]
        id: String,
    },
    /// 列出技能目录中的文件与字节数
    Files {
        #[arg(long)]
        id: String,
    },
    /// 读取相对路径指向的 UTF-8 文本（最多 1 MiB）
    ReadFile {
        #[arg(long)]
        id: String,
        #[arg(long)]
        path: String,
    },
}

#[derive(Debug, Subcommand)]
pub(super) enum McpCommands {
    /// 列出服务器（隐藏连接参数和凭据）
    List,
    /// 查询单个服务器配置
    Get {
        #[arg(long)]
        id: String,
        /// 明文输出完整配置，可能包含密钥
        #[arg(long)]
        show_secrets: bool,
    },
}

pub(super) fn run(command: ResourceCommands) -> Result<Value, ToolFailure> {
    let library = Library::from_data_dir(&repomeow_data_root()?);
    query(&library, command)
        .map_err(|e| ToolFailure::new(e.code(), "读取 AI 资源失败").with_detail(e.message()))
}

fn query(library: &Library, command: ResourceCommands) -> RlResult<Value> {
    match command {
        ResourceCommands::Skill(command) => skill(library, command),
        ResourceCommands::Mcp(command) => {
            let servers = library.servers()?;
            match command {
                McpCommands::List => Ok(Value::Array(servers.into_iter().map(masked).collect())),
                McpCommands::Get { id, show_secrets } => {
                    let server = servers
                        .into_iter()
                        .find(|s| s.id == id)
                        .ok_or_else(|| RlError::coded(codes::MCP_NOT_FOUND, id))?;
                    Ok(if show_secrets {
                        json!(server)
                    } else {
                        masked(server)
                    })
                }
            }
        }
        ResourceCommands::Project { directory, kind } => snapshots(kind, |k| {
            ai::project_resource_snapshot(library, &directory, k)
        }),
        ResourceCommands::Global { kind } => {
            let home = home_dir().ok_or_else(|| {
                RlError::coded("home_directory_unavailable", "无法确定当前用户主目录")
            })?;
            snapshots(kind, |k| {
                ai::global_resource_snapshot(library, &home, k, false)
            })
        }
    }
}

fn snapshots<T: serde::Serialize>(
    kind: Option<String>,
    read: impl Fn(&str) -> RlResult<T>,
) -> RlResult<Value> {
    let mut result = json!({});
    for key in ["skills", "mcp"] {
        if kind.as_deref().is_none_or(|k| k == key) {
            result[key] = json!(read(key)?);
        }
    }
    Ok(result)
}

fn masked(mut server: McpServer) -> Value {
    // 启动命令、位置参数、URL 路径也可能含凭据，保留字段形状和键名。
    for value in server
        .env
        .values_mut()
        .chain(server.headers.values_mut())
        .chain(&mut server.args)
        .chain(&mut server.command)
        .chain(&mut server.url)
    {
        *value = "***".into();
    }
    json!(server)
}

fn skill(library: &Library, command: SkillCommands) -> RlResult<Value> {
    use SkillCommands::*;
    let index = library.skills()?;
    let id = match &command {
        List => return Ok(json!(index.skills)),
        Groups => return Ok(json!(index.groups)),
        Get { id } | Read { id } | Files { id } | ReadFile { id, .. } => id,
    };
    let item = index
        .skills
        .iter()
        .find(|s| s.id == *id)
        .ok_or_else(|| RlError::coded(codes::SKILL_NOT_FOUND, id))?;
    match &command {
        Get { .. } => Ok(json!(item)),
        Read { .. } => {
            let content = String::from_utf8(library.read_body(&item.directory)?)
                .map_err(|e| RlError::corrupt("SKILL.md", e))?;
            Ok(json!({ "id": id, "content": content }))
        }
        Files { .. } => {
            let files: Vec<_> = library
                .skill_files(&item.directory)?
                .into_iter()
                .map(|(path, bytes)| json!({ "path": path, "bytes": bytes }))
                .collect();
            Ok(json!({ "id": id, "files": files }))
        }
        ReadFile { path, .. } => Ok(json!({
            "id": id, "path": path, "content": library.skill_text(&item.directory, path)?
        })),
        List | Groups => unreachable!(),
    }
}
