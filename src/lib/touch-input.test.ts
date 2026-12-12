import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  installTouchInput,
  isDragRegion,
  isTauriDragStart,
  type TouchInputHost,
  type TouchWindow,
} from "./touch-input";

beforeEach(() => vi.stubGlobal("HTMLElement", FakeElement));

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** drag.js 只看 tagName / role / tabindex / contenteditable 与拖拽区域标记,用最小桩按这些字段建模 */
class FakeElement {
  readonly tagName: string;
  private readonly attrs: Record<string, string>;

  constructor(tagName: string, attrs: Record<string, string> = {}) {
    this.tagName = tagName;
    this.attrs = attrs;
  }

  hasAttribute(name: string): boolean {
    return name in this.attrs;
  }

  getAttribute(name: string): string | null {
    return this.attrs[name] ?? null;
  }
}

/** 标题栏的拖拽区域:tab 条自身与标题栏根节点(事件路径由内到外);content 是普通内容区 */
const strip = new FakeElement("DIV", { "data-tauri-drag-region": "" }),
  root = new FakeElement("DIV", { "data-tauri-drag-region": "" }),
  content = new FakeElement("DIV");

type Init = Record<string, unknown>;

const at = (x: number, y: number): Init => ({ clientX: x, clientY: y });

/** pointer 事件:pointerType 如实给出(真实触摸/鼠标),或像 macOS 27 那样把手指也标成 mouse;不另给屏幕坐标时 screen 等于 client */
function pointer(type: string, pointerType: string, init: Init = {}) {
  return Object.assign(new Event(type, { cancelable: true }), {
    pointerType,
    pointerId: 1,
    button: 0,
    screenX: init.clientX ?? 0,
    screenY: init.clientY ?? 0,
    composedPath: () => [] as FakeElement[],
    ...init,
  });
}

function mouse(type: string, init: Init = {}, path: FakeElement[] = []) {
  return Object.assign(new Event(type, { cancelable: true }), {
    button: 0,
    detail: 1,
    screenX: init.clientX ?? 0,
    screenY: init.clientY ?? 0,
    composedPath: () => path,
    ...init,
  });
}

/** 触摸滑动被模拟出的 wheel 事件:像素位移,落在拖拽区域上;屏幕坐标 = 窗口内坐标 + 窗口在屏幕上的位置 */
const WINDOW_ON_SCREEN = { x: 1000, y: 500 };

function wheel(init: Init, path: FakeElement[] = [strip, root]) {
  return Object.assign(new Event("wheel", { cancelable: true }), {
    deltaMode: 0,
    ctrlKey: false,
    screenX: Number(init.clientX ?? 0) + WINDOW_ON_SCREEN.x,
    screenY: Number(init.clientY ?? 0) + WINDOW_ON_SCREEN.y,
    composedPath: () => path,
    ...init,
  });
}

/** 在窗口上派发一次 mousedown(事件从 path 冒泡而来);返回它是否被放行(没有调用 stopPropagation) */
function mouseDown(target: EventTarget, path: FakeElement[] = [strip, root]) {
  const event = mouse("mousedown", {}, path),
    stop = vi.spyOn(event, "stopPropagation");
  target.dispatchEvent(event);
  return stop.mock.calls.length === 0;
}

describe("isDragRegion", () => {
  /** isDragRegion 只读 tagName / attribute,桩元素按 EventTarget 传入 */
  const inPath = (els: FakeElement[]) => isDragRegion(els as unknown as EventTarget[]);

  it("matches a direct press on a bare drag region", () => {
    expect(inPath([strip, root])).toBe(true);
    expect(inPath([root])).toBe(true);
    expect(inPath([])).toBe(false);
  });

  it("ignores presses on a non-clickable child of a bare region", () => {
    // 无值标记只对「直接点在自身」生效,点在子元素上要继续向上找
    const gap = new FakeElement("DIV");
    expect(inPath([gap, strip, root])).toBe(false);
    // "false" 把整条路径截断;deep 则整棵子树可拖
    const off = new FakeElement("DIV", { "data-tauri-drag-region": "false" }),
      deep = new FakeElement("DIV", { "data-tauri-drag-region": "deep" });
    expect(inPath([gap, off, strip])).toBe(false);
    expect(inPath([gap, deep])).toBe(true);
  });

  it("lets clickable elements block dragging unless they carry the marker themselves", () => {
    for (const el of [
      new FakeElement("BUTTON"),
      new FakeElement("DIV", { tabindex: "0" }),
      new FakeElement("DIV", { role: "menuitem" }),
      new FakeElement("DIV", { contenteditable: "true" }),
    ]) {
      expect(inPath([el, strip, root]), `${el.getAttribute("role") ?? el.tagName}`).toBe(false);
    }
    // 自身带标记的可点击元素按拖拽区域处理(与 drag.js 一致)
    const markedTab = new FakeElement("DIV", { role: "tab", "data-tauri-drag-region": "" });
    expect(inPath([markedTab])).toBe(true);
    // tabindex="-1" 与 contenteditable="false" 不算可点击:不阻断 deep 区域
    const deep = new FakeElement("DIV", { "data-tauri-drag-region": "deep" });
    const notClickable: Record<string, string>[] = [
      { tabindex: "-1" },
      { contenteditable: "false" },
    ];
    for (const attrs of notClickable) {
      expect(inPath([new FakeElement("DIV", attrs), deep])).toBe(true);
    }
  });
});

describe("isTauriDragStart", () => {
  const press = (path: FakeElement[], init: Init = {}) =>
    isTauriDragStart({
      button: 0,
      detail: 1,
      composedPath: () => path as unknown as EventTarget[],
      ...init,
    });

  it("follows drag.js: primary button, single or double click, on a drag region", () => {
    expect(press([strip, root])).toBe(true);
    expect(press([strip, root], { detail: 2 })).toBe(true);
    expect(press([strip, root], { detail: 0 })).toBe(false);
    expect(press([strip, root], { detail: 3 })).toBe(false);
    expect(press([strip, root], { button: 2 })).toBe(false);
    expect(press([content])).toBe(false);
  });
});

describe("installTouchInput", () => {
  /** window 的替身:事件派发到 target,标记写到 dataset(即 <html> 的 dataset);win 为拖窗能力的桩 */
  function setup(anyHover = "hover", win?: TouchWindow) {
    const dataset: Record<string, string> = {},
      target = Object.assign(new EventTarget(), {
        matchMedia: () => ({ matches: anyHover === "none" }),
      }),
      dispatch = (event: Event) => target.dispatchEvent(event),
      uninstall = installTouchInput(
        target as unknown as TouchInputHost,
        { dataset },
        { window: win },
      );
    return { dataset, target, dispatch, uninstall };
  }

  /** 拖窗能力的桩:窗口左上角起初在 (100, 50),1 CSS px = 1 pt;记住移动后的位置 */
  function fakeWindow() {
    let position = { x: 100, y: 50 };
    return {
      origin: vi.fn<TouchWindow["origin"]>(async () => ({ ...position, pointsPerCssPixel: 1 })),
      setPosition: vi.fn<TouchWindow["setPosition"]>(async (x, y) => {
        position = { x, y };
      }),
      /** 窗口此刻的位置:按真机的行为回放时,事件的窗口内坐标要按它现算 */
      get position() {
        return position;
      },
    };
  }

  /** macOS 27 的触摸落指:pointerdown 标成 mouse,位置在 (300, 200) —— 不在系统指针处 */
  function touchDown(
    dispatch: (event: Event) => boolean,
    path: FakeElement[] = [],
    at_ = at(300, 200),
  ) {
    dispatch(pointer("pointerdown", "mouse", { ...at_, composedPath: () => path }));
    dispatch(pointer("pointerup", "mouse", at_));
  }

  it("marks touch input and returns to mouse only when the mouse actually moves", async () => {
    vi.useFakeTimers();
    const { dataset, dispatch } = setup();
    expect(dataset.pointer).toBeUndefined();

    dispatch(pointer("pointerdown", "touch"));
    expect(dataset.pointer).toBe("touch");
    dispatch(pointer("pointerup", "touch"));
    // 抬指后仍是触摸输入方式:没有鼠标事件就不该退出
    expect(dataset.pointer).toBe("touch");
    dispatch(pointer("pointermove", "pen"));
    expect(dataset.pointer).toBe("touch");

    await vi.advanceTimersByTimeAsync(600);
    dispatch(pointer("pointermove", "mouse"));
    expect(dataset.pointer).toBeUndefined();
    dispatch(pointer("pointerdown", "mouse"));
    expect(dataset.pointer).toBeUndefined();
  });

  it("starts in touch mode on devices without any hover-capable pointer", () => {
    expect(setup("none").dataset.pointer).toBe("touch");
  });

  it("treats a press away from the mouse pointer as touch, like macOS does for finger taps", async () => {
    vi.useFakeTimers();
    const { dataset, dispatch } = setup();
    // 鼠标最后出现在左上角
    dispatch(pointer("pointermove", "mouse", at(10, 10)));
    expect(dataset.pointer).toBeUndefined();

    // macOS 27:手指落下的 pointerdown 也标成 mouse,但系统指针没有移动到这里
    dispatch(pointer("pointerdown", "mouse", at(300, 200)));
    expect(dataset.pointer).toBe("touch");
    // 轻点抬指后补发的 mousemove / mousedown 不代表鼠标动了
    dispatch(pointer("pointerup", "mouse", at(300, 200)));
    dispatch(mouse("mousemove", at(300, 200)));
    dispatch(mouse("mousedown", at(300, 200)));
    expect(dataset.pointer).toBe("touch");

    // 宽限期过后,鼠标真的动了才回到鼠标
    await vi.advanceTimersByTimeAsync(600);
    dispatch(pointer("pointermove", "mouse", at(320, 210)));
    expect(dataset.pointer).toBeUndefined();
  });

  it("leaves a real mouse press alone", () => {
    const { dataset, dispatch, target } = setup();
    // 真实鼠标:指针先移到目标上再按下
    dispatch(pointer("pointermove", "mouse", at(300, 200)));
    dispatch(pointer("pointerdown", "mouse", at(301, 199)));
    expect(dataset.pointer).toBeUndefined();
    // 照常冒泡到 document 上的 drag.js
    expect(mouseDown(target)).toBe(true);
  });

  it("blocks the mousedown synthesized after a touch tap on drag regions", () => {
    const { dataset, dispatch, target } = setup();
    touchDown(dispatch, [strip, root]);
    // 抬指后补发的 mousedown:截断;触摸序列里的每一个都拦
    expect(mouseDown(target)).toBe(false);
    expect(mouseDown(target)).toBe(false);
    expect(dataset.pointer).toBe("touch");
  });

  it("lets the second click of a double-tap through so the title bar still zooms", () => {
    const { dispatch, target } = setup();
    // drag.js 在 macOS 上只对双击的 mouseup 调 internal_toggle_maximize:拦住它会连最大化一起拦掉
    touchDown(dispatch, [strip, root]);
    expect(mouseDown(target)).toBe(false);
    touchDown(dispatch, [strip, root]);
    const second = mouse("mousedown", { detail: 2 }, [strip, root]),
      stop = vi.spyOn(second, "stopPropagation");
    target.dispatchEvent(second);
    expect(stop).not.toHaveBeenCalled();
  });

  it("does not block the synthesized mousedown outside drag regions", () => {
    const { dispatch, target } = setup();
    const tab = new FakeElement("DIV", { role: "tab", tabindex: "0" });
    touchDown(dispatch, [tab, strip, root]);
    expect(mouseDown(target, [tab, strip, root])).toBe(true);
    expect(mouseDown(target)).toBe(true);
  });

  it("ends the touch gesture by itself if the pointer never lifts", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dataset, dispatch } = setup("hover", win);
    dispatch(pointer("pointerdown", "touch", { composedPath: () => [strip, root] }));
    await vi.advanceTimersByTimeAsync(30_000);
    expect(dataset.pointer).toBe("touch");
    await vi.advanceTimersByTimeAsync(600);
    dispatch(pointer("pointermove", "mouse"));
    expect(dataset.pointer).toBeUndefined();
    // 手势已经结束:之后的 wheel 不会再被当成这次触摸的滑动
    expect(dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: -12 }))).toBe(true);
    expect(win.setPosition).not.toHaveBeenCalled();
  });

  /** 一次完整的手势:在标题栏上落指 → 滑动被移交给 wheel(两条) */
  function dispatchWheel(dispatch: (event: Event) => boolean) {
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(320, 240), deltaX: 0, deltaY: -12 }));
  }

  it("drags the window with a touch swipe over a drag region", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dataset, dispatch } = setup("hover", win);
    dispatch(pointer("pointermove", "mouse", at(10, 10)));
    touchDown(dispatch, [strip, root]);
    expect(dataset.pointer).toBe("touch");

    // 滑动被移交给 wheel:坐标跟手,位移 ≈ 手指位移取反
    expect(dispatch(wheel({ ...at(300, 200), deltaX: -5, deltaY: -3 }))).toBe(false);
    dispatch(wheel({ ...at(305, 203), deltaX: -5, deltaY: -3 }));
    dispatch(wheel({ ...at(311, 210), deltaX: -6, deltaY: -7 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.origin).toHaveBeenCalledTimes(1);
    expect(win.setPosition).toHaveBeenLastCalledWith(100 + 11, 50 + 10);
  });

  it("drags from anywhere in the title bar, tabs included", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    // drag.js 的规则里 tab 是可点击元素,不算拖拽区域;触摸滑动不受这条限制
    const tab = new FakeElement("DIV", { role: "tab", tabindex: "0" });
    touchDown(dispatch, [tab, strip, root]);
    expect(dispatch(wheel({ ...at(305, 203), deltaX: -9, deltaY: -4 }))).toBe(false);
    dispatch(wheel({ ...at(311, 210), deltaX: -6, deltaY: -7 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(111, 60);
  });

  it("keeps dragging after the finger moves on, even off the title bar", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    touchDown(dispatch, [strip, root]);
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    expect(dispatch(wheel({ ...at(310, 210), deltaX: -10, deltaY: -10 }, [content]))).toBe(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 60);
  });

  it("ignores a swipe that starts outside the title bar, even when it crosses into it", () => {
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    touchDown(dispatch, [content]);
    expect(dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 12 }))).toBe(true);
    expect(win.setPosition).not.toHaveBeenCalled();
    expect(win.origin).not.toHaveBeenCalled();
  });

  it("ignores the jitter of a tap on the title bar", () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    dispatch(
      pointer("pointerdown", "mouse", { ...at(300, 200), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(303, 202), buttons: 1 }));
    dispatch(pointer("pointerup", "mouse", at(303, 202)));
    expect(win.origin).not.toHaveBeenCalled();
    expect(win.setPosition).not.toHaveBeenCalled();
  });

  it("follows the finger through pointer events when the swipe is not handed over to wheel", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    dispatch(
      pointer("pointerdown", "mouse", { ...at(300, 200), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(330, 220), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(130, 70);

    // 窗口已经跟着走了 (30, 20):同一个屏幕位置报出来的坐标相对窗口偏移了同样的距离,
    // 手指继续走到 (350, 230) 时报出来的是 (320, 210)
    dispatch(pointer("pointermove", "mouse", { ...at(320, 210), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(150, 80);
    dispatch(pointer("pointerup", "mouse", at(320, 210)));
  });

  it("does not compensate coordinates for a window move that has not landed yet", async () => {
    vi.useFakeTimers();
    const win = fakeWindow();
    let land: (() => void) | undefined;
    win.setPosition.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          land = resolve;
        }),
    );
    const { dispatch } = setup("hover", win);
    dispatch(
      pointer("pointerdown", "mouse", { ...at(300, 200), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(330, 220), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    // 第一次移动还在途:窗口没动,坐标也没偏移,不能提前补
    dispatch(pointer("pointermove", "mouse", { ...at(340, 225), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenCalledTimes(1);
    land?.();
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(140, 75);
  });

  it("aligns to the finger position when wheel events take over", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    dispatch(
      pointer("pointerdown", "mouse", { ...at(300, 200), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(310, 202), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 52);
    dispatch(pointer("pointercancel", "mouse", at(310, 202)));

    // 首条 wheel 按坐标对齐(吃掉移交前的误差),不吃它自己的位移:手指走到 (315, 203),
    // 窗口已经动了 (10, 2),所以报出来的坐标是 (305, 201);之后按手指在屏幕上的位置走
    dispatch(wheel({ ...at(305, 201), deltaX: -50, deltaY: -50 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(115, 53);
    dispatch(wheel({ ...at(310, 203), deltaX: -5, deltaY: -2 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(120, 55);
  });

  it("does not feed the window's own motion back into the swipe (real device log)", async () => {
    vi.useFakeTimers();
    const win = fakeWindow();
    win.origin.mockResolvedValue({ x: 1302, y: 1549, pointsPerCssPixel: 1 });
    const { dispatch } = setup("hover", win);
    // 真机日志的开头:手指从屏幕 (1827, 1568.5) 落在标题栏上,滑到 (1813, 1563.5) 时移交 wheel,
    // 之后平稳地向左下移动。系统派发的 wheel 按手指此刻在窗口里的位置定位——窗口跟着手指走之后,
    // 窗口自己的移动也算在里面(实测),于是 wheel 自带的位移逐条正负交替
    dispatch(
      pointer("pointerdown", "mouse", { ...at(525, 19.5), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(511, 14.5), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.position).toEqual({ x: 1288, y: 1544 });
    dispatch(pointer("pointercancel", "mouse", at(511, 14.5)));

    const finger = [
      [1813, 1563],
      [1781, 1575],
      [1774, 1578],
      [1760, 1582],
      [1745, 1587],
      [1738, 1589],
      [1722, 1593],
      [1713, 1594],
      [1696, 1597],
      [1680, 1599],
      [1671, 1600],
      [1656, 1601],
    ];
    let last = { x: 511, y: 14.5 };
    for (const [sx, sy] of finger) {
      const client = { x: sx - win.position.x, y: sy - win.position.y },
        event = wheel({
          clientX: client.x,
          clientY: client.y,
          screenX: sx,
          screenY: sy,
          deltaX: -(client.x - last.x),
          deltaY: -(client.y - last.y),
        });
      expect(dispatch(event)).toBe(false);
      await vi.advanceTimersByTimeAsync(0);
      last = client;
    }

    // 窗口跟着手指平稳走到位:没有来回跳(横向只减不增),也没有越拖越偏
    const xs = win.setPosition.mock.calls.map(([x]) => x);
    expect(xs).toEqual([...xs].sort((a, b) => b - a));
    expect(win.setPosition).toHaveBeenLastCalledWith(1302 + 1656 - 1827, 1549 + 1601 - 1568.5);

    // 日志的后半段:手指停住不动,事件照常每 16ms 来一条,且带着固定不为零的位移 (3, -1)
    // (真机上这时窗口一路自己跑出去一千多像素)
    for (let i = 0; i < 40; i++) {
      dispatch(
        wheel({
          clientX: last.x,
          clientY: last.y,
          screenX: 1656,
          screenY: 1601,
          deltaX: 3,
          deltaY: -1,
        }),
      );
      await vi.advanceTimersByTimeAsync(0);
    }
    expect(win.position).toEqual({ x: 1131, y: 1581.5 });
    expect(win.setPosition).toHaveBeenLastCalledWith(1131, 1581.5);
  });

  it("keeps the mouse pointer location in step with the moved window", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    dispatch(pointer("pointermove", "mouse", at(10, 10)));
    touchDown(dispatch, [strip, root]);
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(310, 210), deltaX: -10, deltaY: -10 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 60);
    await vi.advanceTimersByTimeAsync(300);

    // 鼠标在屏幕上没动,窗口移动了 10×10,它在页面里的位置反向偏移同样的距离:
    // 这时用触控板滚动,不能被当成手指
    touchDown(dispatch, [strip, root], at(500, 400));
    expect(dispatch(wheel({ ...at(0, 0), deltaX: 3, deltaY: 0 }))).toBe(true);
    expect(win.setPosition).toHaveBeenCalledTimes(1);
    // 手指的位置照常拖
    dispatch(wheel({ ...at(500, 400), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(503, 400), deltaX: -3, deltaY: 0 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(113, 60);
  });

  it("applies the page scale when shifting the mouse pointer location", async () => {
    vi.useFakeTimers();
    const win = fakeWindow();
    // 1 CSS px = 0.5 pt:10 pt 的位移对应 20 CSS px
    win.origin.mockResolvedValue({ x: 100, y: 50, pointsPerCssPixel: 0.5 });
    const { dispatch } = setup("hover", win);
    dispatch(pointer("pointermove", "mouse", at(10, 10)));
    dispatch(
      pointer("pointerdown", "mouse", { ...at(300, 200), composedPath: () => [strip, root] }),
    );
    // 落指后的 pointermove 按 CSS px 记,折算成 pt 写到窗口上
    dispatch(pointer("pointermove", "mouse", { ...at(320, 220), buttons: 1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 60);
    dispatch(pointer("pointerup", "mouse", at(320, 220)));
    await vi.advanceTimersByTimeAsync(300);
    touchDown(dispatch, [strip, root], at(500, 400));
    expect(dispatch(wheel({ ...at(-10, -10), deltaX: 3, deltaY: 0 }))).toBe(true);
  });

  it("treats each touch press as a new gesture and never drags on wheel events alone", async () => {
    vi.useFakeTimers();
    const win = fakeWindow();
    win.origin
      .mockResolvedValueOnce({ x: 100, y: 50, pointsPerCssPixel: 1 })
      .mockResolvedValue({ x: 60, y: 40, pointsPerCssPixel: 1 });
    const { dispatch } = setup("hover", win);
    touchDown(dispatch, [strip, root]);
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(340, 210), deltaX: -40, deltaY: -10 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenNthCalledWith(1, 140, 60);

    // 手势结束后,没有新的落指,wheel 不再是拖窗口(鼠标/触控板滚动)
    await vi.advanceTimersByTimeAsync(1500);
    expect(dispatch(wheel({ ...at(350, 210), deltaX: -10, deltaY: 0 }))).toBe(true);
    expect(win.origin).toHaveBeenCalledTimes(1);

    // 新的一次触摸:重新读窗口位置
    touchDown(dispatch, [strip, root]);
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(302, 201), deltaX: -2, deltaY: -1 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.origin).toHaveBeenCalledTimes(2);
    expect(win.setPosition).toHaveBeenLastCalledWith(62, 41);
  });

  /** 一次已经滑起来的触摸:落指、移交 wheel、窗口跟着走到 (110, 60) */
  function startSwipe(dispatch: (event: Event) => boolean) {
    dispatch(pointer("pointermove", "mouse", at(10, 10)));
    touchDown(dispatch, [strip, root]);
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(310, 210), deltaX: -10, deltaY: -10 }));
  }

  it("keeps the swipe alive past the release grace period", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dataset, dispatch, target } = setup("hover", win);
    startSwipe(dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 60);

    // 一次拖动比抬指宽限期(600ms)长得多:之后补发的 mousemove 仍然不是鼠标,拖动照常继续
    await vi.advanceTimersByTimeAsync(1000);
    dispatch(mouse("mousemove", at(312, 212)));
    expect(dataset.pointer).toBe("touch");
    dispatch(wheel({ ...at(315, 212), deltaX: -5, deltaY: -2 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(115, 62);
    // 补发的单击 mousedown 也不交给 drag.js
    expect(mouseDown(target)).toBe(false);
  });

  it("keeps the swipe alive while the finger rests on the screen", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    startSwipe(dispatch);
    await vi.advanceTimersByTimeAsync(1400);
    // 停顿之后再动,接的是同一次手势:不重新读窗口位置,位移接着累计
    dispatch(wheel({ ...at(312, 214), deltaX: -2, deltaY: -4 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.origin).toHaveBeenCalledTimes(1);
    expect(win.setPosition).toHaveBeenLastCalledWith(112, 64);

    // 停得够久才当作已经松手:之后的 wheel 照常交给页面
    await vi.advanceTimersByTimeAsync(1500);
    expect(dispatch(wheel({ ...at(330, 230), deltaX: -18, deltaY: -16 }))).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenCalledTimes(2);
  });

  it("hands control back to the mouse when it really moves during a swipe", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dataset, dispatch, target } = setup("hover", win);
    startSwipe(dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 60);

    // 真实鼠标:screen 与 client 相差一个窗口偏移(触摸模拟出来的事件两者相等)
    dispatch(pointer("pointermove", "mouse", { ...at(300, 200), screenX: 1300, screenY: 200 }));
    expect(dataset.pointer).toBeUndefined();
    expect(mouseDown(target)).toBe(true);
    // 手势作废:同一次滑动后面的 wheel 不再拖窗口
    expect(dispatch(wheel({ ...at(330, 230), deltaX: -20, deltaY: -20 }))).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenCalledTimes(1);

    // 不带屏幕坐标的移动分辨不出来,滑动途中仍按补发事件处理;窗口起点已经是上次拖到的 (110, 60)
    startSwipe(dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(120, 70);
    await vi.advanceTimersByTimeAsync(1000);
    dispatch(mouse("mousemove", at(312, 212)));
    dispatch(wheel({ ...at(315, 212), deltaX: -5, deltaY: -2 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(125, 72);
  });

  it("ignores wheel events that come from the mouse", () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);

    // 最近一次输入是鼠标:标题栏上的滚动照旧
    dispatch(pointer("pointermove", "mouse", at(300, 200)));
    expect(dispatch(wheel({ ...at(301, 200), deltaX: 0, deltaY: 12 }))).toBe(true);

    // 手指点的是内容区,随后鼠标指针停在标题栏上滚动
    touchDown(dispatch, [content], at(500, 400));
    expect(dispatch(wheel({ ...at(301, 200), deltaX: 0, deltaY: 12 }))).toBe(true);

    // 手指落在标题栏上,但 wheel 事件来自鼠标指针所在的位置
    touchDown(dispatch, [strip, root], at(500, 400));
    expect(dispatch(wheel({ ...at(301, 200), deltaX: 0, deltaY: 12 }))).toBe(true);
    expect(win.setPosition).not.toHaveBeenCalled();
    expect(win.origin).not.toHaveBeenCalled();
  });

  it("ignores wheel events in line mode and pinch zooms", () => {
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    touchDown(dispatch, [strip, root]);
    expect(dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 3, deltaMode: 1 }))).toBe(true);
    expect(dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 12, ctrlKey: true }))).toBe(true);
    expect(win.setPosition).not.toHaveBeenCalled();
  });

  it("leaves wheel events alone without a window to drag", () => {
    const { dispatch } = setup();
    touchDown(dispatch, [strip, root]);
    expect(dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 12 }))).toBe(true);
  });

  it("touch double taps toggle once per pair without a second native toggle", () => {
    vi.useFakeTimers();
    const toggleMaximize = vi.fn(async () => {});
    const { dispatch } = setup("hover", { ...fakeWindow(), toggleMaximize });
    for (const dx of [0, 4, 1, 3]) {
      touchDown(dispatch, [strip, root], at(300 + dx, 20));
      const up = mouse("mouseup", { detail: 2 }, [strip, root]);
      const stop = vi.spyOn(up, "stopPropagation");
      dispatch(up);
      expect(stop).toHaveBeenCalledOnce();
      vi.advanceTimersByTime(110);
    }
    expect(toggleMaximize).toHaveBeenCalledTimes(2);
  });
  it("ignores stale window reads when another press takes over", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    startSwipe(dispatch);
    touchDown(dispatch, []);
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).not.toHaveBeenCalled();
  });
  it("resumes a title bar swipe after the menu bar temporarily takes input", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    touchDown(dispatch, [strip, root], at(300, 20));
    dispatch(wheel({ ...at(300, 0), screenY: 30 }));
    await vi.advanceTimersByTimeAsync(2000);
    dispatch(mouse("mousemove", { ...at(400, 5), screenX: 1800, screenY: 35 }));
    dispatch(wheel({ ...at(310, 25), screenY: 55 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.setPosition).toHaveBeenLastCalledWith(110, 55);
  });
  it("does not drag on a delayed compatibility move between taps", async () => {
    vi.useFakeTimers();
    const toggleMaximize = vi.fn(async () => {}),
      win = fakeWindow();
    const { dispatch } = setup("hover", { ...win, toggleMaximize });
    touchDown(dispatch, [strip, root], at(300, 20));
    dispatch(
      pointer("pointerdown", "mouse", { ...at(312, 21), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(300, 20), buttons: 0 }));
    dispatch(pointer("pointerup", "mouse", at(312, 21)));
    expect(toggleMaximize).toHaveBeenCalledOnce();
    expect(win.origin).not.toHaveBeenCalled();
  });
  it("keeps dragging with no mouse button through the WebKit wheel handoff", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      { dispatch } = setup("hover", win);
    dispatch(
      pointer("pointerdown", "mouse", { ...at(300, 20), composedPath: () => [strip, root] }),
    );
    dispatch(pointer("pointermove", "mouse", { ...at(330, 32), buttons: 0 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.position).toEqual({ x: 130, y: 62 });
    dispatch(pointer("pointercancel", "mouse"));
    dispatch(wheel({ ...at(300, 20), screenX: 1330, screenY: 532 }));
    dispatch(wheel({ ...at(310, 30), screenX: 1340, screenY: 542 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.position).toEqual({ x: 140, y: 72 });
  });
  it("keeps a fast swipe through hover events and skipped wheel frames", async () => {
    vi.useFakeTimers();
    const win = fakeWindow(),
      prepare = vi.fn(),
      { dispatch } = setup("hover", { ...win, prepare });
    touchDown(dispatch, [strip, root]);
    expect(prepare).toHaveBeenCalledOnce();
    expect(win.origin).not.toHaveBeenCalled();
    dispatch(wheel(at(300, 200)));
    dispatch(wheel(at(410, 270)));
    await vi.advanceTimersByTimeAsync(15);
    const hover = { ...at(40, 60), screenX: 1350, screenY: 800, buttons: 0 };
    dispatch(pointer("pointermove", "mouse", hover));
    dispatch(mouse("mousemove", hover));
    dispatch(wheel(at(530, 320)));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.position).toEqual({ x: 330, y: 170 });
    expect(win.origin).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(125);
    dispatch(mouse("mousemove", hover));
    expect(dispatch(wheel(at(540, 330)))).toBe(true);
  });
  it("does not drag a fullscreen window", async () => {
    vi.useFakeTimers();
    const win = fakeWindow();
    win.origin.mockResolvedValue(null);
    const { dispatch } = setup("hover", win);
    touchDown(dispatch, [strip, root]);
    dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 0 }));
    dispatch(wheel({ ...at(320, 240), deltaX: 0, deltaY: 12 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(win.origin).toHaveBeenCalledTimes(1);
    expect(win.setPosition).not.toHaveBeenCalled();
  });

  it("gives up the gesture when the window position cannot be read or written", async () => {
    vi.useFakeTimers();
    // 读取失败:窗口已销毁、权限缺失
    const unreadable = fakeWindow();
    unreadable.origin.mockRejectedValue(new Error("window gone"));
    let state = setup("hover", unreadable);
    touchDown(state.dispatch, [strip, root]);
    dispatchWheel(state.dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(unreadable.setPosition).not.toHaveBeenCalled();

    // 写入失败
    const unwritable = fakeWindow();
    unwritable.setPosition.mockRejectedValue(new Error("window gone"));
    state = setup("hover", unwritable);
    touchDown(state.dispatch, [strip, root]);
    dispatchWheel(state.dispatch);
    await vi.advanceTimersByTimeAsync(0);
    state.dispatch(wheel({ ...at(340, 280), deltaX: 0, deltaY: -8 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(unwritable.setPosition).toHaveBeenCalledTimes(2);
  });

  it("stops intercepting after uninstall", () => {
    const { dispatch, uninstall } = setup();
    touchDown(dispatch, [strip, root]);
    uninstall();
    expect(dispatch(wheel({ ...at(300, 200), deltaX: 0, deltaY: 12 }))).toBe(true);
  });
});
