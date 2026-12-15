import { computed, ref } from "vue";
import { defineStore } from "pinia";
import { useLocalStorage } from "@vueuse/core";

export interface Visit {
  at: number;
  count: number;
}
export interface Workspace {
  id: string;
  name: string;
  ids: number[];
}
export interface Filters {
  query: string;
  tags: number[];
  scope: string;
  statuses: string[];
}
export function copyFilters(filters: Filters): Filters {
  return { ...filters, tags: [...filters.tags], statuses: [...filters.statuses] };
}
export function emptyFilters(): Filters {
  return { query: "", tags: [], scope: "all", statuses: [] };
}
// 同一个 WebView 配置可连接不同的 REPOMEOW_DATA_DIR，项目 id 仅在数据根内唯一。
export const workbenchRoot = ref("");
export const useWorkbenchStore = defineStore("workbench", () => {
  const key = (name: string) => computed(() => `repomeow:workbench:${workbenchRoot.value}:${name}`),
    visits = useLocalStorage<Record<number, Visit>>(key("visits"), {}),
    groups = useLocalStorage<Workspace[]>(key("groups"), []),
    saved = useLocalStorage<{ name: string; filters: Filters }[]>(key("saved"), []),
    collapsedDirs = useLocalStorage<string[]>(key("collapsedDirs"), []),
    directoriesOpen = useLocalStorage(key("directoriesOpen"), false),
    pinnedTags = useLocalStorage<number[]>(key("tags"), []),
    workspaceOrder = useLocalStorage<string[]>(key("workspaceOrder"), []),
    tagOrder = useLocalStorage<string[]>(key("tagOrder"), []),
    statusOrder = useLocalStorage<string[]>(key("statusOrder"), []),
    filters = ref(emptyFilters()),
    launcher = ref(false),
    chatTarget = ref<number | null>(null);
  function visit(id: number) {
    visits.value[id] = { at: Date.now(), count: (visits.value[id]?.count ?? 0) + 1 };
  }
  function assign(ids: number[], target?: Workspace) {
    const selected = new Set(ids);
    for (const group of groups.value) {
      group.ids = group.ids.filter((id) => !selected.has(id));
    }
    target?.ids.push(...selected);
  }
  return {
    visits,
    groups,
    saved,
    collapsedDirs,
    directoriesOpen,
    pinnedTags,
    workspaceOrder,
    tagOrder,
    statusOrder,
    filters,
    launcher,
    chatTarget,
    visit,
    assign,
  };
});
