<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import ScrollArea from "@/components/common/ScrollArea.vue";
import enUS from "@/i18n/locales/git-batch-sync.en-US";
import zhCN from "@/i18n/locales/git-batch-sync.zh-CN";
import {
  runGitBatchSync,
  type GitBatchSyncMode,
  type GitBatchSyncResult,
} from "@/lib/git-batch-sync";
import type { Project } from "@/types";
import { ArrowDownToLine, Check, CircleAlert, CircleCheck, Loader2, RefreshCw } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";

const { t } = useI18n({
    useScope: "local",
    messages: { "zh-CN": zhCN, "en-US": enUS },
  }),
  props = defineProps<{ projects: Project[] }>(),
  open = ref(false),
  mode = ref<GitBatchSyncMode>("fetch"),
  selected = ref<Set<number>>(new Set()),
  results = ref<Map<number, GitBatchSyncResult>>(new Map()),
  running = ref(false);
let controller: AbortController | undefined,
  generation = 0;

const eligible = computed(() =>
    props.projects.filter((project) => project.path_exists && project.git?.is_repo),
  ),
  selectedCount = computed(
    () => eligible.value.filter((project) => selected.value.has(project.id)).length,
  ),
  allSelected = computed(
    () => eligible.value.length > 0 && selectedCount.value === eligible.value.length,
  ),
  resultList = computed(() => [...results.value.values()]),
  successCount = computed(() => resultList.value.filter((r) => r.phase === "success").length),
  failedCount = computed(() => resultList.value.filter((r) => r.phase === "error").length);

function available(project: Project) {
  return project.path_exists && !!project.git?.is_repo;
}

function setSelected(id: number, checked: boolean) {
  const next = new Set(selected.value);
  if (checked) {
    next.add(id);
  } else {
    next.delete(id);
  }
  selected.value = next;
}

function toggleAll(checked: boolean) {
  selected.value = checked ? new Set(eligible.value.map((project) => project.id)) : new Set();
}

function patchResult(result: GitBatchSyncResult) {
  const next = new Map(results.value);
  next.set(result.projectId, result);
  results.value = next;
}

async function start() {
  if (running.value || !selectedCount.value) {
    return;
  }
  const currentGeneration = ++generation,
    projects = eligible.value.filter((project) => selected.value.has(project.id));
  controller?.abort();
  controller = new AbortController();
  running.value = true;
  results.value = new Map(
    projects.map((project) => [
      project.id,
      { projectId: project.id, phase: "pending" } as GitBatchSyncResult,
    ]),
  );
  await runGitBatchSync(
    projects,
    mode.value,
    (result) => {
      if (currentGeneration === generation) {
        patchResult(result);
      }
    },
    controller.signal,
  );
  if (currentGeneration === generation) {
    running.value = false;
  }
}

watch(open, (visible) => {
  generation += 1;
  if (visible) {
    selected.value = new Set(eligible.value.map((project) => project.id));
    results.value = new Map();
    running.value = false;
  } else {
    controller?.abort();
  }
});
</script>

<template>
  <Button variant="outline" size="sm" @click="open = true">
    <RefreshCw class="size-4" />
    {{ t("action") }}
  </Button>
  <Dialog v-model:open="open">
    <DialogContent class="flex max-h-[calc(100vh-2rem)] flex-col overflow-hidden sm:max-w-2xl">
      <DialogHeader>
        <DialogTitle>{{ t("title") }}</DialogTitle>
        <DialogDescription>{{ t("description") }}</DialogDescription>
      </DialogHeader>

      <div class="grid gap-2 sm:grid-cols-2">
        <label
          v-for="kind in ['fetch', 'pull'] as GitBatchSyncMode[]"
          :key="kind"
          class="flex cursor-pointer gap-3 rounded-lg border p-3"
          :class="mode === kind ? 'border-primary bg-primary/5' : 'hover:bg-accent/40'"
        >
          <input
            v-model="mode"
            type="radio"
            name="batch-sync-mode"
            :value="kind"
            :disabled="running"
            class="mt-1 accent-primary"
          />
          <span>
            <span class="flex items-center gap-1.5 text-sm font-medium">
              <RefreshCw v-if="kind === 'fetch'" class="size-4" />
              <ArrowDownToLine v-else class="size-4" />
              {{ t(kind) }}
            </span>
            <span class="mt-1 block text-xs leading-5 text-muted-foreground">{{
              t(`${kind}Hint`)
            }}</span>
          </span>
        </label>
      </div>

      <div class="flex min-h-0 flex-1 flex-col gap-2">
        <div class="flex items-center gap-2">
          <h3 class="text-sm font-medium">{{ t("repositories") }}</h3>
          <Badge variant="secondary">{{ t("selected", { count: selectedCount }) }}</Badge>
          <span v-if="resultList.length" class="ml-auto text-xs text-muted-foreground">
            {{ t("summary", { success: successCount, failed: failedCount }) }}
          </span>
        </div>
        <label class="flex items-center gap-2 text-xs text-muted-foreground">
          <input
            type="checkbox"
            class="accent-primary"
            :checked="allSelected"
            :indeterminate.prop="selectedCount > 0 && !allSelected"
            :disabled="running || !eligible.length"
            @change="toggleAll(($event.target as HTMLInputElement).checked)"
          />
          {{ t("selectAll") }}
        </label>
        <ScrollArea class="max-h-80 min-h-24 rounded-md border">
          <p
            v-if="!projects.length || !eligible.length"
            class="p-6 text-center text-sm text-muted-foreground"
          >
            {{ t("noRepositories") }}
          </p>
          <ul v-else class="divide-y">
            <li v-for="project in projects" :key="project.id" class="flex gap-3 p-3">
              <input
                type="checkbox"
                class="mt-1 shrink-0 accent-primary"
                :checked="selected.has(project.id)"
                :disabled="running || !available(project)"
                :aria-label="project.name"
                @change="setSelected(project.id, ($event.target as HTMLInputElement).checked)"
              />
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <span class="truncate text-sm font-medium" :title="project.name">{{
                    project.name
                  }}</span>
                  <span v-if="project.git?.branch" class="shrink-0 text-xs text-muted-foreground">{{
                    project.git.branch
                  }}</span>
                </div>
                <p class="truncate font-mono text-xs text-muted-foreground" :title="project.path">
                  {{ project.path }}
                </p>
                <p v-if="!available(project)" class="mt-1 text-xs text-muted-foreground">
                  {{ t("unavailable") }}
                </p>
                <p
                  v-else-if="results.get(project.id)?.phase === 'error'"
                  class="mt-1 whitespace-pre-wrap text-xs text-destructive"
                  role="alert"
                >
                  {{ results.get(project.id)?.message }}
                </p>
                <p
                  v-else-if="results.get(project.id)?.phase === 'success'"
                  class="mt-1 text-xs text-emerald-600"
                >
                  {{ t(`result.${mode}`) }}
                </p>
              </div>
              <span v-if="results.get(project.id)" class="flex shrink-0 items-center gap-1 text-xs">
                <Loader2
                  v-if="results.get(project.id)?.phase === 'running'"
                  class="size-4 animate-spin text-primary"
                />
                <CircleCheck
                  v-else-if="results.get(project.id)?.phase === 'success'"
                  class="size-4 text-emerald-600"
                />
                <CircleAlert
                  v-else-if="results.get(project.id)?.phase === 'error'"
                  class="size-4 text-destructive"
                />
                <Check v-else class="size-4 text-muted-foreground" />
                {{ t(`state.${results.get(project.id)?.phase}`) }}
              </span>
            </li>
          </ul>
        </ScrollArea>
      </div>

      <DialogFooter>
        <Button type="button" variant="ghost" @click="open = false">
          {{ running ? t("cancel") : t("close") }}
        </Button>
        <Button type="button" :disabled="running || !selectedCount" @click="start">
          <Loader2 v-if="running" class="size-4 animate-spin" />
          {{ running ? t("running") : t("start") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
