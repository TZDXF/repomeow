import { describe, expect, it, vi } from "vitest";
import { createGitCheckCoordinator, GIT_STATUS_TTL_MS, gitCheckKey } from "./git-check-coordinator";

describe("gitCheckKey", () => {
  it("归一化分隔符与大小写,同一仓库的不同写法共享记录", () => {
    expect(gitCheckKey(String.raw`D:\Code\Repo`)).toBe("d:/code/repo");
    expect(gitCheckKey("D:/Code/Repo/")).toBe("d:/code/repo");
    expect(gitCheckKey("  d:/code/repo  ")).toBe("d:/code/repo");
  });
});

describe("createGitCheckCoordinator", () => {
  it("有效期内的检查可复用,过期后视为需要重查", () => {
    let now = 1_000;
    const coordinator = createGitCheckCoordinator({ now: () => now });
    coordinator.record("D:/repo", { modified: 1 });
    expect(coordinator.fresh(String.raw`D:\repo`)).toBe(true);
    expect(coordinator.cached<{ modified: number }>("d:/repo")).toEqual({ modified: 1 });
    now += GIT_STATUS_TTL_MS - 1;
    expect(coordinator.fresh("D:/repo")).toBe(true);
    now += 1;
    expect(coordinator.fresh("D:/repo")).toBe(false);
    expect(coordinator.cached("D:/repo")).toBeUndefined();
  });

  it("成功的检查写入记录,失败不占用有效期", () => {
    const coordinator = createGitCheckCoordinator({ now: () => 1_000 }),
      pending = Promise.resolve("running"),
      finish = coordinator.begin("d:/repo", pending);
    expect(coordinator.pending("d:/repo")).toBe(pending);
    expect(coordinator.fresh("d:/repo")).toBe(false);
    finish({ ok: false });
    expect(coordinator.pending("d:/repo")).toBeUndefined();
    expect(coordinator.fresh("d:/repo")).toBe(false);

    const finishOk = coordinator.begin("d:/repo", Promise.resolve("ok"));
    finishOk({ ok: true, value: "ok" });
    expect(coordinator.fresh("d:/repo")).toBe(true);
    expect(coordinator.cached("d:/repo")).toBe("ok");
  });

  it("forget 同时清除有效期记录与进行中请求(强制重扫入口使用)", () => {
    const coordinator = createGitCheckCoordinator({ now: () => 1_000 }),
      pending = Promise.resolve("running");
    coordinator.record("D:/repo", "stale");
    coordinator.begin("d:/repo", pending);
    coordinator.forget("D:/repo");
    expect(coordinator.fresh("d:/repo")).toBe(false);
    expect(coordinator.pending("d:/repo")).toBeUndefined();
  });

  it("系统时钟回拨时不冻结记录,按过期处理", () => {
    let now = 10_000;
    const coordinator = createGitCheckCoordinator({ now: () => now });
    coordinator.record("D:/repo", "status");
    now = 9_000;
    expect(coordinator.fresh("D:/repo")).toBe(false);
  });

  it("reset 后旧请求的结束回调不复活已清空的记录(测试隔离)", () => {
    const coordinator = createGitCheckCoordinator({ now: () => 1_000 }),
      finish = coordinator.begin("d:/repo", Promise.resolve("value"));
    coordinator.reset();
    expect(coordinator.fresh("d:/repo")).toBe(false);
    expect(coordinator.pending("d:/repo")).toBeUndefined();
    finish({ ok: true, value: "value" });
    expect(coordinator.fresh("d:/repo")).toBe(false);
  });

  it("被后登记请求取代的旧完成回调不改动记录", () => {
    const coordinator = createGitCheckCoordinator({ now: () => 1_000 }),
      first = coordinator.begin("d:/repo", Promise.resolve(1)),
      second = coordinator.begin("d:/repo", Promise.resolve(2));
    first({ ok: true, value: 1 });
    expect(coordinator.pending("d:/repo")).toBeDefined();
    expect(coordinator.fresh("d:/repo")).toBe(false);
    second({ ok: true, value: 2 });
    expect(coordinator.pending("d:/repo")).toBeUndefined();
    expect(coordinator.cached("d:/repo")).toBe(2);
  });

  it("默认时钟按 Date.now 计算有效期", () => {
    const spy = vi.spyOn(Date, "now").mockReturnValue(1_000);
    try {
      const coordinator = createGitCheckCoordinator();
      coordinator.record("D:/repo", "status");
      expect(coordinator.fresh("D:/repo")).toBe(true);
      spy.mockReturnValue(1_000 + GIT_STATUS_TTL_MS - 1);
      expect(coordinator.fresh("D:/repo")).toBe(true);
      // 恰好到达有效期边界即视为过期,与后端 STATUS_TTL 的 `<` 比较一致
      spy.mockReturnValue(1_000 + GIT_STATUS_TTL_MS);
      expect(coordinator.fresh("D:/repo")).toBe(false);
    } finally {
      spy.mockRestore();
    }
  });
});

describe("Git 检查记录生命周期", () => {
  it("闲置时清除过期路径,保留续期结果并在清空后停止计时", () => {
    vi.useFakeTimers();
    try {
      const coordinator = createGitCheckCoordinator({ ttlMs: 100 }),
        start = Date.now();
      coordinator.record("/old", 1);
      coordinator.record("/repo", 2);
      vi.advanceTimersByTime(50);
      coordinator.record("/repo", 3);
      expect(vi.getTimerCount()).toBe(1);
      vi.advanceTimersByTime(50);
      expect(coordinator.cached("/old", start)).toBeUndefined();
      expect(coordinator.cached("/repo")).toBe(3);
      vi.advanceTimersByTime(50);
      expect(vi.getTimerCount()).toBe(0);
      expect(coordinator.cached("/repo", start + 50)).toBeUndefined();
      coordinator.record("/repo", 4);
      coordinator.forget("/repo");
      expect(vi.getTimerCount()).toBe(0);
      coordinator.record("/repo", 5);
      coordinator.reset();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("结果过期不解除仍在执行的请求", () => {
    vi.useFakeTimers();
    try {
      const coordinator = createGitCheckCoordinator(),
        request = new Promise<void>(() => {});
      coordinator.record("/repo", 1);
      const finish = coordinator.begin("/repo", request);
      vi.advanceTimersByTime(GIT_STATUS_TTL_MS);
      expect(coordinator.fresh("/repo")).toBe(false);
      expect(coordinator.pending("/REPO")).toBe(request);
      finish();
      expect(coordinator.pending("/repo")).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it("遗漏结束回调时释放成功和失败请求,不写入缓存", async () => {
    const coordinator = createGitCheckCoordinator();
    coordinator.begin("/ok", Promise.resolve(1));
    coordinator.begin("/fail", Promise.reject(new Error("failed")));
    await Promise.resolve();
    await Promise.resolve();
    for (const path of ["/ok", "/fail"]) {
      expect(coordinator.pending(path)).toBeUndefined();
      expect(coordinator.fresh(path)).toBe(false);
    }
  });

  it("旧请求自动清理不影响新请求,await 后仍可显式登记成功", async () => {
    const coordinator = createGitCheckCoordinator(),
      request = Promise.resolve(2);
    coordinator.begin("/repo", Promise.resolve(1));
    coordinator.forget("/repo");
    await Promise.resolve();
    const finish = coordinator.begin("/repo", request);
    const value = await request;
    expect(coordinator.pending("/repo")).toBe(request);
    finish({ ok: true, value });
    await Promise.resolve();
    expect(coordinator.cached("/repo")).toBe(2);
    coordinator.reset();
  });
});
