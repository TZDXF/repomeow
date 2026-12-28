import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";
import { createRenderer, defineComponent, h, nextTick, type App, type Component } from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  DEFAULT_WINDOW_SPAN_MS,
  MARKER_COLORS,
  SERIES_COLORS,
  WINDOW_SPAN_PRESETS_MS,
  applyPanToViewport,
  applySpanPreset,
  buildCodePulseOption,
  buildMarkerPopoverEntries,
  earliestPulseTimestamp,
  filterActiveWorktrees,
  latestPulseTimestamp,
  resolvePulseWindow,
  spanPresetLabel,
} from "@/lib/code-pulse";
import {
  CODE_PULSE_COMPACT_RIGHT_INSET_PX,
  TITLEBAR_EDGE_INSET_PX,
  isCodePulseCompactToolbar,
} from "@/lib/titlebar";
import { startWindowDrag } from "@/lib/window-drag";
import { useCodePulseMonitor } from "@/composables/useCodePulseMonitor";
import type { CodePulseMarker, CodePulseSnapshot, Project } from "@/types";

// 真实 useCodePulseMonitor 走 vi.mock 的 cmd/onListen；真实 startWindowDrag 直接放进 SFC require stubs。
const sharedMocks = vi.hoisted(() => ({
  cmd: vi.fn(),
  onListen: vi.fn(),
  win: {} as Record<string, unknown>,
}));
const tauriMocks = sharedMocks;
vi.mock("@/lib/tauri", () => sharedMocks);
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => sharedMocks.win }));

interface CommonJsModule {
  exports: Record<string, unknown>;
}

interface TestNode {
  tag: string;
  props: Record<string, unknown>;
  children: TestNode[];
  parent: TestNode | null;
  clientWidth: number;
}

function makeFakeWindow() {
  const listeners = new Map<string, Set<(event: Record<string, unknown>) => void>>();
  return {
    innerWidth: 520,
    addEventListener(type: string, fn: (event: Record<string, unknown>) => void) {
      let set = listeners.get(type);
      if (!set) {
        set = new Set();
        listeners.set(type, set);
      }
      set.add(fn);
    },
    removeEventListener(type: string, fn: (event: Record<string, unknown>) => void) {
      listeners.get(type)?.delete(fn);
    },
    dispatch(type: string, event: Record<string, unknown>) {
      for (const fn of [...(listeners.get(type) ?? [])]) {
        fn(event);
      }
    },
    listenerCount(type: string) {
      return listeners.get(type)?.size ?? 0;
    },
  };
}

const nodeRequire = createRequire(import.meta.url);
let listenHandlers: Map<string, Set<(payload: unknown) => void>>;

function emitMockEvent(event: string, payload: unknown) {
  for (const fn of [...(listenHandlers.get(event) ?? [])]) {
    fn(payload);
  }
}
let fakeWindow: ReturnType<typeof makeFakeWindow>,
  setPositionMock: ReturnType<typeof vi.fn>,
  setAlwaysOnTopMock: ReturnType<typeof vi.fn>,
  windowApiMock: Record<string, unknown>,
  backendSubscribers: Set<string>;

function makeSnapshot(projectId: number): CodePulseSnapshot {
  return {
    projectId,
    projectName: "demo",
    rootPath: "/tmp/demo",
    updatedAtMs: 1_700_000_000_000,
    totalLines: 100,
    codeFiles: 4,
    netLines: 6,
    sessionAdded: 10,
    sessionRemoved: 4,
    worktrees: [],
    series: [
      {
        id: "all",
        label: "all",
        branch: null,
        path: null,
        isMain: true,
        totalLines: 100,
        codeFiles: 4,
        netLines: 6,
        candles: [
          {
            timestampMs: 1_700_000_000_000,
            open: 94,
            close: 100,
            low: 90,
            high: 105,
            added: 10,
            removed: 4,
          },
        ],
      },
    ],
    markers: [],
  };
}

function loadComponent(): Component {
  const filename = new URL("./CodePulseCard.vue", import.meta.url).pathname,
    source = readFileSync(filename, "utf8"),
    { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "code-pulse-standalone-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "code-pulse-standalone-test",
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText,
    iconStub = defineComponent({ setup: () => () => h("svg", { "aria-hidden": "true" }) }),
    iconsStub = new Proxy({}, { get: () => iconStub }),
    ButtonStub = defineComponent({
      inheritAttrs: false,
      props: {
        size: { type: String, default: "default" },
        variant: { type: String, default: "default" },
      },
      setup(props, { attrs, slots }) {
        return () =>
          h("button", { ...attrs, type: "button", "data-size": props.size }, slots.default?.());
      },
    }),
    stubs: Record<string, unknown> = {
      vue: nodeRequire("vue"),
      "vue-i18n": { useI18n: () => ({ t: (key: string) => key }) },
      "@tauri-apps/api/window": {
        getCurrentWindow: () => windowApiMock,
        LogicalPosition: class LogicalPosition {
          x: number;
          y: number;
          constructor(x: number, y: number) {
            this.x = x;
            this.y = y;
          }
        },
        LogicalSize: class LogicalSize {
          width: number;
          height: number;
          constructor(width: number, height: number) {
            this.width = width;
            this.height = height;
          }
        },
      },
      "@lucide/vue": iconsStub,
      "@/components/common/EChart.vue": {
        __esModule: true,
        default: defineComponent({ setup: () => () => h("div", { "data-testid": "mock-echart" }) }),
      },
      "@/components/ui/button": { Button: ButtonStub },
      "@/composables/useChartTheme": {
        useChartTheme: () => ({ themeStamp: nodeRequire("vue").ref(0) }),
      },
      "@/composables/useCodePulseMonitor": { useCodePulseMonitor },
      "@/lib/code-pulse": {
        DEFAULT_WINDOW_SPAN_MS,
        MARKER_COLORS,
        SERIES_COLORS,
        WINDOW_SPAN_PRESETS_MS,
        applyPanToViewport,
        applySpanPreset,
        buildCodePulseOption,
        buildMarkerPopoverEntries,
        earliestPulseTimestamp,
        filterActiveWorktrees,
        latestPulseTimestamp,
        resolvePulseWindow,
        spanPresetLabel,
      },
      "@/lib/format": { formatTimeWithSeconds: () => "12:00:00" },
      "@/lib/titlebar": {
        CODE_PULSE_COMPACT_RIGHT_INSET_PX,
        TITLEBAR_EDGE_INSET_PX,
        isCodePulseCompactToolbar,
      },
      "@/lib/tauri": tauriMocks,
      "@/lib/window-drag": { startWindowDrag },
    },
    mod: CommonJsModule = { exports: {} };

  runInNewContext(js, {
    module: mod,
    exports: mod.exports,
    require: (id: string) => {
      if (!(id in stubs)) {
        throw new Error(`未预期的模块依赖: ${id}`);
      }
      return stubs[id];
    },
    ResizeObserver: class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
    window: fakeWindow,
    setTimeout,
    clearTimeout,
    getComputedStyle: () => ({ getPropertyValue: () => "" }),
    document: { documentElement: {}, createElement: () => ({ getContext: () => null }) },
  });
  return mod.exports.default as Component;
}

const renderer = createRenderer<TestNode, TestNode>({
  patchProp: (element, key, _previous, next) => {
    element.props[key] = next;
  },
  insert: (child, parent, anchor) => {
    if (child.parent) {
      child.parent.children.splice(child.parent.children.indexOf(child), 1);
    }
    child.parent = parent;
    const index = anchor ? parent.children.indexOf(anchor) : -1;
    if (index < 0) {
      parent.children.push(child);
    } else {
      parent.children.splice(index, 0, child);
    }
  },
  remove: (child) => {
    if (child.parent) {
      child.parent.children.splice(child.parent.children.indexOf(child), 1);
      child.parent = null;
    }
  },
  createElement: (tag) => ({ tag, props: {}, children: [], parent: null, clientWidth: 520 }),
  createText: (text) => ({
    tag: "#text",
    props: { text },
    children: [],
    parent: null,
    clientWidth: 0,
  }),
  createComment: (text) => ({
    tag: "#comment",
    props: { text },
    children: [],
    parent: null,
    clientWidth: 0,
  }),
  setText: (node, text) => {
    node.props.text = text;
  },
  setElementText: (element, text) => {
    element.children = text
      ? [{ tag: "#text", props: { text }, children: [], parent: element, clientWidth: 0 }]
      : [];
  },
  parentNode: (node) => node.parent,
  nextSibling: (node) => {
    if (!node.parent) {
      return null;
    }
    return node.parent.children[node.parent.children.indexOf(node) + 1] ?? null;
  },
  insertStaticContent: (content, parent, anchor) => {
    const node: TestNode = {
      tag: "#text",
      props: { text: content },
      children: [],
      parent,
      clientWidth: 0,
    };
    if (anchor) {
      parent.children.splice(parent.children.indexOf(anchor), 0, node);
    } else {
      parent.children.push(node);
    }
    return [node, node];
  },
});

function findAll(node: TestNode, predicate: (node: TestNode) => boolean): TestNode[] {
  const matches = predicate(node) ? [node] : [];
  return [...matches, ...node.children.flatMap((child) => findAll(child, predicate))];
}

function classOf(node: TestNode): string {
  const value = node.props.class;
  if (typeof value === "string") {
    return value;
  }
  if (Array.isArray(value)) {
    return value.flat(Infinity).filter(Boolean).join(" ");
  }
  return "";
}

function buttonTexts(node: TestNode): string[] {
  return findAll(node, (n) => n.tag === "button").map((btn) =>
    findAll(btn, (c) => c.tag === "#text")
      .map((t) => String(t.props.text ?? ""))
      .join(" ")
      .trim(),
  );
}

const flush = async () => {
  for (let i = 0; i < 6; i++) {
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
    await nextTick();
  }
};

describe("CodePulseCard 独立浮窗拖拽与监听状态同步", () => {
  let Card: Component;

  function mountCardView(standalone: boolean) {
    const root: TestNode = {
      tag: "root",
      props: {},
      children: [],
      parent: null,
      clientWidth: 520,
    };
    const project = { id: 42, name: "demo" } as Project,
      app: App = renderer.createApp(h(Card, { project, standalone }));
    app.mount(root);
    return {
      root,
      unmount: () => app.unmount(),
      topbar: () => findAll(root, (n) => classOf(n).includes("code-pulse-topbar"))[0]!,
      toggleBtn: () =>
        findAll(root, (n) =>
          standalone
            ? n.props["data-testid"] === "code-pulse-standalone-toggle"
            : n.props["aria-label"] === "codePulse.start" ||
              n.props["aria-label"] === "codePulse.stopWatching",
        )[0]!,
    };
  }

  function mountStandalone() {
    return mountCardView(true);
  }
  beforeEach(() => {
    backendSubscribers = new Set();
    fakeWindow = makeFakeWindow();
    setPositionMock = vi.fn(async () => {});
    setAlwaysOnTopMock = vi.fn(async () => {});
    windowApiMock = {
      label: "code-pulse-42",
      close: vi.fn(),
      setAlwaysOnTop: setAlwaysOnTopMock,
      isAlwaysOnTop: async () => true,
      onFocusChanged: async () => () => {},
      outerPosition: vi.fn(async () => ({ x: 400, y: 200 })),
      scaleFactor: vi.fn(async () => 2),
      setPosition: setPositionMock,
      innerSize: async () => ({ width: 1040, height: 680 }),
      setSize: vi.fn(async () => {}),
    };
    sharedMocks.win = windowApiMock;
    tauriMocks.cmd.mockReset();
    tauriMocks.onListen.mockReset();
    listenHandlers = new Map();
    tauriMocks.cmd.mockImplementation(async (name: string, args: Record<string, unknown>) => {
      if (name === "subscribe_code_pulse") {
        backendSubscribers.add(String(args.subscriber));
        const projectId = Number(args.projectId);
        emitMockEvent("code-pulse://monitor-state", { projectId, active: true });
        const snap = makeSnapshot(projectId);
        emitMockEvent("code-pulse://snapshot", snap);
        return snap;
      }
      if (name === "unsubscribe_code_pulse") {
        backendSubscribers.delete(String(args.subscriber));
        if (backendSubscribers.size === 0) {
          emitMockEvent("code-pulse://monitor-state", { projectId: 42, active: false });
        }
        return undefined;
      }
      if (name === "get_code_pulse_monitoring_state") {
        const active = backendSubscribers.size > 0;
        return { active, snapshot: active ? makeSnapshot(42) : null };
      }
      if (name === "stop_code_pulse_monitoring") {
        backendSubscribers.clear();
        emitMockEvent("code-pulse://monitor-state", { projectId: 42, active: false });
        return undefined;
      }
      return undefined;
    });
    tauriMocks.onListen.mockImplementation(async (event: string, handler: (p: unknown) => void) => {
      let set = listenHandlers.get(event);
      if (!set) {
        set = new Set();
        listenHandlers.set(event, set);
      }
      set.add(handler);
      return () => {
        set.delete(handler);
      };
    });
    Card = loadComponent();
  });

  it("仅点击拖拽区不移动窗口，按住拖动按偏移移动，按钮区域点击不触发拖拽且小白条 hover 类不变", async () => {
    const view = mountStandalone();
    try {
      await flush();
      const topbar = view.topbar(),
        onPointerDown = topbar.props.onPointerdown as (e: unknown) => void,
        handle = findAll(view.root, (n) => classOf(n).includes("code-pulse-drag-handle"))[0]!;

      expect(topbar.props["data-tauri-drag-region"]).toBeUndefined();
      expect(classOf(topbar)).not.toContain("app-drag-region");
      const handleClasses = classOf(handle).split(/\s+/);
      expect(handleClasses).toContain("opacity-0");
      expect(handleClasses).toContain("group-hover:opacity-100");
      expect(handleClasses).toContain("group-focus-within:opacity-100");
      expect(handleClasses).toContain("left-1/2");
      expect(handleClasses).toContain("-translate-x-1/2");

      const bareTarget = { closest: () => null },
        dragEvent = (x: number, y: number) => ({
          button: 0,
          buttons: 1,
          pointerId: 1,
          screenX: x,
          screenY: y,
          target: bareTarget,
          currentTarget: null,
          preventDefault: () => {},
        });

      // 1) 纯点击不移动
      onPointerDown(dragEvent(100, 100));
      fakeWindow.dispatch("pointerup", { pointerId: 1, type: "pointerup" });
      await flush();
      expect(setPositionMock).not.toHaveBeenCalled();

      // 2) 按住拖动：origin 物理 (400,200)/scale 2 = 逻辑 (200,100)，位移 (+40,+30) => (240,130)
      onPointerDown(dragEvent(100, 100));
      fakeWindow.dispatch("pointermove", { ...dragEvent(140, 130), type: "pointermove" });
      fakeWindow.dispatch("pointerup", { pointerId: 1, type: "pointerup" });
      await flush();
      expect(setPositionMock).toHaveBeenCalledTimes(1);
      expect(setPositionMock.mock.calls[0]![0]).toMatchObject({ x: 240, y: 130 });
      expect(fakeWindow.listenerCount("pointermove")).toBe(0);

      // 3) 在置顶按钮上按下不触发拖拽，置顶点击本身仍生效
      setPositionMock.mockClear();
      const pinBtn = findAll(
        view.root,
        (n) => n.props["aria-label"] === "codePulse.alwaysOnTop",
      )[0]!;
      onPointerDown({
        ...dragEvent(400, 20),
        target: { closest: () => ({ tagName: "BUTTON" }) },
      });
      fakeWindow.dispatch("pointermove", { pointerId: 1, buttons: 1, screenX: 450, screenY: 60 });
      fakeWindow.dispatch("pointerup", { pointerId: 1 });
      await (pinBtn.props.onClick as () => Promise<void>)();
      await flush();
      expect(setPositionMock).not.toHaveBeenCalled();
      expect(setAlwaysOnTopMock).toHaveBeenCalledWith(false);
    } finally {
      view.unmount();
    }
  });

  it("点击事件节点弹层完整换行显示长提交日志、不含路径，数值 tooltip 不受影响", async () => {
    const view = mountStandalone();
    try {
      await flush();
      const longCommit: CodePulseMarker = {
          id: "m-long",
          kind: "commit",
          timestampMs: 1_700_000_000_000,
          detail: `fix: ${"超长提交日志内容必须完整保留".repeat(25)}`,
          branch: "feat/hidden-branch",
          worktreePath: "/secret/path/to/repomeow-worktree",
        },
        echart = findAll(view.root, (n) => n.props["data-testid"] === "mock-echart")[0]!,
        onChartClick = echart.props.onChartClick as (payload: unknown) => void;

      onChartClick({
        seriesId: "pulse-markers",
        data: { marker: longCommit, markers: [longCommit] },
        event: { offsetX: 50, offsetY: 30 },
      });
      await nextTick();

      const popovers = findAll(
        view.root,
        (n) => n.props["data-testid"] === "code-pulse-marker-popover",
      );
      expect(popovers).toHaveLength(1);
      const popover = popovers[0]!,
        allText = findAll(popover, (n) => n.tag === "#text")
          .map((n) => String(n.props.text ?? ""))
          .join(" ");

      // 完整日志一字不差，无省略号/截断；不含路径或分支
      expect(allText).toContain(longCommit.detail);
      expect(longCommit.detail.length).toBeGreaterThan(300);
      expect(allText).not.toContain("…");
      expect(allText).not.toContain("/secret/path");
      expect(allText).not.toContain("feat/hidden-branch");
      // 标题是「代码提交」的 i18n key
      expect(allText).toContain("codePulse.markers.commit");

      // 弹层内没有任何 truncate / line-clamp / overflow-hidden 文本裁切类，且显式 anywhere 换行
      const paragraphs = findAll(popover, (n) => n.tag === "p");
      expect(paragraphs).toHaveLength(1);
      for (const node of findAll(popover, () => true)) {
        const cls = classOf(node);
        expect(cls).not.toContain("truncate");
        expect(cls).not.toContain("line-clamp");
      }
      const pStyle = paragraphs[0]!.props.style as Record<string, string>;
      expect(pStyle.overflowWrap).toBe("anywhere");
      expect(pStyle.whiteSpace).toBe("pre-wrap");

      // 点击非节点区域关闭弹层
      onChartClick({ seriesId: "pulse-candles" });
      await nextTick();
      expect(
        findAll(view.root, (n) => n.props["data-testid"] === "code-pulse-marker-popover"),
      ).toHaveLength(0);
    } finally {
      view.unmount();
    }
  });

  it("浮窗内点击开启/关闭后按钮、空态提示与后端实际订阅状态一致", async () => {
    const view = mountStandalone();
    try {
      await flush();
      // 初始自动订阅成功：显示停止监听，后端订阅集合非空
      expect(backendSubscribers.size).toBe(1);
      expect(view.toggleBtn().props["aria-pressed"]).toBe(true);
      expect(view.toggleBtn().props["aria-label"]).toBe("codePulse.stopWatching");

      // 点击停止：立即变未开启，后端退订完成
      await (view.toggleBtn().props.onClick as () => Promise<void>)();
      await flush();
      expect(backendSubscribers.size).toBe(0);
      expect(view.toggleBtn().props["aria-pressed"]).toBe(false);
      expect(view.toggleBtn().props["aria-label"]).toBe("codePulse.start");
      expect(buttonTexts(view.root)).toContain("codePulse.start");
      expect(findAll(view.root, (n) => n.props["data-testid"] === "mock-echart")).toHaveLength(0);

      // 点击开启恢复监听：按钮与图表同步恢复，后端重新订阅
      const startBtn = findAll(
        view.root,
        (n) =>
          n.tag === "button" &&
          findAll(n, (c) => c.tag === "#text").some((t) =>
            String(t.props.text ?? "").includes("codePulse.start"),
          ),
      )[0]!;
      void (startBtn.props.onClick as () => Promise<void>)();
      // 点击后同步更新状态（nextTick 后渲染到 DOM props）
      await nextTick();
      expect(view.toggleBtn().props["aria-pressed"]).toBe(true);
      await flush();
      expect(backendSubscribers.size).toBe(1);
      expect(view.toggleBtn().props["aria-label"]).toBe("codePulse.stopWatching");
      expect(buttonTexts(view.root)).not.toContain("codePulse.start");

      // 连续快速开关再开启，后端与界面最终仍保持一致
      (view.toggleBtn().props.onClick as () => void)();
      (view.toggleBtn().props.onClick as () => void)();
      await flush();
      expect(backendSubscribers.size === 1).toBe(view.toggleBtn().props["aria-pressed"] === true);
    } finally {
      view.unmount();
    }
  });
  it("跨窗口 UI：浮窗开启→项目页卡片变监听中并显示图表；任一端停止→两端同步未监听；dispose 不误杀", async () => {
    const cardView = mountCardView(false),
      floatView = mountCardView(true);
    try {
      await flush();
      // 初始两端都在监听（standalone 自动开启广播了 active=true，卡片被动跟随）
      expect(backendSubscribers.size).toBe(1);
      expect(cardView.toggleBtn().props["aria-label"]).toBe("codePulse.stopWatching");
      expect(cardView.toggleBtn().props["aria-pressed"]).toBe(true);
      expect(findAll(cardView.root, (n) => n.props["data-testid"] === "mock-echart")).toHaveLength(
        1,
      );

      // 任一端点击停止（卡片停止）→ 两端同步变未监听且显示开启监听入口
      await (cardView.toggleBtn().props.onClick as () => Promise<void>)();
      await flush();
      expect(backendSubscribers.size).toBe(0);
      expect(cardView.toggleBtn().props["aria-pressed"]).toBe(false);
      expect(floatView.toggleBtn().props["aria-pressed"]).toBe(false);
      expect(floatView.toggleBtn().props["aria-label"]).toBe("codePulse.start");
      expect(buttonTexts(cardView.root)).toContain("codePulse.start");

      // 从卡片重新开启 → 浮窗同步恢复监听中
      await (cardView.toggleBtn().props.onClick as () => Promise<void>)();
      await flush();
      expect(backendSubscribers.size).toBe(1);
      expect(cardView.toggleBtn().props["aria-pressed"]).toBe(true);
      expect(floatView.toggleBtn().props["aria-pressed"]).toBe(true);

      // 关闭浮窗（unmount）→ 不误杀项目页卡片仍在持有的监听
      floatView.unmount();
      await flush();
      expect(backendSubscribers.size).toBe(1);
      expect(cardView.toggleBtn().props["aria-label"]).toBe("codePulse.stopWatching");
    } finally {
      cardView.unmount();
    }
  });
});
