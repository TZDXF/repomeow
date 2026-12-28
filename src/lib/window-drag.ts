/**
 * 无边框窗口顶栏拖拽（Pointer Events + 屏幕坐标增量 + setPosition）。
 *
 * 为什么不直接用 Tauri `data-tauri-drag-region` / `startDragging`：
 * - `drag.js` 在 mousedown 当帧就异步发 `plugin:window|start_dragging`：macOS 到达主线程时
 *   `NSApp.currentEvent()` 可能已是 mouseup/其它事件，performWindowDragWithEvent 按错误锚点突跳；
 *   仅点击一下也会进入系统移动循环。
 * - 若同时保留 CSS `app-region: drag`（Windows WebView2 原生标题栏命中），一次 mousedown 会同时
 *   触发 WebView2 系统拖拽与 Tauri `start_dragging`（ReleaseCapture + 再发 WM_NCLBUTTONDOWN），
 *   两个移动循环互相抢鼠标，点击/拖拽都会突跳。
 *
 * 这里只在指针按住超过 {@link WINDOW_DRAG_SLOP_PX} 后才移动窗口，位移始终以「按下时的屏幕坐标」
 * 与「按下时的窗口左上角」为基准计算绝对目标位置（不随窗口移动累积误差），并通过串行 + 合并
 * 在途写保证迟到的 IPC 不会让窗口往回跳。
 */

/** 小于该位移视为点击/手抖，绝不移动窗口（逻辑 px）。 */
export const WINDOW_DRAG_SLOP_PX = 4;

export interface WindowDragDeps {
  /** 窗口左上角物理坐标（Tauri outerPosition 返回 PhysicalPosition）。 */
  outerPosition: () => Promise<{ x: number; y: number }>;
  scaleFactor: () => Promise<number>;
  /** 按逻辑坐标移动窗口左上角。 */
  setPosition: (x: number, y: number) => Promise<unknown> | unknown;
}

export interface WindowDragHost {
  addEventListener: (type: string, listener: (event: PointerEvent) => void) => void;
  removeEventListener: (type: string, listener: (event: PointerEvent) => void) => void;
}

/** 拖拽区内的按钮/交互容器：点击它们不启动窗口拖拽。 */
const NO_DRAG_SELECTOR = [
  "button",
  "a",
  "input",
  "select",
  "textarea",
  "label",
  "summary",
  '[role="button"]',
  '[contenteditable]:not([contenteditable="false"])',
  ".app-no-drag",
  '[data-tauri-drag-region="false"]',
].join(",");

export function isWindowDragExcludedTarget(target: EventTarget | null): boolean {
  if (!target || typeof (target as Element).closest !== "function") {
    return false;
  }
  return (target as Element).closest(NO_DRAG_SELECTOR) !== null;
}

function positiveScale(value: number): number {
  return Number.isFinite(value) && value > 0 ? value : 1;
}

/**
 * 从一次 pointerdown 开始一次潜在窗口拖拽；返回提前结束拖拽的清理函数（组件卸载时调用）。
 * 未超过位移阈值前松手只清理监听，不调用任何 setPosition。
 */
export function startWindowDrag(
  event: PointerEvent,
  deps: WindowDragDeps,
  host: WindowDragHost = window,
): () => void {
  if (event.button !== 0 || isWindowDragExcludedTarget(event.target)) {
    return () => {};
  }

  const startX = event.screenX,
    startY = event.screenY,
    pointerId = event.pointerId,
    source = (event.currentTarget as HTMLElement | null) ?? null;

  event.preventDefault?.();
  try {
    source?.setPointerCapture?.(pointerId);
  } catch {
    // 不支持捕获或指针已释放时仍由 window 级监听收尾
  }

  const originPromise = Promise.all([deps.outerPosition(), deps.scaleFactor()]).then(
    ([pos, factor]) => {
      const scale = positiveScale(factor);
      return { x: pos.x / scale, y: pos.y / scale };
    },
  );
  // 纯点击未进入拖动时 originPromise 仍可能在后台 reject，提前挂一个空 catch 防未处理拒绝。
  void originPromise.catch(() => {});

  let active = true,
    dragging = false,
    flushing = false,
    pendingDelta: { dx: number; dy: number } | null = null,
    lastSent: { x: number; y: number } | null = null;

  const stop = (discardPending = true) => {
    if (!active) {
      return;
    }
    active = false;
    if (discardPending) {
      pendingDelta = null;
    }
    host.removeEventListener("pointermove", onMove);
    host.removeEventListener("pointerup", onEnd);
    host.removeEventListener("pointercancel", onEnd);
    host.removeEventListener("blur", onEnd);
    try {
      if (source?.hasPointerCapture?.(pointerId)) {
        source.releasePointerCapture?.(pointerId);
      }
    } catch {
      // 浏览器/原生层已释放捕获
    }
  };

  async function flush() {
    if (flushing) {
      return;
    }
    flushing = true;
    try {
      const origin = await originPromise;
      while (pendingDelta) {
        const delta = pendingDelta;
        pendingDelta = null;
        const next = { x: origin.x + delta.dx, y: origin.y + delta.dy };
        if (lastSent && lastSent.x === next.x && lastSent.y === next.y) {
          continue;
        }
        lastSent = next;
        try {
          await deps.setPosition(next.x, next.y);
        } catch {
          stop();
          break;
        }
      }
    } catch {
      stop();
    } finally {
      flushing = false;
    }
    if (pendingDelta) {
      void flush();
    }
  }

  function onMove(move: PointerEvent) {
    if (!active || (move.pointerId !== undefined && move.pointerId !== pointerId)) {
      return;
    }
    // 鼠标键已松开（在窗口外松手等）不再跟随。
    if (typeof move.buttons === "number" && (move.buttons & 1) === 0) {
      stop();
      return;
    }
    const dx = move.screenX - startX,
      dy = move.screenY - startY;
    if (!dragging) {
      if (Math.hypot(dx, dy) < WINDOW_DRAG_SLOP_PX) {
        return;
      }
      dragging = true;
    }
    pendingDelta = { dx, dy };
    void flush();
  }

  function onEnd(end: PointerEvent) {
    if (end.pointerId !== undefined && end.pointerId !== pointerId) {
      return;
    }
    // pointerup 把抬手前最后一笔移动写完；cancel/blur 则直接丢弃未落盘位移。
    stop(end.type === "pointercancel" || end.type === "blur");
  }

  host.addEventListener("pointermove", onMove);
  host.addEventListener("pointerup", onEnd);
  host.addEventListener("pointercancel", onEnd);
  host.addEventListener("blur", onEnd);

  return stop;
}
