import { getCurrentInstance, onBeforeUnmount, onMounted, ref } from "vue";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { nanoid } from "nanoid";
import { cmd, onListen } from "@/lib/tauri";
import type { CodePulseSnapshot } from "@/types";

export const CODE_PULSE_SNAPSHOT_EVENT = "code-pulse://snapshot";
/**
 * 后端 open_code_pulse_window 在悬浮窗已存在、被再次点击打开/聚焦时，
 * 定向发给该悬浮窗 label 的事件；避免只依赖 DOM window focus（在 WebView2 / macOS
 * 无边框置顶窗上不一定触发）来恢复监听。
 */
export const CODE_PULSE_OPEN_EVENT = "code-pulse://open-window";

export interface CodePulseMonitorDeps {
  subscribe: (projectId: number, subscriber: string) => Promise<CodePulseSnapshot>;
  unsubscribe: (projectId: number, subscriber: string) => Promise<unknown>;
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
 * 代码心跳监听订阅生命周期。
 * - standalone 打开即自动订阅并监听后端快照事件；compact 默认不自动订阅，
 *   也不再被动接收其它窗口（如悬浮窗）广播的快照而呈现「假监听」状态。
 * - 开关状态采用「期望状态 enabled → 单串行循环同步后端订阅 subscribed」模型：
 *   任意时刻本实例最多只有一个 subscribe/unsubscribe IPC 在途，杜绝快速连点、
 *   焦点恢复与 open 事件并发时乱序到达后端（旧 unsubscribe 杀掉新 subscribe，
 *   或旧 subscribe 迟到后误退订新订阅）导致的「后端在监听但界面显示未开启」或反向失步。
 * - 清理只退订本实例 subscriberId（或后端窗口销毁时按本窗口 label 前缀清理），
 *   后端按订阅集合引用计数，不会误停主窗口 compact 卡片仍在使用的监听会话。
 */
export function useCodePulseMonitor(options: UseCodePulseMonitorOptions) {
  const deps: CodePulseMonitorDeps = { ...defaultDeps(), ...options.deps },
    autoStart = options.standalone(),
    /** 期望/界面展示的监听状态；后端真实订阅状态由 subscribed 跟踪并向它收敛 */
    enabled = ref(autoStart),
    snapshot = ref<CodePulseSnapshot | null>(null),
    loading = ref(false),
    errorMessage = ref(""),
    subscriberId =
      options.subscriberId ??
      `${typeof window !== "undefined" ? safeWindowLabel() : "window"}:${nanoid()}`;

  let started = false,
    subscribed = false,
    disposed = false,
    currentLoop: Promise<void> | null = null;
  const cleanups: (() => void)[] = [];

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

  async function safeUnsubscribe() {
    try {
      await deps.unsubscribe(options.projectId(), subscriberId);
    } catch {
      // 窗口关闭或后端会话已回收时忽略
    }
  }

  async function runSyncLoop() {
    loading.value = true;
    try {
      for (;;) {
        if (disposed) {
          break;
        }
        const want = enabled.value;
        if (want === subscribed) {
          break;
        }
        if (want) {
          try {
            const next = await deps.subscribe(options.projectId(), subscriberId);
            subscribed = true;
            if (!disposed && enabled.value) {
              snapshot.value = next;
              errorMessage.value = "";
            }
          } catch (error) {
            subscribed = false;
            // 仅在当前仍希望开启时判失败回退；若期间用户已切到关闭则继续走关闭分支。
            if (!disposed && enabled.value) {
              errorMessage.value = String(error instanceof Error ? error.message : error);
              enabled.value = false;
            }
          }
        } else {
          await safeUnsubscribe();
          subscribed = false;
        }
      }
      // dispose 发生在 subscribe 在途期间时，等 subscribe 落定后在这里统一补一次退订。
      if (disposed && subscribed) {
        await safeUnsubscribe();
        subscribed = false;
      }
    } finally {
      loading.value = false;
    }
  }

  function kickSync(): Promise<void> {
    if (!currentLoop) {
      currentLoop = runSyncLoop().finally(() => {
        currentLoop = null;
        // 循环收尾的同一拍若又产生了未同步的目标状态（极端边界），立即再追一轮。
        if (!disposed && enabled.value !== subscribed) {
          void kickSync();
        }
      });
    }
    return currentLoop;
  }

  function startMonitoring() {
    enabled.value = true;
    return kickSync();
  }

  /** 仅在尚未订阅且不在同步中时恢复；autoStart 悬浮窗被重新打开/聚焦且未开启时恢复监听。 */
  function ensureListening() {
    if (disposed || loading.value || subscribed) {
      return;
    }
    if (!autoStart && !enabled.value) {
      return;
    }
    enabled.value = true;
    void kickSync();
  }

  function toggleMonitoring(): Promise<void> {
    enabled.value = !enabled.value;
    if (!enabled.value) {
      errorMessage.value = "";
    }
    return kickSync();
  }

  function handleSnapshot(payload: CodePulseSnapshot) {
    // 未开启监听的卡片（如主窗口 compact 卡片）不消费其它窗口订阅产生的广播
    if (disposed || !enabled.value || payload.projectId !== options.projectId()) {
      return;
    }
    if (snapshot.value && options.sameContent?.(snapshot.value, payload)) {
      return;
    }
    snapshot.value = payload;
  }

  function start() {
    if (started || disposed) {
      return;
    }
    started = true;

    trackUnlisten(deps.listenSnapshot(handleSnapshot));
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

    // 打开悬浮窗立即开始监听，不等待窗口置顶状态查询。
    if (enabled.value) {
      void startMonitoring();
    }
  }

  function dispose() {
    if (disposed) {
      return;
    }
    disposed = true;
    for (const cleanup of cleanups.splice(0)) {
      cleanup();
    }
    // 复用同一个串行循环收尾退订，绝不另发并发 unsubscribe 与在途 subscribe 乱序竞争。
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
