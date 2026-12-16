<script setup lang="ts">
import { computed, defineAsyncComponent, onUnmounted, ref, watch, nextTick } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { toast } from "vue-sonner";
import { useElementSize, useEventListener, useLocalStorage } from "@vueuse/core";
import {
  Layers,
  ArrowDownUp,
  BookmarkPlus,
  ChevronDown,
  ChevronRight,
  Clock3,
  FolderGit2,
  LayoutGrid,
  List,
  PanelLeft,
  Plus,
  RefreshCw,
  Search,
  X,
} from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import ScrollArea from "@/components/common/ScrollArea.vue";
import AddProjectDialog from "@/components/project/AddProjectDialog.vue";
import ProjectGitSummary from "@/components/project/ProjectGitSummary.vue";
import GitBatchSyncButton from "@/components/git/GitBatchSyncButton.vue";
import ProjectCard from "@/components/project/ProjectCard.vue";
import ProjectCompact from "@/components/project/ProjectCompact.vue";
import ProjectSidebar from "@/components/project/ProjectSidebar.vue";
import WorkspaceEditor from "@/components/project/WorkspaceEditor.vue";
import { useProjectLibrary } from "@/composables/useProjectLibrary";
import { useWorkbenchStore } from "@/stores/workbench";
import { useSettingsStore, type ProjectsSortKey } from "@/stores/settings";
import { useProjectsStore } from "@/stores/projects";
import { useTagsStore } from "@/stores/tags";
import { formatRelativeTime } from "@/lib/format";
import { isMacOS } from "@/lib/platform";
import {
  clampHomeSidebarWidth,
  HOME_SIDEBAR_DEFAULT_WIDTH,
  HOME_SIDEBAR_MAX_WIDTH,
  HOME_SIDEBAR_MIN_WIDTH,
  homeSidebarBounds,
} from "@/lib/home-sidebar";
import {
  droppedTagId,
  isTagDrag,
  projectDropKey,
  TAG_POINTER_DRAG_EVENT,
  type ProjectDropTarget,
  type TagPointerDragDetail,
} from "@/lib/tag-dnd";

const WorkspaceActions = defineAsyncComponent(
    () => import("@/components/project/WorkspaceActions.vue"),
  ),
  batch = ref<number[]>([]),
  batchProjects = computed(() => batch.value.flatMap((id) => store.getProjectById(id) ?? [])),
  recentRow = ref<HTMLElement>(),
  { width } = useElementSize(recentRow),
  recentLimit = computed(() => Math.max(1, Math.min(6, Math.floor((width.value + 12) / 192)))),
  { t } = useI18n(),
  router = useRouter(),
  bench = useWorkbenchStore(),
  settings = useSettingsStore(),
  store = useProjectsStore(),
  tags = useTagsStore(),
  library = useProjectLibrary(),
  { scope, tagList, results, recent, filtered, select, now } = library,
  sidebar = useLocalStorage("repomeow:home-sidebar", true),
  sidebarWidth = useLocalStorage("repomeow:home-sidebar-width", HOME_SIDEBAR_DEFAULT_WIDTH),
  homeLayout = ref<HTMLElement>(),
  sidebarPanel = ref<HTMLElement>(),
  { width: homeWidth } = useElementSize(homeLayout),
  { width: renderedSidebarWidth } = useElementSize(sidebarPanel),
  sidebarBounds = computed(() => homeSidebarBounds(homeWidth.value)),
  sidebarStyle = computed(() => ({
    width: `${sidebarWidth.value}px`,
    minWidth: `min(${HOME_SIDEBAR_MIN_WIDTH}px, calc(100% - min(480px, 50%)))`,
    maxWidth: `min(${HOME_SIDEBAR_MAX_WIDTH}px, calc(100% - min(480px, 50%)))`,
  })),
  resizingSidebar = ref(false),
  expanded = useLocalStorage("repomeow:home-recent", true),
  saving = ref(false),
  checking = ref(false),
  cursor = ref(-1),
  tagDropTarget = ref<string | null>(null),
  search = ref<HTMLInputElement>(),
  modes = [
    ["compact", List, "workbench.compact"],
    ["grid", LayoutGrid, "projects.home.viewGrid"],
  ] as const,
  sorts: Record<ProjectsSortKey, string> = {
    name: "projects.home.sortByName",
    updated: "projects.home.sortByUpdated",
    created: "projects.home.sortByCreated",
    recent: "workbench.recent",
    frequency: "workbench.frequency",
  },
  sortKey = computed({
    get: () => settings.projectsSortKey,
    set: (key: ProjectsSortKey) => settings.setProjectsSortKey(key),
  }),
  chips = computed(() => [
    ...bench.filters.tags.map((id) => ({
      id: `tag-${id}`,
      label: tagList.value.find((tag) => tag.id === id)?.name ?? `#${id}`,
      remove: () => (bench.filters.tags = bench.filters.tags.filter((v) => v !== id)),
    })),
    ...bench.filters.statuses.map((key) => ({
      id: key,
      label: t(`workbench.${key}`),
      remove: () => (bench.filters.statuses = bench.filters.statuses.filter((v) => v !== key)),
    })),
  ]);
let stopSidebarResize: (() => void) | undefined;

function startSidebarResize(event: PointerEvent) {
  const handle = event.currentTarget as HTMLElement,
    container = homeLayout.value,
    panel = sidebarPanel.value;
  if (event.button !== 0 || !container || !panel) {
    return;
  }
  event.preventDefault();
  stopSidebarResize?.();
  const startX = event.clientX,
    startWidth = panel.getBoundingClientRect().width,
    previousCursor = document.body.style.cursor,
    previousUserSelect = document.body.style.userSelect;
  resizingSidebar.value = true;
  document.body.style.cursor = "col-resize";
  document.body.style.userSelect = "none";
  handle.setPointerCapture(event.pointerId);
  const onMove = (moveEvent: PointerEvent) => {
      sidebarWidth.value = clampHomeSidebarWidth(
        startWidth + moveEvent.clientX - startX,
        container.clientWidth,
      );
    },
    onUp = () => {
      resizingSidebar.value = false;
      document.body.style.cursor = previousCursor;
      document.body.style.userSelect = previousUserSelect;
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
      handle.removeEventListener("lostpointercapture", onUp);
      if (handle.hasPointerCapture(event.pointerId)) {
        handle.releasePointerCapture(event.pointerId);
      }
      stopSidebarResize = undefined;
    };
  stopSidebarResize = onUp;
  handle.addEventListener("pointermove", onMove);
  handle.addEventListener("pointerup", onUp);
  handle.addEventListener("pointercancel", onUp);
  handle.addEventListener("lostpointercapture", onUp);
}

function resizeSidebarWithKeyboard(event: KeyboardEvent) {
  const containerWidth = homeLayout.value?.clientWidth ?? 0;
  if (!containerWidth) {
    return;
  }
  const currentWidth = renderedSidebarWidth.value || sidebarWidth.value,
    { min, max } = homeSidebarBounds(containerWidth);
  let nextWidth: number;
  switch (event.key) {
    case "ArrowLeft":
      nextWidth = currentWidth - 16;
      break;
    case "ArrowRight":
      nextWidth = currentWidth + 16;
      break;
    case "Home":
      nextWidth = min;
      break;
    case "End":
      nextWidth = max;
      break;
    default:
      return;
  }
  event.preventDefault();
  sidebarWidth.value = clampHomeSidebarWidth(nextWidth, containerWidth);
}

function resetSidebarWidth() {
  const containerWidth = homeLayout.value?.clientWidth ?? 0;
  if (containerWidth) {
    sidebarWidth.value = clampHomeSidebarWidth(HOME_SIDEBAR_DEFAULT_WIDTH, containerWidth);
  }
}

watch(sidebar, (open) => {
  if (!open) {
    stopSidebarResize?.();
  }
});
onUnmounted(() => stopSidebarResize?.());

watch(
  () => bench.filters,
  () => {
    cursor.value = -1;
    document
      .querySelector('[data-project-list] [data-slot="scroll-area-viewport"]')
      ?.scrollTo(0, 0);
  },
  { deep: true },
);
function key(e: KeyboardEvent) {
  if (e.isComposing || e.target !== search.value) {
    return;
  }
  if (e.key === "Escape") {
    bench.filters.query = "";
    cursor.value = -1;
    return;
  }
  const n = results.value.length;
  if (!n) {
    return;
  }
  if (e.key === "Enter") {
    e.preventDefault();
    const p = results.value[Math.max(cursor.value, 0)];
    if (p) {
      void router.push(`/projects/${p.id}`);
    }
    return;
  }
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const start = cursor.value < 0 && e.key === "ArrowUp" ? 0 : cursor.value;
    cursor.value = (start + (e.key === "ArrowUp" ? -1 : 1) + n) % n;
    void nextTick(() =>
      document
        .querySelector(`[data-project-row="${cursor.value}"]`)
        ?.scrollIntoView({ block: "nearest" }),
    );
  }
}
function tagDragOver(e: DragEvent, target: ProjectDropTarget) {
  if (!isTagDrag(e.dataTransfer)) {
    return;
  }
  e.preventDefault();
  e.dataTransfer!.dropEffect = "copy";
  tagDropTarget.value = projectDropKey(target.area, target.projectId);
}
function tagDragLeave(e: DragEvent) {
  if (!(e.target instanceof Element)) {
    return;
  }
  const related = e.relatedTarget;
  if (related instanceof Node && e.target.closest("[data-project-id]")?.contains(related)) {
    return;
  }
  tagDropTarget.value = null;
}
async function tagDrop(e: DragEvent, target: ProjectDropTarget) {
  const tagId = droppedTagId(e.dataTransfer);
  if (tagId === undefined) {
    return;
  }
  e.preventDefault();
  tagDropTarget.value = null;
  await assignTagToProject(tagId, target);
}
async function assignTagToProject(tagId: number, target: ProjectDropTarget) {
  const project = store.getProjectById(target.projectId);
  if (!project || project.tags.some((tag) => tag.id === tagId)) {
    return;
  }
  try {
    await tags.setProjectTags(target.projectId, [...project.tags.map((tag) => tag.id), tagId]);
    await store.refreshProject(target.projectId);
  } catch (error) {
    toast.error(String(error));
  }
}

function pointerProjectTarget(clientX: number, clientY: number): ProjectDropTarget | undefined {
  const element = document
    .elementFromPoint(clientX, clientY)
    ?.closest<HTMLElement>("[data-tag-drop-area][data-project-id]");
  if (!element) {
    return undefined;
  }
  const area = element.dataset.tagDropArea,
    projectId = Number(element.dataset.projectId);
  return (area === "recent" || area === "results") &&
    Number.isSafeInteger(projectId) &&
    projectId > 0
    ? { area, projectId }
    : undefined;
}

useEventListener(window, TAG_POINTER_DRAG_EVENT, (event) => {
  const { phase, tagId, clientX, clientY } = (event as CustomEvent<TagPointerDragDetail>).detail,
    target = pointerProjectTarget(clientX, clientY);
  tagDropTarget.value =
    phase === "move" && target ? projectDropKey(target.area, target.projectId) : null;
  if (phase === "end" && target) {
    void assignTagToProject(tagId, target);
  }
});
async function refresh() {
  checking.value = true;
  const queue = results.value.filter((p) => p.path_exists);
  try {
    await Promise.all(
      Array.from({ length: 4 }, async () => {
        let p;
        while ((p = queue.pop())) {
          await store.refreshGitStatus(p);
        }
      }),
    );
  } finally {
    checking.value = false;
  }
}
</script>
<template>
  <div ref="homeLayout" class="flex h-full">
    <template v-if="sidebar">
      <div ref="sidebarPanel" class="shrink-0" :style="sidebarStyle">
        <ProjectSidebar :library="library" />
      </div>
      <div
        role="separator"
        tabindex="0"
        class="w-1.5 shrink-0 cursor-col-resize touch-none select-none outline-none transition-colors hover:bg-primary/40 focus-visible:bg-primary/50"
        :class="{ 'bg-primary/50': resizingSidebar }"
        :title="t('workbench.resizeSidebar')"
        :aria-label="t('workbench.resizeSidebar')"
        aria-orientation="vertical"
        :aria-valuemin="sidebarBounds.min"
        :aria-valuemax="sidebarBounds.max"
        :aria-valuenow="Math.round(renderedSidebarWidth || sidebarWidth)"
        @pointerdown="startSidebarResize"
        @keydown="resizeSidebarWithKeyboard"
        @dblclick="resetSidebarWidth"
      />
    </template>
    <div class="flex min-w-0 flex-1 flex-col">
      <header class="flex items-center gap-2 border-b px-4 py-3">
        <Button
          variant="ghost"
          size="icon"
          :title="t('workbench.sidebar')"
          :aria-pressed="sidebar"
          @click="sidebar = !sidebar"
          ><PanelLeft
        /></Button>
        <div
          class="flex h-9 min-w-0 flex-1 items-center gap-2 rounded-md border bg-background px-3 focus-within:ring-1 focus-within:ring-ring"
        >
          <Search class="size-4 shrink-0 text-muted-foreground" />
          <input
            ref="search"
            v-model="bench.filters.query"
            class="min-w-0 flex-1 bg-transparent text-sm outline-none"
            :placeholder="t('workbench.search')"
            :title="t('workbench.help')"
            :aria-label="t('workbench.search')"
            @keydown="key"
          />
          <button
            v-if="bench.filters.query"
            :title="t('projects.home.clearSearch')"
            @click="
              bench.filters.query = '';
              search?.focus();
            "
          >
            <X class="size-4" />
          </button>
          <button
            class="shrink-0 rounded border bg-muted/50 px-1.5 py-0.5 text-xs text-muted-foreground hover:text-foreground"
            :title="t('workbench.launch')"
            @click="bench.launcher = true"
          >
            {{ isMacOS() ? "⌘ K" : "Ctrl K" }}
          </button>
        </div>
        <GitBatchSyncButton :projects="store.projects" />
        <AddProjectDialog
          ><Button size="sm"><Plus />{{ t("projects.home.addProject") }}</Button></AddProjectDialog
        >
      </header>
      <ScrollArea data-project-list class="min-h-0 flex-1" @dragleave="tagDragLeave">
        <section v-if="!filtered && recent.length" class="border-b px-5 py-4">
          <div class="flex items-center justify-between">
            <button
              class="flex items-center gap-2 text-sm font-medium"
              @click="expanded = !expanded"
            >
              <Clock3 class="size-4 text-muted-foreground" />{{ t("workbench.recent")
              }}<component :is="expanded ? ChevronDown : ChevronRight" class="size-3.5" /></button
            ><button
              class="text-xs text-muted-foreground hover:text-foreground"
              @click="select('recent')"
            >
              {{ t("workbench.seeAll") }} →
            </button>
          </div>
          <div v-if="expanded" ref="recentRow" class="mt-3 flex gap-3">
            <button
              v-for="p in recent.slice(0, recentLimit)"
              :key="p.id"
              class="min-w-0 flex-1 max-w-72 rounded-lg border bg-card p-3 text-left hover:border-primary/50 hover:bg-accent/40"
              :title="p.path"
              :data-project-id="p.id"
              data-tag-drop-area="recent"
              draggable="true"
              :class="
                tagDropTarget === projectDropKey('recent', p.id) &&
                'bg-accent/60 outline-2 outline-primary/70 outline-offset-2'
              "
              @dragstart="
                $event.dataTransfer?.setData('application/x-repomeow-project', String(p.id))
              "
              @dragover="tagDragOver($event, { area: 'recent', projectId: p.id })"
              @drop="tagDrop($event, { area: 'recent', projectId: p.id })"
              @click="router.push(`/projects/${p.id}`)"
            >
              <span class="flex items-center gap-2 text-sm font-medium"
                ><FolderGit2 class="size-4 shrink-0 text-primary" /><span class="truncate">{{
                  p.name
                }}</span></span
              ><span class="mt-2 flex justify-between gap-2 text-xs text-muted-foreground"
                ><span class="flex min-w-0 items-center gap-1"
                  ><span class="truncate">{{ p.git?.branch }}</span
                  ><ProjectGitSummary :git="p.git" /></span
                ><span class="shrink-0">{{
                  formatRelativeTime(bench.visits[p.id]!.at / 1000, now.getTime() / 1000)
                }}</span></span
              >
            </button>
          </div>
        </section>
        <div class="flex flex-wrap items-center gap-2 px-5 py-3">
          <h2 class="max-w-60 truncate text-sm font-semibold" :title="scope?.path ?? scope?.name">
            {{ scope?.name ?? t("workbench.results") }}
          </h2>
          <span class="text-xs tabular-nums text-muted-foreground">{{ results.length }}</span>
          <button
            v-for="chip in chips"
            :key="chip.id"
            class="flex items-center gap-1 rounded-md bg-muted px-2 py-1 text-xs"
            @click="chip.remove"
          >
            <span class="max-w-36 truncate">{{ chip.label }}</span
            ><X class="size-3" />
          </button>
          <template v-if="filtered"
            ><button
              class="text-xs text-muted-foreground hover:text-foreground"
              @click="select('all')"
            >
              {{ t("projects.home.clearFilter") }}</button
            ><Button
              size="icon-sm"
              variant="ghost"
              :title="t('workbench.save')"
              @click="saving = true"
              ><BookmarkPlus /></Button
          ></template>
          <div class="ml-auto flex items-center gap-1">
            <Button
              v-if="filtered && bench.filters.scope !== 'recent' && results.length"
              size="icon-sm"
              variant="ghost"
              :title="t('workbench.batch')"
              @click="batch = results.map((p) => p.id)"
              ><Layers
            /></Button>
            <Button
              size="icon-sm"
              variant="ghost"
              :disabled="checking || !results.length"
              :title="t('workbench.refresh')"
              @click="refresh"
              ><RefreshCw :class="checking && 'animate-spin'"
            /></Button>
            <DropdownMenu v-if="bench.filters.scope !== 'recent'"
              ><DropdownMenuTrigger as-child
                ><Button variant="ghost" size="sm"
                  ><ArrowDownUp />{{ t(sorts[sortKey]) }}</Button
                ></DropdownMenuTrigger
              ><DropdownMenuContent align="end"
                ><DropdownMenuRadioGroup v-model="sortKey"
                  ><DropdownMenuRadioItem v-for="(label, id) in sorts" :key="id" :value="id">{{
                    t(label)
                  }}</DropdownMenuRadioItem></DropdownMenuRadioGroup
                ></DropdownMenuContent
              ></DropdownMenu
            >
            <div class="segmented-control flex rounded-md border p-0.5">
              <Button
                v-for="[mode, icon, label] in modes"
                :key="mode"
                variant="ghost"
                size="icon"
                class="size-7"
                :aria-pressed="settings.projectsViewMode === mode"
                :class="settings.projectsViewMode === mode && 'bg-accent'"
                :title="t(label)"
                @click="settings.setProjectsViewMode(mode)"
                ><component :is="icon"
              /></Button>
            </div>
          </div>
        </div>
        <div
          v-if="settings.projectsViewMode === 'grid'"
          class="grid gap-3 px-4 pb-4 [grid-template-columns:repeat(auto-fill,minmax(min(100%,280px),1fr))]"
        >
          <ProjectCard
            v-for="(p, i) in results"
            :key="p.id"
            :project="p"
            :data-project-id="p.id"
            data-tag-drop-area="results"
            :data-project-row="i"
            :data-selection-active="cursor === i"
            draggable="true"
            :class="
              tagDropTarget === projectDropKey('results', p.id) &&
              'bg-accent/60 outline-2 outline-primary/70 outline-offset-2'
            "
            @dragstart="
              $event.dataTransfer?.setData('application/x-repomeow-project', String(p.id))
            "
            @dragover="tagDragOver($event, { area: 'results', projectId: p.id })"
            @drop="tagDrop($event, { area: 'results', projectId: p.id })"
          />
        </div>
        <ProjectCompact
          v-else
          :library="library"
          :active="cursor"
          :tag-drop-target="tagDropTarget"
          @tag-drag-over="tagDragOver"
          @tag-drop="tagDrop"
        />
        <p
          v-if="!results.length && !store.loading"
          class="py-16 text-center text-sm text-muted-foreground"
        >
          {{ t(filtered ? "projects.home.emptyFiltered" : "projects.home.emptyAll") }}
        </p>
      </ScrollArea>
    </div>
    <WorkspaceActions v-if="batchProjects.length" :projects="batchProjects" @close="batch = []" />
    <WorkspaceEditor v-if="saving" save-filter @close="saving = false" />
  </div>
</template>
