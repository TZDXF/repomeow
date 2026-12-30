import { createSSRApp, defineComponent, h } from "vue";
import { renderToString } from "vue/server-renderer";
import { describe, expect, it, vi } from "vitest";
import ManagedResourceRowSsr from "./ManagedResourceRow.vue";
import {
  agentRecordsOf,
  isRowAgentActive,
  mergeResourceRows,
  rowAgentSelectable,
  unmanagedOwnerSource,
} from "@/lib/project-ai-rows";
import { visibleResourceAgents } from "@/composables/project-resources/use-project-resource-data";
import type {
  ProjectAiTarget,
  ResourceChoice,
  ResourceDeployment,
} from "@/lib/project-ai-resources";
import { loadClientSfc } from "@/test-utils/client-sfc";
import { mountMemory } from "@/test-utils/memory-renderer";

vi.mock("vue-i18n", async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  useI18n: () => ({
    t: (key: string) =>
      ({ "projectAi.localManaged": "本地直管", "projectAi.import": "导入" })[key] ?? key,
  }),
}));
vi.mock("@/components/ui/button", () => ({
  Button: defineComponent({
    setup:
      (_, { slots, attrs }) =>
      () =>
        h("button", attrs, slots.default?.()),
  }),
}));

const targets: ProjectAiTarget[] = [
  { id: "zcode", name: "ZCode", skillPath: ".zcode/skills", mcpPath: ".zcode/config.json" },
  { id: "claude", name: "Claude Code", skillPath: ".claude/skills", mcpPath: ".mcp.json" },
  { id: "codex", name: "Codex", skillPath: ".agents/skills", mcpPath: ".codex/config.toml" },
];

function makeRow() {
  const localRes: ResourceChoice = {
      id: "local:skills:.zcode/skills/i18n-translator",
      name: "i18n-translator",
      description: "",
      groupIds: [],
      supportedAgents: ["zcode", "claude", "codex"],
      localSource: {
        sourcePath: ".zcode/skills/i18n-translator",
        sourceDirs: [".zcode/skills/i18n-translator"],
        originAgent: "zcode",
        name: "i18n-translator",
      },
    },
    libRes: ResourceChoice = {
      id: "lib-i18n",
      name: "i18n-translator",
      description: "翻译国际化文案",
      groupIds: [],
      supportedAgents: ["zcode", "claude", "codex"],
    },
    records: ResourceDeployment[] = [
      {
        kind: "skills",
        agentId: "zcode",
        resourceId: localRes.id,
        name: "i18n-translator",
        path: ".zcode/skills/i18n-translator",
        fingerprint: "a",
        status: "configured",
      },
      {
        kind: "skills",
        agentId: "claude",
        resourceId: libRes.id,
        name: "i18n-translator",
        path: ".claude/skills/i18n-translator",
        fingerprint: "b",
        status: "configured",
      },
    ];
  return mergeResourceRows("skills", [localRes, libRes], [], records)[0];
}

function chipNodesHtml(html: string): string[] {
  return (html.match(/<button[^>]*>/g) ?? []).filter((tag) => tag.includes("data-agent-id="));
}

describe("ManagedResourceRow 统一行视图", () => {
  it("合并行同名只渲染一次、无本地直管徽标、无行级导入按钮,描述取非空且两来源部署图标均点亮", async () => {
    const row = makeRow();
    const html = await renderToString(
      createSSRApp(() =>
        h(ManagedResourceRowSsr, {
          row,
          kind: "skills",
          targets,
          hiddenAgents: [],
          toggling: "",
        }),
      ),
    );
    expect(html.match(/>i18n-translator</g)?.length).toBe(1);
    expect(html).toContain("翻译国际化文案");
    expect(html).not.toContain("本地直管");
    expect(html).not.toContain("projectAi.localManaged");
    expect(html).not.toContain(">导入<");
    const lit = chipNodesHtml(html).filter((tag) => tag.includes("border-primary/40"));
    expect(lit).toHaveLength(2);
    expect(html).toContain('data-agent-id="zcode"');
    expect(html).toContain('data-agent-id="claude"');
  });

  it("客户端挂载:点击 Agent 图标触发 toggleAgent、垃圾桶触发 remove,忙碌时芯片转圈禁用", async () => {
    const Stub = defineComponent({
      setup:
        (_, { slots, attrs }) =>
        () =>
          h("button", attrs, slots.default?.()),
    });
    const iconProxy = new Proxy({}, { get: () => Stub });
    const ManagedResourceRow = loadClientSfc(
      new URL("./ManagedResourceRow.vue", import.meta.url),
      {
        "vue-i18n": { useI18n: () => ({ t: (key: string) => key }) },
        "@iconify/vue": { Icon: Stub },
        "@lucide/vue": iconProxy,
        "@/lib/agent-icons": { agentBrandIcon: () => null },
        "@/components/ui/button": { Button: Stub },
        "@/lib/project-ai-rows": {
          agentRecordsOf,
          isRowAgentActive,
          rowAgentSelectable,
          unmanagedOwnerSource,
        },
        "@/composables/project-resources/use-project-resource-data": { visibleResourceAgents },
        "@/composables/project-resources/use-resource-repair": {
          repairableRecordsOf: () => [],
        },
      },
      "managed-row-test",
    );
    const row = makeRow(),
      onToggle = vi.fn(),
      onRemove = vi.fn();
    const m = mountMemory(ManagedResourceRow, {
      row,
      kind: "skills",
      targets,
      hiddenAgents: [],
      toggling: `${row.key}:zcode`,
      onToggleAgent: onToggle,
      onRemove,
    });
    // 忙碌期间芯片禁用
    const chips = m.findAll((n) => !!n.props["data-agent-id"]);
    expect(chips).toHaveLength(3);
    for (const c of chips) {
      expect(c.props.disabled).toBe(true);
    }
    // 非忙碌状态重新挂载并点击
    m.unmount();
    const idle = mountMemory(ManagedResourceRow, {
      row,
      kind: "skills",
      targets,
      hiddenAgents: [],
      toggling: "",
      onToggleAgent: onToggle,
      onRemove,
    });
    const idleChips = idle.findAll((n) => !!n.props["data-agent-id"]);
    (idleChips.find((n) => n.props["data-agent-id"] === "codex")!.props.onClick as () => void)();
    expect(onToggle).toHaveBeenCalledTimes(1);
    expect((onToggle.mock.calls[0][0] as ProjectAiTarget).id).toBe("codex");
    (idle.findAll((n) => !!n.props["data-remove-row"])[0].props.onClick as () => void)();
    expect(onRemove).toHaveBeenCalledTimes(1);
    idle.unmount();
  });

  it("MCP 行同样无徽标无导入按钮;无 mcpPath 且未部署的 Agent 不显示", async () => {
    const row = mergeResourceRows(
      "mcp",
      [
        {
          id: "local:mcp:.zcode/config.json#ctx",
          name: "ctx",
          description: "",
          groupIds: [],
          supportedAgents: ["zcode"],
          localSource: {
            sourcePath: ".zcode/config.json",
            sourceDirs: [".zcode/config.json"],
            originAgent: "zcode",
            name: "ctx",
          },
        },
      ],
      [],
      [
        {
          kind: "mcp",
          agentId: "zcode",
          resourceId: "local:mcp:.zcode/config.json#ctx",
          name: "ctx",
          path: ".zcode/config.json",
          fingerprint: "x",
          status: "configured",
        },
      ],
    )[0];
    const html = await renderToString(
      createSSRApp(() =>
        h(ManagedResourceRowSsr, {
          row,
          kind: "mcp",
          targets: [...targets, { id: "dsh", name: "DSH", skillPath: ".dsh", mcpPath: "" }],
          hiddenAgents: [],
          toggling: "",
        }),
      ),
    );
    expect(html).not.toContain("本地直管");
    expect(html).not.toContain(">导入<");
    expect(html).not.toContain('data-agent-id="dsh"');
    expect(html).toContain('data-agent-id="zcode"');
  });
});
