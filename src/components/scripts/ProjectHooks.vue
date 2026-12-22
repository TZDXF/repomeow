<script setup lang="ts">
import { onCliDataChanged } from "@/lib/cli-sync";
import { onProjectPageReactivated } from "@/composables/useProjectPageState";
import { computed, onMounted, onUnmounted, reactive, ref, watch, type Component } from "vue";
import { VueDraggable } from "vue-draggable-plus";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  BookOpenText,
  GitPullRequest,
  GripVertical,
  Info,
  Inbox,
  Plus,
  Search,
  SquareTerminal,
  Trash2,
  TriangleAlert,
} from "@lucide/vue";
import type { UnlistenFn } from "@tauri-apps/api/event";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { cmd, onListen } from "@/lib/tauri";
import {
  HOOK_STAGES,
  buildHookCommandOptions,
  decodeHookChoice,
  encodeHookChoice,
  hookOptionKey,
  isHookTargetAvailable,
  type HookCommandOption,
} from "@/lib/project-hooks";
import { useProjectAssetsStore } from "@/stores/project-assets";
import { useProjectOverviewStore } from "@/stores/project-overview";
import type { CustomCommand, Project, ProjectHook, ProjectHookStage } from "@/types";

const HOOK_SOURCE_GROUP = { name: "project-hooks", pull: "clone", put: false } as const,
  HOOK_STAGE_GROUP = { name: "project-hooks", pull: false, put: true } as const;

const { t } = useI18n(),
  props = defineProps<{ project: Project; disabled?: boolean }>(),
  overviewStore = useProjectOverviewStore(),
  assetsStore = useProjectAssetsStore(),
  hooks = ref<ProjectHook[]>([]),
  customCommands = ref<CustomCommand[]>([]),
  optionsReady = ref(false),
  adding = ref(false),
  savingOrder = ref(false),
  query = ref("");

const packageGroups = computed(() => assetsStore.assetsOf(props.project)?.package_scripts ?? []),
  options = computed(() => buildHookCommandOptions(customCommands.value, packageGroups.value)),
  optionByKey = computed(
    () =>
      new Map(
        options.value.map((option) => [hookOptionKey(option.kind, option.targetKey), option]),
      ),
  ),
  filteredOptions = computed(() => {
    const keyword = query.value.trim().toLowerCase();
    if (!keyword) {
      return options.value;
    }
    return options.value.filter(
      (option) =>
        option.label.toLowerCase().includes(keyword) ||
        option.command.toLowerCase().includes(keyword) ||
        (option.groupDir ?? "").toLowerCase().includes(keyword),
    );
  }),
  customOptions = computed(() =>
    filteredOptions.value.filter((option) => option.kind === "customCommand"),
  ),
  scriptOptions = computed(() =>
    filteredOptions.value.filter((option) => option.kind === "packageScript"),
  );

const stageIcons: Record<ProjectHookStage, Component> = {
  code_update: GitPullRequest,
  wiki_update: BookOpenText,
};

/** 各阶段可拖拽列表:与 hooks 同步,VueDraggable 更新顺序或接收克隆项后由事件提交持久化 */
const stageLists = reactive<Record<ProjectHookStage, ProjectHook[]>>({
  code_update: [],
  wiki_update: [],
});
watch(
  hooks,
  (all) => {
    for (const stage of HOOK_STAGES) {
      stageLists[stage] = all.filter((hook) => hook.stage === stage);
    }
  },
  { immediate: true },
);

function optionOf(hook: ProjectHook): HookCommandOption | undefined {
  return optionByKey.value.get(hookOptionKey(hook.kind, hook.target_key));
}

function optionLabel(option: HookCommandOption): string {
  if (option.kind === "customCommand") {
    return option.label;
  }
  return option.groupDir && option.groupDir !== "."
    ? t("hooks.optionScriptDir", { name: option.label, dir: option.groupDir })
    : option.label;
}

async function loadHooks() {
  try {
    hooks.value = await cmd<ProjectHook[]>("list_project_hooks", { projectId: props.project.id });
  } catch (e) {
    toast.error(String(e));
  }
}

async function loadOptions() {
  const [overview] = await Promise.all([
    overviewStore.refresh(props.project.id),
    assetsStore.refresh(props.project),
  ]);
  customCommands.value = overview.custom_commands;
  optionsReady.value = true;
}

async function load() {
  await Promise.all([loadHooks(), loadOptions()]);
}

watch(
  () => [props.project.id, props.project.path],
  () => {
    query.value = "";
    void load();
  },
  { immediate: true },
);
onProjectPageReactivated(() => {
  void loadHooks();
  void loadOptions();
});
// 自定义命令可能被 Hook 引用:脚本数据变更后同时刷新选项与 Hook 列表
// (后端编辑命令同步展示名、删除命令清理 Hook,避免卡片残留旧名称或已删除条目)
onCliDataChanged(["script"], () => void load());

let unlistenHooks: UnlistenFn | undefined, unlistenCommands: UnlistenFn | undefined;
onMounted(async () => {
  unlistenHooks = await onListen("projects://hooks-changed", () => void loadHooks());
  unlistenCommands = await onListen("projects://custom-commands-changed", () => void load());
});
onUnmounted(() => {
  unlistenHooks?.();
  unlistenCommands?.();
});

async function addHook(
  stage: ProjectHookStage,
  choice: { kind: ProjectHook["kind"]; targetKey: string } | null,
  index?: number,
) {
  if (!choice || adding.value || props.disabled) {
    return;
  }
  adding.value = true;
  try {
    await cmd("create_project_hook", {
      projectId: props.project.id,
      stage,
      kind: choice.kind,
      targetKey: choice.targetKey,
      index,
    });
    await loadHooks();
    toast.success(t("hooks.added"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    adding.value = false;
  }
}

/** 从左侧面板拖入阶段列表:取出克隆元素的原始命令标识,移除库默认塞入的临时克隆项后按位置落库 */
async function onStageAdd(
  event: { newDraggableIndex?: number; newIndex?: number; item: HTMLElement },
  stage: ProjectHookStage,
) {
  const pos = event.newDraggableIndex ?? event.newIndex ?? stageLists[stage].length;
  const items = stageLists[stage] as unknown as { id?: number }[];
  if (pos >= 0 && pos < items.length && typeof items[pos]?.id !== "number") {
    stageLists[stage].splice(pos, 1);
  }
  const raw = event.item.dataset.hookChoice ?? "";
  await addHook(stage, decodeHookChoice(raw), pos);
}

async function persistHookOrder(stage: ProjectHookStage) {
  if (savingOrder.value || adding.value || props.disabled) {
    return;
  }
  savingOrder.value = true;
  try {
    await cmd("reorder_project_hooks", {
      projectId: props.project.id,
      stage,
      ids: stageLists[stage].map((hook) => hook.id),
    });
  } catch (e) {
    toast.error(String(e));
    await loadHooks();
  } finally {
    savingOrder.value = false;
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
</script>

<template>
  <div class="flex flex-col gap-4 px-6 pb-6 pt-2">
    <div
      v-if="disabled"
      class="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2.5 text-xs text-amber-700 dark:text-amber-400"
    >
      <TriangleAlert class="mt-0.5 size-3.5 shrink-0" />
      <span>{{ t("hooks.worktreeDisabledHint") }}</span>
    </div>

    <div class="grid items-start gap-4 lg:grid-cols-[minmax(260px,320px)_minmax(0,1fr)]">
      <!-- 可选命令面板:只出不进的克隆拖拽源,同时支持「+」选择目标阶段 -->
      <Card class="gap-3">
        <CardHeader class="pb-0">
          <div class="flex items-center gap-2">
            <SquareTerminal class="size-4 shrink-0 text-primary" />
            <CardTitle class="text-sm font-semibold">
              {{ t("hooks.availableCommands") }}
            </CardTitle>
          </div>
          <div v-if="options.length" class="relative mt-2">
            <Search
              class="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
            />
            <Input
              v-model="query"
              :placeholder="t('hooks.searchPlaceholder')"
              :aria-label="t('hooks.searchPlaceholder')"
              class="h-8 pl-8 text-xs"
            />
          </div>
        </CardHeader>
        <CardContent>
          <ScrollArea v-if="options.length" class="max-h-[26rem]">
            <div class="flex flex-col gap-3 pr-1">
              <div v-if="customOptions.length" class="flex flex-col gap-1.5">
                <div class="px-1 text-[11px] font-medium text-muted-foreground">
                  {{ t("hooks.groupCustom") }} · {{ customOptions.length }}
                </div>
                <VueDraggable
                  :model-value="customOptions"
                  :group="HOOK_SOURCE_GROUP"
                  :sort="false"
                  :disabled="disabled || adding"
                  :animation="150"
                  :force-fallback="true"
                  :fallback-tolerance="5"
                  ghost-class="opacity-40"
                  class="flex flex-col gap-1.5"
                >
                  <div
                    v-for="option in customOptions"
                    :key="encodeHookChoice(option.kind, option.targetKey)"
                    :data-hook-choice="encodeHookChoice(option.kind, option.targetKey)"
                    class="flex touch-none select-none items-center gap-2 rounded-md border bg-card px-2 py-1.5 transition-colors hover:border-primary/40 hover:bg-accent/50"
                    :class="disabled ? '' : 'cursor-grab active:cursor-grabbing'"
                  >
                    <GripVertical
                      class="size-3.5 shrink-0 text-muted-foreground/60"
                      aria-hidden="true"
                    />
                    <div class="min-w-0 flex-1">
                      <div class="truncate text-xs font-medium" :title="optionLabel(option)">
                        {{ optionLabel(option) }}
                      </div>
                      <div
                        class="truncate font-mono text-[11px] text-muted-foreground"
                        :title="option.command"
                      >
                        {{ option.command }}
                      </div>
                    </div>
                    <DropdownMenu>
                      <DropdownMenuTrigger as-child>
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          :disabled="disabled || adding"
                          :title="t('hooks.addToStage')"
                          :aria-label="t('hooks.addToStage')"
                          @click.stop
                        >
                          <Plus class="size-3.5" />
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end" class="w-40" @click.stop>
                        <DropdownMenuItem
                          v-for="stage in HOOK_STAGES"
                          :key="stage"
                          class="gap-2 text-xs"
                          @click="
                            addHook(stage, { kind: option.kind, targetKey: option.targetKey })
                          "
                        >
                          <component :is="stageIcons[stage]" class="size-3.5" />
                          {{ t(`hooks.stages.${stage}.title`) }}
                        </DropdownMenuItem>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </div>
                </VueDraggable>
              </div>

              <div v-if="scriptOptions.length" class="flex flex-col gap-1.5">
                <div class="px-1 text-[11px] font-medium text-muted-foreground">
                  {{ t("hooks.groupNpm") }} · {{ scriptOptions.length }}
                </div>
                <VueDraggable
                  :model-value="scriptOptions"
                  :group="HOOK_SOURCE_GROUP"
                  :sort="false"
                  :disabled="disabled || adding"
                  :animation="150"
                  :force-fallback="true"
                  :fallback-tolerance="5"
                  ghost-class="opacity-40"
                  class="flex flex-col gap-1.5"
                >
                  <div
                    v-for="option in scriptOptions"
                    :key="encodeHookChoice(option.kind, option.targetKey)"
                    :data-hook-choice="encodeHookChoice(option.kind, option.targetKey)"
                    class="flex touch-none select-none items-center gap-2 rounded-md border bg-card px-2 py-1.5 transition-colors hover:border-primary/40 hover:bg-accent/50"
                    :class="disabled ? '' : 'cursor-grab active:cursor-grabbing'"
                  >
                    <GripVertical
                      class="size-3.5 shrink-0 text-muted-foreground/60"
                      aria-hidden="true"
                    />
                    <div class="min-w-0 flex-1">
                      <div class="truncate text-xs font-medium" :title="optionLabel(option)">
                        {{ optionLabel(option) }}
                      </div>
                      <div
                        class="truncate font-mono text-[11px] text-muted-foreground"
                        :title="option.command"
                      >
                        {{ option.command }}
                      </div>
                    </div>
                    <DropdownMenu>
                      <DropdownMenuTrigger as-child>
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          :disabled="disabled || adding"
                          :title="t('hooks.addToStage')"
                          :aria-label="t('hooks.addToStage')"
                          @click.stop
                        >
                          <Plus class="size-3.5" />
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end" class="w-40" @click.stop>
                        <DropdownMenuItem
                          v-for="stage in HOOK_STAGES"
                          :key="stage"
                          class="gap-2 text-xs"
                          @click="
                            addHook(stage, { kind: option.kind, targetKey: option.targetKey })
                          "
                        >
                          <component :is="stageIcons[stage]" class="size-3.5" />
                          {{ t(`hooks.stages.${stage}.title`) }}
                        </DropdownMenuItem>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </div>
                </VueDraggable>
              </div>

              <p
                v-if="!customOptions.length && !scriptOptions.length"
                class="py-6 text-center text-xs text-muted-foreground"
              >
                {{ t("hooks.noSearchResults") }}
              </p>
            </div>
          </ScrollArea>
          <p v-else class="py-3 text-center text-xs text-muted-foreground">
            {{ t("hooks.noCommands") }}
          </p>
        </CardContent>
      </Card>

      <!-- 阶段列表:支持面板命令拖入任意位置(placeholder 预览位置),以及手柄拖拽排序 -->
      <TooltipProvider :delay-duration="200">
        <div
          class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,280px),1fr))] items-start gap-4"
        >
          <Card v-for="stage in HOOK_STAGES" :key="stage" class="gap-4">
            <CardHeader class="pb-0">
              <div class="flex items-center gap-2">
                <component :is="stageIcons[stage]" class="size-4 shrink-0 text-primary" />
                <CardTitle class="text-sm font-semibold">
                  {{ t(`hooks.stages.${stage}.title`) }}
                </CardTitle>
                <Tooltip>
                  <TooltipTrigger as-child>
                    <button
                      type="button"
                      class="flex size-5 items-center justify-center rounded-full text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                      :aria-label="t('hooks.tipTitle')"
                    >
                      <Info class="size-3.5" />
                    </button>
                  </TooltipTrigger>
                  <TooltipContent
                    side="top"
                    align="start"
                    class="z-[70] block max-w-sm space-y-1.5 p-3 leading-relaxed"
                  >
                    <p class="font-semibold">{{ t("hooks.tipTitle") }}</p>
                    <ul class="list-disc space-y-1 pl-3.5">
                      <li>{{ t(`hooks.stages.${stage}.tip1`) }}</li>
                      <li>{{ t(`hooks.stages.${stage}.tip2`) }}</li>
                      <li>{{ t(`hooks.stages.${stage}.tip3`) }}</li>
                    </ul>
                  </TooltipContent>
                </Tooltip>
                <span class="ml-auto text-[11px] text-muted-foreground">
                  {{ t("hooks.orderHint") }}
                </span>
              </div>
            </CardHeader>

            <CardContent class="flex flex-col gap-3">
              <VueDraggable
                v-model="stageLists[stage]"
                tag="ol"
                draggable="li[data-hook-row]"
                :group="HOOK_STAGE_GROUP"
                handle=".hook-drag-handle"
                :disabled="disabled || savingOrder || adding"
                :animation="150"
                :force-fallback="true"
                :fallback-tolerance="5"
                :empty-insert-threshold="24"
                ghost-class="hook-drop-ghost"
                drag-class="opacity-70"
                class="flex min-h-28 flex-col divide-y overflow-hidden rounded-lg border"
                @add="onStageAdd($event, stage)"
                @end="persistHookOrder(stage)"
              >
                <li
                  v-for="(hook, index) in stageLists[stage]"
                  :key="hook.id"
                  data-hook-row
                  class="group flex items-center gap-3 px-3 py-2.5 transition-colors hover:bg-muted/40"
                >
                  <GripVertical
                    class="hook-drag-handle -ml-1 size-4 shrink-0 touch-none text-muted-foreground/60 hover:text-muted-foreground"
                    :class="disabled ? 'cursor-default' : 'cursor-grab active:cursor-grabbing'"
                    :title="t('hooks.sortOrder')"
                  />
                  <span
                    class="flex size-6 shrink-0 items-center justify-center rounded-full bg-muted text-xs font-semibold text-muted-foreground"
                    :title="t('hooks.runOrder', { order: index + 1 })"
                  >
                    {{ index + 1 }}
                  </span>
                  <div class="flex min-w-0 flex-1 flex-col gap-1">
                    <div class="flex min-w-0 items-center gap-2">
                      <span class="truncate text-sm font-medium" :title="hook.label">
                        {{ hook.label }}
                      </span>
                      <Badge variant="outline" class="shrink-0 text-[11px] font-normal">
                        {{
                          hook.kind === "customCommand" ? t("hooks.kindCustom") : t("hooks.kindNpm")
                        }}
                      </Badge>
                    </div>
                    <div
                      v-if="optionOf(hook)"
                      class="truncate font-mono text-xs text-muted-foreground"
                      :title="optionOf(hook)?.command"
                    >
                      {{ optionOf(hook)?.command }}
                    </div>
                    <div
                      v-else-if="optionsReady && !isHookTargetAvailable(hook, options)"
                      class="flex items-center gap-1 text-xs text-destructive"
                    >
                      <TriangleAlert class="size-3 shrink-0" />
                      {{ t("hooks.missing") }}
                    </div>
                  </div>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    class="shrink-0 text-muted-foreground hover:text-destructive disabled:pointer-events-none disabled:opacity-40"
                    :disabled="disabled"
                    :title="t('hooks.remove')"
                    :aria-label="t('hooks.remove')"
                    @click="pendingRemove = hook"
                  >
                    <Trash2 class="size-3.5" />
                  </Button>
                </li>
                <li
                  v-if="!stageLists[stage].length"
                  key="empty-placeholder"
                  class="pointer-events-none flex flex-col items-center justify-center gap-1.5 py-7 text-center"
                >
                  <Inbox class="size-5 text-muted-foreground/70" />
                  <p class="text-xs font-medium text-muted-foreground">{{ t("hooks.empty") }}</p>
                  <p class="text-xs text-muted-foreground">{{ t("hooks.dropZoneHint") }}</p>
                </li>
              </VueDraggable>
            </CardContent>
          </Card>
        </div>
      </TooltipProvider>
    </div>
  </div>

  <ConfirmDialog
    v-model:open="removeOpen"
    destructive
    :title="t('hooks.deleteConfirmTitle')"
    :description="t('hooks.deleteConfirm', { name: pendingRemove?.label ?? '' })"
    @confirm="confirmRemove"
  />
</template>

<style scoped>
.hook-drop-ghost {
  border-color: var(--color-primary);
  background: color-mix(in oklab, var(--color-primary) 10%, transparent);
  opacity: 0.7;
}
.hook-drop-ghost :deep(button),
.hook-drop-ghost button {
  visibility: hidden;
}
</style>
