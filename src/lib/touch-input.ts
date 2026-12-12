/**
 * 触屏适配的运行时部分(配套样式见 style.css「触屏输入」一节),由 main.ts 在每个 WebView 安装一次。
 *
 * 1. 记录当前使用的指针类型,写到 <html data-pointer="touch">。触屏没有「悬停」,
 *    靠 group-hover 才浮现的操作按钮要先点一下「点出悬停态」、再点一下才生效,
 *    style.css 据此让它们在触摸期间常驻。混合设备(触屏笔记本)上鼠标与触摸并存,
 *    所以按「最近一次实际使用的指针」切换:手指/触笔落下即进入触摸,鼠标真正移动才退出。
 *
 * 2. 拦下由触摸补发的 mousedown 对 Tauri 窗口拖动脚本(drag.js)的触发(见 isTauriDragStart)。
 *    它总在抬指之后才到,这时再启动系统移动循环,要么拖不动,要么挂着等一次不会来的松开。
 *
 * 3. 把标题栏上的触摸滑动变成拖动窗口。drag.js 只认 mousedown,而触摸滑动不产生鼠标拖动。
 *    macOS 27(实测)的序列是:落指 pointerdown → 少量 pointermove → pointercancel →
 *    一串坐标跟手的 wheel。这里两条都接:落指后的 pointermove 直接驱动,移交给 wheel 后按
 *    手指在屏幕上的位移继续;首条 wheel 的坐标就是手指的权威位置,用它对齐一次。
 *
 * 「触摸序列」从手指落下算起,到滑动手势空闲结束(见 GESTURE_IDLE_MS)再加宽限期为止。触摸一旦
 * 滑起来页面就收不到抬指,不能指望 pointerup 来收尾:序列没结束之前,补发的单击 mousedown 一律
 * 拦下、补发的 mousemove 一律不算鼠标——哪怕它落在抬指宽限期之外。
 *
 * 三件事都要先回答同一个问题:这次的 mouse 型事件是不是手指做的?
 * - macOS 27(实测):落指的 pointerdown、补发的鼠标事件一律标成 mouse,没有
 *   sourceCapabilities 可查;但 AppKit 不会因为触摸去移动系统指针。
 * - Windows/WebView2:pointer 事件如实标成 touch。
 *
 * 于是用一条对两个平台都成立的判据:鼠标要按下,指针一定先移动到过按下位置——
 * 「按下/滚动位置不是鼠标指针最后出现的位置」就不是鼠标做的(见 DETACHED_DISTANCE)。
 */

/** drag.js 认定的可点击元素:即使落在拖拽区域内也不触发窗口拖动 */
const CLICKABLE_TAGS = new Set(["A", "BUTTON", "INPUT", "SELECT", "TEXTAREA", "LABEL", "SUMMARY"]),
  INTERACTIVE_ROLES = new Set([
    "button",
    "link",
    "menuitem",
    "tab",
    "checkbox",
    "radio",
    "switch",
    "option",
  ]),
  /** <html> 上标记触摸输入的字段,style.css 以 [data-pointer="touch"] 选中 */
  POINTER_DATASET_KEY = "pointer",
  TOUCH = "touch",
  /** 输入位置离鼠标指针最后出现的位置超过这个距离(CSS px),就不是鼠标做的 */
  DETACHED_DISTANCE = 24,
  /** 抬指之后兼容鼠标事件还在派发的宽限期 */
  COMPAT_GRACE_MS = 600,
  /**
   * 滑动手势多久没有新的位移事件就结束。触摸一旦滑起来,页面就收不到抬指(移交 wheel 时
   * 已经 pointercancel),手势只能靠空闲结束;手指会在拖动途中停住,所以不能太短
   */
  GESTURE_IDLE_MS = 1500,
  /** 落指后一直没等到抬起/取消时的兜底(指针事件会因窗口失焦而丢失) */
  PRESS_WATCHDOG_MS = 30_000,
  /** 落指后手指走过这么远才算拖动窗口,过滤轻点时的抖动(CSS px) */
  DRAG_SLOP = 8;

interface Point {
  x: number;
  y: number;
}

type DragRegionNode = Pick<HTMLElement, "tagName" | "hasAttribute" | "getAttribute">;

function isClickableElement(el: DragRegionNode): boolean {
  return (
    CLICKABLE_TAGS.has(el.tagName) ||
    (el.hasAttribute("contenteditable") && el.getAttribute("contenteditable") !== "false") ||
    (el.hasAttribute("tabindex") && el.getAttribute("tabindex") !== "-1") ||
    INTERACTIVE_ROLES.has(el.getAttribute("role") ?? "")
  );
}

/**
 * 事件路径上是否有「这次输入会启动窗口拖动」的拖拽区域。判定逐项对照 Tauri 注入的
 * drag.js(tauri/src/window/scripts/drag.js),升级 Tauri 后如有出入需同步。
 */
export function isDragRegion(path: readonly EventTarget[]): boolean {
  for (const el of path) {
    if (!(el instanceof HTMLElement)) {
      continue;
    }
    const attr = el.getAttribute("data-tauri-drag-region");
    // 无标记的可点击元素、显式 "false":从这里向上都不再是拖拽区域
    if ((isClickableElement(el) && attr === null) || attr === "false") {
      return false;
    }
    // "deep":整棵子树可拖;无值/"true":只有直接点在自身上才拖(否则照常继续向上找)
    if (attr === "deep" || ((attr === "" || attr === "true") && el === path[0])) {
      return true;
    }
  }
  return false;
}

/**
 * 事件路径是否落在拖拽区域里面。比 isDragRegion 宽:路径上有可点击元素不算数——
 * 那条规则是为了让鼠标还能点标题栏里的 tab;触摸一旦滑起来就不再是点击,
 * 手指落在 tab 上起手也应该能拖动窗口。
 */
export function inDragArea(path: readonly EventTarget[]): boolean {
  for (const el of path) {
    if (!(el instanceof HTMLElement)) {
      continue;
    }
    const attr = el.getAttribute("data-tauri-drag-region");
    if (attr === "false") {
      return false;
    }
    if (attr !== null) {
      return true;
    }
  }
  return false;
}

/**
 * Tauri 注入的 drag.js 是否会在这条 mousedown 上调用 start_dragging /
 * internal_toggle_maximize。
 */
export function isTauriDragStart(
  event: Pick<Event, "composedPath"> & Partial<Pick<MouseEvent, "button" | "detail">>,
): boolean {
  if (event.button !== 0 || (event.detail !== 1 && event.detail !== 2)) {
    return false;
  }
  return isDragRegion(event.composedPath());
}

/**
 * 监听器只按 Event 收参,指针/滚轮/鼠标事件用到的字段在这里读取。
 * 缺失的数值字段按 0 取:算出 NaN 的话「已写入的位移」永远对不上「累计位移」,拖窗循环会停不下来。
 */
interface InputEvent extends Event {
  pointerType: string;
  buttons: number;
  clientX: number;
  clientY: number;
  screenX: number;
  screenY: number;
  button: number;
  detail: number;
  deltaX: number;
  deltaY: number;
  deltaMode: number;
  ctrlKey: boolean;
}

function inputOf(event: Event): InputEvent {
  const e = event as InputEvent;
  e.clientX ??= 0;
  e.clientY ??= 0;
  e.screenX ??= 0;
  e.screenY ??= 0;
  e.detail ??= 0;
  e.deltaX ??= 0;
  e.deltaY ??= 0;
  return e;
}

/** installTouchInput 的监听宿主,生产环境即 window;测试里用 EventTarget 加 matchMedia 拼出来 */
export type TouchInputHost = Pick<EventTarget, "addEventListener" | "removeEventListener"> & {
  matchMedia: (query: string) => { matches: boolean };
};

interface WindowOrigin {
  x: number;
  y: number;
  pointsPerCssPixel: number;
}

/** 拖动窗口需要的窗口能力,由 main.ts 用 Tauri 的窗口 API 实现;不提供就不处理触摸滑动 */
export interface TouchWindow {
  prepare?: () => void;
  /**
   * 窗口左上角(逻辑像素 pt)、每个 CSS px 合多少 pt,以及窗口现在能不能拖
   * (最大化先还原，全屏返回 null)。
   */
  origin: (press: Point | null) => Promise<WindowOrigin | null>;
  toggleMaximize?: () => Promise<void>;
  /** 把窗口左上角移到指定逻辑像素坐标 */
  setPosition: (x: number, y: number) => Promise<void>;
}

/** 一次拖动手势:位移先累计,窗口位置异步跟上 */
interface DragGesture {
  /** 窗口起点的读取结果(异步) */
  originRequest: Promise<WindowOrigin | null>;
  /** 手势开始时的鼠标指针位置:窗口移动后要按位移反向修正 */
  pointerStart: Point | null;
  /** 移交给 wheel 之前手指走过的距离(CSS px) */
  css: Point;
  /** 移交那一刻手指在屏幕上的位置(pt),以及最新一条 wheel 报的位置 */
  screenStart: Point;
  screen: Point;
  wheelSeen: boolean;
  nearTop: boolean;
  fastUntil: number;
  /** 窗口起点等信息;null = 还没读到(读不到就拖不动) */
  origin: WindowOrigin | null;
  /** 已经写到窗口上的总位移(pt);(0, 0) 即还没动过。写入成功后才更新 */
  applied: Point;
  flushing: boolean;
}

const samePoint = (a: Point, b: Point | null): boolean => b !== null && a.x === b.x && a.y === b.y;

export function installTouchInput(
  host: TouchInputHost = window,
  root: { dataset: DOMStringMap } = document.documentElement,
  options: { window?: TouchWindow } = {},
): () => void {
  /** 鼠标指针最后出现的位置(client 坐标);null = 还没见过鼠标移动 */
  let pointer: Point | null = null,
    modality = "",
    /** 触摸序列(落指到抬指后的宽限期)的截止时刻 */
    touchUntil = 0,
    pressWatchdog: ReturnType<typeof setTimeout> | undefined,
    areaTimer: ReturnType<typeof setTimeout> | undefined,
    idleTimer: ReturnType<typeof setTimeout> | undefined,
    /** 触摸落在拖拽区域上:随后补发的那个 mousedown 不交给 drag.js */
    suppressCompatMouseDown = false,
    /** 当前触摸手势是不是从拖拽区域里起手;null = 没有进行中的触摸手势 */
    dragAreaPress: boolean | null = null,
    pressStart: Point | null = null,
    gesture: DragGesture | null = null,
    lastTap: (Point & { time: number }) | null = null,
    tapStarted = 0,
    fingerDown = false;

  function setModality(next: string) {
    if (modality === next) {
      return;
    }
    modality = next;
    if (next) {
      root.dataset[POINTER_DATASET_KEY] = next;
    } else {
      delete root.dataset[POINTER_DATASET_KEY];
    }
  }

  /**
   * 触摸序列进行中:手指按着没滑、滑动手势进行中,或刚抬起(兼容鼠标事件还在派发)。
   * 期间收到的 mouse 型事件都是补发的,不代表鼠标动了
   */
  const touchActive = () => gesture !== null || Date.now() < touchUntil;

  /** 抬指(或抬指事件丢失后的兜底):进入兼容鼠标事件的宽限期 */
  function endTouchPress() {
    clearTimeout(pressWatchdog);
    pressWatchdog = undefined;
    touchUntil = Date.now() + COMPAT_GRACE_MS;
    // 抬指后如果没有拖动接手,这次触摸手势到宽限期结束为止
    clearTimeout(areaTimer);
    areaTimer = setTimeout(() => {
      if (!gesture) {
        dragAreaPress = null;
      }
    }, COMPAT_GRACE_MS);
  }

  function isDetachedInput(event: InputEvent): boolean {
    return (
      pointer === null ||
      Math.hypot(event.clientX - pointer.x, event.clientY - pointer.y) > DETACHED_DISTANCE
    );
  }

  function releaseTouchPress() {
    clearTimeout(pressWatchdog);
    pressWatchdog = undefined;
    endTouchPress();
  }

  /**
   * mouse 型事件的屏幕坐标是不是屏幕上的真实位置。真实鼠标的 screen 与 client 相差一个
   * 窗口偏移,触摸模拟出来的事件两者相等;窗口贴着屏幕左上角时分辨不出来,按补发事件处理
   */
  function hasScreenPosition(e: InputEvent): boolean {
    return Math.hypot(e.screenX - e.clientX, e.screenY - e.clientY) > DETACHED_DISTANCE;
  }

  /** 滑动途中鼠标真的动了:鼠标接管,这次触摸手势作废 */
  function abandonGesture() {
    endGesture();
    touchUntil = 0;
    suppressCompatMouseDown = false;
  }

  function onPointerDown(event: Event) {
    const e = inputOf(event);
    // 新的按下接管手势:上一次拖动的尾巴作废
    endGesture();
    fingerDown = false;
    tapStarted = Date.now();
    if (!isDragRegion(event.composedPath())) {
      lastTap = null;
    }
    // 真实的鼠标按下之前,指针一定移动到过按下位置
    if (
      e.pointerType === "mouse" &&
      ((e.detail > 0 && options.window) || (!touchActive() && !isDetachedInput(e)))
    ) {
      suppressCompatMouseDown = false;
      touchUntil = 0;
      return;
    }
    setModality(TOUCH);
    touchUntil = Number.POSITIVE_INFINITY;
    clearTimeout(pressWatchdog);
    pressWatchdog = setTimeout(releaseTouchPress, PRESS_WATCHDOG_MS);
    suppressCompatMouseDown = e.button === 0 && isDragRegion(event.composedPath());
    dragAreaPress = inDragArea(event.composedPath());
    pressStart = { x: e.clientX, y: e.clientY };
    fingerDown = true;
    if (dragAreaPress) {
      options.window?.prepare?.();
    }
  }

  function startGesture(driver: TouchWindow): DragGesture {
    const started: DragGesture = {
      originRequest: driver.origin(pressStart),
      origin: null,
      pointerStart: pointer ? { ...pointer } : null,
      css: { x: 0, y: 0 },
      screenStart: { x: 0, y: 0 },
      screen: { x: 0, y: 0 },
      wheelSeen: false,
      nearTop: false,
      fastUntil: 0,
      applied: { x: 0, y: 0 },
      flushing: false,
    };
    lastTap = null;
    gesture = started;
    return started;
  }

  /**
   * 手势开始以来窗口已经移动的距离,换算成 CSS px。事件坐标是相对窗口的,而窗口正跟着手指走:
   * 手指不动窗口动,坐标也会变,所以要先把它换算回手势开始时的窗口位置。
   * 只算已经写成功的位移:在途的那一次还没反映到坐标上,提前算进去会多补一截(误差逐事件相消,不累积)。
   */
  function windowShift(current: DragGesture | null): Point {
    const origin = current?.origin;
    return current && origin
      ? {
          x: current.applied.x / origin.pointsPerCssPixel,
          y: current.applied.y / origin.pointsPerCssPixel,
        }
      : { x: 0, y: 0 };
  }

  /** 触摸还在屏上时,落在拖拽区域里起手的手指一移动就拖着窗口走 */
  function dragByPointer(e: InputEvent) {
    const driver = options.window;
    // 移交给 wheel 之后的 mouse 型移动是兼容事件,位移已经由 wheel 记账
    if (!driver || !dragAreaPress || !pressStart || gesture?.wheelSeen) {
      return;
    }
    const shift = windowShift(gesture),
      moved = {
        x: e.clientX + shift.x - pressStart.x,
        y: e.clientY + shift.y - pressStart.y,
      };
    // 轻点时的抖动不拖窗
    if (!gesture && Math.hypot(moved.x, moved.y) < DRAG_SLOP) {
      return;
    }
    const current = gesture ?? startGesture(driver);
    current.nearTop = e.clientY <= 5;
    protectFastMove(current, moved, current.css);
    current.css = moved;
    keepGestureAlive();
    flush(driver, current);
  }

  // 快速跨过窗口边界时可能夹入无按键的鼠标悬停。只保护短暂的高速段，
  // 新按下仍由 onPointerDown 立即接管，不捕获指针或阻止 WebKit 移交 wheel。
  function protectFastMove(current: DragGesture, next: Point, previous: Point) {
    if (Math.hypot(next.x - previous.x, next.y - previous.y) >= 24) {
      current.fastUntil = Date.now() + 120;
    }
  }
  function ignoreHover(e: InputEvent) {
    return (
      gesture &&
      !e.buttons &&
      hasScreenPosition(e) &&
      (gesture.nearTop || Date.now() < gesture.fastUntil)
    );
  }
  function onPointerMove(event: Event) {
    const e = inputOf(event);
    if (e.pointerType !== "mouse") {
      setModality(TOUCH);
      return;
    }
    if (touchActive()) {
      if (ignoreHover(e)) {
        return;
      }
      if (!gesture || !hasScreenPosition(e)) {
        // WKWebView 的手指移动不一定有鼠标按键。只过滤第二次落指后补发的上次点击。
        const delayedClick =
          e.buttons === 0 &&
          lastTap &&
          Date.now() - lastTap.time < 450 &&
          Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y) < 2;
        if (fingerDown && !delayedClick) {
          dragByPointer(e);
        }
        return;
      }
      abandonGesture();
    }
    pointer = { x: e.clientX, y: e.clientY };
    setModality("");
  }

  /** 兼容鼠标事件(mousedown/mousemove)不带 pointerType,只可能是 mouse 型 */
  function onMouseMove(event: Event) {
    const e = inputOf(event);
    if (touchActive()) {
      if (ignoreHover(e)) {
        return;
      }
      if (!gesture || !hasScreenPosition(e)) {
        return;
      }
      abandonGesture();
    }
    pointer = { x: e.clientX, y: e.clientY };
    setModality("");
  }

  function onPointerEnd(event: Event) {
    fingerDown = false;
    if (inputOf(event).pointerType !== "mouse") {
      setModality(TOUCH);
    }
    if (touchActive()) {
      const toggle = options.window?.toggleMaximize;
      const e = inputOf(event),
        now = Date.now();
      if (
        toggle &&
        suppressCompatMouseDown &&
        pressStart &&
        !gesture &&
        event.type === "pointerup" &&
        now - tapStarted < 500 &&
        Math.hypot(e.clientX - pressStart.x, e.clientY - pressStart.y) < DRAG_SLOP
      ) {
        if (
          lastTap &&
          now - lastTap.time <= 450 &&
          Math.hypot(lastTap.x - e.clientX, lastTap.y - e.clientY) <= 20
        ) {
          lastTap = null;
          void toggle().catch(console.error);
        } else {
          lastTap = { x: e.clientX, y: e.clientY, time: now };
        }
      } else {
        lastTap = null;
      }
      releaseTouchPress();
    }
  }

  function onMouseDown(event: Event) {
    const e = inputOf(event);
    if (
      options.window?.toggleMaximize &&
      !touchActive() &&
      e.detail === 2 &&
      isTauriDragStart(event)
    ) {
      event.stopPropagation();
      if (event.type === "mouseup") {
        void options.window.toggleMaximize().catch(console.error);
      }
      return;
    }
    // 自行识别双击时，兼容鼠标事件的按下和松开都不能再触发 drag.js。
    if (
      suppressCompatMouseDown &&
      touchActive() &&
      (e.detail === 1 || options.window?.toggleMaximize) &&
      isTauriDragStart(event)
    ) {
      // drag.js 挂在 document 的冒泡阶段;窗口捕获阶段截断传播即可,同节点的其它监听不受影响
      event.stopPropagation();
    }
  }

  function endGesture() {
    clearTimeout(idleTimer);
    idleTimer = undefined;
    gesture = null;
    dragAreaPress = null;
    pressStart = null;
  }

  // 菜单栏会暂时截走事件。按相对窗口的顶边判断，兼容副屏和不同菜单栏高度。
  function keepGestureAlive() {
    clearTimeout(idleTimer);
    idleTimer = setTimeout(
      () => {
        endGesture();
        // 手势是靠空闲结束的,抬指时补发的兼容鼠标事件可能还在路上
        touchUntil = Date.now() + COMPAT_GRACE_MS;
      },
      gesture?.nearTop ? 5000 : GESTURE_IDLE_MS,
    );
  }

  function onWheel(event: Event) {
    const driver = options.window,
      e = inputOf(event);
    if (
      !driver ||
      !dragAreaPress || // 不是从标题栏起手的滑动,或根本没有触摸手势(鼠标/触控板滚动)
      e.deltaMode !== 0 || // 行/页模式只来自真实滚轮
      e.ctrlKey || // 触控板捏合缩放
      (!gesture && !isDetachedInput(e))
    ) {
      return;
    }
    // 这串滚动是在拖窗口,没有要滚动的内容
    event.preventDefault();
    const current = gesture ?? startGesture(driver);
    current.nearTop = e.clientY <= 5;
    if (current.wheelSeen) {
      const next = { x: e.screenX, y: e.screenY };
      protectFastMove(current, next, current.screen);
      current.screen = next;
    } else {
      // 首条 wheel 与移交之前的 pointermove 有重叠(实测),不吃它的位移;
      // 它的坐标就是手指此刻的位置,按坐标对齐一次
      if (pressStart) {
        const shift = windowShift(current);
        const aligned = {
          x: e.clientX + shift.x - pressStart.x,
          y: e.clientY + shift.y - pressStart.y,
        };
        protectFastMove(current, aligned, current.css);
        current.css = aligned;
      }
      current.screenStart = { x: e.screenX, y: e.screenY };
      current.screen = { x: e.screenX, y: e.screenY };
      current.wheelSeen = true;
    }
    keepGestureAlive();
    flush(driver, current);
  }

  /**
   * 手指走过的总位移(pt);任一环节不是有限数就返回 null,交给调用方停手。
   *
   * 移交之后只用手指在屏幕上的坐标,不用 wheel 自带的位移:那个位移是按「手指相对窗口的位置
   * 变化」折算的(实测),窗口不动时它就是手指位移,窗口跟着手指走时,上一笔写进窗口的移动会
   * 从下一条位移里扣掉——窗口于是逐事件来回跳,净位移还一路偏出去。屏幕坐标不随窗口移动,
   * 也不需要累加(丢事件、坐标取整都不会留下误差)。
   */
  function displacement(current: DragGesture, pointsPerCssPixel: number): Point | null {
    const total = {
      x: current.css.x * pointsPerCssPixel + current.screen.x - current.screenStart.x,
      y: current.css.y * pointsPerCssPixel + current.screen.y - current.screenStart.y,
    };
    return Number.isFinite(total.x) && Number.isFinite(total.y) ? total : null;
  }

  /** 把累计位移写到窗口上;同一时刻只跑一个,期间新到的位移由尾部补上 */
  function flush(driver: TouchWindow, current: DragGesture) {
    if (current.flushing) {
      return;
    }
    current.flushing = true;
    void (async () => {
      const before = { ...current.applied };
      try {
        const origin = await current.originRequest;
        if (origin && gesture === current) {
          current.origin = origin;
          for (;;) {
            const next = displacement(current, origin.pointsPerCssPixel);
            if (!next || samePoint(next, current.applied)) {
              break;
            }
            await driver.setPosition(origin.x + next.x, origin.y + next.y);
            if (gesture !== current) {
              break;
            }
            // 写成功才记账:windowShift 靠它换算事件坐标,记早了会多补一截
            current.applied = next;
            // 窗口跟着手指走了,静止的鼠标指针在页面里的位置随之反向移动
            if (current.pointerStart) {
              pointer = {
                x: current.pointerStart.x - next.x / origin.pointsPerCssPixel,
                y: current.pointerStart.y - next.y / origin.pointsPerCssPixel,
              };
            }
          }
        }
      } catch {
        // 窗口已销毁或权限缺失:这一轮作废,不影响输入方式跟踪
      } finally {
        current.flushing = false;
      }
      // 只有这一轮确实写进了位移才补发:窗口拖不动(最大化/全屏)或写入失败时位移落不到窗口上,
      // 无条件补发会一直重入
      const next = current.origin ? displacement(current, current.origin.pointsPerCssPixel) : null;
      if (
        gesture === current &&
        !samePoint(before, current.applied) &&
        next &&
        !samePoint(next, current.applied)
      ) {
        flush(driver, current);
      }
    })();
  }

  // 纯触屏设备(没有任何可悬停的指针)开局即按触摸处理,不必等第一次点按
  if (host.matchMedia("(any-hover: none)").matches) {
    setModality(TOUCH);
  }

  const listen = { capture: true } as const;
  host.addEventListener("pointerdown", onPointerDown, listen);
  host.addEventListener("pointermove", onPointerMove, listen);
  host.addEventListener("pointerup", onPointerEnd, listen);
  host.addEventListener("pointercancel", onPointerEnd, listen);
  host.addEventListener("mousemove", onMouseMove, listen);
  host.addEventListener("mousedown", onMouseDown, listen);
  if (options.window?.toggleMaximize) {
    host.addEventListener("mouseup", onMouseDown, listen);
  }
  // 要能 preventDefault,不能是 passive
  host.addEventListener("wheel", onWheel, { capture: true, passive: false });
  return () => {
    clearTimeout(pressWatchdog);
    clearTimeout(areaTimer);
    clearTimeout(idleTimer);
    endGesture();
    host.removeEventListener("pointerdown", onPointerDown, listen);
    host.removeEventListener("pointermove", onPointerMove, listen);
    host.removeEventListener("pointerup", onPointerEnd, listen);
    host.removeEventListener("pointercancel", onPointerEnd, listen);
    host.removeEventListener("mousemove", onMouseMove, listen);
    host.removeEventListener("mousedown", onMouseDown, listen);
    if (options.window?.toggleMaximize) {
      host.removeEventListener("mouseup", onMouseDown, listen);
    }
    host.removeEventListener("wheel", onWheel, listen);
  };
}
