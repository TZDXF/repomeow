use std::collections::HashSet;
use std::fs;
use std::path::Path;

use clap::{ArgGroup, Subcommand};
use serde_json::{Value, json};

use super::util::{ToolFailure, home_dir, read_stdin_limited, repomeow_data_root};
use crate::commands::ai::{
    Library, McpServer, McpServerInput, RlError, RlResult, codes, global_assign_core,
    global_import_core, global_resource_snapshot, mutate_local, project_add_core,
    project_assign_core, project_claim_core, project_import_core, project_remove_core,
    project_repair_core, project_resource_snapshot, resource_import, resource_ops,
};

/// MCP 输入文件或 stdin 的最大字节数(1 MiB)。
pub(crate) const MCP_INPUT_MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, Subcommand)]
pub(super) enum ResourceCommands {
    /// 资源库技能、分组与技能导入
    #[command(subcommand)]
    Skill(SkillCommands),
    /// 资源库 MCP 服务器查询与 CRUD
    #[command(subcommand)]
    Mcp(McpCommands),
    /// 项目资源查询(不带子命令)或部署/认领/修复写入
    Project {
        /// 项目目录(不要求已在 RepoMeow 登记;写子命令中可放在子命令后)
        #[arg(
            short = 'd',
            long,
            global = true,
            visible_short_alias = 'p',
            value_parser = crate::path_util::absolute_project_path
        )]
        directory: Option<String>,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: Option<String>,
        #[command(subcommand)]
        action: Option<ProjectResourceWrite>,
    },
    /// 用户主目录全局部署查询(不带子命令)或全局分配写入
    Global {
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: Option<String>,
        #[command(subcommand)]
        action: Option<GlobalResourceWrite>,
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
    /// 读取相对路径指向的 UTF-8 文本(最多 1 MiB)
    ReadFile {
        #[arg(long)]
        id: String,
        #[arg(long)]
        path: String,
    },
    /// 从文件夹、zip 压缩包或 Git URL 三选一导入技能;自动写本地 git 快照并在释放跨进程锁后尝试远端同步
    #[command(group(ArgGroup::new("source").required(true).multiple(false).args([
        "folder", "archive", "url"
    ])))]
    Import {
        /// 本地技能文件夹(或其子目录中包含 SKILL.md)
        #[arg(long)]
        folder: Option<String>,
        /// 本地 zip 压缩包(最大 100 MiB,防 zip-slip 与解压炸弹)
        #[arg(long)]
        archive: Option<String>,
        /// http/https Git 仓库 URL;在跨进程写锁外克隆(120s 超时),再进短临界区导入
        #[arg(long)]
        url: Option<String>,
        /// 可选:导入后归入的已有分组 id 或精确分组名;分组不存在则整次不导入
        #[arg(long)]
        group: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(super) enum McpCommands {
    /// 列出服务器(默认把 command、全部 args、url 及 env/headers 的值全部置为 ***)
    List,
    /// 查询单个服务器配置
    Get {
        #[arg(long)]
        id: String,
        /// 明文输出完整配置,可能包含密钥
        #[arg(long)]
        show_secrets: bool,
    },
    /// 从 JSON 文件或 stdin 新建 MCP(McpServerInput);id 与 createdAt/updatedAt 由后端生成,无需在文件内提供
    #[command(group(ArgGroup::new("input").required(true).multiple(false).args(["file", "stdin"])))]
    Create {
        /// 单个 McpServerInput JSON 文件(最多 1 MiB;字段 name/transport/command 或 url/args/env/headers 等)
        #[arg(long)]
        file: Option<String>,
        /// 从标准输入读取单个 McpServerInput JSON(最多 1 MiB,在获取任何写锁前读完)
        #[arg(long)]
        stdin: bool,
        #[arg(skip)]
        loaded: Option<McpServerInput>,
    },
    /// 用完整 McpServerInput 替换指定 id 的 MCP 定义(未传字段按 serde 默认补齐,非局部 patch)
    #[command(group(ArgGroup::new("input").required(true).multiple(false).args(["file", "stdin"])))]
    Update {
        #[arg(long)]
        id: String,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        stdin: bool,
        #[arg(skip)]
        loaded: Option<McpServerInput>,
    },
    /// 按 id 删除资源库中的 MCP 定义(不会自动卸载已部署到项目的同名配置)
    Delete {
        #[arg(long)]
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub(super) enum ProjectResourceWrite {
    /// 把库资源 ID 加入项目 shortlist(仅登记候选列表,不自动部署到 Agent;部署请用 assign);返回 {applied,failures}
    Add {
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        /// 逗号分隔的资源库资源 ID,如 sk_1,mcp_2
        #[arg(long, value_delimiter = ',')]
        ids: Vec<String>,
        /// 乐观并发 revision:取自 `resource project -d <dir>` 对应 kind 快照的 revision
        #[arg(long)]
        revision: String,
    },
    /// 设定某资源部署到的完整目标 Agent 集合(未列出的已有部署会解除;部分解除用 remove --agents)
    Assign {
        #[arg(long)]
        id: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        /// 逗号分隔的目标 Agent id,如 claude,codex(有效目标见 `resource project` 或 project_ai_targets)
        #[arg(long, value_delimiter = ',')]
        agents: Vec<String>,
        #[arg(long)]
        revision: String,
    },
    /// 移除项目内资源;不传 --agents 时解除全部部署并移出 shortlist,传 --agents 时仅解除指定 Agent 部署
    Remove {
        #[arg(long)]
        id: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        /// 可选:仅解除这些 Agent 的部署(逗号分隔);不传则移除整个项目资源
        #[arg(long, value_delimiter = ',')]
        agents: Option<Vec<String>>,
        #[arg(long)]
        revision: String,
    },
    /// 认领项目内非托管资源为本地来源(不进资源库);skills 的 --source 为目录,mcp 需 --source 配置文件路径及 --name
    Claim {
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        #[arg(long)]
        source: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        revision: String,
    },
    /// 把项目内非托管资源导入资源库(同名复用已有库条目)并认领为托管配置;返回 {resourceId,existed}
    #[command(name = "import-local", visible_alias = "import")]
    ImportLocal {
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        #[arg(long)]
        source: String,
        /// MCP 服务器名;kind=mcp 时必填
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        revision: String,
    },
    /// 修复异常部署:reapply 以来源覆盖本地修改(会丢弃本地改动),detach 仅删托管记录并保留本地文件
    Repair {
        #[arg(long)]
        id: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        #[arg(long)]
        agent: String,
        #[arg(long, value_parser = ["reapply", "detach"])]
        action: String,
        #[arg(long)]
        revision: String,
    },
}

#[derive(Debug, Subcommand)]
pub(super) enum GlobalResourceWrite {
    /// 把一个库资源分配到指定全局 Agent;revision 取自 `resource global --kind ...` 对应 kind 快照的 revision
    Assign {
        #[arg(long)]
        agent: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        #[arg(long)]
        resource: String,
        #[arg(long)]
        revision: String,
        /// 强制以库来源覆盖该 Agent 上的同名本地修改(注意:强制仅作用于当前 --agent)
        #[arg(long)]
        force: bool,
    },
    /// 从指定全局 Agent 解除该资源部署(已认领链接仅解除管理并保留原文件);别名 unassign
    #[command(name = "remove", visible_alias = "unassign")]
    Remove {
        #[arg(long)]
        agent: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        #[arg(long)]
        resource: String,
        #[arg(long)]
        revision: String,
        #[arg(long)]
        force: bool,
    },
    /// 把某全局 Agent 已有的非托管本地资源收入资源库并认领为托管;--resource 为 `resource global` 快照中 local: 开头的资源 id
    Import {
        #[arg(long)]
        agent: String,
        #[arg(long, value_parser = ["skills", "mcp"])]
        kind: String,
        #[arg(long)]
        resource: String,
        #[arg(long)]
        revision: String,
    },
}

/// 在 run_cli 获取任何跨进程写锁前读取 MCP `--file`/`--stdin` 并做 JSON schema 解析。
pub(super) fn preload(command: &mut ResourceCommands) -> Result<(), ToolFailure> {
    if let ResourceCommands::Mcp(
        McpCommands::Create { loaded, .. } | McpCommands::Update { loaded, .. },
    ) = &*command
    {
        if loaded.is_some() {
            return Ok(());
        }
    }
    let (file, use_stdin, loaded) = match command {
        ResourceCommands::Mcp(
            McpCommands::Create {
                file,
                stdin,
                loaded,
            }
            | McpCommands::Update {
                file,
                stdin,
                loaded,
                ..
            },
        ) => (file, *stdin, loaded),
        _ => return Ok(()),
    };
    let text = if use_stdin {
        read_stdin_limited(MCP_INPUT_MAX_BYTES)?
    } else {
        read_mcp_file(file.as_deref().unwrap_or_default())?
    };
    let def = parse_mcp_input(&text)?;
    *loaded = Some(def);
    Ok(())
}

fn read_mcp_file(path: &str) -> Result<String, ToolFailure> {
    let meta = fs::metadata(path).map_err(|e| {
        ToolFailure::new("invalid_arguments", "无法读取 MCP JSON 文件").with_detail(e.to_string())
    })?;
    if !meta.is_file() || meta.len() > MCP_INPUT_MAX_BYTES as u64 {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "MCP JSON 必须是普通文件且不超过 1 MiB",
        ));
    }
    let bytes = fs::read(path).map_err(|e| {
        ToolFailure::new("invalid_arguments", "无法读取 MCP JSON 文件").with_detail(e.to_string())
    })?;
    if bytes.len() > MCP_INPUT_MAX_BYTES {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "MCP JSON 文件超过 1 MiB 上限",
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| {
        ToolFailure::new("invalid_arguments", "MCP JSON 必须是 UTF-8 文本")
            .with_detail(e.to_string())
    })?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

fn parse_mcp_input(text: &str) -> Result<McpServerInput, ToolFailure> {
    let def: McpServerInput = serde_json::from_str(text).map_err(|e| {
        ToolFailure::new("invalid_arguments", "MCP JSON 不符合 McpServerInput 结构")
            .with_detail(e.to_string())
    })?;
    if def
        .env
        .keys()
        .chain(def.headers.keys())
        .any(|k| k.trim().is_empty())
    {
        return Err(ToolFailure::new(
            "invalid_arguments",
            "MCP env/headers 的键不能为空",
        ));
    }
    Ok(def)
}

fn clean_items(items: Vec<String>, label: &str) -> Result<Vec<String>, ToolFailure> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let item = item.trim();
        if item.is_empty() {
            return Err(ToolFailure::new(
                "invalid_arguments",
                format!("{label} 不能包含空值"),
            ));
        }
        if seen.insert(item.to_string()) {
            out.push(item.to_string());
        }
    }
    if out.is_empty() {
        return Err(ToolFailure::new(
            "invalid_arguments",
            format!("{label} 不能为空"),
        ));
    }
    Ok(out)
}

fn rl_to_failure(e: RlError) -> ToolFailure {
    let detail = e.message();
    if detail.is_empty() {
        ToolFailure::new(e.code(), "AI 资源操作失败")
    } else {
        ToolFailure::new(e.code(), "AI 资源操作失败").with_detail(detail)
    }
}

pub(super) fn run(mut command: ResourceCommands) -> Result<Value, ToolFailure> {
    preload(&mut command)?;
    let root = repomeow_data_root()?;
    let library = Library::from_data_dir(&root);
    execute(&root, &library, command).map_err(rl_to_failure)
}

fn execute(root: &Path, library: &Library, command: ResourceCommands) -> RlResult<Value> {
    match command {
        ResourceCommands::Skill(command) => skill(root, library, command),
        ResourceCommands::Mcp(command) => mcp(root, library, command),
        ResourceCommands::Project {
            directory,
            kind,
            action,
        } => {
            let directory = directory
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| RlError::coded("invalid_arguments", "缺少 -d/--directory"))?;
            if let Some(action) = action {
                return project_write(library, &directory, action);
            }
            snapshots(kind, |k| project_resource_snapshot(library, &directory, k))
        }
        ResourceCommands::Global { kind, action } => {
            if let Some(action) = action {
                let home = home_dir().ok_or_else(|| {
                    RlError::coded("home_directory_unavailable", "无法确定当前用户主目录")
                })?;
                return global_write(library, &home, action);
            }
            let home = home_dir().ok_or_else(|| {
                RlError::coded("home_directory_unavailable", "无法确定当前用户主目录")
            })?;
            snapshots(kind, |k| global_resource_snapshot(library, &home, k, false))
        }
    }
}

fn skill(root: &Path, library: &Library, command: SkillCommands) -> RlResult<Value> {
    use SkillCommands::*;
    if let Import {
        folder,
        archive,
        url,
        group,
    } = &command
    {
        // URL 克隆在跨进程资源锁之外完成,临时目录在导入结束后自动清理。
        let prepared_url = url
            .as_deref()
            .map(resource_import::prepare_skill_url_import)
            .transpose()?;
        return mutate_local(root, |lib| {
            import_with_group(
                lib,
                folder.as_deref(),
                archive.as_deref(),
                prepared_url.as_ref(),
                group.as_deref(),
            )
        })
        .map(|outcome| json!(outcome));
    }
    let index = library.skills()?;
    let id = match &command {
        List => return Ok(json!(index.skills)),
        Groups => return Ok(json!(index.groups)),
        Get { id } | Read { id } | Files { id } | ReadFile { id, .. } => id,
        Import { .. } => unreachable!(),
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
        List | Groups | Import { .. } => unreachable!(),
    }
}

fn import_with_group(
    lib: &Library,
    folder: Option<&str>,
    archive: Option<&str>,
    prepared_url: Option<&resource_import::PreparedSkillUrlImport>,
    group: Option<&str>,
) -> RlResult<crate::commands::ai::SkillImportOutcome> {
    let group_id = match group.map(str::trim).filter(|g| !g.is_empty()) {
        Some(wanted) => {
            let groups = resource_ops::skill_list(lib)?.groups;
            let found = groups
                .into_iter()
                .find(|g| g.id == wanted || g.name == wanted)
                .ok_or_else(|| RlError::coded(codes::GROUP_NOT_FOUND, wanted))?;
            Some(found.id)
        }
        None => None,
    };
    let mut outcome = if let Some(path) = folder {
        resource_import::skill_import_folder(lib, path)?
    } else if let Some(path) = archive {
        resource_import::skill_import_archive(lib, path)?
    } else if let Some(prepared) = prepared_url {
        prepared.import(lib)?
    } else {
        return Err(RlError::coded(
            codes::IMPORT_SOURCE_INVALID,
            "missing source",
        ));
    };
    if let Some(group_id) = group_id {
        for item in &mut outcome.imported {
            *item = resource_ops::skill_update(
                lib,
                &item.id,
                None,
                None,
                Some(vec![group_id.clone()]),
                None,
            )?;
        }
    }
    Ok(outcome)
}

fn mcp(root: &Path, library: &Library, command: McpCommands) -> RlResult<Value> {
    match command {
        McpCommands::List => Ok(json!(
            library
                .servers()?
                .into_iter()
                .map(masked)
                .collect::<Vec<_>>()
        )),
        McpCommands::Get { id, show_secrets } => {
            let server = library
                .servers()?
                .into_iter()
                .find(|s| s.id == id)
                .ok_or_else(|| RlError::coded(codes::MCP_NOT_FOUND, id))?;
            Ok(if show_secrets {
                json!(server)
            } else {
                masked(server)
            })
        }
        McpCommands::Create { loaded, .. } => {
            let def =
                loaded.ok_or_else(|| RlError::coded("invalid_arguments", "MCP 输入未加载"))?;
            mutate_local(root, |lib| resource_ops::mcp_create(lib, &def)).map(|s| json!(s))
        }
        McpCommands::Update { id, loaded, .. } => {
            let def =
                loaded.ok_or_else(|| RlError::coded("invalid_arguments", "MCP 输入未加载"))?;
            mutate_local(root, |lib| resource_ops::mcp_update(lib, &id, &def)).map(|s| json!(s))
        }
        McpCommands::Delete { id } => {
            mutate_local(root, |lib| resource_ops::mcp_delete(lib, &id))?;
            Ok(json!({ "deleted": id }))
        }
    }
}

fn project_write(
    library: &Library,
    directory: &str,
    action: ProjectResourceWrite,
) -> RlResult<Value> {
    match action {
        ProjectResourceWrite::Add {
            kind,
            ids,
            revision,
        } => {
            let ids = clean_items(ids, "ids")
                .map_err(|e| RlError::coded("invalid_arguments", e.message))?;
            Ok(json!(project_add_core(
                library, directory, &kind, &ids, &revision
            )?))
        }
        ProjectResourceWrite::Assign {
            id,
            kind,
            agents,
            revision,
        } => {
            let agents = clean_items(agents, "agents")
                .map_err(|e| RlError::coded("invalid_arguments", e.message))?;
            Ok(json!(project_assign_core(
                library, directory, &kind, &id, &agents, &revision
            )?))
        }
        ProjectResourceWrite::Remove {
            id,
            kind,
            agents,
            revision,
        } => {
            let agents = match agents {
                Some(items) => Some(
                    clean_items(items, "agents")
                        .map_err(|e| RlError::coded("invalid_arguments", e.message))?,
                ),
                None => None,
            };
            Ok(json!(project_remove_core(
                library,
                directory,
                &kind,
                &id,
                agents.as_deref(),
                &revision
            )?))
        }
        ProjectResourceWrite::Claim {
            kind,
            source,
            name,
            revision,
        } => Ok(json!(project_claim_core(
            library,
            directory,
            &kind,
            &source,
            name.as_deref(),
            &revision
        )?)),
        ProjectResourceWrite::ImportLocal {
            kind,
            source,
            name,
            revision,
        } => Ok(json!(project_import_core(
            library,
            directory,
            &kind,
            &source,
            name.as_deref(),
            &revision
        )?)),
        ProjectResourceWrite::Repair {
            id,
            kind,
            agent,
            action,
            revision,
        } => {
            project_repair_core(library, directory, &kind, &id, &agent, &action, &revision)?;
            Ok(json!({ "ok": true, "resourceId": id, "agentId": agent, "action": action }))
        }
    }
}

fn global_write(library: &Library, home: &Path, action: GlobalResourceWrite) -> RlResult<Value> {
    match action {
        GlobalResourceWrite::Assign {
            agent,
            kind,
            resource,
            revision,
            force,
        } => {
            let agents = vec![agent.clone()];
            Ok(json!(global_assign_core(
                library,
                home,
                &kind,
                &resource,
                &agents,
                &revision,
                force.then_some(agent.as_str()),
                false,
                Some(agent.as_str()),
                None,
                None,
            )?))
        }
        GlobalResourceWrite::Remove {
            agent,
            kind,
            resource,
            revision,
            force,
        } => Ok(json!(global_assign_core(
            library,
            home,
            &kind,
            &resource,
            &[],
            &revision,
            force.then_some(agent.as_str()),
            false,
            Some(agent.as_str()),
            None,
            None,
        )?)),
        GlobalResourceWrite::Import {
            agent,
            kind,
            resource,
            revision,
        } => Ok(json!(global_import_core(
            library, home, &kind, &resource, &agent, &revision
        )?)),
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
    // 启动命令、位置参数、URL 路径也可能含凭据,保留字段形状和键名。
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
