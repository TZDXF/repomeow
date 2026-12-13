//! 项目服务工具:跨会话共享的长驻命令(dev server / watch / 本地后端)。
//!
//! 与终端 Tab 的分工:
//! - 长驻服务/需要多个聊天会话共享的启动命令走 `ensure_project_service`;
//!   runner 独立于聊天会话与桌面窗口,同项目同 name 只起一份,id 和运行历史持久化，输出仅保留在内存;
//! - 一次性命令仍用 `bash` 或 `create_terminal_tab`。

use serde_json::json;
use tauri::{AppHandle, Manager};

use crate::commands::script;
use crate::error::{AppError, ErrorCode};
use crate::service::{ServiceEntry, ServiceSpec};

use super::terminal::resolve_ai_cwd;
use super::*;

fn service_root(app: &AppHandle) -> Result<std::path::PathBuf, ToolExecutionError> {
    crate::app_data_dir(app).map_err(tool_err)
}

fn project_service(
    app: &AppHandle,
    project_id: i64,
    id: u64,
) -> Result<ServiceEntry, ToolExecutionError> {
    let root = service_root(app)?;
    let entry = crate::service::get(&root, id).map_err(tool_err)?;
    if entry.project_id != project_id {
        return Err(tool_err(AppError::coded(
            ErrorCode::ServiceNotFound,
            id.to_string(),
        )));
    }
    Ok(entry)
}

fn metadata_text(entry: &ServiceEntry) -> String {
    pretty_json(entry)
}

pub(super) fn list_project_services_tool(app: &AppHandle, ctx: &ChatToolContext) -> AgentTool {
    tool(
        "list_project_services",
        "项目服务清单",
        "列出当前项目由 RepoMeow 管理的长驻服务(id/name/命令/状态/重启次数/最近退出码)。启动、读取日志、重启或停止服务前先调用;无参数。",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        false,
        {
            let app = app.clone();
            let project_id = ctx.project_id;
            move |_args, _on_update| {
                let app = app.clone();
                Box::pin(async move {
                    let Some(project_id) = project_id else {
                        return text_result("当前项目未在 RepoMeow 登记,无法使用项目服务。");
                    };
                    let root = service_root(&app)?;
                    let sessions = crate::service::list(&root, Some(project_id))
                        .map_err(tool_err)?;
                    if sessions.is_empty() {
                        return text_result("当前项目暂无由 RepoMeow 管理的服务。");
                    }
                    text_result(pretty_json(&serde_json::json!({ "sessions": sessions })))
                })
            }
        },
    )
}

pub(super) fn ensure_project_service_tool(app: &AppHandle, ctx: &ChatToolContext) -> AgentTool {
    tool(
        "ensure_project_service",
        "启动/复用项目服务",
        "确保项目服务在运行:同项目同 name 若已在运行则直接复用(不会重复启动);已退出/停止则沿用原 id 重启;不存在则创建。返回 id、状态、restarts;id 跨会话/重启保持稳定。服务由 PTY 托管,用户可在桌面终端面板直接输入。用于 dev server、watch、本地后端等长驻命令。参数:name(共享名,npm/custom 可缺省)、script / custom_id / command 三选一、cwd、label、shell、replace。",
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "minLength": 1,
                    "description": "项目内共享名;同一个 name 的 ensure 会复用同一进程。npm/custom 缺省取脚本/命令名,--command 必填。"
                },
                "script": {
                    "type": "string",
                    "description": "启动 package.json 中的 npm script(按项目包管理器执行),如 dev。"
                },
                "package": {
                    "type": "string",
                    "description": "package.json 所在项目相对目录,缺省根目录。"
                },
                "custom_id": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "启动已登记的自定义命令 id(来自 list_custom_commands)。"
                },
                "command": {
                    "type": "string",
                    "minLength": 1,
                    "description": "任意 shell 命令原文;需同时提供 name。"
                },
                "cwd": {
                    "type": "string",
                    "description": "工作目录,可选;必须是项目根或其子目录。"
                },
                "label": {
                    "type": "string",
                    "description": "展示名,可选。"
                },
                "shell": {
                    "type": "string",
                    "enum": ["cmd", "powershell", "gitbash", "sh"],
                    "description": "显式 shell,可选;缺省按平台。"
                },
                "replace": {
                    "type": "boolean",
                    "description": "同名服务运行中但命令/目录不同时,是否允许替换并重启;默认 false 返回冲突。"
                }
            },
            "additionalProperties": false
        }),
        true,
        {
            let app = app.clone();
            let project_id = ctx.project_id;
            let project_name = ctx.project_name.clone();
            let project_path = ctx.work_dir();
            move |args, _on_update| {
                let app = app.clone();
                let project_name = project_name.clone();
                let project_path = project_path.clone();
                Box::pin(async move {
                    let Some(project_id) = project_id else {
                        return Err(tool_err(AppError::coded(
                            ErrorCode::ProjectNotFound,
                            "项目未登记",
                        )));
                    };
                    let name = non_empty_opt(&args, "name")?;
                    let script_name = non_empty_opt(&args, "script")?;
                    let package = non_empty_opt(&args, "package")?;
                    let command = non_empty_opt(&args, "command")?;
                    let label = non_empty_opt(&args, "label")?;
                    let shell = non_empty_opt(&args, "shell")?;
                    let replace = arg_bool_opt(&args, "replace")?;
                    let custom_id = arg_u64_opt(&args, "custom_id")?;
                    let sources = [
                        script_name.is_some(),
                        custom_id.is_some(),
                        command.is_some(),
                    ]
                    .into_iter()
                    .filter(|value| *value)
                    .count();
                    if sources != 1 {
                        return Err(tool_err(invalid_arg(
                            "script / custom_id / command 必须且只能提供一个",
                        )));
                    }
                    let kind = if script_name.is_some() { "npm" } else if custom_id.is_some() { "custom" } else { "" };
                    let (default_name, resolved) = if let Some(script_name) = script_name {
                        let dir = package.as_deref().unwrap_or(".");
                        let groups = script::package_scripts(&project_path)
                            .map_err(tool_err)?;
                        let group = groups
                            .into_iter()
                            .find(|group| group.dir == dir)
                            .ok_or_else(|| {
                                tool_err(AppError::coded(
                                    ErrorCode::InvalidPath,
                                    format!("package.json 目录不存在: {dir}"),
                                ))
                            })?;
                        let found = group
                            .scripts
                            .iter()
                            .find(|item| item.name == script_name)
                            .ok_or_else(|| {
                                tool_err(AppError::coded(
                                    ErrorCode::CommandNotFound,
                                    format!("{dir}:{script_name}"),
                                ))
                            })?;
                        (
                            script_name.clone(),
                            format!("{} run {}", group.package_manager, found.name),
                        )
                    } else if let Some(id) = custom_id {
                        let db = app.state::<crate::db::Db>();
                        let conn = db.0.lock().unwrap();
                        let found = script::list_commands(&conn, project_id)
                            .map_err(tool_err)?
                            .into_iter()
                            .find(|item| item.id == id as i64)
                            .ok_or_else(|| {
                                tool_err(AppError::coded(
                                    ErrorCode::CommandNotFound,
                                    id.to_string(),
                                ))
                            })?;
                        (found.name, found.command)
                    } else {
                        (
                            String::new(),
                            command.unwrap_or_default().trim().to_string(),
                        )
                    };
                    let work_dir = non_empty_opt(&args, "cwd")?.or(if kind == "npm" { package } else { None });
                    let cwd = resolve_ai_cwd(&project_path, work_dir.as_deref())?;
                    let name = name
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| crate::service::command_name(&project_path, &cwd, &default_name));
                    if name.is_empty() {
                        return Err(tool_err(invalid_arg(
                            "command 需要同时提供 name(用于跨会话共享与稳定 id)",
                        )));
                    }

                    let root = service_root(&app)?;
                    let spec = ServiceSpec {
                        kind: kind.into(),
                        java_home: None,
                        project_id,
                        project_path: project_path.clone(),
                        project_name,
                        name,
                        command: resolved,
                        cwd,
                        label: label.unwrap_or_default(),
                        shell,
                        source: "tool".into(),
                        replace,
                    };
                    let outcome = tokio::task::spawn_blocking(move || {
                        crate::service::ensure(&root, spec)
                    })
                    .await
                    .map_err(|error| {
                        tool_err(AppError::coded(
                            ErrorCode::AiRequestFailed,
                            format!("启动服务任务失败: {error}"),
                        ))
                    })?
                    .map_err(tool_err)?;
                    let hint = if outcome.reused {
                        "服务已在运行,本次直接复用(未重复启动)。"
                    } else if outcome.created {
                        "已创建并启动服务。"
                    } else {
                        "服务此前已退出/停止,已沿用原 id 重启。"
                    };
                    text_result(format!(
                        "{hint}\n{}\n后续用 read_project_service_logs 读取输出;需要重启/停止时用 restart_project_service / stop_project_service,不要重复 create_terminal_tab。",
                        metadata_text(&outcome.session)
                    ))
                })
            }
        },
    )
}

pub(super) fn read_project_service_logs_tool(app: &AppHandle, ctx: &ChatToolContext) -> AgentTool {
    tool(
        "read_project_service_logs",
        "读项目服务日志",
        "读取指定项目服务的本轮内存输出(最多 2 MiB，重启清空，若要完整日志请启动前使用 Shell 重定向)。参数:id(必填,来自 list_project_services)、tail(最近 N 行,默认 400)、offset(从字节偏移续读,与 tail 二选一)。",
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "服务 id。"
                },
                "tail": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 5000,
                    "description": "最近 N 行,默认 400。"
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "从指定字节偏移续读(与 tail 互斥)。"
                }
            },
            "required": ["id"],
            "additionalProperties": false
        }),
        false,
        {
            let app = app.clone();
            let project_id = ctx.project_id;
            move |args, _on_update| {
                let app = app.clone();
                Box::pin(async move {
                    let Some(project_id) = project_id else {
                        return Err(tool_err(AppError::coded(
                            ErrorCode::ProjectNotFound,
                            "项目未登记",
                        )));
                    };
                    let id =
                        arg_u64_opt(&args, "id")?.ok_or_else(|| tool_err(invalid_arg("id")))?;
                    let entry = project_service(&app, project_id, id)?;
                    let tail = arg_u64_opt(&args, "tail")?.unwrap_or(400) as usize;
                    let offset = arg_u64_opt(&args, "offset")?;
                    let root = service_root(&app)?;
                    let logs = crate::service::logs(
                        &root,
                        id,
                        if offset.is_some() { None } else { Some(tail) },
                        offset,
                        crate::service::LOG_READ_MAX_BYTES,
                    )
                    .map_err(tool_err)?;
                    let body = if logs.content.is_empty() {
                        "(暂无日志输出;服务可能仍在启动,稍后再读)".to_string()
                    } else {
                        truncate_bytes(logs.content, TOOL_RESULT_MAX_BYTES)
                    };
                    text_result(format!(
                        "{}\n\n<service_logs offset=\"{}\" total=\"{}\">\n{body}\n</service_logs>",
                        metadata_text(&entry),
                        logs.offset,
                        logs.total_bytes
                    ))
                })
            }
        },
    )
}

pub(super) fn restart_project_service_tool(app: &AppHandle, ctx: &ChatToolContext) -> AgentTool {
    tool(
        "restart_project_service",
        "重启项目服务",
        "按原命令/工作目录重启项目服务;id 不变,generation+1,清空本轮输出。参数:id(必填)。",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "integer", "minimum": 1, "description": "服务 id。"}
            },
            "required": ["id"],
            "additionalProperties": false
        }),
        true,
        {
            let app = app.clone();
            let project_id = ctx.project_id;
            move |args, _on_update| {
                let app = app.clone();
                Box::pin(async move {
                    let Some(project_id) = project_id else {
                        return Err(tool_err(AppError::coded(
                            ErrorCode::ProjectNotFound,
                            "项目未登记",
                        )));
                    };
                    let id =
                        arg_u64_opt(&args, "id")?.ok_or_else(|| tool_err(invalid_arg("id")))?;
                    project_service(&app, project_id, id)?;
                    let root = service_root(&app)?;
                    let entry = tokio::task::spawn_blocking(move || {
                        crate::service::restart(&root, id, "tool")
                    })
                    .await
                    .map_err(|error| {
                        tool_err(AppError::coded(
                            ErrorCode::AiRequestFailed,
                            format!("重启服务任务失败: {error}"),
                        ))
                    })?
                    .map_err(tool_err)?;
                    text_result(format!(
                        "已重启服务(id 不变,输出已重置):\n{}",
                        metadata_text(&entry)
                    ))
                })
            }
        },
    )
}

pub(super) fn stop_project_service_tool(app: &AppHandle, ctx: &ChatToolContext) -> AgentTool {
    tool(
        "stop_project_service",
        "停止项目服务",
        "停止项目服务整棵进程树;id/历史保留,之后 ensure 会沿用原 id 重启。参数:id(必填)。",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "integer", "minimum": 1, "description": "服务 id。"}
            },
            "required": ["id"],
            "additionalProperties": false
        }),
        true,
        {
            let app = app.clone();
            let project_id = ctx.project_id;
            move |args, _on_update| {
                let app = app.clone();
                Box::pin(async move {
                    let Some(project_id) = project_id else {
                        return Err(tool_err(AppError::coded(
                            ErrorCode::ProjectNotFound,
                            "项目未登记",
                        )));
                    };
                    let id =
                        arg_u64_opt(&args, "id")?.ok_or_else(|| tool_err(invalid_arg("id")))?;
                    project_service(&app, project_id, id)?;
                    let root = service_root(&app)?;
                    let entry =
                        tokio::task::spawn_blocking(move || crate::service::stop(&root, id))
                            .await
                            .map_err(|error| {
                                tool_err(AppError::coded(
                                    ErrorCode::AiRequestFailed,
                                    format!("停止服务任务失败: {error}"),
                                ))
                            })?
                            .map_err(tool_err)?;
                    text_result(format!(
                        "已停止服务(id/历史保留):\n{}",
                        metadata_text(&entry)
                    ))
                })
            }
        },
    )
}
