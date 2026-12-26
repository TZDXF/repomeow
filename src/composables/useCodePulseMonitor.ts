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
 * - 悬浮窗再次点击打开（后端定向 open 事件）、原生窗口重新聚焦或 DOM 聚焦时，
 *   若当前未在订阅且未在加载，自动恢复监听（幂等）。
 * - 清理只退订本实例 subscriberId（或后端窗口销毁时按本窗口 label 前缀清理），
 *   后端按订阅集合引用计数，不会误停主窗口 compact 卡片仍在使用的监听会话。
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
    subscriptionGeneration = 0,
    disposed = false;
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

  async function unsubscribeBackend() {
    try {
      await deps.unsubscribe(options.projectId(), subscriberId);
    } catch {
      // 窗口关闭或后端会话已回收时忽略
    }
  }

  async function startMonitoring() {
    const generation = ++subscriptionGeneration;
    enabled.value = true;
    loading.value = true;
    errorMessage.value = "";
    try {
      const next = await deps.subscribe(options.projectId(), subscriberId);
      if (disposed || generation !== subscriptionGeneration) {
        await unsubscribeBackend();
        return;
      }
      snapshot.value = next;
      subscribed = true;
    } catch (error) {
      if (generation === subscriptionGeneration) {
        errorMessage.value = String(error instanceof Error ? error.message : error);
        enabled.value = false;
      }
    } finally {
      if (generation === subscriptionGeneration) {
        loading.value = false;
      }
    }
  }

  /** 仅在尚未订阅且不在订阅中自动开启/恢复，重复触发不会叠加订阅或请求。 */
  function ensureListening() {
    if (disposed || loading.value || subscribed) {
      return;
    }
    if (!autoStart && !enabled.value) {
      return;
    }
    void startMonitoring();
  }

  async function toggleMonitoring() {
    if (enabled.value) {
      subscriptionGeneration++;
      enabled.value = false;
      subscribed = false;
      loading.value = false;
      await unsubscribeBackend();
      return;
    }
    await startMonitoring();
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
    subscriptionGeneration++;
    for (const cleanup of cleanups.splice(0)) {
      cleanup();
    }
    if (subscribed || enabled.value) {
      subscribed = false;
      void unsubscribeBackend();
    }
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
