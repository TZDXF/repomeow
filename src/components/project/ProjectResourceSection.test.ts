import { createSSRApp, defineComponent, h, nextTick } from "vue";
import { renderToString } from "vue/server-renderer";
import { beforeEach, describe, expect, it, vi } from "vitest";
import ProjectResourceSection from "./ProjectResourceSection.vue";
import type {
  ProjectResourceSnapshot,
  ResourceChoice,
  ResourceDeployment,
} from "@/lib/project-ai-resources";
import type { ProjectAiAssets } from "@/types";
import { mountMemory } from "@/test-utils/memory-renderer";
import { loadClientSfc } from "@/test-utils/client-sfc";
import {
  useProjectResourceData,
  visibleResourceAgents,
} from "@/composables/project-resources/use-project-resource-data";
import { useResourceActions } from "@/composables/project-resources/use-resource-actions";
import {
  repairableRecordsOf,
  useResourceRepair,
} from "@/composables/project-resources/use-resource-repair";
import {
  agentRecordsOf,
  isRowAgentActive,
  previewTargetOf,
  rowAgentSelectable,
  unmanagedOwnerSource,
} from "@/lib/project-ai-rows";
import { joinPath } from "@/lib/path";

const mocks = vi.hoisted(() => ({
  onCliDataChanged: vi.fn(),
  changed: vi.fn(),
  load: vi.fn(),
  assign: vi.fn(),
  assignLocal: vi.fn(),
  remove: vi.fn(),
  deleteUnmanaged: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
}));

vi.mock("@/lib/cli-sync", () => ({ onCliDataChanged: mocks.onCliDataChanged }));
vi.mock("vue-i18n", async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  useI18n: () => ({
    t: (key: string) =>
      ({
        "projectAi.localManaged": "本地直管",
        "projectAi.sectionHint": "点击 Agent 标签切换部署。",
        "projectAi.import": "导入",
      })[key] ?? key,
  }),
}));
vi.mock("vue-router", () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock("@/stores/settings", () => ({
  useSettingsStore: () => ({ hiddenResourceAgents: [], resourceAgentOrder: [] }),
}));
vi.mock("vue-sonner", () => ({
  toast: { error: mocks.toastError, success: mocks.toastSuccess },
}));
vi.mock("@/lib/project-ai-resources", async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  loadProjectResources: mocks.load,
  assignProjectResource: mocks.assign,
  assignLocalProjectResource: mocks.assignLocal,
  removeProjectResource: mocks.remove,
  deleteUnmanagedProjectResource: mocks.deleteUnmanaged,
  repairProjectResource: vi.fn(),
}));
vi.mock("@/lib/resource-agents", () => ({ sortResourceAgents: (items: unknown[]) => items }));

vi.mock("./ProjectResourceAddDialog.vue", () => ({ default: () => null }));
vi.mock("./resource-section/RepairDialog.vue", () => ({ default: () => null }));
vi.mock("@/components/common/ProjectDialog.vue", () => ({ default: () => null }));
vi.mock("@/components/ui/dialog", () => ({
  Dialog: () => null,
  DialogContent: () => null,
  DialogDescription: () => null,
  DialogFooter: () => null,
  DialogHeader: () => null,
  DialogTitle: () => null,
}));
vi.mock("@/components/ui/button", () => ({
  Button: defineComponent({
    setup:
      (_, { slots, attrs }) =>
      () =>
        h("button", attrs, slots.default?.()),
  }),
}));

const targets = [
  { id: "claude", name: "Claude Code", skillPath: ".claude/skills", mcpPath: ".mcp.json" },
  { id: "codex", name: "Codex", skillPath: ".agents/skills", mcpPath: ".codex/config.toml" },
  { id: "zcode", name: "ZCode", skillPath: ".zcode/skills", mcpPath: ".zcode/config.json" },
];

function lib(id: string, name: string): ResourceChoice {
  return {
    id,
    name,
    description: "库描述",
    groupIds: [],
    supportedAgents: ["claude", "codex", "zcode"],
  };
}
function localChoice(dir: string, name: string): ResourceChoice {
  return {
    id: `local:skills:${dir}`,
    name,
    description: "",
    groupIds: [],
    supportedAgents: ["claude", "codex", "zcode"],
    localSource: {
      sourcePath: dir,
      sourceDirs: [dir],
      originAgent: "zcode",
      name,
    },
  };
}
function rec(resourceId: string, agentId: string): ResourceDeployment {
  return {
    kind: "skills",
    agentId,
    resourceId,
    name: resourceId,
    path: `.claude/skills/${agentId}`,
    fingerprint: "fp",
    status: "configured",
  };
}

async function flush() {
  await new Promise((r) => setTimeout(r, 0));
  await nextTick();
}

describe("ProjectResourceSection CLI 同步与统一行集成", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("订阅 project-ai/resource 写域并复用 changed 事件通知父级协调刷新", async () => {
    mocks.load.mockResolvedValue(snapshotFixture().snapshot);
    await renderToString(
      createSSRApp(() =>
        h(ProjectResourceSection, {
          projectPath: "/tmp/demo",
          kind: "skills",
          targets,
          assets: null,
          revision: 0,
          from: "/projects/1",
          onChanged: mocks.changed,
        }),
      ),
    );
    expect(mocks.onCliDataChanged).toHaveBeenCalledTimes(1);
    const [domains, callback] = mocks.onCliDataChanged.mock.calls[0];
    expect(domains).toEqual(["project-ai", "resource"]);
    expect(typeof callback).toBe("function");
    callback();
    expect(mocks.changed).toHaveBeenCalledTimes(1);
  });

  it("本地来源+库来源+同名未托管合并后同名只出现一行;点击 Agent 图标触发对应部署接口", async () => {
    const { snapshot, assets } = snapshotFixture();
    mocks.load.mockResolvedValue(snapshot);
    mocks.assign.mockResolvedValue({ applied: 1, failures: [] });
    mocks.assignLocal.mockResolvedValue({ applied: 1, failures: [] });

    const Stub = () => null;
    const Btn = defineComponent({
      setup:
        (
          _: unknown,
          {
            attrs,
            slots,
          }: { attrs: Record<string, unknown>; slots: Record<string, (() => unknown) | undefined> },
        ) =>
        () =>
          h("button", attrs, slots.default?.() as never),
    });
    const iconProxy = new Proxy({}, { get: () => Stub });
    const rowStubs: Record<string, unknown> = {
      "vue-i18n": { useI18n: () => ({ t: (k: string) => k }) },
      "@iconify/vue": { Icon: Stub },
      "@lucide/vue": iconProxy,
      "@/lib/agent-icons": { agentBrandIcon: () => null },
      "@/components/ui/button": { Button: Btn },
      "@/lib/project-ai-rows": {
        agentRecordsOf,
        isRowAgentActive,
        rowAgentSelectable,
        unmanagedOwnerSource,
      },
      "@/composables/project-resources/use-project-resource-data": { visibleResourceAgents },
      "@/composables/project-resources/use-resource-repair": { repairableRecordsOf },
    };
    const ManagedRow = loadClientSfc(
      new URL("./resource-section/ManagedResourceRow.vue", import.meta.url),
      rowStubs,
      "section-row-test",
    );
    const Section = loadClientSfc(
      new URL("./ProjectResourceSection.vue", import.meta.url),
      {
        "vue-i18n": { useI18n: () => ({ t: (k: string) => k }) },
        "vue-router": { useRouter: () => ({ push: vi.fn() }) },
        "@lucide/vue": iconProxy,
        "@/stores/settings": {
          useSettingsStore: () => ({ hiddenResourceAgents: [], resourceAgentOrder: [] }),
        },
        "@/lib/cli-sync": { onCliDataChanged: mocks.onCliDataChanged },
        "@/lib/project-ai-resources": {
          loadProjectResources: mocks.load,
          assignProjectResource: mocks.assign,
          assignLocalProjectResource: mocks.assignLocal,
          removeProjectResource: mocks.remove,
          deleteUnmanagedProjectResource: mocks.deleteUnmanaged,
          repairProjectResource: vi.fn(),
        },
        "@/lib/project-ai-rows": { previewTargetOf },
        "@/lib/path": { joinPath },
        "@/lib/resource-agents": { sortResourceAgents: (i: unknown[]) => i },
        "@/composables/project-resources/use-project-resource-data": { useProjectResourceData },
        "@/composables/project-resources/use-resource-actions": { useResourceActions },
        "@/composables/project-resources/use-resource-repair": { useResourceRepair },
        "@/components/ui/button": { Button: Btn },
        "@/components/ui/dialog": {
          DialogContent: Stub,
          DialogDescription: Stub,
          DialogFooter: Stub,
          DialogHeader: Stub,
          DialogTitle: Stub,
        },
        "@/components/common/ProjectDialog.vue": { __esModule: true, default: Stub },
        "./resource-section/ManagedResourceRow.vue": { __esModule: true, default: ManagedRow },
        "./resource-section/RepairDialog.vue": { __esModule: true, default: Stub },
        "./ProjectResourceAddDialog.vue": { __esModule: true, default: Stub },
      },
      "section-test",
    );

    const m = mountMemory(Section, {
      projectPath: "/tmp/demo",
      kind: "skills",
      targets,
      assets,
      revision: 0,
      from: "/projects/1",
      onChanged: mocks.changed,
    });
    await flush();
    await nextTick();

    const rowEls = m.findAll((n) => typeof n.props["data-row-key"] === "string");
    expect(rowEls.map((n) => n.props["data-row-key"])).toEqual([
      "skills:i18n-translator",
      "skills:release-tagge",
    ]);
    const allText = m.text();
    expect(allText).not.toContain("本地直管");
    expect(allText).not.toContain("projectAi.localManaged");

    // 点击 i18n-translator 行的 codex 芯片(未部署):库资源已有 claude → 库部署接口加入 codex
    const firstRow = rowEls[0];
    const chip = m
      .findAll((n) => n.props["data-agent-id"] === "codex")
      .find((n) => {
        let p = n.parent;
        while (p) {
          if (p === firstRow) {
            return true;
          }
          p = p.parent;
        }
        return false;
      })!;
    (chip.props.onClick as () => void)();
    await flush();
    expect(mocks.assign).toHaveBeenCalledTimes(1);
    expect(mocks.assign).toHaveBeenCalledWith(
      expect.objectContaining({ resourceId: "lib-i18n", agentIds: ["claude", "codex"] }),
    );
    expect(mocks.assignLocal).not.toHaveBeenCalled();
    expect(mocks.toastError).not.toHaveBeenCalled();
    expect(mocks.changed).toHaveBeenCalled();

    const trash = m.findAll((n) => !!n.props["data-remove-row"])[0];
    expect(trash).toBeTruthy();
    m.unmount();
  });
});

function snapshotFixture(): { snapshot: ProjectResourceSnapshot; assets: ProjectAiAssets } {
  const localI18n = localChoice(".zcode/skills/i18n-translator", "i18n-translator");
  const resources = [
    localI18n,
    lib("lib-i18n", "i18n-translator"),
    lib("lib-rel", "release-tagge"),
  ];
  return {
    snapshot: {
      revision: "rev-1",
      groups: [],
      resources,
      deployments: [rec(localI18n.id, "zcode"), rec("lib-i18n", "claude")],
      shortlist: ["lib-i18n", "lib-rel"],
      sourceError: null,
    },
    assets: {
      files: [],
      mcp: [],
      skills: [
        {
          dir: ".claude/skills/release-tagge",
          name: "release-tagge",
          description: "本地未托管描述",
          descriptionTokenCount: 0,
          tokenCount: 0,
        },
      ],
    },
  };
}
