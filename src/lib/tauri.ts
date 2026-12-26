import { measure } from "./bench-ipc";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { i18n } from "@/i18n";

interface SerializedAppError {
  code?: unknown;
  message?: unknown;
}

type WrappedCommandError = Error & {
  /** Rust 后端错误码(供 catch 站点做条件分支,如推送被拒绝时给出快捷操作) */
  code?: string;
  cause?: unknown;
};

/**
 * 通用兜底错误码:i18n 文案仅笼统的"X 失败",诊断价值几乎全靠后端附带的原始
 * stderr / 错误细节(message)。命中这些码时把 message 追加展示,避免用户只看到
 * 一句无信息的"git 命令失败"。特定码(如 git_repo_not_found)后端 message 为空,
 * 不在此列,仅展示友好的 i18n 文案。
 */
const GENERIC_DETAIL_CODES = new Set([
  "save_source_changed",
  "report_identity_missing",
  "move_service_active",
  "move_worktree",
  "move_wiki_conflict",
  "move_rollback_failed",
  "git_command_failed",
  "git_push_failed",
  "git_pull_failed",
  "git_log_failed",
  "git_clone_failed",
  "git_task_failed",
  "git_noise_fallback",
  // 拉取被 worktree 检出的分支:message 里的 worktree 路径是用户该去操作的地点
  "git_fetch_into_checked_out",
  // 合并目标分支未被检出且无法快进:message 里的目标分支名是关键上下文
  "git_merge_needs_checkout",
  "search_invalid_glob",
  // Docker:i18n 文案只有一句"操作失败",不附带 message 就丢了 stderr 诊断信息
  "docker_action_failed",
  "docker_save_failed",
  "docker_compose_parse_failed",
  "docker_exec_failed",
  "docker_task_failed",
  // JDK 在线安装:文案只有一句"安装失败",message 里的 URL/HTTP 状态/目标路径是排障关键
  "jdk_install_failed",
  // 工具链操作:message 里的工具/操作名或非法版本值是定位问题的关键
  "toolchain_op_unsupported",
  "toolchain_version_invalid",
  // Agent 后端:i18n 文案只有一句"X 失败",message 里的程序路径 / OS 错误 /
  // stderr 尾部(agent 未登录、适配器报错)是排障关键
  "agent_not_detected",
  "agent_spawn_failed",
  "agent_handshake_failed",
  "agent_prompt_failed",
  // 内嵌终端进程启动失败:message 携带底层 OS 错误(如 shell 路径不存在)
  "terminal_spawn_failed",
  // 通知渠道:文案只有「通知发送失败」,message 里的飞书业务码 / HTTP 状态是排障关键
  "notify_send_failed",
  // Hook:前置拦截原因、WebHook/AI 动作失败详情与非法配置原因均在后端 message 中
  "hook_stage_blocked",
  "hook_action_failed",
  "hook_invalid_config",
  // SQLite 层错误:文案只有一句「数据库错误」,message 里的 `no such column: options`
  // 之类原始错误才是排障关键(通知渠道加载失败即由此定位)
  "db_error",
  // IO 与配置冲突:原文案只有笼统描述甚至空 {context} 占位符,具体路径/原因在 message 中
  "io_error",
  "project_ai_conflict",
  // GitHub CLI:i18n 文案只有「gh 调用失败 / 返回内容无法解析」,
  // message 里带退出码与 stderr 尾部(账号仓库列表加载失败时尤其需要)
  "gh_cli_command_failed",
  "glab_cli_failed",
  "gh_cli_output_parse_failed",
  // AI 提供商:文案是「key 无效 / 网络不可达 / 超时」的一类归因,
  // message 里的 status + 响应体摘要(已脱敏)才是定位具体原因的关键
  "ai_request_failed",
  "ai_auth_failed",
  "ai_endpoint_not_found",
  "ai_network_unreachable",
  "ai_timeout",
  "ai_response_error",
  "ai_response_parse_failed",
]);

/**
 * 将 Tauri 拒绝对象翻译为本地化文本。
 * - 命中 `errors.<code>` i18n key → 返回本地化文本(通用兜底码额外追加原始 message)
 * - 未命中但有 `code` → 返回 `code` + `message`(技术上下文)
 * - 有 `message` → 返回 `message`
 * - 兜底 → "未知错误"
 */
function translateCommandError(error: unknown): string {
  if (error instanceof Error) {
    return error.message || String(error);
  }

  if (error && typeof error === "object") {
    const serialized = error as SerializedAppError,
      message = typeof serialized.message === "string" ? serialized.message : "",
      code = typeof serialized.code === "string" ? serialized.code : "";
    if (code && i18n.global.te(`errors.${code}`)) {
      // t(key) 不带参数时 vue-i18n 会把 {context} 预编译为空串;tm 取原始模板以保留占位符。
      const raw = i18n.global.tm(`errors.${code}`);
      const base = typeof raw === "string" ? raw : i18n.global.t(`errors.${code}`);
      // error.rs 约定 {context}/{path} 占位符由后端 message 自动回填,避免只显示空冒号或 {context} 字面量
      if (/\{(?:context|path)\}/.test(base)) {
        return message
          ? base.replace(/\{(?:context|path)\}/g, message)
          : base.replace(/[:：]\s*\{(?:context|path)\}/g, "");
      }
      // 通用兜底码:i18n 文案过笼统,需把后端携带的原始细节一并展示才有诊断价值
      return GENERIC_DETAIL_CODES.has(code) && message ? `${base}\n${message}` : base;
    }
    // 未命中 i18n:有 message 用 message,否则兜底("code:message" 形式对用户无意义)
    if (message) {
      return message;
    }
    if (code) {
      return code;
    }
  }

  return "未知错误";
}

/** 测试入口,行为与命令错误翻译一致 */
export function translateCommandErrorForTest(error: unknown): string {
  return translateCommandError(error);
}

/** 调用 Rust 命令,参数 key 用 camelCase(Tauri 自动映射 snake_case) */
export async function cmd<T>(name: string, args?: Record<string, unknown>): Promise<T> {
  try {
    if (import.meta.env.MODE === "desktop-bench") {
      return await measure(name, () => invoke<T>(name, args));
    }
    return await invoke<T>(name, args);
  } catch (error) {
    const wrapped = new Error(translateCommandError(error)) as WrappedCommandError;
    wrapped.cause = error;
    if (error && typeof error === "object") {
      const code = (error as SerializedAppError).code;
      if (typeof code === "string" && code) {
        wrapped.code = code;
      }
    }
    throw wrapped;
  }
}

/** 监听后端事件 */
export function onListen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(event, (e) => handler(e.payload));
}
