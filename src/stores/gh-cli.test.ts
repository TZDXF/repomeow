import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { useGhCliStore } from "@/stores/gh-cli";
import type { GhCliStatus } from "@/lib/accounts";
import { getGhCliStatus } from "@/lib/accounts";

vi.mock("@/lib/accounts", () => ({ getGhCliStatus: vi.fn() }));

const probe = vi.mocked(getGhCliStatus);

function status(patch: Partial<GhCliStatus> = {}): GhCliStatus {
  return {
    state: "available",
    ghPath: "/opt/homebrew/bin/gh",
    version: "gh version 2.105.0 (2026-11-17)",
    login: "TZDXF",
    name: "张迪",
    organizations: ["acme"],
    organizationsError: "",
    tokenPreview: "****3456",
    errorCode: "",
    errorMessage: "",
    cached: false,
    stale: false,
    staleReason: "",
    probedAtMs: 1_700_000_000_000,
    ...patch,
  };
}

describe("gh 状态 store:同一会话内共用一份结果", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    probe.mockReset();
  });

  it("「设置页」与「添加项目弹窗」并发进入时只拉起一次探测,两边拿到同一份结果", async () => {
    const payload = status();
    let resolve: ((value: GhCliStatus) => void) | undefined;
    probe.mockImplementation(
      () =>
        new Promise<GhCliStatus>((r) => {
          resolve = r;
        }),
    );
    const settings = useGhCliStore(),
      dialog = useGhCliStore();
    expect(dialog).toBe(settings);

    const first = settings.ensure(),
      second = dialog.ensure();
    expect(probe).toHaveBeenCalledTimes(1);
    resolve!(payload);
    await Promise.all([first, second]);
    expect(settings.status).toEqual(payload);
    expect(dialog.status).toEqual(payload);
    // 探测期间必须是加载态,而不是「未检测到 gh」
    expect(settings.loading).toBe(false);
  });

  it("重新打开弹窗(窗口内)不再发起探测", async () => {
    const store = useGhCliStore();
    probe.mockResolvedValue(status());
    await store.ensure();
    expect(probe).toHaveBeenCalledTimes(1);
    expect(probe).toHaveBeenLastCalledWith(false);

    await store.ensure();
    await store.ensure();
    expect(probe).toHaveBeenCalledTimes(1);
    expect(store.status?.state).toBe("available");
  });

  it("超过复用窗口后重新询问后端,但仍是缓存(false)语义", async () => {
    const store = useGhCliStore();
    probe.mockResolvedValue(status());
    await store.ensure();
    expect(store.fetchedAt).toBeGreaterThan(0);

    // 把「最近一次落地时间」拨回 61 秒前
    const now = Date.now();
    store.fetchedAt = now - 61_000;
    const cachedPayload = status({ cached: true, stale: false });
    probe.mockResolvedValueOnce(cachedPayload);
    await store.ensure();
    expect(probe).toHaveBeenCalledTimes(2);
    expect(probe).toHaveBeenLastCalledWith(false);
    expect(store.status).toEqual(cachedPayload);
  });

  it("手动刷新走 force=true,能拿到「沿用上次成功结果」的 stale 结果", async () => {
    const store = useGhCliStore();
    probe.mockResolvedValueOnce(status());
    await store.ensure();

    const stalePayload = status({
      cached: true,
      stale: true,
      staleReason: "gh auth status 超过 20s 未返回(已重试 1 次)",
    });
    probe.mockResolvedValueOnce(stalePayload);
    await store.refresh();
    expect(probe).toHaveBeenCalledTimes(2);
    expect(probe).toHaveBeenLastCalledWith(true);
    // 超时不能让界面丢掉已探测到的可用账号
    expect(store.status?.state).toBe("available");
    expect(store.status?.stale).toBe(true);
    expect(store.status?.login).toBe("TZDXF");
  });

  it("探测命令本身失败时保留上次结果并记录错误,不清成「未检测到」", async () => {
    const store = useGhCliStore();
    probe.mockResolvedValueOnce(status());
    await store.ensure();

    probe.mockRejectedValueOnce(new Error("探测 GitHub CLI 失败"));
    await store.refresh();
    expect(store.error).toContain("探测 GitHub CLI 失败");
    expect(store.status?.state).toBe("available");
    expect(store.loading).toBe(false);
  });

  it("关闭 gh 集成 reset 后不再复用旧结果", async () => {
    const store = useGhCliStore();
    probe.mockResolvedValue(status());
    await store.ensure();
    store.reset();
    expect(store.status).toBeNull();
    expect(store.error).toBe("");
    expect(store.fetchedAt).toBe(0);

    probe.mockResolvedValueOnce(status({ state: "logged_out", login: "" }));
    await store.ensure();
    expect(probe).toHaveBeenCalledTimes(2);
    expect(store.status?.state).toBe("logged_out");
  });
});

describe("gh 状态 store:手动刷新不能被进行中的普通探测吞掉", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    probe.mockReset();
  });

  it("普通探测进行中时点「重新探测」:先等它结束,再真正发一次 force", async () => {
    const store = useGhCliStore();
    // 默认实现:第二次(force)调用立即返回可用结果
    probe.mockResolvedValue(status());
    let release: ((value: GhCliStatus) => void) | undefined;
    probe.mockImplementationOnce(
      () =>
        new Promise<GhCliStatus>((r) => {
          release = r;
        }),
    );
    const first = store.ensure();
    // 此时 inFlight 是 enable 的普通探测;手动刷新不能退化成它的结果
    const forced = store.refresh();
    release!(status());
    await Promise.all([first, forced]);
    expect(probe).toHaveBeenCalledTimes(2);
    expect(probe.mock.calls[1]).toEqual([true]);
    expect(store.loading).toBe(false);
  });
});
