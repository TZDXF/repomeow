import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import { createRequire } from "node:module";
import {
  createRenderer,
  defineComponent,
  h,
  nextTick,
  onUnmounted,
  ref,
  type App,
  type Component,
} from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import zhCN from "@/i18n/locales/zh-CN";
import enUS from "@/i18n/locales/en-US";
import type { Project } from "@/types";

// node 环境无 jsdom:与 ComposePortList.test.ts 一样按客户端模式编译真实 SFC,
// 交给自定义 renderer 挂载,直接点击真实 tab 按钮验证模板分支与挂载生命周期。
const nodeRequire = createRequire(import.meta.url),
  filename = fileURLToPath(new URL("./ProjectDetail.vue", import.meta.url)),
  source = readFileSync(filename, "utf8");

interface CommonJsModule {
  exports: Record<string, unknown>;
}

interface TestNode {
  type: "element" | "text" | "comment";
  tag: string;
  text: string;
  props: Record<string, unknown>;
  children: TestNode[];
  parent: TestNode | null;
}

function createNode(type: TestNode["type"], options: Partial<TestNode> = {}): TestNode {
  return { type, tag: "", text: "", props: {}, children: [], parent: null, ...options };
}

function insertNode(child: TestNode, parent: TestNode, anchor?: TestNode | null) {
  if (child.parent) {
    child.parent.children.splice(child.parent.children.indexOf(child), 1);
  }
  child.parent = parent;
  const anchorIndex = anchor ? parent.children.indexOf(anchor) : -1;
  if (anchorIndex < 0) {
    parent.children.push(child);
  } else {
    parent.children.splice(anchorIndex, 0, child);
  }
}

const renderer = createRenderer<TestNode, TestNode>({
  patchProp: (el, key, _prev, next) => {
    el.props[key] = next;
  },
  insert: insertNode,
  remove: (child) => {
    if (!child.parent) {
      return;
    }
    child.parent.children.splice(child.parent.children.indexOf(child), 1);
    child.parent = null;
  },
  createElement: (tag) => createNode("element", { tag }),
  createText: (text) => createNode("text", { text }),
  createComment: (text) => createNode("comment", { text }),
  setText: (node, text) => {
    node.text = text;
  },
  setElementText: (el, text) => {
    el.children = text ? [createNode("text", { text, parent: el })] : [];
  },
  parentNode: (node) => node.parent,
  nextSibling: (node) => {
    const siblings = node.parent?.children;
    return siblings ? (siblings[siblings.indexOf(node) + 1] ?? null) : null;
  },
  insertStaticContent: (content, parent, anchor) => {
    const node = createNode("text", { text: content });
    insertNode(node, parent, anchor);
    return [node, node];
  },
});

function descendants(node: TestNode, tag?: string): TestNode[] {
  const own = node.type === "element" && (tag === undefined || node.tag === tag) ? [node] : [];
  return [...own, ...node.children.flatMap((child) => descendants(child, tag))];
}

function textOf(node: TestNode): string {
  if (node.type !== "element") {
    return node.type === "text" ? node.text : "";
  }
  return node.children.map(textOf).join("");
}

function classNames(node: TestNode): string[] {
  return String(node.props.class ?? "")
    .split(/\s+/)
    .filter(Boolean);
}

function lookupMessage(messages: object, key: string): string {
  let current: unknown = messages;
  for (const part of key.split(".")) {
    if (!current || typeof current !== "object" || !(part in current)) {
      return key;
    }
    current = (current as Record<string, unknown>)[part];
  }
  return typeof current === "string" ? current : key;
}

const locale = ref<"zh-CN" | "en-US">("zh-CN"),
  t = (key: string) => lookupMessage(locale.value === "zh-CN" ? zhCN : enUS, key),
  iconCache = new Map<string, Component>(),
  lucideMock = new Proxy(
    {},
    {
      get: (_target, prop: string | symbol) => {
        if (typeof prop !== "string") {
          return undefined;
        }
        if (!iconCache.has(prop)) {
          iconCache.set(
            prop,
            defineComponent({
              setup: () => () => h("svg", { "data-icon": prop }),
            }),
          );
        }
        return iconCache.get(prop);
      },
    },
  );

const genericStub = defineComponent({ setup: () => () => h("div") }),
  buttonStub = defineComponent({
    setup:
      (_, { slots }) =>
      () =>
        h("button", { type: "button" }, slots.default?.()),
  }),
  inputStub = defineComponent({ setup: () => () => h("input") }),
  textareaStub = defineComponent({ setup: () => () => h("textarea") }),
  scrollAreaStub = defineComponent({
    setup:
      (_, { slots }) =>
      () =>
        h("div", { "data-scroll-area": "" }, slots.default?.()),
  }),
  projectIntroStub = defineComponent({
    setup:
      (_, { slots }) =>
      () =>
        h("div", { "data-project-intro": "" }, slots.default?.()),
  }),
  hooksStub = defineComponent({
    setup: () => () => h("div", { "data-project-hooks": "" }),
  });

let terminalMounts = 0,
  terminalUnmounts = 0;
const terminalStub = defineComponent({
  props: { project: { type: Object, required: true } },
  setup() {
    const instanceId = ++terminalMounts;
    onUnmounted(() => {
      terminalUnmounts++;
    });
    return () =>
      h("div", {
        "data-terminal-panel": "",
        "data-instance-id": String(instanceId),
      });
  },
});

const project = {
    id: 1,
    name: "demo",
    path: "/tmp/demo",
    path_exists: true,
    description: "",
    favorited_at: null,
    auto_pull: false,
    git: { is_repo: false },
  } as unknown as Project,
  projectStoreMock = {
    getProjectById: () => project,
    refreshGitStatus: vi.fn(),
    listWorktrees: vi.fn().mockResolvedValue([]),
    setFavorite: vi.fn(),
    setAutoPull: vi.fn(),
    updateProject: vi.fn(),
  };

function loadDetailComponent(): Component {
  const { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "project-detail-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "project-detail-test",
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText;

  const requireStub = (id: string): unknown => {
    switch (id) {
      case "vue":
        return nodeRequire("vue");
      case "vue-i18n":
        return { useI18n: () => ({ t }) };
      case "vue-router":
        return {
          useRoute: () => ({ params: { id: String(project.id) } }),
          useRouter: () => ({ push: vi.fn() }),
        };
      case "vue-sonner":
        return { toast: { success: vi.fn(), error: vi.fn() } };
      case "@vueuse/core":
        return { useLocalStorage: (_key: string, initial: unknown) => ref(initial) };
      case "@lucide/vue":
        return lucideMock;
      case "@/components/ui/button":
        return { Button: buttonStub };
      case "@/components/ui/input":
        return { Input: inputStub };
      case "@/components/ui/textarea":
        return { Textarea: textareaStub };
      case "@/components/common/ScrollArea.vue":
        return scrollAreaStub;
      case "@/components/project/ProjectIntro.vue":
        return projectIntroStub;
      case "@/components/terminal/TerminalPanel.vue":
        return terminalStub;
      case "@/components/scripts/ProjectHooks.vue":
        return hooksStub;
      case "@/stores/projects":
        return { useProjectsStore: () => projectStoreMock };
      case "@/stores/pins":
        return { usePinsStore: () => ({ loaded: true }) };
      case "@/stores/chat":
        return { useChatStore: () => ({ sessions: {} }) };
      case "@/stores/workbench":
        return { useWorkbenchStore: () => ({ chatTarget: null }) };
      case "@/composables/useProjectPageState":
        return { useProjectPageActive: () => ref(true) };
      case "@/composables/git/useGitFocusRefresh":
        return { useGitFocusRefresh: () => {} };
      case "@/lib/project-hooks":
        return {
          hookNavigation: { nonce: 0, viewConsumed: true, requestedAt: 0, projectId: null },
        };
      default:
        if (id.startsWith("@/components/")) {
          return genericStub;
        }
        throw new Error(`未预期的模块依赖: ${id}`);
    }
  };

  const mod: CommonJsModule = { exports: {} };
  runInNewContext(js, { module: mod, exports: mod.exports, require: requireStub });
  return mod.exports.default as Component;
}

function findTab(root: TestNode, icon: string): TestNode {
  const btn = descendants(root, "button").find(
    (node) =>
      classNames(node).includes("view-toggle-btn") &&
      descendants(node, "svg").some((svg) => svg.props["data-icon"] === icon),
  );
  if (!btn) {
    throw new Error(`未找到图标为 ${icon} 的视图切换按钮`);
  }
  return btn;
}

function findTerminal(root: TestNode): TestNode | undefined {
  return descendants(root).find((node) => "data-terminal-panel" in node.props);
}

describe("项目详情页介绍 tab 与终端面板", () => {
  let app: App | undefined;

  function mountDetail() {
    const root = createNode("element", { tag: "root" });
    app = renderer.createApp(h(loadDetailComponent()));
    app.mount(root);
    return root;
  }

  async function clickTab(btn: TestNode) {
    const handler = btn.props.onClick as (() => void) | undefined;
    handler?.();
    await nextTick();
  }

  beforeEach(() => {
    locale.value = "zh-CN";
    terminalMounts = 0;
    terminalUnmounts = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    app?.unmount();
    app = undefined;
  });

  it("intro 视图下介绍内容与底部终端同时显示,从其他 tab 往返终端实例保持存活", async () => {
    const root = mountDetail();
    const initialTerminal = findTerminal(root);
    expect(initialTerminal).toBeDefined();
    expect(terminalMounts).toBe(1);

    await clickTab(findTab(root, "BookMarked"));

    const intro = descendants(root).find((node) => "data-project-intro" in node.props),
      terminalInIntro = findTerminal(root),
      scrollArea = descendants(root).find((node) => "data-scroll-area" in node.props);
    expect(intro).toBeDefined();
    expect(terminalInIntro).toBeDefined();
    expect(terminalInIntro?.props["data-instance-id"]).toBe(
      initialTerminal?.props["data-instance-id"],
    );
    expect(terminalMounts).toBe(1);
    expect(terminalUnmounts).toBe(0);

    // 终端在 ScrollArea 之外的底部 flex 兄弟位:不被介绍区 ScrollArea 吞入,也不被挤出视口。
    expect(scrollArea).toBeDefined();
    expect(classNames(scrollArea!)).toContain("min-h-0");
    expect(classNames(scrollArea!)).toContain("flex-1");
    expect(terminalInIntro!.parent === scrollArea!.parent).toBe(true);
    expect(scrollArea!.parent!.children.indexOf(terminalInIntro!)).toBeGreaterThan(
      scrollArea!.parent!.children.indexOf(scrollArea!),
    );

    // 与原先执行/AI/Hook 切换保持终端存活一致:四个 tab 任意往返都不卸载重建。
    for (const icon of ["Sparkles", "Bot", "Webhook", "BookMarked"]) {
      await clickTab(findTab(root, icon));
      expect(findTerminal(root)).toBeDefined();
      expect(findTerminal(root)?.props["data-instance-id"]).toBe(
        initialTerminal?.props["data-instance-id"],
      );
    }
    expect(descendants(root).some((node) => "data-project-intro" in node.props)).toBe(true);
    expect(terminalMounts).toBe(1);
    expect(terminalUnmounts).toBe(0);
  });

  it("intro tab 只保留图标且无文字,中英文 tooltip/aria-label 正常,其他 tab 文字不变", async () => {
    const root = mountDetail(),
      toggleButtons = descendants(root, "button").filter((node) =>
        classNames(node).includes("view-toggle-btn"),
      ),
      introBtn = findTab(root, "BookMarked");

    expect(toggleButtons).toHaveLength(4);
    expect(textOf(introBtn)).toBe("");
    expect(introBtn.props.title).toBe("项目介绍");
    expect(introBtn.props["aria-label"]).toBe("项目介绍");
    const introIcon = descendants(introBtn, "svg")[0];
    expect(introIcon).toBeDefined();
    expect(classNames(introIcon!)).toEqual(expect.arrayContaining(["h-3.5", "w-3.5"]));

    await clickTab(introBtn);
    expect(introBtn.props["aria-pressed"]).toBe(true);
    expect(introBtn.props["data-active"]).toBeTruthy();

    expect(textOf(findTab(root, "Bot"))).toContain(t("projects.detail.viewAi"));
    expect(textOf(findTab(root, "Webhook"))).toContain(lookupMessage(zhCN, "hooks.title"));
    expect(textOf(findTab(root, "Sparkles"))).toContain(
      lookupMessage(zhCN, "projects.detail.viewOverview"),
    );
    for (const btn of toggleButtons.filter((node) => node !== introBtn)) {
      expect(textOf(btn).trim().length).toBeGreaterThan(0);
    }

    locale.value = "en-US";
    await nextTick();
    expect(textOf(introBtn)).toBe("");
    expect(introBtn.props.title).toBe("Intro");
    expect(introBtn.props["aria-label"]).toBe("Intro");
    expect(textOf(findTab(root, "Bot"))).toContain("AI");
    expect(textOf(findTab(root, "Webhook"))).toContain(lookupMessage(enUS, "hooks.title"));
    expect(textOf(findTab(root, "Sparkles"))).toContain(
      lookupMessage(enUS, "projects.detail.viewOverview"),
    );
  });
});
