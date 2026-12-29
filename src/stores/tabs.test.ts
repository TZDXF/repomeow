import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { nextTick } from "vue";
import { createPinia, disposePinia, setActivePinia } from "pinia";
import { resolveTabFromPath, useTabsStore } from "@/stores/tabs";
import { router } from "@/router";
import { useProjectsStore } from "@/stores/projects";
import { cmd } from "@/lib/tauri";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

// 用带响应式的假 router 替代真实 hash 路由,测试内直接改 currentRoute 驱动 store 的自动建档
vi.mock("@/router", async () => {
  const { ref } = await import("vue"),
    currentRoute = ref<{ path: string }>({ path: "/" });
  return {
    router: {
      currentRoute,
      push: vi.fn(),
    },
  };
});

const pushMock = router.push as unknown as Mock,
  routeRef = router.currentRoute as unknown as { value: { path: string } };

function setRoute(path: string) {
  routeRef.value = { path };
  return nextTick();
}

describe("resolveTabFromPath", () => {
  it("首页与项目路由(含文件/Wiki/提交图子页)归属对应 tab", () => {
    expect(resolveTabFromPath("/")).toEqual({ kind: "home" });
    expect(resolveTabFromPath("/projects/3")).toEqual({ kind: "project", projectId: 3 });
    expect(resolveTabFromPath("/projects/12/files")).toEqual({ kind: "project", projectId: 12 });
    expect(resolveTabFromPath("/projects/12/wiki")).toEqual({ kind: "project", projectId: 12 });
    expect(resolveTabFromPath("/projects/12/graph")).toEqual({ kind: "project", projectId: 12 });
  });

  it("报告与设置路由(含资源库技能预览子页)归属对应 tab", () => {
    expect(resolveTabFromPath("/report-history")).toEqual({ kind: "history" });
    expect(resolveTabFromPath("/report-history/")).toEqual({ kind: "history" });
    expect(resolveTabFromPath("/settings")).toEqual({ kind: "settings" });
    expect(resolveTabFromPath("/settings/resources/skills/9")).toEqual({ kind: "settings" });
  });

  it("非法项目 id 与托盘路由不归属任何 tab", () => {
    expect(resolveTabFromPath("/projects/abc")).toEqual({ kind: "other" });
    expect(resolveTabFromPath("/projects/")).toEqual({ kind: "other" });
    expect(resolveTabFromPath("/tray")).toEqual({ kind: "other" });
  });
});

describe("tabs store", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    delete (globalThis as { localStorage?: unknown }).localStorage;
    const pinia = createPinia();
    setActivePinia(pinia);
    return () => disposePinia(pinia);
  });

  it.each(["archiveProject", "deleteProject"] as const)(
    "%s 仅在成功后关闭项目标签并恢复相邻项目子页",
    async (action) => {
      await setRoute("/projects/1/files");
      const store = useTabsStore(),
        projects = useProjectsStore();
      vi.mocked(cmd).mockResolvedValueOnce([
        { id: 1, path: "/one" },
        { id: 2, path: "/two" },
      ]);
      await projects.fetchProjects({ withGit: false });
      await setRoute("/projects/2/wiki");
      vi.mocked(cmd).mockRejectedValueOnce(new Error("failed"));
      await expect(projects[action](2)).rejects.toThrow("failed");
      expect(store.openProjectIds).toEqual([1, 2]);
      expect(pushMock).not.toHaveBeenCalled();

      await projects[action](2);
      expect(store.openProjectIds).toEqual([1]);
      expect(store.getProjectPath(2)).toBe("/projects/2");
      expect(pushMock).toHaveBeenCalledWith("/projects/1/files");
    },
  );

  it("全量加载后清除历史残留，筛选和后台归档不影响当前页面", async () => {
    await setRoute("/");
    const setItem = vi.fn();
    (globalThis as { localStorage?: unknown }).localStorage = {
      getItem: () => "[1,2,3]",
      setItem,
    };
    const store = useTabsStore(),
      projects = useProjectsStore();
    projects.query = "demo";
    vi.mocked(cmd).mockResolvedValueOnce([]);
    await projects.fetchProjects({ withGit: false });
    expect(store.openProjectIds).toEqual([1, 2, 3]);
    projects.query = "";
    vi.mocked(cmd).mockResolvedValueOnce([{ id: 2, path: "/two" }]);
    await projects.fetchProjects({ withGit: false });
    expect(store.openProjectIds).toEqual([2]);
    expect(setItem).toHaveBeenLastCalledWith("repomeow.tabs.v1", "[2]");
    await projects.archiveProject(2);
    expect(setItem).toHaveBeenLastCalledWith("repomeow.tabs.v1", "[]");
    expect(pushMock).not.toHaveBeenCalled();
  });

  it("首次全量加载前删除项目只关闭对应标签", async () => {
    await setRoute("/settings");
    const store = useTabsStore();
    store.openProjects([1, 2]);
    await useProjectsStore().deleteProject(1);
    expect(store.openProjectIds).toEqual([2]);
    expect(pushMock).not.toHaveBeenCalled();
  });

  it("工作空间批量打开保留已有顺序，重复项不再创建标签页", async () => {
    await setRoute("/");
    const store = useTabsStore();
    store.openProject(7);
    store.openProjects([3, 7, 3, 2, Number.NaN]);
    expect(store.openProjectIds).toEqual([7, 3, 2]);
  });

  it("切换 tab 时恢复项目最后停留的子页和 query", async () => {
    await setRoute("/projects/1");
    const store = useTabsStore();
    routeRef.value = {
      path: "/projects/1/graph",
      fullPath: "/projects/1/graph?commit=abc",
    } as typeof routeRef.value;
    await nextTick();
    await setRoute("/projects/2/files");
    expect(store.getProjectPath(1)).toBe("/projects/1/graph?commit=abc");
    expect(store.getProjectPath(2)).toBe("/projects/2/files");
    expect(store.getProjectPath(3)).toBe("/projects/3");
  });

  it("关闭激活 tab 时也恢复相邻项目原来的子页", async () => {
    await setRoute("/projects/1/files");
    const store = useTabsStore();
    await setRoute("/projects/2/wiki");
    store.closeTab(2);
    expect(pushMock).toHaveBeenCalledWith("/projects/1/files");
    expect(store.getProjectPath(2)).toBe("/projects/2");
  });

  it("关闭后台 tab 后清除该 tab 的页面位置", async () => {
    await setRoute("/projects/1/files");
    const store = useTabsStore();
    await setRoute("/projects/2");
    store.closeTab(1);
    store.openProject(1);
    expect(store.getProjectPath(1)).toBe("/projects/1");
  });

  it("路由进入项目页时自动建档,重复进入不重复建", async () => {
    await setRoute("/projects/3");
    const store = useTabsStore();
    expect(store.openProjectIds).toEqual([3]);

    await setRoute("/projects/5/files");
    expect(store.openProjectIds).toEqual([3, 5]);

    await setRoute("/projects/3");
    expect(store.openProjectIds).toEqual([3, 5]);
  });

  it("关闭后台 tab 只移除不导航,关闭激活 tab 切到相邻项目", async () => {
    await setRoute("/projects/1");
    const store = useTabsStore();
    store.openProject(2);

    expect(store.closeTab(2)).toBeNull();
    expect(store.openProjectIds).toEqual([1]);
    expect(pushMock).not.toHaveBeenCalled();

    // 激活的是 1,关闭后优先切到右侧相邻(此处 1 是最后一个,取左侧 3)
    store.openProject(3);
    expect(store.closeTab(1)).toEqual({ kind: "project", projectId: 3 });
    expect(pushMock).toHaveBeenCalledWith("/projects/3");
    expect(store.openProjectIds).toEqual([3]);
  });

  it("关闭最后一个激活 tab 时回首页", async () => {
    await setRoute("/projects/9");
    const store = useTabsStore();

    expect(store.closeTab(9)).toEqual({ kind: "home" });
    expect(pushMock).toHaveBeenCalledWith("/");
    expect(store.openProjectIds).toEqual([]);
  });

  it("关闭其他以右键目标为准,只保留目标并且仅导航一次", async () => {
    await setRoute("/projects/3/wiki");
    const setItem = vi.fn();
    (globalThis as { localStorage?: unknown }).localStorage = {
      getItem: vi.fn(() => null),
      setItem,
    };
    const store = useTabsStore();
    store.reorderTabs([1, 2, 3, 4]);
    setItem.mockClear();

    expect(store.closeOtherTabs(2)).toEqual({ kind: "project", projectId: 2 });
    expect(store.openProjectIds).toEqual([2]);
    expect(pushMock).toHaveBeenCalledExactlyOnceWith("/projects/2");
    expect(setItem).toHaveBeenCalledExactlyOnceWith("repomeow.tabs.v1", "[2]");
  });

  it("关闭其他时保留激活项目及其子页,不重复导航", async () => {
    await setRoute("/projects/2/files");
    const store = useTabsStore();
    store.reorderTabs([1, 2, 3]);

    expect(store.closeOtherTabs(2)).toBeNull();
    expect(store.openProjectIds).toEqual([2]);
    expect(pushMock).not.toHaveBeenCalled();
  });

  it("关闭所有清空项目 tab,激活项目时仅导航一次回首页", async () => {
    await setRoute("/projects/2/graph");
    const store = useTabsStore();
    store.reorderTabs([1, 2, 3]);

    expect(store.closeAllTabs()).toEqual({ kind: "home" });
    expect(store.openProjectIds).toEqual([]);
    expect(pushMock).toHaveBeenCalledExactlyOnceWith("/");
  });

  it.each(["/", "/settings", "/report-history"])("关闭所有时保留非项目页面 %s", async (path) => {
    await setRoute(path);
    const store = useTabsStore();
    store.reorderTabs([1, 2, 3]);

    expect(store.closeAllTabs()).toBeNull();
    expect(store.openProjectIds).toEqual([]);
    expect(pushMock).not.toHaveBeenCalled();
  });

  it("关闭右侧遵循拖拽后的顺序,激活页被关闭时切到保留的最近 tab", async () => {
    await setRoute("/projects/1/wiki");
    const store = useTabsStore();
    store.reorderTabs([4, 2, 3, 1]);

    expect(store.closeTabsToRight(2)).toEqual({ kind: "project", projectId: 2 });
    expect(store.openProjectIds).toEqual([4, 2]);
    expect(pushMock).toHaveBeenCalledExactlyOnceWith("/projects/2");
  });

  it("关闭右侧不影响左侧激活页", async () => {
    await setRoute("/projects/4/files");
    const store = useTabsStore();
    store.reorderTabs([4, 2, 3, 1]);

    expect(store.closeTabsToRight(2)).toBeNull();
    expect(store.openProjectIds).toEqual([4, 2]);
    expect(pushMock).not.toHaveBeenCalled();
  });

  it("目标不存在、没有右侧或其他 tab 时安全忽略", async () => {
    await setRoute("/projects/2");
    const store = useTabsStore();

    expect(store.closeOtherTabs(99)).toBeNull();
    expect(store.closeTabsToRight(99)).toBeNull();
    expect(store.closeTab(99)).toBeNull();
    expect(store.closeOtherTabs(2)).toBeNull();
    expect(store.closeTabsToRight(2)).toBeNull();
    expect(store.openProjectIds).toEqual([2]);
    expect(pushMock).not.toHaveBeenCalled();

    await setRoute("/");
    store.closeAllTabs();
    expect(store.closeAllTabs()).toBeNull();
    expect(pushMock).not.toHaveBeenCalled();
  });

  it("reorderTabs 整体回写顺序并持久化到 localStorage", async () => {
    await setRoute("/");
    const setItem = vi.fn();
    (globalThis as { localStorage?: unknown }).localStorage = {
      getItem: vi.fn(() => null),
      setItem,
    };
    const store = useTabsStore();
    store.openProject(1);
    store.openProject(2);
    store.openProject(3);
    expect(store.openProjectIds).toEqual([1, 2, 3]);

    store.reorderTabs([3, 1, 2]);
    expect(store.openProjectIds).toEqual([3, 1, 2]);
    expect(setItem).toHaveBeenLastCalledWith("repomeow.tabs.v1", JSON.stringify([3, 1, 2]));
  });

  it("打开的项目 tab 持久化到 localStorage 并在初始化时恢复", async () => {
    // mock 路由跨测试共享,先复位到首页,避免创建 store 时立即建档混入脏数据
    await setRoute("/");
    const setItem = vi.fn();
    (globalThis as { localStorage?: unknown }).localStorage = {
      getItem: vi.fn(() => JSON.stringify([4, 2])),
      setItem,
    };
    const store = useTabsStore();
    expect(store.openProjectIds).toEqual([4, 2]);

    store.openProject(8);
    expect(setItem).toHaveBeenCalledWith("repomeow.tabs.v1", JSON.stringify([4, 2, 8]));
  });
});
