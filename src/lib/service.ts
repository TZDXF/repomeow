import { cmd } from "@/lib/tauri";
import type { ServiceLogs, ServicePtyOutput, ServiceSessionInfo } from "@/types";

/**
 * 项目服务(由 CLI / AI 创建,运行在独立隐藏 runner 中)。
 * 桌面命令、CLI 和 Agent 共用服务 ID。
 */

/** 当前项目的服务清单(运行中优先)。 */
export function listServiceSessions(projectId: number): Promise<ServiceSessionInfo[]> {
  return cmd<ServiceSessionInfo[]>("list_service_sessions", { projectId });
}

/** 单个服务状态。 */
export function getServiceSession(id: number): Promise<ServiceSessionInfo> {
  return cmd<ServiceSessionInfo>("get_service_session", { id });
}

/** 读取服务日志(tail 与 offset 二选一)。 */
export function getServiceSessionLogs(
  id: number,
  tail = 400,
  offset?: number,
): Promise<ServiceLogs> {
  return cmd<ServiceLogs>("get_service_session_logs", { id, tail, offset });
}

/** PTY 服务输出(原始 ANSI):offset 省略时回放最近一段,之后用 next_offset 续读。 */
export function getServicePtyOutput(
  id: number,
  offset?: number,
  maxBytes?: number,
): Promise<ServicePtyOutput> {
  return cmd<ServicePtyOutput>("get_service_pty_output", { id, offset, maxBytes });
}

/** 向运行中的 PTY 服务写入原始键盘/粘贴数据。 */
export function writeServiceInput(id: number, data: string): Promise<void> {
  return cmd<void>("write_service_input", { id, data });
}

/** 同步 PTY 服务的终端尺寸。 */
export function resizeServiceSession(id: number, cols: number, rows: number): Promise<void> {
  return cmd<void>("resize_service_session", { id, cols, rows });
}

/** 按原命令/目录重启:id 不变,输出重新计数。 */
export function restartServiceSession(id: number): Promise<ServiceSessionInfo> {
  return cmd<ServiceSessionInfo>("restart_service_session", { id });
}

/** 停止整棵进程树;id/历史保留。 */
export function stopServiceSession(id: number): Promise<ServiceSessionInfo> {
  return cmd<ServiceSessionInfo>("stop_service_session", { id });
}

/** 删除服务条目(运行中先停止);移除输出端点。 */
export function removeServiceSession(id: number): Promise<void> {
  return cmd<void>("remove_service_session", { id });
}
