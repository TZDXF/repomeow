import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { createRequire } from "node:module";
import { createRenderer, defineComponent, h, nextTick, type App, type Component } from "vue";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import { afterEach, describe, expect, it, vi } from "vitest";
import zhCN from "@/i18n/locales/zh-CN";
import enUS from "@/i18n/locales/en-US";
import type { GitWorktree, Project } from "@/types";
import { ellipsizePathMiddle, worktreeCompactLabel } from "./worktree-compact";
import { useElementSize } from "@vueuse/core";

// node 环境无 jsdom:与 ProjectDetail.test.ts 一样编译真实 SFC 交给自定义 renderer 挂载,
// 直接触发按钮 click / input / form submit 验证紧凑结构与弹窗交互。
const nodeRequire = createRequire(import.meta.url),
  filename = new URL("./WorktreePanel.vue", import.meta.url).pathname,
  source = readFileSync(filename, "utf8");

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

const locale = "zh-CN",
  t = (key: string, params?: Record<string, unknown>) => {
    let msg = lookupMessage(locale === "zh-CN" ? zhCN : enUS, key);
    for (const [k, v] of Object.entries(params ?? {})) {
      msg = msg.replace(`{${k}}`, String(v));
    }
    return msg;
  },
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

function slotTag(tag: string, extraProps: Record<string, unknown> = {}) {
  return defineComponent({
    setup:
      (_, { slots }) =>
      () =>
        h(tag, extraProps, slots.default?.()),
  });
}

const buttonStub = defineComponent({
    props: ["variant", "size", "disabled", "type"],
    setup(props, { slots, attrs }) {
      return () =>
        h(
          "button",
          {
            ...attrs,
            type: props.type || "button",
            disabled: props.disabled || undefined,
            title: (attrs.title as string | undefined) ?? undefined,
          },
          slots.default?.(),
        );
    },
  }),
  inputStub = defineComponent({
    props: ["modelValue", "placeholder"],
    emits: ["update:modelValue"],
    setup(props, { emit, attrs }) {
      return () =>
        h("input", {
          value: props.modelValue ?? "",
          placeholder: props.placeholder,
          class: attrs.class,
          onInput: (e: Event) => emit("update:modelValue", (e.target as HTMLInputElement).value),
        });
    },
  }),
  selectStub = defineComponent({
    props: ["modelValue"],
    emits: ["update:modelValue"],
    setup(_, { slots }) {
      return () => h("div", { "data-select": "" }, slots.default?.());
    },
  }),
  dialogStub = defineComponent({
    props: ["open"],
    emits: ["update:open"],
    setup(props, { slots }) {
      return () =>
        props.open
          ? h("div", { "data-dialog-open": "true" }, slots.default?.())
          : h("div", { "data-dialog-open": "false" });
    },
  });

const openMergeMock = vi.fn(),
  openRebaseMock = vi.fn(),
  opsDialogsStub = defineComponent({
    props: ["project", "rebasingPath", "rebaseInterruptedPath"],
    emits: ["update:rebasingPath", "update:rebaseInterruptedPath", "changed"],
    setup(_, { expose }) {
      expose({ openMerge: openMergeMock, openRebase: openRebaseMock });
      return () => h("div", { "data-ops-dialogs": "" });
    },
  }),
  toastSuccess = vi.fn(),
  toastError = vi.fn(),
  copyMock = vi.fn(),
  storeMock = {
    listBranches: vi.fn().mockResolvedValue({
      local: ["main", "develop"],
      remote: ["origin/remote-feat"],
      tracking: [],
    }),
    addWorktree: vi.fn(),
    removeWorktree: vi.fn(),
    abortRebase: vi.fn(),
    abortMerge: vi.fn(),
  };

function loadPanelComponent(): Component {
  const { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id: "worktree-panel-test" }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id: "worktree-panel-test",
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
    }).outputText;

  const simpleDiv = slotTag("div"),
    spanSlot = slotTag("span"),
    requireStub = (id: string): unknown => {
      switch (id) {
        case "vue":
          return nodeRequire("vue");
        case "vue-i18n":
          return { useI18n: () => ({ t }) };
        case "vue-sonner":
          return { toast: { success: toastSuccess, error: toastError } };
        case "@lucide/vue":
          return lucideMock;
        case "@/components/common/project-floating-content":
          return { SelectContent: simpleDiv };
        case "@/components/common/ProjectDialog.vue":
          return dialogStub;
        case "@/components/ui/badge":
          return { Badge: spanSlot };
        case "@/components/ui/button":
          return { Button: buttonStub };
        case "@/components/ui/dialog":
          return {
            DialogContent: slotTag("div", { "data-dialog-content": "" }),
            DialogFooter: simpleDiv,
            DialogHeader: simpleDiv,
            DialogTitle: simpleDiv,
          };
        case "@/components/ui/input":
          return { Input: inputStub };
        case "@/components/ui/select":
          return {
            Select: selectStub,
            SelectGroup: simpleDiv,
            SelectItem: simpleDiv,
            SelectLabel: simpleDiv,
            SelectTrigger: simpleDiv,
            SelectValue: simpleDiv,
          };
        case "@/components/ui/switch":
          return { Switch: simpleDiv };
        case "@/components/git/WorktreeGraph.vue":
          return slotTag("div", { "data-worktree-graph": "" });
        case "@/components/git/WorktreeOpsDialogs.vue":
          return opsDialogsStub;
        case "@/stores/projects":
          return { useProjectsStore: () => storeMock };
        case "@/stores/settings":
          return { useSettingsStore: () => ({ worktreeDirTemplate: ".worktrees/{branch}" }) };
        case "@/lib/utils":
          return { copyToClipboard: copyMock };
        case "@/components/git/worktree-compact":
          return { ellipsizePathMiddle, worktreeCompactLabel };
        case "@vueuse/core":
          return { useElementSize };
        default:
          throw new Error(`未预期的模块依赖: ${id}`);
      }
    };

  const mod: { exports: Record<string, unknown> } = { exports: {} };
  runInNewContext(js, { module: mod, exports: mod.exports, require: requireStub });
  return mod.exports.default as Component;
}

const project = {
    id: 1,
    name: "demo",
    path: "/Users/zhangsan/company/repomeow",
    path_exists: true,
    git: { is_repo: true, branch: "main", conflicted: 0 },
  } as unknown as Project,
  mainWt: GitWorktree = {
    path: "/Users/zhangsan/company/repomeow",
    branch: "main",
    head: "aaaaaaa1111111",
    is_main: true,
    detached: false,
    missing: false,
    base_branch: null,
    base_behind: null,
  },
  longBranch = "feature/super-long-descriptive-branch-name-for-compact-worktree-panel",
  longPath = "/Users/zhangsan/company/repomeow/.worktrees/feature-super-long-worktree-directory",
  linkedWt: GitWorktree = {
    path: longPath,
    branch: longBranch,
    head: "bbbbbbb2222222",
    is_main: false,
    detached: false,
    missing: false,
    base_branch: "main",
    base_behind: 3,
  };

function makeManyWorktrees(count: number): GitWorktree[] {
  return [
    mainWt,
    ...Array.from({ length: count }, (_, i) => ({
      ...linkedWt,
      path: `${longPath}-${i}`,
      branch: `${longBranch}-${i}`,
      head: `hash${i}0000000`,
    })),
  ];
}

function findButtonByLabel(root: TestNode, label: string): TestNode | undefined {
  return descendants(root, "button").find(
    (b) => b.props["aria-label"] === label || b.props.title === label,
  );
}

function clickNode(node: TestNode, extra: Record<string, unknown> = {}) {
  const stopPropagation = vi.fn();
  (node.props.onClick as (e: unknown) => void)({ stopPropagation, ...extra });
  return stopPropagation;
}

async function flush() {
  await nextTick();
  await Promise.resolve();
  await Promise.resolve();
  await nextTick();
}

describe("WorktreePanel 紧凑模式与新建弹窗", () => {
  let currentApp: App | undefined;

  afterEach(() => {
    currentApp?.unmount();
    currentApp = undefined;
    vi.clearAllMocks();
  });

  async function mountCompact(worktrees: GitWorktree[], activePath: string | null = null) {
    const root = createNode("element", { tag: "root" }),
      emitted: Record<string, unknown[][]> = {},
      vnode = h(loadPanelComponent(), {
        project,
        worktrees,
        loading: false,
        activePath,
        compact: true,
      }),
      app = renderer.createApp(vnode, {
        onChanged: (...args: unknown[]) => {
          (emitted.changed ??= []).push(args);
        },
      });
    app.mount(root);
    currentApp = app;
    await flush();
    return { root, emitted };
  }

  it("紧凑卡片无外 margin、头部图标化带 aria-label、列表限高滚动且双行展示完整 title", async () => {
    const { root } = await mountCompact(makeManyWorktrees(12)),
      section = descendants(root, "section")[0],
      classes = classNames(section);

    expect(classes).toContain("rounded-xl");
    expect(classes).not.toContain("mx-6");
    expect(classes).not.toContain("mt-5");

    const header = descendants(section, "header")[0],
      refreshBtn = findButtonByLabel(header, t("common.refresh")),
      createBtn = descendants(header, "button").find(
        (b) => b.props["data-testid"] === "worktree-create-open",
      )!;
    expect(refreshBtn).toBeTruthy();
    expect(createBtn.props["aria-label"]).toBe(t("git.worktree.create"));
    expect(textOf(createBtn).trim()).toBe("");

    const list = descendants(section, "ul")[0],
      listClasses = classNames(list);
    expect(list.props["data-testid"]).toBe("worktree-compact-list");
    expect(listClasses).toContain("max-h-56");
    expect(listClasses).toContain("overflow-y-auto");
    expect(listClasses).toContain("overflow-x-hidden");
    expect(descendants(list, "ul").length).toBe(1);

    const items = descendants(list, "li");
    expect(items).toHaveLength(13);
    // 主工作区置顶且有底色区分；默认 activePath=null 时主工作区为当前项
    expect(textOf(items[0])).toContain("主工作区");
    expect(classNames(items[0])).toContain("border-primary/60");
    expect(classNames(items[1])).not.toContain("bg-muted/30");

    // 列表内不再出现非紧凑树的固定最小宽度(横向挤压根因)
    expect(descendants(list).some((n) => classNames(n).some((c) => c.startsWith("min-w-[")))).toBe(
      false,
    );

    const firstBranch = descendants(items[1], "span").find(
        (s) => s.props["data-testid"] === "worktree-branch-label",
      )!,
      firstPath = descendants(items[1], "p").find(
        (p) => p.props["data-testid"] === "worktree-path",
      )!,
      expectedLabel = `${longBranch}-0`;
    expect(textOf(firstBranch)).toBe(expectedLabel);
    expect(firstBranch.props.title).toBe(expectedLabel);
    expect(String(firstBranch.props.class)).toContain("overflow-wrap:anywhere");
    expect(firstPath.props.title).toBe(`${longPath}-0`);
    expect(String(textOf(firstPath)).length).toBeLessThanOrEqual(34);
    expect(String(textOf(firstPath))).toContain("…");
    expect(classNames(firstPath)).toContain("truncate");
  });

  it("主工作区行无合并/变基/删除按钮；行内按钮可点击且阻止冒泡", async () => {
    const { root } = await mountCompact([mainWt, linkedWt], longPath),
      list = descendants(root, "ul")[0],
      items = descendants(list, "li");

    // 激活态切到 linked 项
    expect(classNames(items[1])).toContain("border-primary/60");
    expect(classNames(items[0])).toContain("bg-muted/30");

    const mainLabels = descendants(items[0], "button").map(
      (b) => (b.props["aria-label"] as string) ?? "",
    );
    expect(mainLabels).toEqual([t("git.worktree.copyPath")]);

    const mergeBtn = findButtonByLabel(items[1], t("git.worktree.mergeBack"))!,
      rebaseBtn = findButtonByLabel(items[1], t("git.worktree.rebaseUpdates", { count: 3 }))!,
      removeBtn = findButtonByLabel(items[1], t("git.worktree.remove"))!,
      copyBtn = findButtonByLabel(items[1], t("git.worktree.copyPath"))!;

    expect(clickNode(mergeBtn).mock.calls.length).toBe(1);
    expect(openMergeMock).toHaveBeenCalledWith(expect.objectContaining({ path: longPath }));

    expect(clickNode(rebaseBtn).mock.calls.length).toBe(1);
    expect(openRebaseMock).toHaveBeenCalledWith(expect.objectContaining({ path: longPath }));

    expect(clickNode(copyBtn).mock.calls.length).toBe(1);
    expect(copyMock).toHaveBeenCalledWith(longPath);

    expect(clickNode(removeBtn).mock.calls.length).toBe(1);
    await flush();
    // 删除确认弹窗打开，展示目标完整路径
    const openDialogs = descendants(root).filter((n) => n.props["data-dialog-open"] === "true");
    expect(openDialogs.some((d) => textOf(d).includes(longPath))).toBe(true);
  });

  it("新建改为 Dialog 弹窗：不在卡片内展开行内表单，成功关闭并 emit changed，失败保留输入并显示错误", async () => {
    const root = createNode("element", { tag: "root" }),
      changed: unknown[][] = [],
      app = renderer.createApp(
        h(loadPanelComponent(), {
          project,
          worktrees: [mainWt],
          loading: false,
          activePath: null,
          compact: true,
          onChanged: (...args: unknown[]) => changed.push(args),
        }),
      );
    app.mount(root);
    currentApp = app;
    await flush();

    const section = descendants(root, "section")[0];
    expect(descendants(section, "form")).toHaveLength(0);
    // 仅有一个 linked 时头部新建按钮依然可见可用
    const createBtn = descendants(root, "button").find(
      (b) => b.props["data-testid"] === "worktree-create-open",
    )!;
    clickNode(createBtn);
    await flush();

    expect(storeMock.listBranches).toHaveBeenCalled();
    expect(descendants(section, "form")).toHaveLength(0);
    const openDialog = descendants(root).find((n) => n.props["data-dialog-open"] === "true")!;
    expect(openDialog).toBeTruthy();
    const form = descendants(openDialog, "form")[0];
    expect(form).toBeTruthy();

    // 提交成功路径：输入新分支名 -> 目录按模板联动 -> 提交
    storeMock.addWorktree.mockResolvedValueOnce([mainWt]);
    const branchInput = descendants(form, "input").find(
      (i) => i.props.placeholder === t("git.worktree.branchPlaceholder"),
    )!;
    (branchInput.props.onInput as (e: unknown) => void)({ target: { value: "feat/dialog-test" } });
    await flush();

    await (form.props.onSubmit as (e: unknown) => Promise<void>)({ preventDefault() {} });
    await flush();

    expect(storeMock.addWorktree).toHaveBeenCalledWith(
      project,
      expect.stringContaining("feat-dialog-test"),
      "feat/dialog-test",
      expect.objectContaining({ createBranch: true }),
    );
    expect(changed).toHaveLength(1);
    expect(toastSuccess).toHaveBeenCalled();
    expect(
      descendants(root).some(
        (n) => n.props["data-dialog-open"] === "true" && descendants(n, "form").length,
      ),
    ).toBe(false);

    // 失败路径：重新打开 -> 输入保留 + role=alert 错误展示 + 弹窗不关闭
    clickNode(
      descendants(root, "button").find((b) => b.props["data-testid"] === "worktree-create-open")!,
    );
    await flush();

    const failDialog = descendants(root).find(
        (n) => n.props["data-dialog-open"] === "true" && descendants(n, "form").length,
      )!,
      failForm = descendants(failDialog, "form")[0],
      failInput = descendants(failForm, "input").find(
        (i) => i.props.placeholder === t("git.worktree.branchPlaceholder"),
      )!;
    (failInput.props.onInput as (e: unknown) => void)({ target: { value: "feat/keep-me" } });
    await flush();

    storeMock.addWorktree.mockRejectedValueOnce(new Error("worktree is dirty"));
    await (failForm.props.onSubmit as (e: unknown) => Promise<void>)({ preventDefault() {} });
    await flush();

    expect(toastError).toHaveBeenCalledWith("worktree is dirty");
    const stillOpen = descendants(root).find(
      (n) => n.props["data-dialog-open"] === "true" && descendants(n, "form").length,
    );
    expect(stillOpen).toBeTruthy();
    const alertNode = descendants(stillOpen!, "p").find((p) => p.props.role === "alert");
    expect(alertNode && textOf(alertNode)).toContain("worktree is dirty");
    const keptInput = descendants(stillOpen!, "input").find(
      (i) => i.props.placeholder === t("git.worktree.branchPlaceholder"),
    );
    expect(keptInput?.props.value).toBe("feat/keep-me");
    expect(changed).toHaveLength(1);
  });

  it("非紧凑模式默认保留原卡片外边距与 WorktreeGraph，新建同样走弹窗", async () => {
    const root = createNode("element", { tag: "root" }),
      app = renderer.createApp(
        h(loadPanelComponent(), {
          project,
          worktrees: [mainWt, linkedWt],
          loading: false,
        }),
      );
    app.mount(root);
    currentApp = app;
    await flush();

    const section = descendants(root, "section")[0];
    expect(classNames(section)).toContain("mx-6");
    expect(classNames(section)).toContain("mt-5");
    expect(descendants(root).some((n) => "data-worktree-graph" in n.props)).toBe(true);
    expect(descendants(section, "form")).toHaveLength(0);

    const createBtn = descendants(section, "button").find(
      (b) => b.props["data-testid"] === "worktree-create-open",
    )!;
    clickNode(createBtn);
    await flush();
    expect(descendants(section, "form")).toHaveLength(0);
    expect(descendants(root).some((n) => descendants(n, "form").length > 0)).toBe(true);
  });
});
