<script setup lang="ts">
import { ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { VueDraggable } from "vue-draggable-plus";
import {
  ChevronDown,
  GripVertical,
  History,
  Inbox,
  Info,
  LoaderCircle,
  Pencil,
  Play,
  ShieldAlert,
  Trash2,
  TriangleAlert,
} from "@lucide/vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { formatRelativeTime } from "@/lib/format";
import {
  formatHookDuration,
  hookOptionKey,
  hookTargetPreview,
  isHookTargetAvailable,
  isPreHookStage,
  type HookCommandOption,
} from "@/lib/project-hooks";
import type { ProjectHook, ProjectHookRun, ProjectHookStage } from "@/types";
import { KIND_BADGE_CLASS, RUN_STATUS_META, STAGE_ICONS } from "./hook-meta";

const HOOK_STAGE_GROUP = { name: "project-hooks", pull: false, put: true } as const;

const props = withDefaults(
    defineProps<{
      stage: ProjectHookStage;
      hooks: ProjectHook[];
      options: HookCommandOption[];
      optionsReady: boolean;
      latestRuns: Map<number, ProjectHookRun>;
      disabled?: boolean;
      adding?: boolean;
      savingOrder?: boolean;
      runningStage?: boolean;
      runningHookIds?: number[];
      preTip?: string;
    }>(),
    {
      disabled: false,
      adding: false,
      savingOrder: false,
      runningStage: false,
      runningHookIds: () => [],
      preTip: "",
    },
  ),
  emit = defineEmits<{
    dropChoice: [payload: { raw: string; index: number }];
    reorder: [ids: number[]];
    runHook: [hook: ProjectHook];
    runStage: [];
    openHistory: [hookId: number | null];
    edit: [hook: ProjectHook];
    remove: [hook: ProjectHook];
    toggleEnabled: [payload: { hook: ProjectHook; enabled: boolean }];
  }>(),
  { t } = useI18n();

const stageItems = ref<ProjectHook[]>([]),
  tipsOpen = ref(false);

watch(
  () => props.hooks,
  (items) => {
    stageItems.value = [...items];
  },
  { immediate: true },
);

function optionOf(hook: ProjectHook): HookCommandOption | undefined {
  if (hook.kind !== "packageScript" && hook.kind !== "customCommand") {
    return undefined;
  }
  return props.options.find(
    (option) =>
      hookOptionKey(option.kind, option.targetKey) === hookOptionKey(hook.kind, hook.target_key),
  );
}

function previewOf(hook: ProjectHook): string {
  const option = optionOf(hook);
  if (option) {
    return `${option.command}${hook.args.trim() ? ` ${hook.args}` : ""}`;
  }
  return hookTargetPreview(hook);
}

function policyChips(hook: ProjectHook): string[] {
  const chips: string[] = [];
  if (hook.wait_mode === "spawn" && hook.kind !== "webhook" && hook.kind !== "aiPrompt") {
    chips.push(t("hooks.chips.spawn"));
  }
  if (hook.timeout_secs !== 600) {
    chips.push(
      hook.timeout_secs === 0
        ? t("hooks.chips.noTimeout")
        : t("hooks.chips.timeout", { seconds: hook.timeout_secs }),
    );
  }
  if (hook.on_failure === "stop") {
    chips.push(t("hooks.chips.stop"));
  }
  if (hook.branch_filter.trim()) {
    chips.push(t("hooks.chips.branch", { branch: hook.branch_filter.trim() }));
  }
  if (hook.source_filter !== "all") {
    chips.push(t(`hooks.chips.source_${hook.source_filter}`));
  }
  if (hook.cwd_mode === "worktree") {
    chips.push(t("hooks.chips.worktree"));
  }
  if (hook.path_filter.trim()) {
    chips.push(t("hooks.chips.path"));
  }
  if (hook.working_dir.trim() && hook.working_dir.trim() !== ".") {
    chips.push(t("hooks.chips.workingDir", { dir: hook.working_dir.trim() }));
  }
  if (hook.notify_on_failure) {
    chips.push(t("hooks.chips.notify"));
  }
  return chips;
}

function onStageAdd(event: { newDraggableIndex?: number; newIndex?: number; item?: HTMLElement }) {
  const pos = Math.min(
      Math.max(0, event.newDraggableIndex ?? event.newIndex ?? stageItems.value.length),
      stageItems.value.length,
    ),
    items = stageItems.value as (ProjectHook | { id?: number })[];
  if (pos >= 0 && pos < items.length && typeof items[pos]?.id !== "number") {
    stageItems.value.splice(pos, 1);
  }
  emit("dropChoice", { raw: event.item?.dataset?.hookChoice ?? "", index: pos });
}

function onDragEnd() {
  const ids = stageItems.value
    .map((item) => item.id)
    .filter((id): id is number => typeof id === "number" && id > 0);
  if (ids.length === props.hooks.length) {
    emit("reorder", ids);
  }
}
</script>

<template>
  <Card class="h-full min-h-0 gap-2.5 overflow-hidden py-3.5">
    <CardHeader class="shrink-0 gap-2 px-4 pb-0">
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div class="flex min-w-0 items-start gap-2.5">
          <div
            class="flex size-8 shrink-0 items-center justify-center rounded-lg"
            :class="
              isPreHookStage(stage)
                ? 'bg-amber-500/15 text-amber-700 dark:text-amber-400'
                : 'bg-primary/10 text-primary'
            "
          >
            <component :is="STAGE_ICONS[stage]" class="size-4.5" />
          </div>
          <div class="min-w-0 space-y-1">
            <div class="flex flex-wrap items-center gap-2">
              <CardTitle class="text-sm">{{ t(`hooks.stages.${stage}.title`) }}</CardTitle>
              <Badge
                v-if="isPreHookStage(stage)"
                variant="outline"
                class="border-amber-500/40 bg-amber-500/10 text-amber-700 dark:text-amber-400"
              >
                {{ t("hooks.preBadge") }}
              </Badge>
              <Badge variant="secondary" class="font-normal">
                {{
                  t("hooks.enabledCount", {
                    enabled: hooks.filter((h) => h.enabled).length,
                    total: hooks.length,
                  })
                }}
              </Badge>
            </div>
            <p
              class="line-clamp-1 text-xs text-muted-foreground"
              :title="t(`hooks.stages.${stage}.short`)"
            >
              {{ t(`hooks.stages.${stage}.short`) }}
            </p>
          </div>
        </div>
        <div class="flex flex-wrap items-center gap-1.5">
          <Button
            variant="outline"
            size="sm"
            :disabled="disabled || runningStage"
            @click="emit('runStage')"
          >
            <LoaderCircle v-if="runningStage" class="size-3.5 animate-spin" />
            <Play v-else class="size-3.5 text-emerald-600" />
            {{ t("hooks.runStageNow") }}
          </Button>
          <Button variant="outline" size="sm" @click="emit('openHistory', null)">
            <History class="size-3.5" />
            {{ t("hooks.runHistory") }}
          </Button>
        </div>
      </div>

      <div
        v-if="isPreHookStage(stage)"
        class="flex items-start gap-2 rounded-md border border-amber-500/35 bg-amber-500/10 px-2.5 py-1.5 text-xs text-amber-800 dark:text-amber-300"
      >
        <ShieldAlert class="mt-0.5 size-4 shrink-0" />
        <span>{{ preTip || t(`hooks.preTips.${stage}`) }}</span>
      </div>

      <div class="rounded-md border bg-muted/25 px-2.5 py-1.5 text-xs">
        <button
          type="button"
          class="flex w-full items-center gap-1.5 text-left font-medium text-foreground"
          :aria-expanded="tipsOpen"
          @click="tipsOpen = !tipsOpen"
        >
          <Info class="size-3.5 text-primary" />
          <span>{{ t("hooks.tipTitle") }}</span>
          <ChevronDown
            class="ml-auto size-3.5 text-muted-foreground transition-transform"
            :class="tipsOpen ? 'rotate-180' : ''"
          />
        </button>
        <ul v-if="tipsOpen" class="mt-2 list-disc space-y-1 pl-5 text-muted-foreground">
          <li>{{ t(`hooks.stages.${stage}.tip1`) }}</li>
          <li>{{ t(`hooks.stages.${stage}.tip2`) }}</li>
          <li>{{ t(`hooks.stages.${stage}.tip3`) }}</li>
          <li v-if="stage === 'code_update' || stage === 'wiki_update'">
            {{ t(`hooks.stages.${stage}.tip4`) }}
          </li>
          <li class="text-foreground/80">{{ t("hooks.generalTriggerHint") }}</li>
        </ul>
      </div>
    </CardHeader>

    <CardContent class="flex min-h-0 flex-1 flex-col gap-2 px-4 pb-0">
      <div
        class="flex shrink-0 items-center justify-between px-1 text-[11px] text-muted-foreground"
      >
        <span>{{ t("hooks.orderHint") }} · {{ t("hooks.dropZoneHint") }}</span>
        <span>{{ t("hooks.manualBypassHint") }}</span>
      </div>

      <ScrollArea class="min-h-0 flex-1">
        <VueDraggable
          v-model="stageItems"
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
          class="flex min-h-full flex-col divide-y overflow-hidden rounded-lg border"
          @add="onStageAdd"
          @end="onDragEnd"
        >
          <li
            v-for="(hook, index) in stageItems"
            :key="hook.id"
            data-hook-row
            class="group flex items-start gap-2.5 px-3 py-2.5 transition-colors hover:bg-muted/35 sm:items-center"
          >
            <GripVertical
              class="hook-drag-handle mt-1 size-4 shrink-0 touch-none text-muted-foreground/60 hover:text-muted-foreground sm:mt-0"
              :class="disabled ? 'cursor-default' : 'cursor-grab active:cursor-grabbing'"
              :title="t('hooks.sortOrder')"
            />
            <span
              class="mt-1 flex size-5.5 shrink-0 items-center justify-center rounded-full bg-muted text-[11px] font-semibold text-muted-foreground sm:mt-0"
              :title="t('hooks.runOrder', { order: index + 1 })"
            >
              {{ index + 1 }}
            </span>
            <div class="mt-1 shrink-0 sm:mt-0" @click.stop>
              <Switch
                :model-value="hook.enabled"
                :disabled="disabled"
                :title="hook.enabled ? t('hooks.enabledLabel') : t('hooks.disabledLabel')"
                :aria-label="t('hooks.enabledLabel')"
                @update:model-value="emit('toggleEnabled', { hook, enabled: Boolean($event) })"
              />
            </div>

            <div class="flex min-w-0 flex-1 flex-col gap-1.5">
              <div class="flex flex-wrap items-center gap-2">
                <span class="truncate text-sm font-medium" :title="hook.label">{{
                  hook.label
                }}</span>
                <Badge
                  variant="outline"
                  class="shrink-0 text-[11px] font-normal"
                  :class="KIND_BADGE_CLASS[hook.kind]"
                >
                  {{ t(`hooks.kindLabels.${hook.kind}`) }}
                </Badge>
                <Badge v-if="!hook.enabled" variant="secondary" class="text-[10px] font-normal">
                  {{ t("hooks.disabledLabel") }}
                </Badge>
              </div>
              <div
                v-if="optionsReady && !isHookTargetAvailable(hook, options)"
                class="flex items-center gap-1 text-xs text-destructive"
              >
                <TriangleAlert class="size-3 shrink-0" />
                {{ t("hooks.missing") }}
              </div>
              <div
                v-else
                class="truncate font-mono text-xs text-muted-foreground"
                :title="previewOf(hook)"
              >
                {{ previewOf(hook) }}
              </div>
              <div v-if="policyChips(hook).length" class="flex flex-wrap gap-1">
                <span
                  v-for="chip in policyChips(hook)"
                  :key="chip"
                  class="rounded bg-muted px-1.5 py-0.5 text-[10px] text-muted-foreground"
                >
                  {{ chip }}
                </span>
              </div>
            </div>

            <div class="flex shrink-0 flex-wrap items-center justify-end gap-1">
              <button
                v-if="latestRuns.get(hook.id)"
                type="button"
                class="mr-1 flex max-w-44 flex-col items-end rounded-md px-1.5 py-1 text-right transition-colors hover:bg-accent"
                :title="t('hooks.openHookRuns')"
                @click="emit('openHistory', hook.id)"
              >
                <span class="flex items-center gap-1 text-xs font-medium">
                  <component
                    :is="RUN_STATUS_META[latestRuns.get(hook.id)!.status].icon"
                    class="size-3.5"
                    :class="[
                      RUN_STATUS_META[latestRuns.get(hook.id)!.status].badgeClass,
                      'bg-transparent',
                    ]"
                  />
                  <span>{{ t(`hooks.runStatus.${latestRuns.get(hook.id)!.status}`) }}</span>
                </span>
                <span class="text-[10px] text-muted-foreground">
                  {{ formatRelativeTime(latestRuns.get(hook.id)!.started_at) }} ·
                  {{ formatHookDuration(latestRuns.get(hook.id)!.duration_ms) }}
                </span>
              </button>
              <Button
                variant="ghost"
                size="icon-sm"
                :disabled="disabled || runningHookIds.includes(hook.id)"
                :title="t('hooks.testRun')"
                :aria-label="t('hooks.testRun')"
                @click="emit('runHook', hook)"
              >
                <LoaderCircle
                  v-if="runningHookIds.includes(hook.id)"
                  class="size-3.5 animate-spin"
                />
                <Play v-else class="size-3.5 text-emerald-600" />
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                :disabled="disabled"
                :title="t('hooks.edit')"
                :aria-label="t('hooks.edit')"
                @click="emit('edit', hook)"
              >
                <Pencil class="size-3.5" />
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                class="text-muted-foreground hover:text-destructive"
                :disabled="disabled"
                :title="t('hooks.remove')"
                :aria-label="t('hooks.remove')"
                @click="emit('remove', hook)"
              >
                <Trash2 class="size-3.5" />
              </Button>
            </div>
          </li>
          <li
            v-if="!stageItems.length"
            key="empty-placeholder"
            class="pointer-events-none flex flex-col items-center justify-center gap-1.5 py-8 text-center"
          >
            <Inbox class="size-6 text-muted-foreground/70" />
            <p class="text-xs font-medium text-muted-foreground">{{ t("hooks.empty") }}</p>
            <p class="text-xs text-muted-foreground">{{ t("hooks.emptyDetail") }}</p>
          </li>
        </VueDraggable>
      </ScrollArea>
    </CardContent>
  </Card>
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
