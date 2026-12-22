<script setup lang="ts">
import { onCliDataChanged } from "@/lib/cli-sync";
import { onProjectPageReactivated } from "@/composables/useProjectPageState";
import { computed, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Trash2, Webhook } from "@lucide/vue";
import type { UnlistenFn } from "@tauri-apps/api/event";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  NativeSelect,
  NativeSelectOptGroup,
  NativeSelectOption,
} from "@/components/ui/native-select";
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

const { t } = useI18n(),
  props = defineProps<{ project: Project; disabled?: boolean }>(),
  overviewStore = useProjectOverviewStore(),
  assetsStore = useProjectAssetsStore(),
  hooks = ref<ProjectHook[]>([]),
  customCommands = ref<CustomCommand[]>([]),
  optionsReady = ref(false),
  adding = ref<ProjectHookStage | null>(null),
  drafts = reactive<Record<ProjectHookStage, string>>({ code_update: "", wiki_update: "" });

const packageGroups = computed(() => assetsStore.assetsOf(props.project)?.package_scripts ?? []),
  options = computed(() => buildHookCommandOptions(customCommands.value, packageGroups.value)),
  optionByKey = computed(
    () =>
      new Map(
        options.value.map((option) => [hookOptionKey(option.kind, option.targetKey), option]),
      ),
  );

function hooksOf(stage: ProjectHookStage): ProjectHook[] {
  return hooks.value.filter((hook) => hook.stage === stage);
}

function optionOf(hook: ProjectHook): HookCommandOption | undefined {
  return optionByKey.value.get(hookOptionKey(hook.kind, hook.target_key));
}

function optionLabel(option: HookCommandOption): string {
  if (option.kind === "customCommand") {
    return t("hooks.optionCustom", { name: option.label });
  }
  return option.groupDir && option.groupDir !== "."
    ? t("hooks.optionScriptDir", { name: option.label, dir: option.groupDir })
    : t("hooks.optionScript", { name: option.label });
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
  () => void load(),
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

async function addHook(stage: ProjectHookStage) {
  const choice = decodeHookChoice(drafts[stage]);
  if (!choice || adding.value || props.disabled) {
    return;
  }
  adding.value = stage;
  try {
    await cmd("create_project_hook", {
      projectId: props.project.id,
      stage,
      kind: choice.kind,
      targetKey: choice.targetKey,
    });
    drafts[stage] = "";
    await loadHooks();
    toast.success(t("hooks.added"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    adding.value = null;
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
  <Card>
    <CardHeader class="pb-3">
      <CardTitle class="flex items-center gap-2 text-sm font-semibold">
        <Webhook class="h-4 w-4" />
        {{ t("hooks.title") }}
      </CardTitle>
    </CardHeader>
    <CardContent class="flex flex-col gap-4">
      <p class="text-xs text-muted-foreground">{{ t("hooks.hint") }}</p>
      <p
        v-if="disabled"
        class="rounded-md border bg-muted/40 px-2.5 py-2 text-xs text-muted-foreground"
      >
        {{ t("hooks.worktreeDisabledHint") }}
      </p>
      <div v-for="stage in HOOK_STAGES" :key="stage" class="flex flex-col gap-2">
        <div>
          <div class="text-sm font-medium">{{ t(`hooks.stages.${stage}.title`) }}</div>
          <p class="text-xs text-muted-foreground">{{ t(`hooks.stages.${stage}.hint`) }}</p>
        </div>
        <div v-if="hooksOf(stage).length" class="flex flex-col rounded-md border">
          <div
            v-for="hook in hooksOf(stage)"
            :key="hook.id"
            class="group flex items-center gap-2 px-2 py-1.5 text-sm"
          >
            <span class="min-w-0 flex-1 truncate font-medium" :title="hook.label">
              {{ hook.label }}
            </span>
            <span
              v-if="optionOf(hook)"
              class="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground"
              :title="optionOf(hook)?.command"
            >
              {{ optionOf(hook)?.command }}
            </span>
            <span
              v-else-if="optionsReady && !isHookTargetAvailable(hook, options)"
              class="shrink-0 text-xs text-destructive"
            >
              {{ t("hooks.missing") }}
            </span>
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7 shrink-0 text-muted-foreground hover:text-destructive disabled:pointer-events-none disabled:opacity-40"
              :disabled="disabled"
              :title="t('hooks.remove')"
              :aria-label="t('hooks.remove')"
              @click="pendingRemove = hook"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <p v-else class="text-xs text-muted-foreground">{{ t("hooks.empty") }}</p>
        <div v-if="options.length" class="flex min-w-0 gap-2">
          <NativeSelect
            v-model="drafts[stage]"
            class="min-w-0 flex-1"
            :disabled="disabled"
            :aria-label="t(`hooks.stages.${stage}.title`)"
          >
            <NativeSelectOption value="" disabled>
              {{ t("hooks.selectPlaceholder") }}
            </NativeSelectOption>
            <NativeSelectOptGroup
              v-if="options.some((option) => option.kind === 'customCommand')"
              :label="t('hooks.groupCustom')"
            >
              <NativeSelectOption
                v-for="option in options.filter((item) => item.kind === 'customCommand')"
                :key="encodeHookChoice(option.kind, option.targetKey)"
                :value="encodeHookChoice(option.kind, option.targetKey)"
              >
                {{ optionLabel(option) }}
              </NativeSelectOption>
            </NativeSelectOptGroup>
            <NativeSelectOptGroup
              v-if="options.some((option) => option.kind === 'packageScript')"
              :label="t('hooks.groupNpm')"
            >
              <NativeSelectOption
                v-for="option in options.filter((item) => item.kind === 'packageScript')"
                :key="encodeHookChoice(option.kind, option.targetKey)"
                :value="encodeHookChoice(option.kind, option.targetKey)"
              >
                {{ optionLabel(option) }}
              </NativeSelectOption>
            </NativeSelectOptGroup>
          </NativeSelect>
          <Button
            size="sm"
            variant="outline"
            :disabled="disabled || !drafts[stage] || adding !== null"
            @click="addHook(stage)"
          >
            {{ t("hooks.add") }}
          </Button>
        </div>
        <p v-else class="text-xs text-muted-foreground">{{ t("hooks.noCommands") }}</p>
      </div>
    </CardContent>
  </Card>

  <ConfirmDialog
    v-model:open="removeOpen"
    destructive
    :title="t('hooks.deleteConfirmTitle')"
    :description="t('hooks.deleteConfirm', { name: pendingRemove?.label ?? '' })"
    @confirm="confirmRemove"
  />
</template>
