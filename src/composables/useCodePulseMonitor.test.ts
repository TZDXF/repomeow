import { describe, expect, it, vi } from "vitest";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { CodePulseSnapshot } from "@/types";
import { useCodePulseMonitor, type CodePulseMonitorDeps } from "./useCodePulseMonitor";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn(), onListen: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: vi.fn() }));

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeSnapshot(projectId: number, netLines = 0, updatedAtMs = 1): CodePulseSnapshot {
  return {
    projectId,
    projectName: "demo",
    rootPath: "/tmp/demo",
    updatedAtMs,
    totalLines: 100 + netLines,
    codeFiles: 10,
    netLines,
    sessionAdded: Math.max(netLines, 0),
    sessionRemoved: Math.max(-netLines, 0),
    worktrees: [],
    series: [],
    markers: [],
  };
}

/** 模拟后端按订阅集合引用计数的会话表：所有实例共享同一套模拟后端。 */
function fakeBackend(initialSnapshots: Record<number, CodePulseSnapshot> = {}) {
  const subscribers = new Map<number, Set<string>>();
  const snapshotHandlers = new Set<(payload: CodePulseSnapshot) => void>();
  const openHandlers = new Set<(payload: { projectId?: number } | undefined) => void>();
  const focusHandlers = new Set<(focused: boolean) => void>();
  const unsubscribeCalls: { projectId: number; subscriber: string }[] = [];

  const emitToAll = (payload: CodePulseSnapshot) => {
    for (const handler of snapshotHandlers) {
      handler(payload);
    }
  };

  const deps: CodePulseMonitorDeps = {
    subscribe: vi.fn(async (projectId, subscriber) => {
      let set = subscribers.get(projectId);
      if (!set) {
        set = new Set();
        subscribers.set(projectId, set);
      }
      set.add(subscriber);
      return initialSnapshots[projectId] ?? makeSnapshot(projectId, 0, 100);
    }),
    unsubscribe: vi.fn(async (projectId, subscriber) => {
      unsubscribeCalls.push({ projectId, subscriber });
      subscribers.get(projectId)?.delete(subscriber);
    }),
    listenSnapshot: async (handler) => {
      snapshotHandlers.add(handler);
      return () => {
        snapshotHandlers.delete(handler);
      };
    },
    listenOpenRequest: async (handler) => {
      openHandlers.add(handler);
      return () => {
        openHandlers.delete(handler);
      };
    },
    listenNativeFocus: async (handler) => {
      focusHandlers.add(handler);
      return () => {
        focusHandlers.delete(handler);
      };
    },
    addDomFocusListener: () => () => {},
  };

  return {
    deps,
    subscribers,
    unsubscribeCalls,
    emitToAll,
    fireOpenRequest: (projectId?: number) => {
      for (const handler of openHandlers) {
        handler({ projectId });
      }
    },
    fireNativeFocus: (focused: boolean) => {
      for (const handler of focusHandlers) {
        handler(focused);
      }
    },
  };
}

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe("useCodePulseMonitor", () => {
  it("standalone 悬浮窗启动时立即订阅并展示初始快照，随后收到后端实时推送更新", async () => {
    const backend = fakeBackend({ 42: makeSnapshot(42, 0, 100) });
    const monitor = useCodePulseMonitor({
      projectId: () => 42,
      standalone: () => true,
      subscriberId: "code-pulse-42:float-1",
      deps: backend.deps,
    });

    monitor.start();
    expect(monitor.enabled.value).toBe(true);
    expect(backend.deps.subscribe).toHaveBeenCalledTimes(1);
    expect(backend.deps.subscribe).toHaveBeenCalledWith(42, "code-pulse-42:float-1");

    await flush();
    expect(monitor.loading.value).toBe(false);
    expect(monitor.snapshot.value?.updatedAtMs).toBe(100);

    const next = makeSnapshot(42, 8, 200);
    backend.emitToAll(next);
    expect(monitor.snapshot.value).toEqual(next);

    // 其它项目的快照不会污染本窗口。
    const other = makeSnapshot(99, 5, 300);
    backend.emitToAll(other);
    expect(monitor.snapshot.value).toEqual(next);
  });

  it("compact 卡片未开启监听时不订阅也不消费悬浮窗的广播快照", async () => {
    const backend = fakeBackend({ 7: makeSnapshot(7, 0, 1) });
    const compact = useCodePulseMonitor({
      projectId: () => 7,
      standalone: () => false,
      subscriberId: "main:compact-1",
      deps: backend.deps,
    });
    const floating = useCodePulseMonitor({
      projectId: () => 7,
      standalone: () => true,
      subscriberId: "code-pulse-7:float-1",
      deps: backend.deps,
    });

    compact.start();
    floating.start();
    await flush();

    expect(backend.deps.subscribe).toHaveBeenCalledTimes(1);
    expect(backend.subscribers.get(7)).toEqual(new Set(["code-pulse-7:float-1"]));

    backend.emitToAll(makeSnapshot(7, 3, 2));
    expect(compact.snapshot.value).toBeNull();
    expect(floating.snapshot.value?.netLines).toBe(3);

    // 用户手动在 compact 开启监听后，两个订阅者并存；compact 关闭不影响悬浮窗。
    await compact.toggleMonitoring();
    expect(backend.subscribers.get(7)).toEqual(new Set(["code-pulse-7:float-1", "main:compact-1"]));
    floating.dispose();
    await flush();
    expect(backend.subscribers.get(7)).toEqual(new Set(["main:compact-1"]));

    backend.emitToAll(makeSnapshot(7, 6, 3));
    expect(compact.snapshot.value?.netLines).toBe(6);

    // compact 用户手动暂停后，焦点/恢复信号不会违背用户意图重启监听。
    await compact.toggleMonitoring();
    expect(backend.subscribers.get(7)?.size ?? 0).toBe(0);
    backend.fireNativeFocus(true);
    backend.fireOpenRequest(7);
    await flush();
    expect(backend.deps.subscribe).toHaveBeenCalledTimes(2);
  });

  it("悬浮窗首次订阅失败后，再次点击打开（open 定向事件）或窗口聚焦会自动恢复监听", async () => {
    const backend = fakeBackend({ 5: makeSnapshot(5, 0, 10) });
    let attempts = 0;
    vi.mocked(backend.deps.subscribe).mockImplementation(async (_projectId, subscriber) => {
      attempts++;
      if (attempts === 1) {
        throw new Error("temporary scan failure");
      }
      backend.subscribers.get(5)?.add(subscriber);
      return makeSnapshot(5, 4, 50);
    });

    const monitor = useCodePulseMonitor({
      projectId: () => 5,
      standalone: () => true,
      subscriberId: "code-pulse-5:float-retry",
      deps: backend.deps,
    });
    monitor.start();
    await flush();
    expect(monitor.enabled.value).toBe(false);
    expect(monitor.errorMessage.value).toBe("temporary scan failure");
    expect(monitor.snapshot.value).toBeNull();

    // 模拟用户再次点击卡片上的「悬浮窗」按钮：后端定向发出 open 事件。
    backend.fireOpenRequest(5);
    await flush();
    expect(monitor.enabled.value).toBe(true);
    expect(monitor.errorMessage.value).toBe("");
    expect(monitor.snapshot.value?.netLines).toBe(4);
    expect(backend.deps.subscribe).toHaveBeenCalledTimes(2);

    // 再次聚焦已在监听的窗口不会重复订阅。
    backend.fireNativeFocus(true);
    backend.fireOpenRequest(5);
    await flush();
    expect(backend.deps.subscribe).toHaveBeenCalledTimes(2);
  });

  it("原生窗口失焦到聚焦恢复与 open 事件并发时只恢复一次订阅", async () => {
    const backend = fakeBackend({ 8: makeSnapshot(8) });
    const first = deferred<CodePulseSnapshot>();
    vi.mocked(backend.deps.subscribe).mockReturnValueOnce(first.promise);

    const monitor = useCodePulseMonitor({
      projectId: () => 8,
      standalone: () => true,
      subscriberId: "code-pulse-8:race",
      deps: backend.deps,
    });
    monitor.start();
    expect(monitor.loading.value).toBe(true);

    backend.fireNativeFocus(true);
    backend.fireOpenRequest(8);
    backend.fireOpenRequest(8);
    first.resolve(makeSnapshot(8, 1, 20));
    await flush();

    expect(backend.deps.subscribe).toHaveBeenCalledTimes(1);
    expect(monitor.snapshot.value?.updatedAtMs).toBe(20);
  });

  it("关闭悬浮窗只清理本窗口订阅与事件监听，不干扰主窗口 compact 卡片继续接收更新", async () => {
    const backend = fakeBackend({ 11: makeSnapshot(11, 0, 1) });
    const compact = useCodePulseMonitor({
      projectId: () => 11,
      standalone: () => false,
      subscriberId: "main:card-a",
      deps: backend.deps,
    });
    const floating = useCodePulseMonitor({
      projectId: () => 11,
      standalone: () => true,
      subscriberId: "code-pulse-11:float-a",
      deps: backend.deps,
    });

    compact.start();
    await compact.toggleMonitoring();
    floating.start();
    await flush();

    expect(backend.subscribers.get(11)).toEqual(new Set(["main:card-a", "code-pulse-11:float-a"]));
    backend.emitToAll(makeSnapshot(11, 3, 2));
    expect(floating.snapshot.value?.netLines).toBe(3);
    expect(compact.snapshot.value?.netLines).toBe(3);

    floating.dispose();
    floating.dispose(); // 幂等清理
    await flush();

    expect(backend.subscribers.get(11)).toEqual(new Set(["main:card-a"]));
    expect(backend.unsubscribeCalls).toEqual([
      { projectId: 11, subscriber: "code-pulse-11:float-a" },
    ]);

    const update = makeSnapshot(11, 12, 99);
    backend.emitToAll(update);
    expect(compact.snapshot.value).toEqual(update);
    expect(compact.enabled.value).toBe(true);

    // 监听器的 unlisten 被清理后，悬浮窗实例不再响应推送。
    const late = makeSnapshot(11, 20, 100);
    backend.emitToAll(late);
    expect(compact.snapshot.value).toEqual(late);
    expect(floating.snapshot.value?.netLines).toBe(3);

    compact.dispose();
    await flush();
    expect(backend.subscribers.get(11)?.size ?? 0).toBe(0);
  });

  it("订阅请求尚未返回时组件卸载：迟到的响应立即退订且不更新界面", async () => {
    const pending = deferred<CodePulseSnapshot>();
    const unsubscribe = vi.fn(async () => {});
    const unlistenSnapshot = vi.fn();
    let resolveListen!: (fn: UnlistenFn) => void;
    const listenPromise = new Promise<UnlistenFn>((res) => {
      resolveListen = res;
    });

    const monitor = useCodePulseMonitor({
      projectId: () => 15,
      standalone: () => true,
      subscriberId: "code-pulse-15:early-close",
      deps: {
        subscribe: () => pending.promise,
        unsubscribe,
        listenSnapshot: () => listenPromise,
        listenOpenRequest: async () => async () => {},
        listenNativeFocus: async () => async () => {},
        addDomFocusListener: () => () => {},
      },
    });

    monitor.start();
    monitor.dispose();
    resolveListen(unlistenSnapshot);

    pending.resolve(makeSnapshot(15, 3, 30));
    await flush();

    expect(unlistenSnapshot).toHaveBeenCalledTimes(1);
    expect(monitor.snapshot.value).toBeNull();
    expect(unsubscribe).toHaveBeenCalledWith(15, "code-pulse-15:early-close");
  });

  it("快速连点开始→停止→开始：IPC 严格串行，最终后端订阅与 enabled=true 一致且不会被旧退订杀掉", async () => {
    const backend = fakeBackend({ 21: makeSnapshot(21, 0, 100) }),
      calls: string[] = [],
      first = deferred<CodePulseSnapshot>();
    let callCount = 0;
    vi.mocked(backend.deps.subscribe).mockImplementation(async (_projectId, subscriber) => {
      callCount++;
      const n = callCount;
      const snap = await (n === 1 ? first.promise : Promise.resolve(makeSnapshot(21, 3, 300)));
      calls.push(`subscribe-done-${n}`);
      const set = backend.subscribers.get(21) ?? new Set<string>();
      set.add(subscriber);
      backend.subscribers.set(21, set);
      return snap;
    });
    vi.mocked(backend.deps.unsubscribe).mockImplementation(async (_projectId, subscriber) => {
      calls.push("unsubscribe");
      backend.subscribers.get(21)?.delete(subscriber);
    });

    const monitor = useCodePulseMonitor({
      projectId: () => 21,
      standalone: () => true,
      subscriberId: "code-pulse-21:rapid",
      deps: backend.deps,
    });
    monitor.start();
    expect(monitor.enabled.value).toBe(true);
    // 扫描还在途中就连续点击停止、再开启
    void monitor.toggleMonitoring();
    expect(monitor.enabled.value).toBe(false);
    void monitor.toggleMonitoring();
    expect(monitor.enabled.value).toBe(true);
    // 在第一次 subscribe 未返回前绝不发出并发 unsubscribe
    expect(backend.deps.unsubscribe).not.toHaveBeenCalled();
    expect(backend.deps.subscribe).toHaveBeenCalledTimes(1);

    first.resolve(makeSnapshot(21, 1, 101));
    await flush();

    // 最终期望仍是开启且后端已订阅：直接收敛，不需要多余退订再重订
    expect(calls).toEqual(["subscribe-done-1"]);
    expect(monitor.enabled.value).toBe(true);
    expect(monitor.snapshot.value?.updatedAtMs).toBe(101);
    expect(backend.subscribers.get(21)).toEqual(new Set(["code-pulse-21:rapid"]));
    expect(monitor.loading.value).toBe(false);
    expect(backend.subscribers.get(21)).toEqual(new Set(["code-pulse-21:rapid"]));

    // 再点一次停止：立即显示未开启且后端退订完成
    await monitor.toggleMonitoring();
    expect(monitor.enabled.value).toBe(false);
    expect(backend.subscribers.get(21)?.size ?? 0).toBe(0);

    // 再点一次开启：立即显示开启且后端订阅恢复
    await monitor.toggleMonitoring();
    expect(monitor.enabled.value).toBe(true);
    expect(backend.subscribers.get(21)).toEqual(new Set(["code-pulse-21:rapid"]));
  });
});
