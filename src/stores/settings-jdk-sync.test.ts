import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { useSettingsStore } from "./settings";
import { applyCliRevisions } from "@/lib/cli-sync";

interface FakeState {
  disk: Record<string, unknown>;
  saves: Record<string, unknown>[];
  failNextSave: boolean;
  failNextReload: boolean;
}

const mocks = vi.hoisted(() => {
  const state: FakeState = { disk: {}, saves: [], failNextSave: false, failNextReload: false };
  let instance: unknown;
  return {
    state,
    getInstance: () => instance,
    setInstance: (value: unknown) => {
      instance = value;
    },
  };
});

function deepClone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function makeFakeStore(defaults: Record<string, unknown>) {
  const cache: Record<string, unknown> = {
    ...deepClone(defaults),
    ...deepClone(mocks.state.disk),
  };
  return {
    async get(key: string) {
      return cache[key];
    },
    async set(key: string, value: unknown) {
      cache[key] = value;
    },
    async save() {
      if (mocks.state.failNextSave) {
        mocks.state.failNextSave = false;
        throw new Error("simulated save failure");
      }
      mocks.state.disk = deepClone(cache);
      mocks.state.saves.push(deepClone(cache));
    },
    async reload() {
      if (mocks.state.failNextReload) {
        mocks.state.failNextReload = false;
        throw new Error("simulated reload failure");
      }
      Object.assign(cache, deepClone(mocks.state.disk));
    },
  };
}

function localStorageStub() {
  const map = new Map<string, string>();
  return {
    getItem: (key: string) => (map.has(key) ? map.get(key)! : null),
    setItem: (key: string, value: string) => void map.set(key, String(value)),
    removeItem: (key: string) => void map.delete(key),
    clear: () => map.clear(),
  };
}

vi.mock("@tauri-apps/plugin-store", () => ({
  load: vi.fn(async () => mocks.getInstance()),
}));

vi.mock("@tauri-apps/api/path", () => ({
  join: vi.fn(async (...parts: string[]) => parts.join("/")),
}));

vi.mock("@tauri-apps/api/event", () => ({
  emit: vi.fn(async () => {}),
}));

vi.mock("@/lib/tauri", () => ({
  cmd: vi.fn(async (name: string) => (name === "get_app_data_dir" ? "/tmp/test-root" : undefined)),
  onListen: vi.fn(),
}));

vi.mock("@/lib/app-menu", () => ({
  syncAppMenuLanguage: vi.fn(async () => {}),
}));

vi.mock("@/i18n", () => ({
  setI18nLocale: vi.fn(),
}));

vi.mock("./workbench", () => ({
  workbenchRoot: { value: "" },
}));

describe("settings store JDK 后端持久化与 settings 域同步", () => {
  let ls: ReturnType<typeof localStorageStub>;
  const activePiniaStores: { $dispose: () => void }[] = [];

  beforeEach(() => {
    mocks.state.disk = {};
    mocks.state.saves = [];
    mocks.state.failNextSave = false;
    mocks.state.failNextReload = false;
    ls = localStorageStub();
    vi.stubGlobal("window", {
      localStorage: ls,
      matchMedia: () => ({
        matches: false,
        addEventListener: () => {},
        removeEventListener: () => {},
      }),
    });
    vi.stubGlobal("document", {
      documentElement: {
        classList: { toggle: () => {} },
        setAttribute: () => {},
        removeAttribute: () => {},
      },
    });
    applyCliRevisions({ settings: "0" });
  });

  afterEach(() => {
    for (const store of activePiniaStores.splice(0)) {
      store.$dispose();
    }
    setActivePinia(undefined);
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  async function initStore() {
    const pinia = createPinia();
    setActivePinia(pinia);
    const store = useSettingsStore(pinia);
    activePiniaStores.push(store);
    mocks.setInstance(makeFakeStore({}));
    await store.init();
    return store;
  }

  it("localStorage 旧三键一次性迁移到后端 jdkSettings,后续修改写后端,重启读后端新值", async () => {
    ls.setItem(
      "repomeow:jdk-list",
      JSON.stringify([
        { id: "j17", name: "JDK 17", path: "/opt/jdk17" },
        { id: "j21", name: "JDK 21", path: "/opt/jdk21" },
      ]),
    );
    ls.setItem("repomeow:default-jdk-id", JSON.stringify("j21"));
    ls.setItem("repomeow:project-jdk-map", JSON.stringify({ "12": "j17" }));

    const store = await initStore();
    expect(store.jdkList.map((j) => j.id)).toEqual(["j17", "j21"]);
    expect(store.defaultJdkId).toBe("j21");
    expect(store.projectJdkMap).toEqual({ "12": "j17" });
    expect(ls.getItem("repomeow:jdk-list")).toBeNull();
    expect(ls.getItem("repomeow:default-jdk-id")).toBeNull();
    expect(ls.getItem("repomeow:project-jdk-map")).toBeNull();
    expect(mocks.state.disk.jdkSettings).toEqual({
      jdkList: [
        { id: "j17", name: "JDK 17", path: "/opt/jdk17" },
        { id: "j21", name: "JDK 21", path: "/opt/jdk21" },
      ],
      defaultJdkId: "j21",
      projectJdkMap: { "12": "j17" },
    });

    await store.setDefaultJdk("j17");
    await store.setProjectJdk(34, "j21");
    await store.saveJdk({ id: "j25", name: "JDK 25", path: "/opt/jdk25" });
    expect(mocks.state.disk.jdkSettings).toMatchObject({
      defaultJdkId: "j17",
      projectJdkMap: { "12": "j17", "34": "j21" },
    });

    // 重启:即使残留旧 localStorage 值,后端 jdkSettings 优先
    ls.setItem("repomeow:default-jdk-id", JSON.stringify("j21"));
    const restarted = await initStore();
    expect(restarted.defaultJdkId).toBe("j17");
    expect(restarted.projectJdkMap).toEqual({ "12": "j17", "34": "j21" });
    expect(restarted.jdkList).toHaveLength(3);
  });

  it("后端写失败时降级 localStorage 兜底且不抛错", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const store = await initStore();
    await store.saveJdk({ id: "j21", name: "JDK 21", path: "/opt/jdk21" });
    mocks.state.failNextSave = true;
    await expect(store.setDefaultJdk("j21")).resolves.toBeUndefined();
    expect(ls.getItem("repomeow:default-jdk-id")).toBe(JSON.stringify("j21"));
    expect(warn).toHaveBeenCalled();
  });

  it("外部 settings revision 变化触发 store.reload 并更新响应式字段与 JDK 映射", async () => {
    const store = await initStore();
    expect(store.language).toBe("zh-CN");
    expect(store.wikiAutoUpdate).toBe(false);

    // 模拟 CLI 原子替换 settings.json 后 cli-revisions.json 中 settings 版本递增
    mocks.state.disk = {
      ...mocks.state.disk,
      language: "en-US",
      wikiAutoUpdate: "true",
      aiConcurrency: "5",
      developerMode: "true",
      jdkSettings: {
        jdkList: [{ id: "cli-jdk", name: "CLI JDK", path: "/opt/cli-jdk" }],
        defaultJdkId: "cli-jdk",
        projectJdkMap: { "9": "cli-jdk" },
      },
    };
    applyCliRevisions({ settings: "1" });

    await vi.waitFor(() => {
      expect(store.language).toBe("en-US");
      expect(store.wikiAutoUpdate).toBe(true);
      expect(store.jdkList[0]?.id).toBe("cli-jdk");
    });
    expect(store.aiConcurrency).toBe(5);
    expect(store.developerMode).toBe(true);
    expect(store.defaultJdkId).toBe("cli-jdk");
    expect(store.projectJdkMap).toEqual({ "9": "cli-jdk" });
  });
});
