import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { runInNewContext } from "node:vm";
import { createRenderer, defineComponent, h, type App } from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { openUrl } from "@tauri-apps/plugin-opener";
import { composePortUrl, openComposePort } from "@/lib/docker-ports";
import type { CardPort } from "@/lib/docker-ports";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("vue-sonner", () => ({ toast: { error: vi.fn() } }));
vi.mock("vue-i18n", () => ({
  useI18n: () => ({ t: (key: string) => (key === "docker.openPort" ? "浏览器打开" : key) }),
}));

// vitest node 环境走 SSR 模块管线(.vue 默认编译为 SSR render),且未安装 jsdom/happy-dom;
// 这里用 @vue/compiler-sfc 按客户端模式编译真实 SFC,再交给自定义 renderer 挂载,直接验证模板与点击事件。
interface CommonJsModule {
  exports: Record<string, unknown>;
}

const nodeRequire = createRequire(import.meta.url);

function loadComponent() {
  const filename = fileURLToPath(new URL("./ComposePortList.vue", import.meta.url)),
    source = readFileSync(filename, "utf8"),
    { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "compose-port-list-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "compose-port-list-test",
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText,
    stubs: Record<string, unknown> = {
      vue: nodeRequire("vue"),
      "@lucide/vue": {
        ExternalLink: defineComponent({
          setup: () => () => h("svg", { class: "external-link" }),
        }),
      },
      "vue-i18n": {
        useI18n: () => ({ t: (key: string) => (key === "docker.openPort" ? "浏览器打开" : key) }),
      },
      "@/lib/docker-ports": { composePortUrl, openComposePort },
    },
    requireStub = (id: string) => {
      if (!(id in stubs)) {
        throw new Error(`未预期的模块依赖: ${id}`);
      }
      return stubs[id];
    },
    mod: CommonJsModule = { exports: {} };
  runInNewContext(js, { module: mod, exports: mod.exports, require: requireStub });
  return mod.exports.default as Parameters<typeof h>[0];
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

function descendants(node: TestNode, tag: string): TestNode[] {
  const own = node.type === "element" && node.tag === tag ? [node] : [];
  return [...own, ...node.children.flatMap((c) => descendants(c, tag))];
}

function textOf(node: TestNode): string {
  if (node.type !== "element") {
    return node.type === "text" ? node.text : "";
  }
  return node.children.map(textOf).join("");
}

describe("ComposePortList 可点击端口标签", () => {
  let app: App | undefined;
  function mountList(ports: CardPort[]) {
    const root = createNode("element", { tag: "root" });
    app = renderer.createApp(h(loadComponent(), { ports }));
    app.mount(root);
    return root;
  }
  function unmount() {
    app?.unmount();
    app = undefined;
  }

  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(openUrl).mockResolvedValue(undefined);
  });

  it("单端口:展示端口标签,点击只打开 http://localhost:<published> 并阻止冒泡", async () => {
    const root = mountList([
      {
        published: 8080,
        mappings: [
          { service: "web", target: 80 },
          { service: "api", target: 8081 },
        ],
      },
    ]);
    try {
      const buttons = descendants(root, "button");
      expect(buttons).toHaveLength(1);
      const btn = buttons[0];
      expect(textOf(btn)).toBe("8080");
      expect(btn.props.type).toBe("button");
      expect(String(btn.props.class)).toContain("cursor-pointer");
      expect(String(btn.props.class)).toContain("focus-visible:ring-2");
      expect(String(btn.props.class)).toContain("card-action");
      expect(String(btn.props.title)).toBe("web · 8080:80\napi · 8080:8081");
      expect(String(btn.props["aria-label"])).toContain("http://localhost:8080");

      const stopPropagation = vi.fn();
      (btn.props.onClick as (e: unknown) => void)({ stopPropagation });
      await vi.waitFor(() => expect(openUrl).toHaveBeenCalledWith("http://localhost:8080"));
      expect(openUrl).toHaveBeenCalledTimes(1);
      expect(openUrl).not.toHaveBeenCalledWith("http://localhost:80");
      expect(stopPropagation).toHaveBeenCalledTimes(1);
    } finally {
      unmount();
    }
  });

  it("多端口:全部展示且各自 URL 正确,容器支持换行且窄宽不溢出", async () => {
    const ports: CardPort[] = [
      { published: 8080, mappings: [{ service: "web", target: 80 }] },
      { published: 8443, mappings: [{ service: "web", target: 443 }] },
      { published: 3000, mappings: [{ service: "web", target: 3000 }] },
      { published: 5432, mappings: [{ service: "web", target: 5432 }] },
      { published: 6379, mappings: [{ service: "web", target: 6379 }] },
    ];
    const root = mountList(ports);
    try {
      const buttons = descendants(root, "button");
      expect(buttons).toHaveLength(ports.length);
      const container = buttons[0].parent!;
      expect(String(container.props.class)).toContain("flex-wrap");
      expect(String(container.props.class)).toContain("min-w-0");
      expect(String(container.props.class)).toContain("max-w-full");
      expect(String(container.props.class)).toContain("gap-1");

      for (const [i, port] of ports.entries()) {
        expect(textOf(buttons[i])).toBe(`${port.published}`);
        (buttons[i].props.onClick as (e: unknown) => void)({ stopPropagation: vi.fn() });
      }
      await vi.waitFor(() => expect(openUrl).toHaveBeenCalledTimes(ports.length));
      for (const port of ports) {
        expect(openUrl).toHaveBeenCalledWith(`http://localhost:${port.published}`);
      }
    } finally {
      unmount();
    }
  });

  it("无端口:不渲染任何按钮或占位入口", () => {
    const root = mountList([]);
    try {
      expect(descendants(root, "button")).toHaveLength(0);
      expect(textOf(root)).toBe("");
      expect(openUrl).not.toHaveBeenCalled();
    } finally {
      unmount();
    }
  });
});
