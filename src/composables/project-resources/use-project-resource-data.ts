import { computed, onBeforeUnmount, ref, watch, type Ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  loadProjectResources,
  mergeSkillsByName,
  type ProjectAiTarget,
  type ProjectResourceKind,
  type ProjectResourceSnapshot,
  type ResourceChoice,
  type ResourceDeployment,
  type UnmanagedItem,
} from "@/lib/project-ai-resources";
import { mergeResourceRows, type UnifiedResourceRow } from "@/lib/project-ai-rows";
import { joinPath } from "@/lib/path";
import type { ProjectAiAssets } from "@/types";

export type { UnmanagedItem } from "@/lib/project-ai-resources";
export { unmanagedOwners, unmanagedOwnerSource } from "@/lib/project-ai-rows";

/** 分组筛选里的「未分组」桶 id(真实分组不会用到)。 */
export const UNGROUPED_FILTER = "__ungrouped";

/** 项目资源列表 = 已添加(shortlist)∪ 已部署;来源被删除时回退部署记录里的名字。 */
export function buildListedResources(data: ProjectResourceSnapshot | null): ResourceChoice[] {
  const ids = new Set<string>(data?.shortlist ?? []);
  for (const d of data?.deployments ?? []) {
    ids.add(d.resourceId);
  }
  const resources: ResourceChoice[] = [];
  for (const id of ids) {
    const existing = data?.resources.find((r) => r.id === id);
    if (existing) {
      resources.push(existing);
      continue;
    }
    const record = data?.deployments.find((d) => d.resourceId === id);
    resources.push({
      id,
      name: record?.name ?? id,
      description: "",
      groupIds: [],
      supportedAgents: [],
    });
  }
  return resources;
}

/** 非托管条目:skills 按名称跨 Agent 目录去重(扫描保留全部实例,合并只在展示层)。 */
export function buildUnmanagedItems(
  kind: ProjectResourceKind,
  assets: ProjectAiAssets | null,
  deployments: ResourceDeployment[],
  targets: ProjectAiTarget[],
  resources: ResourceChoice[] = [],
): UnmanagedItem[] {
  const localSources = resources.flatMap((r) => (r.localSource ? [r.localSource] : []));
  if (kind === "skills") {
    const localDirs = new Set(localSources.flatMap((l) => l.sourceDirs)),
      skills =
        assets?.skills.filter(
          (s) => !deployments.some((d) => d.path === s.dir) && !localDirs.has(s.dir),
        ) ?? [];
    return mergeSkillsByName(
      skills,
      targets.map((a) => a.skillPath),
    ).map((s) => ({
      key: `skill:${s.name}`,
      name: s.name,
      path: joinPath(s.dirs[0], "SKILL.md"),
      source: s.dirs[0],
      sources: s.dirs,
      description: s.description,
    }));
  }
  const localMcpKeys = new Set(localSources.map((l) => `${l.sourcePath}#${l.name}`)),
    servers =
      assets?.mcp.flatMap((file) =>
        file.servers
          .filter(
            (s) =>
              !deployments.some((d) => d.path === file.path && d.name === s.name) &&
              !localMcpKeys.has(`${file.path}#${s.name}`),
          )
          .map((s) => ({ name: s.name, path: file.path })),
      ) ?? [];
  return servers.map((s) => ({
    key: `mcp:${s.path}:${s.name}`,
    name: s.name,
    path: s.path,
    source: s.path,
    sources: [s.path],
    description: "",
  }));
}

export function findDeployment(
  records: ResourceDeployment[],
  agentId: string,
): ResourceDeployment | undefined {
  return records.find((d) => d.agentId === agentId);
}

/** 可见 Agent:统一服从设置页显隐;未隐藏但已部署的不支持目标仍保留,允许解除配置。 */
export function visibleResourceAgents(
  targets: ProjectAiTarget[],
  kind: ProjectResourceKind,
  records: ResourceDeployment[],
  hiddenAgents: string[],
): ProjectAiTarget[] {
  return targets.filter(
    (a) =>
      (kind === "skills" || !!a.mcpPath || !!findDeployment(records, a.id)) &&
      !hiddenAgents.includes(a.id),
  );
}

export interface ProjectResourceDataOptions {
  projectPath: () => string;
  kind: () => ProjectResourceKind;
  revision: () => number;
  targets: () => ProjectAiTarget[];
  assets: () => ProjectAiAssets | null;
}

/**
 * 项目资源区数据层:快照加载(序号守卫防过期提交)、托管/非托管列表派生、
 * 分组筛选与部署记录查询。动作(分配/导入/删除/修复)见 use-resource-actions /
 * use-resource-repair;变更后不自行刷新,由 changed 回调驱动父组件重扫资产。
 */
export function useProjectResourceData(options: ProjectResourceDataOptions) {
  const { t } = useI18n(),
    data = ref<ProjectResourceSnapshot | null>(null),
    loading = ref(false),
    error = ref(""),
    activeFilter = ref(""),
    /** 非托管检测用的 assets 快照:仅在 load() 提交 deployments 时同步更新,保证两侧数据成对一致,杜绝刷新期间的幽灵行。 */
    assetsSnapshot = ref<ProjectAiAssets | null>(null);
  let sequence = 0;
  onBeforeUnmount(() => sequence++);
  /** 已有数据时的刷新走静默模式(不闪 loading),配合父组件协调好的时序,避免整列视觉闪动。 */
  async function load() {
    const seq = ++sequence,
      silent = !!data.value;
    if (!silent) {
      loading.value = true;
    }
    error.value = "";
    try {
      const next = await loadProjectResources(options.projectPath(), options.kind());
      if (seq === sequence) {
        data.value = next;
        assetsSnapshot.value = options.assets();
      }
    } catch (e) {
      if (seq === sequence) {
        error.value = String(e);
        data.value = null;
      }
    } finally {
      if (!silent && seq === sequence) {
        loading.value = false;
      }
    }
  }
  watch(
    () => [options.projectPath(), options.kind(), options.revision()],
    () => {
      void load();
    },
    { immediate: true },
  );
  watch(
    () => [options.projectPath(), options.kind()],
    () => {
      data.value = null;
      assetsSnapshot.value = null;
      activeFilter.value = "";
    },
  );
  const listedChoices = computed(() => buildListedResources(data.value)),
    unmanagedItems = computed<UnmanagedItem[]>(() =>
      buildUnmanagedItems(
        options.kind(),
        assetsSnapshot.value,
        data.value?.deployments ?? [],
        options.targets(),
        data.value?.resources ?? [],
      ),
    ),
    /** 统一行列表:同名(含库资源/本地来源/未托管扫描)合并为一行,行数与顶部计数一致。 */
    rows = computed<UnifiedResourceRow[]>(() =>
      mergeResourceRows(
        options.kind(),
        listedChoices.value,
        unmanagedItems.value,
        data.value?.deployments ?? [],
      ),
    ),
    groupDefs = computed(() => {
      if (options.kind() !== "skills") {
        return [] as { id: string; name: string }[];
      }
      const knownIds = new Set((data.value?.groups ?? []).map((g) => g.id)),
        defs: { id: string; name: string }[] = [];
      for (const g of data.value?.groups ?? []) {
        if (rows.value.some((r) => r.groupIds.includes(g.id))) {
          defs.push({ id: g.id, name: g.name });
        }
      }
      const sources = [
        ...new Set(rows.value.map((r) => r.source).filter((s): s is string => !!s)),
      ].sort();
      for (const s of sources) {
        defs.push({ id: `source:${s}`, name: s });
      }
      if (rows.value.some((r) => !r.groupIds.some((id) => knownIds.has(id)) && !r.source)) {
        defs.push({ id: UNGROUPED_FILTER, name: t("projectAi.ungrouped") });
      }
      return defs;
    }),
    filters = computed(() => groupDefs.value.map((g) => ({ ...g, count: groupCount(g) })));
  function matchesFilter(row: UnifiedResourceRow, filterId: string): boolean {
    if (!filterId) {
      return true;
    }
    if (filterId === UNGROUPED_FILTER) {
      const knownIds = new Set((data.value?.groups ?? []).map((g) => g.id));
      return !row.groupIds.some((id) => knownIds.has(id)) && !row.source;
    }
    if (filterId.startsWith("source:")) {
      return row.source === filterId.slice("source:".length);
    }
    return row.groupIds.includes(filterId);
  }
  watch(groupDefs, (next) => {
    if (activeFilter.value && !next.some((g) => g.id === activeFilter.value)) {
      activeFilter.value = "";
    }
  });
  const filteredRows = computed(() =>
    rows.value.filter((r) => matchesFilter(r, activeFilter.value)),
  );
  function groupCount(group: { id: string }) {
    return rows.value.filter((r) => matchesFilter(r, group.id)).length;
  }
  function records(id: string): ResourceDeployment[] {
    return data.value?.deployments.filter((d) => d.resourceId === id) ?? [];
  }
  return {
    data: data as Ref<ProjectResourceSnapshot | null>,
    loading,
    error,
    assetsSnapshot,
    activeFilter,
    rows,
    filteredRows,
    filters,
    groupCount,
    records,
  };
}
