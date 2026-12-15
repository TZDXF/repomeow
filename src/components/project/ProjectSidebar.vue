<script setup lang="ts">
import { ref, computed } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  Archive,
  Boxes,
  Clock3,
  Star,
  Folder,
  ChevronRight,
  FolderOpen,
  Pin,
  Plus,
  Settings2,
  X,
  Check,
  GitBranch,
  ArrowUp,
  ArrowDown,
  Play,
  FolderX,
  History,
  Bookmark,
} from "@lucide/vue";
import TagManager from "@/components/tags/TagManager.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import WorkspaceEditor from "./WorkspaceEditor.vue";
import { copyFilters, useWorkbenchStore, type Workspace } from "@/stores/workbench";
import { useTagsStore } from "@/stores/tags";
import { useProjectsStore } from "@/stores/projects";
import { visibleDirectories } from "@/lib/project-search";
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
    stale: History,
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
  }),
  visibleTags = computed(() => {
    const term = tagSearch.value.trim().toLowerCase();
    if (term) {
      return tagList.value.filter((tag) => tag.name.toLowerCase().includes(term));
    }
    return showAllTags.value ? tagList.value : tagList.value.slice(0, 8);
  });
function toggle<T>(list: T[], id: T) {
  const i = list.indexOf(id);
  if (i < 0) {
    list.push(id);
  } else {
    list.splice(i, 1);
  }
}
async function drop(e: DragEvent, scope?: string, tag?: number) {
  const id = Number(e.dataTransfer?.getData("application/x-repomeow-project")),
    p = store.getProjectById(id);
  if (!p) {
    return;
  }
  if (scope) {
    bench.assign(
      [id],
      bench.groups.find((g) => g.id === scope),
    );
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
  <ScrollArea class="h-full w-52 shrink-0 border-r bg-muted/20">
    <nav class="space-y-4 px-2 py-3 text-[13px]">
      <section>
        <button
          v-for="(s, i) in primary"
          :key="s.id"
          class="row"
          :aria-pressed="bench.filters.scope === s.id"
          @click="select(s.id)"
        >
          <component :is="[Boxes, Star, Clock3][i]" /><span>{{ s.name }}</span
          ><small>{{ s.ids.length }}</small>
        </button>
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
      <section>
        <h3>
          {{ t("workbench.groups")
          }}<button class="tool" :title="t('workbench.new')" @click="editor = {}"><Plus /></button>
        </h3>
        <div
          v-for="s in workspaces"
          :key="s.id"
          class="group flex items-center rounded-md"
          @dragover.prevent="($event.currentTarget as HTMLElement).classList.add('bg-accent')"
          @dragleave="($event.currentTarget as HTMLElement).classList.remove('bg-accent')"
          @drop.prevent="
            ($event.currentTarget as HTMLElement).classList.remove('bg-accent');
            drop($event, s.id);
          "
        >
          <button
            class="row"
            :aria-pressed="bench.filters.scope === s.id"
            :title="s.name"
            @click="select(s.id)"
          >
            <Folder /><span>{{ s.name }}</span
            ><small>{{ s.ids.length }}</small>
          </button>
          <button
            v-if="s.id !== 'ungrouped'"
            class="tool"
            :title="t('workbench.edit')"
            @click="editor = { group: bench.groups.find((g) => g.id === s.id) }"
          >
            <Settings2 />
          </button>
        </div>
      </section>
      <details
        :open="bench.directoriesOpen"
        @toggle="bench.directoriesOpen = ($event.target as HTMLDetailsElement).open"
      >
        <summary>{{ t("workbench.directories") }}</summary>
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
          class="flex items-center"
          :style="{ paddingLeft: `${Math.min(s.depth, 6) * 10}px` }"
        >
          <button
            v-if="s.branch"
            class="tool shrink-0"
            :disabled="searching"
            :aria-expanded="s.expanded"
            :aria-label="`${t(!s.expanded ? 'common.expand' : 'common.collapse')} ${s.name}`"
            @click="toggle(bench.collapsedDirs, s.id)"
          >
            <ChevronRight class="transition-transform" :class="{ 'rotate-90': s.expanded }" />
          </button>
          <span v-else class="w-[22px] shrink-0" />
          <button
            class="row directory"
            :aria-pressed="bench.filters.scope === s.id"
            :title="s.path"
            @click="select(s.id)"
          >
            <FolderOpen v-if="s.expanded" /><Folder v-else />
            <span dir="rtl" class="text-left"
              ><bdi dir="ltr">{{ s.name }}</bdi></span
            ><small>{{ s.ids.length }}</small>
          </button>
        </div>
        <p v-if="searching && !directories.length" class="px-2 py-1 text-xs text-muted-foreground">
          {{ t("workbench.noDirectories") }}
        </p>
      </details>
      <section>
        <h3>
          {{ t("projects.summary.tags")
          }}<TagManager
            ><button class="tool" :title="t('tags.picker.manage')"><Settings2 /></button
          ></TagManager>
        </h3>
        <input
          v-if="tagList.length > 8 || tagSearch"
          v-model="tagSearch"
          class="w-full rounded border bg-background px-2 py-1 text-xs"
          :placeholder="t('projects.home.filterTags')"
        />
        <div
          v-for="tag in visibleTags"
          :key="tag.id"
          class="group flex items-center"
          @dragover.prevent
          @drop.prevent="drop($event, undefined, tag.id)"
        >
          <button
            class="row"
            :aria-pressed="bench.filters.tags.includes(tag.id)"
            @click="toggle(bench.filters.tags, tag.id)"
          >
            <i
              class="size-2 shrink-0 rounded-full"
              :style="{ backgroundColor: tag.color }"
            /><span>{{ tag.name }}</span
            ><Check v-if="bench.filters.tags.includes(tag.id)" /><small>{{
              tag.count
            }}</small></button
          ><button
            class="tool"
            :class="!tag.pinned && 'opacity-0 group-hover:opacity-100'"
            :aria-pressed="tag.pinned"
            :title="t('workbench.pin')"
            @click="toggle(bench.pinnedTags, tag.id)"
          >
            <Pin />
          </button>
        </div>
        <button
          v-if="tagList.length > 8 && !tagSearch"
          class="row text-xs text-muted-foreground"
          @click="showAllTags = !showAllTags"
        >
          {{ t(showAllTags ? "common.collapse" : "common.expand") }} ({{ tagList.length }})
        </button>
      </section>
      <section>
        <h3 :title="t('workbench.any')">{{ t("workbench.smart") }}</h3>
        <button
          v-for="item in counts"
          :key="item.key"
          class="row"
          :aria-pressed="bench.filters.statuses.includes(item.key)"
          @click="toggle(bench.filters.statuses, item.key)"
        >
          <component :is="icons[item.key]" /><span>{{ t(`workbench.${item.key}`) }}</span
          ><small>{{ item.count }}</small>
        </button>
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
.row {
  @apply flex min-w-0 w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-accent/60;
}
.row.directory {
  @apply gap-1.5 pl-1;
}
.row[aria-pressed="true"] {
  @apply bg-primary/10 font-medium text-primary;
}
.row span {
  @apply flex-1 truncate;
}
.row small {
  @apply text-xs tabular-nums text-muted-foreground;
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
.tool {
  @apply rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground;
}
</style>
