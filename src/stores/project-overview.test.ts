import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { cmd } from "@/lib/tauri";
import { useProjectOverviewStore } from "./project-overview";
import type { ProjectOverview } from "@/types";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

describe("external command invalidation", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setActivePinia(createPinia());
  });
  it("does not let a response started before the CLI write restore stale commands", async () => {
    let finish!: (data: ProjectOverview) => void;
    const fresh: ProjectOverview = {
      hidden_items: [{ kind: "packageScript", targetKey: "new" }],
      custom_commands: [],
    };
    vi.mocked(cmd)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      )
      .mockResolvedValueOnce(fresh);
    const store = useProjectOverviewStore(),
      old = store.refresh(1);
    store.invalidate();
    await store.refresh(1);
    finish({ hidden_items: [], custom_commands: [] });
    expect(await old).toEqual(fresh);
    expect(store.cached(1)).toEqual(fresh);
    expect(cmd).toHaveBeenCalledTimes(2);
  });

  it("失效前请求失败也等待新一轮结果", async () => {
    const fresh = { hidden_items: [{ kind: "composeFile", targetKey: "a" }], custom_commands: [] };
    vi.mocked(cmd).mockRejectedValueOnce(new Error("old")).mockResolvedValueOnce(fresh);
    const store = useProjectOverviewStore(),
      old = store.refresh(1);
    store.invalidate();
    const current = store.refresh(1);
    expect(await Promise.all([old, current])).toEqual([fresh, fresh]);
    expect(cmd).toHaveBeenCalledTimes(2);
  });

  it("首屏与后台刷新均保留查询期间的隐藏和恢复操作", async () => {
    const store = useProjectOverviewStore(),
      item = { kind: "composeFile", targetKey: "a" },
      other = { kind: "packageFile", targetKey: "b" };
    vi.mocked(cmd)
      .mockResolvedValueOnce({ hidden_items: [], custom_commands: [] })
      .mockResolvedValueOnce({ hidden_items: [item, other], custom_commands: [] });
    const first = store.refresh(1);
    store.setHiddenLocal(1, "composeFile", "a", true);
    expect((await first).hidden_items).toEqual([item]);
    const second = store.refresh(1),
      shared = store.refresh(1);
    store.setHiddenLocal(1, "composeFile", "a", false);
    expect(store.cached(1)?.hidden_items).toEqual([]);
    expect((await second).hidden_items).toEqual([other]);
    expect(await shared).toEqual(store.cached(1));
    expect(cmd).toHaveBeenCalledTimes(2);
  });

  it("读取最旧条目后应淘汰次旧条目", async () => {
    const store = useProjectOverviewStore();
    vi.mocked(cmd).mockResolvedValue({ hidden_items: [], custom_commands: [] });
    for (let id = 1; id <= 32; id++) {
      await store.refresh(id);
    }
    store.cached(1);
    await store.refresh(33);
    expect(store.cached(1)).toBeDefined();
    expect(store.cached(2)).toBeUndefined();
  });
});
