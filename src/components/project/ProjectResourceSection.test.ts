import { createSSRApp, h, ref } from "vue";
import { renderToString } from "vue/server-renderer";
import { describe, expect, it, vi } from "vitest";
import ProjectResourceSection from "./ProjectResourceSection.vue";

const mocks = vi.hoisted(() => ({
  onCliDataChanged: vi.fn(),
  changed: vi.fn(),
}));

vi.mock("@/lib/cli-sync", () => ({ onCliDataChanged: mocks.onCliDataChanged }));
vi.mock("vue-i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));
vi.mock("vue-router", () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock("@/stores/settings", () => ({
  useSettingsStore: () => ({ hiddenResourceAgents: [], resourceAgentOrder: [] }),
}));
vi.mock("@/composables/project-resources/use-project-resource-data", () => ({
  useProjectResourceData: () => ({
    data: ref<unknown>(null),
    loading: ref<boolean>(false),
    error: ref<string>(""),
    activeFilter: ref<string>(""),
    listed: ref<unknown[]>([]),
    unmanaged: ref<unknown[]>([]),
    filters: ref<unknown[]>([]),
    filtered: ref<unknown[]>([]),
    filteredUnmanaged: ref<unknown[]>([]),
    groupCount: () => 0,
    records: () => [],
  }),
}));
vi.mock("@/composables/project-resources/use-resource-actions", () => ({
  useResourceActions: () => ({
    removeTargets: ref<unknown[]>([]),
    removing: ref<boolean>(false),
    unmanagedRemoveTarget: ref<unknown>(null),
    removingUnmanaged: ref<boolean>(false),
    importing: ref<boolean>(false),
    toggling: ref<unknown>(null),
    toggleAgent: vi.fn(),
    configureUnmanaged: vi.fn(),
    importLocal: vi.fn(),
    importUnmanaged: vi.fn(),
    confirmRemove: vi.fn(),
    confirmRemoveUnmanaged: vi.fn(),
  }),
}));
vi.mock("@/composables/project-resources/use-resource-repair", () => ({
  useResourceRepair: () => ({
    repairResource: ref<unknown>(null),
    repairing: ref<boolean>(false),
    repairRecords: ref<unknown[]>([]),
    repairAgentName: () => "",
    applyUpdate: vi.fn(),
    repairRecord: ref<unknown>(null),
  }),
}));
vi.mock("@/lib/resource-agents", () => ({ sortResourceAgents: (items: unknown[]) => items }));

vi.mock("./ProjectResourceAddDialog.vue", () => ({ default: () => null }));
vi.mock("./resource-section/ManagedResourceRow.vue", () => ({ default: () => null }));
vi.mock("./resource-section/UnmanagedResourceRow.vue", () => ({ default: () => null }));
vi.mock("./resource-section/RepairDialog.vue", () => ({ default: () => null }));
vi.mock("@/components/common/ProjectDialog.vue", () => ({ default: () => null }));
vi.mock("@/components/ui/button", () => ({ Button: () => null }));
vi.mock("@/components/ui/dialog", () => ({
  Dialog: () => null,
  DialogContent: () => null,
  DialogDescription: () => null,
  DialogFooter: () => null,
  DialogHeader: () => null,
  DialogTitle: () => null,
}));

describe("ProjectResourceSection CLI 同步", () => {
  it("订阅 project-ai/resource 写域并复用 changed 事件通知父级协调刷新", async () => {
    await renderToString(
      createSSRApp(() =>
        h(ProjectResourceSection, {
          projectPath: "/tmp/demo",
          kind: "skills",
          targets: [],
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
});
