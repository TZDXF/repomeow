import { beforeEach, describe, expect, it, vi } from "vitest";
import { useGlobalResources } from "./use-global-resources";
import type { GlobalResourceSnapshot, GlobalResourceTarget } from "@/lib/global-ai-resources";

const mocks = vi.hoisted(() => ({
  assign: vi.fn(),
  importResource: vi.fn(),
  list: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
  cliDomains: undefined as string[] | undefined,
  cliRefresh: undefined as (() => unknown) | undefined,
}));

vi.mock("@/lib/global-ai-resources", () => ({
  assignGlobalResource: mocks.assign,
  importGlobalResource: mocks.importResource,
  listGlobalResources: mocks.list,
}));
vi.mock("vue-sonner", () => ({
  toast: { error: mocks.toastError, success: mocks.toastSuccess },
}));
vi.mock("vue-i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));
vi.mock("@/lib/cli-sync", () => ({
  onCliDataChanged: (domains: string[], refresh: () => unknown) => {
    mocks.cliDomains = domains;
    mocks.cliRefresh = refresh;
  },
}));
vi.mock("vue", async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  onBeforeUnmount: vi.fn(),
}));

const claude: GlobalResourceTarget = {
  id: "claude",
  name: "Claude Code",
  skillPath: "~/.claude/skills",
  mcpPath: "~/.claude.json",
};
const codex: GlobalResourceTarget = {
  id: "codex",
  name: "Codex",
  skillPath: "~/.codex/skills",
  mcpPath: "~/.codex/config.toml",
};

function deployment(resourceId: string, agentId: string) {
  return {
    kind: "mcp" as const,
    agentId,
    resourceId,
    name: resourceId,
    path: ".claude.json",
    fingerprint: `fp-${resourceId}-${agentId}`,
    status: "configured" as const,
    local: false,
    linked: false,
  };
}

function snapshot(
  deployments: GlobalResourceSnapshot["deployments"],
  revision = "rev-1",
): GlobalResourceSnapshot {
  return { revision, targets: [claude, codex], deployments };
}

describe("useGlobalResources batch add", () => {
  beforeEach(() => {
    mocks.assign.mockReset();
    mocks.importResource.mockReset();
    mocks.list.mockReset();
    mocks.toastError.mockReset();
    mocks.toastSuccess.mockReset();
    mocks.assign.mockResolvedValue({ applied: 1, failures: [] });
    mocks.importResource.mockResolvedValue({ resourceId: "lib-1", existed: false });
  });

  it("add 只传未部署的 Agent 并开启保留语义", async () => {
    mocks.list.mockResolvedValue(snapshot([deployment("r1", "claude")]));
    const global = useGlobalResources("mcp");
    await global.load();

    const result = await global.add("r1", "r1", [claude, codex]);

    expect(result).toBe(true);
    expect(mocks.assign).toHaveBeenCalledOnce();
    expect(mocks.assign).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: "r1",
      agentIds: ["codex"],
      expectedRevision: "rev-1",
      preserveExisting: true,
    });
  });

  it("addToAgent 跳过当前 Agent 已部署项且不触碰其他 Agent 的既有部署", async () => {
    mocks.list.mockResolvedValue(snapshot([deployment("r1", "claude"), deployment("r2", "codex")]));
    const global = useGlobalResources("mcp");
    await global.load();

    const applied = await global.addToAgent(codex, [
      { id: "r1", name: "r1" },
      { id: "r2", name: "r2" },
    ]);

    expect(applied).toBe(1);
    expect(mocks.assign).toHaveBeenCalledOnce();
    expect(mocks.assign).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: "r1",
      agentIds: ["codex"],
      expectedRevision: "rev-1",
      preserveExisting: true,
    });
  });

  it("确认移除已修改的本机资源时不请求从库重新部署", async () => {
    const local = {
      ...deployment("local:demo", "claude"),
      local: true,
      status: "modified" as const,
    };
    mocks.list.mockResolvedValue(snapshot([local]));
    const global = useGlobalResources("mcp");
    await global.load();

    await global.toggle(local.resourceId, local.name, claude, true);

    expect(mocks.assign).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: local.resourceId,
      agentIds: [],
      targetAgentId: "claude",
      expectedRevision: "rev-1",
      forceAgentId: "claude",
    });
    expect(mocks.toastSuccess).toHaveBeenCalledWith("settings.resources.global.disabled");
  });

  it("普通 toggle 只传操作目标，不把其他 Agent 混入写入列表", async () => {
    mocks.list.mockResolvedValue(snapshot([deployment("r1", "claude")]));
    const global = useGlobalResources("mcp");
    await global.load();

    await global.toggle("r1", "r1", codex);

    expect(mocks.assign).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: "r1",
      agentIds: ["codex"],
      targetAgentId: "codex",
      expectedRevision: "rev-1",
    });
  });

  it.each([false, true, null])("覆盖提示只授权列出的 Agent，关闭时取消操作 %s", async (choice) => {
    const peer = { ...deployment("r1", "codex"), status: "update" as const };
    mocks.list.mockResolvedValue(snapshot([deployment("r1", "claude"), peer]));
    mocks.assign.mockResolvedValueOnce({
      applied: 0,
      failures: [
        { ...peer, code: "resource_library_global_overwrite_required", message: "opaque" },
      ],
    });
    const global = useGlobalResources("mcp");
    await global.load();
    const action = global.toggle("r1", "Docs", claude);
    await Promise.resolve();
    expect(mocks.assign).toHaveBeenCalledOnce();
    const request = {
      kind: "mcp",
      resourceId: "r1",
      agentIds: [],
      targetAgentId: "claude",
      expectedRevision: "rev-1",
    };
    expect(mocks.assign).toHaveBeenCalledWith(request);
    expect(global.pendingOverwrite.value?.peers).toEqual([
      { id: "codex", name: "Codex", path: peer.path },
    ]);
    global.pendingOverwrite.value!.decide(choice);
    await action;
    if (choice === null) {
      expect(mocks.assign).toHaveBeenCalledOnce();
      expect(mocks.toastSuccess).not.toHaveBeenCalled();
    } else {
      expect(mocks.assign).toHaveBeenNthCalledWith(2, {
        ...request,
        overwriteAgentIds: choice ? ["codex"] : [],
      });
    }
    expect(global.pendingOverwrite.value).toBeNull();
    expect(global.busy.value).toBeNull();
  });

  it("只读认领仅解除管理，即使传入修复意图也不请求覆盖", async () => {
    const linked = { ...deployment("r1", "claude"), linked: true, status: "update" as const };
    mocks.list.mockResolvedValue(snapshot([linked]));
    const global = useGlobalResources("mcp");
    await global.load();
    await global.toggle("r1", "Docs", claude, true);
    expect(mocks.assign).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: "r1",
      targetAgentId: "claude",
      agentIds: [],
      expectedRevision: "rev-1",
    });
    expect(mocks.toastSuccess).toHaveBeenCalledWith("settings.resources.agents.detached");
  });

  it("修复只强制写当前 Agent，确认期间保留原 revision", async () => {
    const peer = { ...deployment("r1", "codex"), status: "update" as const };
    mocks.list.mockResolvedValue(snapshot([deployment("r1", "claude"), peer]));
    mocks.assign.mockResolvedValueOnce({
      applied: 0,
      failures: [{ ...peer, code: "resource_library_global_overwrite_required", message: "" }],
    });
    const global = useGlobalResources("mcp");
    await global.load();
    const action = global.toggle("r1", "Docs", claude, true);
    await Promise.resolve();
    mocks.list.mockResolvedValue(snapshot([], "rev-2"));
    await global.load();
    global.pendingOverwrite.value!.decide(false);
    await action;
    expect(mocks.assign).toHaveBeenNthCalledWith(2, {
      kind: "mcp",
      resourceId: "r1",
      targetAgentId: "claude",
      forceAgentId: "claude",
      agentIds: ["claude"],
      overwriteAgentIds: [],
      expectedRevision: "rev-1",
    });
  });

  it("全局删除显式列出移除范围，不同步任何 Agent", async () => {
    mocks.list.mockResolvedValue(snapshot([deployment("r1", "claude"), deployment("r2", "codex")]));
    const global = useGlobalResources("mcp");
    await global.load();
    await global.remove("r1", "Docs");
    expect(mocks.assign).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: "r1",
      agentIds: [],
      removeAgentIds: ["claude"],
      expectedRevision: "rev-1",
    });
  });

  it("importLocal 将本地资源导入资源库后刷新快照并提示成功", async () => {
    const local = { ...deployment("local:abc", "claude"), local: true, name: "context" };
    const managed = { ...local, resourceId: "lib-1", local: false };
    mocks.list
      .mockResolvedValueOnce(snapshot([local], "rev-1"))
      .mockResolvedValueOnce(snapshot([managed], "rev-2"));
    const global = useGlobalResources("mcp");
    await global.load();

    const result = await global.importLocal(local);

    expect(result).toBe(true);
    expect(mocks.importResource).toHaveBeenCalledOnce();
    expect(mocks.importResource).toHaveBeenCalledWith({
      kind: "mcp",
      resourceId: "local:abc",
      agentId: "claude",
      expectedRevision: "rev-1",
    });
    expect(mocks.toastSuccess).toHaveBeenCalledWith("settings.resources.agents.addedToManagement");
    expect(mocks.toastError).not.toHaveBeenCalled();
    expect(global.snapshot.value?.deployments[0]?.local).toBe(false);
    expect(global.busy.value).toBeNull();
  });

  it("importLocal 进行中或非本地记录不会重复调用后端", async () => {
    const local = { ...deployment("local:abc", "claude"), local: true };
    mocks.list.mockResolvedValue(snapshot([local]));
    let finish!: (value: { resourceId: string; existed: boolean }) => void;
    mocks.importResource.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    const global = useGlobalResources("mcp");
    await global.load();

    const first = global.importLocal(local);
    expect(global.busy.value).toBe("local:abc:claude");
    expect(await global.importLocal(local)).toBe(false);
    expect(await global.importLocal(deployment("managed-id", "claude"))).toBe(false);
    expect(mocks.importResource).toHaveBeenCalledOnce();

    finish({ resourceId: "lib-1", existed: false });
    expect(await first).toBe(true);
    expect(mocks.importResource).toHaveBeenCalledOnce();
    expect(global.busy.value).toBeNull();
  });

  it("importLocal 失败时提示错误、保留原状态并刷新列表", async () => {
    const local = { ...deployment("local:abc", "claude"), local: true };
    mocks.list.mockResolvedValue(snapshot([local]));
    mocks.importResource.mockRejectedValueOnce(new Error("import failed"));
    const global = useGlobalResources("mcp");
    await global.load();

    const result = await global.importLocal(local);

    expect(result).toBe(false);
    expect(mocks.toastError).toHaveBeenCalledWith("import failed");
    expect(mocks.toastSuccess).not.toHaveBeenCalled();
    expect(global.snapshot.value?.deployments[0]?.local).toBe(true);
    expect(global.busy.value).toBeNull();
    expect(mocks.list).toHaveBeenCalledTimes(2);
  });

  it("订阅 CLI resource/project-ai 写域并在空闲时重读快照", async () => {
    mocks.list.mockResolvedValue(snapshot([]));
    const global = useGlobalResources("skills");
    await global.load();
    expect(mocks.cliDomains).toEqual(["resource", "project-ai"]);
    await mocks.cliRefresh?.();
    expect(mocks.list).toHaveBeenCalledTimes(2);
    expect(global.loading.value).toBe(false);
  });
});
