import { onCliDataChanged } from "@/lib/cli-sync";
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import {
  emptyChatPrefs,
  getAiConfig,
  isChatThinkingLevel,
  saveAiConfig,
  type AiConfigFile,
  type AiModelDef,
  type AiModelRef,
  type AiProvider,
  type ChatThinkingLevel,
} from "@/lib/ai-config";

/** 厂商 + 模型的已解析视图(引用与两侧对象都有效) */
export interface ResolvedAiModel {
  reference: AiModelRef;
  provider: AiProvider;
  model: AiModelDef;
}

/**
 * AI 接入配置 store:厂商列表 + 默认模型 + 问答偏好。
 * 配置的唯一事实源是 ~/.repomeow/ai-config.json(Rust 侧每次调用热读),
 * 这里持有内存副本;setter 改副本后全量落盘,失败时回读并抛出。
 */
export const useAiConfigStore = defineStore("ai-config", () => {
  const config = ref<AiConfigFile | null>(null),
    loaded = ref(false),
    /** 当前内存副本对应的 ai-config.json 规范化 hash(乐观并发保存用) */
    configHash = ref<string | null>(null);
  let loadSequence = 0;

  function applySnapshot(fresh: AiConfigFile & { configHash?: string }): AiConfigFile {
    const { configHash: hash, ...rest } = fresh;
    config.value = rest as AiConfigFile;
    configHash.value = typeof hash === "string" ? hash : null;
    return config.value;
  }

  /** 读取配置(已加载时复用内存副本;force 重新拉取) */
  async function ensureLoaded(force = false): Promise<AiConfigFile> {
    if (config.value && !force) {
      return config.value;
    }
    return reload();
  }

  onCliDataChanged(["ai"], () => reload());

  async function reload(): Promise<AiConfigFile> {
    const sequence = ++loadSequence,
      fresh = await getAiConfig();
    if (sequence !== loadSequence) {
      return config.value ?? applySnapshot(fresh);
    }
    return applySnapshot(fresh);
  }

  async function save(next: AiConfigFile): Promise<void> {
    try {
      // 带 expectedHash 条件写:若 CLI/其他进程已改过配置,后端报 ai_config_conflict 不覆盖
      configHash.value = await saveAiConfig(next, configHash.value);
      config.value = next;
    } catch (error) {
      // 落盘失败(含冲突):回读后端真实状态与最新 hash,避免内存副本与文件漂移
      await reload().catch(() => {});
      throw error;
    }
  }

  // ── 引用解析(对齐 Rust resolve_chat_prefs 的回退语义) ──────────────

  function resolveRef(c: AiConfigFile, reference: AiModelRef | null): ResolvedAiModel | null {
    if (!reference) {
      return null;
    }
    const provider = c.providers[reference.providerId],
      model = provider?.models.find((m) => m.id === reference.modelId);
    if (!provider || !model) {
      return null;
    }
    return { reference, provider, model };
  }

  /** 问答当前生效的模型(chat 引用失效时回退 defaultModel) */
  const chatModel = computed<ResolvedAiModel | null>(() => {
      const c = config.value;
      if (!c) {
        return null;
      }
      const chatRefValid =
          c.chat.providerId != null &&
          c.chat.modelId != null &&
          Boolean(c.providers[c.chat.providerId]?.models.some((m) => m.id === c.chat.modelId)),
        reference: AiModelRef | null = chatRefValid
          ? { providerId: c.chat.providerId as string, modelId: c.chat.modelId as string }
          : c.defaultModel;
      return resolveRef(c, reference);
    }),
    /** 默认模型(commit/报告/Wiki/测试连接使用) */
    defaultModel = computed<ResolvedAiModel | null>(() => {
      const c = config.value;
      return c ? resolveRef(c, c.defaultModel) : null;
    }),
    /** 问答面板可用性:模型有效且厂商 baseUrl/apiKey 齐备 */
    chatReady = computed(() =>
      Boolean(chatModel.value?.provider.baseUrl && chatModel.value?.provider.apiKey),
    ),
    /** 默认模型可用性(报告等场景的前置校验) */
    defaultReady = computed(() =>
      Boolean(defaultModel.value?.provider.baseUrl && defaultModel.value?.provider.apiKey),
    ),
    reportReady = computed(() => {
      const c = config.value;
      if (!c) {
        return false;
      }
      const resolved = resolveRef(c, c.taskModels?.report ?? null) ?? resolveRef(c, c.defaultModel);
      return Boolean(resolved?.provider.baseUrl && resolved?.provider.apiKey);
    }),
    /** chat 模型的选择器复合值 "providerId/modelId" */
    chatModelValue = computed(() =>
      chatModel.value
        ? `${chatModel.value.reference.providerId}/${chatModel.value.reference.modelId}`
        : "",
    ),
    /** 当前问答思考强度(chat 偏好;非法值回退 medium) */
    chatThinking = computed<ChatThinkingLevel>(() => {
      const value = config.value?.chat.thinking;
      return isChatThinkingLevel(value) ? value : "medium";
    });

  async function updateChat(patch: {
    providerId?: string | null;
    modelId?: string | null;
    thinking?: ChatThinkingLevel;
  }): Promise<void> {
    const current = await ensureLoaded(),
      chat = { ...emptyChatPrefs(), ...current.chat, ...patch };
    await save({ ...current, chat });
  }

  /** 切换问答模型(选择器复合值 "providerId/modelId" → 拆分引用) */
  async function setChatModelValue(value: string): Promise<void> {
    const separator = value.indexOf("/");
    if (separator <= 0 || separator === value.length - 1) {
      return;
    }
    await updateChat({
      providerId: value.slice(0, separator),
      modelId: value.slice(separator + 1),
    });
  }

  async function setChatThinking(level: ChatThinkingLevel): Promise<void> {
    if (!isChatThinkingLevel(level)) {
      return;
    }
    await updateChat({ thinking: level });
  }

  return {
    config,
    loaded,
    ensureLoaded,
    reload,
    save,
    chatModel,
    defaultModel,
    chatReady,
    defaultReady,
    reportReady,
    chatModelValue,
    chatThinking,
    updateChat,
    setChatModelValue,
    setChatThinking,
  };
});
