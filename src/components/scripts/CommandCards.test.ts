import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import {
  createRenderer,
  defineComponent,
  effectScope,
  type EffectScope,
  h,
  nextTick,
  type App,
} from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import { createPinia, setActivePinia } from "pinia";
import ts from "typescript";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cmd } from "@/lib/tauri";
import { applyCliRevisions, onCliDataChanged, PROJECT_ASSET_CHANGED_DOMAINS } from "@/lib/cli-sync";
import { useProjectAssetsStore } from "@/stores/project-assets";
import { composePortsForPin, type CardPort } from "@/lib/docker-ports";
import type { PinnedCommand, Project, ProjectAssets } from "@/types";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

// node 环境无 jsdom:与 ComposePortList.test.ts 一样编译真实 SFC 交给自定义 renderer,
// 通过 ComposePortList 桩的文本直接观察卡片端口,并用真实 cli-sync + Pinia store 复现失效链路。
const nodeRequire = createRequire(import.meta.url);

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

const Stub = defineComponent({
  setup:
    (_props, { slots }) =>
    () =>
      h("div", slots.default?.()),
});
const defaultStub = { __esModule: true, default: Stub };

const ComposePortListStub = defineComponent({
  props: { ports: { type: Array, default: () => [] } },
  setup: (props) => () =>
    h(
      "output",
      { class: "compose-ports" },
      (props.ports as CardPort[]).map((p) => p.published).join(","),
    ),
});

const openExportOptions = vi.fn();
function loadComponent(pin: PinnedCommand) {
  const componentUrl = new URL("./CommandCards.vue", import.meta.url),
    filename = fileURLToPath(componentUrl),
    source = readFileSync(componentUrl, "utf8"),
    { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "command-cards-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "command-cards-test",
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText,
    iconProxy = new Proxy({}, { get: () => Stub }),
    uiProxy = new Proxy({}, { get: () => Stub }),
    pinsState = {
      pinsOf: () => [pin],
    },
    stubs: Record<string, unknown> = {
      vue: nodeRequire("vue"),
      "vue-i18n": { useI18n: () => ({ t: (key: string) => key }) },
      "vue-draggable-plus": { VueDraggable: Stub },
      "@lucide/vue": iconProxy,
      "@/components/scripts/CommandEditor.vue": defaultStub,
      "@/lib/tauri": { cmd },
      "@/lib/utils": { copyToClipboard: vi.fn() },
      "@/stores/project-overview": { useProjectOverviewStore: () => ({ refresh: vi.fn() }) },
      "@/components/common/ProjectDialog.vue": defaultStub,
      "@/components/scripts/AddCardDialog.vue": defaultStub,
      "vue-sonner": { toast: { error: vi.fn(), success: vi.fn() } },
      "@/components/ui/context-menu": uiProxy,
      "reka-ui": uiProxy,
      "@/components/common/project-floating-content": uiProxy,
      "@/components/ui/dialog": uiProxy,
      "@/components/ui/button": { Button: Stub },
      "@/components/ui/input": { Input: Stub },
      "@/stores/terminal": { useTerminalStore: () => ({ sessions: [] }) },
      "@/stores/project-assets": { useProjectAssetsStore },
      "@/composables/useProjectPageState": { onProjectPageReactivated: () => {} },
      "@/lib/cli-sync": { onCliDataChanged, PROJECT_ASSET_CHANGED_DOMAINS },
      "@/components/project/ComposeActionMenu.vue": defaultStub,
      "@/components/project/ComposeExportDialog.vue": {
        __esModule: true,
        default: defineComponent({
          setup(_, { expose }) {
            expose({ openExportOptions });
            return () => null;
          },
        }),
      },
      "@/components/project/ComposePortList.vue": {
        __esModule: true,
        default: ComposePortListStub,
      },
      "@/lib/docker-ports": { composePortsForPin },
      "@/lib/command-cards": {
        cardSessionId: () => null,
        cardIcon: () => "",
        orderCards: (items: PinnedCommand[]) => items,
        composeCommand: () => "",
      },
      "@/lib/command-icons": { COMMAND_ICONS: [], commandIcon: () => Stub },
      "@/composables/usePinnedRunner": {
        usePinnedRunner: () => ({ runPinned: vi.fn(), runCompose: vi.fn() }),
      },
      "@/stores/pins": { usePinsStore: () => pinsState },
    };
  const requireStub = (id: string) => {
    if (!(id in stubs)) {
      throw new Error(`未预期的模块依赖: ${id}`);
    }
    return stubs[id];
  };
  const mod: CommonJsModule = { exports: {} };
  runInNewContext(js, { module: mod, exports: mod.exports, require: requireStub });
  return mod.exports.default as Parameters<typeof h>[0];
}

const project = { id: 1, path: "C:/repos/project" } as Project;
const composePin = {
  id: 11,
  project_id: 1,
  kind: "composeService",
  target_key: "compose.yml\nweb",
  label: "web",
  command: "docker compose up -d",
  cwd: null,
  card_name: null,
  card_description: null,
  card_icon: null,
  sort_order: null,
  description: null,
  icon: null,
  created_at: 0,
} as PinnedCommand;

function assetsWithPort(published: number): ProjectAssets {
  return {
    package_scripts: [],
    compose_files: [
      {
        path: "compose.yml",
        file_name: "compose.yml",
        services: [{ name: "web", ports: [{ published, target: 80 }] }],
      },
    ],
    java_builds: [],
  };
}

let revisionSeq = 0;
function nextRevision() {
  revisionSeq += 1;
  return String(revisionSeq);
}

describe("CommandCards 资产缓存与 CLI 同步域", () => {
  let app: App | undefined;
  let appScope: EffectScope;

  afterEach(() => {
    app?.unmount();
    app = undefined;
    appScope.stop();
  });

  beforeEach(() => {
    vi.clearAllMocks();
    setActivePinia(createPinia());
    appScope = effectScope();
  });

  function mountCards(assetsStore: ReturnType<typeof useProjectAssetsStore>, pin = composePin) {
    appScope.run(() => {
      // 与 App.vue 一致:App 先注册资产缓存失效,子组件后注册重扫。
      onCliDataChanged(PROJECT_ASSET_CHANGED_DOMAINS, () => {
        assetsStore.invalidate();
      });
    });
    const root = createNode("element", { tag: "root" });
    app = renderer.createApp(h(loadComponent(pin), { project }));
    app.mount(root);
    return root;
  }

  function portText(root: TestNode) {
    const outputs = descendants(root, "output");
    return outputs.length ? textOf(outputs[0]) : "";
  }

  it.each([
    ["composeService", "deploy/compose.yml\nweb", "web", "image"],
    ["composeFile", "deploy/compose.yml", "", "container"],
  ] as const)("右键导出 %s 使用原始文件和服务名", async (kind, target_key, service, target) => {
    vi.mocked(cmd).mockResolvedValueOnce(assetsWithPort(8080));
    const root = mountCards(useProjectAssetsStore(), { ...composePin, kind, target_key });
    await nextTick();
    const menu = descendants(root, "div").find((node) => node.props.kind === "context");
    expect(menu?.props.service).toBe(Boolean(service));
    (menu!.props.onExport as (kind: string) => void)(target);
    expect(openExportOptions).toHaveBeenCalledWith("deploy/compose.yml", service, target);
  });

  it("Hook 所在 script 域变更不清资产缓存也不重扫,8080 端口保持;file 域变更后同步刷新", async () => {
    const assetsStore = useProjectAssetsStore();
    vi.mocked(cmd).mockResolvedValueOnce(assetsWithPort(8080));
    const root = mountCards(assetsStore);
    await vi.waitFor(() => expect(portText(root)).toBe("8080"));
    expect(cmd).toHaveBeenCalledTimes(1);

    applyCliRevisions({ script: nextRevision(), hidden: nextRevision() });
    await nextTick();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(assetsStore.assetsOf(project)).toBeDefined();
    expect(portText(root)).toBe("8080");
    expect(cmd).toHaveBeenCalledTimes(1);

    vi.mocked(cmd).mockResolvedValueOnce(assetsWithPort(9090));
    applyCliRevisions({ file: nextRevision() });
    await vi.waitFor(() => expect(portText(root)).toBe("9090"));
    expect(cmd).toHaveBeenCalledTimes(2);
  });

  it("卸载后清理 CLI 事件订阅,后续 file 变更不再触发卡片重扫", async () => {
    vi.mocked(cmd).mockResolvedValueOnce(assetsWithPort(8080));
    const root = mountCards(useProjectAssetsStore());
    await vi.waitFor(() => expect(portText(root)).toBe("8080"));
    app?.unmount();
    app = undefined;
    vi.mocked(cmd).mockClear();

    applyCliRevisions({ file: nextRevision() });
    await nextTick();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(cmd).not.toHaveBeenCalled();
    // file 事件已送达并触发 App 级缓存失效,只有已卸载卡片的重扫订阅不再响应。
    expect(useProjectAssetsStore().assetsOf(project)).toBeUndefined();

    // App 级订阅仍在 scope 存活期间生效;停止 scope 后也一并退订。
    vi.mocked(cmd).mockResolvedValueOnce(assetsWithPort(8080));
    await useProjectAssetsStore().refresh(project);
    appScope.stop();
    vi.mocked(cmd).mockClear();
    applyCliRevisions({ file: nextRevision() });
    await nextTick();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(cmd).not.toHaveBeenCalled();
    expect(useProjectAssetsStore().assetsOf(project)).toBeDefined();
  });
});
