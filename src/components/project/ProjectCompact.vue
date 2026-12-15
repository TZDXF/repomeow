<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import {
  CodeXml,
  FolderOpen,
  Terminal,
  GitBranch,
  FolderCode,
  Boxes,
  Coffee,
  Globe,
  Braces,
  FileCode,
} from "@lucide/vue";
import ProjectTags from "./ProjectTags.vue";
import ProjectGitSummary from "./ProjectGitSummary.vue";
import FavoriteToggle from "./FavoriteToggle.vue";
import ProjectActionsMenu from "./ProjectActionsMenu.vue";
import { formatRelativeTime } from "@/lib/format";
import { projectDropKey, type ProjectDropTarget } from "@/lib/tag-dnd";
import { useWorkbenchStore } from "@/stores/workbench";
import type { Library } from "@/composables/useProjectLibrary";
import type { Project } from "@/types";

const { t } = useI18n(),
  router = useRouter(),
  bench = useWorkbenchStore(),
  props = defineProps<{ library: Library; active: number; tagDropTarget: string | null }>(),
  emit = defineEmits<{
    "tag-drag-over": [event: DragEvent, target: ProjectDropTarget];
    "tag-drop": [event: DragEvent, target: ProjectDropTarget];
  }>(),
  { results, openExternal, now } = props.library,
  shortcuts = [
    ["default", CodeXml],
    ["terminal", Terminal],
    ["explorer", FolderOpen],
  ] as const;
function moveFocus(e: KeyboardEvent, index: number) {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") {
    return;
  }
  e.preventDefault();
  const next =
    (index + (e.key === "ArrowDown" ? 1 : -1) + results.value.length) % results.value.length;
  document
    .querySelector<HTMLButtonElement>(`[data-project-row="${next}"] [data-project-open]`)
    ?.focus();
}
function icon(p: Project) {
  const names = p.tags.map((tag) => tag.name).join(" ");
  if (/java\b|spring/i.test(names)) {
    return Coffee;
  }
  if (/vue|react|web|angular/i.test(names)) {
    return Globe;
  }
  if (/rust|cargo/i.test(names)) {
    return Boxes;
  }
  if (/typescript|javascript/i.test(names)) {
    return Braces;
  }
  if (/python/i.test(names)) {
    return FileCode;
  }
  return FolderCode;
}
</script>
<template>
  <div class="@container px-3 pb-3">
    <div
      v-for="(p, i) in results"
      :key="p.id"
      :data-project-row="i"
      :data-project-id="p.id"
      data-tag-drop-area="results"
      :data-selection-active="active === i"
      draggable="true"
      class="group [content-visibility:auto] flex h-11 cursor-pointer items-center gap-2 rounded-md px-1 text-sm hover:bg-accent/60"
      :class="[
        active === i && 'bg-accent',
        tagDropTarget === projectDropKey('results', p.id) &&
          'bg-accent/60 outline-2 outline-primary/70 outline-offset-2',
      ]"
      @dragstart="$event.dataTransfer?.setData('application/x-repomeow-project', String(p.id))"
      @dragover="emit('tag-drag-over', $event, { area: 'results', projectId: p.id })"
      @drop="emit('tag-drop', $event, { area: 'results', projectId: p.id })"
      @click="router.push(`/projects/${p.id}`)"
    >
      <FavoriteToggle :project="p" />
      <component
        :is="icon(p)"
        class="size-4 shrink-0 text-muted-foreground"
        :style="{ color: p.tags[0]?.color }"
      />
      <button
        data-project-open
        @keydown="moveFocus($event, i)"
        class="min-w-0 flex-1 truncate text-left font-medium"
        :title="`${p.name}\n${p.path}\n${p.description}`"
      >
        {{ p.name }}
      </button>
      <span v-if="!p.path_exists" class="shrink-0 text-xs text-destructive">{{
        t("projects.status.pathMissing")
      }}</span>
      <ProjectTags :tags="p.tags" :limit="2" class="hidden flex-1 @sm:flex" />
      <span class="hidden w-28 items-center gap-1 truncate text-xs text-muted-foreground @2xl:flex"
        ><GitBranch v-if="p.git?.is_repo" class="size-3 shrink-0" /><span class="truncate">{{
          p.git?.branch
        }}</span></span
      >
      <div class="flex min-w-0 max-w-28 justify-end @lg:w-24">
        <ProjectGitSummary :git="p.git" />
      </div>
      <span class="hidden w-20 truncate text-right text-xs text-muted-foreground @3xl:block">{{
        formatRelativeTime((bench.visits[p.id]?.at ?? 0) / 1000, now.getTime() / 1000)
      }}</span>
      <div
        class="hidden shrink-0 opacity-0 group-hover:opacity-100 focus-within:opacity-100 @xl:flex"
        @click.stop
      >
        <button
          v-for="[key, symbol] in shortcuts"
          :key="key"
          class="rounded p-1.5 hover:bg-background"
          :title="t(`workbench.${key}`)"
          @click="openExternal(p, key)"
        >
          <component :is="symbol" class="size-3.5" />
        </button>
      </div>
      <ProjectActionsMenu :project="p" />
    </div>
  </div>
</template>
