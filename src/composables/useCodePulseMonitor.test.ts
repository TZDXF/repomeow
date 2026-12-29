import { describe, expect, it, vi } from "vitest";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { CodePulseSnapshot } from "@/types";
import {
  useCodePulseMonitor,
  type CodePulseMonitorDeps,
  type CodePulseMonitorStateEvent,
} from "./useCodePulseMonitor";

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

/** 模拟后端按订阅集合引用计数的会话表 + 全局监听状态广播：所有实例共享同一套模拟后端。 */
function fakeBackend(initialSnapshots: Record<number, CodePulseSnapshot> = {}) {
  const subscribers = new Map<number, Set<string>>();
  const snapshotHandlers = new Set<(payload: CodePulseSnapshot) => void>();
  const stateHandlers = new Set<(payload: CodePulseMonitorStateEvent) => void>();
  const openHandlers = new Set<(payload: { projectId?: number } | undefined) => void>();
  const focusHandlers = new Set<(focused: boolean) => void>();
  const unsubscribeCalls: { projectId: number; subscriber: string }[] = [];
  const lastSnapshots = new Map<number, CodePulseSnapshot>();
  let seqCounter = 0;

  const isActive = (projectId: number) => (subscribers.get(projectId)?.size ?? 0) > 0;

  const emitMonitorState = (payload: CodePulseMonitorStateEvent) => {
    if (typeof payload.seq === "number") {
      seqCounter = Math.max(seqCounter, payload.seq);
    }
    for (const handler of [...stateHandlers]) {
      handler(payload);
    }
  };

  const broadcastState = (projectId: number, active: boolean) => {
    emitMonitorState({ projectId, active, seq: ++seqCounter });
  };

  const emitToAll = (payload: CodePulseSnapshot) => {
    lastSnapshots.set(payload.projectId, payload);
    for (const handler of [...snapshotHandlers]) {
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
      const snap =
        lastSnapshots.get(projectId) ??
        initialSnapshots[projectId] ??
        makeSnapshot(projectId, 0, 100);
      lastSnapshots.set(projectId, snap);
      broadcastState(projectId, true);
      return snap;
    }),
    unsubscribe: vi.fn(async (projectId, subscriber) => {
      unsubscribeCalls.push({ projectId, subscriber });
      subscribers.get(projectId)?.delete(subscriber);
      if (!isActive(projectId)) {
        broadcastState(projectId, false);
      }
    }),
    queryState: vi.fn(async (projectId) => {
      const active = isActive(projectId);
      return {
        active,
        snapshot: active
          ? (lastSnapshots.get(projectId) ?? initialSnapshots[projectId] ?? makeSnapshot(projectId))
          : null,
        seq: seqCounter,
      };
    }),
    stopGlobal: vi.fn(async (projectId) => {
      subscribers.set(projectId, new Set());
      broadcastState(projectId, false);
    }),
    listenMonitorState: async (handler) => {
      stateHandlers.add(handler);
      return () => {
        stateHandlers.delete(handler);
      };
    },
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
    emitMonitorState,
    nextSeq: () => ++seqCounter,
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

  it("监听状态在浮窗与项目页卡片间全局同步：开启互相跟随、停止互相关闭、dispose 不误杀另一端", async () => {
    const backend = fakeBackend({ 7: makeSnapshot(7, 0, 1) });
    const card = useCodePulseMonitor({
      projectId: () => 7,
      standalone: () => false,
      subscriberId: "main:card-sync",
      deps: backend.deps,
    });
    const floating = useCodePulseMonitor({
      projectId: () => 7,
      standalone: () => true,
      subscriberId: "code-pulse-7:float-sync",
      deps: backend.deps,
    });
    card.start();
    await flush();
    // 初始全局未开启：卡片显示未开启且不订阅后端
    expect(card.enabled.value).toBe(false);
    expect(backend.deps.subscribe).not.toHaveBeenCalled();

    // 1) 浮窗开启（standalone 自动订阅）→ 卡片同步 enabled=true，且不重复调 subscribe、能消费广播快照
    floating.start();
    await flush();
    expect(floating.enabled.value).toBe(true);
    expect(card.enabled.value).toBe(true);
    expect(
      vi.mocked(backend.deps.subscribe).mock.calls.filter((c) => c[1] === "main:card-sync"),
    ).toHaveLength(0);
    backend.emitToAll(makeSnapshot(7, 3, 2));
    expect(card.snapshot.value?.netLines).toBe(3);
    expect(floating.snapshot.value?.netLines).toBe(3);

    // 2) 卡片点击停止 → 两端同步变未监听，后端会话停止，广播快照不再被消费
    await card.toggleMonitoring();
    await flush();
    expect(card.enabled.value).toBe(false);
    expect(floating.enabled.value).toBe(false);
    expect(backend.subscribers.get(7)?.size ?? 0).toBe(0);
    expect(backend.deps.stopGlobal).toHaveBeenCalledWith(7);
    backend.emitToAll(makeSnapshot(7, 9, 9));
    expect(card.snapshot.value?.netLines).toBe(3);

    // 3) 卡片开启 → 浮窗同步开启；随后 dispose 浮窗只退订浮窗自己，卡片仍在监听
    await card.toggleMonitoring();
    await flush();
    expect(card.enabled.value).toBe(true);
    expect(floating.enabled.value).toBe(true);
    expect(backend.subscribers.get(7)).toEqual(new Set(["main:card-sync"]));

    // 浮窗手动开启本实例订阅后关闭浮窗：只移除浮窗 subscriberId，卡片订阅仍在 → 监听不被误杀
    await floating.startMonitoring();
    expect(backend.subscribers.get(7)?.size).toBe(2);
    floating.dispose();
    await flush();
    expect(backend.subscribers.get(7)).toEqual(new Set(["main:card-sync"]));
    expect(card.enabled.value).toBe(true);
    backend.emitToAll(makeSnapshot(7, 5, 5));
    expect(card.snapshot.value?.netLines).toBe(5);

    // 4) 被动跟随端 dispose 不影响仍在主动订阅的另一端
    const follower = useCodePulseMonitor({
      projectId: () => 7,
      standalone: () => false,
      subscriberId: "main:follower",
      deps: backend.deps,
    });
    follower.start();
    await flush();
    expect(follower.enabled.value).toBe(true); // reconcileInitial 查询到后端已在监听
    expect(follower.snapshot.value?.netLines).toBe(5);
    follower.dispose();
    await flush();
    expect(card.enabled.value).toBe(true);
    expect(backend.subscribers.get(7)).toEqual(new Set(["main:card-sync"]));

    card.dispose();
    await flush();
    expect(backend.subscribers.get(7)?.size ?? 0).toBe(0);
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

  it("乱序事件过滤：先收 seq=12 active=true 再收迟到 seq=10 active=false 时保持开启且不触发退订", async () => {
    const backend = fakeBackend({ 31: makeSnapshot(31, 0, 100) });
    const monitor = useCodePulseMonitor({
      projectId: () => 31,
      standalone: () => true,
      subscriberId: "code-pulse-31:race-filter",
      deps: backend.deps,
    });

    monitor.start();
    await flush();
    expect(monitor.enabled.value).toBe(true);
    expect(backend.subscribers.get(31)).toEqual(new Set(["code-pulse-31:race-filter"]));

    // 模拟线程 A 分配旧 seq=10（active=false 停止）但延迟投递，线程 B 新会话 seq=12 先到达。
    const baselineSeq = backend.nextSeq();
    backend.emitMonitorState({ projectId: 31, active: true, seq: baselineSeq + 2 });
    expect(monitor.enabled.value).toBe(true);

    backend.emitMonitorState({ projectId: 31, active: false, seq: baselineSeq });
    backend.emitMonitorState({ projectId: 31, active: false, seq: baselineSeq + 2 });
    await flush();

    expect(monitor.enabled.value).toBe(true);
    expect(vi.mocked(backend.deps.unsubscribe).mock.calls).toHaveLength(0);
    expect(backend.subscribers.get(31)).toEqual(new Set(["code-pulse-31:race-filter"]));

    // localSubWant 未被旧 false 清掉：迟到的被动 false 不会把本实例从订阅循环踢掉；dispose 才退订。
    monitor.dispose();
    await flush();
    expect(vi.mocked(backend.deps.unsubscribe).mock.calls).toEqual([
      [31, "code-pulse-31:race-filter"],
    ]);
  });

  it("queryState 同步 seq 基线：基线前滞后事件丢弃、基线后事件应用、迟到的旧 query 响应不回退", async () => {
    const queryGate = deferred<{ active: boolean; snapshot: null; seq: number }>();
    let stateHandler: ((payload: CodePulseMonitorStateEvent) => void) | undefined;
    const unsubscribe = vi.fn(async () => {});
    let queryCount = 0;
    const monitor = useCodePulseMonitor({
      projectId: () => 32,
      standalone: () => false,
      subscriberId: "main:card-seq-baseline",
      deps: {
        subscribe: async (_projectId, _subscriber) => makeSnapshot(32, 1, 10),
        unsubscribe,
        queryState: async () => {
          queryCount++;
          return queryCount === 1
            ? queryGate.promise
            : { active: true, snapshot: makeSnapshot(32), seq: 12 };
        },
        stopGlobal: async () => {},
        listenMonitorState: async (handler) => {
          stateHandler = handler;
          return () => {};
        },
        listenSnapshot: async () => () => {},
        listenOpenRequest: async () => () => {},
        listenNativeFocus: async () => () => {},
        addDomFocusListener: () => () => {},
      },
    });

    monitor.start();
    // query 在途（快照 seq=10），期间收到 seq=11 active=true 并应用
    stateHandler?.({ projectId: 32, active: true, seq: 11 });
    expect(monitor.enabled.value).toBe(true);

    // 迟到的 query 响应 seq=10 早于已应用的 seq=11，不得回退 enabled 或覆盖基线
    queryGate.resolve({ active: false, snapshot: null, seq: 10 });
    await flush();
    expect(monitor.enabled.value).toBe(true);

    // seq=10 active=false 及 seq=11 重复事件都被忽略；seq=13 active=false 才正常停止
    stateHandler?.({ projectId: 32, active: false, seq: 10 });
    stateHandler?.({ projectId: 32, active: false, seq: 11 });
    await flush();
    expect(monitor.enabled.value).toBe(true);
    expect(vi.mocked(unsubscribe).mock.calls).toHaveLength(0);

    stateHandler?.({ projectId: 32, active: false, seq: 13 });
    await flush();
    expect(monitor.enabled.value).toBe(false);

    // 无 seq 的旧事件走兼容路径：仍正常应用，且不污染已有的 seq 基线
    stateHandler?.({ projectId: 32, active: true });
    expect(monitor.enabled.value).toBe(true);
    stateHandler?.({ projectId: 32, active: false, seq: 12 });
    expect(monitor.enabled.value).toBe(true);

    monitor.dispose();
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
        queryState: async () => ({ active: false, snapshot: null }),
        stopGlobal: async () => {},
        listenMonitorState: async () => () => {},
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
