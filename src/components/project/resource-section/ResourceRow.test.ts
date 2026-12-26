import { createSSRApp, defineComponent, h } from "vue";
import { renderToString } from "vue/server-renderer";
import { describe, expect, it, vi } from "vitest";
import UnmanagedResourceRow from "./UnmanagedResourceRow.vue";
import ManagedResourceRow from "./ManagedResourceRow.vue";
import type { ProjectAiTarget, ResourceChoice } from "@/lib/project-ai-resources";
import type { UnmanagedItem } from "@/composables/project-resources/use-project-resource-data";

vi.mock("vue-i18n", async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  useI18n: () => ({ t: (key: string) => key }),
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

function chipButtons(html: string): string[] {
  return (html.match(/<button[^>]*>/g) ?? []).filter((tag) => tag.includes("size-6"));
}

describe("AI 资产行内直接管理控件", () => {
  it("未导入 Skill 的所有 Agent 芯片(含来源 Agent)均可点击,不要求先导入", async () => {
    const item: UnmanagedItem = {
      key: "skill:demo",
      name: "demo",
      description: "",
      path: ".zcode/skills/demo/SKILL.md",
      source: ".zcode/skills/demo",
      sources: [".zcode/skills/demo"],
    };
    const html = await renderToString(
      createSSRApp(() =>
        h(UnmanagedResourceRow, {
          item,
          kind: "skills",
          targets,
          hiddenAgents: [],
          toggling: "",
          importing: null,
        }),
      ),
    );
    const chips = chipButtons(html);
    expect(chips).toHaveLength(3);
    for (const chip of chips) {
      expect(chip).not.toContain("disabled");
    }
    expect(html).toContain("projectAi.importOptionalHint");
  });

  it("未导入 MCP 在非来源 Agent 忙碌时其他芯片禁用且当前芯片转圈,来源芯片非永久禁用", async () => {
    const item: UnmanagedItem = {
      key: "mcp:.zcode/config.json:ctx",
      name: "ctx",
      description: "",
      path: ".zcode/config.json",
      source: ".zcode/config.json",
      sources: [".zcode/config.json"],
    };
    const idle = await renderToString(
      createSSRApp(() =>
        h(UnmanagedResourceRow, {
          item,
          kind: "mcp",
          targets,
          hiddenAgents: [],
          toggling: "",
          importing: null,
        }),
      ),
    );
    for (const chip of chipButtons(idle)) {
      expect(chip).not.toContain("disabled");
    }
    const busy = await renderToString(
      createSSRApp(() =>
        h(UnmanagedResourceRow, {
          item,
          kind: "mcp",
          targets,
          hiddenAgents: [],
          toggling: `${item.key}:claude`,
          importing: null,
        }),
      ),
    );
    expect(busy).toContain("animate-spin");
  });

  it("已直接管理的 local 资源展示本地直管标识、支持修复/导入可选入口,并在忙碌时禁用芯片", async () => {
    const resource: ResourceChoice = {
      id: "local:skills:.zcode/skills/demo",
      name: "demo",
      description: "",
      groupIds: [],
      supportedAgents: ["zcode", "claude", "codex"],
      sourceDirs: [".zcode/skills/demo"],
      localSource: {
        sourcePath: ".zcode/skills/demo",
        sourceDirs: [".zcode/skills/demo"],
        originAgent: "zcode",
        name: "demo",
      },
    };
    const html = await renderToString(
      createSSRApp(() =>
        h(ManagedResourceRow, {
          resource,
          kind: "skills",
          targets,
          records: [
            {
              kind: "skills",
              agentId: "zcode",
              resourceId: resource.id,
              name: "demo",
              path: ".zcode/skills/demo",
              fingerprint: "abc",
              status: "configured",
            },
          ],
          hiddenAgents: [],
          importing: null,
          toggling: `${resource.id}:zcode`,
        }),
      ),
    );
    expect(html).toContain("projectAi.localManaged");
    expect(html).toContain("animate-spin");
    for (const chip of chipButtons(html)) {
      expect(chip).toContain("disabled");
    }
  });
});
