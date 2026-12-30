import { beforeEach, describe, expect, it, vi } from "vitest";
import { ref } from "vue";
import type {
  ProjectAiTarget,
  ProjectResourceSnapshot,
  ResourceChoice,
  ResourceDeployment,
  UnmanagedItem,
} from "@/lib/project-ai-resources";
import { mergeResourceRows } from "@/lib/project-ai-rows";
import { useResourceActions } from "./use-resource-actions";

const mocks = vi.hoisted(() => ({
  assign: vi.fn(),
  assignLocal: vi.fn(),
  remove: vi.fn(),
  deleteUnmanaged: vi.fn(),
  importResource: vi.fn(),
  load: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
}));

vi.mock("@/lib/project-ai-resources", () => ({
  assignProjectResource: mocks.assign,
  assignLocalProjectResource: mocks.assignLocal,
  removeProjectResource: mocks.remove,
  deleteUnmanagedProjectResource: mocks.deleteUnmanaged,
  importProjectResource: mocks.importResource,
  loadProjectResources: mocks.load,
}));
vi.mock("vue-sonner", () => ({
  toast: { error: mocks.toastError, success: mocks.toastSuccess },
}));
vi.mock("vue-i18n", () => ({
  useI18n: () => ({
    t: (key: string, params?: Record<string, unknown>) =>
      params ? `${key}:${JSON.stringify(params)}` : key,
  }),
}));

const targets: ProjectAiTarget[] = [
  { id: "claude", name: "Claude Code", skillPath: ".claude/skills", mcpPath: ".mcp.json" },
  { id: "codex", name: "Codex", skillPath: ".agents/skills", mcpPath: ".codex/config.toml" },
  { id: "zcode", name: "ZCode", skillPath: ".zcode/skills", mcpPath: ".zcode/config.json" },
];

function lib(id: string, name: string): ResourceChoice {
  return { id, name, description: "", groupIds: [], supportedAgents: ["claude", "codex", "zcode"] };
}

function localRes(source: string, name: string, kind: "skills" | "mcp" = "skills"): ResourceChoice {
  return {
    id: kind === "skills" ? `local:skills:${source}` : `local:mcp:${source}#${name}`,
    name,
    description: "",
    groupIds: [],
    supportedAgents: ["claude", "codex", "zcode"],
    localSource: {
      sourcePath: source,
      sourceDirs: [source],
      originAgent: "zcode",
      name,
    },
  };
}

function rec(
  resourceId: string,
  agentId: string,
  kind: "skills" | "mcp" = "skills",
): ResourceDeployment {
  return {
    kind,
    agentId,
    resourceId,
    name: resourceId,
    path: kind === "skills" ? `.claude/skills/${agentId}` : ".mcp.json",
    fingerprint: "fp",
    status: "configured",
  };
}

function setup(
  kind: "skills" | "mcp" = "skills",
  resources: ResourceChoice[] = [],
  deployments: ResourceDeployment[] = [],
  unmanaged: UnmanagedItem[] = [],
) {
  const data = ref<ProjectResourceSnapshot | null>({
    revision: "rev-1",
    groups: [],
    resources,
    deployments,
    shortlist: resources.filter((r) => !r.localSource).map((r) => r.id),
    sourceError: null,
  });
  let rev = 1;
  // 每次写模拟后端 revision 递增,验证多步写之间重取新 revision
  const bump = () => {
    rev++;
    if (data.value) {
      data.value = { ...data.value, revision: `rev-${rev}` };
    }
  };
  mocks.load.mockImplementation(async () => {
    if (data.value) {
      data.value = { ...data.value, revision: `rev-${rev}` };
    }
    return data.value;
  });
  mocks.assign.mockImplementation(
    async ({ resourceId, agentIds }: { resourceId: string; agentIds: string[] }) => {
      if (data.value) {
        data.value = {
          ...data.value,
          deployments: [
            ...data.value.deployments.filter((d) => d.resourceId !== resourceId),
            ...agentIds.map((agentId) => rec(resourceId, agentId, kind)),
          ],
        };
      }
      bump();
      return { applied: 1, failures: [] };
    },
  );
  mocks.assignLocal.mockImplementation(
    async ({ source, agentIds }: { source: string; agentIds: string[] }) => {
      const local = data.value?.resources.find((r) => r.localSource?.sourcePath === source);
      const resourceId = local?.id ?? `local:skills:${source}`;
      if (data.value) {
        data.value = {
          ...data.value,
          deployments: [
            ...data.value.deployments.filter((d) => d.resourceId !== resourceId),
            ...agentIds.map((agentId) => rec(resourceId, agentId, kind)),
          ],
        };
      }
      bump();
      return { applied: 1, failures: [] };
    },
  );
  mocks.remove.mockImplementation(async ({ resourceId }) => {
    if (data.value) {
      data.value = {
        ...data.value,
        shortlist: data.value.shortlist.filter((id) => id !== resourceId),
        deployments: data.value.deployments.filter((d) => d.resourceId !== resourceId),
      };
    }
    bump();
    return { applied: 1, failures: [] };
  });
  mocks.deleteUnmanaged.mockImplementation(async () => {
    bump();
  });
  const changed = vi.fn();
  const actions = useResourceActions({
    projectPath: () => "/tmp/project",
    kind: () => kind,
    targets: () => targets,
    data,
    records: (id) => (data.value?.deployments ?? []).filter((d) => d.resourceId === id),
    changed,
  });
  const row = mergeResourceRows(kind, resources, unmanaged, deployments)[0];
  return { data, changed, actions, row };
}

describe("useResourceActions 统一行 Agent 切换路由", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("同名合并行:claude 走库、codex 走本地来源都点亮;点击未部署 zcode 优先走库接口并触发刷新", async () => {
    const L = lib("L", "demo"),
      S = localRes(".zcode/skills/demo", "demo");
    const { actions, row, changed } = setup(
      "skills",
      [L, S],
      [rec(L.id, "claude"), rec(S.id, "codex")],
    );
    await actions.toggleAgent(row, targets[2]); // zcode 未部署 → 优先库资源
    expect(mocks.assign).toHaveBeenCalledTimes(1);
    expect(mocks.assign).toHaveBeenCalledWith({
      path: "/tmp/project",
      kind: "skills",
      resourceId: "L",
      agentIds: ["claude", "zcode"],
      expectedRevision: expect.stringMatching(/^rev-/),
    });
    expect(mocks.assignLocal).not.toHaveBeenCalled();
    expect(mocks.importResource).not.toHaveBeenCalled();
    expect(changed).toHaveBeenCalledTimes(1);
    expect(actions.toggling.value).toBe("");
    expect(mocks.toastSuccess).toHaveBeenCalled();
  });

  it("点击已部署 Agent(仅库来源)→ 走库接口解除该 Agent,其他 Agent 与本地来源不动", async () => {
    const L = lib("L", "demo"),
      S = localRes(".zcode/skills/demo", "demo");
    const { actions, row } = setup(
      "skills",
      [L, S],
      [rec(L.id, "claude"), rec(L.id, "codex"), rec(S.id, "zcode")],
    );
    await actions.toggleAgent(row, targets[0]); // claude
    expect(mocks.assign).toHaveBeenCalledWith(
      expect.objectContaining({ resourceId: "L", agentIds: ["codex"] }),
    );
    expect(mocks.assignLocal).not.toHaveBeenCalled();
  });

  it("点击已部署 Agent(仅本地来源)→ 走本地来源部署接口,不走库接口", async () => {
    const S = localRes(".zcode/skills/demo", "demo"),
      { actions, row } = setup("skills", [S], [rec(S.id, "zcode"), rec(S.id, "codex")]);
    await actions.toggleAgent(row, targets[1]); // codex
    expect(mocks.assignLocal).toHaveBeenCalledWith(
      expect.objectContaining({
        source: ".zcode/skills/demo",
        agentIds: ["zcode"],
        expectedRevision: expect.stringMatching(/^rev-/),
      }),
    );
    expect(mocks.assign).not.toHaveBeenCalled();
  });

  it("同一 Agent 下同时存在库与本地来源部署 → 点击一次按序清理两者且步间重取最新 revision", async () => {
    const L = lib("L", "demo"),
      S = localRes(".zcode/skills/demo", "demo");
    const { actions, row, changed, data } = setup(
      "skills",
      [L, S],
      [rec(L.id, "claude"), rec(S.id, "claude"), rec(S.id, "zcode")],
    );
    await actions.toggleAgent(row, targets[0]); // claude
    expect(mocks.assign).toHaveBeenCalledTimes(1);
    expect(mocks.assign).toHaveBeenCalledWith(
      expect.objectContaining({ resourceId: "L", agentIds: [] }),
    );
    expect(mocks.assignLocal).toHaveBeenCalledTimes(1);
    expect(mocks.assignLocal).toHaveBeenCalledWith(
      expect.objectContaining({ source: ".zcode/skills/demo", agentIds: ["zcode"] }),
    );
    // 第一步写后 revision 递增,第二步必须使用新 revision(非初始 rev-1)
    const localRevision = mocks.assignLocal.mock.calls[0][0].expectedRevision;
    expect(localRevision).not.toBe("rev-1");
    // 写完后 claude 被移除而 zcode 仍保留在本地来源上
    expect(data.value?.deployments.some((d) => d.agentId === "claude")).toBe(false);
    expect(data.value?.deployments.some((d) => d.agentId === "zcode")).toBe(true);
    expect(changed).toHaveBeenCalledTimes(1);
  });

  it("MCP 跨 harness 隔离:开启新 Agent 只调用一次对应来源接口,不重写其它来源在其它 Agent 的部署", async () => {
    const ML: ResourceChoice = {
        ...lib("ML", "ctx"),
        supportedAgents: ["claude", "codex", "zcode"],
      },
      MS = localRes(".zcode/config.json", "ctx", "mcp");
    const { actions, row } = setup(
      "mcp",
      [ML, MS],
      [rec(ML.id, "claude", "mcp"), rec(MS.id, "zcode", "mcp")],
    );
    await actions.toggleAgent(row, targets[1]); // codex
    expect(mocks.assign).toHaveBeenCalledTimes(1);
    expect(mocks.assign).toHaveBeenCalledWith(
      expect.objectContaining({ resourceId: "ML", agentIds: ["claude", "codex"] }),
    );
    expect(mocks.assignLocal).not.toHaveBeenCalled();
    // zcode 的本地来源部署记录未被清除或改写
    expect(mocks.load).toHaveBeenCalledWith("/tmp/project", "mcp");
  });

  it("纯未托管行点击新 Agent 走本地来源接口;忙碌期间防重入", async () => {
    let release!: (v: { applied: number; failures: unknown[] }) => void;
    mocks.assignLocal.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    const item: UnmanagedItem = {
      key: "skill:demo",
      name: "demo",
      description: "",
      path: ".zcode/skills/demo/SKILL.md",
      source: ".zcode/skills/demo",
      sources: [".zcode/skills/demo"],
    };
    const { actions, row } = setup("skills", [], [], [item]);
    const first = actions.toggleAgent(row, targets[0]); // claude
    expect(actions.toggling.value).toBe(`${row.key}:claude`);
    await actions.toggleAgent(row, targets[1]);
    expect(mocks.assignLocal).toHaveBeenCalledTimes(1);
    release({ applied: 1, failures: [] });
    await first;
    expect(mocks.assignLocal.mock.calls[0][0]).toMatchObject({
      source: ".zcode/skills/demo",
      agentIds: ["zcode", "claude"],
    });
  });

  it("部分失败给出 Agent 级错误详情、不误报成功,并仍触发 changed 对齐真实图标状态", async () => {
    mocks.assign.mockResolvedValueOnce({
      applied: 0,
      failures: [{ agentId: "codex", code: "project_ai_conflict", message: "conflict detail" }],
    });
    const { actions, row, changed } = setup("skills", [lib("L", "demo")], []);
    await actions.toggleAgent(row, targets[1]);
    expect(mocks.toastError).toHaveBeenCalledTimes(1);
    expect(mocks.toastError.mock.calls[0][1]?.description).toContain("conflict detail");
    expect(mocks.toastSuccess).not.toHaveBeenCalled();
    expect(changed).toHaveBeenCalledTimes(1);
    expect(actions.toggling.value).toBe("");
  });
});

describe("useResourceActions 垃圾桶安全语义", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("合并行(库 + 本地来源 + 多来源)垃圾桶只调用 removeProjectResource 解除项目关联,绝不删全局库或本地原始文件", async () => {
    const L = lib("L", "demo"),
      S1 = localRes(".claude/skills/demo", "demo"),
      S2 = localRes(".zcode/skills/demo", "demo");
    // S1 与 S2 不同名?同名 skill 目录不同 local id:这里 S1 source 目录名相同 name=demo
    const { actions, row } = setup("skills", [L, S1, S2], [rec("L", "claude")]);
    expect(row.resources.length).toBeGreaterThanOrEqual(2);
    actions.removeTargets.value = [row];
    await actions.confirmRemove();

    const removedIds = mocks.remove.mock.calls.map((c) => c[0].resourceId);
    expect(new Set(removedIds)).toEqual(new Set(row.resources.map((r) => r.id)));
    for (const call of mocks.remove.mock.calls) {
      expect(call[0]).toMatchObject({ path: "/tmp/project", kind: "skills" });
    }
    expect(mocks.deleteUnmanaged).not.toHaveBeenCalled();
    expect(mocks.importResource).not.toHaveBeenCalled();
    expect(actions.removeTargets.value).toEqual([]);
  });

  it("纯库来源合并行垃圾桶也只移除项目关联,不触碰全局库删除接口", async () => {
    const { actions, row } = setup(
      "skills",
      [lib("lib-only", "release-tagge")],
      [rec("lib-only", "claude")],
    );
    actions.removeTargets.value = [row];
    await actions.confirmRemove();
    expect(mocks.remove).toHaveBeenCalledTimes(1);
    expect(mocks.remove).toHaveBeenCalledWith(expect.objectContaining({ resourceId: "lib-only" }));
    expect(mocks.deleteUnmanaged).not.toHaveBeenCalled();
  });

  it("纯未托管行垃圾桶才调用 deleteUnmanagedProjectResource 清理本地文件/MCP 单项", async () => {
    const item: UnmanagedItem = {
      key: "mcp:.mcp.json:ctx",
      name: "ctx",
      description: "",
      path: ".mcp.json",
      source: ".mcp.json",
      sources: [".mcp.json"],
    };
    const { actions, row } = setup("mcp", [], [], [item]);
    actions.removeTargets.value = [row];
    await actions.confirmRemove();
    expect(mocks.remove).not.toHaveBeenCalled();
    expect(mocks.deleteUnmanaged).toHaveBeenCalledWith(
      expect.objectContaining({ source: ".mcp.json", name: "ctx", kind: "mcp" }),
    );
  });
});
