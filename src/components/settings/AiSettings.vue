<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Import, Plus } from "@lucide/vue";
import AiProviderAddDialog from "@/components/settings/AiProviderAddDialog.vue";
import AiProviderCard from "@/components/settings/AiProviderCard.vue";
import CcSwitchImportDialog from "@/components/settings/CcSwitchImportDialog.vue";
import {
  draftModel,
  nextDraftKey,
  type CompatTriState,
  type ModelDraft,
  type ProviderDraft,
} from "@/components/settings/ai-provider-draft";
import {
  ModelSelector,
  modelOptionValue,
  parseModelOptionValue,
  type ModelSelectorGroup,
} from "@/components/ai-elements/model-selector";
import { Button } from "@/components/ui/button";
import { fetchAiModels, testAiConnection } from "@/lib/ai";
import {
  emptyChatPrefs,
  getBuiltinAiProviders,
  hasAiBaseUrlVersion,
  isAiConfigConflict,
  type AiConfigFile,
  type AiModelCompat,
  type AiModelDef,
  type AiModelRef,
  type AiTaskModels,
  type AiProvider,
  type CcSwitchProvider,
} from "@/lib/ai-config";
import { debounce } from "@/lib/utils";
import { useAiConfigStore } from "@/stores/ai-config";
import { useSettingsStore } from "@/stores/settings";

const { t } = useI18n(),
  store = useAiConfigStore(),
  settings = useSettingsStore(),
  // ── 本地编辑副本(变更防抖后自动全量落盘) ──

  drafts = ref<ProviderDraft[]>([]),
  defaultRef = ref<AiModelRef | null>(null),
  chatPrefs = ref(emptyChatPrefs()),
  taskModels = ref<AiTaskModels>({}),
  modelPurposes = ["commit", "report", "translation"] as const,
  loading = ref(false),
  saving = ref(false),
  testingKey = ref<string | null>(null),
  fetchingKey = ref<string | null>(null),
  confirmDeleteKey = ref<string | null>(null),
  openMap = reactive<Record<string, boolean>>({});

function draftProvider(id: string, provider: AiProvider): ProviderDraft {
  return {
    key: id || nextDraftKey(),
    id,
    name: provider.name,
    api: provider.api,
    baseUrl: provider.baseUrl,
    apiKey: provider.apiKey,
    source: provider,
    models: provider.models.map((model) => draftModel(model)),
  };
}

let draftBaseline = "",
  initialized = false,
  savePromise: Promise<boolean> | null = null;
function draftSnapshot() {
  return JSON.stringify([drafts.value, defaultRef.value, chatPrefs.value, taskModels.value]);
}
function applyConfigToDraft(config: AiConfigFile) {
  defaultRef.value = config.defaultModel;
  taskModels.value = { ...config.taskModels };
  chatPrefs.value = { ...emptyChatPrefs(), ...config.chat };
  drafts.value = Object.entries(config.providers).map(([id, provider]) =>
    draftProvider(id, provider),
  );
  draftBaseline = draftSnapshot();
}
watch(
  () => store.config,
  (config) => {
    if (!config || saving.value) {
      return;
    }
    if (!draftBaseline || draftSnapshot() === draftBaseline) {
      applyConfigToDraft(config);
    }
  },
);

const scheduleAutoSave = debounce(() => {
  void save();
}, 500);

watch(
  [drafts, defaultRef, chatPrefs, taskModels],
  () => {
    if (initialized && !loading.value) {
      scheduleAutoSave();
    }
  },
  { deep: true },
);

onMounted(async () => {
  loading.value = true;
  try {
    // force:设置页打开即拉取最新配置,覆盖外部对配置文件的修改
    const config = await store.ensureLoaded(true);
    applyConfigToDraft(config);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : String(error));
  } finally {
    loading.value = false;
    initialized = true;
  }
  // 内置厂商目录仅供添加对话框使用,拉取失败不阻断设置页
  try {
    builtinCatalog.value = await getBuiltinAiProviders();
  } catch (error) {
    toast.error(error instanceof Error ? error.message : String(error));
  }
});

// ── 添加厂商 / 从 CC Switch 导入(对话框抽为子组件,确认后并入草稿) ────

const addDialogOpen = ref(false),
  builtinCatalog = ref<Record<string, AiProvider>>({}),
  ccSwitchDialogOpen = ref(false),
  /** 已占用的厂商 id(传给添加对话框做去重与选项过滤) */
  existingProviderIds = computed(() => drafts.value.map((draft) => draft.id.trim()));

function onAddProvider(payload: {
  id: string;
  name: string;
  baseUrl: string;
  apiKey: string;
  api: AiProvider["api"];
  models: AiModelDef[];
}) {
  const draft: ProviderDraft = {
    key: nextDraftKey(),
    id: payload.id,
    name: payload.name,
    api: payload.api,
    baseUrl: payload.baseUrl,
    apiKey: payload.apiKey,
    models: payload.models.map((model) => draftModel(model)),
  };
  drafts.value = [...drafts.value, draft];
  openMap[draft.key] = true;
}

/** 为导入的厂商生成不与现有草稿冲突的 id(重复时追加 -2/-3 后缀) */
function uniqueProviderId(base: string): string {
  const used = new Set(drafts.value.map((draft) => draft.id.trim())),
    root = base.trim() || "imported";
  if (!used.has(root)) {
    return root;
  }
  for (let index = 2; ; index++) {
    const candidate = `${root}-${index}`;
    if (!used.has(candidate)) {
      return candidate;
    }
  }
}

function onCcSwitchImport(providers: CcSwitchProvider[]) {
  for (const provider of providers) {
    const draft: ProviderDraft = {
      key: nextDraftKey(),
      id: uniqueProviderId(provider.id),
      name: provider.name.trim(),
      api: provider.api,
      baseUrl: provider.baseUrl.trim(),
      apiKey: provider.apiKey.trim(),
      models: provider.models.map((model) => draftModel(model)),
    };
    drafts.value = [...drafts.value, draft];
    openMap[draft.key] = true;
  }
  toast.success(t("settings.ai.ccSwitchImported", { count: providers.length }));
}

// ── 厂商删除 ─────────────────────────────────────────────────────────

function removeProvider(draft: ProviderDraft) {
  // 两段式删除:第一次点击进入确认态,3 秒内再次点击才真正删除
  if (confirmDeleteKey.value !== draft.key) {
    confirmDeleteKey.value = draft.key;
    setTimeout(() => {
      if (confirmDeleteKey.value === draft.key) {
        confirmDeleteKey.value = null;
      }
    }, 3000);
    return;
  }
  confirmDeleteKey.value = null;
  drafts.value = drafts.value.filter((item) => item !== draft);
  delete openMap[draft.key];
}

// ── 模型 ID 下拉候选(「获取模型列表」的结果,供填写时挑选,不直接落行) ──

/** 各厂商最近一次拉取到的模型 ID 列表(按厂商本地 key 存放) */
const fetchedModels = reactive<Record<string, string[]>>({});

/** 拉取厂商模型列表,作为模型 ID 输入框的下拉候选 */
async function fetchModels(draft: ProviderDraft) {
  if (fetchingKey.value) {
    return;
  }
  fetchingKey.value = draft.key;
  try {
    const list = await fetchAiModels(draft.baseUrl.trim(), draft.apiKey.trim(), draft.api);
    fetchedModels[draft.key] = list.filter((id) => id.trim());
    toast.success(t("settings.ai.fetchModelsSuccess", { count: list.length }));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    toast.error(t("settings.ai.fetchModelsFailed", { error: message }));
  } finally {
    fetchingKey.value = null;
  }
}

// ── 默认模型 ─────────────────────────────────────────────────────────

const modelGroups = computed<ModelSelectorGroup[]>(() =>
    drafts.value
      .filter((draft) => draft.id.trim())
      .map((draft) => ({
        providerId: draft.id.trim(),
        providerName: draft.name.trim() || draft.id.trim(),
        models: draft.models
          .filter((model) => model.id.trim())
          .map((model) => ({
            ...model.source,
            id: model.id.trim(),
            api: model.api || undefined,
            name: model.name.trim(),
            reasoning: true,
          })),
      })),
  ),
  defaultModelValue = computed(() =>
    defaultRef.value ? modelOptionValue(defaultRef.value.providerId, defaultRef.value.modelId) : "",
  );

function onDefaultModelChange(value: string) {
  defaultRef.value = parseModelOptionValue(value);
}

function isDefaultProvider(draft: ProviderDraft): boolean {
  const reference = defaultRef.value;
  return Boolean(
    reference &&
    reference.providerId === draft.id.trim() &&
    draft.models.some((model) => model.id.trim() === reference.modelId),
  );
}

// ── 自动保存 / 厂商连接测试 ─────────────────────────────────────────

function parseTokenCount(value: string): number {
  const parsed = Number.parseInt(value.trim(), 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

/**
 * 由三态草稿合成 compat:auto 不落字段(回退自动探测);
 * 保留 UI 未暴露的既有字段(thinkingFormat 等),全 auto 且无残留时返回 undefined。
 */
function buildCompat(model: ModelDraft): AiModelCompat | undefined {
  const compat: AiModelCompat = { ...model.source.compat },
    applyTri = (
      key: "supportsDeveloperRole" | "supportsReasoningEffort" | "supportsStore",
      state: CompatTriState,
    ) => {
      if (state === "auto") {
        delete compat[key];
      } else {
        compat[key] = state === "on";
      }
    };
  applyTri("supportsDeveloperRole", model.compat.supportsDeveloperRole);
  applyTri("supportsReasoningEffort", model.compat.supportsReasoningEffort);
  applyTri("supportsStore", model.compat.supportsStore);
  if (model.compat.maxTokensField === "auto") {
    delete compat.maxTokensField;
  } else {
    compat.maxTokensField = model.compat.maxTokensField;
  }
  return Object.keys(compat).length > 0 ? compat : undefined;
}

function buildProviders(): Record<string, AiProvider> | null {
  const providers: Record<string, AiProvider> = {};
  for (const draft of drafts.value) {
    const id = draft.id.trim();
    if (!id || !hasAiBaseUrlVersion(draft.baseUrl)) {
      return null;
    }
    if (providers[id]) {
      return null;
    }
    providers[id] = {
      name: draft.name.trim(),
      baseUrl: draft.baseUrl.trim().replace(/\/+$/, ""),
      apiKey: draft.apiKey.trim(),
      api: draft.api,
      headers: draft.source?.headers,
      models: draft.models
        .filter((model) => model.id.trim())
        .map((model) => ({
          ...model.source,
          id: model.id.trim(),
          api: model.api || undefined,
          name: model.name.trim(),
          reasoning: true,
          contextWindow: parseTokenCount(model.contextWindow),
          maxTokens: parseTokenCount(model.maxTokens),
          // undefined 时 JSON 序列化丢弃该键,配置回到全自动探测
          compat: buildCompat(model),
        })),
    };
  }
  return providers;
}

async function persistDraft(): Promise<boolean> {
  const providers = buildProviders();
  if (!providers) {
    return false;
  }
  const base = store.config;
  if (!base) {
    return false;
  }
  const snapshot = draftSnapshot();
  saving.value = true;
  try {
    await store.save({
      version: base.version,
      providers,
      defaultModel: defaultRef.value,
      chat: { ...chatPrefs.value },
      taskModels: { ...taskModels.value },
    });
    // 后端会归一化引用;只刷新 store,不重建正在输入的本地草稿。
    await store.reload();
    draftBaseline = snapshot;
    return true;
  } catch (error) {
    if (isAiConfigConflict(error)) {
      // store.save 失败时已回读最新配置与 hash;同步本地草稿与基线,停止本轮自动保存,
      // 不用旧草稿反复重试或覆盖 CLI/外部刚写入的新 provider。
      if (store.config) {
        applyConfigToDraft(store.config);
      }
      toast.warning(t("settings.ai.externalConfigConflict"));
      return false;
    }
    const message = error instanceof Error ? error.message : String(error);
    toast.error(message);
    return false;
  } finally {
    saving.value = false;
  }
}

/** 立即补存当前草稿;若已有保存进行中,等待后继续保存其间的新变更。 */
async function save(): Promise<boolean> {
  scheduleAutoSave.cancel();
  if (savePromise) {
    await savePromise;
    return save();
  }
  if (!initialized || loading.value || draftSnapshot() === draftBaseline) {
    return true;
  }
  const current = persistDraft();
  savePromise = current;
  const saved = await current;
  if (savePromise === current) {
    savePromise = null;
  }
  return saved;
}

async function testConnection(draft: ProviderDraft) {
  if (testingKey.value) {
    return;
  }
  testingKey.value = draft.key;
  try {
    // 测试当前厂商:默认模型属于它时沿用,否则由后端选取其首个模型。
    if (!(await save())) {
      return;
    }
    await testAiConnection(draft.id.trim());
    toast.success(t("settings.ai.testSuccess"));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    toast.error(t("settings.ai.testFailed", { error: message }));
  } finally {
    testingKey.value = null;
  }
}

onBeforeUnmount(() => {
  scheduleAutoSave.cancel();
  void save();
});

// AI 调用并发上限(1-5),点选即持久化
const CONCURRENCY_OPTIONS = [1, 2, 3, 4, 5];
</script>

<template>
  <section>
    <h2 data-setting="settings.ai.title" class="text-base font-semibold">
      {{ t("settings.ai.title") }}
    </h2>
    <div class="mt-4 flex flex-col gap-4">
      <!-- 默认模型 -->
      <div class="flex flex-col gap-1.5">
        <label data-setting="settings.ai.defaultModel" class="text-sm font-medium">{{
          t("settings.ai.defaultModel")
        }}</label>
        <ModelSelector
          :model-value="defaultModelValue"
          :groups="modelGroups"
          size="default"
          trigger-class="w-full justify-between"
          :placeholder="t('settings.ai.defaultModelPlaceholder')"
          :disabled="loading"
          @update:model-value="onDefaultModelChange"
        />
      </div>

      <details class="rounded-lg border p-3">
        <summary class="cursor-pointer text-sm font-medium">
          {{ t("settings.ai.moreModelSettings") }}
        </summary>
        <div class="mt-3 flex flex-col gap-3">
          <p class="text-muted-foreground text-xs">{{ t("settings.ai.taskModelHint") }}</p>
          <div v-for="purpose in modelPurposes" :key="purpose" class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t(`settings.ai.taskModel_${purpose}`) }}</label>
            <ModelSelector
              :model-value="
                taskModels[purpose]
                  ? modelOptionValue(taskModels[purpose]!.providerId, taskModels[purpose]!.modelId)
                  : 'follow'
              "
              :groups="modelGroups"
              :generic-option="{ value: 'follow', label: t('settings.ai.followDefaultModel') }"
              size="default"
              trigger-class="w-full justify-between"
              :disabled="loading"
              @update:model-value="taskModels[purpose] = parseModelOptionValue($event)"
            />
          </div>
        </div>
      </details>

      <!-- 厂商列表 -->
      <div class="flex flex-col gap-1.5">
        <div class="flex items-center justify-between">
          <label data-setting="settings.ai.providers" class="text-sm font-medium">{{
            t("settings.ai.providers")
          }}</label>
          <div class="flex items-center gap-1.5">
            <Button
              variant="outline"
              size="sm"
              class="h-7 gap-1"
              @click="ccSwitchDialogOpen = true"
            >
              <Import class="h-3.5 w-3.5" />
              {{ t("settings.ai.importCcSwitch") }}
            </Button>
            <Button variant="outline" size="sm" class="h-7 gap-1" @click="addDialogOpen = true">
              <Plus class="h-3.5 w-3.5" />
              {{ t("settings.ai.addProvider") }}
            </Button>
          </div>
        </div>

        <p v-if="!drafts.length" class="text-muted-foreground text-xs">
          {{ t("settings.ai.emptyProviders") }}
        </p>

        <div class="flex flex-col gap-2">
          <AiProviderCard
            v-for="draft in drafts"
            :key="draft.key"
            :draft="draft"
            :open="openMap[draft.key] ?? false"
            :confirm-delete="confirmDeleteKey === draft.key"
            :is-default="isDefaultProvider(draft)"
            :fetching-key="fetchingKey"
            :testing-key="testingKey"
            :fetched-model-ids="fetchedModels[draft.key] ?? []"
            @update:open="openMap[draft.key] = $event"
            @remove="removeProvider(draft)"
            @fetch-models="fetchModels(draft)"
            @test="testConnection(draft)"
          />
        </div>
      </div>

      <!-- 并发上限 -->
      <div class="flex flex-col gap-1.5">
        <label data-setting="settings.ai.concurrency" class="text-sm font-medium">{{
          t("settings.ai.concurrency")
        }}</label>
        <div class="flex gap-1.5">
          <button
            v-for="n in CONCURRENCY_OPTIONS"
            :key="n"
            type="button"
            class="h-8 w-8 rounded-md border text-sm transition-colors"
            :class="
              settings.aiConcurrency === n
                ? 'border-primary bg-primary/10 font-medium'
                : 'hover:bg-accent'
            "
            @click="settings.setAiConcurrency(n)"
          >
            {{ n }}
          </button>
        </div>
        <p class="text-muted-foreground text-xs">
          {{ t("settings.ai.concurrencyHint") }}
        </p>
      </div>
    </div>

    <!-- 添加厂商对话框:先选内置厂商(带入地址与预置模型)或自定义,再补 API Key -->
    <AiProviderAddDialog
      v-model:open="addDialogOpen"
      :catalog="builtinCatalog"
      :existing-ids="existingProviderIds"
      @add="onAddProvider"
    />

    <!-- 从 CC Switch 导入对话框:列出本机 ~/.cc-switch 中 OpenAI chat 兼容的供应商,勾选后并入草稿 -->
    <CcSwitchImportDialog v-model:open="ccSwitchDialogOpen" @import="onCcSwitchImport" />
  </section>
</template>
