<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  ChevronDown,
  Copy,
  Eraser,
  History,
  Inbox,
  LoaderCircle,
  RefreshCw,
  SquareTerminal,
  X,
} from "@lucide/vue";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { NativeSelect } from "@/components/ui/native-select";
import { formatLocalDateTime } from "@/lib/format";
import { HOOK_STAGES, formatHookDuration } from "@/lib/project-hooks";
import { cmd, onListen } from "@/lib/tauri";
import { copyToClipboard } from "@/lib/utils";
import type { ProjectHookRun, ProjectHookStage } from "@/types";
import { RUN_STATUS_META } from "./hook-meta";

const open = defineModel<boolean>("open", { required: true });
const props = defineProps<{
  projectId: number;
  initialStage: ProjectHookStage | "all";
  focusHookId?: number | null;
}>();
const emit = defineEmits<{ openSession: [sessionId: number] }>();
const { t, te } = useI18n();

const runs = ref<ProjectHookRun[]>([]),
  loading = ref(false),
  stageFilter = ref<ProjectHookStage | "all">("all"),
  hookFilter = ref<number | null>(null),
  expandedIds = ref<Set<number>>(new Set()),
  clearOpen = ref(false);

const filteredRuns = computed(() =>
  runs.value.filter(
    (run) =>
      (stageFilter.value === "all" || run.stage === stageFilter.value) &&
      (hookFilter.value === null || run.hook_id === hookFilter.value),
  ),
);

function isKnownStatus(status: string): status is ProjectHookRun["status"] {
  return status in RUN_STATUS_META;
}

function stageTitle(stage: string): string {
  const key = `hooks.stages.${stage}.title`;
  return te(key) ? t(key) : stage;
}

function sourceLabel(source: string): string {
  if (source === "manual") {
    return t("hooks.triggerManual");
  }
  if (source === "automatic") {
    return t("hooks.triggerAutomatic");
  }
  if (source === "cli") {
    return "CLI";
  }
  return source || "—";
}

function toggleExpanded(id: number) {
  const next = new Set(expandedIds.value);
  if (next.has(id)) {
    next.delete(id);
  } else {
    next.add(id);
  }
  expandedIds.value = next;
}

async function loadRuns() {
  loading.value = true;
  try {
    const list = await cmd<ProjectHookRun[]>("list_project_hook_runs", {
      projectId: props.projectId,
      stage: null,
      limit: 200,
    });
    runs.value = list;
    if (hookFilter.value !== null && !expandedIds.value.size) {
      const first = list.find((run) => run.hook_id === hookFilter.value);
      if (first) {
        expandedIds.value = new Set([first.id]);
      }
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    loading.value = false;
  }
}

let refreshTimer: ReturnType<typeof setTimeout> | undefined,
  unlisten: UnlistenFn | undefined,
  disposed = false;

function scheduleRefresh() {
  if (!open.value || disposed) {
    return;
  }
  if (refreshTimer !== undefined) {
    clearTimeout(refreshTimer);
  }
  refreshTimer = setTimeout(() => {
    refreshTimer = undefined;
    void loadRuns();
  }, 200);
}

watch(
  open,
  (isOpen) => {
    if (refreshTimer !== undefined) {
      clearTimeout(refreshTimer);
      refreshTimer = undefined;
    }
    if (isOpen) {
      hookFilter.value = props.focusHookId ?? null;
      stageFilter.value = props.focusHookId ? "all" : props.initialStage;
      expandedIds.value = new Set();
      void loadRuns();
    }
  },
  { immediate: true },
);

watch(
  () => props.projectId,
  () => {
    if (open.value) {
      void loadRuns();
    }
  },
);

onMounted(async () => {
  const off = await onListen<{ projectId?: number }>("project-hook-runs://changed", (payload) => {
    if (payload?.projectId === props.projectId) {
      scheduleRefresh();
    }
  });
  if (disposed) {
    off();
  } else {
    unlisten = off;
  }
});

onUnmounted(() => {
  disposed = true;
  if (refreshTimer !== undefined) {
    clearTimeout(refreshTimer);
  }
  unlisten?.();
});

async function confirmClear() {
  try {
    await cmd("clear_project_hook_runs", { projectId: props.projectId });
    runs.value = [];
    expandedIds.value = new Set();
    toast.success(t("hooks.runsCleared"));
  } catch (e) {
    toast.error(String(e));
  }
}

async function copyOutput(text: string) {
  try {
    await copyToClipboard(text);
    toast.success(t("hooks.outputCopied"));
  } catch {
    toast.error(t("hooks.copyFailed"));
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent
      class="max-h-[90vh] overflow-hidden sm:max-w-[min(64rem,calc(100%-2rem))] flex flex-col"
    >
      <DialogHeader>
        <DialogTitle class="flex items-center gap-2">
          <History class="size-4 text-primary" />
          {{ t("hooks.runHistory") }}
        </DialogTitle>
        <DialogDescription>{{ t("hooks.historyDescription") }}</DialogDescription>
      </DialogHeader>

      <div class="flex flex-wrap items-center gap-2">
        <NativeSelect v-model="stageFilter" class="w-56" size="sm">
          <option value="all">{{ t("hooks.allStages") }}</option>
          <option v-for="stage in HOOK_STAGES" :key="stage" :value="stage">
            {{ t(`hooks.stages.${stage}.title`) }}
          </option>
        </NativeSelect>
        <Badge v-if="hookFilter !== null" variant="secondary" class="gap-1 font-normal">
          {{ t("hooks.onlyHookRuns") }}
          <button
            type="button"
            class="rounded-full hover:text-destructive"
            @click="hookFilter = null"
          >
            <X class="size-3" />
          </button>
        </Badge>
        <div class="ml-auto flex items-center gap-1.5">
          <Button variant="outline" size="sm" :disabled="loading" @click="loadRuns">
            <RefreshCw class="size-3.5" :class="loading ? 'animate-spin' : ''" />
            {{ t("hooks.refresh") }}
          </Button>
          <Button
            variant="outline"
            size="sm"
            class="text-destructive hover:text-destructive"
            :disabled="!runs.length"
            @click="clearOpen = true"
          >
            <Eraser class="size-3.5" />
            {{ t("hooks.clearRuns") }}
          </Button>
        </div>
      </div>

      <ScrollArea class="min-h-0 flex-1 rounded-lg border">
        <div
          v-if="loading && !runs.length"
          class="flex items-center justify-center gap-2 py-16 text-xs text-muted-foreground"
        >
          <LoaderCircle class="size-4 animate-spin" />
          {{ t("hooks.loadingRuns") }}
        </div>
        <div
          v-else-if="!filteredRuns.length"
          class="flex flex-col items-center gap-2 py-16 text-xs text-muted-foreground"
        >
          <Inbox class="size-6 text-muted-foreground/60" />
          {{ t("hooks.noRuns") }}
        </div>
        <div v-else class="divide-y">
          <div v-for="run in filteredRuns" :key="run.id">
            <button
              type="button"
              class="flex w-full flex-wrap items-center gap-x-3 gap-y-1.5 px-3 py-2.5 text-left transition-colors hover:bg-muted/40"
              :aria-expanded="expandedIds.has(run.id)"
              @click="toggleExpanded(run.id)"
            >
              <Badge
                variant="outline"
                class="shrink-0 gap-1 font-normal"
                :class="isKnownStatus(run.status) ? RUN_STATUS_META[run.status].badgeClass : ''"
              >
                <component
                  v-if="isKnownStatus(run.status)"
                  :is="RUN_STATUS_META[run.status].icon"
                  class="size-3"
                  :class="RUN_STATUS_META[run.status].spin ? 'animate-spin' : ''"
                />
                {{ isKnownStatus(run.status) ? t(`hooks.runStatus.${run.status}`) : run.status }}
              </Badge>
              <span
                class="min-w-32 max-w-64 flex-1 truncate text-xs font-medium"
                :title="run.label"
              >
                {{ run.label || `#${run.hook_id ?? "-"}` }}
              </span>
              <span class="text-[11px] text-muted-foreground">
                {{ stageTitle(run.stage) }}
              </span>
              <span class="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground">
                {{ sourceLabel(run.trigger_source) }}
              </span>
              <span class="text-[11px] text-muted-foreground">
                {{ formatLocalDateTime(run.started_at) }}
              </span>
              <span class="w-16 text-right font-mono text-[11px] text-muted-foreground">
                {{ formatHookDuration(run.duration_ms) }}
              </span>
              <span
                class="w-12 text-right font-mono text-[11px] text-muted-foreground"
                :title="t('hooks.exitCode')"
              >
                {{ run.exit_code ?? "—" }}
              </span>
              <ChevronDown
                class="size-3.5 text-muted-foreground transition-transform"
                :class="expandedIds.has(run.id) ? 'rotate-180' : ''"
              />
            </button>

            <div v-if="expandedIds.has(run.id)" class="space-y-2.5 bg-muted/20 px-4 py-3">
              <div
                class="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground"
              >
                <span
                  >Batch {{ run.batch_id }} · {{ run.kind }} · {{ t("hooks.exitCode") }}:
                  {{ run.exit_code ?? "—" }}</span
                >
                <Button
                  v-if="run.session_id != null"
                  size="sm"
                  variant="outline"
                  class="h-7 text-xs"
                  @click="emit('openSession', run.session_id)"
                >
                  <SquareTerminal class="size-3.5" />
                  {{ t("hooks.openInTerminal") }}
                </Button>
              </div>
              <div
                v-if="run.error_message"
                class="rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2 text-xs text-destructive whitespace-pre-wrap"
              >
                {{ run.error_message }}
              </div>
              <div v-if="run.output_summary">
                <div
                  class="mb-1.5 flex items-center justify-between text-[11px] text-muted-foreground"
                >
                  <span>{{ t("hooks.outputSummary") }}</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    class="h-6 px-2 text-[11px]"
                    @click="copyOutput(run.output_summary)"
                  >
                    <Copy class="size-3" />
                    {{ t("hooks.copyOutput") }}
                  </Button>
                </div>
                <ScrollArea class="max-h-56 rounded-md border bg-background/80">
                  <pre class="p-3 font-mono text-xs whitespace-pre-wrap break-words">{{
                    run.output_summary
                  }}</pre>
                </ScrollArea>
              </div>
            </div>
          </div>
        </div>
      </ScrollArea>

      <ConfirmDialog
        v-model:open="clearOpen"
        destructive
        :title="t('hooks.clearRuns')"
        :description="t('hooks.clearRunsConfirm')"
        @confirm="confirmClear"
      />
    </DialogContent>
  </Dialog>
</template>
