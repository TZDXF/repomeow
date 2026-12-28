import { describe, expect, it, vi } from "vitest";
import { WINDOW_DRAG_SLOP_PX, isWindowDragExcludedTarget, startWindowDrag } from "./window-drag";

function makeHost() {
  const listeners = new Map<string, Set<(event: PointerEvent) => void>>();
  return {
    addEventListener(type: string, fn: (event: PointerEvent) => void) {
      let set = listeners.get(type);
      if (!set) {
        set = new Set();
        listeners.set(type, set);
      }
      set.add(fn);
    },
    removeEventListener(type: string, fn: (event: PointerEvent) => void) {
      listeners.get(type)?.delete(fn);
    },
    emit(type: string, event: Partial<PointerEvent>) {
      for (const fn of [...(listeners.get(type) ?? [])]) {
        fn(event as PointerEvent);
      }
    },
    count(type: string) {
      return listeners.get(type)?.size ?? 0;
    },
  };
}

function downEvent(overrides: Partial<PointerEvent> = {}): PointerEvent {
  return {
    button: 0,
    pointerId: 7,
    screenX: 300,
    screenY: 150,
    target: null,
    preventDefault: vi.fn(),
    ...overrides,
  } as unknown as PointerEvent;
}

const flush = async () => {
  for (let i = 0; i < 6; i++) {
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
};

describe("无边框窗口 pointer 拖拽", () => {
  it("单纯点击拖拽区（未拖动或小于阈值抖动）不移动窗口、不调用 setPosition", async () => {
    const host = makeHost(),
      setPosition = vi.fn(async () => {}),
      deps = {
        outerPosition: vi.fn(async () => ({ x: 200, y: 100 })),
        scaleFactor: vi.fn(async () => 2),
        setPosition,
      };

    startWindowDrag(downEvent(), deps, host);
    await flush();
    host.emit("pointerup", { pointerId: 7 });
    await flush();
    expect(setPosition).not.toHaveBeenCalled();
    expect(host.count("pointermove")).toBe(0);

    // 3px 手抖仍在阈值内也不移动
    startWindowDrag(downEvent({ screenX: 300, screenY: 150 }), deps, host);
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 303, screenY: 151 });
    host.emit("pointerup", { pointerId: 7 });
    await flush();
    expect(setPosition).not.toHaveBeenCalled();
    expect(WINDOW_DRAG_SLOP_PX).toBe(4);
  });

  it("按住拖动按按下点屏幕位移平滑跟随（物理 outerPosition 按 scaleFactor 折算）", async () => {
    const host = makeHost(),
      calls: [number, number][] = [],
      deps = {
        outerPosition: vi.fn(async () => ({ x: 200, y: 100 })),
        scaleFactor: vi.fn(async () => 2),
        setPosition: vi.fn(async (x: number, y: number) => {
          calls.push([x, y]);
        }),
      };

    startWindowDrag(downEvent(), deps, host);
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 350, screenY: 130 });
    await flush();
    // origin 逻辑 = (100, 50)，屏幕增量 = (+50, -20) => (150, 30)
    expect(calls).toEqual([[150, 30]]);

    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 360, screenY: 125 });
    host.emit("pointerup", { pointerId: 7 });
    await flush();
    expect(calls[calls.length - 1]).toEqual([160, 25]);
    expect(deps.outerPosition).toHaveBeenCalledTimes(1);
  });

  it("在途 setPosition 未完成时合并后续移动，只写最新绝对位置不回跳", async () => {
    const host = makeHost(),
      resolvers: (() => void)[] = [],
      positions: [number, number][] = [],
      deps = {
        outerPosition: vi.fn(async () => ({ x: 100, y: 100 })),
        scaleFactor: vi.fn(async () => 1),
        setPosition: vi.fn((x: number, y: number) => {
          positions.push([x, y]);
          return new Promise<void>((resolve) => resolvers.push(resolve));
        }),
      };

    startWindowDrag(downEvent({ screenX: 0, screenY: 0 }), deps, host);
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 20, screenY: 0 });
    await flush();
    expect(positions).toEqual([[120, 100]]);

    // 第一条还在写：连发 3 条移动不应并发发起，而是合并成最后一次目标
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 30, screenY: 5 });
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 45, screenY: 10 });
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 50, screenY: 12 });
    await flush();
    expect(positions).toEqual([[120, 100]]);

    resolvers.shift()?.();
    await flush();
    expect(positions).toEqual([
      [120, 100],
      [150, 112],
    ]);
    resolvers.shift()?.();
    await flush();
  });

  it("按钮与 no-drag 区域不触发拖拽，非左键也不触发", async () => {
    const host = makeHost(),
      setPosition = vi.fn(async () => {}),
      deps = {
        outerPosition: vi.fn(async () => ({ x: 0, y: 0 })),
        scaleFactor: vi.fn(async () => 1),
        setPosition,
      };
    const buttonTarget = { closest: () => ({ tagName: "BUTTON" }) } as unknown as EventTarget;
    expect(isWindowDragExcludedTarget(buttonTarget)).toBe(true);

    const onBtn = downEvent({ target: buttonTarget });
    startWindowDrag(onBtn, deps, host);
    expect(onBtn.preventDefault).not.toHaveBeenCalled();
    expect(host.count("pointermove")).toBe(0);

    startWindowDrag(downEvent({ button: 2 }), deps, host);
    expect(host.count("pointermove")).toBe(0);

    // 非拖拽目标上按下后按钮松开(buttons=0)与 pointercancel 都停止监听
    startWindowDrag(downEvent(), deps, host);
    host.emit("pointermove", { pointerId: 7, buttons: 0, screenX: 320, screenY: 170 });
    host.emit("pointermove", { pointerId: 7, buttons: 1, screenX: 330, screenY: 180 });
    host.emit("pointercancel", { pointerId: 7 });
    await flush();
    expect(setPosition).not.toHaveBeenCalled();
    expect(host.count("pointermove")).toBe(0);
  });
});
