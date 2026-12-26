import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";
import { createRenderer, defineComponent, h, nextTick, ref, type App, type Component } from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  MARKER_COLORS,
  buildMarkerPoints,
  signedLines,
  toCandlestickValues,
} from "@/lib/code-pulse";
import {
  CODE_PULSE_COMPACT_ACTION_BUTTON_PX,
  CODE_PULSE_COMPACT_RIGHT_INSET_PX,
  codePulseCompactToolbarFit,
  isCodePulseCompactToolbar,
  macosCodePulseLeadInsetPx,
  MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT,
} from "@/lib/titlebar";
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
        MARKER_COLORS,
        buildMarkerPoints,
        signedLines,
        toCandlestickValues,
      },
      "@/lib/format": { formatTimeWithSeconds: () => "12:00:00" },
      "@/lib/platform": { isMacOS: () => env.macOS },
      "@/lib/titlebar": {
        CODE_PULSE_COMPACT_RIGHT_INSET_PX,
        isCodePulseCompactToolbar,
        macosCodePulseLeadInsetPx,
      },
      "@/lib/tauri": { cmd: async () => undefined },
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
      toolbar: () => {
        const found = findAll(root, (node) => classOf(node).includes("code-pulse-toolbar"));
        expect(found).toHaveLength(1);
        return found[0]!;
      },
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

  it("280pt 窗宽 + 200% 缩放（约 138 CSS px 内容宽）下模式循环切换与置顶/关闭均渲染且可点击", async () => {
    const view = mountCard();
    try {
      await nextTick();
      const toolbar = view.toolbar(),
        fit = codePulseCompactToolbarFit(
          toolbar.clientWidth,
          macosCodePulseLeadInsetPx(env.zoomPercent),
        );

      // 保留 macOS 左安全距 84px，开启 flex-wrap 让两组控件分行，右内边距收紧为 4px
      expect(styleOf(toolbar).paddingLeft).toBe("84px");
      expect(styleOf(toolbar).paddingRight).toBe("4px");
      expect(classOf(toolbar)).toContain("flex-wrap");

      // 纯几何预算：左安全距为起点时，模式组与右侧按钮组均落在内容盒内且不压交通灯
      expect(fit.fits).toBe(true);
      expect(fit.leadInsetPx).toBeGreaterThanOrEqual(
        MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT / (env.zoomPercent / 100),
      );
      const rowContentRight = toolbar.clientWidth - fit.rightInsetPx,
        modeLeft = fit.leadInsetPx,
        actionsLeft = rowContentRight - fit.actionsWidthPx;
      expect(modeLeft + fit.modeWidthPx).toBeLessThanOrEqual(rowContentRight);
      expect(actionsLeft).toBeGreaterThanOrEqual(fit.leadInsetPx);
      expect(actionsLeft + fit.actionsWidthPx).toBeLessThanOrEqual(toolbar.clientWidth);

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
      expect(styleOf(view.toolbar()).paddingRight).toBe("12px");
      expect(classOf(view.toolbar())).toContain("h-9");
      expect(classOf(view.toolbar())).not.toContain("flex-wrap");
    } finally {
      view.unmount();
    }
  });

  it("Windows/Linux 无交通灯时 138 CSS px 下内边距为 12px，紧凑控件仍单行容纳", () => {
    env.macOS = false;
    const view = mountCard();
    try {
      const toolbar = view.toolbar(),
        fit = codePulseCompactToolbarFit(toolbar.clientWidth, 12);
      expect(styleOf(toolbar).paddingLeft).toBe("12px");
      expect(fit.fits).toBe(true);
      expect(fit.modeWidthPx + fit.actionsWidthPx).toBeLessThanOrEqual(fit.availableContentPx);
    } finally {
      view.unmount();
    }
  });

  it("macOS 极窄宽度预算覆盖 136–299 CSS px 区间，且 84px 左安全距不被突破", () => {
    for (const width of [136, 137, 138, 140, 160, 200, 280, 299]) {
      const lead = macosCodePulseLeadInsetPx(200),
        fit = codePulseCompactToolbarFit(width, lead);
      expect(lead).toBe(84);
      expect(fit.fits).toBe(true);
      expect(fit.availableContentPx).toBe(width - 84 - 4);
    }
  });
});
