import { reactive } from "vue";
import type {
  CustomCommand,
  PackageScriptsGroup,
  ProjectHook,
  ProjectHookInput,
  ProjectHookKind,
  ProjectHookRun,
  ProjectHookStage,
} from "@/types";
import { packageScriptCommand } from "./package-manager";

/** 事后旁路阶段(按界面展示顺序) */
export const HOOK_POST_STAGES = [
  "code_update",
  "branch_switch",
  "commit",
  "push",
  "worktree_create",
  "wiki_update",
  "report_after",
] as const satisfies readonly ProjectHookStage[];

/** 前置拦截阶段:命令非零退出会中止对应主流程 */
export const HOOK_PRE_STAGES = [
  "before_pull",
  "before_push",
  "before_report",
] as const satisfies readonly ProjectHookStage[];

/** 支持的 Hook 阶段(顺序即界面展示顺序) */
export const HOOK_STAGES: readonly ProjectHookStage[] = [...HOOK_POST_STAGES, ...HOOK_PRE_STAGES];

export const HOOK_KINDS = [
  "packageScript",
  "customCommand",
  "inlineCommand",
  "dockerCompose",
  "webhook",
  "aiPrompt",
] as const satisfies readonly ProjectHookKind[];

export const HOOK_TEMPLATE_VARIABLES = [
  "PROJECT_PATH",
  "WORK_DIR",
  "BRANCH",
  "OLD_HEAD",
  "NEW_HEAD",
  "CHANGED_FILES",
  "WIKI_UPDATED_PAGES",
  "TRIGGER_SOURCE",
  "STAGE",
] as const;

export function isPreHookStage(stage: ProjectHookStage): boolean {
  return (HOOK_PRE_STAGES as readonly string[]).includes(stage);
}

export function isCommandHookKind(kind: ProjectHookKind): boolean {
  return kind !== "webhook" && kind !== "aiPrompt";
}

/** 一条可被 Hook 选择的项目已有命令 */
export interface HookCommandOption {
  kind: ProjectHookKind;
  /** packageScript = "<dir>\n<name>";customCommand = 命令 id */
  targetKey: string;
  label: string;
  command: string;
  /** package script 所在 package.json 的相对目录(仅 packageScript 有) */
  groupDir?: string;
}

const CHOICE_SEPARATOR = "\n";

/** NativeSelect 的 option value(第一段是 kind,其余为 target_key;target_key 自身可能含换行) */
export function encodeHookChoice(kind: ProjectHookKind, targetKey: string): string {
  return `${kind}${CHOICE_SEPARATOR}${targetKey}`;
}

/** 命令库中的 Hook 候选命令,可附带 Compose 动作或内联命令的工作目录。 */
export interface HookCommandChoice
  extends
    Pick<HookCommandOption, "kind" | "targetKey">,
    Partial<Omit<HookCommandOption, "kind" | "targetKey">> {
  /** Docker Compose 的 action_config JSON(仅 dockerCompose) */
  actionConfig?: string;
  /** 子目录覆盖(相对项目根);内联命令的 cwd 由 rows 的 cwd 提供 */
  workingDir?: string;
}

export function encodeHookCommandChoice(choice: HookCommandChoice): string {
  return JSON.stringify(choice);
}

export function decodeHookChoice(value: string): HookCommandChoice | null {
  if (value.startsWith("{")) {
    try {
      const parsed: unknown = JSON.parse(value);
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        return null;
      }
      const obj = parsed as Record<string, unknown>,
        kind = obj.kind,
        targetKey = obj.targetKey;
      if (
        (kind !== "packageScript" &&
          kind !== "customCommand" &&
          kind !== "inlineCommand" &&
          kind !== "dockerCompose") ||
        typeof targetKey !== "string" ||
        !targetKey
      ) {
        return null;
      }
      const choice: HookCommandChoice = { kind, targetKey };
      for (const key of ["label", "command", "actionConfig", "workingDir"] as const) {
        if (typeof obj[key] === "string") {
          choice[key] = obj[key];
        }
      }
      return choice;
    } catch {
      return null;
    }
  }
  const index = value.indexOf(CHOICE_SEPARATOR);
  if (index <= 0) {
    return null;
  }
  const kind = value.slice(0, index),
    targetKey = value.slice(index + CHOICE_SEPARATOR.length);
  if ((kind !== "packageScript" && kind !== "customCommand") || !targetKey) {
    return null;
  }
  return { kind, targetKey };
}

/** 与既有 pinned_commands / hidden_items 保持一致的 packageScript 标识 */
export function packageScriptTargetKey(dir: string, name: string): string {
  return `${dir}${CHOICE_SEPARATOR}${name}`;
}

export function hookOptionKey(kind: ProjectHookKind, targetKey: string): string {
  return encodeHookChoice(kind, targetKey);
}

/** 从项目已有命令(自定义命令 + package.json scripts)构建 Hook 可选项 */
export function buildHookCommandOptions(
  customCommands: CustomCommand[],
  groups: PackageScriptsGroup[],
): HookCommandOption[] {
  return [
    ...customCommands.map<HookCommandOption>((command) => ({
      kind: "customCommand",
      targetKey: String(command.id),
      label: command.name,
      command: command.command,
    })),
    ...groups.flatMap<HookCommandOption>((group) =>
      group.scripts.map((script) => ({
        kind: "packageScript",
        targetKey: packageScriptTargetKey(group.dir, script.name),
        label: script.name,
        command: packageScriptCommand(group, script),
        groupDir: group.dir,
      })),
    ),
  ];
}

/** Hook 引用的目标命令当前是否仍存在(用于提示已删除的脚本/自定义命令) */
export function isHookTargetAvailable(hook: ProjectHook, options: HookCommandOption[]): boolean {
  if (hook.kind !== "packageScript" && hook.kind !== "customCommand") {
    return true;
  }
  return options.some(
    (option) => option.kind === hook.kind && option.targetKey === hook.target_key,
  );
}

// ── action_config 序列化与容错解析 ──────────────────────────────────────────

export const DOCKER_ACTIONS = ["up", "down", "restart", "build", "pull", "stop"] as const;
export type DockerHookAction = (typeof DOCKER_ACTIONS)[number];

export interface DockerHookActionConfig {
  action: DockerHookAction;
  services: string[];
  build: boolean;
}

export function parseDockerActionConfig(raw?: string | null): DockerHookActionConfig {
  const fallback: DockerHookActionConfig = { action: "up", services: [], build: false };
  try {
    const parsed: unknown = JSON.parse(raw || "{}");
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return fallback;
    }
    const obj = parsed as Record<string, unknown>,
      action = DOCKER_ACTIONS.includes(obj.action as DockerHookAction)
        ? (obj.action as DockerHookAction)
        : "up",
      services = Array.isArray(obj.services)
        ? obj.services
            .filter((item): item is string => typeof item === "string")
            .map((s) => s.trim())
            .filter(Boolean)
        : [],
      build = typeof obj.build === "boolean" ? obj.build : false;
    return { action, services, build };
  } catch {
    return fallback;
  }
}

export function serializeDockerActionConfig(config: DockerHookActionConfig): string {
  return JSON.stringify({
    action: config.action,
    services: config.services.map((item) => item.trim()).filter(Boolean),
    build: Boolean(config.build),
  });
}

export function parseServicesInput(text: string): string[] {
  return [
    ...new Set(
      text
        .split(/[,\n]/)
        .map((item) => item.trim())
        .filter(Boolean),
    ),
  ];
}

export const WEBHOOK_METHODS = ["POST", "GET", "PUT", "PATCH", "DELETE"] as const;
export type WebhookMethod = (typeof WEBHOOK_METHODS)[number];

export interface WebhookActionConfig {
  method: WebhookMethod;
  headers: Record<string, string>;
  body: string;
}

export function parseWebhookHeaders(
  text: string,
): { ok: true; headers: Record<string, string> } | { ok: false; reason: "syntax" | "type" } {
  if (!text.trim()) {
    return { ok: true, headers: {} };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { ok: false, reason: "syntax" };
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return { ok: false, reason: "type" };
  }
  const headers: Record<string, string> = {};
  for (const [key, value] of Object.entries(parsed)) {
    if (typeof value !== "string") {
      return { ok: false, reason: "type" };
    }
    headers[key] = value;
  }
  return { ok: true, headers };
}

export function parseWebhookActionConfig(raw?: string | null): WebhookActionConfig {
  const fallback: WebhookActionConfig = { method: "POST", headers: {}, body: "" };
  try {
    const parsed: unknown = JSON.parse(raw || "{}");
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return fallback;
    }
    const obj = parsed as Record<string, unknown>,
      method = WEBHOOK_METHODS.includes(String(obj.method ?? "").toUpperCase() as WebhookMethod)
        ? (String(obj.method).toUpperCase() as WebhookMethod)
        : "POST";
    const headersResult = parseWebhookHeaders(
      obj.headers && typeof obj.headers === "object" ? JSON.stringify(obj.headers) : "",
    );
    return {
      method,
      headers: headersResult.ok ? headersResult.headers : {},
      body: typeof obj.body === "string" ? obj.body : "",
    };
  } catch {
    return fallback;
  }
}

export function serializeWebhookActionConfig(config: WebhookActionConfig): string {
  return JSON.stringify({ method: config.method, headers: config.headers, body: config.body });
}

export interface AiPromptActionConfig {
  systemPrompt: string;
  maxOutputTokens: number;
}

export function parseAiPromptActionConfig(raw?: string | null): AiPromptActionConfig {
  try {
    const parsed: unknown = JSON.parse(raw || "{}");
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      throw new Error("invalid");
    }
    const obj = parsed as Record<string, unknown>,
      tokens = Number(obj.maxOutputTokens);
    return {
      systemPrompt: typeof obj.systemPrompt === "string" ? obj.systemPrompt : "",
      maxOutputTokens: Number.isFinite(tokens) && tokens > 0 ? Math.floor(tokens) : 2000,
    };
  } catch {
    return { systemPrompt: "", maxOutputTokens: 2000 };
  }
}

export function serializeAiPromptActionConfig(config: AiPromptActionConfig): string {
  return JSON.stringify({
    systemPrompt: config.systemPrompt,
    maxOutputTokens: config.maxOutputTokens,
  });
}

// ── 表单初值、展示摘要与运行记录 ─────────────────────────────────────────────

export interface DefaultHookInputOverrides {
  label?: string;
  targetKey?: string;
  cwdMode?: ProjectHook["cwd_mode"];
}

export function defaultHookInput(
  kind: ProjectHookKind,
  stage: ProjectHookStage,
  overrides: DefaultHookInputOverrides = {},
): ProjectHookInput {
  const isDocker = kind === "dockerCompose",
    defaultTarget = kind === "dockerCompose" ? "docker-compose.yml" : "";
  let actionConfig = "";
  if (isDocker) {
    actionConfig = serializeDockerActionConfig({ action: "up", services: [], build: false });
  } else if (kind === "webhook") {
    actionConfig = serializeWebhookActionConfig({ method: "POST", headers: {}, body: "" });
  } else if (kind === "aiPrompt") {
    actionConfig = serializeAiPromptActionConfig({ systemPrompt: "", maxOutputTokens: 2000 });
  }
  return {
    stage,
    kind,
    targetKey: overrides.targetKey ?? defaultTarget,
    label: overrides.label ?? "",
    args: "",
    actionConfig,
    workingDir: "",
    enabled: true,
    timeoutSecs: 600,
    waitMode: "exit",
    onFailure: "continue",
    branchFilter: "",
    pathFilter: "",
    sourceFilter: "all",
    cwdMode: overrides.cwdMode ?? (stage === "worktree_create" ? "worktree" : "project"),
    notifyOnFailure: false,
  };
}

export function hookToInput(hook: ProjectHook): ProjectHookInput {
  return {
    stage: hook.stage,
    kind: hook.kind,
    targetKey: hook.target_key,
    label: hook.label,
    args: hook.args,
    actionConfig: hook.action_config,
    workingDir: hook.working_dir,
    enabled: hook.enabled,
    timeoutSecs: hook.timeout_secs,
    waitMode: hook.wait_mode,
    onFailure: hook.on_failure,
    branchFilter: hook.branch_filter,
    pathFilter: hook.path_filter,
    sourceFilter: hook.source_filter,
    cwdMode: hook.cwd_mode,
    notifyOnFailure: hook.notify_on_failure,
  };
}

export function hookTargetPreview(hook: ProjectHook): string {
  if (hook.kind === "dockerCompose") {
    const config = parseDockerActionConfig(hook.action_config),
      composeFile = hook.target_key.trim() || "docker-compose.yml",
      buildFlag = config.action === "up" && config.build ? " --build" : "",
      services = config.services.length ? ` ${config.services.join(" ")}` : "";
    return `docker compose -f ${composeFile} ${config.action}${buildFlag}${services}`;
  }
  if (hook.kind === "webhook") {
    return `${parseWebhookActionConfig(hook.action_config).method} ${hook.target_key}`.trim();
  }
  return hook.target_key.replace(/\s+/g, " ").trim();
}

/** 按 hook_id 取最近一次运行(兼容接口乱序;started_at 相同时取 id 较大者) */
export function latestRunsByHook(runs: readonly ProjectHookRun[]): Map<number, ProjectHookRun> {
  const map = new Map<number, ProjectHookRun>();
  for (const run of runs) {
    if (run.hook_id == null) {
      continue;
    }
    const current = map.get(run.hook_id);
    if (
      !current ||
      run.started_at > current.started_at ||
      (run.started_at === current.started_at && run.id > current.id)
    ) {
      map.set(run.hook_id, run);
    }
  }
  return map;
}

/** 阶段最近一次运行记录(用于阶段选择列表状态点) */
export function latestRunForStage(
  runs: readonly ProjectHookRun[],
  stage: ProjectHookStage,
): ProjectHookRun | undefined {
  return runs
    .filter((run) => run.stage === stage)
    .sort((a, b) => b.started_at - a.started_at || b.id - a.id)[0];
}

export function formatHookDuration(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms) || ms < 0) {
    return "—";
  }
  if (ms < 1000) {
    return `${Math.round(ms)}ms`;
  }
  if (ms < 60_000) {
    return `${(ms / 1000).toFixed(1)}s`;
  }
  const seconds = Math.floor(ms / 1000);
  return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

/** 校验可选 workingDir:允许空或 "."，不允许绝对路径与越界 .. */
export function isSafeHookWorkingDir(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed || trimmed === ".") {
    return true;
  }
  if (/^(?:[A-Za-z]:|[\\/])/.test(trimmed)) {
    return false;
  }
  const segments = trimmed.split(/[\\/]+/).filter(Boolean);
  let depth = 0;
  for (const segment of segments) {
    if (segment === ".") {
      continue;
    }
    if (segment === "..") {
      depth -= 1;
      if (depth < 0) {
        return false;
      }
    } else {
      depth += 1;
    }
  }
  return true;
}

// ── 跨组件 Hook 聚焦请求(任务中心 → 项目详情 → Hook 页/终端) ──────────────────

export interface HookFocusRequest {
  projectId: number;
  openHistory?: boolean;
  sessionId?: number;
}

export const hookNavigation = reactive({
  projectId: null as number | null,
  openHistory: false,
  sessionId: null as number | null,
  nonce: 0,
  requestedAt: 0,
  viewConsumed: true,
  hooksConsumed: true,
});

/** 发起一次性导航请求;各消费者按 nonce 去重,不清理字段以便后挂载组件读取 */
export function requestHookFocus(request: HookFocusRequest): void {
  hookNavigation.projectId = request.projectId;
  hookNavigation.openHistory = Boolean(request.openHistory) && request.sessionId == null;
  hookNavigation.sessionId = request.sessionId ?? null;
  hookNavigation.nonce += 1;
  hookNavigation.requestedAt = Date.now();
  hookNavigation.viewConsumed = false;
  hookNavigation.hooksConsumed = false;
}
