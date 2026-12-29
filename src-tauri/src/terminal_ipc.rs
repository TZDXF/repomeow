//! CLI 与桌面进程之间的一次性终端控制握手。
//!
//! CLI 将请求写入应用数据目录并以内部参数拉起当前可执行文件。已有实例由
//! single-instance 插件接收参数;首个实例则在 setup 后处理同一组参数。结果通过
//! 临时文件原子写回,避免额外监听端口或创建脱离应用窗口的后台终端。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::terminal::{
    self, list_command_sessions_impl, run_command_session_impl, stop_command_session_impl,
    TerminalManager,
};
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::TerminalSessionInfo;
use crate::path_util::clean_str;

pub(crate) const TERMINAL_IPC_ARG: &str = "--repomeow-terminal-ipc";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum TerminalCommandRef {
    Npm { package: String, script: String },
    Custom { id: i64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum TerminalIpcRequest {
    List {
        project_directory: Option<String>,
    },
    Output {
        id: u64,
        project_directory: Option<String>,
    },
    Input {
        id: u64,
        project_directory: Option<String>,
        text: String,
        enter: bool,
    },
    Create {
        project_directory: String,
        command: TerminalCommandRef,
    },
    CreateShell {
        project_directory: String,
        shell: Option<String>,
        name: Option<String>,
    },
    Start {
        id: u64,
        project_directory: Option<String>,
    },
    Stop {
        id: u64,
        project_directory: Option<String>,
    },
    Restart {
        id: u64,
        project_directory: Option<String>,
    },
    RunHooks {
        project_directory: String,
        stage: String,
        hook_id: Option<i64>,
        work_dir: Option<String>,
    },
    TriggerWikiUpdateHooks {
        project_directory: String,
        work_dir: Option<String>,
        updated_page_ids: Vec<String>,
    },
    /// CLI 请求已运行的桌面实例向 WebView 广播轻量事件(不启动新实例)。
    EmitEvent {
        event: String,
        payload: Value,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct TerminalIpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl TerminalIpcResponse {
    fn success(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            code: None,
            message: None,
            detail: None,
        }
    }

    fn error(code: impl Into<String>, message: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            ok: false,
            result: None,
            code: Some(code.into()),
            message: Some(message.into()),
            detail,
        }
    }

    fn from_app(message: &str, error: AppError) -> Self {
        Self::error(error.code(), message, Some(error.to_string()))
    }
}

/// single-instance 回调与首个实例 setup 共用的入口。非内部参数直接忽略。
// 参数解析失败时直接以 TerminalIpcResponse(整结构 152 字节)作为错误值返回,
// 该结构本身就是回写文件的行格式;装箱会改动所有构造与匹配点。
#[allow(clippy::result_large_err)]
pub(crate) fn handle_desktop_args(app: &AppHandle, args: &[String]) {
    let Some(index) = args.iter().position(|arg| arg == TERMINAL_IPC_ARG) else {
        return;
    };
    let (Some(request_path), Some(response_path)) = (args.get(index + 1), args.get(index + 2))
    else {
        return;
    };
    let request_path = PathBuf::from(request_path);
    let response_path = PathBuf::from(response_path);
    let request = fs::read_to_string(&request_path)
        .map_err(|error| {
            TerminalIpcResponse::error(
                "terminal_ipc_read_failed",
                "读取终端控制请求失败",
                Some(error.to_string()),
            )
        })
        .and_then(|raw| {
            serde_json::from_str::<TerminalIpcRequest>(&raw).map_err(|error| {
                TerminalIpcResponse::error(
                    "terminal_ipc_invalid_request",
                    "终端控制请求格式无效",
                    Some(error.to_string()),
                )
            })
        });
    let _ = fs::remove_file(&request_path);
    let response = match request {
        Ok(_) if !request_matches_data_dir(app, &request_path) => TerminalIpcResponse::error(
            "data_directory_mismatch",
            "已运行的桌面程序使用不同的数据目录",
            None,
        ),
        Ok(request) => match dispatch(app, request) {
            Ok(result) => TerminalIpcResponse::success(result),
            Err(error) => TerminalIpcResponse::from_app("终端 Tab 操作失败", error),
        },
        Err(response) => response,
    };
    if let Err(error) = write_response(&response_path, &response) {
        eprintln!("[terminal-ipc] 写回 CLI 响应失败: {error}");
    }
}

fn request_matches_data_dir(app: &AppHandle, path: &Path) -> bool {
    let Ok(root) = crate::app_data_dir(app) else {
        return false;
    };
    let expected = root.join("ipc");
    match (
        path.parent()
            .and_then(|parent| fs::canonicalize(parent).ok()),
        fs::canonicalize(expected).ok(),
    ) {
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}

fn write_response(path: &Path, response: &TerminalIpcResponse) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec(response)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn clean_terminal_output(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .chars()
        .filter(|ch| *ch == '\n' || *ch == '\t' || !ch.is_control())
        .collect()
}

fn dispatch(app: &AppHandle, request: TerminalIpcRequest) -> AppResult<Value> {
    let manager = app.state::<Arc<TerminalManager>>().inner().clone();
    match request {
        TerminalIpcRequest::List { project_directory } => {
            let project_id = project_directory
                .as_deref()
                .map(|directory| resolve_project(app, directory).map(|project| project.0))
                .transpose()?;
            let sessions = list_command_sessions_impl(&manager)
                .into_iter()
                .filter(|session| project_id.is_none_or(|id| session.project_id == id))
                .collect::<Vec<_>>();
            Ok(json!({ "sessions": sessions }))
        }
        TerminalIpcRequest::Output {
            id,
            project_directory,
        } => {
            require_session(app, &manager, id, project_directory.as_deref())?;
            let output = terminal::get_command_session_output_impl(&manager, id)?;
            Ok(json!({ "id": id, "output": clean_terminal_output(&output) }))
        }
        TerminalIpcRequest::Input {
            id,
            project_directory,
            text,
            enter,
        } => {
            let project_filter = project_directory
                .as_deref()
                .map(|directory| resolve_project(app, directory).map(|project| project.0))
                .transpose()?;
            execute_terminal_input(&manager.0, project_filter, id, &text, enter)
        }
        TerminalIpcRequest::Create {
            project_directory,
            command,
        } => {
            let session = create_registered_session(app, &manager, &project_directory, command)?;
            Ok(json!({ "started": true, "session": session }))
        }
        TerminalIpcRequest::CreateShell {
            project_directory,
            shell,
            name,
        } => {
            let (project_id, project_name, project_path) =
                resolve_project(app, &project_directory)?;
            let session = terminal::create_shell_session_impl(
                app,
                &manager,
                project_id,
                &project_name,
                &project_path,
                shell,
                name.as_deref(),
                "cli",
            )?;
            Ok(json!({
                "started": true,
                "id": session.id,
                "kind": session.kind,
                "name": session.label,
                "session": session,
            }))
        }
        TerminalIpcRequest::Start {
            id,
            project_directory,
        } => {
            let session = require_session(app, &manager, id, project_directory.as_deref())?;
            if session.status == crate::models::TerminalSessionStatus::Running {
                return Ok(json!({ "started": false, "alreadyRunning": true, "session": session }));
            }
            let session = terminal::restart_command_session_impl(app, &manager, id)?;
            Ok(json!({ "started": true, "alreadyRunning": false, "session": session }))
        }
        TerminalIpcRequest::Stop {
            id,
            project_directory,
        } => {
            let session = require_session(app, &manager, id, project_directory.as_deref())?;
            let stop_requested = session.status == crate::models::TerminalSessionStatus::Running;
            if stop_requested {
                stop_command_session_impl(&manager, id)?;
            }
            Ok(json!({ "id": id, "stopRequested": stop_requested }))
        }
        TerminalIpcRequest::Restart {
            id,
            project_directory,
        } => {
            require_session(app, &manager, id, project_directory.as_deref())?;
            let session = terminal::restart_command_session_impl(app, &manager, id)?;
            Ok(json!({ "started": true, "session": session }))
        }
        TerminalIpcRequest::RunHooks {
            project_directory,
            stage,
            hook_id,
            work_dir,
        } => {
            let project_id = {
                let db = app.state::<Db>();
                let conn = db.0.lock().unwrap();
                crate::commands::hook::resolve_project_for_path(&conn, &project_directory)
                    .map(|(id, _, _)| id)
            }
            .ok_or_else(|| {
                AppError::coded(ErrorCode::ProjectNotFound, clean_str(&project_directory))
            })?;
            let batch_id = crate::commands::hook::runner::spawn_run_now(
                app, project_id, &stage, hook_id, work_dir,
            )?;
            let total: i64 = {
                let db = app.state::<Db>();
                let conn = db.0.lock().unwrap();
                conn.query_row(
                    "SELECT COUNT(*) FROM project_hook_runs WHERE batch_id = ?1",
                    [&batch_id],
                    |row| row.get(0),
                )?
            };
            Ok(json!({
                "batchId": batch_id,
                "projectId": project_id,
                "total": total,
            }))
        }
        TerminalIpcRequest::TriggerWikiUpdateHooks {
            project_directory,
            work_dir,
            updated_page_ids,
        } => {
            // 事件触发语义(非 RunHooks 的手动立即运行):按 enabled 与 source/branch/path 过滤,
            // 与桌面端 ai_update_wiki 的手动更新来源(manual)保持一致。
            let data_dir = crate::app_data_dir(app)?;
            let ctx = {
                let db = app.state::<Db>();
                let conn = db.0.lock().unwrap();
                crate::commands::hook::runner::build_wiki_update_context(
                    &conn,
                    &data_dir,
                    &project_directory,
                    work_dir.as_deref(),
                    &updated_page_ids,
                )?
            };
            let project_id = ctx.project_id;
            crate::commands::hook::runner::spawn_stage_hooks_with_context(app, ctx);
            Ok(json!({
                "triggered": true,
                "projectId": project_id,
            }))
        }
        TerminalIpcRequest::EmitEvent { event, payload } => {
            // 仅放行需要无头补发的前端缓存刷新事件,避免把 IPC 变成任意事件注入面。
            if event != "report://generated" {
                return Err(AppError::coded(
                    ErrorCode::InvalidPath,
                    format!("不允许经 CLI IPC 广播事件: {event}"),
                ));
            }
            app.emit(&event, payload)
                .map_err(|error| AppError::coded(ErrorCode::IoError, error.to_string()))?;
            Ok(json!({ "emitted": true, "event": event }))
        }
    }
}

fn resolve_project_in(
    conn: &rusqlite::Connection,
    directory: &str,
) -> AppResult<(i64, String, String)> {
    let directory = clean_str(directory);
    let project = crate::commands::project::get_by_path(conn, &directory)?
        .ok_or_else(|| AppError::coded(ErrorCode::ProjectNotFound, &directory))?;
    Ok((project.id, project.name, project.path))
}

fn resolve_project(app: &AppHandle, directory: &str) -> AppResult<(i64, String, String)> {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    resolve_project_in(&conn, directory)
}

fn require_session(
    app: &AppHandle,
    manager: &Arc<TerminalManager>,
    id: u64,
    project_directory: Option<&str>,
) -> AppResult<TerminalSessionInfo> {
    let project_id = project_directory
        .map(|directory| resolve_project(app, directory).map(|project| project.0))
        .transpose()?;
    list_command_sessions_impl(manager)
        .into_iter()
        .find(|session| {
            session.id == id && project_id.is_none_or(|project_id| session.project_id == project_id)
        })
        .ok_or_else(|| AppError::coded(ErrorCode::TerminalSessionNotFound, id.to_string()))
}

/// 向共享会话 PTY 写入输入,与 `service input` 使用同一底层 `service::input`:
/// 会话不存在报 `service_not_found`,非 PTY 或未运行报 `service_not_interactive`,无 kind 白名单。
pub(crate) fn execute_terminal_input(
    data_root: &Path,
    project_filter: Option<i64>,
    id: u64,
    text: &str,
    enter: bool,
) -> AppResult<Value> {
    let entry = crate::service::get(data_root, id)?;
    if project_filter.is_some_and(|project_id| entry.project_id != project_id) {
        return Err(AppError::coded(ErrorCode::ServiceNotFound, id.to_string()));
    }
    if text.is_empty() && !enter {
        return Err(AppError::coded(
            ErrorCode::CommandContentRequired,
            "input text",
        ));
    }
    let data = if enter {
        format!("{text}\r")
    } else {
        text.to_string()
    };
    crate::service::input(data_root, id, &data)?;
    Ok(json!({
        "id": id,
        "written": true,
        "bytesWritten": data.len(),
        "enter": enter,
    }))
}

fn command_not_found(detail: impl Into<String>) -> AppError {
    AppError::coded(ErrorCode::CommandNotFound, detail)
}

/// CLI 只能引用项目已有命令;最终命令文本统一由桌面端解析生成。
fn create_registered_session(
    app: &AppHandle,
    manager: &Arc<TerminalManager>,
    project_directory: &str,
    command: TerminalCommandRef,
) -> AppResult<TerminalSessionInfo> {
    let (project_id, project_name, project_path) = resolve_project(app, project_directory)?;
    match command {
        TerminalCommandRef::Npm { package, script } => {
            let group = crate::commands::script::package_scripts(&project_path)?
                .into_iter()
                .find(|group| group.dir == package)
                .ok_or_else(|| command_not_found(format!("npm package {package}")))?;
            let script = group
                .scripts
                .iter()
                .find(|item| item.name == script)
                .cloned()
                .ok_or_else(|| command_not_found(format!("npm script {package}:{script}")))?;
            let cwd = (group.dir != ".").then(|| {
                Path::new(&project_path)
                    .join(&group.dir)
                    .to_string_lossy()
                    .into_owned()
            });
            run_command_session_impl(
                app,
                "cli",
                manager,
                project_id,
                &project_name,
                &project_path,
                &format!("{} run {}", group.package_manager, script.name),
                cwd.as_deref(),
                None,
                Some("npm"),
                Some(&script.name),
            )
        }
        TerminalCommandRef::Custom { id } => {
            let custom = {
                let db = app.state::<Db>();
                let conn = db.0.lock().unwrap();
                crate::commands::script::list_commands(&conn, project_id)?
                    .into_iter()
                    .find(|item| item.id == id)
            }
            .ok_or_else(|| command_not_found(format!("custom command {id}")))?;
            run_command_session_impl(
                app,
                "cli",
                manager,
                project_id,
                &project_name,
                &project_path,
                &custom.command,
                None,
                None,
                Some("custom"),
                Some(&custom.name),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_uses_stable_action_and_camel_case_fields() {
        let request = TerminalIpcRequest::Create {
            project_directory: "D:/repo".into(),
            command: TerminalCommandRef::Npm {
                package: "apps/web".into(),
                script: "dev".into(),
            },
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(
            value,
            json!({
                "action": "create",
                "projectDirectory": "D:/repo",
                "command": {
                    "kind": "npm",
                    "package": "apps/web",
                    "script": "dev",
                },
            })
        );
        let decoded: TerminalIpcRequest = serde_json::from_value(value).unwrap();
        assert!(matches!(decoded, TerminalIpcRequest::Create { .. }));

        let input = serde_json::to_value(TerminalIpcRequest::Input {
            id: 7,
            project_directory: Some("D:/repo".into()),
            text: "y".into(),
            enter: true,
        })
        .unwrap();
        assert_eq!(input["action"], json!("input"));
        assert_eq!(input["projectDirectory"], json!("D:/repo"));
        assert_eq!(input["enter"], json!(true));
        let decoded: TerminalIpcRequest = serde_json::from_value(input).unwrap();
        assert!(matches!(decoded, TerminalIpcRequest::Input { id: 7, .. }));
    }

    #[test]
    fn run_hooks_request_uses_run_hooks_action_and_camel_case_fields() {
        let request = TerminalIpcRequest::RunHooks {
            project_directory: "D:/repo-worktree".into(),
            stage: "code_update".into(),
            hook_id: Some(42),
            work_dir: Some("D:/repo-worktree".into()),
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(
            value,
            json!({
                "action": "run_hooks",
                "projectDirectory": "D:/repo-worktree",
                "stage": "code_update",
                "hookId": 42,
                "workDir": "D:/repo-worktree",
            })
        );
        let decoded: TerminalIpcRequest = serde_json::from_value(value).unwrap();
        assert!(matches!(
            decoded,
            TerminalIpcRequest::RunHooks {
                hook_id: Some(42),
                ..
            }
        ));

        let minimal = serde_json::to_value(TerminalIpcRequest::RunHooks {
            project_directory: "D:/repo".into(),
            stage: "commit".into(),
            hook_id: None,
            work_dir: None,
        })
        .unwrap();
        assert_eq!(minimal["action"], json!("run_hooks"));
        assert!(minimal.get("hookId").is_some());
        assert!(minimal.get("workDir").is_some());
    }

    #[test]
    fn trigger_wiki_update_hooks_request_uses_action_and_camel_case_fields() {
        let request = TerminalIpcRequest::TriggerWikiUpdateHooks {
            project_directory: "D:/repo".into(),
            work_dir: Some("D:/repo-worktree".into()),
            updated_page_ids: vec!["overview".into(), "arch".into()],
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(
            value,
            json!({
                "action": "trigger_wiki_update_hooks",
                "projectDirectory": "D:/repo",
                "workDir": "D:/repo-worktree",
                "updatedPageIds": ["overview", "arch"],
            })
        );
        let decoded: TerminalIpcRequest = serde_json::from_value(value).unwrap();
        assert!(matches!(
            decoded,
            TerminalIpcRequest::TriggerWikiUpdateHooks {
                ref project_directory,
                ref work_dir,
                ref updated_page_ids,
            } if project_directory == "D:/repo"
                && work_dir.as_deref() == Some("D:/repo-worktree")
                && updated_page_ids == &["overview".to_string(), "arch".to_string()]
        ));

        // 反序列化旧格式 RunHooks 请求保持兼容
        let legacy: TerminalIpcRequest = serde_json::from_value(json!({
            "action": "run_hooks",
            "projectDirectory": "D:/repo",
            "stage": "wiki_update",
            "hookId": null,
            "workDir": "D:/repo-worktree",
        }))
        .unwrap();
        assert!(matches!(legacy, TerminalIpcRequest::RunHooks { .. }));
    }

    #[test]
    fn non_npm_session_input_matches_service_semantics_without_kind_restriction() {
        let root = std::env::temp_dir().join(format!(
            "repomeow-terminal-ipc-input-{}",
            crate::time_util::now_ts_nanos()
        ));
        let project = root.join("project");
        fs::create_dir_all(&project).unwrap();

        for kind in ["shell", "docker", "java", "custom"] {
            // 运行中的非 npm 会话可以 input,不再被 kind 白名单拒绝。
            let (running_id, input_path, _) = crate::service::seed_test_session(
                &root,
                &project,
                kind,
                crate::service::ServiceStatus::Running,
            );
            let value = execute_terminal_input(&root, None, running_id, "ls", true).unwrap();
            assert_eq!(value["written"], json!(true));
            assert_eq!(value["bytesWritten"], json!(3));
            assert_eq!(fs::read(&input_path).unwrap(), b"ls\r");

            // 同一批会话经 service 核心写入字节一致。
            let (service_id, service_input_path, _) = crate::service::seed_test_session(
                &root,
                &project,
                kind,
                crate::service::ServiceStatus::Running,
            );
            crate::service::input(&root, service_id, "ls\r").unwrap();
            assert_eq!(fs::read(&service_input_path).unwrap(), b"ls\r");

            // 未运行会话不再静默返回 written:false,而是与 service input 一样报 service_not_interactive。
            let (stopped_id, _, _) = crate::service::seed_test_session(
                &root,
                &project,
                kind,
                crate::service::ServiceStatus::Stopped,
            );
            let terminal_err =
                execute_terminal_input(&root, None, stopped_id, "x", false).unwrap_err();
            let service_err = crate::service::input(&root, stopped_id, "x").unwrap_err();
            assert_eq!(terminal_err.code(), "service_not_interactive");
            assert_eq!(terminal_err.code(), service_err.code());
        }

        // 不存在的会话与 service 一致报 service_not_found。
        let missing_err = execute_terminal_input(&root, None, 999_999, "x", false).unwrap_err();
        assert_eq!(missing_err.code(), "service_not_found");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn create_shell_request_serializes_camel_case() {
        let request = TerminalIpcRequest::CreateShell {
            project_directory: "D:/repo".into(),
            shell: Some("powershell".into()),
            name: Some("build".into()),
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["action"], json!("create_shell"));
        assert_eq!(value["projectDirectory"], json!("D:/repo"));
        assert_eq!(value["shell"], json!("powershell"));
        assert_eq!(value["name"], json!("build"));
    }

    #[test]
    fn project_resolution_uses_registered_active_project() {
        let root = std::env::temp_dir().join(format!(
            "repomeow-terminal-ipc-{}-{}",
            std::process::id(),
            crate::time_util::now_ts_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let db = Db::open(&root.join("projects.db")).unwrap();
        let conn = db.0.lock().unwrap();
        conn.execute(
            "INSERT INTO projects (path, name, created_at, updated_at) VALUES (?1, ?2, 0, 0)",
            [clean_str("D:/projects/demo"), "自定义项目名".to_string()],
        )
        .unwrap();

        let resolved = resolve_project_in(&conn, r"D:\projects\demo").unwrap();
        assert_eq!(resolved.1, "自定义项目名");
        assert_eq!(resolved.2, clean_str("D:/projects/demo"));

        conn.execute(
            "UPDATE projects SET archived_at = 1 WHERE id = ?1",
            [resolved.0],
        )
        .unwrap();
        let archived = resolve_project_in(&conn, "D:/projects/demo").unwrap_err();
        assert_eq!(archived.code(), "project_not_found");

        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn response_omits_unused_fields() {
        let success =
            serde_json::to_value(TerminalIpcResponse::success(json!({ "id": 1 }))).unwrap();
        assert_eq!(success, json!({ "ok": true, "result": { "id": 1 } }));
        let failure = serde_json::to_value(TerminalIpcResponse::error(
            "terminal_session_not_found",
            "终端 Tab 操作失败",
            Some("1".into()),
        ))
        .unwrap();
        assert_eq!(failure["ok"], json!(false));
        assert_eq!(failure["code"], json!("terminal_session_not_found"));
    }
}
