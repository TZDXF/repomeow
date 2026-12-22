import { describe, expect, it } from "vitest";
import type { ProjectHook, ProjectHookRun } from "@/types";
import {
  HOOK_POST_STAGES,
  HOOK_PRE_STAGES,
  HOOK_STAGES,
  buildHookCommandOptions,
  decodeHookChoice,
  packageScriptTargetKey,
  hookOptionKey,
  encodeHookChoice,
  defaultHookInput,
  formatHookDuration,
  hookNavigation,
  hookTargetPreview,
  hookToInput,
  isCommandHookKind,
  isHookTargetAvailable,
  isPreHookStage,
  isSafeHookWorkingDir,
  latestRunForStage,
  latestRunsByHook,
  parseAiPromptActionConfig,
  parseDockerActionConfig,
  parseServicesInput,
  parseWebhookActionConfig,
  parseWebhookHeaders,
  requestHookFocus,
  serializeAiPromptActionConfig,
  serializeDockerActionConfig,
  serializeWebhookActionConfig,
} from "./project-hooks";

function makeHook(overrides: Partial<ProjectHook> = {}): ProjectHook {
  const base = defaultHookInput("inlineCommand", "commit");
  return {
    id: 1,
    project_id: 7,
    stage: base.stage,
    kind: base.kind,
    target_key: base.targetKey,
    label: "lint",
    args: base.args,
    action_config: base.actionConfig,
    working_dir: base.workingDir,
    enabled: true,
    timeout_secs: base.timeoutSecs,
    wait_mode: base.waitMode,
    on_failure: base.onFailure,
    branch_filter: base.branchFilter,
    path_filter: base.pathFilter,
    source_filter: base.sourceFilter,
    cwd_mode: base.cwdMode,
    notify_on_failure: false,
    sort_order: 0,
    created_at: 1,
    updated_at: 1,
    ...overrides,
  };
}

function makeRun(overrides: Partial<ProjectHookRun> = {}): ProjectHookRun {
  return {
    id: 1,
    batch_id: "b1",
    hook_id: 1,
    project_id: 7,
    stage: "commit",
    label: "lint",
    kind: "inlineCommand",
    status: "succeeded",
    trigger_source: "manual",
    exit_code: 0,
    session_id: null,
    error_message: "",
    output_summary: "ok",
    started_at: 100,
    finished_at: 101,
    duration_ms: 1000,
    ...overrides,
  };
}

describe("project-hooks 阶段与命令选项", () => {
  it("包含 7 个旁路阶段和 3 个前置拦截阶段", () => {
    expect(HOOK_POST_STAGES).toHaveLength(7);
    expect(HOOK_PRE_STAGES).toHaveLength(3);
    expect(HOOK_STAGES).toEqual([...HOOK_POST_STAGES, ...HOOK_PRE_STAGES]);
    expect(isPreHookStage("before_push")).toBe(true);
    expect(isPreHookStage("push")).toBe(false);
    expect(isCommandHookKind("dockerCompose")).toBe(true);
    expect(isCommandHookKind("webhook")).toBe(false);
  });

  it("编码/解码库命令选择并检测失效引用", () => {
    const options = buildHookCommandOptions(
      [
        {
          id: 9,
          project_id: 7,
          name: "fmt",
          command: "biome check --write .",
          description: "",
          icon: "",
          sort_order: 0,
        },
      ],
      [
        {
          dir: "apps/web",
          package_name: "web",
          scripts: [{ name: "build", command: "vite build" }],
        },
      ],
    );
    const script = options.find((item) => item.kind === "packageScript");
    expect(script?.command).toContain("build");
    expect(decodeHookChoice(`${script?.kind}\n${script?.targetKey}`)).toEqual({
      kind: script?.kind,
      targetKey: script?.targetKey,
    });
    expect(decodeHookChoice("webhook\nhttps://example.com")).toBeNull();
    expect(
      isHookTargetAvailable(makeHook({ kind: "packageScript", target_key: "x" }), options),
    ).toBe(false);
    expect(isHookTargetAvailable(makeHook({ kind: "webhook" }), options)).toBe(true);
  });
});

describe("action_config 容错解析与序列化", () => {
  it("dockerCompose 配置 round-trip 且过滤空白服务", () => {
    const serialized = serializeDockerActionConfig({
      action: "up",
      services: [" web ", "api"],
      build: true,
    });
    expect(parseDockerActionConfig(serialized)).toEqual({
      action: "up",
      services: ["web", "api"],
      build: true,
    });
    expect(parseServicesInput("web, api\nweb,, worker")).toEqual(["web", "api", "worker"]);
    expect(parseDockerActionConfig("{bad json")).toEqual({
      action: "up",
      services: [],
      build: false,
    });
    expect(parseDockerActionConfig('{"action":"bogus","services":[1,"ok"]}').action).toBe("up");
    expect(
      hookTargetPreview(
        makeHook({
          kind: "dockerCompose",
          target_key: "deploy/compose.yml",
          action_config: serialized,
        }),
      ),
    ).toBe("docker compose -f deploy/compose.yml up --build web api");
  });

  it("webhook headers 必须是字符串值 JSON 对象", () => {
    expect(parseWebhookHeaders("")).toEqual({ ok: true, headers: {} });
    expect(parseWebhookHeaders('{"Authorization":"Bearer x"}')).toEqual({
      ok: true,
      headers: { Authorization: "Bearer x" },
    });
    expect(parseWebhookHeaders("[")).toEqual({ ok: false, reason: "syntax" });
    expect(parseWebhookHeaders("[]")).toEqual({ ok: false, reason: "type" });
    expect(parseWebhookHeaders('{"X":1}')).toEqual({ ok: false, reason: "type" });
    const serialized = serializeWebhookActionConfig({
      method: "PUT",
      headers: { "X-Env": "dev" },
      body: '{"branch":"{{BRANCH}}"}',
    });
    expect(parseWebhookActionConfig(serialized)).toEqual({
      method: "PUT",
      headers: { "X-Env": "dev" },
      body: '{"branch":"{{BRANCH}}"}',
    });
    expect(parseWebhookActionConfig("null").method).toBe("POST");
  });

  it("aiPrompt 配置非法 token 回退 2000", () => {
    const config = { systemPrompt: "你是审查员", maxOutputTokens: 1200 };
    expect(parseAiPromptActionConfig(serializeAiPromptActionConfig(config))).toEqual(config);
    expect(parseAiPromptActionConfig('{"maxOutputTokens":-4}').maxOutputTokens).toBe(2000);
    expect(parseAiPromptActionConfig("broken").maxOutputTokens).toBe(2000);
  });
});

describe("Hook 默认值、预览与运行记录", () => {
  it("worktree_create 默认跟随 worktree，hookToInput 保留配置", () => {
    expect(defaultHookInput("dockerCompose", "worktree_create").cwdMode).toBe("worktree");
    expect(defaultHookInput("inlineCommand", "commit").cwdMode).toBe("project");
    const hook = makeHook({ cwd_mode: "worktree", timeout_secs: 0, branch_filter: "main" });
    expect(hookToInput(hook)).toMatchObject({
      cwdMode: "worktree",
      timeoutSecs: 0,
      branchFilter: "main",
    });
  });

  it("workingDir 仅允许安全相对路径", () => {
    expect(isSafeHookWorkingDir("")).toBe(true);
    expect(isSafeHookWorkingDir("./packages/web")).toBe(true);
    expect(isSafeHookWorkingDir("a/../b")).toBe(true);
    expect(isSafeHookWorkingDir("../other")).toBe(false);
    expect(isSafeHookWorkingDir("/abs")).toBe(false);
    expect(isSafeHookWorkingDir("C:\\work")).toBe(false);
  });

  it("格式化耗时、选取每个 Hook 与阶段的最新运行", () => {
    expect(formatHookDuration(850)).toBe("850ms");
    expect(formatHookDuration(1234)).toBe("1.2s");
    expect(formatHookDuration(65_000)).toBe("1m 5s");
    expect(formatHookDuration(null)).toBe("—");
    const runs = [
      makeRun({ id: 1, hook_id: 1, started_at: 100, status: "failed" }),
      makeRun({ id: 2, hook_id: 1, started_at: 120, status: "succeeded" }),
      makeRun({ id: 3, hook_id: 2, started_at: 110, status: "timeout" }),
      makeRun({ id: 4, hook_id: null, started_at: 130, stage: "push" }),
    ];
    const map = latestRunsByHook(runs);
    expect(map.size).toBe(2);
    expect(map.get(1)?.id).toBe(2);
    expect(latestRunForStage(runs, "push")?.id).toBe(4);
    expect(latestRunForStage(runs, "commit")?.id).toBe(2);
  });

  it("保留原有命令选项构建、换行 targetKey 编解码与自定义缺失判断", () => {
    const custom = [
      {
        id: 7,
        project_id: 7,
        name: "格式化",
        command: "pnpm format",
        description: "",
        icon: "",
        sort_order: 0,
      },
    ];
    const groups = [
      {
        dir: ".",
        package_name: "demo",
        package_manager: "pnpm",
        scripts: [{ name: "build", command: "vite build" }],
      },
      {
        dir: "packages/api",
        package_name: "api",
        scripts: [{ name: "start", command: "node index.js" }],
      },
    ];
    const options = buildHookCommandOptions(custom, groups);
    expect(options).toHaveLength(3);
    expect(options[1]).toMatchObject({
      kind: "packageScript",
      targetKey: ".\nbuild",
      command: "pnpm run build",
    });
    expect(options[2]).toMatchObject({
      targetKey: "packages/api\nstart",
      command: "npm run start",
    });
    const key = packageScriptTargetKey("packages/api", "start");
    expect(decodeHookChoice(encodeHookChoice("packageScript", key))).toEqual({
      kind: "packageScript",
      targetKey: key,
    });
    expect(decodeHookChoice(encodeHookChoice("customCommand", "7"))).toEqual({
      kind: "customCommand",
      targetKey: "7",
    });
    expect(decodeHookChoice("")).toBeNull();
    expect(decodeHookChoice("unknown\n7")).toBeNull();
    expect(hookOptionKey("customCommand", "7")).toBe("customCommand\n7");
    expect(
      isHookTargetAvailable(makeHook({ kind: "customCommand", target_key: "7" }), options),
    ).toBe(true);
    expect(
      isHookTargetAvailable(makeHook({ kind: "customCommand", target_key: "99" }), options),
    ).toBe(false);
  });
});

describe("hookNavigation 一次性请求状态", () => {
  it("requestHookFocus 递增 nonce 并重置消费者标记", () => {
    hookNavigation.hooksConsumed = true;
    hookNavigation.viewConsumed = true;
    requestHookFocus({ projectId: 42, openHistory: true });
    expect(hookNavigation).toMatchObject({
      projectId: 42,
      openHistory: true,
      sessionId: null,
      hooksConsumed: false,
      viewConsumed: false,
    });
    const nonce = hookNavigation.nonce;
    requestHookFocus({ projectId: 42, sessionId: 99 });
    expect(hookNavigation.nonce).toBe(nonce + 1);
    expect(hookNavigation.sessionId).toBe(99);
    expect(hookNavigation.openHistory).toBe(false);
  });
});
