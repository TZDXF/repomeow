<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type { Component } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import {
  BookOpenText,
  CheckCircle2,
  CircleAlert,
  CircleHelp,
  CircleMinus,
  CircleX,
  Ban,
  ChevronRight,
  Clock3,
  FileText,
  GitMerge,
  History,
  Sparkles,
  Trash2,
  Webhook,
} from "@lucide/vue";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import ScrollArea from "@/components/common/ScrollArea.vue";
import TitleBarTaskIcon from "@/components/common/TitleBarTaskIcon.vue";
import { formatRelativeTime } from "@/lib/format";
import { requestHookFocus } from "@/lib/project-hooks";
import {
  useBackgroundTasksStore,
  type BackgroundTaskItem,
  type BackgroundTaskKind,
  needsAttention,
} from "@/stores/background-tasks";
import type { BackgroundTaskOutcome } from "@/types";

const { t, te } = useI18n(),
  router = useRouter(),
  store = useBackgroundTasksStore(),
  open = ref(false),
  onlyIssues = ref(false),
  issues = computed(() => store.history.filter(needsAttention)),
  history = computed(() =>
    onlyIssues.value && issues.value.length ? issues.value : store.history,
  );

const OUTCOME_ICONS: Record<BackgroundTaskOutcome, Component> = {
  succeeded: CheckCircle2,
  failed: CircleX,
  partial: CircleAlert,
  cancelled: Ban,
  skipped: CircleMinus,
  unknown: CircleHelp,
};

function outcomeColor(outcome?: BackgroundTaskOutcome) {
  switch (outcome) {
    case "failed":
      return "text-destructive";
    case "partial":
      return "text-amber-700 dark:text-amber-400";
    case "succeeded":
      return "text-emerald-700 dark:text-emerald-400";
    default:
      return "text-muted-foreground";
  }
}

interface TaskGroup {
  key: BackgroundTaskKind;
  label: string;
  count: number;
  progress: string;
}

const KIND_ICONS: Record<BackgroundTaskKind, Component> = {
  report: FileText,
  wiki: BookOpenText,
  conflict: GitMerge,
  "agents-md": Sparkles,
  hook: Webhook,
};

function kindLabel(kind: BackgroundTaskKind): string {
  return {
    report: t("titleBar.reportTask"),
    wiki: t("titleBar.wikiTask"),
    conflict: t("titleBar.conflictTask"),
    "agents-md": t("titleBar.agentsMdTask"),
    hook: t("titleBar.hookTask"),
  }[kind];
}

function progressLabel(task: Pick<BackgroundTaskItem, "completed" | "total">): string {
  return task.total > 0 ? `${task.completed}/${task.total}` : t("titleBar.running");
}

watch(open, (isOpen) => {
  if (isOpen) {
    onlyIssues.value = false;
    store.refreshHistory();
  }
});

const taskGroups = computed<TaskGroup[]>(() => {
    const kinds: BackgroundTaskKind[] = ["report", "wiki", "conflict", "agents-md", "hook"];
    return kinds.flatMap((kind) => {
      const tasks = store.tasks.filter((task) => task.kind === kind);
      if (!tasks.length) {
        return [];
      }
      const determinate = tasks.filter((task) => task.total > 0),
        completed = determinate.reduce((sum, task) => sum + task.completed, 0),
        total = determinate.reduce((sum, task) => sum + task.total, 0);
      let progress = t("titleBar.running");
      if (determinate.length === tasks.length) {
        progress = `${completed}/${total}`;
      } else if (total > 0) {
        progress = `${completed}/${total}+`;
      }
      return [{ key: kind, label: kindLabel(kind), count: tasks.length, progress }];
    });
  }),
  taskCount = computed(() => store.tasks.length),
  visible = computed(() => taskCount.value > 0 || store.history.length > 0);

function progressPercent(task: BackgroundTaskItem): number {
  if (task.total <= 0) {
    return 0;
  }
  return Math.max(0, Math.min(100, (task.completed / task.total) * 100));
}

function finishedTime(task: BackgroundTaskItem): string {
  return formatRelativeTime(task.finishedAt === null ? null : task.finishedAt / 1000);
}

function taskPath(task: BackgroundTaskItem) {
  if (task.kind === "report") {
    return "/report-history";
  }
  if (!task.target) {
    return null;
  }
  const suffix = task.target.kind === "wiki" ? "/wiki" : "";
  return `/projects/${task.target.projectId}${suffix}`;
}

async function openTask(task: BackgroundTaskItem) {
  const path = taskPath(task);
  if (path) {
    const hookProjectId =
      task.kind === "hook" && task.target?.kind === "project" ? task.target.projectId : null;
    await router.push(path);
    open.value = false;
    if (hookProjectId !== null) {
      requestHookFocus({ projectId: hookProjectId, openHistory: true });
    }
  }
}
</script>

<template>
  <Popover v-if="visible" v-model:open="open">
    <PopoverTrigger as-child>
      <button
        type="button"
        class="app-no-drag flex items-center justify-center text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
        :class="taskCount ? 'px-3' : 'w-11'"
        :title="t('titleBar.taskCenter')"
        @mousedown.stop
        @dblclick.stop
      >
        <TitleBarTaskIcon :icon="History" :running="taskCount > 0" :count="taskCount" />
      </button>
    </PopoverTrigger>

    <PopoverContent align="end" class="z-[70] w-96 gap-0 p-0" @mousedown.stop>
      <div class="flex items-center justify-between border-b px-3 py-2.5">
        <div>
          <p class="font-medium">{{ t("titleBar.taskCenter") }}</p>
          <p class="text-xs text-muted-foreground">{{ t("titleBar.historyHint") }}</p>
        </div>
        <span v-if="taskCount" class="text-xs text-muted-foreground">
          {{ t("titleBar.backgroundTasks", { count: taskCount }) }}
        </span>
      </div>

      <!-- 分类进度胶囊:从原标题栏触发按钮迁入,汇总各类任务的进行中数量与进度 -->
      <div v-if="taskGroups.length" class="flex flex-wrap gap-1 border-b px-3 py-2">
        <span
          v-for="group in taskGroups"
          :key="group.key"
          class="max-w-36 truncate rounded bg-muted px-1.5 py-0.5 tabular-nums text-xs text-muted-foreground"
        >
          {{ group.label }}<template v-if="group.count > 1"> ×{{ group.count }}</template>
          {{ group.progress }}
        </span>
      </div>

      <ScrollArea class="max-h-96 p-2">
        <section v-if="store.tasks.length">
          <h3 class="px-1 pb-1.5 text-xs font-medium text-muted-foreground">
            {{ t("titleBar.activeTasks") }}
          </h3>
          <div v-for="task in store.tasks" :key="task.id" class="flex items-center gap-1">
            <button
              :title="task.label"
              type="button"
              class="group flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-2 text-left hover:bg-accent disabled:cursor-default disabled:hover:bg-transparent"
              :disabled="!taskPath(task)"
              @click="openTask(task)"
            >
              <component :is="KIND_ICONS[task.kind]" class="h-4 w-4 shrink-0 text-primary" />
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <span class="shrink-0 text-xs text-muted-foreground">{{
                    kindLabel(task.kind)
                  }}</span>
                  <span class="min-w-0 flex-1 truncate text-sm">{{ task.label }}</span>
                  <span class="shrink-0 text-xs tabular-nums text-muted-foreground">
                    {{ progressLabel(task) }}
                  </span>
                </div>
                <div v-if="task.total > 0" class="mt-1.5 h-1 overflow-hidden rounded-full bg-muted">
                  <div
                    class="h-full rounded-full bg-primary transition-[width] duration-300"
                    :style="{ width: `${progressPercent(task)}%` }"
                  />
                </div>
                <div v-else class="mt-1.5 h-1 overflow-hidden rounded-full bg-muted">
                  <div class="task-progress-indeterminate h-full rounded-full bg-primary" />
                </div>
              </div>
              <ChevronRight v-if="taskPath(task)" class="h-4 w-4 shrink-0 text-muted-foreground" />
            </button>
            <button
              v-if="task.cancellation"
              type="button"
              class="shrink-0 rounded-md px-2 py-1.5 text-xs text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-60"
              :disabled="task.cancellation === 'requested'"
              :aria-label="t('titleBar.cancelTask', { name: task.label })"
              @click="store.cancel(task.id)"
            >
              {{
                task.cancellation === "requested" ? t("titleBar.cancelling") : t("common.cancel")
              }}
            </button>
          </div>
        </section>

        <section v-if="store.history.length" :class="store.tasks.length ? 'mt-3' : ''">
          <div class="flex items-center justify-between px-1 pb-1.5">
            <h3 class="text-xs font-medium text-muted-foreground">
              {{ t("titleBar.recentCompleted") }}
            </h3>
            <button
              v-if="issues.length"
              type="button"
              :aria-pressed="onlyIssues"
              @click="onlyIssues = !onlyIssues"
              class="ml-2 mr-auto rounded px-1.5 py-0.5 text-xs text-destructive hover:bg-destructive/10 aria-pressed:bg-destructive/10"
            >
              {{ t("titleBar.taskIssues", { count: issues.length }) }}
            </button>
            <button
              type="button"
              class="flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
              @click="store.clearHistory()"
            >
              <Trash2 class="h-3 w-3" />
              {{ t("titleBar.clearHistory") }}
            </button>
          </div>
          <button
            v-for="task in history"
            :title="task.label"
            :key="`${task.id}:${task.finishedAt}`"
            type="button"
            class="group flex w-full items-center gap-2 rounded-md px-2 py-2 text-left hover:bg-accent disabled:cursor-default disabled:hover:bg-transparent"
            :disabled="!taskPath(task)"
            @click="openTask(task)"
          >
            <component
              :is="OUTCOME_ICONS[task.outcome ?? 'unknown']"
              :class="outcomeColor(task.outcome)"
              class="h-4 w-4 shrink-0"
            />
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <span class="shrink-0 text-xs text-muted-foreground">{{
                  kindLabel(task.kind)
                }}</span>
                <span class="min-w-0 flex-1 truncate text-sm">{{ task.label }}</span>
              </div>
              <div
                class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground"
              >
                <span :class="outcomeColor(task.outcome)">{{
                  t(`titleBar.outcome.${task.outcome ?? "unknown"}`)
                }}</span>
                <span v-if="task.total > 0 && task.outcome !== 'unknown'" class="tabular-nums">{{
                  progressLabel(task)
                }}</span>
                <span v-if="task.delivery" :class="outcomeColor(task.delivery)">{{
                  t(`titleBar.delivery.${task.delivery}`)
                }}</span>
                <span class="inline-flex items-center gap-1"
                  ><Clock3 class="h-3 w-3" />{{ finishedTime(task) }}</span
                >
              </div>
              <p
                v-if="task.errorCode && te(`errors.${task.errorCode}`)"
                class="mt-1 text-xs text-muted-foreground"
              >
                {{ t(`errors.${task.errorCode}`) }}
              </p>
              <p
                v-else-if="task.kind === 'conflict' && task.outcome === 'failed'"
                class="mt-1 text-xs text-muted-foreground"
              >
                {{ t("titleBar.conflictCheck") }}
              </p>
            </div>
            <ChevronRight v-if="taskPath(task)" class="h-4 w-4 shrink-0 text-muted-foreground" />
          </button>
        </section>
      </ScrollArea>
    </PopoverContent>
  </Popover>
</template>

<style scoped>
@keyframes task-progress-slide {
  0% {
    width: 22%;
    transform: translateX(-110%);
  }
  50% {
    width: 45%;
  }
  100% {
    width: 22%;
    transform: translateX(460%);
  }
}

.task-progress-indeterminate {
  animation: task-progress-slide 1.4s ease-in-out infinite;
}

@media (prefers-reduced-motion: reduce) {
  .task-progress-indeterminate {
    width: 35%;
    animation: none;
  }
}
</style>
