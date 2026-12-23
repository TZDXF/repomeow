<script setup lang="ts">
import { onCliDataChanged } from "@/lib/cli-sync";
import { onProjectPageReactivated } from "@/composables/useProjectPageState";
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch } from "vue";
import { useLocalStorage } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  Activity,
  ArrowLeftRight,
  FolderGit2,
  ShieldAlert,
  Sparkles,
  TriangleAlert,
} from "@lucide/vue";
import type { UnlistenFn } from "@tauri-apps/api/event";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  HOOK_POST_STAGES,
  HOOK_PRE_STAGES,
  HOOK_STAGES,
  buildHookCommandOptions,
  decodeHookChoice,
  hookNavigation,
  latestRunForStage,
  latestRunsByHook,
} from "@/lib/project-hooks";
import { cmd, onListen } from "@/lib/tauri";
import { useTerminalStore } from "@/stores/terminal";
import { useProjectAssetsStore } from "@/stores/project-assets";
import { useProjectOverviewStore } from "@/stores/project-overview";
import type {
  CustomCommand,
  Project,
  ProjectHook,
  ProjectHookKind,
  ProjectHookRun,
  ProjectHookStage,
} from "@/types";
import HookCommandLibrary from "./hooks/HookCommandLibrary.vue";
import HookStagePanel from "./hooks/HookStagePanel.vue";
import NativeGitHooksCard from "./hooks/NativeGitHooksCard.vue";
import { STAGE_ICONS } from "./hooks/hook-meta";

const HookConfigDialog = defineAsyncComponent(() => import("./hooks/HookConfigDialog.vue")),
  HookRunHistoryDialog = defineAsyncComponent(() => import("./hooks/HookRunHistoryDialog.vue")),
  HookTransferDialog = defineAsyncComponent(() => import("./hooks/HookTransferDialog.vue"));

const props = withDefaults(defineProps<{ project: Project; disabled?: boolean }>(), {
    disabled: false,
  }),
  { t } = useI18n(),
  overviewStore = useProjectOverviewStore(),
  assetsStore = useProjectAssetsStore(),
  terminalStore = useTerminalStore(),
  hooks = ref<ProjectHook[]>([]),
  runs = ref<ProjectHookRun[]>([]),
  customCommands = ref<CustomCommand[]>([]),
  optionsReady = ref(false),
  adding = ref(false),
  savingOrder = ref(false),
  runningStage = ref(false);

const savedStages = useLocalStorage<Record<string, ProjectHookStage>>(
    "repomeow.hook-active-stage",
    {},
  ),
  activeStage = computed<ProjectHookStage>({
    get: () => {
      const saved = savedStages.value[String(props.project.id)];
      return saved && HOOK_STAGES.includes(saved) ? saved : "code_update";
    },
    set: (stage) => {
      savedStages.value = { ...savedStages.value, [String(props.project.id)]: stage };
    },
  });

const packageGroups = computed(() => assetsStore.assetsOf(props.project)?.package_scripts ?? []),
  options = computed(() => buildHookCommandOptions(customCommands.value, packageGroups.value)),
  activeHooks = computed(() => hooks.value.filter((hook) => hook.stage === activeStage.value)),
  latestByHook = computed(() => latestRunsByHook(runs.value)),
  latestByStage = computed(
    () =>
      new Map(HOOK_STAGES.map((stage) => [stage, latestRunForStage(runs.value, stage)] as const)),
  );

function stageHooks(stage: ProjectHookStage): ProjectHook[] {
  return hooks.value.filter((hook) => hook.stage === stage);
}

function enabledCount(stage: ProjectHookStage): number {
  return stageHooks(stage).filter((hook) => hook.enabled).length;
}

function stageDotClass(stage: ProjectHookStage): string {
  const status = latestByStage.value.get(stage)?.status;
  if (status === "failed") {
    return "bg-destructive";
  }
  if (status === "running" || status === "queued") {
    return "animate-pulse bg-sky-500";
  }
  if (status === "timeout") {
    return "bg-amber-500";
  }
  if (status === "skipped") {
    return "bg-muted-foreground/50";
  }
  return "bg-emerald-500";
}

async function loadHooks() {
  try {
    hooks.value = await cmd<ProjectHook[]>("list_project_hooks", { projectId: props.project.id });
  } catch (e) {
    toast.error(String(e));
  }
}

async function loadRuns() {
  try {
    runs.value = await cmd<ProjectHookRun[]>("list_project_hook_runs", {
      projectId: props.project.id,
      stage: null,
      limit: 200,
    });
  } catch {
    // 历史查询失败不干扰配置编辑;下次事件或手动刷新会重试
  }
}

async function loadOptions() {
  try {
    const [overview] = await Promise.all([
      overviewStore.refresh(props.project.id),
      assetsStore.refresh(props.project),
    ]);
    customCommands.value = overview.custom_commands;
  } catch (e) {
    toast.error(String(e));
  } finally {
    optionsReady.value = true;
  }
}

function loadAll() {
  return Promise.all([loadHooks(), loadRuns(), loadOptions()]);
}

watch(
  () => [props.project.id, props.project.path],
  () => {
    void loadAll();
  },
  { immediate: true },
);
onProjectPageReactivated(() => {
  void loadHooks();
  void loadRuns();
  void loadOptions();
});
onCliDataChanged(["script"], () => void loadAll());

let unlistenHooks: UnlistenFn | undefined,
  unlistenCommands: UnlistenFn | undefined,
  unlistenRuns: UnlistenFn | undefined,
  runsTimer: ReturnType<typeof setTimeout> | undefined,
  disposed = false;

function scheduleRunsRefresh() {
  if (runsTimer !== undefined) {
    clearTimeout(runsTimer);
  }
  runsTimer = setTimeout(() => {
    runsTimer = undefined;
    void loadRuns();
  }, 200);
}

onMounted(async () => {
  const offHooks = await onListen("projects://hooks-changed", () => void loadHooks());
  if (disposed) {
    offHooks();
    return;
  }
  unlistenHooks = offHooks;
  const offCommands = await onListen("projects://custom-commands-changed", () => void loadAll());
  if (disposed) {
    offCommands();
    return;
  }
  unlistenCommands = offCommands;
  const offRuns = await onListen<{ projectId?: number }>(
    "project-hook-runs://changed",
    (payload) => {
      if (payload?.projectId === props.project.id) {
        scheduleRunsRefresh();
      }
    },
  );
  if (disposed) {
    offRuns();
  } else {
    unlistenRuns = offRuns;
  }
});
onUnmounted(() => {
  disposed = true;
  unlistenHooks?.();
  unlistenCommands?.();
  unlistenRuns?.();
  if (runsTimer !== undefined) {
    clearTimeout(runsTimer);
  }
});

async function addChoice(payload: {
  stage: ProjectHookStage;
  kind: ProjectHookKind;
  targetKey: string;
  index?: number;
}) {
  if (props.disabled || adding.value || !payload.targetKey) {
    return;
  }
  adding.value = true;
  try {
    await cmd("create_project_hook", {
      projectId: props.project.id,
      stage: payload.stage,
      kind: payload.kind,
      targetKey: payload.targetKey,
      index: payload.index ?? null,
    });
    activeStage.value = payload.stage;
    await loadHooks();
    toast.success(t("hooks.added"));
  } catch (e) {
    toast.error(String(e));
    await loadHooks();
  } finally {
    adding.value = false;
  }
}

function onDropChoice(payload: { raw: string; index: number }) {
  const choice = decodeHookChoice(payload.raw);
  if (!choice) {
    void loadHooks();
    return;
  }
  void addChoice({
    stage: activeStage.value,
    kind: choice.kind,
    targetKey: choice.targetKey,
    index: payload.index,
  });
}

async function persistOrder(ids: number[]) {
  if (savingOrder.value || adding.value || props.disabled) {
    return;
  }
  savingOrder.value = true;
  try {
    await cmd("reorder_project_hooks", {
      projectId: props.project.id,
      stage: activeStage.value,
      ids,
    });
  } catch (e) {
    toast.error(String(e));
    await loadHooks();
  } finally {
    savingOrder.value = false;
  }
}

async function toggleEnabled(payload: { hook: ProjectHook; enabled: boolean }) {
  if (props.disabled) {
    return;
  }
  try {
    await cmd("set_project_hook_enabled", {
      id: payload.hook.id,
      enabled: payload.enabled,
    });
    await loadHooks();
  } catch (e) {
    toast.error(String(e));
    await loadHooks();
  }
}

async function runNow(hook?: ProjectHook) {
  if (props.disabled) {
    return;
  }
  if (hook) {
    try {
      await cmd<string>("run_project_hooks_now", {
        projectId: props.project.id,
        stage: hook.stage,
        hookId: hook.id,
        workDir: null,
      });
      toast.success(t("hooks.testRunStarted", { name: hook.label }));
      scheduleRunsRefresh();
    } catch (e) {
      toast.error(String(e));
    }
    return;
  }
  if (runningStage.value) {
    return;
  }
  runningStage.value = true;
  try {
    await cmd<string>("run_project_hooks_now", {
      projectId: props.project.id,
      stage: activeStage.value,
      hookId: null,
      workDir: null,
    });
    toast.success(t("hooks.stageRunStarted"));
    scheduleRunsRefresh();
  } catch (e) {
    toast.error(String(e));
  } finally {
    runningStage.value = false;
  }
}

const pendingRemove = ref<ProjectHook | null>(null),
  removeOpen = computed({
    get: () => pendingRemove.value !== null,
    set: (value) => {
      if (!value) {
        pendingRemove.value = null;
      }
    },
  });

async function confirmRemove() {
  const hook = pendingRemove.value;
  if (!hook || props.disabled) {
    return;
  }
  try {
    await cmd("delete_project_hook", { id: hook.id });
    await loadHooks();
    toast.success(t("hooks.deleted"));
  } catch (e) {
    toast.error(String(e));
  }
}

// ── 配置、历史、导入导出对话框 ────────────────────────────────────────────────

const configOpen = ref(false),
  editingHook = ref<ProjectHook | null>(null),
  configInitialKind = ref<ProjectHookKind>("inlineCommand"),
  configInitialStage = ref<ProjectHookStage>("code_update"),
  historyOpen = ref(false),
  historyInitialStage = ref<ProjectHookStage | "all">("all"),
  historyFocusHookId = ref<number | null>(null),
  transferOpen = ref(false),
  nativeOpen = ref(false);

function openEdit(hook: ProjectHook) {
  editingHook.value = hook;
  configInitialKind.value = hook.kind;
  configInitialStage.value = hook.stage;
  configOpen.value = true;
}

function openHistory(hookId: number | null) {
  historyFocusHookId.value = hookId;
  historyInitialStage.value = hookId ? "all" : activeStage.value;
  historyOpen.value = true;
}

// ── 终端会话聚焦与外部导航消费 ───────────────────────────────────────────────

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function focusTerminalSession(sessionId: number): Promise<boolean> {
  try {
    await terminalStore.init();
  } catch {
    return false;
  }
  for (let attempt = 0; attempt < 4; attempt++) {
    await terminalStore.refresh();
    const session = terminalStore.sessions.find(
      (item) => item.id === sessionId && item.project_id === props.project.id,
    );
    if (session) {
      terminalStore.activeId = session.id;
      terminalStore.open = true;
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
      terminalStore.activeId = session.id;
      return true;
    }
    await delay(250);
  }
  return false;
}

async function onOpenSession(sessionId: number) {
  historyOpen.value = false;
  const found = await focusTerminalSession(sessionId);
  if (!found) {
    historyFocusHookId.value = null;
    historyInitialStage.value = "all";
    historyOpen.value = true;
    toast.info(t("hooks.sessionGone"));
  }
}

watch(
  () => hookNavigation.nonce,
  () => {
    if (
      hookNavigation.hooksConsumed ||
      hookNavigation.nonce === 0 ||
      Date.now() - hookNavigation.requestedAt > 10_000
    ) {
      hookNavigation.hooksConsumed = true;
      return;
    }
    if (hookNavigation.projectId !== props.project.id) {
      return;
    }
    hookNavigation.hooksConsumed = true;
    if (hookNavigation.sessionId != null) {
      void onOpenSession(hookNavigation.sessionId);
    } else if (hookNavigation.openHistory) {
      historyFocusHookId.value = null;
      historyInitialStage.value = "all";
      historyOpen.value = true;
    }
  },
  { immediate: true },
);
</script>

<template>
  <div class="flex h-full min-h-0 flex-col gap-2.5 overflow-hidden px-4 pb-3 pt-2.5 sm:px-5">
    <!-- 紧凑工具栏:不再用大块介绍卡片挤压下方工作区。 -->
    <div
      class="flex shrink-0 items-center justify-between gap-3 rounded-lg border bg-muted/20 px-3 py-2"
    >
      <div class="flex min-w-0 flex-1 items-center gap-2">
        <Sparkles class="size-4 shrink-0 text-primary" />
        <h2 class="shrink-0 text-sm font-semibold">{{ t("hooks.title") }}</h2>
        <Badge variant="secondary" class="shrink-0 text-[10px] font-normal">
          {{ t("hooks.totalHooks", { count: hooks.length }) }}
        </Badge>
        <p class="min-w-0 truncate text-xs text-muted-foreground" :title="t('hooks.intro')">
          {{ t("hooks.intro") }}
        </p>
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        <Button variant="outline" size="sm" @click="nativeOpen = true">
          <FolderGit2 class="size-3.5" />
          {{ t("hooks.native.title") }}
        </Button>
        <Button variant="outline" size="sm" @click="transferOpen = true">
          <ArrowLeftRight class="size-3.5" />
          {{ t("hooks.transferEntry") }}
        </Button>
      </div>
    </div>

    <div
      v-if="disabled"
      class="shrink-0 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-1.5 text-xs text-amber-700 dark:text-amber-400"
      :title="t('hooks.worktreeDisabledHint')"
    >
      <div class="flex items-center gap-2">
        <TriangleAlert class="size-3.5 shrink-0" />
        <span class="line-clamp-1">{{ t("hooks.worktreeDisabledHint") }}</span>
      </div>
    </div>

    <!-- 阶段横向平铺:10 个阶段一次看清,不再把命令库推到首屏下方。 -->
    <section class="shrink-0 space-y-1.5 rounded-lg border bg-card px-2.5 py-2">
      <div class="flex flex-wrap items-center gap-1.5">
        <span
          class="flex w-20 shrink-0 items-center gap-1 truncate text-[11px] font-medium text-muted-foreground"
          :title="t('hooks.postGroup')"
        >
          <Activity class="size-3" />
          {{ t("hooks.postGroup") }}
        </span>
        <button
          v-for="stage in HOOK_POST_STAGES"
          :key="stage"
          type="button"
          class="flex h-8 items-center gap-1.5 rounded-md border px-2.5 text-left text-xs transition-colors"
          :class="
            activeStage === stage
              ? 'border-primary/40 bg-primary/10 text-foreground shadow-xs'
              : 'border-transparent text-muted-foreground hover:bg-muted/60 hover:text-foreground'
          "
          :aria-pressed="activeStage === stage"
          @click="activeStage = stage"
        >
          <component
            :is="STAGE_ICONS[stage]"
            class="size-3.5 shrink-0"
            :class="activeStage === stage ? 'text-primary' : 'text-muted-foreground'"
          />
          <span class="font-medium">{{ t(`hooks.stages.${stage}.title`) }}</span>
          <span
            v-if="latestByStage.has(stage)"
            class="size-1.5 shrink-0 rounded-full"
            :class="stageDotClass(stage)"
          />
          <span
            class="text-[10px] text-muted-foreground"
            :title="
              t('hooks.enabledCount', {
                enabled: enabledCount(stage),
                total: stageHooks(stage).length,
              })
            "
          >
            {{ enabledCount(stage) }}/{{ stageHooks(stage).length }}
          </span>
        </button>
      </div>

      <div class="flex flex-wrap items-center gap-1.5 border-t border-border/60 pt-1.5">
        <span
          class="flex w-20 shrink-0 items-center gap-1 truncate text-[11px] font-medium text-amber-700 dark:text-amber-400"
          :title="t('hooks.preGroup')"
        >
          <ShieldAlert class="size-3" />
          {{ t("hooks.preGroup") }}
        </span>
        <button
          v-for="stage in HOOK_PRE_STAGES"
          :key="stage"
          type="button"
          class="flex h-8 items-center gap-1.5 rounded-md border px-2.5 text-left text-xs transition-colors"
          :class="
            activeStage === stage
              ? 'border-amber-500/50 bg-amber-500/15 text-foreground shadow-xs'
              : 'border-transparent text-muted-foreground hover:bg-amber-500/8 hover:text-foreground'
          "
          :aria-pressed="activeStage === stage"
          @click="activeStage = stage"
        >
          <component
            :is="STAGE_ICONS[stage]"
            class="size-3.5 shrink-0 text-amber-600 dark:text-amber-400"
          />
          <span class="font-medium">{{ t(`hooks.stages.${stage}.title`) }}</span>
          <span
            v-if="latestByStage.has(stage)"
            class="size-1.5 shrink-0 rounded-full"
            :class="stageDotClass(stage)"
          />
          <span
            class="text-[10px] text-muted-foreground"
            :title="
              t('hooks.enabledCount', {
                enabled: enabledCount(stage),
                total: stageHooks(stage).length,
              })
            "
          >
            {{ enabledCount(stage) }}/{{ stageHooks(stage).length }}
          </span>
        </button>
        <span class="ml-auto hidden text-[10px] text-muted-foreground 2xl:inline">
          {{ t("hooks.preStopHint") }} · {{ t("hooks.preOrderNote") }}
        </span>
      </div>
    </section>

    <!-- 命令库与当前阶段详情并排同高,各自内部滚动。 -->
    <div
      class="grid min-h-0 flex-1 grid-cols-[minmax(14rem,18rem)_minmax(0,1fr)] gap-3 xl:grid-cols-[19rem_minmax(0,1fr)]"
    >
      <HookCommandLibrary
        fill-height
        :options="options"
        :options-ready="optionsReady"
        :disabled="disabled"
        :adding="adding"
        @add-choice="(payload) => void addChoice(payload)"
      />

      <HookStagePanel
        :key="`${project.id}:${activeStage}`"
        :stage="activeStage"
        :hooks="activeHooks"
        :options="options"
        :options-ready="optionsReady"
        :latest-runs="latestByHook"
        :disabled="disabled"
        :adding="adding"
        :saving-order="savingOrder"
        :running-stage="runningStage"
        @drop-choice="onDropChoice"
        @reorder="(ids) => void persistOrder(ids)"
        @run-hook="(hook) => void runNow(hook)"
        @run-stage="void runNow()"
        @open-history="openHistory"
        @edit="openEdit"
        @remove="pendingRemove = $event"
        @toggle-enabled="(payload) => void toggleEnabled(payload)"
      />
    </div>

    <Dialog v-model:open="nativeOpen">
      <DialogContent class="max-h-[85vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader class="sr-only">
          <DialogTitle>{{ t("hooks.native.title") }}</DialogTitle>
          <DialogDescription>{{ t("hooks.native.description") }}</DialogDescription>
        </DialogHeader>
        <NativeGitHooksCard :path="project.path" default-open />
      </DialogContent>
    </Dialog>

    <HookConfigDialog
      v-model:open="configOpen"
      :project-id="project.id"
      :hook="editingHook"
      :initial-stage="configInitialStage"
      :initial-kind="configInitialKind"
      :options="options"
      @saved="void loadHooks()"
    />
    <HookRunHistoryDialog
      v-model:open="historyOpen"
      :project-id="project.id"
      :initial-stage="historyInitialStage"
      :focus-hook-id="historyFocusHookId"
      @open-session="(sessionId) => void onOpenSession(sessionId)"
    />
    <HookTransferDialog
      v-model:open="transferOpen"
      :project-id="project.id"
      :project-name="project.name"
      @transferred="void loadHooks()"
    />

    <ConfirmDialog
      v-model:open="removeOpen"
      destructive
      :title="t('hooks.deleteConfirmTitle')"
      :description="t('hooks.deleteConfirm', { name: pendingRemove?.label ?? '' })"
      @confirm="confirmRemove"
    />
  </div>
</template>
