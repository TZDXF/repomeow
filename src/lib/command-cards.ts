import { cleanPath, joinPath, toForwardSlash } from "@/lib/path";
import type { PinnedCommand, TerminalSessionInfo, Project } from "@/types";

/** 新标记排在已有卡片之后，保留标记顺序，不改变托盘的顺序。 */
export function orderCards<T extends { id: number }>(items: T[], order: number[]): T[] {
  const rank = new Map(order.map((id, i) => [id, i]));
  return items
    .slice()
    .sort((a, b) => (rank.get(a.id) ?? order.length) - (rank.get(b.id) ?? order.length));
}

export function cardIcon(p: Pick<PinnedCommand, "kind" | "label" | "icon">) {
  if (p.icon) {
    return p.icon;
  }
  switch (p.kind) {
    case "composeFile":
    case "composeService":
    case "composeAction":
      return "container";
    case "javaBuild":
      return "server";
    case "packageScript":
      if (p.label === "build") {
        return "package";
      }
      if (p.label === "start" || p.label === "dev") {
        return "rocket";
      }
  }
  return "terminal";
}

export type ComposeAction =
  | "up -d"
  | "up -d --build"
  | "build"
  | "restart"
  | "down"
  | "stop";

/** pin 类型 -> 内嵌终端会话分类(与详情页各卡片一致,仅用于面板分组展示) */
export const PIN_SESSION_KIND: Record<PinnedCommand["kind"], string> = {
  packageScript: "npm",
  composeFile: "docker",
  composeService: "docker",
  composeAction: "docker",
  customCommand: "custom",
  javaBuild: "java",
};

export function composeCommand(
  p: Pick<PinnedCommand, "kind" | "target_key" | "command">,
  action: ComposeAction,
) {
  // composeAction 已是完整命令快照(命令库里的单条动作),无需再拼动作/服务名。
  if (p.kind === "composeAction") {
    return p.command;
  }
  const service = p.kind === "composeService" ? p.target_key.split("\n")[1] : undefined;
  return `${p.command} ${action}${service ? ` ${service}` : ""}`;
}
function workDir(path: string) {
  const normalized = toForwardSlash(cleanPath(path));
  return /^(?:[a-z]:|\/\/)/i.test(normalized) ? normalized.toLowerCase() : normalized;
}
// 与后端重复执行的匹配规则一致；标签可编辑，不能用显示名定位会话。
export function cardSessionId(
  project: Pick<Project, "id" | "path">,
  pin: Pick<PinnedCommand, "kind" | "command" | "target_key" | "cwd">,
  sessions: TerminalSessionInfo[],
) {
  const cwd = workDir(pin.cwd ? joinPath(project.path, pin.cwd) : project.path),
    actions: ComposeAction[] = [
      "up -d",
      "up -d --build",
      "build",
      "restart",
      pin.kind === "composeFile" ? "down" : "stop",
    ],
    commands =
      pin.kind === "composeFile" || pin.kind === "composeService"
        ? actions.map((action) => composeCommand(pin, action))
        : [pin.command];
  return sessions
    .filter(
      (s) =>
        !s.interactive &&
        s.project_id === project.id &&
        s.kind === PIN_SESSION_KIND[pin.kind] &&
        commands.includes(s.command) &&
        workDir(s.cwd) === cwd,
    )
    .sort(
      (a, b) =>
        Number(b.status === "running") - Number(a.status === "running") ||
        b.started_at - a.started_at ||
        b.id - a.id,
    )[0]?.id;
}
