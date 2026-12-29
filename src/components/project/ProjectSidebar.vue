<script setup lang="ts">
import { ref, computed, onBeforeUnmount } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { VueDraggable } from "vue-draggable-plus";
import type { SortableEvent } from "vue-draggable-plus";
import {
  Archive,
  Boxes,
  Clock3,
  Star,
  Folder,
  ChevronRight,
  FolderOpen,
  Plus,
  Settings2,
  Eye,
  EyeOff,
  X,
  Check,
  GitBranch,
  ArrowUp,
  ArrowDown,
  Play,
  FolderX,
  Bookmark,
} from "@lucide/vue";
import TagManager from "@/components/tags/TagManager.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import WorkspaceEditor from "./WorkspaceEditor.vue";
import { copyFilters, useWorkbenchStore, type Workspace } from "@/stores/workbench";
import { useTagsStore } from "@/stores/tags";
import { useProjectsStore } from "@/stores/projects";
import { visibleDirectories } from "@/lib/project-search";
import { reorderVisible, sortByOrder } from "@/lib/sidebar-order";
import { trackTagPointerDrag } from "@/lib/tag-dnd";
import type { Library } from "@/composables/useProjectLibrary";

const { t } = useI18n(),
  props = defineProps<{ library: Library }>(),
  bench = useWorkbenchStore(),
  tags = useTagsStore(),
  store = useProjectsStore(),
  { primary, workspaces, folders, tagList, counts, select } = props.library,
  icons = {
    dirty: GitBranch,
    ahead: ArrowUp,
    behind: ArrowDown,
    running: Play,
    missing: FolderX,
  },
  editor = ref<{ group?: Workspace }>(),
  showAllTags = ref(false),
  tagSearch = ref(""),
  dirSearch = ref(""),
  searching = computed(() => !!dirSearch.value.trim()),
  directories = computed(() => {
    const closed = new Set(bench.collapsedDirs);
    return visibleDirectories(folders.value, bench.collapsedDirs, dirSearch.value).map((s) => ({
      ...s,
      expanded: s.branch && (searching.value || !closed.has(s.id)),
    }));
  });

type WorkspaceEntry = (typeof workspaces)["value"][number];
type TagEntry = (typeof tagList)["value"][number];
type CountEntry = (typeof counts)["value"][number];

const workspaceSearch = ref(""),
  workspaceTerm = computed(() => workspaceSearch.value.trim().toLowerCase()),
  showHidden = ref(false),
  hiddenIds = computed(() => new Set(bench.hiddenWorkspaceIds)),
  orderedWorkspaces = computed(() =>
    sortByOrder(
      workspaces.value.filter((item) => item.id !== "ungrouped"),
      bench.workspaceOrder,
      (item) => item.id,
    ),
  ),
  hiddenCount = computed(
    () => orderedWorkspaces.value.filter((s) => hiddenIds.value.has(s.id)).length,
  ),
  sortableWorkspaces = computed<WorkspaceEntry[]>({
    get: () =>
      orderedWorkspaces.value.filter(
        (s) =>
          (showHidden.value || !hiddenIds.value.has(s.id)) &&
          s.name.toLowerCase().includes(workspaceTerm.value),
      ),
    set: (items) => {
      bench.workspaceOrder = reorderVisible(
        orderedWorkspaces.value.map((s) => s.id),
        items.map((s) => s.id),
      );
    },
  }),
  ungrouped = computed(() =>
    workspaces.value.find(
      (item) => item.id === "ungrouped" && item.name.toLowerCase().includes(workspaceTerm.value),
    ),
  ),
  orderedTags = computed(() =>
    sortByOrder(tagList.value, bench.tagOrder, (item) => String(item.id)),
  ),
  visibleTags = computed(() => {
    const term = tagSearch.value.trim().toLowerCase();
    if (term) {
      return orderedTags.value.filter((tag) => tag.name.toLowerCase().includes(term));
    }
    return showAllTags.value ? orderedTags.value : orderedTags.value.slice(0, 8);
  }),
  sortableTags = computed<TagEntry[]>({
    get: () => visibleTags.value,
    set: (items) => {
      const visibleIds = new Set(visibleTags.value.map((item) => item.id));
      bench.tagOrder = [
        ...items.map((item) => String(item.id)),
        ...orderedTags.value
          .filter((item) => !visibleIds.has(item.id))
          .map((item) => String(item.id)),
      ];
    },
  }),
  sortableCounts = computed<CountEntry[]>({
    get: () => sortByOrder(counts.value, bench.statusOrder, (item) => item.key),
    set: (items) => {
      bench.statusOrder = items.map((item) => item.key);
    },
  });

function toggle<T>(list: T[], id: T) {
  const i = list.indexOf(id);
  if (i < 0) {
    list.push(id);
  } else {
    list.splice(i, 1);
  }
}
function toggleWorkspaceHidden(id: string) {
  toggle(bench.hiddenWorkspaceIds, id);
  if (!hiddenCount.value) {
    showHidden.value = false;
  }
}

let tagPointerDrag: ReturnType<typeof trackTagPointerDrag> | undefined;

function tagDragOriginalEvent(event: SortableEvent): Event {
  // vue-draggable-plus 运行时会透传 originalEvent，但其当前事件声明漏掉了该字段。
  return (event as SortableEvent & { originalEvent?: Event }).originalEvent ?? event;
}

function startTagPointerDrag(event: SortableEvent) {
  tagPointerDrag?.cancel();
  const tagId = Number(event.item.dataset.tagId);
  tagPointerDrag = Number.isSafeInteger(tagId)
    ? trackTagPointerDrag(tagId, tagDragOriginalEvent(event))
    : undefined;
}
function endTagPointerDrag(event: SortableEvent) {
  const current = tagPointerDrag;
  tagPointerDrag = undefined;
  current?.finish(tagDragOriginalEvent(event));
}
onBeforeUnmount(() => tagPointerDrag?.cancel());
function projectDragOver(e: DragEvent) {
  if (e.dataTransfer?.types.includes("application/x-repomeow-project")) {
    (e.currentTarget as HTMLElement).classList.add("bg-accent");
  }
}
function projectDragEnd(e: DragEvent) {
  (e.currentTarget as HTMLElement).classList.remove("bg-accent");
}
async function drop(e: DragEvent, scope?: string, tag?: number) {
  projectDragEnd(e);
  const id = Number(e.dataTransfer?.getData("application/x-repomeow-project")),
    p = store.getProjectById(id);
  if (!p) {
    return;
  }
  if (scope) {
    try {
      // target 为空（未分组）时 assign 会把该项目从所有包含它的工作空间保存移除。
      await bench.assign(
        [id],
        bench.groups.find((g) => g.id === scope),
      );
    } catch (err) {
      toast.error(String(err));
    }
  }
  if (tag !== undefined && !p.tags.some((item) => item.id === tag)) {
    try {
      await tags.setProjectTags(id, [...p.tags.map((item) => item.id), tag]);
      await store.refreshProject(id);
    } catch (err) {
      toast.error(String(err));
    }
  }
}
</script>
<template>
  <ScrollArea class="h-full w-full shrink-0 border-r bg-muted/20">
    <nav class="space-y-4 px-2 py-3 text-[13px]">
      <section>
        <div v-for="(s, i) in primary" :key="s.id" class="sidebar-item">
          <button class="row" :aria-pressed="bench.filters.scope === s.id" @click="select(s.id)">
            <component :is="[Boxes, Star, Clock3][i]" /><span>{{ s.name }}</span>
          </button>
          <small class="count">{{ s.ids.length }}</small>
        </div>
      </section>
      <section v-if="bench.saved.length">
        <h3>{{ t("workbench.saved") }}</h3>
        <div v-for="(item, i) in bench.saved" :key="item.name" class="group flex items-center">
          <button class="row" @click="bench.filters = copyFilters(item.filters)">
            <Bookmark /><span>{{ item.name }}</span></button
          ><button
            class="tool opacity-0 group-hover:opacity-100"
            :title="t('workbench.remove')"
            @click="bench.saved.splice(i, 1)"
          >
            <X />
          </button>
        </div>
      </section>
      <section class="group/workspaces">
        <h3>
          <button
            type="button"
            class="section-toggle"
            :aria-expanded="bench.workspacesOpen"
            @click="bench.workspacesOpen = !bench.workspacesOpen"
          >
            {{ t("workbench.groups") }}
            <ChevronRight class="transition-transform" />
          </button>
          <button class="tool" :title="t('workbench.new')" @click="editor = {}"><Plus /></button>
        </h3>
        <div v-show="bench.workspacesOpen">
          <input
            v-model="workspaceSearch"
            type="search"
            class="my-1 w-full rounded border bg-background px-2 py-1 text-xs"
            :placeholder="t('report.workspaceSearchPlaceholder')"
            :aria-label="t('report.workspaceSearchPlaceholder')"
          />
          <VueDraggable
            v-model="sortableWorkspaces"
            :disabled="!!workspaceTerm"
            :animation="150"
            :force-fallback="true"
            :fallback-tolerance="5"
            ghost-class="opacity-40"
          >
            <div
              v-for="s in sortableWorkspaces"
              :key="s.id"
              class="sidebar-item sortable-item group"
              @dragover.prevent="projectDragOver"
              @dragleave="projectDragEnd"
              @drop.prevent.stop="drop($event, s.id)"
            >
              <button
                class="row"
                :aria-pressed="bench.filters.scope === s.id"
                :title="s.name"
                :class="{ 'opacity-50': hiddenIds.has(s.id) }"
                @click="select(s.id)"
              >
                <Folder /><span>{{ s.name }}</span>
              </button>
              <button
                class="tool hidden group-hover:inline-flex group-has-[:focus-visible]:inline-flex"
                :title="hiddenIds.has(s.id) ? t('common.unhide') : t('common.hide')"
                @click="toggleWorkspaceHidden(s.id)"
              >
                <Eye v-if="hiddenIds.has(s.id)" />
                <EyeOff v-else />
              </button>
              <button
                class="tool hidden group-hover:inline-flex group-has-[:focus-visible]:inline-flex"
                :title="t('workbench.edit')"
                @click="editor = { group: bench.groups.find((g) => g.id === s.id) }"
              >
                <Settings2 />
              </button>
              <small class="count">{{ s.ids.length }}</small>
            </div>
          </VueDraggable>
          <div
            v-if="ungrouped"
            class="sidebar-item"
            @dragover.prevent="projectDragOver"
            @dragleave="projectDragEnd"
            @drop.prevent.stop="drop($event, ungrouped.id)"
          >
            <button
              class="row"
              :aria-pressed="bench.filters.scope === ungrouped.id"
              :title="ungrouped.name"
              @click="select(ungrouped.id)"
            >
              <Folder /><span>{{ ungrouped.name }}</span>
            </button>
            <small class="count">{{ ungrouped.ids.length }}</small>
          </div>
          <p
            v-if="workspaceTerm && !sortableWorkspaces.length && !ungrouped"
            class="px-2 py-1 text-xs text-muted-foreground"
          >
            {{ t("report.workspaceSearchEmpty") }}
          </p>
          <div v-if="hiddenCount" class="group">
            <button
              class="row text-xs text-muted-foreground opacity-0 group-hover:opacity-100 group-hover/workspaces:opacity-100 focus-visible:opacity-100"
              :aria-expanded="showHidden"
              @click="showHidden = !showHidden"
            >
              <ChevronRight class="transition-transform" :class="{ 'rotate-90': showHidden }" />
              <span
                >{{ showHidden ? t("common.hideShown") : t("common.showHidden") }} ({{
                  hiddenCount
                }})</span
              >
            </button>
          </div>
        </div>
      </section>
      <details
        class="group/directories"
        :open="bench.directoriesOpen"
        @toggle="bench.directoriesOpen = ($event.target as HTMLDetailsElement).open"
      >
        <summary class="flex items-center [&::-webkit-details-marker]:hidden">
          <span>{{ t("workbench.directories") }}</span>
          <ChevronRight class="summary-arrow ml-auto transition-transform" />
        </summary>
        <input
          v-if="folders.length > 8 || dirSearch"
          v-model="dirSearch"
          type="search"
          class="my-1 w-full rounded border bg-background px-2 py-1 text-xs"
          :placeholder="t('workbench.searchDirectories')"
          :aria-label="t('workbench.searchDirectories')"
        />
        <div
          v-for="s in directories"
          :key="s.id"
          class="sidebar-item"
          :style="{ paddingLeft: `${Math.min(s.depth, 6) * 10}px` }"
        >
          <button
            class="tool directory-toggle"
            :disabled="!s.branch || searching"
            :tabindex="s.branch ? 0 : -1"
            :aria-expanded="s.branch ? s.expanded : undefined"
            :aria-label="
              s.branch
                ? `${t(!s.expanded ? 'common.expand' : 'common.collapse')} ${s.name}`
                : undefined
            "
            @click="toggle(bench.collapsedDirs, s.id)"
          >
            <FolderOpen v-if="s.expanded" /><Folder v-else />
          </button>
          <button
            class="row directory"
            :aria-pressed="bench.filters.scope === s.id"
            :title="s.path"
            @click="select(s.id)"
          >
            <span dir="rtl" class="text-left"
              ><bdi dir="ltr">{{ s.name }}</bdi></span
            >
          </button>
          <small class="count">{{ s.ids.length }}</small>
        </div>
        <p v-if="searching && !directories.length" class="px-2 py-1 text-xs text-muted-foreground">
          {{ t("workbench.noDirectories") }}
        </p>
      </details>
      <section>
        <h3>
          <button
            type="button"
            class="section-toggle"
            :aria-expanded="bench.tagsOpen"
            @click="bench.tagsOpen = !bench.tagsOpen"
          >
            {{ t("projects.summary.tags") }}
            <ChevronRight class="transition-transform" />
          </button>
          <TagManager
            ><button class="tool" :title="t('tags.picker.manage')"><Settings2 /></button
          ></TagManager>
        </h3>
        <div v-show="bench.tagsOpen">
          <input
            v-if="tagList.length > 8 || tagSearch"
            v-model="tagSearch"
            class="w-full rounded border bg-background px-2 py-1 text-xs"
            :placeholder="t('projects.home.filterTags')"
          />
          <!-- WebView2 原生 HTML5 dragover/drop 偶发丢失，排序统一走 pointer fallback。
               拖到项目的标签 id 与落点由 tag-dnd 的指针事件桥接，不依赖 DataTransfer。 -->
          <VueDraggable
            v-model="sortableTags"
            :disabled="!!tagSearch.trim()"
            :animation="150"
            :force-fallback="true"
            :fallback-on-body="true"
            :fallback-tolerance="5"
            ghost-class="opacity-40"
            @start="startTagPointerDrag"
            @end="endTagPointerDrag"
          >
            <div
              v-for="tag in sortableTags"
              :key="tag.id"
              class="sidebar-item sortable-item group"
              :data-tag-id="tag.id"
              @dragover.prevent="projectDragOver"
              @dragleave="projectDragEnd"
              @drop.prevent="drop($event, undefined, tag.id)"
            >
              <button
                class="row"
                :aria-pressed="bench.filters.tags.includes(tag.id)"
                :title="t('workbench.dragTagToProject')"
                @click="toggle(bench.filters.tags, tag.id)"
              >
                <i class="size-2 shrink-0 rounded-full" :style="{ backgroundColor: tag.color }" />
                <span>{{ tag.name }}</span>
                <Check v-if="bench.filters.tags.includes(tag.id)" />
              </button>
              <small class="count">{{ tag.count }}</small>
            </div>
          </VueDraggable>
          <button
            v-if="tagList.length > 8 && !tagSearch"
            class="row text-xs text-muted-foreground"
            @click="showAllTags = !showAllTags"
          >
            {{ t(showAllTags ? "common.collapse" : "common.expand") }} ({{ tagList.length }})
          </button>
        </div>
      </section>
      <section>
        <h3 :title="t('workbench.any')">{{ t("workbench.smart") }}</h3>
        <VueDraggable
          v-model="sortableCounts"
          :animation="150"
          :force-fallback="true"
          :fallback-tolerance="5"
          ghost-class="opacity-40"
        >
          <div v-for="item in sortableCounts" :key="item.key" class="sidebar-item sortable-item">
            <button
              class="row"
              :aria-pressed="bench.filters.statuses.includes(item.key)"
              @click="toggle(bench.filters.statuses, item.key)"
            >
              <component :is="icons[item.key]" /><span>{{ t(`workbench.${item.key}`) }}</span>
            </button>
            <small class="count">{{ item.count }}</small>
          </div>
        </VueDraggable>
      </section>
      <RouterLink class="row" to="/settings?category=archive"
        ><Archive /><span>{{ t("settings.categories.archive") }}</span></RouterLink
      >
    </nav></ScrollArea
  >
  <WorkspaceEditor v-if="editor" :group="editor.group" @close="editor = undefined" />
</template>
<style scoped>
@reference '../../style.css';
.sidebar-item {
  @apply flex min-w-0 items-center rounded-md;
}
.sidebar-item:has(> .row[aria-pressed="true"]) {
  @apply bg-primary/10 text-primary;
}
.sidebar-item:has(> .row[aria-pressed="true"]) > .row {
  @apply font-medium text-primary hover:bg-transparent;
}
.row {
  @apply flex min-w-0 w-full flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-accent/60;
}
.row.directory {
  @apply gap-1.5 px-1;
}
.row span {
  @apply flex-1 truncate;
}
.count {
  @apply w-8 shrink-0 pr-2 text-right text-xs tabular-nums text-muted-foreground;
}
svg {
  @apply size-3.5 shrink-0;
}
h3,
summary {
  @apply px-2 py-1 text-xs font-medium text-muted-foreground;
}
h3 {
  @apply flex items-center justify-between;
}
summary {
  @apply cursor-pointer;
}
.section-toggle {
  @apply flex flex-1 cursor-pointer items-center justify-between rounded py-1 pr-2 hover:text-foreground;
}
.section-toggle[aria-expanded="true"] svg,
.group\/directories[open] .summary-arrow {
  @apply rotate-90;
}
.tool {
  @apply shrink-0 rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground;
}
.sortable-item {
  /* 整行 touch-none 让触屏拖动不被滚动手势抢走。 */
  @apply cursor-grab touch-none active:cursor-grabbing;
}
.directory-toggle {
  @apply -mr-1;
}
</style>
