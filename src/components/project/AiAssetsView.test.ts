import { existsSync, readFileSync } from "node:fs";
import { createSSRApp, defineComponent, h } from "vue";
import { renderToString } from "vue/server-renderer";
import { describe, expect, it, vi } from "vitest";
import AiAssetsView from "./AiAssetsView.vue";
import type { Project } from "@/types";

const { pushMock } = vi.hoisted(() => ({ pushMock: vi.fn() }));

vi.mock("vue-i18n", () => ({
  useI18n: () => ({ t: (key: string) => key }),
}));
vi.mock("vue-router", () => ({
  useRouter: () => ({ push: pushMock }),
}));
vi.mock("vue-sonner", () => ({ toast: { error: vi.fn() } }));
vi.mock("@/lib/cli-sync", () => ({ onCliDataChanged: vi.fn() }));
vi.mock("@/composables/useProjectPageState", () => ({ onProjectPageReactivated: vi.fn() }));
vi.mock("@/lib/tauri", () => ({
  cmd: vi.fn().mockResolvedValue({ files: [] }),
}));
vi.mock("@/lib/project-ai-resources", () => ({
  listProjectAiTargets: vi.fn().mockResolvedValue([]),
}));
vi.mock("@/components/ui/button", () => ({
  Button: defineComponent({
    setup:
      (_, { slots }) =>
      () =>
        h("button", slots.default?.()),
  }),
}));
vi.mock("./ProjectResourceSection.vue", () => ({
  default: defineComponent({ setup: () => () => h("div") }),
}));
vi.mock("./AiFileDrawer.vue", () => ({
  default: defineComponent({ setup: () => () => h("div") }),
}));

const source = readFileSync(new URL("./AiAssetsView.vue", import.meta.url), "utf8"),
  project = { id: 1, name: "demo", path: "/tmp/demo" } as Project;

describe("项目详情页 AI 资产视图", () => {
  it("顶部保留管理资源库入口,且不渲染生成/重新生成 AGENTS.md 按钮", async () => {
    const html = await renderToString(createSSRApp(() => h(AiAssetsView, { project })));
    expect(html).toContain("aiAssets.title");
    expect(html).toContain("projectAi.manageLibrary");
    expect(html).not.toContain("aiAssets.generateAgentsMd");
    expect(html).not.toContain("aiAssets.regenerateAgentsMd");
    expect(html).not.toContain("aiAssets.generatingAgentsMd");
  });

  it("清理 AGENTS.md 生成专属状态、弹窗与死代码,文件区标题栏不留空操作位", () => {
    for (const removed of [
      "AgentsMdGenerateDialog",
      "agentsMdDialogOpen",
      "generateAgents",
      "cancelGenerateAgents",
      "hasAgentsMd",
      "generatingAgentsMd",
      "useAgentsMdStore",
      "useSettingsStore",
      "Sparkles",
      "regenerateAgentsMd",
      "generateAgentsMd",
    ]) {
      expect(source).not.toContain(removed);
    }
    expect(source).toContain('<div class="mb-2 border-b pb-2">');
    expect(source).not.toContain('<div class="mb-2 flex items-center gap-2 border-b pb-2">');
    expect(existsSync(new URL("./AgentsMdGenerateDialog.vue", import.meta.url))).toBe(false);
  });

  it("其他 AI 资产入口与文件预览逻辑不受影响", () => {
    expect(source).toContain("router.push({ name: 'settings', query: { category: 'resources' } })");
    expect(source).toContain('kind="skills"');
    expect(source).toContain('kind="mcp"');
    expect(source).toContain("@click=\"preview(file.path, file.kind === 'setting')\"");
    expect(source).toContain("<AiFileDrawer");
  });
});
