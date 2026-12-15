<script setup lang="ts">
import { computed, ref, watch, nextTick } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { ArrowLeft, ChevronRight, Search, Star } from "@lucide/vue";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import ScrollArea from "@/components/common/ScrollArea.vue";
import ProjectGitSummary from "./ProjectGitSummary.vue";
import TrayPinnedCommands from "./TrayPinnedCommands.vue";
import { useProjectSearch } from "@/composables/useProjectSearch";
import { searchProjects } from "@/lib/project-search";
import { formatRelativeTime } from "@/lib/format";
import { isMacOS } from "@/lib/platform";
import { useWorkbenchStore } from "@/stores/workbench";
import { usePinsStore } from "@/stores/pins";
import { useProjectsStore } from "@/stores/projects";
import type { Project } from "@/types";

const { t } = useI18n(),
  bench = useWorkbenchStore(),
  router = useRouter(),
  pins = usePinsStore(),
  store = useProjectsStore(),
  { index, openExternal } = useProjectSearch(),
  query = ref(""),
  cursor = ref(0),
  input = ref<HTMLInputElement>(),
  target = ref<number>(),
  project = computed(() =>
    target.value === undefined ? undefined : store.getProjectById(target.value),
  ),
  results = computed(() => searchProjects(index.value, query.value, bench.visits)),
  actions = [
    "detail",
    "default",
    "terminal",
    "explorer",
    "files",
    "graph",
    "wiki",
    "chat",
  ] as const,
  length = computed(() => (project.value ? actions.length : results.value.length));
type Action = (typeof actions)[number];
function run(p: Project, action: Action = "detail") {
  bench.launcher = false;
  if (action === "default" || action === "terminal" || action === "explorer") {
    void openExternal(p, action);
    return;
  }
  if (action === "chat") {
    bench.chatTarget = p.id;
  }
  const path = `/projects/${p.id}${action === "detail" || action === "chat" ? "" : `/${action}`}`;
  if (router.currentRoute.value.path === path) {
    bench.visit(p.id);
  }
  void router.push(path);
}
function reveal() {
  void nextTick(() =>
    document.getElementById(`launch-${cursor.value}`)?.scrollIntoView({ block: "nearest" }),
  );
}
watch([query, target], ([, id], [, previous]) => {
  cursor.value =
    id === undefined && previous !== undefined
      ? Math.max(
          0,
          results.value.findIndex((p) => p.id === previous),
        )
      : 0;
  reveal();
  void nextTick(() => input.value?.focus());
});
watch(length, (n) => {
  if (cursor.value >= n) {
    cursor.value = 0;
  }
});
function key(e: KeyboardEvent) {
  if (e.isComposing) {
    return;
  }
  const p = results.value[cursor.value];
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    cursor.value =
      (cursor.value + (e.key === "ArrowUp" ? -1 : 1) + length.value) % Math.max(1, length.value);
    reveal();
  } else if (e.key === "Enter") {
    e.preventDefault();
    if (project.value) {
      run(project.value, actions[cursor.value]);
    } else if (p) {
      run(p, e.ctrlKey || e.metaKey ? "default" : "detail");
    }
  } else if (
    e.key === "ArrowRight" &&
    !project.value &&
    input.value?.selectionStart === query.value.length &&
    p
  ) {
    e.preventDefault();
    target.value = p.id;
  } else if (
    project.value &&
    (e.key === "ArrowLeft" || e.key === "Backspace" || e.key === "Escape")
  ) {
    e.preventDefault();
    target.value = undefined;
  }
}
</script>
<template>
  <Dialog v-model:open="bench.launcher"
    ><DialogContent
      class="gap-0 overflow-hidden p-0 sm:max-w-xl"
      @escape-key-down="project && ($event.preventDefault(), (target = undefined))"
    >
      <DialogTitle class="sr-only">{{ t("workbench.launch") }}</DialogTitle>
      <DialogDescription class="sr-only">{{ t("workbench.help") }}</DialogDescription>
      <div class="flex items-center gap-3 border-b px-4 pr-12">
        <button v-if="project" :title="t('workbench.back')" @click="target = undefined">
          <ArrowLeft class="size-4" /></button
        ><Search v-else class="size-4 text-muted-foreground" />
        <input
          ref="input"
          class="h-13 min-w-0 flex-1 outline-none"
          :value="project?.name ?? query"
          :readonly="!!project"
          :placeholder="t('workbench.search')"
          :aria-label="t('workbench.launch')"
          :aria-activedescendant="length ? `launch-${cursor}` : undefined"
          @input="query = ($event.target as HTMLInputElement).value"
          @keydown="key"
        />
      </div>
      <ScrollArea class="max-h-[55vh]"
        ><div class="p-2">
          <template v-if="project">
            <p class="truncate px-3 py-1 text-xs text-muted-foreground">{{ project.path }}</p>
            <div
              v-if="project.git?.is_repo"
              class="flex items-center gap-3 px-3 pb-2 text-xs text-muted-foreground"
            >
              <span class="truncate">{{ project.git.branch }}</span
              ><ProjectGitSummary :git="project.git" />
            </div>
            <button
              v-for="(action, i) in actions"
              :id="`launch-${i}`"
              :key="action"
              class="flex w-full rounded-md px-3 py-2 hover:bg-accent"
              :data-selection-active="cursor === i"
              :class="cursor === i && 'bg-accent'"
              @click="run(project, action)"
            >
              {{ t(`workbench.${action}`) }}
            </button>
            <TrayPinnedCommands :project="project" :pins="pins.pinsOf(project.id)" />
          </template>
          <template v-else>
            <p class="px-3 py-1 text-xs text-muted-foreground">
              {{ query ? t("workbench.results") : t("workbench.recentFirst") }} ·
              {{ results.length }}
            </p>
            <div
              v-for="(p, i) in results"
              :id="`launch-${i}`"
              :key="p.id"
              class="flex items-center rounded-md hover:bg-accent/60 [content-visibility:auto] [contain-intrinsic-height:52px]"
              :data-selection-active="cursor === i"
              :class="cursor === i && 'bg-accent'"
            >
              <button
                class="flex min-w-0 flex-1 items-center gap-2 px-3 py-2 text-left"
                @click="run(p)"
              >
                <span class="min-w-0 flex-1"
                  ><span class="flex items-center gap-2 font-medium"
                    ><span class="truncate">{{ p.name }}</span
                    ><Star
                      v-if="p.favorited_at"
                      class="size-3 fill-yellow-400 text-yellow-500" /></span
                  ><span class="block truncate text-xs text-muted-foreground" :title="p.path">{{
                    p.path
                  }}</span></span
                ><span v-if="bench.visits[p.id]" class="text-xs text-muted-foreground">{{
                  formatRelativeTime(bench.visits[p.id]!.at / 1000)
                }}</span>
              </button>
              <button
                class="rounded p-2 hover:bg-background"
                :title="t('projects.actions.more')"
                @click="target = p.id"
              >
                <ChevronRight class="size-4" />
              </button>
            </div>
            <p v-if="!results.length" class="p-8 text-center text-muted-foreground">
              {{ t("projects.home.emptyFiltered") }}
            </p>
          </template>
        </div></ScrollArea
      >
      <div
        class="flex flex-wrap gap-4 border-t bg-muted/30 px-4 py-2 text-xs text-muted-foreground"
      >
        <span>↑↓ {{ t("workbench.select") }}</span
        ><span>↵ {{ t("workbench.open") }}</span
        ><template v-if="!project"
          ><span>{{ isMacOS() ? "⌘" : "Ctrl" }} ↵ {{ t("workbench.default") }}</span
          ><span>→ {{ t("projects.actions.more") }}</span></template
        >
      </div>
    </DialogContent></Dialog
  >
</template>
