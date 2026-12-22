<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { VueDraggable } from "vue-draggable-plus";
import {
  Bot,
  Container,
  GripVertical,
  Plus,
  Search,
  SquareTerminal,
  Terminal,
  Webhook,
} from "@lucide/vue";
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { HOOK_STAGES, encodeHookChoice, type HookCommandOption } from "@/lib/project-hooks";
import { STAGE_ICONS } from "./hook-meta";
import type { ProjectHookKind, ProjectHookStage } from "@/types";

const HOOK_SOURCE_GROUP = { name: "project-hooks", pull: "clone", put: false } as const;

const props = withDefaults(
    defineProps<{
      options: HookCommandOption[];
      optionsReady: boolean;
      disabled?: boolean;
      adding?: boolean;
    }>(),
    { disabled: false, adding: false },
  ),
  emit = defineEmits<{
    addChoice: [payload: { stage: ProjectHookStage; kind: ProjectHookKind; targetKey: string }];
    createKind: [kind: ProjectHookKind];
  }>(),
  { t } = useI18n(),
  query = ref("");

const filteredOptions = computed(() => {
    const keyword = query.value.trim().toLowerCase();
    if (!keyword) {
      return props.options;
    }
    return props.options.filter(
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

function optionLabel(option: HookCommandOption): string {
  if (option.kind === "customCommand") {
    return option.label;
  }
  return option.groupDir && option.groupDir !== "."
    ? t("hooks.optionScriptDir", { name: option.label, dir: option.groupDir })
    : option.label;
}

const createActions = [
  { kind: "inlineCommand", labelKey: "hooks.actions.inline", icon: Terminal },
  { kind: "dockerCompose", labelKey: "hooks.actions.compose", icon: Container },
  { kind: "webhook", labelKey: "hooks.actions.webhook", icon: Webhook },
  { kind: "aiPrompt", labelKey: "hooks.actions.ai", icon: Bot },
] as const;
</script>

<template>
  <Card class="gap-3">
    <CardHeader class="gap-2 pb-0">
      <div class="flex items-center gap-2">
        <SquareTerminal class="size-4 shrink-0 text-primary" />
        <CardTitle class="text-sm font-semibold">{{ t("hooks.availableCommands") }}</CardTitle>
      </div>
      <div class="grid grid-cols-2 gap-1.5 pt-1">
        <Button
          v-for="action in createActions"
          :key="action.kind"
          variant="outline"
          size="sm"
          class="h-8 justify-start px-2 text-xs"
          :disabled="disabled"
          @click="emit('createKind', action.kind)"
        >
          <component :is="action.icon" class="size-3.5 shrink-0 text-primary" />
          <span class="truncate">{{ t(action.labelKey) }}</span>
        </Button>
      </div>
      <div class="relative mt-1">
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
                  <DropdownMenuContent align="end" class="w-48" @click.stop>
                    <DropdownMenuItem
                      v-for="stage in HOOK_STAGES"
                      :key="stage"
                      class="gap-2 text-xs"
                      @click="
                        emit('addChoice', {
                          stage,
                          kind: option.kind,
                          targetKey: option.targetKey,
                        })
                      "
                    >
                      <component :is="STAGE_ICONS[stage]" class="size-3.5" />
                      <span class="truncate">{{ t(`hooks.stages.${stage}.title`) }}</span>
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
                  <DropdownMenuContent align="end" class="w-48" @click.stop>
                    <DropdownMenuItem
                      v-for="stage in HOOK_STAGES"
                      :key="stage"
                      class="gap-2 text-xs"
                      @click="
                        emit('addChoice', {
                          stage,
                          kind: option.kind,
                          targetKey: option.targetKey,
                        })
                      "
                    >
                      <component :is="STAGE_ICONS[stage]" class="size-3.5" />
                      <span class="truncate">{{ t(`hooks.stages.${stage}.title`) }}</span>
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
      <p v-else-if="optionsReady" class="py-4 text-center text-xs text-muted-foreground">
        {{ t("hooks.noCommands") }}
      </p>
      <p v-else class="py-4 text-center text-xs text-muted-foreground">{{ t("hooks.loading") }}</p>
    </CardContent>
  </Card>
</template>
