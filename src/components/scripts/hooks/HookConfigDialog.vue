<script setup lang="ts">
import { reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Copy, LoaderCircle, Sparkles, TriangleAlert } from "@lucide/vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { copyToClipboard } from "@/lib/utils";
import { cmd } from "@/lib/tauri";
import {
  DOCKER_ACTIONS,
  HOOK_KINDS,
  HOOK_POST_STAGES,
  HOOK_PRE_STAGES,
  HOOK_TEMPLATE_VARIABLES,
  WEBHOOK_METHODS,
  defaultHookInput,
  isCommandHookKind,
  isSafeHookWorkingDir,
  parseAiPromptActionConfig,
  parseDockerActionConfig,
  parseServicesInput,
  parseWebhookActionConfig,
  parseWebhookHeaders,
  serializeAiPromptActionConfig,
  serializeDockerActionConfig,
  serializeWebhookActionConfig,
  type HookCommandOption,
} from "@/lib/project-hooks";
import type {
  ProjectHook,
  ProjectHookCwdMode,
  ProjectHookInput,
  ProjectHookKind,
  ProjectHookOnFailure,
  ProjectHookSourceFilter,
  ProjectHookStage,
  ProjectHookWaitMode,
} from "@/types";

const open = defineModel<boolean>("open", { required: true });
const props = defineProps<{
  projectId: number;
  hook: ProjectHook | null;
  initialStage: ProjectHookStage;
  initialKind: ProjectHookKind;
  options: HookCommandOption[];
}>();
const emit = defineEmits<{ saved: [] }>();
const { t } = useI18n();

interface HookFormState {
  label: string;
  stage: ProjectHookStage;
  kind: ProjectHookKind;
  enabled: boolean;
  targetKey: string;
  args: string;
  composeFile: string;
  composeAction: (typeof DOCKER_ACTIONS)[number];
  composeServices: string;
  composeBuild: boolean;
  webhookMethod: (typeof WEBHOOK_METHODS)[number];
  webhookHeaders: string;
  webhookBody: string;
  aiSystemPrompt: string;
  aiMaxOutputTokens: number;
  timeoutSecs: number;
  waitMode: ProjectHookWaitMode;
  onFailure: ProjectHookOnFailure;
  notifyOnFailure: boolean;
  cwdMode: ProjectHookCwdMode;
  branchFilter: string;
  sourceFilter: ProjectHookSourceFilter;
  pathFilter: string;
  workingDir: string;
}

const form = reactive<HookFormState>({
  ...toFormState(defaultHookInput("inlineCommand", "commit")),
});
const saving = ref(false);

function toFormState(input: ProjectHookInput): HookFormState {
  const docker = parseDockerActionConfig(input.actionConfig),
    webhook = parseWebhookActionConfig(input.actionConfig),
    ai = parseAiPromptActionConfig(input.actionConfig);
  return {
    label: input.label,
    stage: input.stage,
    kind: input.kind,
    enabled: input.enabled,
    targetKey: input.targetKey,
    args: input.args,
    composeFile:
      input.kind === "dockerCompose"
        ? input.targetKey || "docker-compose.yml"
        : "docker-compose.yml",
    composeAction: docker.action,
    composeServices: docker.services.join(", "),
    composeBuild: docker.build,
    webhookMethod: webhook.method,
    webhookHeaders: Object.keys(webhook.headers).length
      ? JSON.stringify(webhook.headers, null, 2)
      : "",
    webhookBody: webhook.body,
    aiSystemPrompt: ai.systemPrompt,
    aiMaxOutputTokens: ai.maxOutputTokens,
    timeoutSecs: input.timeoutSecs,
    waitMode: input.waitMode,
    onFailure: input.onFailure,
    notifyOnFailure: input.notifyOnFailure,
    cwdMode: input.cwdMode,
    branchFilter: input.branchFilter,
    sourceFilter: input.sourceFilter,
    pathFilter: input.pathFilter,
    workingDir: input.workingDir,
  };
}

function applyInput(input: ProjectHookInput) {
  Object.assign(form, toFormState(input));
}

function applyHook(hook: ProjectHook) {
  applyInput({
    stage: hook.stage,
    kind: hook.kind,
    targetKey: hook.target_key,
    label: hook.label,
    args: hook.args,
    actionConfig: hook.action_config,
    workingDir: hook.working_dir,
    enabled: hook.enabled,
    timeoutSecs: hook.timeout_secs,
    waitMode: hook.wait_mode,
    onFailure: hook.on_failure,
    branchFilter: hook.branch_filter,
    pathFilter: hook.path_filter,
    sourceFilter: hook.source_filter,
    cwdMode: hook.cwd_mode,
    notifyOnFailure: hook.notify_on_failure,
  });
}

watch(
  open,
  (isOpen) => {
    if (!isOpen) {
      return;
    }
    if (props.hook) {
      applyHook(props.hook);
    } else {
      applyInput(defaultHookInput(props.initialKind, props.initialStage));
    }
  },
  { immediate: true },
);

function onKindSelectDom(event: Event) {
  const value = (event.target as HTMLSelectElement).value;
  if ((HOOK_KINDS as readonly string[]).includes(value)) {
    onKindChange(value as ProjectHookKind);
  }
}

function onKindChange(kind: ProjectHookKind) {
  const preserved = defaultHookInput(kind, form.stage, {
    label: form.label,
    cwdMode: form.cwdMode,
  });
  preserved.enabled = form.enabled;
  preserved.timeoutSecs = form.timeoutSecs;
  preserved.onFailure = form.onFailure;
  preserved.notifyOnFailure = form.notifyOnFailure;
  preserved.branchFilter = form.branchFilter;
  preserved.pathFilter = form.pathFilter;
  preserved.sourceFilter = form.sourceFilter;
  preserved.workingDir = form.workingDir;
  applyInput(preserved);
}

function optionLabel(option: HookCommandOption): string {
  if (option.kind === "customCommand") {
    return t("hooks.optionCustom", { name: option.label });
  }
  return option.groupDir && option.groupDir !== "."
    ? t("hooks.optionScriptDir", { name: option.label, dir: option.groupDir })
    : t("hooks.optionScript", { name: option.label });
}

function isHttpUrl(value: string): boolean {
  if (!/^https?:\/\//i.test(value.trim())) {
    return false;
  }
  try {
    const parsed = new URL(value.trim());
    return Boolean(parsed.host);
  } catch {
    return false;
  }
}

function buildInput(): ProjectHookInput | null {
  const kind = form.kind,
    base = defaultHookInput(kind, form.stage);
  let targetKey = form.targetKey.trim(),
    actionConfig = "";
  if (kind === "packageScript" || kind === "customCommand") {
    if (!targetKey) {
      toast.error(t("hooks.validation.targetRequired"));
      return null;
    }
  } else if (kind === "inlineCommand") {
    targetKey = form.targetKey.trim();
    if (!targetKey) {
      toast.error(t("hooks.validation.commandRequired"));
      return null;
    }
  } else if (kind === "dockerCompose") {
    targetKey = form.composeFile.trim() || "docker-compose.yml";
    actionConfig = serializeDockerActionConfig({
      action: form.composeAction,
      services: parseServicesInput(form.composeServices),
      build: form.composeBuild,
    });
  } else if (kind === "webhook") {
    targetKey = form.targetKey.trim();
    if (!isHttpUrl(targetKey)) {
      toast.error(t("hooks.validation.webhookUrl"));
      return null;
    }
    const headers = parseWebhookHeaders(form.webhookHeaders);
    if (!headers.ok) {
      toast.error(
        headers.reason === "syntax"
          ? t("hooks.validation.headersJson")
          : t("hooks.validation.headersObject"),
      );
      return null;
    }
    actionConfig = serializeWebhookActionConfig({
      method: form.webhookMethod,
      headers: headers.headers,
      body: form.webhookBody,
    });
  } else if (kind === "aiPrompt") {
    targetKey = form.targetKey.trim();
    if (!targetKey) {
      toast.error(t("hooks.validation.promptRequired"));
      return null;
    }
    if (!Number.isFinite(form.aiMaxOutputTokens) || form.aiMaxOutputTokens <= 0) {
      toast.error(t("hooks.validation.maxTokens"));
      return null;
    }
    actionConfig = serializeAiPromptActionConfig({
      systemPrompt: form.aiSystemPrompt,
      maxOutputTokens: Math.floor(form.aiMaxOutputTokens),
    });
  }
  if (!Number.isFinite(form.timeoutSecs) || form.timeoutSecs < 0) {
    toast.error(t("hooks.validation.timeout"));
    return null;
  }
  if (!isSafeHookWorkingDir(form.workingDir)) {
    toast.error(t("hooks.validation.workingDir"));
    return null;
  }
  return {
    ...base,
    stage: form.stage,
    kind,
    targetKey,
    label: form.label.trim(),
    args: form.args,
    actionConfig,
    workingDir: form.workingDir.trim(),
    enabled: form.enabled,
    timeoutSecs: Math.floor(form.timeoutSecs),
    waitMode: form.waitMode,
    onFailure: form.onFailure,
    notifyOnFailure: form.notifyOnFailure,
    cwdMode: form.cwdMode,
    branchFilter: form.branchFilter.trim(),
    pathFilter: form.pathFilter.trim(),
    sourceFilter: form.sourceFilter,
  };
}

async function save() {
  if (saving.value) {
    return;
  }
  const input = buildInput();
  if (!input) {
    return;
  }
  saving.value = true;
  try {
    await cmd<ProjectHook>("save_project_hook", {
      projectId: props.projectId,
      id: props.hook?.id ?? null,
      input,
      index: null,
    });
    toast.success(t("hooks.saved"));
    emit("saved");
    open.value = false;
  } catch (e) {
    toast.error(String(e));
  } finally {
    saving.value = false;
  }
}

function templateLabel(name: string): string {
  return `{{${name}}}`;
}

async function copyVariable(name: string) {
  try {
    await copyToClipboard(`{{${name}}}`);
    toast.success(t("hooks.variableCopied", { name }));
  } catch {
    toast.error(t("hooks.copyFailed"));
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent
      class="max-h-[90vh] overflow-hidden sm:max-w-[min(52rem,calc(100%-2rem))] flex flex-col"
    >
      <DialogHeader>
        <DialogTitle>{{
          hook ? t("hooks.dialogEditTitle") : t("hooks.dialogCreateTitle")
        }}</DialogTitle>
        <DialogDescription>{{ t("hooks.dialogDescription") }}</DialogDescription>
      </DialogHeader>

      <ScrollArea class="min-h-0 flex-1 pr-3">
        <div class="flex flex-col gap-5 pb-2">
          <!-- 基础信息 -->
          <section class="grid gap-3 sm:grid-cols-2">
            <label class="flex flex-col gap-1.5 text-xs font-medium">
              <span>{{ t("hooks.form.label") }}</span>
              <Input v-model="form.label" :placeholder="t('hooks.form.labelPlaceholder')" />
            </label>
            <div class="grid grid-cols-[1fr_auto] gap-2">
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.stage") }}</span>
                <NativeSelect v-model="form.stage" class="w-full">
                  <optgroup :label="t('hooks.postGroup')">
                    <option v-for="item in HOOK_POST_STAGES" :key="item" :value="item">
                      {{ t(`hooks.stages.${item}.title`) }}
                    </option>
                  </optgroup>
                  <optgroup :label="t('hooks.preGroup')">
                    <option v-for="item in HOOK_PRE_STAGES" :key="item" :value="item">
                      {{ t(`hooks.stages.${item}.title`) }}（{{ t("hooks.preTag") }}）
                    </option>
                  </optgroup>
                </NativeSelect>
              </label>
              <label class="flex flex-col items-center justify-end gap-2 pb-2 text-xs font-medium">
                <span>{{ t("hooks.form.enabled") }}</span>
                <Switch
                  :model-value="form.enabled"
                  @update:model-value="form.enabled = Boolean($event)"
                />
              </label>
            </div>
            <label class="flex flex-col gap-1.5 text-xs font-medium sm:col-span-2">
              <span>{{ t("hooks.form.kind") }}</span>
              <select
                :value="form.kind"
                class="border-input h-8 w-full rounded-lg border bg-transparent px-2.5 text-sm"
                @change="onKindSelectDom"
              >
                <option v-for="kind in HOOK_KINDS" :key="kind" :value="kind">
                  {{ t(`hooks.kindLabels.${kind}`) }}
                </option>
              </select>
            </label>
          </section>

          <!-- 类型专属配置 -->
          <section class="space-y-3 rounded-lg border bg-muted/20 p-3">
            <h3 class="text-xs font-semibold">{{ t(`hooks.kindLabels.${form.kind}`) }}</h3>

            <template v-if="form.kind === 'packageScript' || form.kind === 'customCommand'">
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.selectCommand") }}</span>
                <NativeSelect v-model="form.targetKey" class="w-full">
                  <option value="">{{ t("hooks.form.selectCommandPlaceholder") }}</option>
                  <option
                    v-for="option in options.filter((item) => item.kind === form.kind)"
                    :key="option.targetKey"
                    :value="option.targetKey"
                  >
                    {{ optionLabel(option) }} — {{ option.command }}
                  </option>
                </NativeSelect>
              </label>
            </template>

            <label
              v-if="form.kind === 'inlineCommand'"
              class="flex flex-col gap-1.5 text-xs font-medium"
            >
              <span>{{ t("hooks.form.commandText") }}</span>
              <Textarea
                v-model="form.targetKey"
                rows="4"
                class="font-mono text-xs"
                placeholder="pnpm install --frozen-lockfile"
              />
            </label>

            <template v-if="form.kind === 'dockerCompose'">
              <div class="grid gap-3 sm:grid-cols-2">
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>{{ t("hooks.form.composeFile") }}</span>
                  <Input v-model="form.composeFile" placeholder="docker-compose.yml" />
                </label>
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>{{ t("hooks.form.composeAction") }}</span>
                  <NativeSelect v-model="form.composeAction" class="w-full">
                    <option v-for="action in DOCKER_ACTIONS" :key="action" :value="action">
                      {{ action }}
                    </option>
                  </NativeSelect>
                </label>
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>{{ t("hooks.form.composeServices") }}</span>
                  <Input v-model="form.composeServices" placeholder="web, api" />
                  <span class="text-[11px] font-normal text-muted-foreground">
                    {{ t("hooks.form.composeServicesHint") }}
                  </span>
                </label>
                <div
                  v-if="form.composeAction === 'up'"
                  class="flex items-center justify-between gap-3 rounded-md border px-3 py-2 text-xs font-medium"
                >
                  <span>{{ t("hooks.form.composeBuild") }}</span>
                  <Switch
                    :model-value="form.composeBuild"
                    @update:model-value="form.composeBuild = Boolean($event)"
                  />
                </div>
              </div>
            </template>

            <template v-if="form.kind === 'webhook'">
              <div class="grid gap-3 sm:grid-cols-[8rem_1fr]">
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>{{ t("hooks.form.method") }}</span>
                  <NativeSelect v-model="form.webhookMethod" class="w-full">
                    <option v-for="method in WEBHOOK_METHODS" :key="method" :value="method">
                      {{ method }}
                    </option>
                  </NativeSelect>
                </label>
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>URL</span>
                  <Input
                    v-model="form.targetKey"
                    placeholder="https://example.com/hooks/repomeow"
                  />
                </label>
              </div>
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>Headers JSON</span>
                <Textarea
                  v-model="form.webhookHeaders"
                  rows="3"
                  class="font-mono text-xs"
                  placeholder='{"Authorization": "Bearer ..."}'
                />
              </label>
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>Body</span>
                <Textarea
                  v-model="form.webhookBody"
                  rows="3"
                  class="font-mono text-xs"
                  :placeholder="t('hooks.form.webhookBodyPlaceholder')"
                />
              </label>
            </template>

            <template v-if="form.kind === 'aiPrompt'">
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.aiPrompt") }}</span>
                <Textarea
                  v-model="form.targetKey"
                  rows="5"
                  :placeholder="t('hooks.form.aiPromptPlaceholder')"
                />
              </label>
              <div class="grid gap-3 sm:grid-cols-[1fr_12rem]">
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>System Prompt</span>
                  <Input
                    v-model="form.aiSystemPrompt"
                    :placeholder="t('hooks.form.systemPromptPlaceholder')"
                  />
                </label>
                <label class="flex flex-col gap-1.5 text-xs font-medium">
                  <span>Max Output Tokens</span>
                  <Input
                    type="number"
                    min="1"
                    :model-value="form.aiMaxOutputTokens"
                    @update:model-value="form.aiMaxOutputTokens = Number($event)"
                  />
                </label>
              </div>
              <p class="flex items-start gap-1.5 text-[11px] text-muted-foreground">
                <Sparkles class="mt-0.5 size-3 shrink-0 text-primary" />
                <span>{{ t("hooks.form.aiHint") }}</span>
              </p>
            </template>

            <label
              v-if="isCommandHookKind(form.kind) && form.kind !== 'dockerCompose'"
              class="flex flex-col gap-1.5 text-xs font-medium"
            >
              <span>{{ t("hooks.form.args") }}</span>
              <Input v-model="form.args" class="font-mono" placeholder="--fix" />
              <span class="text-[11px] font-normal text-muted-foreground">{{
                t("hooks.form.argsHint")
              }}</span>
            </label>
          </section>

          <!-- 执行策略 -->
          <section class="space-y-3">
            <h3 class="text-xs font-semibold">{{ t("hooks.form.policyTitle") }}</h3>
            <div class="grid gap-3 sm:grid-cols-2">
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.timeout") }}</span>
                <Input
                  type="number"
                  min="0"
                  :model-value="form.timeoutSecs"
                  @update:model-value="form.timeoutSecs = Number($event)"
                />
                <span class="text-[11px] font-normal text-muted-foreground">{{
                  t("hooks.form.timeoutHint")
                }}</span>
              </label>
              <label
                v-if="isCommandHookKind(form.kind)"
                class="flex flex-col gap-1.5 text-xs font-medium"
              >
                <span>{{ t("hooks.form.waitMode") }}</span>
                <NativeSelect v-model="form.waitMode" class="w-full">
                  <option value="exit">{{ t("hooks.form.waitExit") }}</option>
                  <option value="spawn">{{ t("hooks.form.waitSpawn") }}</option>
                </NativeSelect>
              </label>
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.onFailure") }}</span>
                <NativeSelect v-model="form.onFailure" class="w-full">
                  <option value="continue">{{ t("hooks.form.failContinue") }}</option>
                  <option value="stop">{{ t("hooks.form.failStop") }}</option>
                </NativeSelect>
              </label>
              <div
                class="flex items-center justify-between gap-3 rounded-md border px-3 py-2.5 text-xs"
              >
                <div>
                  <p class="font-medium">{{ t("hooks.form.notifyFailure") }}</p>
                  <p class="mt-0.5 text-[11px] text-muted-foreground">
                    {{ t("hooks.form.notifyFailureHint") }}
                  </p>
                </div>
                <Switch
                  :model-value="form.notifyOnFailure"
                  @update:model-value="form.notifyOnFailure = Boolean($event)"
                />
              </div>
            </div>
          </section>

          <!-- 触发过滤与工作目录 -->
          <section class="space-y-3 rounded-lg border p-3">
            <div class="flex items-start justify-between gap-2">
              <h3 class="text-xs font-semibold">{{ t("hooks.form.filterTitle") }}</h3>
              <Badge variant="outline" class="text-[10px] font-normal">{{
                t("hooks.form.manualBypassBadge")
              }}</Badge>
            </div>
            <p class="text-[11px] text-muted-foreground">
              {{ t("hooks.form.manualBypassDetail") }}
            </p>

            <div class="grid gap-3 sm:grid-cols-2">
              <label class="flex flex-col gap-1.5 text-xs font-medium sm:col-span-2">
                <span>{{ t("hooks.form.cwdMode") }}</span>
                <NativeSelect v-model="form.cwdMode" class="w-full">
                  <option value="project">{{ t("hooks.form.cwdProject") }}</option>
                  <option value="worktree">{{ t("hooks.form.cwdWorktree") }}</option>
                </NativeSelect>
              </label>
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.branchFilter") }}</span>
                <Input
                  v-model="form.branchFilter"
                  class="font-mono"
                  placeholder="main, develop/*"
                />
              </label>
              <label class="flex flex-col gap-1.5 text-xs font-medium">
                <span>{{ t("hooks.form.sourceFilter") }}</span>
                <NativeSelect v-model="form.sourceFilter" class="w-full">
                  <option value="all">{{ t("hooks.form.sourceAll") }}</option>
                  <option value="manual">{{ t("hooks.form.sourceManual") }}</option>
                  <option value="automatic">{{ t("hooks.form.sourceAutomatic") }}</option>
                </NativeSelect>
              </label>
              <label class="flex flex-col gap-1.5 text-xs font-medium sm:col-span-2">
                <span>{{ t("hooks.form.pathFilter") }}</span>
                <Textarea
                  v-model="form.pathFilter"
                  rows="3"
                  class="font-mono text-xs"
                  placeholder="src/**&#10;!src/**/*.test.ts"
                />
                <span class="text-[11px] font-normal text-muted-foreground">{{
                  t("hooks.form.pathFilterHint")
                }}</span>
              </label>
              <label class="flex flex-col gap-1.5 text-xs font-medium sm:col-span-2">
                <span>{{ t("hooks.form.workingDir") }}</span>
                <Input v-model="form.workingDir" class="font-mono" placeholder="." />
                <span class="text-[11px] font-normal text-muted-foreground">{{
                  t("hooks.form.workingDirHint")
                }}</span>
              </label>
            </div>
          </section>

          <!-- 模板变量速查 -->
          <section class="space-y-2">
            <div class="flex items-center gap-1.5 text-xs font-semibold">
              <Copy class="size-3.5 text-muted-foreground" />
              <span>{{ t("hooks.form.variablesTitle") }}</span>
            </div>
            <div class="flex flex-wrap gap-1.5">
              <button
                v-for="variable in HOOK_TEMPLATE_VARIABLES"
                :key="variable"
                type="button"
                class="rounded-md border bg-muted/40 px-2 py-1 font-mono text-[11px] text-foreground transition-colors hover:border-primary/40 hover:bg-accent"
                :title="t('hooks.form.copyVariable')"
                @click="copyVariable(variable)"
              >
                {{ templateLabel(variable) }}
              </button>
            </div>
            <p class="flex items-start gap-1 text-[11px] text-muted-foreground">
              <TriangleAlert class="mt-0.5 size-3 shrink-0" />
              <span>{{ t("hooks.form.variablesHint") }}</span>
            </p>
          </section>
        </div>
      </ScrollArea>

      <DialogFooter>
        <Button variant="outline" :disabled="saving" @click="open = false">
          {{ t("common.cancel") }}
        </Button>
        <Button :disabled="saving" @click="save">
          <LoaderCircle v-if="saving" class="size-3.5 animate-spin" />
          {{ t("common.save") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
