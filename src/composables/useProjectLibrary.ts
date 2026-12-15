import { homeDir } from "@tauri-apps/api/path";
import { computed, ref, watch } from "vue";
import { useNow } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { useTagsStore } from "@/stores/tags";
import { useTerminalStore } from "@/stores/terminal";
import { useWorkbenchStore, emptyFilters } from "@/stores/workbench";
import { useSettingsStore } from "@/stores/settings";
import { useProjectSearch } from "./useProjectSearch";
import { compareFavorited } from "@/lib/favorites";
import { directoryGroups, projectStatuses, searchProjects, statuses } from "@/lib/project-search";
import type { Project } from "@/types";

export function useProjectLibrary() {
  const { t } = useI18n(),
    tags = useTagsStore(),
    bench = useWorkbenchStore(),
    settings = useSettingsStore(),
    terminal = useTerminalStore(),
    { all, index, openExternal } = useProjectSearch(),
    now = useNow({ interval: 60000 }),
    f = computed(() => bench.filters),
    running = computed(
      () =>
        new Set(
          terminal.sessions
            .filter((s) => !s.interactive && s.status === "running")
            .map((s) => s.project_id),
        ),
    ),
    recent = computed(() =>
      all.value
        .filter((p) => bench.visits[p.id])
        .sort((a, b) => bench.visits[b.id]!.at - bench.visits[a.id]!.at),
    ),
    activeIds = computed(() => new Set(all.value.map((p) => p.id))),
    primary = computed(() => [
      { id: "all", name: t("workbench.all"), ids: [...activeIds.value] },
      {
        id: "favorites",
        name: t("workbench.favorites"),
        ids: all.value.filter((p) => p.favorited_at).map((p) => p.id),
      },
      { id: "recent", name: t("workbench.recent"), ids: recent.value.map((p) => p.id) },
    ]),
    workspaces = computed(() => {
      const assigned = new Set(bench.groups.flatMap((g) => g.ids));
      return [
        ...bench.groups.map((g) => ({ ...g, ids: g.ids.filter((id) => activeIds.value.has(id)) })),
        {
          id: "ungrouped",
          name: t("workbench.ungrouped"),
          ids: [...activeIds.value].filter((id) => !assigned.has(id)),
        },
      ];
    }),
    home = ref(""),
    folders = computed(() => directoryGroups(all.value, home.value)),
    scope = computed<{ id: string; name: string; ids: number[]; path?: string } | undefined>(() => {
      const id = f.value.scope;
      return (
        primary.value.find((s) => s.id === id) ??
        workspaces.value.find((s) => s.id === id) ??
        folders.value.find((s) => s.id === id)
      );
    }),
    tagList = computed(() => {
      const counts = new Map<number, number>();
      for (const p of all.value) {
        for (const tag of p.tags) {
          counts.set(tag.id, (counts.get(tag.id) ?? 0) + 1);
        }
      }
      return tags.tags
        .map((tag) => ({
          ...tag,
          count: counts.get(tag.id) ?? 0,
          pinned: bench.pinnedTags.includes(tag.id),
        }))
        .sort((a, b) => Number(b.pinned) - Number(a.pinned));
    }),
    flags = computed(
      () =>
        new Map(
          all.value.map((p) => [
            p.id,
            projectStatuses(p, running.value, bench.visits[p.id], now.value.getTime()),
          ]),
        ),
    ),
    counts = computed(() =>
      statuses.map((key) => ({
        key,
        count: all.value.filter((p) => flags.value.get(p.id)?.[key]).length,
      })),
    ),
    filtered = computed(
      () =>
        !!(
          f.value.query.trim() ||
          f.value.tags.length ||
          f.value.statuses.length ||
          f.value.scope !== "all"
        ),
    ),
    matching = computed(() => {
      const ids = new Set(scope.value?.ids),
        { tags, statuses: selected } = f.value;
      return index.value.filter(
        ({ project: p }) =>
          ids.has(p.id) &&
          tags.every((id) => p.tags.some((tag) => tag.id === id)) &&
          (!selected.length ||
            statuses.some((key) => selected.includes(key) && flags.value.get(p.id)?.[key])),
      );
    });
  void homeDir()
    .then((path) => {
      home.value = path;
    })
    .catch(() => {
      /* 浏览器预览中保留绝对路径 */
    });
  function compare(a: Project, b: Project) {
    const key = f.value.scope === "recent" ? "recent" : settings.projectsSortKey,
      visits = bench.visits;
    if (key === "recent") {
      return (visits[b.id]?.at ?? 0) - (visits[a.id]?.at ?? 0);
    }
    if (key === "frequency") {
      return (visits[b.id]?.count ?? 0) - (visits[a.id]?.count ?? 0);
    }
    const favorite = compareFavorited(a, b);
    if (favorite) {
      return favorite;
    }
    if (key === "created") {
      return b.created_at - a.created_at;
    }
    if (key === "updated") {
      return (b.git?.last_commit_at ?? b.updated_at) - (a.git?.last_commit_at ?? a.updated_at);
    }
    return 0;
  }
  const results = computed(() =>
    searchProjects(matching.value, f.value.query, bench.visits, compare),
  );
  function select(id: string) {
    bench.filters = id === "all" ? emptyFilters() : { ...f.value, scope: id };
  }
  watch(
    () => tags.tags,
    () => {
      f.value.tags = f.value.tags.filter((id) => tags.tags.some((tag) => tag.id === id));
    },
  );
  return {
    all,
    scope,
    primary,
    workspaces,
    folders,
    select,
    recent,
    tagList,
    counts,
    filtered,
    results,
    openExternal,
    now,
  };
}
export type Library = ReturnType<typeof useProjectLibrary>;
