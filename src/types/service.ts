/** 项目服务状态(与 Rust ServiceStatus 的 snake_case 序列化一致) */
export type ServiceStatus = "starting" | "running" | "exited" | "stopped" | "spawn_failed";

/** 服务一次启动/重启的命令历史 */
export interface ServiceHistoryRecord {
  generation: number;
  command: string;
  cwd: string;
  /** 触发来源:cli / tool / gui / restart */
  source: string;
  started_at: number;
  finished_at: number | null;
  exit_code: number | null;
}

/**
 * 由 RepoMeow 管理的项目服务(跨会话共享的长驻命令)。
 * 与 TerminalSessionInfo 不同:服务运行在独立隐藏 runner 中,id 和运行历史持久化，输出仅保留在内存,
 * 桌面或聊天会话退出不影响运行。
 */
export interface ServiceSessionInfo {
  id: number;
  /** 项目内共享名:同项目同 name 复用同一进程 */
  name: string;
  project_id: number;
  project_path: string;
  project_name: string;
  command: string;
  cwd: string;
  label: string;
  shell: string | null;
  /** 是否由 PTY runner 启动;true 时终端面板渲染可交互 xterm */
  pty: boolean;
  status: ServiceStatus;
  /** 命令进程 pid(仅运行中有值) */
  pid: number | null;
  /** runner 父进程 pid(停止整棵进程树用) */
  runner_pid: number | null;
  /** 重启代数:每次启动/重启 +1 */
  generation: number;
  /** 累计重启次数 */
  restarts: number;
  exit_code: number | null;
  started_at: number;
  finished_at: number | null;
  last_restart_at: number | null;
  /** 旧版日志路径，新会话为空串 */
  log_path: string;
  history: ServiceHistoryRecord[];
}

/** 服务日志读取结果(内容已剥离 ANSI/控制字符) */
export interface ServiceLogs {
  id: number;
  content: string;
  offset: number;
  next_offset: number;
  total_bytes: number;
  truncated: boolean;
}

/** PTY 附件读取结果(content 是原始字节的 base64,前端解码后写 xterm) */
export interface ServicePtyOutput {
  generation: number;
  id: number;
  /** 原始 PTY 字节(含 ANSI)的 base64 */
  content: string;
  offset: number;
  next_offset: number;
  total_bytes: number;
  truncated: boolean;
  running: boolean;
}

/** service up 的结果 */
export interface ServiceEnsureResult {
  session: ServiceSessionInfo;
  created: boolean;
  /** 已存在且运行中,本次复用未重启 */
  reused: boolean;
  /** 已存在但本次重新拉起(含退出后自动恢复) */
  restarted: boolean;
}
