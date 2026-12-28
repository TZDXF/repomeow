import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";
import { createRenderer, defineComponent, h, nextTick, ref, type App, type Component } from "vue";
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
  CODE_PULSE_COMPACT_ACTION_BUTTON_PX,
  CODE_PULSE_COMPACT_RIGHT_INSET_PX,
  CODE_PULSE_TOOLBAR_COMPACT_BREAKPOINT_PX,
  TITLEBAR_EDGE_INSET_PX,
  codePulseCompactToolbarFit,
  isCodePulseCompactToolbar,
} from "@/lib/titlebar";
import { startWindowDrag } from "@/lib/window-drag";
import type { Project } from "@/types";

// vitest node 环境默认将 .vue 编译为 SSR render；与 ComposePortList.test.ts 相同，
// 这里按客户端模式编译真实 SFC 并交给自定义 renderer 挂载，验证模板渲染与点击/缩放交互。
interface CommonJsModule {
  exports: Record<string, unknown>;
}

const nodeRequire = createRequire(import.meta.url);

const env = {
  macOS: true,
  zoomPercent: 200,
  cssWidth: 138,
};

let closeMock: ReturnType<typeof vi.fn>, setAlwaysOnTopMock: ReturnType<typeof vi.fn>;

function loadComponent(): Component {
  const filename = new URL("./CodePulseCard.vue", import.meta.url).pathname,
    source = readFileSync(filename, "utf8"),
    { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "code-pulse-card-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "code-pulse-card-test",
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
          h(
            "button",
            {
              ...attrs,
              type: "button",
              "data-size": props.size,
            },
            slots.default?.(),
          );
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
        getCurrentWindow: () => ({
          label: "code-pulse-42",
          close: closeMock,
          setAlwaysOnTop: setAlwaysOnTopMock,
          isAlwaysOnTop: async () => true,
        }),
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
        default: defineComponent({ setup: () => () => h("div") }),
      },
      "@/components/ui/button": { Button: ButtonStub },
      "@/composables/useChartTheme": { useChartTheme: () => ({ themeStamp: ref(0) }) },
      "@/composables/useCodePulseMonitor": {
        useCodePulseMonitor: () => ({
          enabled: ref(true),
          snapshot: ref(null),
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
      "@/lib/format": { formatTimeWithSeconds: () => "12:00:00" },
      "@/lib/platform": { isMacOS: () => env.macOS },
      "@/lib/titlebar": {
        CODE_PULSE_COMPACT_RIGHT_INSET_PX,
        TITLEBAR_EDGE_INSET_PX,
        isCodePulseCompactToolbar,
      },
      "@/lib/tauri": { cmd: async () => undefined },
      "@/lib/window-drag": { startWindowDrag },
      "@/stores/settings": { useSettingsStore: () => ({ uiZoomPercent: env.zoomPercent }) },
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
    ResizeObserver: MockResizeObserver,
  });
  return mod.exports.default as Component;
}

interface TestNode {
  tag: string;
  props: Record<string, unknown>;
  children: TestNode[];
  parent: TestNode | null;
  clientWidth: number;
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
  createElement: (tag) => ({
    tag,
    props: {},
    children: [],
    parent: null,
    clientWidth: env.cssWidth,
  }),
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
  if (value && typeof value === "object") {
    return Object.entries(value)
      .filter(([, enabled]) => Boolean(enabled))
      .map(([key]) => key)
      .join(" ");
  }
  return "";
}

function styleOf(node: TestNode): Record<string, string> {
  return (node.props.style ?? {}) as Record<string, string>;
}

class MockResizeObserver {
  static instances: MockResizeObserver[] = [];
  disconnected = false;
  private readonly callback: ResizeObserverCallback;
  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    MockResizeObserver.instances.push(this);
  }
  observe() {}
  unobserve() {}
  disconnect() {
    this.disconnected = true;
  }
  trigger() {
    this.callback([], this as unknown as ResizeObserver);
  }
}

describe("CodePulseCard 极窄悬浮窗工具栏可达性", () => {
  let Card: Component;

  function mountCard() {
    const root: TestNode = {
      tag: "root",
      props: {},
      children: [],
      parent: null,
      clientWidth: env.cssWidth,
    };
    const project = { id: 42, name: "demo" } as Project,
      app: App = renderer.createApp(h(Card, { project, standalone: true }));
    app.mount(root);
    const view = {
      root,
      unmount: () => app.unmount(),
      shell: () => {
        const found = findAll(root, (node) => classOf(node).includes("code-pulse-shell"));
        expect(found).toHaveLength(1);
        return found[0]!;
      },
      toolbar: () => {
        const found = findAll(root, (node) => classOf(node).includes("code-pulse-toolbar"));
        expect(found).toHaveLength(1);
        return found[0]!;
      },
      handles: () => findAll(root, (node) => classOf(node).includes("code-pulse-drag-handle")),
      setWidth: async (width: number) => {
        env.cssWidth = width;
        view.toolbar().clientWidth = width;
        for (const instance of MockResizeObserver.instances) {
          if (!instance.disconnected) {
            instance.trigger();
          }
        }
        await nextTick();
      },
    };
    return view;
  }

  beforeEach(() => {
    env.macOS = true;
    env.zoomPercent = 200;
    env.cssWidth = 138;
    closeMock = vi.fn();
    setAlwaysOnTopMock = vi.fn(async () => {});
    MockResizeObserver.instances = [];
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
    Card = loadComponent();
  });

  it("280pt 窗宽 + 200% 缩放（约 138 CSS px 内容宽）下无 84px 左留白且紧凑控件单行可达", async () => {
    const view = mountCard();
    try {
      await nextTick();
      const toolbar = view.toolbar(),
        fit = codePulseCompactToolbarFit(toolbar.clientWidth, TITLEBAR_EDGE_INSET_PX);

      // 无边框无交通灯：macOS 在 200% 缩放下左内边距同样只有 12px，右内边距收紧为 4px
      expect(styleOf(toolbar).paddingLeft).toBe("12px");
      expect(styleOf(toolbar).paddingRight).toBe("4px");
      expect(classOf(toolbar)).toContain("flex-wrap");

      // 纯几何预算：去掉 84px 左安全距后，138 CSS px 下模式图标与右侧按钮组即可单行放下
      expect(fit.fits).toBe(true);
      expect(fit.leadInsetPx).toBe(12);
      expect(fit.modeWidthPx + fit.actionsWidthPx).toBeLessThanOrEqual(fit.availableContentPx);
      const rowContentRight = toolbar.clientWidth - fit.rightInsetPx,
        modeLeft = fit.leadInsetPx,
        actionsLeft = rowContentRight - fit.actionsWidthPx;
      expect(modeLeft + fit.modeWidthPx).toBeLessThan(actionsLeft);

      // 极窄紧凑宽度下不渲染小白条，避免与工具栏按钮挤在一起
      expect(view.handles()).toHaveLength(0);

      // 紧凑模式按钮：带 tooltip / aria-label，点击在 merged ↔ split 间循环切换
      const compactButtons = findAll(
        view.root,
        (node) => node.props["data-testid"] === "code-pulse-compact-mode",
      );
      expect(compactButtons).toHaveLength(1);
      const compactMode = compactButtons[0]!;
      expect(compactMode.props["aria-label"]).toBeTruthy();
      expect(compactMode.props.title).toBe(compactMode.props["aria-label"]);
      expect(String(compactMode.props["aria-label"])).toContain("codePulse.modeMerged");

      (compactMode.props.onClick as () => void)();
      await nextTick();
      expect(String(compactMode.props["aria-label"])).toContain("codePulse.modeSplit");
      (compactMode.props.onClick as () => void)();
      await nextTick();
      expect(String(compactMode.props["aria-label"])).toContain("codePulse.modeMerged");

      // 置顶与关闭按钮在紧凑态仍为 icon-xs 尺寸，渲染在右侧且事件可触发
      const pinButtons = findAll(
          view.root,
          (node) => node.props["aria-label"] === "codePulse.alwaysOnTop",
        ),
        closeButtons = findAll(view.root, (node) => node.props["aria-label"] === "common.close");
      expect(pinButtons).toHaveLength(1);
      expect(closeButtons).toHaveLength(1);
      expect(pinButtons[0]!.props["data-size"]).toBe("icon-xs");
      expect(closeButtons[0]!.props["data-size"]).toBe("icon-xs");
      expect(CODE_PULSE_COMPACT_ACTION_BUTTON_PX).toBe(24);

      (pinButtons[0]!.props.onClick as () => void)();
      await nextTick();
      expect(setAlwaysOnTopMock).toHaveBeenCalledWith(false);
      (closeButtons[0]!.props.onClick as () => void)();
      expect(closeMock).toHaveBeenCalledTimes(1);

      // 窗口拉宽后自动恢复完整双按钮模式组
      await view.setWidth(520);
      expect(
        findAll(view.root, (node) => node.props["data-testid"] === "code-pulse-compact-mode"),
      ).toHaveLength(0);
      const fullModeButtons = findAll(
        view.toolbar(),
        (node) =>
          node.tag === "button" &&
          typeof node.props["aria-pressed"] === "boolean" &&
          node.props["data-size"] === undefined,
      );
      expect(fullModeButtons).toHaveLength(2);
      expect(styleOf(view.toolbar()).paddingLeft).toBe("12px");
      expect(styleOf(view.toolbar()).paddingRight).toBe("12px");
      expect(classOf(view.toolbar())).toContain("h-9");
      expect(classOf(view.toolbar())).not.toContain("flex-wrap");
    } finally {
      view.unmount();
    }
  });

  it("Windows/Linux 与 macOS 在 138 CSS px 下左内边距均为 12px，紧凑控件单行容纳", () => {
    for (const macOS of [false, true]) {
      env.macOS = macOS;
      const view = mountCard();
      try {
        const toolbar = view.toolbar(),
          fit = codePulseCompactToolbarFit(toolbar.clientWidth, TITLEBAR_EDGE_INSET_PX);
        expect(styleOf(toolbar).paddingLeft).toBe("12px");
        expect(styleOf(toolbar).paddingRight).toBe("4px");
        expect(fit.fits).toBe(true);
        expect(fit.modeWidthPx + fit.actionsWidthPx).toBeLessThanOrEqual(fit.availableContentPx);
      } finally {
        view.unmount();
      }
    }
  });

  it("紧凑宽度预算(12px 左内边距)覆盖 136px 至紧凑阈值前，均单行可容纳", () => {
    for (const width of [136, 137, 138, 140, 160, 200, 280, 300, 359]) {
      const lead = TITLEBAR_EDGE_INSET_PX,
        fit = codePulseCompactToolbarFit(width, lead);
      expect(isCodePulseCompactToolbar(width)).toBe(true);
      expect(lead).toBe(12);
      expect(fit.fits).toBe(true);
      expect(fit.availableContentPx).toBe(width - 12 - CODE_PULSE_COMPACT_RIGHT_INSET_PX);
      expect(fit.modeWidthPx + fit.actionsWidthPx).toBeLessThanOrEqual(fit.availableContentPx);
    }
  });

  it("正常宽度下小白条默认透明、group-hover/focus-within 可见且居中，不碰左右按钮", async () => {
    for (const macOS of [true, false]) {
      env.macOS = macOS;
      env.zoomPercent = 200;
      env.cssWidth = 520;
      const view = mountCard();
      try {
        await nextTick();
        expect(classOf(view.shell()).split(/\s+/)).toContain("group");
        expect(isCodePulseCompactToolbar(CODE_PULSE_TOOLBAR_COMPACT_BREAKPOINT_PX)).toBe(false);
        expect(isCodePulseCompactToolbar(CODE_PULSE_TOOLBAR_COMPACT_BREAKPOINT_PX - 1)).toBe(true);

        await view.setWidth(520);
        const handles = view.handles();
        expect(handles).toHaveLength(1);
        const classes = classOf(handles[0]!).split(/\s+/);
        for (const cls of [
          "code-pulse-drag-handle",
          "left-1/2",
          "-translate-x-1/2",
          "pointer-events-none",
          "opacity-0",
          "transition-opacity",
          "duration-150",
          "group-hover:opacity-100",
          "group-focus-within:opacity-100",
        ]) {
          expect(classes).toContain(cls);
        }
        expect(classes).not.toContain("group-hover:opacity-0");
        expect(handles[0]!.props["aria-hidden"]).toBe("true");

        // 非紧凑最小宽度(360 CSS px)下：32px 小白条居中后仍不与左模式组/右按钮预算相交
        const minNonCompactWidth = CODE_PULSE_TOOLBAR_COMPACT_BREAKPOINT_PX,
          handleWidthPx = 32,
          handleLeft = minNonCompactWidth / 2 - handleWidthPx / 2,
          handleRight = handleLeft + handleWidthPx,
          estimatedTextModeGroupRight = TITLEBAR_EDGE_INSET_PX + 136,
          rightActionsLeft = minNonCompactWidth - 12 - 58;
        expect(handleLeft).toBeGreaterThan(estimatedTextModeGroupRight);
        expect(handleRight).toBeLessThan(rightActionsLeft);

        // 缩窄到紧凑区间后小白条隐藏，不会挤占极窄工具栏
        await view.setWidth(minNonCompactWidth - 1);
        expect(view.handles()).toHaveLength(0);
      } finally {
        view.unmount();
      }
    }
  });
});
