//! 无头友好的桌面桥接:区分「仅通知已在运行的桌面」与「允许拉起桌面」。
//! 这里绝不 spawn GUI 进程;`try_notify_desktop_ipc` 直接复用 single-instance 的本地 IPC 通道。

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::terminal_tool::{create_request, wait_for_response};
use super::util::ToolFailure;
use crate::terminal_ipc::{TerminalIpcRequest, TERMINAL_IPC_ARG};

const DEFAULT_EVENT_TIMEOUT: Duration = Duration::from_secs(5);

/// 向**已经运行**的桌面实例发送一次 IPC 请求并等待结果。
///
/// 返回语义:
/// - `Ok(Some(value))`:桌面已处理成功并返回结果;
/// - `Ok(None)` / 错误码 `desktop_not_running` 的内部状态:桌面未运行或 IPC 通道不可连接,
///   调用方应据此降级为本地执行或自行提示,本函数**绝不会启动桌面应用**;
/// - `Err(ToolFailure)`:请求已送达但业务执行失败、响应超时或通道写入失败。
pub(crate) async fn try_notify_desktop_ipc(
    request: TerminalIpcRequest,
    response_timeout: Duration,
) -> Result<Option<Value>, ToolFailure> {
    let (request_path, response_path) = create_request(&request)?;
    let sent = forward_to_running_instance(&request_path, &response_path).await?;
    if !sent {
        remove_files(&request_path, &response_path);
        return Ok(None);
    }
    let result = wait_for_response(&request_path, &response_path, response_timeout).await;
    remove_files(&request_path, &response_path);
    result.map(Some)
}

/// 轻量事件通知(如 `report://generated`):桌面运行则广播并返回 `Ok(true)`;
/// 桌面未运行则跳过并返回 `Ok(false)`。payload 必须与前端该事件的约定结构一致
/// (报告事件为 `{ scheduleName: "", historyId, dateFrom, dateTo }`)。
pub(crate) async fn try_emit_desktop_event(
    event: &str,
    payload: Value,
) -> Result<bool, ToolFailure> {
    let request = TerminalIpcRequest::EmitEvent {
        event: event.to_string(),
        payload,
    };
    match try_notify_desktop_ipc(request, DEFAULT_EVENT_TIMEOUT).await? {
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

/// 供后续 `report history-update` 等模块复用:生成报告后的标准刷新通知。
#[allow(dead_code)] // 供报告 Worker 在 history-update 落库后直接调用。
pub(crate) async fn notify_report_generated(
    history_id: i64,
    date_from: &str,
    date_to: &str,
) -> Result<bool, ToolFailure> {
    try_emit_desktop_event(
        "report://generated",
        serde_json::json!({
            "scheduleName": "",
            "historyId": history_id,
            "dateFrom": date_from,
            "dateTo": date_to,
        }),
    )
    .await
}

fn remove_files(request_path: &Path, response_path: &Path) {
    let _ = std::fs::remove_file(request_path);
    let _ = std::fs::remove_file(response_path);
}

fn ipc_args(request_path: &Path, response_path: &Path) -> Vec<String> {
    vec![
        std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "repomeow".into()),
        TERMINAL_IPC_ARG.to_string(),
        request_path.to_string_lossy().into_owned(),
        response_path.to_string_lossy().into_owned(),
    ]
}

async fn forward_to_running_instance(
    request_path: &Path,
    response_path: &Path,
) -> Result<bool, ToolFailure> {
    let request = request_path.to_path_buf();
    let response = response_path.to_path_buf();
    tokio::task::spawn_blocking(move || forward_blocking(&request, &response))
        .await
        .map_err(|error| {
            ToolFailure::new("task_failed", "桌面 IPC 转发任务异常").with_detail(error.to_string())
        })?
}

#[cfg(target_os = "macos")]
fn forward_blocking(request_path: &Path, response_path: &Path) -> Result<bool, ToolFailure> {
    let identifier = "com.repomeow.desktop".replace(['.', '-'], "_");
    let socket = std::path::PathBuf::from(format!("/tmp/{identifier}_si.sock"));
    send_to_unix_socket(&socket, request_path, response_path)
}

#[cfg(target_os = "macos")]
fn send_to_unix_socket(
    socket: &Path,
    request_path: &Path,
    response_path: &Path,
) -> Result<bool, ToolFailure> {
    use std::io::{ErrorKind, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;

    let mut stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(false);
        }
        Err(error) => {
            return Err(
                ToolFailure::new("desktop_not_running", "无法连接已运行的桌面实例")
                    .with_detail(error.to_string()),
            );
        }
    };
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let payload = format!(
        "{cwd}\0\0{}",
        ipc_args(request_path, response_path).join("\0")
    );
    stream.write_all(payload.as_bytes()).map_err(|error| {
        ToolFailure::new("desktop_ipc_send_failed", "向桌面实例发送 IPC 失败")
            .with_detail(error.to_string())
    })?;
    let _ = stream.shutdown(Shutdown::Write);
    Ok(true)
}

#[cfg(target_os = "windows")]
fn forward_blocking(request_path: &Path, response_path: &Path) -> Result<bool, ToolFailure> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SendMessageTimeoutW, SMTO_NORMAL, WM_COPYDATA,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let class_name = wide("com.repomeow.desktop-sic");
    let window_name = wide("com.repomeow.desktop-siw");
    let hwnd: HWND = unsafe { FindWindowW(class_name.as_ptr(), window_name.as_ptr()) };
    if hwnd.is_null() {
        return Ok(false);
    }
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // tauri-plugin-single-instance 的 WMCOPYDATA_SINGLE_INSTANCE_DATA_NUL 协议使用
    // UTF-8 字节串（cwd\0arg1\0arg2，末尾不带额外 NUL），接收端按 cbData 字节数做 from_utf8_lossy。
    let text = format!(
        "{cwd}\0{}",
        ipc_args(request_path, response_path).join("\0")
    );
    let bytes = text.as_bytes();
    let data = COPYDATASTRUCT {
        dwData: 1543,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut core::ffi::c_void,
    };
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0 as WPARAM,
            &data as *const COPYDATASTRUCT as LPARAM,
            SMTO_NORMAL,
            10_000,
            std::ptr::null_mut(),
        )
    };
    if sent == 0 {
        // 窗口可能在发送前退出;按桌面未运行降级处理。
        return Ok(false);
    }
    Ok(true)
}

#[cfg(target_os = "linux")]
fn forward_blocking(request_path: &Path, response_path: &Path) -> Result<bool, ToolFailure> {
    // 通过 session bus 上已持有的 well-known name 调用 D-Bus 方法,不 spawn 桌面进程。
    // 服务未占用时 gdbus 快速返回非 0,按桌面未运行处理。
    let escape = |value: &str| format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"));
    let args = ipc_args(request_path, response_path);
    let list = args
        .iter()
        .map(|arg| escape(arg))
        .collect::<Vec<_>>()
        .join(", ");
    let cwd = std::env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let variant = format!("([{list}], {})", escape(&cwd));
    let output = std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "com.repomeow.desktop.SingleInstance",
            "--object-path",
            "/com/repomeow/desktop/SingleInstance",
            "--method",
            "org.SingleInstance.DBus.ExecuteCallback",
            &variant,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match output {
        Ok(status) if status.success() => Ok(true),
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_args_carry_internal_flag_and_both_paths() {
        let args = ipc_args(Path::new("/tmp/a.req.json"), Path::new("/tmp/a.resp.json"));
        assert_eq!(args[1], TERMINAL_IPC_ARG);
        assert!(args[2].ends_with("a.req.json"));
        assert!(args[3].ends_with("a.resp.json"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unix_socket_bridge_does_not_connect_missing_socket() {
        let dir = std::env::temp_dir().join(format!(
            "repomeow-bridge-{}",
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let sent = send_to_unix_socket(
            &dir.join("missing.sock"),
            &dir.join("a.request.json"),
            &dir.join("a.response.json"),
        )
        .unwrap();
        assert!(!sent);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unix_socket_payload_matches_single_instance_framing() {
        use std::io::Read;
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "repomeow-bridge-sock-{}",
            crate::time_util::now_ts_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("test.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let req = dir.join("a.request.json");
        let resp = dir.join("a.response.json");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut text = String::new();
            stream.read_to_string(&mut text).unwrap();
            text
        });
        assert!(send_to_unix_socket(&socket, &req, &resp).unwrap());
        let received = handle.join().unwrap();
        let (cwd, args) = received.split_once("\0\0").unwrap();
        assert!(!cwd.is_empty());
        assert_eq!(args.split('\0').nth(1), Some(TERMINAL_IPC_ARG));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
