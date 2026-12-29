import { getCurrentInstance, onBeforeUnmount, onMounted, ref } from "vue";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { nanoid } from "nanoid";
import { cmd, onListen } from "@/lib/tauri";
import type { CodePulseSnapshot } from "@/types";

export const CODE_PULSE_SNAPSHOT_EVENT = "code-pulse://snapshot";
export const CODE_PULSE_STATE_EVENT = "code-pulse://monitor-state";
/**
 * 后端 open_code_pulse_window 在悬浮窗已存在、被再次点击打开/聚焦时，
 * 定向发给该悬浮窗 label 的事件；避免只依赖 DOM window focus（在 WebView2 / macOS
 * 无边框置顶窗上不一定触发）来恢复监听。
 */
export const CODE_PULSE_OPEN_EVENT = "code-pulse://open-window";

export interface CodePulseMonitorStateEvent {
  projectId: number;
  active: boolean;
  /** 后端在 registry 锁内分配的单调序号；生产必带，旧测试 mock 省略时按兼容策略直接应用。 */
  seq?: number;
}

export interface CodePulseMonitoringInfo {
  active: boolean;
  snapshot: CodePulseSnapshot | null;
  /** 查询快照对应的后端已发起广播高水位 seq：seq <= 该值的事件不新于快照。 */
  seq?: number;
}

export interface CodePulseMonitorDeps {
  subscribe: (projectId: number, subscriber: string) => Promise<CodePulseSnapshot>;
  unsubscribe: (projectId: number, subscriber: string) => Promise<unknown>;
  /** 查询后端真实监听状态与最新快照（只读，不新增订阅）。 */
  queryState: (projectId: number) => Promise<CodePulseMonitoringInfo>;
  /** 用户主动停止全局监听（停止后端会话并广播 active=false）。 */
  stopGlobal: (projectId: number) => Promise<unknown>;
  listenMonitorState: (
    handler: (payload: CodePulseMonitorStateEvent) => void,
  ) => Promise<UnlistenFn>;
  listenSnapshot: (handler: (payload: CodePulseSnapshot) => void) => Promise<UnlistenFn>;
  listenOpenRequest: (
    handler: (payload: { projectId?: number } | undefined) => void,
  ) => Promise<UnlistenFn>;
  listenNativeFocus: (handler: (focused: boolean) => void) => Promise<UnlistenFn>;
  addDomFocusListener: (handler: () => void) => () => void;
}

export interface UseCodePulseMonitorOptions {
  projectId: () => number;
  standalone: () => boolean;
  /** 本实例唯一订阅 id（格式 <windowLabel>:<random>，与后端按窗口前缀清理约定一致） */
  subscriberId?: string;
  sameContent?: (a: CodePulseSnapshot, b: CodePulseSnapshot) => boolean;
  deps?: Partial<CodePulseMonitorDeps>;
}

function defaultDeps(): CodePulseMonitorDeps {
  return {
    subscribe: (projectId, subscriber) =>
      cmd<CodePulseSnapshot>("subscribe_code_pulse", { projectId, subscriber }),
    unsubscribe: (projectId, subscriber) =>
      cmd("unsubscribe_code_pulse", { projectId, subscriber }),
    queryState: (projectId) =>
      cmd<CodePulseMonitoringInfo>("get_code_pulse_monitoring_state", { projectId }),
    stopGlobal: (projectId) => cmd("stop_code_pulse_monitoring", { projectId }),
    listenMonitorState: (handler) =>
      onListen<CodePulseMonitorStateEvent>(CODE_PULSE_STATE_EVENT, (payload) =>
        handler(payload as CodePulseMonitorStateEvent),
      ),
    listenSnapshot: (handler) => onListen<CodePulseSnapshot>(CODE_PULSE_SNAPSHOT_EVENT, handler),
    listenOpenRequest: (handler) =>
      onListen<{ projectId?: number } | undefined>(CODE_PULSE_OPEN_EVENT, (payload) =>
        handler(payload ?? undefined),
      ),
    listenNativeFocus: (handler) =>
      getCurrentWindow().onFocusChanged(({ payload }) => handler(payload)),
    addDomFocusListener: (handler) => {
      if (typeof window === "undefined") {
        return () => {};
      }
      window.addEventListener("focus", handler);
      return () => window.removeEventListener("focus", handler);
    },
  };
}

/**
 * 代码心跳监听订阅生命周期（跨窗口全局状态同步）。
 * - 「是否正在监听 enabled」是同一项目的全局事实，以后端会话与后端广播的
 *   code-pulse://monitor-state 事件为唯一事实源，项目页卡片与浮窗共享同一状态。
 * - 用户主动开启：本实例经单串行循环调用 subscribe（持有本实例 subscriberId），后端广播 active=true，
 *   其它窗口收到后 passive 跟随（enabled=true、消费快照广播，不重复 subscribe）。
 * - 用户主动停止：任一窗口 toggleMonitoring 走 stopGlobal 停掉后端会话并广播 active=false，
 *   所有窗口（无论是否持有订阅）同步变为未监听。
 * - 窗口关闭 dispose：只释放本实例自己的 subscriberId（引用计数退订），不调用 stopGlobal，
 *   只要其它窗口仍在订阅，监听就不会被误杀。
 */
export function useCodePulseMonitor(options: UseCodePulseMonitorOptions) {
  const deps: CodePulseMonitorDeps = { ...defaultDeps(), ...options.deps },
    autoStart = options.standalone(),
    enabled = ref(autoStart),
    snapshot = ref<CodePulseSnapshot | null>(null),
    loading = ref(false),
    errorMessage = ref(""),
    subscriberId =
      options.subscriberId ??
      `${typeof window !== "undefined" ? safeWindowLabel() : "window"}:${nanoid()}`;

  let started = false,
    subscribed = false,
    localSubWant = false,
    disposed = false,
    epoch = 0,
    currentLoop: Promise<void> | null = null;
  const cleanups: (() => void)[] = [];
  // 每个 project 最后应用的单调 seq（含 queryState 基线）：丢弃一切 seq <= 该值的迟到状态事件。
  const lastSeenSeqByProject = new Map<number, number>();

  function lastSeenSeq(projectId: number): number {
    return lastSeenSeqByProject.get(projectId) ?? 0;
  }

  function noteSeq(projectId: number, seq: number | undefined) {
    if (typeof seq === "number" && seq > lastSeenSeq(projectId)) {
      lastSeenSeqByProject.set(projectId, seq);
    }
  }

  /** 带 seq 的事件只有在严格大于已应用基线时才新鲜；无 seq 的旧 mock 事件不做乱序拦截。 */
  function isStaleSeq(projectId: number, seq: number | undefined): boolean {
    return typeof seq === "number" && seq <= lastSeenSeq(projectId);
  }

  function safeWindowLabel(): string {
    try {
      return getCurrentWindow().label;
    } catch {
      return "window";
    }
  }

  function trackUnlisten(promise: Promise<UnlistenFn>) {
    void promise
      .then((unlisten) => {
        if (disposed) {
          void unlisten();
          return;
        }
        cleanups.push(() => {
          void unlisten();
        });
      })
      .catch(() => {
        // 可选事件通道注册失败不阻断通过 subscribe_code_pulse 获取快照的主流程
      });
  }

  /** 串行同步本实例对后端 session 的订阅占用（localSubWant → subscribed），不处理其它窗口的订阅。 */
  async function runSyncLoop() {
    loading.value = true;
    try {
      for (;;) {
        const wantLocal = !disposed && localSubWant && enabled.value;
        if (wantLocal && !subscribed) {
          try {
            const next = await deps.subscribe(options.projectId(), subscriberId);
            subscribed = true;
            if (!disposed && localSubWant && enabled.value) {
              snapshot.value = next;
              errorMessage.value = "";
            }
          } catch (error) {
            subscribed = false;
            if (!disposed && localSubWant && enabled.value) {
              errorMessage.value = String(error instanceof Error ? error.message : error);
              enabled.value = false;
            }
          }
        } else if (!wantLocal && subscribed) {
          subscribed = false;
          try {
            await deps.unsubscribe(options.projectId(), subscriberId);
          } catch {
            // 后端会话已全局停止或窗口已回收时忽略
          }
        } else {
          break;
        }
      }
    } finally {
      loading.value = false;
    }
  }

  function kickSync(): Promise<void> {
    if (!currentLoop) {
      currentLoop = runSyncLoop().finally(() => {
        currentLoop = null;
        const wantLocal = !disposed && localSubWant && enabled.value;
        if (wantLocal !== subscribed) {
          void kickSync();
        }
      });
    }
    return currentLoop;
  }

  function startMonitoring(): Promise<void> {
    epoch++;
    enabled.value = true;
    localSubWant = true;
    return kickSync();
  }

  /** 仅在尚未监听时恢复（悬浮窗再次打开/聚焦）；已在监听时不重复订阅。 */
  function ensureListening() {
    if (disposed || loading.value || enabled.value) {
      return;
    }
    if (!autoStart) {
      return;
    }
    void startMonitoring();
  }

  function toggleMonitoring(): Promise<void> {
    if (!enabled.value) {
      return startMonitoring();
    }
    // 用户主动停止 = 全局停止监听：两端同步关闭，后端会话停止。
    epoch++;
    enabled.value = false;
    errorMessage.value = "";
    localSubWant = false;
    const localDone = kickSync();
    return Promise.all([
      deps.stopGlobal(options.projectId()).catch(() => undefined),
      localDone,
    ]).then(() => {});
  }

  function handleMonitorState(ev: CodePulseMonitorStateEvent) {
    if (disposed || !ev || ev.projectId !== options.projectId()) {
      return;
    }
    // 乱序旧事件（如退订的 active=false 晚于新订阅的 active=true 到达）直接忽略，
    // 不改开关、不清 localSubWant、不触发退订；无 seq 的旧 mock 兼容处理为正常应用。
    if (isStaleSeq(ev.projectId, ev.seq)) {
      return;
    }
    noteSeq(ev.projectId, ev.seq);
    epoch++;
    const wasEnabled = enabled.value;
    enabled.value = ev.active;
    if (ev.active) {
      // 被动跟随窗口不重复 subscribe；若刚从关闭切到开启且尚无快照，补拉一次当前快照。
      if (!wasEnabled && !subscribed) {
        const token = epoch;
        const projectId = options.projectId();
        void deps
          .queryState(projectId)
          .then((info) => {
            if (
              disposed ||
              token !== epoch ||
              !enabled.value ||
              !info.active ||
              (typeof info.seq === "number" && info.seq < lastSeenSeq(projectId))
            ) {
              return;
            }
            if (info.snapshot) {
              snapshot.value = info.snapshot;
            }
          })
          .catch(() => {});
      }
      return;
    }
    // 全局已停止：本地若还持有 subscriberId 记账，串行释放掉（幂等）。
    localSubWant = false;
    void kickSync();
  }

  function handleSnapshot(payload: CodePulseSnapshot) {
    // 全局已开启时所有窗口共享快照；仅在全局未开启时不消费广播
    if (disposed || !enabled.value || payload.projectId !== options.projectId()) {
      return;
    }
    if (snapshot.value && options.sameContent?.(snapshot.value, payload)) {
      return;
    }
    snapshot.value = payload;
  }

  /** 初次挂载对齐后端真实状态：后端已在监听则直接显示监听中并取回当前快照。 */
  function reconcileInitialState() {
    const token = epoch;
    const projectId = options.projectId();
    void deps
      .queryState(projectId)
      .then((info) => {
        if (disposed || token !== epoch) {
          return;
        }
        // 若 query 在途期间已收到更新的 seq 事件，query 快照已过时，不得回退状态或基线。
        if (typeof info.seq === "number" && info.seq < lastSeenSeq(projectId)) {
          return;
        }
        noteSeq(projectId, info.seq);
        epoch++;
        enabled.value = info.active;
        if (info.active && info.snapshot) {
          snapshot.value = info.snapshot;
        }
      })
      .catch(() => {
        // 状态查询失败时保持现有逻辑（standalone 已由 startMonitoring 自动订阅）
      });
  }

  function start() {
    if (started || disposed) {
      return;
    }
    started = true;

    trackUnlisten(deps.listenSnapshot(handleSnapshot));
    trackUnlisten(deps.listenMonitorState(handleMonitorState));
    trackUnlisten(
      deps.listenOpenRequest((payload) => {
        if (payload?.projectId === undefined || payload.projectId === options.projectId()) {
          ensureListening();
        }
      }),
    );
    if (autoStart) {
      trackUnlisten(
        deps.listenNativeFocus((focused) => {
          if (focused) {
            ensureListening();
          }
        }),
      );
      try {
        cleanups.push(deps.addDomFocusListener(ensureListening));
      } catch {
        // DOM 监听注册失败时仍有原生焦点与 open 事件兜底
      }
    }

    // 先订阅监听事件，再对齐后端初始状态；standalone 默认开启立即订阅并广播给其它窗口。
    reconcileInitialState();
    if (enabled.value && autoStart) {
      void startMonitoring();
    }
  }

  function dispose() {
    if (disposed) {
      return;
    }
    disposed = true;
    epoch++;
    localSubWant = false;
    for (const cleanup of cleanups.splice(0)) {
      cleanup();
    }
    // 只退订本实例自己的 subscriberId（引用计数），绝不 stopGlobal 误杀其它窗口仍在用的监听。
    void kickSync();
  }

  if (getCurrentInstance()) {
    onMounted(start);
    onBeforeUnmount(dispose);
  }

  return {
    enabled,
    snapshot,
    loading,
    errorMessage,
    subscriberId,
    start,
    dispose,
    startMonitoring,
    toggleMonitoring,
    ensureListening,
  };
}
