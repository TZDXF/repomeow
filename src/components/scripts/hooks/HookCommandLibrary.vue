<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import { VueDraggable } from "vue-draggable-plus";
import { GripVertical, Plus, Search, SquareTerminal } from "@lucide/vue";
import CommandSourceTree from "@/components/scripts/CommandSourceTree.vue";
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import {
  filterCommandSourceSections,
  type CommandSourceRow,
  type CommandSourceSection,
} from "@/lib/command-source-tree";
import { composeActionByKey } from "@/lib/compose-actions";
import { HOOK_STAGES, encodeHookCommandChoice, type HookCommandChoice } from "@/lib/project-hooks";
import type { ProjectHookStage } from "@/types";
import { STAGE_ICONS } from "./hook-meta";

const HOOK_SOURCE_GROUP = { name: "project-hooks", pull: "clone", put: false } as const;

const props = withDefaults(
    defineProps<{
      sections: CommandSourceSection[];
      optionsReady: boolean;
      disabled?: boolean;
      adding?: boolean;
      fillHeight?: boolean;
      draggable?: boolean;
    }>(),
    { disabled: false, adding: false, fillHeight: false, draggable: true },
  ),
  emit = defineEmits<{
    addChoice: [payload: HookCommandChoice & { stage: ProjectHookStage }];
  }>(),
  { t } = useI18n(),
  query = ref("");

// Sortable 的 fallbackTolerance 在真正触发 start 前不会禁用选择，需从按下可拖拽行起全局兜底。
const DRAG_SELECTION_CLASS = "hook-command-library-dragging";
let dragPointerActive = false;

function preventDragSelection(event: Event) {
  if (dragPointerActive) {
    event.preventDefault();
  }
}

function endDragSelectionGuard() {
  if (!dragPointerActive) {
    return;
  }
  dragPointerActive = false;
  document.documentElement.classList.remove(DRAG_SELECTION_CLASS);
  document.removeEventListener("selectstart", preventDragSelection, true);
  window.removeEventListener("pointerup", endDragSelectionGuard, true);
  window.removeEventListener("pointercancel", endDragSelectionGuard, true);
  window.removeEventListener("mouseup", endDragSelectionGuard, true);
  window.removeEventListener("touchend", endDragSelectionGuard, true);
  window.removeEventListener("touchcancel", endDragSelectionGuard, true);
  window.removeEventListener("blur", endDragSelectionGuard);
}

function onRowPointerDown(event: PointerEvent) {
  if (props.disabled || props.adding || !props.draggable || event.button !== 0) {
    return;
  }
  if (event.target instanceof Element && event.target.closest("button, a, input")) {
    return;
  }
  window.getSelection()?.removeAllRanges();
  if (dragPointerActive) {
    return;
  }
  dragPointerActive = true;
  document.documentElement.classList.add(DRAG_SELECTION_CLASS);
  document.addEventListener("selectstart", preventDragSelection, true);
  window.addEventListener("pointerup", endDragSelectionGuard, true);
  window.addEventListener("pointercancel", endDragSelectionGuard, true);
  window.addEventListener("mouseup", endDragSelectionGuard, true);
  window.addEventListener("touchend", endDragSelectionGuard, true);
  window.addEventListener("touchcancel", endDragSelectionGuard, true);
  window.addEventListener("blur", endDragSelectionGuard);
}

onBeforeUnmount(endDragSelectionGuard);

const filteredSections = computed(() => filterCommandSourceSections(props.sections, query.value)),
  totalCount = computed(() => props.sections.reduce((sum, section) => sum + section.count, 0));

/** 命令树行 -> Hook 动作选择:保留脚本/自定义/Java 原有映射,新增 Compose 与内联命令。 */
function rowChoicePayload(row: CommandSourceRow): HookCommandChoice {
  const base = { label: row.label, command: row.command };
  if (row.kind === "packageScript") {
    return { ...base, kind: "packageScript", targetKey: row.targetKey };
  }
  if (row.kind === "customCommand") {
    return { ...base, kind: "customCommand", targetKey: row.targetKey };
  }
  if (row.kind === "javaBuild") {
    // Hook 没有 Java 构建类型:按完整命令文本转为内联命令,子目录用 workingDir 保留。
    return {
      ...base,
      kind: "inlineCommand",
      targetKey: row.command,
      workingDir: row.cwd ?? "",
    };
  }
  // Compose:targetKey = "<file>\n<action>" 或 "<file>\n<service>\n<action>"
  const [file, ...rest] = row.targetKey.split("\n"),
    actionKey = rest.pop() ?? "up",
    spec = composeActionByKey(actionKey);
  return {
    ...base,
    kind: "dockerCompose",
    targetKey: file,
    actionConfig: JSON.stringify({
      action: spec?.hookAction ?? "up",
      services: rest,
      build: spec?.build ?? false,
    }),
  };
}

function rowChoice(row: CommandSourceRow): string {
  return encodeHookCommandChoice(rowChoicePayload(row));
}
</script>

<template>
  <Card :class="fillHeight ? 'h-full min-h-0 gap-2.5 py-3.5' : 'gap-3'">
    <CardHeader :class="fillHeight ? 'shrink-0 gap-2 px-3.5 pb-0' : 'gap-2 pb-0'">
      <div class="flex items-center gap-2">
        <SquareTerminal class="size-4 shrink-0 text-primary" />
        <CardTitle class="min-w-0 flex-1 truncate text-sm font-semibold">
          {{ t("hooks.availableCommands") }}
        </CardTitle>
        <Badge variant="secondary" class="text-[10px] font-normal">{{ totalCount }}</Badge>
      </div>
      <div class="relative">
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
    <CardContent :class="fillHeight ? 'flex min-h-0 flex-1 flex-col px-3.5' : 'px-4'">
      <CommandSourceTree
        :sections="filteredSections"
        :loading="!optionsReady"
        :empty-text="query.trim() ? t('hooks.noSearchResults') : t('hooks.noCommands')"
        :fill-height="fillHeight"
        :force-open="Boolean(query.trim())"
      >
        <template #group-rows="{ group }">
          <VueDraggable
            :model-value="group.rows"
            :group="HOOK_SOURCE_GROUP"
            :sort="false"
            :disabled="disabled || adding || !draggable"
            :animation="150"
            :force-fallback="true"
            :fallback-tolerance="5"
            ghost-class="opacity-40"
            class="flex flex-col gap-1.5"
          >
            <div
              v-for="row in group.rows"
              :key="row.id"
              :data-hook-choice="rowChoice(row)"
              class="flex items-center gap-2 rounded-md border bg-card px-2 py-1.5 transition-colors hover:border-primary/40 hover:bg-accent/50"
              :class="
                disabled || !draggable
                  ? ''
                  : 'touch-none select-none cursor-grab active:cursor-grabbing'
              "
              @pointerdown="onRowPointerDown"
            >
              <GripVertical
                v-if="draggable"
                class="size-3.5 shrink-0 text-muted-foreground/60"
                aria-hidden="true"
              />
              <div class="min-w-0 flex-1">
                <div class="truncate text-xs font-medium" :title="row.label">{{ row.label }}</div>
                <div
                  class="truncate font-mono text-[11px] text-muted-foreground"
                  :title="row.command"
                >
                  {{ row.command }}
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
                <DropdownMenuContent align="end" class="w-48" @click.stop>
                  <DropdownMenuItem
                    v-for="stage in HOOK_STAGES"
                    :key="stage"
                    class="gap-2 text-xs"
                    @click="emit('addChoice', { ...rowChoicePayload(row), stage })"
                  >
                    <component :is="STAGE_ICONS[stage]" class="size-3.5" />
                    <span class="truncate">{{ t(`hooks.stages.${stage}.title`) }}</span>
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </VueDraggable>
        </template>
      </CommandSourceTree>
    </CardContent>
  </Card>
</template>

<style>
html.hook-command-library-dragging,
html.hook-command-library-dragging * {
  -webkit-user-select: none !important;
  user-select: none !important;
}
</style>
