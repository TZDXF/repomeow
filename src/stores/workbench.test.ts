import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { cmd } from "@/lib/tauri";
import { copyFilters, useWorkbenchStore, workbenchRoot, type WorkbenchState } from "./workbench";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    data,
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
    removeItem: (key: string) => void data.delete(key),
    clear: () => data.clear(),
    key: () => null,
    get length() {
      return data.size;
    },
  } as unknown as Storage & { data: Map<string, string> };
}

const root = "/data",
  groupsKey = `repomeow:workbench:${root}:groups`,
  visitsKey = `repomeow:workbench:${root}:visits`;

let storage: ReturnType<typeof memoryStorage>;

function mockState(state: WorkbenchState = { workspaces: [], visits: {} }) {
  vi.mocked(cmd).mockImplementation(async (name: string) => {
    if (name === "get_workbench_state") {
      return state;
    }
    if (name === "import_legacy_workbench") {
      return undefined;
    }
    throw new Error(`unexpected command ${name}`);
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  setActivePinia(createPinia());
  workbenchRoot.value = root;
  storage = memoryStorage();
  vi.stubGlobal("localStorage", storage);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("首页工作台", () => {
  it("批量归组保证唯一，移回未分组不影响其他项目", async () => {
    const store = useWorkbenchStore();
    store.groups = [
      { id: "a", name: "A", ids: [1, 2] },
      { id: "b", name: "B", ids: [3] },
    ];
    vi.mocked(cmd).mockImplementation(async (_name, args) => {
      const input = args as { id: string; name: string; projectIds: number[] };
      return { id: input.id, name: input.name, ids: input.projectIds };
    });
    await store.assign([2, 2, 3], store.groups[1]);
    expect(store.groups.map((g) => g.ids)).toEqual([[1], [2, 3]]);
    expect(cmd).toHaveBeenCalledTimes(1);
    expect(cmd).toHaveBeenCalledWith("save_workspace", {
      id: "b",
      name: "B",
      projectIds: [2, 3],
    });
    await store.assign([2]);
    expect(store.groups.map((g) => g.ids)).toEqual([[1], [3]]);
  });
  it("拖到未分组时对所有包含该项目的工作空间都保存移除", async () => {
    const store = useWorkbenchStore();
    store.groups = [
      { id: "a", name: "A", ids: [1, 2] },
      { id: "b", name: "B", ids: [2, 3] },
    ];
    vi.mocked(cmd).mockImplementation(async (_name, args) => {
      const input = args as { id: string; name: string; projectIds: number[] };
      return { id: input.id, name: input.name, ids: input.projectIds };
    });
    await store.assign([2]);
    expect(store.groups.map((g) => g.ids)).toEqual([[1], [3]]);
    expect(cmd).toHaveBeenCalledTimes(2);
    expect(cmd).toHaveBeenCalledWith("save_workspace", { id: "a", name: "A", projectIds: [1] });
    expect(cmd).toHaveBeenCalledWith("save_workspace", { id: "b", name: "B", projectIds: [3] });
  });
  it("保存的标签和状态不随当前条件编辑改变", () => {
    const store = useWorkbenchStore();
    store.filters = { query: "test", tags: [3], statuses: ["dirty"], scope: "recent" };
    const saved = copyFilters(store.filters);
    store.filters.tags.push(5);
    store.filters.statuses.splice(0);
    expect(saved).toEqual({ query: "test", tags: [3], statuses: ["dirty"], scope: "recent" });
  });
  it("只计算主动访问次数，不因搜索或归组改变", async () => {
    const store = useWorkbenchStore();
    vi.mocked(cmd).mockResolvedValue({ at: 1000, count: 1 });
    await store.visit(1);
    await store.visit(1);
    store.filters.query = "demo";
    expect(store.visits[1]?.count).toBe(2);
    expect(store.visits[2]).toBeUndefined();
  });
});

describe("workbench SQLite state", () => {
  it("init 读取 DB 状态并导入旧 localStorage，成功后删掉旧 key", async () => {
    const legacy = {
      workspaces: [{ id: "g1", name: "组", ids: [1, 2] }],
      visits: { 1: { at: 100, count: 2 } },
    };
    storage = memoryStorage({
      [groupsKey]: JSON.stringify(legacy.workspaces),
      [visitsKey]: JSON.stringify(legacy.visits),
    });
    vi.stubGlobal("localStorage", storage);
    mockState(legacy);
    const store = useWorkbenchStore();
    await store.init();
    expect(cmd).toHaveBeenCalledWith("import_legacy_workbench", legacy);
    expect(storage.data.has(groupsKey)).toBe(false);
    expect(storage.data.has(visitsKey)).toBe(false);
    expect(store.groups).toEqual(legacy.workspaces);
    expect(store.visits).toEqual(legacy.visits);
  });

  it("没有旧数据时也调用 import 完成幂等标记", async () => {
    mockState();
    const store = useWorkbenchStore();
    await store.init();
    expect(cmd).toHaveBeenCalledWith("import_legacy_workbench", {
      workspaces: [],
      visits: {},
    });
  });

  it("旧 JSON 解析失败不阻断 DB 状态，旧 key 保留", async () => {
    storage = memoryStorage({ [groupsKey]: "{broken" });
    vi.stubGlobal("localStorage", storage);
    const state = { workspaces: [{ id: "db", name: "DB", ids: [9] }], visits: {} };
    mockState(state);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const store = useWorkbenchStore();
      await store.init();
      expect(store.groups).toEqual(state.workspaces);
      expect(storage.data.get(groupsKey)).toBe("{broken");
    } finally {
      warn.mockRestore();
    }
  });

  it("旧数据导入失败不阻断 init，保留旧 key 供下次重试", async () => {
    const legacy = { workspaces: [{ id: "g1", name: "组", ids: [1] }], visits: {} };
    storage = memoryStorage({ [groupsKey]: JSON.stringify(legacy.workspaces) });
    vi.stubGlobal("localStorage", storage);
    vi.mocked(cmd).mockImplementation(async (name) => {
      if (name === "get_workbench_state") {
        return legacy;
      }
      throw new Error("busy");
    });
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const store = useWorkbenchStore();
      await expect(store.init()).resolves.toBeUndefined();
      expect(store.groups).toEqual(legacy.workspaces);
      expect(storage.data.has(groupsKey)).toBe(true);
    } finally {
      warn.mockRestore();
    }
  });

  it("reload 遇到更晚发出的 reload 或本地写入时丢弃旧响应", async () => {
    let finishFirst!: (state: WorkbenchState) => void;
    let finishSecond!: (state: WorkbenchState) => void;
    vi.mocked(cmd)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishFirst = resolve;
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishSecond = resolve;
          }),
      );
    const store = useWorkbenchStore();
    const first = store.reload();
    const second = store.reload();
    finishSecond({ workspaces: [], visits: {} });
    await second;
    finishFirst({ workspaces: [{ id: "old", name: "旧", ids: [1] }], visits: {} });
    await first;
    expect(store.groups).toEqual([]);
  });
});

describe("workspace signal writes", () => {
  it("saveWorkspace 使用后端生成/返回的工作空间并同步其它组的移出", async () => {
    const store = useWorkbenchStore();
    store.groups = [
      { id: "a", name: "A", ids: [1, 2] },
      { id: "b", name: "B", ids: [3] },
    ];
    vi.mocked(cmd).mockResolvedValue({ id: "b", name: "B", ids: [3, 2] });
    const saved = await store.saveWorkspace({ id: "b", name: "B", projectIds: [3, 2] });
    expect(saved).toEqual({ id: "b", name: "B", ids: [3, 2] });
    expect(store.groups).toEqual([
      { id: "a", name: "A", ids: [1] },
      { id: "b", name: "B", ids: [3, 2] },
    ]);
  });

  it("deleteWorkspace 清理工作空间与指向它的筛选", async () => {
    const store = useWorkbenchStore();
    store.groups = [{ id: "g1", name: "G", ids: [1] }];
    store.saved = [{ name: "s", filters: { ...store.filters, scope: "g1" } }];
    store.filters.scope = "g1";
    vi.mocked(cmd).mockResolvedValue(undefined);
    await store.deleteWorkspace("g1");
    expect(cmd).toHaveBeenCalledWith("delete_workspace", { id: "g1" });
    expect(store.groups).toEqual([]);
    expect(store.saved).toEqual([]);
    expect(store.filters.scope).toBe("all");
  });

  it("visit 成功使用后端 Visit 更新，较早的响应不覆盖较新的乐观值", async () => {
    const store = useWorkbenchStore();
    const resolvers: ((v: { at: number; count: number }) => void)[] = [];
    vi.mocked(cmd).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolvers.push(resolve);
        }),
    );
    const first = store.visit(7);
    expect(store.visits[7]?.count).toBe(1);
    const second = store.visit(7);
    const optimisticAt = store.visits[7]!.at;
    expect(store.visits[7]?.count).toBe(2);
    // 后端处理乱序：最新那次请求先返回 count 1（较早的旧值），随后旧请求才返回 count 2。
    resolvers[1]!({ at: 2000, count: 1 });
    await second;
    expect(store.visits[7]?.count).toBe(2);
    expect(store.visits[7]?.at).toBe(optimisticAt);
    resolvers[0]!({ at: 1000, count: 2 });
    await first;
    expect(store.visits[7]?.count).toBe(2);
    expect(store.visits[7]?.at).toBe(optimisticAt);
  });

  it("visit 失败回滚到上一次状态且不抛错", async () => {
    const store = useWorkbenchStore();
    store.visits = { 7: { at: 100, count: 2 } };
    vi.mocked(cmd).mockRejectedValue(new Error("disk busy"));
    await expect(store.visit(7)).resolves.toBeUndefined();
    expect(store.visits[7]).toEqual({ at: 100, count: 2 });
  });
});
