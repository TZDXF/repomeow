import { computed, ref } from "vue";
import { defineStore } from "pinia";
import { useLocalStorage } from "@vueuse/core";
import { cmd } from "@/lib/tauri";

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
export interface WorkbenchState {
  workspaces: Workspace[];
  visits: Record<number, Visit>;
}
export function copyFilters(filters: Filters): Filters {
  return { ...filters, tags: [...filters.tags], statuses: [...filters.statuses] };
}
export function emptyFilters(): Filters {
  return { query: "", tags: [], scope: "all", statuses: [] };
}
// 同一个 WebView 配置可连接不同的 REPOMEOW_DATA_DIR，项目 id 仅在数据根内唯一。
export const workbenchRoot = ref("");

/** 读取旧版 localStorage 的 groups/visits；null 表示 JSON 损坏（保留旧键，下次重试）。 */
export function readLegacyWorkbench(
  storage: Pick<Storage, "getItem"> | undefined,
  root: string,
): WorkbenchState | null {
  const groupsText = storage?.getItem(`repomeow:workbench:${root}:groups`) ?? null,
    visitsText = storage?.getItem(`repomeow:workbench:${root}:visits`) ?? null;
  if (groupsText === null && visitsText === null) {
    return { workspaces: [], visits: {} };
  }
  try {
    const workspaces: Workspace[] = groupsText === null ? [] : JSON.parse(groupsText),
      visits: Record<number, Visit> = visitsText === null ? {} : JSON.parse(visitsText);
    if (!Array.isArray(workspaces)) {
      throw new TypeError("legacy workbench groups is not an array");
    }
    if (!visits || typeof visits !== "object" || Array.isArray(visits)) {
      throw new TypeError("legacy workbench visits is not an object");
    }
    return { workspaces, visits };
  } catch (error) {
    console.warn("Failed to parse legacy workbench state", error);
    return null;
  }
}

export const useWorkbenchStore = defineStore("workbench", () => {
  const key = (name: string) => computed(() => `repomeow:workbench:${workbenchRoot.value}:${name}`),
    saved = useLocalStorage<{ name: string; filters: Filters }[]>(key("saved"), []),
    collapsedDirs = useLocalStorage<string[]>(key("collapsedDirs"), []),
    workspacesOpen = useLocalStorage(key("workspacesOpen"), true),
    tagsOpen = useLocalStorage(key("tagsOpen"), true),
    directoriesOpen = useLocalStorage(key("directoriesOpen"), false),
    workspaceOrder = useLocalStorage<string[]>(key("workspaceOrder"), []),
    hiddenWorkspaceIds = useLocalStorage<string[]>(key("hiddenWorkspaceIds"), []),
    tagOrder = useLocalStorage<string[]>(key("tagOrder"), []),
    statusOrder = useLocalStorage<string[]>(key("statusOrder"), []),
    groups = ref<Workspace[]>([]),
    visits = ref<Record<number, Visit>>({}),
    filters = ref(emptyFilters()),
    launcher = ref(false),
    chatTarget = ref<number | null>(null);

  // reload 序号与本地写入版本共同防止迟到响应回写旧状态。
  let reloadSequence = 0,
    mutationVersion = 0,
    initializing: Promise<void> | null = null,
    confirmedVisits: Record<number, Visit> = {};
  const visitVersions = new Map<number, number>();

  function applyState(state: WorkbenchState) {
    groups.value = state.workspaces ?? [];
    // 访问统计只增不减：reload 回来的旧快照不能覆盖正在乐观记录的较新值。
    const merged: Record<number, Visit> = { ...(state.visits ?? {}) };
    for (const [id, visit] of Object.entries(visits.value)) {
      const key = Number(id);
      merged[key] = mergeVisit(merged[key], visit);
    }
    visits.value = merged;
    confirmedVisits = { ...(state.visits ?? {}) };
  }

  /** 重读 DB 状态；期间若有本地写入或更新的 reload，丢弃迟到的旧快照。 */
  async function reload(): Promise<void> {
    const sequence = ++reloadSequence,
      version = mutationVersion,
      state = await cmd<WorkbenchState>("get_workbench_state");
    if (sequence !== reloadSequence || version !== mutationVersion) {
      return;
    }
    applyState(state);
  }

  async function migrateLegacy() {
    const storage = (globalThis as { localStorage?: Storage }).localStorage,
      root = workbenchRoot.value,
      groupsKey = `repomeow:workbench:${root}:groups`,
      visitsKey = `repomeow:workbench:${root}:visits`,
      legacy = readLegacyWorkbench(storage, root);
    if (!legacy) {
      return;
    }
    try {
      // 后端按原子幂等标记处理；无旧数据也调用，完成「已迁移」标记。
      await cmd("import_legacy_workbench", {
        workspaces: legacy.workspaces,
        visits: legacy.visits,
      });
      storage?.removeItem(groupsKey);
      storage?.removeItem(visitsKey);
      if (legacy.workspaces.length || Object.keys(legacy.visits).length) {
        await reload();
      }
    } catch (error) {
      // 旧键保留，下次 init 重试；迁移失败不能中断 App 其余初始化。
      console.warn("Failed to import legacy workbench state", error);
    }
  }

  async function doInit() {
    await reload();
    await migrateLegacy();
  }

  /** 幂等初始化：并发调用共享同一轮；完成后再次调用会重新读取 DB（迁移本身幂等）。 */
  function init(): Promise<void> {
    if (!initializing) {
      initializing = doInit().finally(() => {
        initializing = null;
      });
    }
    return initializing;
  }

  function equalsIds(a: number[], b: number[]) {
    return a.length === b.length && a.every((id, index) => id === b[index]);
  }

  /** 保存成功后用后端返回值更新 groups，并处理 save_workspace 对其它组的移出语义。 */
  function upsertWorkspace(workspace: Workspace) {
    const selected = new Set(workspace.ids),
      next = groups.value
        .filter((group) => group.id !== workspace.id)
        .map((group) => ({ ...group, ids: group.ids.filter((id) => !selected.has(id)) }));
    const index = groups.value.findIndex((group) => group.id === workspace.id);
    if (index >= 0) {
      next.splice(index, 0, workspace);
    } else {
      next.push(workspace);
    }
    groups.value = next;
  }

  async function saveWorkspace(input: {
    id?: string | null;
    name: string;
    projectIds: number[];
  }): Promise<Workspace> {
    mutationVersion++;
    const workspace = await cmd<Workspace>("save_workspace", {
      id: input.id ?? null,
      name: input.name,
      projectIds: input.projectIds,
    });
    mutationVersion++;
    upsertWorkspace(workspace);
    return workspace;
  }

  async function deleteWorkspace(id: string): Promise<void> {
    mutationVersion++;
    await cmd("delete_workspace", { id });
    mutationVersion++;
    groups.value = groups.value.filter((group) => group.id !== id);
    hiddenWorkspaceIds.value = hiddenWorkspaceIds.value.filter((item) => item !== id);
    saved.value = saved.value.filter((item) => item.filters.scope !== id);
    if (filters.value.scope === id) {
      filters.value = emptyFilters();
    }
  }

  /**
   * 旧归组语义的异步版本：本地先按原语义移动，再把每个变化的工作空间存到后端。
   * target 为空（拖到「未分组」）时，从来源工作空间保存移除。
   */
  async function assign(ids: number[], target?: Workspace): Promise<void> {
    const selected = [...new Set(ids)];
    if (!selected.length) {
      return;
    }
    const selectedIds = new Set(selected),
      before = groups.value.map((group) => ({ ...group, ids: [...group.ids] })),
      next = groups.value.map((group) => ({
        ...group,
        ids: group.ids.filter((id) => !selectedIds.has(id)),
      })),
      changed = target
        ? [target.id]
        : next
            .filter((group, index) => !equalsIds(group.ids, before[index]!.ids))
            .map((group) => group.id);
    if (target) {
      const dest = next.find((group) => group.id === target.id);
      if (!dest) {
        return;
      }
      dest.ids.push(...selected.filter((id) => !dest.ids.includes(id)));
    }
    if (!changed.length) {
      return;
    }
    mutationVersion++;
    groups.value = next;
    try {
      // 移到目标组只需保存目标：后端会以 project_id 主键原子地从旧组移出。
      // 移回未分组时数据库约束保证最多只有一个来源组需要保存。
      for (const id of changed) {
        const group = next.find((item) => item.id === id)!;
        const saved = await cmd<Workspace>("save_workspace", {
          id,
          name: group.name,
          projectIds: group.ids,
        });
        mutationVersion++;
        upsertWorkspace(saved);
      }
    } catch (error) {
      mutationVersion++;
      groups.value = before;
      throw error;
    }
  }

  /** 访问记录取并集：at 取较新、count 取较大，避免迟到的旧响应回退新状态。 */
  function mergeVisit(previous: Visit | undefined, upcoming: Visit): Visit {
    return {
      at: Math.max(previous?.at ?? 0, upcoming.at),
      count: Math.max(previous?.count ?? 0, upcoming.count),
    };
  }

  /**
   * 乐观记录一次主动访问；失败回滚。按项目递增版本号，旧响应不能覆盖较新的乐观
   * count/at（成功响应仍会更新已确认基线，供后续失败回滚）。
   */
  function visit(id: number): Promise<void> {
    const previous = visits.value[id],
      version = (visitVersions.get(id) ?? 0) + 1;
    visitVersions.set(id, version);
    visits.value = { ...visits.value, [id]: { at: Date.now(), count: (previous?.count ?? 0) + 1 } };
    mutationVersion++;
    return cmd<Visit>("record_project_visit", { projectId: id })
      .then((saved) => {
        confirmedVisits = { ...confirmedVisits, [id]: mergeVisit(confirmedVisits[id], saved) };
        if (visitVersions.get(id) !== version) {
          return;
        }
        mutationVersion++;
        visits.value = { ...visits.value, [id]: mergeVisit(visits.value[id], saved) };
      })
      .catch(() => {
        if (visitVersions.get(id) !== version) {
          return;
        }
        mutationVersion++;
        const confirmed = confirmedVisits[id] ?? previous;
        if (confirmed) {
          visits.value = { ...visits.value, [id]: confirmed };
        } else {
          const rest = { ...visits.value };
          delete rest[id];
          visits.value = rest;
        }
      });
  }

  return {
    visits,
    groups,
    saved,
    collapsedDirs,
    workspacesOpen,
    tagsOpen,
    directoriesOpen,
    workspaceOrder,
    hiddenWorkspaceIds,
    tagOrder,
    statusOrder,
    filters,
    launcher,
    chatTarget,
    init,
    reload,
    saveWorkspace,
    deleteWorkspace,
    visit,
    assign,
  };
});
