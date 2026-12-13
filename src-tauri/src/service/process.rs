//! 项目服务进程辅助:存活探测与整棵进程树停止。
//!
//! runner 由 CLI/桌面进程以独立进程组(+ Windows 无窗口标志)拉起,所以:
//! - Windows 用 taskkill /T 杀整棵树(npm/pnpm 会派生 node);
//! - Unix runner 是进程组组长,直接 kill(-pid) 整组;
//! - 存活探测不依赖外部命令,避免每次 list 抖动时 fork 子进程。

#[cfg(windows)]
use std::process::Command;

/// 进程是否还活着(pid=0/None 视为不存活)。
#[allow(dead_code)]
pub(super) fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code) != 0;
            let _ = CloseHandle(handle);
            ok && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(unix)]
    {
        let result = unsafe { libc::kill(pid as i32, 0) };
        if result == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

/// 结束服务进程树:优先按 runner 进程组整组杀,runner 已死则退回到子进程。
pub(super) fn kill_service_tree(runner_pid: Option<u32>, child_pid: Option<u32>) {
    #[cfg(windows)]
    {
        for pid in [runner_pid, child_pid].into_iter().flatten() {
            if pid_alive(pid) {
                let _ = hidden(Command::new("taskkill"))
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .output();
            }
        }
    }
    #[cfg(unix)]
    {
        if let Some(pid) = runner_pid.filter(|pid| pid_alive(*pid)) {
            // runner 以 process_group(0) 启动,负号命中整个进程组
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
        if let Some(pid) = child_pid.filter(|pid| pid_alive(*pid)) {
            unsafe {
                // portable-pty starts a new session; the shell and its jobs may not share the runner group.
                libc::kill(-(pid as i32), libc::SIGKILL);
                libc::kill(pid as i32, libc::SIGKILL);
            }
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (runner_pid, child_pid);
    }
}

#[cfg(windows)]
fn hidden(mut command: Command) -> Command {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_zero_is_not_alive() {
        assert!(!pid_alive(0));
    }

    #[test]
    fn current_process_is_alive() {
        assert!(pid_alive(std::process::id()));
    }
}
