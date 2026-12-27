import { beforeEach, describe, expect, it, vi } from "vitest";
import { ref } from "vue";
import type {
  ProjectAiTarget,
  ProjectResourceSnapshot,
  ResourceChoice,
} from "@/lib/project-ai-resources";
import { useResourceActions } from "./use-resource-actions";
import type { UnmanagedItem } from "./use-project-resource-data";

const mocks = vi.hoisted(() => ({
  assign: vi.fn(),
  assignLocal: vi.fn(),
  claimLocal: vi.fn(),
  importResource: vi.fn(),
  remove: vi.fn(),
  load: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
}));

vi.mock("@/lib/project-ai-resources", () => ({
  assignProjectResource: mocks.assign,
  assignLocalProjectResource: mocks.assignLocal,
  claimLocalProjectResource: mocks.claimLocal,
  importProjectResource: mocks.importResource,
  removeProjectResource: mocks.remove,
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

function setup(kind: "skills" | "mcp" = "skills", resources: ResourceChoice[] = []) {
  const data = ref<ProjectResourceSnapshot | null>({
    revision: "rev-1",
    groups: [],
    resources,
    deployments: [],
    shortlist: [],
    sourceError: null,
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
  return { data, changed, actions };
}

describe("useResourceActions 本地资源直接管理(无需导入资源库)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.assignLocal.mockResolvedValue({ applied: 1, failures: [] });
    mocks.assign.mockResolvedValue({ applied: 1, failures: [] });
    mocks.importResource.mockResolvedValue({ resourceId: "lib-1", existed: false });
  });

  it("取消唯一来源后保留项目副本，显式移除才调用 remove", async () => {
    const { actions, data } = setup();
    const source = ".zcode/skills/demo";
    await actions.configureUnmanaged(
      {
        name: "demo",
        key: "skill:demo",
        source,
        sources: [source],
        description: "",
        path: `${source}/SKILL.md`,
      },
      targets[2],
    );
    expect(mocks.assignLocal).toHaveBeenCalledWith(
      expect.objectContaining({ source, agentIds: [] }),
    );
    mocks.load.mockResolvedValueOnce(data.value);
    mocks.remove.mockResolvedValueOnce({ applied: 0, failures: [] });
    actions.removeTargets.value = [
      {
        id: `local:skills:${source}`,
        name: "demo",
        description: "",
        supportedAgents: [],
        groupIds: [],
      },
    ];
    await actions.confirmRemove();
    expect(mocks.remove).toHaveBeenCalledTimes(1);
    expect(mocks.assignLocal).toHaveBeenCalledTimes(1);
  });

  it("未入库 Skill 点击未部署 Agent:一次调用直接管理接口,不认领库/导入、不重取 revision", async () => {
    const { actions, changed } = setup("skills");
    const item: UnmanagedItem = {
      key: "skill:demo",
      name: "demo",
      description: "",
      path: ".zcode/skills/demo/SKILL.md",
      source: ".zcode/skills/demo",
      sources: [".zcode/skills/demo"],
    };
    await actions.configureUnmanaged(item, targets[1]); // codex

    expect(mocks.assignLocal).toHaveBeenCalledTimes(1);
    expect(mocks.assignLocal).toHaveBeenCalledWith({
      path: "/tmp/project",
      kind: "skills",
      source: ".zcode/skills/demo",
      name: undefined,
      agentIds: ["zcode", "codex"],
      expectedRevision: "rev-1",
    });
    expect(mocks.importResource).not.toHaveBeenCalled();
    expect(mocks.claimLocal).not.toHaveBeenCalled();
    expect(mocks.assign).not.toHaveBeenCalled();
    expect(mocks.load).not.toHaveBeenCalled();
    expect(mocks.toastSuccess).toHaveBeenCalled();
    expect(mocks.toastError).not.toHaveBeenCalled();
    expect(changed).toHaveBeenCalledTimes(1);
    expect(actions.toggling.value).toBe("");
  });

  it("未入库 MCP 直接分配到另一 Agent:携带服务器名且不写资源库;并发忙碌期防重入", async () => {
    let release!: (value: { applied: number; failures: unknown[] }) => void;
    mocks.assignLocal.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    const { actions, changed } = setup("mcp");
    const item: UnmanagedItem = {
      key: "mcp:.zcode/config.json:ctx",
      name: "ctx",
      description: "",
      path: ".zcode/config.json",
      source: ".zcode/config.json",
      sources: [".zcode/config.json"],
    };
    const first = actions.configureUnmanaged(item, targets[1]);
    expect(actions.toggling.value).toBe(`${item.key}:codex`);
    await actions.configureUnmanaged(item, targets[0]); // 防重入直接忽略
    expect(mocks.assignLocal).toHaveBeenCalledTimes(1);
    release({ applied: 1, failures: [] });
    await first;

    expect(mocks.assignLocal.mock.calls[0][0]).toMatchObject({
      source: ".zcode/config.json",
      name: "ctx",
      agentIds: ["zcode", "codex"],
    });
    expect(mocks.importResource).not.toHaveBeenCalled();
    expect(mocks.claimLocal).not.toHaveBeenCalled();
    expect(changed).toHaveBeenCalled();
  });

  it("已直接管理的 local 资源 toggleAgent 走直接管理接口并支持解除,不走库接口", async () => {
    const resource: ResourceChoice = {
      id: "local:skills:.zcode/skills/demo",
      name: "demo",
      description: "",
      groupIds: [],
      supportedAgents: ["claude", "codex", "zcode"],
      sourceDirs: [".zcode/skills/demo"],
      localSource: {
        sourcePath: ".zcode/skills/demo",
        sourceDirs: [".zcode/skills/demo"],
        originAgent: "zcode",
        name: "demo",
      },
    };
    const { actions, data, changed } = setup("skills", [resource]);
    data.value!.deployments = [
      {
        kind: "skills",
        agentId: "zcode",
        resourceId: resource.id,
        name: "demo",
        path: ".zcode/skills/demo",
        fingerprint: "abc",
        status: "configured",
      },
    ];
    await actions.toggleAgent(resource, targets[0]); // claude 新增部署
    expect(mocks.assignLocal).toHaveBeenLastCalledWith(
      expect.objectContaining({
        source: ".zcode/skills/demo",
        agentIds: ["zcode", "claude"],
      }),
    );
    data.value!.deployments.push({
      kind: "skills",
      agentId: "claude",
      resourceId: resource.id,
      name: "demo",
      path: ".claude/skills/demo",
      fingerprint: "abc",
      status: "configured",
    });
    await actions.toggleAgent(resource, targets[2]); // zcode 来源 Agent 也可解除托管记录
    expect(mocks.assignLocal).toHaveBeenLastCalledWith(
      expect.objectContaining({ agentIds: ["claude"] }),
    );
    expect(mocks.assign).not.toHaveBeenCalled();
    expect(mocks.importResource).not.toHaveBeenCalled();
    expect(changed).toHaveBeenCalledTimes(2);
  });

  it("直接管理返回冲突 failures 时给出错误详情与提示,且不误报成功", async () => {
    mocks.assignLocal.mockResolvedValueOnce({
      applied: 0,
      failures: [
        {
          agentId: "codex",
          code: "project_ai_conflict",
          message: "unmanaged or locally modified: .agents/skills/demo",
        },
      ],
    });
    const { actions } = setup("skills");
    const item: UnmanagedItem = {
      key: "skill:demo",
      name: "demo",
      description: "",
      path: ".zcode/skills/demo/SKILL.md",
      source: ".zcode/skills/demo",
      sources: [".zcode/skills/demo"],
    };
    await actions.configureUnmanaged(item, targets[1]);
    expect(mocks.toastError).toHaveBeenCalledTimes(1);
    const [, opts] = mocks.toastError.mock.calls[0];
    expect(opts?.description).toContain("unmanaged or locally modified");
    expect(mocks.toastSuccess).not.toHaveBeenCalled();
    expect(mocks.importResource).not.toHaveBeenCalled();
  });

  it("直接管理接口抛错时展示错误并释放 busy 锁,不调用导入", async () => {
    mocks.assignLocal.mockRejectedValueOnce(new Error("resource collision: .agents/skills/demo"));
    const { actions, changed } = setup("skills");
    const item: UnmanagedItem = {
      key: "skill:demo",
      name: "demo",
      description: "",
      path: ".zcode/skills/demo/SKILL.md",
      source: ".zcode/skills/demo",
      sources: [".zcode/skills/demo"],
    };
    await actions.configureUnmanaged(item, targets[1]);
    expect(mocks.toastError).toHaveBeenCalledWith(expect.stringContaining("resource collision"));
    expect(actions.toggling.value).toBe("");
    expect(changed).not.toHaveBeenCalled();
    expect(mocks.importResource).not.toHaveBeenCalled();
  });

  it("仅点击可选「导入」动作才调用导入资源库接口", async () => {
    mocks.load.mockResolvedValue({ revision: "rev-2" });
    const { actions } = setup("skills");
    const item: UnmanagedItem = {
      key: "skill:demo",
      name: "demo",
      description: "",
      path: ".zcode/skills/demo/SKILL.md",
      source: ".zcode/skills/demo",
      sources: [".zcode/skills/demo"],
    };
    await actions.importUnmanaged(item);
    expect(mocks.importResource).toHaveBeenCalledTimes(1);
    expect(mocks.assignLocal).not.toHaveBeenCalled();

    // 已直接管理的本地来源上的可选「导入」按钮同样独立触发 importProjectResource
    const localResource: ResourceChoice = {
      id: "local:skills:.zcode/skills/demo",
      name: "demo",
      description: "",
      groupIds: [],
      supportedAgents: ["codex"],
      localSource: {
        sourcePath: ".zcode/skills/demo",
        sourceDirs: [".zcode/skills/demo"],
        originAgent: "zcode",
        name: "demo",
      },
    };
    await actions.importLocal(localResource);
    expect(mocks.importResource).toHaveBeenCalledTimes(2);
    expect(mocks.importResource.mock.calls[1][0]).toMatchObject({
      source: ".zcode/skills/demo",
      expectedRevision: "rev-1",
    });
  });
});
