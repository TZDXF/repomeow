import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";
import { createRenderer, defineComponent, h, nextTick, ref, type App, type Component } from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
import type { CodePulseCandle, CodePulseMarker, CodePulseSnapshot, Project } from "@/types";

// vitest node 环境无 DOM：沿用 CodePulseCardNarrow.test.ts 的客户端 SFC 编译 + 自定义 renderer，
// 挂载真实模板与 setup 逻辑，验证平移响应式视口、底部跨度控件与缩放拖拽的异步边界。
interface CommonJsModule {
  exports: Record<string, unknown>;
}

interface TestNode {
  tag: string;
  props: Record<string, unknown>;
  children: TestNode[];
  parent: TestNode | null;
  clientWidth: number;
  setPointerCapture?: (id: number) => void;
  hasPointerCapture?: (id: number) => boolean;
  releasePointerCapture?: (id: number) => void;
}

interface ResizeWindowMock {
  label: string;
  close: ReturnType<typeof vi.fn>;
  setAlwaysOnTop: ReturnType<typeof vi.fn>;
  isAlwaysOnTop: () => Promise<boolean>;
  scaleFactor: () => Promise<number>;
  innerSize: () => Promise<{ width: number; height: number }>;
  setSize: ReturnType<typeof vi.fn>;
}

const nodeRequire = createRequire(import.meta.url),
  MIN = 60_000,
  T0 = Math.floor(1_700_000_000_000 / MIN) * MIN,
  LATEST = T0 + 240 * MIN,
  SPAN = DEFAULT_WINDOW_SPAN_MS;

let snapshotRef: ReturnType<typeof ref<CodePulseSnapshot | null>>,
  chartEmit: ((payload: unknown) => void) | null,
  resizeWindowMock: ResizeWindowMock,
  closeMock: ReturnType<typeof vi.fn>,
  setAlwaysOnTopMock: ReturnType<typeof vi.fn>,
  setSizeMock: ReturnType<typeof vi.fn>;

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
    dispatch(type: string, event: Record<string, unknown> = {}) {
      for (const fn of [...(listeners.get(type) ?? [])]) {
        fn(event);
      }
    },
    listenerCount(type: string) {
      return listeners.get(type)?.size ?? 0;
    },
  };
}

let fakeWindow: ReturnType<typeof makeFakeWindow>;

function loadComponent(): Component {
  const filename = new URL("./CodePulseCard.vue", import.meta.url).pathname,
    source = readFileSync(filename, "utf8"),
    { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "code-pulse-card-behavior-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "code-pulse-card-behavior-test",
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText,
    iconStub = defineComponent({
      setup: () => () => h("svg", { "aria-hidden": "true" }),
    }),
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
    EChartStub = defineComponent({
      props: { option: { type: Object, required: true } },
      emits: ["datazoom"],
      setup(props, { emit }) {
        chartEmit = (payload: unknown) => emit("datazoom", payload);
        return () => h("div", { "data-testid": "mock-echart", chartOption: props.option });
      },
    }),
    stubs: Record<string, unknown> = {
      vue: nodeRequire("vue"),
      "vue-i18n": {
        useI18n: () => ({
          t: (key: string, params?: { mode?: string }) =>
            params?.mode ? `${key}(${params.mode})` : key,
        }),
      },
      "@tauri-apps/api/window": {
        getCurrentWindow: () => resizeWindowMock,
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
      "@/components/common/EChart.vue": { __esModule: true, default: EChartStub },
      "@/components/ui/button": { Button: ButtonStub },
      "@/composables/useChartTheme": { useChartTheme: () => ({ themeStamp: ref(0) }) },
      "@/composables/useCodePulseMonitor": {
        useCodePulseMonitor: () => ({
          enabled: ref(true),
          snapshot: snapshotRef,
          loading: ref(false),
          errorMessage: ref(""),
          toggleMonitoring: async () => {},
        }),
      },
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
      "@/lib/format": { formatTimeWithSeconds: (ts: number) => String(ts) },
      "@/lib/titlebar": {
        CODE_PULSE_COMPACT_RIGHT_INSET_PX,
        TITLEBAR_EDGE_INSET_PX,
        isCodePulseCompactToolbar,
      },
      "@/lib/tauri": { cmd: async () => undefined },
      "@/lib/window-drag": { startWindowDrag },
    },
    requireStub = (id: string) => {
      if (!(id in stubs)) {
        throw new Error(`未预期的模块依赖: ${id}`);
      }
      return stubs[id];
    },
    mod: CommonJsModule = { exports: {} };

  runInNewContext(js, {
    module: mod,
    exports: mod.exports,
    require: requireStub,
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

function textOf(node: TestNode): string {
  if (node.tag === "#text") {
    return String(node.props.text ?? "");
  }
  return node.children.map(textOf).join("");
}

function candlesWithChurn(fromMinute: number, toMinute: number, base: number): CodePulseCandle[] {
  const candles: CodePulseCandle[] = [];
  for (let i = 0; i <= 240; i++) {
    const churn = i >= fromMinute && i <= toMinute ? 2 : 0;
    candles.push({
      timestampMs: T0 + i * MIN,
      open: base + i,
      close: base + i + churn,
      low: base + i,
      high: base + i + churn,
      added: churn,
      removed: 0,
    });
  }
  return candles;
}

function makeSnapshot(): CodePulseSnapshot {
  const latest = LATEST,
    // 四个互不重叠的 30 分钟窗口（末端距最新 20/60/100/140 分钟）各放 40/30/20/10 个独立簇（间距 42s > 聚合阈值 40.9s）。
    bands = [
      { end: latest - 20 * MIN, count: 40 },
      { end: latest - 60 * MIN, count: 30 },
      { end: latest - 100 * MIN, count: 20 },
      { end: latest - 140 * MIN, count: 10 },
    ],
    markers: CodePulseMarker[] = bands.flatMap((band, bandIndex) => {
      const start = band.end - SPAN + MIN;
      return Array.from({ length: band.count }, (_, i) => ({
        id: `band-${bandIndex}-${i}`,
        kind: "commit" as const,
        timestampMs: start + i * 42_000,
        detail: `band ${bandIndex} #${i}`,
        worktreePath: "/repo",
        branch: "main",
      }));
    });
  const aggregateCandles = candlesWithChurn(0, 240, 1000);
  return {
    projectId: 42,
    projectName: "demo",
    rootPath: "/repo",
    updatedAtMs: latest,
    totalLines: 2000,
    codeFiles: 10,
    netLines: 10,
    sessionAdded: 20,
    sessionRemoved: 10,
    worktrees: [],
    series: [
      {
        id: "all",
        label: "all",
        branch: null,
        path: null,
        isMain: true,
        totalLines: 2000,
        codeFiles: 10,
        netLines: 10,
        candles: aggregateCandles,
      },
      {
        id: "/repo/wt-w2",
        label: "wt-w2",
        branch: "feat/w2",
        path: "/repo/wt-w2",
        isMain: false,
        totalLines: 200,
        codeFiles: 2,
        netLines: 4,
        candles: candlesWithChurn(150, 220, 100), // 覆盖 W1 (190..220) 与 W2 (150..180)
      },
      {
        id: "/repo/wt-w4",
        label: "wt-w4",
        branch: "feat/w4",
        path: "/repo/wt-w4",
        isMain: false,
        totalLines: 150,
        codeFiles: 2,
        netLines: 4,
        candles: candlesWithChurn(70, 135, 80), // 覆盖 W3 (110..140) 与 W4 (70..100)
      },
    ],
    markers,
  };
}

interface ChartOptionLike {
  xAxis: { min: number; max: number };
  grid: { top: number };
  dataZoom: Record<string, unknown>[];
  series: { id?: string; type: string; data: unknown[] }[];
}

describe("CodePulseCard 平移视口、底部跨度控件与异步缩放拖拽", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    fakeWindow = makeFakeWindow();
    snapshotRef = ref<CodePulseSnapshot | null>(makeSnapshot());
    chartEmit = null;
    closeMock = vi.fn();
    setAlwaysOnTopMock = vi.fn(async () => {});
    setSizeMock = vi.fn();
    resizeWindowMock = {
      label: "code-pulse-42",
      close: closeMock,
      setAlwaysOnTop: setAlwaysOnTopMock,
      isAlwaysOnTop: async () => true,
      scaleFactor: () => new Promise((resolve) => setTimeout(() => resolve(2), 15)),
      innerSize: () =>
        new Promise((resolve) => setTimeout(() => resolve({ width: 1040, height: 680 }), 15)),
      setSize: setSizeMock,
    };
    vi.stubGlobal("window", fakeWindow);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  function mountCard() {
    const Card = loadComponent(),
      root: TestNode = { tag: "root", props: {}, children: [], parent: null, clientWidth: 520 },
      app: App = renderer.createApp(
        h(Card, { project: { id: 42, name: "demo" } as Project, standalone: true }),
      );
    app.mount(root);
    const chartNode = () => findAll(root, (n) => n.props["data-testid"] === "mock-echart")[0]!,
      chartOption = () => chartNode().props.chartOption as ChartOptionLike;
    return { root, app, chartOption, unmount: () => app.unmount() };
  }

  it("standalone 跨度档位位于图表底部文档流，支持换行且不在顶部顶栏遮挡区", async () => {
    const view = mountCard();
    try {
      await nextTick();
      const spanControls = findAll(
          view.root,
          (n) => n.props["data-testid"] === "code-pulse-span-controls",
        ),
        presets = findAll(view.root, (n) => n.props["data-testid"] === "code-pulse-span-preset"),
        topbar = findAll(view.root, (n) => classOf(n).includes("code-pulse-topbar"))[0]!;
      expect(spanControls).toHaveLength(1);
      expect(classOf(spanControls[0]!)).not.toContain("absolute");
      expect(classOf(spanControls[0]!)).toContain("flex-wrap");
      expect(classOf(spanControls[0]!)).toContain("shrink-0");
      expect(presets.map((n) => textOf(n))).toEqual(["15m", "30m", "1h", "3h"]);
      expect(classOf(topbar)).toContain("absolute");
      expect(classOf(topbar)).toContain("h-9");
      expect(
        findAll(topbar, (n) => n.props["data-testid"] === "code-pulse-span-controls"),
      ).toHaveLength(0);

      // 跨度控件排在 EChart 画布容器之后（底部文档流），option 网格顶部不再为悬浮控件留 44px 空白。
      const chartWrapper = spanControls[0]!.parent!.children.find((child) =>
        child.children.some((n) => n.props["data-testid"] === "mock-echart"),
      )!;
      expect(
        spanControls[0]!.parent!.children.indexOf(spanControls[0]!) >
          spanControls[0]!.parent!.children.indexOf(chartWrapper),
      ).toBe(true);
      expect(view.chartOption().grid.top).toBe(28);

      // 点击档位按钮触发真实的 selectSpanPreset，30m -> 15m。
      (presets[0]!.props.onClick as () => void)();
      await nextTick();
      expect(view.chartOption().dataZoom[0].minValueSpan).toBe(15 * MIN);
      expect(view.chartOption().dataZoom[0].maxValueSpan).toBe(15 * MIN);
    } finally {
      view.unmount();
    }
  });

  it("连续四次历史平移实时更新事件标记与 split 活跃列表，跨度固定且不跳回最新", async () => {
    const view = mountCard();
    try {
      await nextTick();
      // 切到 split，验证活跃 worktree 随平移窗口变化。
      const splitButton = findAll(
        view.root,
        (n) => n.tag === "button" && textOf(n) === "codePulse.modeSplit",
      )[0]!;
      (splitButton.props.onClick as () => void)();
      await nextTick();

      const expectedCounts = [40, 30, 20, 10],
        agos = [20, 60, 100, 140];
      for (let i = 0; i < agos.length; i++) {
        const agoMs = agos[i]! * MIN,
          expectedEnd = LATEST - agoMs,
          expectedStart = expectedEnd - SPAN,
          optionBefore = view.chartOption(),
          domainSpan = optionBefore.xAxis.max - optionBefore.xAxis.min;
        // 交替模拟 ECharts inside 滚轮/拖拽发出的 batch 百分比事件与 dispatchAction 的 value 事件。
        if (i % 2 === 0) {
          chartEmit!({
            type: "datazoom",
            batch: [
              {
                start: ((expectedStart - optionBefore.xAxis.min) / domainSpan) * 100,
                end: ((expectedEnd - optionBefore.xAxis.min) / domainSpan) * 100,
              },
            ],
          });
        } else {
          chartEmit!({ type: "datazoom", startValue: expectedStart, endValue: expectedEnd });
        }
        await vi.advanceTimersByTimeAsync(65);
        await nextTick();

        const option = view.chartOption(),
          scatter = option.series.find((s) => s.type === "scatter")!,
          lineIds = option.series.filter((s) => s.type === "line").map((s) => s.id);
        expect(scatter.data.length, `窗口末端距最新 ${agos[i]}m 的事件簇数`).toBe(
          expectedCounts[i],
        );
        for (const item of scatter.data as { value: [number, number] }[]) {
          expect(item.value[0]).toBeGreaterThanOrEqual(
            (option.dataZoom[0].endValue as number) - SPAN,
          );
          expect(item.value[0]).toBeLessThanOrEqual(option.dataZoom[0].endValue as number);
        }
        const actualEnd = option.dataZoom[0].endValue as number,
          actualStart = option.dataZoom[0].startValue as number;
        expect(Math.abs(actualEnd - expectedEnd)).toBeLessThan(5);
        expect(actualEnd - actualStart).toBeCloseTo(SPAN, 6);
        expect(option.dataZoom[0].minValueSpan).toBe(SPAN);
        expect(option.dataZoom[0].maxValueSpan).toBe(SPAN);
        expect(actualEnd).toBeLessThan(LATEST); // 保持历史窗口，绝不跳回最新

        // 活跃 worktree 列表随历史视口实时切换（wt-w2 在 W1/W2 活跃，wt-w4 在 W3/W4 活跃）。
        expect(lineIds.includes("pulse-line-/repo/wt-w2")).toBe(i < 2);
        expect(lineIds.includes("pulse-line-/repo/wt-w4")).toBe(i >= 2);
      }

      // 「回到最新」恢复跟随最新并更新标记，不会被残留节流任务覆盖（先切回 merged 保证最新窗口有序列）。
      const mergedButton = findAll(
        view.root,
        (n) => n.tag === "button" && textOf(n) === "codePulse.modeMerged",
      )[0]!;
      (mergedButton.props.onClick as () => void)();
      await nextTick();
      const backButton = findAll(
        view.root,
        (n) => n.props["data-testid"] === "code-pulse-back-to-latest",
      )[0]!;
      (backButton.props.onClick as () => void)();
      await vi.advanceTimersByTimeAsync(100);
      await nextTick();
      expect(view.chartOption().dataZoom[0].endValue).toBe(LATEST);
      const latestWindowZoom = view.chartOption().dataZoom[0];
      expect(Number(latestWindowZoom.endValue) - Number(latestWindowZoom.startValue)).toBe(SPAN);
    } finally {
      view.unmount();
    }
  });

  it("右下角缩放拖拽在 IPC 延迟下同步捕获句柄，提前释放与卸载均不抛 TypeError", async () => {
    const view = mountCard();
    try {
      await nextTick();
      const handle = findAll(view.root, (n) => classOf(n).includes("cursor-nwse-resize"))[0]!;
      const capture = vi.fn(),
        release = vi.fn();
      handle.setPointerCapture = capture;
      handle.hasPointerCapture = () => true;
      handle.releasePointerCapture = release;

      let targetReads = 0;
      const pointerEvent: Record<string, unknown> = {
        pointerId: 7,
        screenX: 500,
        screenY: 320,
        preventDefault: vi.fn(),
        stopPropagation: vi.fn(),
      };
      Object.defineProperty(pointerEvent, "currentTarget", {
        get() {
          targetReads++;
          return targetReads === 1 ? handle : null;
        },
      });

      (handle.props.onPointerdown as (ev: unknown) => void)(pointerEvent);
      expect(capture).toHaveBeenCalledWith(7);
      expect(targetReads).toBe(1); // await 前已同步取出

      // scaleFactor/innerSize 尚未返回时的移动忽略，不报错也不提前 setSize。
      fakeWindow.dispatch("pointermove", { screenX: 520, screenY: 330 });
      expect(setSizeMock).not.toHaveBeenCalled();

      await vi.advanceTimersByTimeAsync(40);
      fakeWindow.dispatch("pointermove", { screenX: 560, screenY: 360 });
      expect(setSizeMock).toHaveBeenCalledTimes(1);
      expect(setSizeMock.mock.calls[0]![0]).toMatchObject({ width: 580, height: 380 });

      // pointerup 正常收尾，后续 move 不再触发 setSize；重复释放也幂等。
      fakeWindow.dispatch("pointerup");
      fakeWindow.dispatch("pointercancel");
      expect(fakeWindow.listenerCount("pointermove")).toBe(0);
      expect(fakeWindow.listenerCount("pointerup")).toBe(0);
      fakeWindow.dispatch("pointermove", { screenX: 900, screenY: 900 });
      expect(setSizeMock).toHaveBeenCalledTimes(1);
      expect(targetReads).toBe(1);

      // 第二次拖拽在 await 期间窗口 blur 提前释放：迟到结果不得启动 resize，也不抛错。
      targetReads = 0;
      (handle.props.onPointerdown as (ev: unknown) => void)(pointerEvent);
      fakeWindow.dispatch("blur");
      await vi.advanceTimersByTimeAsync(40);
      fakeWindow.dispatch("pointermove", { screenX: 600, screenY: 400 });
      expect(setSizeMock).toHaveBeenCalledTimes(1);

      // 第三次拖拽组件在 IPC 未完成时卸载：onBeforeUnmount 清理监听，promise resolve 后不触碰已失效句柄。
      targetReads = 0;
      (handle.props.onPointerdown as (ev: unknown) => void)(pointerEvent);
      view.unmount();
      await vi.advanceTimersByTimeAsync(40);
      fakeWindow.dispatch("pointermove", { screenX: 700, screenY: 450 });
      expect(setSizeMock).toHaveBeenCalledTimes(1);
      expect(fakeWindow.listenerCount("pointermove")).toBe(0);
    } finally {
      view.unmount();
    }
  });
});
