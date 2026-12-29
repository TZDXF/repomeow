import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { onCliDataChanged } from "@/lib/cli-sync";
import { cmd } from "@/lib/tauri";
import { hasEvents, validateChannel } from "@/lib/notify";
import type { NotifyChannel, NotifyChannelInput, NotifyLogItem } from "@/types";

/**
 * 通知渠道的数据层:渠道列表/发送记录的加载、整表保存、启停、删除与测试发送。
 * 密钥语义由后端决定(留空 = 保留),这里只负责表单校验与错误提示。
 */
export function useNotifyChannels() {
  const { t } = useI18n(),
    channels = ref<NotifyChannel[]>([]),
    logs = ref<NotifyLogItem[]>([]),
    loading = ref(false),
    /** 最近一次 load 是否失败:失败时列表仍是空的,不能显示成「暂无渠道」 */
    loadFailed = ref(false),
    /** 正在测试发送的渠道 id */
    testingIds = ref<string[]>([]);

  let loadSequence = 0;
  async function load() {
    const sequence = ++loadSequence;
    loading.value = true;
    try {
      const [channelItems, logItems] = await Promise.all([
        cmd<NotifyChannel[]>("list_notify_channels"),
        cmd<NotifyLogItem[]>("list_notify_log", { limit: 10 }),
      ]);
      if (sequence !== loadSequence) {
        return;
      }
      channels.value = channelItems;
      logs.value = logItems;
      loadFailed.value = false;
    } catch (e) {
      // 只让最后一次请求的失败影响失败态:过期的请求可能在新请求成功后才 reject
      if (sequence === loadSequence) {
        loadFailed.value = true;
      }
      // 带上后端原始错误(如迁移缺列的 `no such column: options`):
      // 只有「通知渠道加载失败」一句话时,用户和排障都无法定位。
      toast.error(t("notifyChannel.loadFailed"), { description: errorText(e) });
    } finally {
      if (sequence === loadSequence) {
        loading.value = false;
      }
    }
  }

  /** 校验表单:按 kind 校验必须项,且至少订阅一类内容(规则与 Rust 侧一一对应) */
  function validate(input: NotifyChannelInput): string | null {
    const stored = channels.value.find((channel) => channel.id === input.id);
    const errorKey = validateChannel(input, {
      // 整表保存时留空凭据 = 保留已存凭据(仅当未切换渠道类型时成立)
      hasStoredSecret: Boolean(stored?.secretSet) && stored?.kind === input.kind,
    });
    if (errorKey) {
      return t(errorKey);
    }
    if (!hasEvents(input.events)) {
      return t("notifyChannel.eventsRequired");
    }
    return null;
  }

  async function saveAll(items: NotifyChannelInput[]) {
    for (const item of items) {
      const error = validate(item);
      if (error) {
        toast.error(error);
        return false;
      }
    }
    try {
      channels.value = await cmd<NotifyChannel[]>("save_notify_channels", { channels: items });
      return true;
    } catch (e) {
      toast.error(t("notifyChannel.saveFailed"), { description: errorText(e) });
      return false;
    }
  }

  /** 新建/编辑提交:按 id 覆盖或追加后整表保存 */
  async function upsert(input: NotifyChannelInput) {
    const exists = channels.value.some((channel) => channel.id === input.id),
      inputs = channels.value.map((channel) =>
        channel.id === input.id ? input : toInput(channel),
      );
    if (!exists) {
      inputs.push(input);
    }
    return saveAll(inputs);
  }

  async function toggle(channel: NotifyChannel) {
    const inputs = channels.value.map((item) =>
      item.id === channel.id ? { ...toInput(item), enabled: !item.enabled } : toInput(item),
    );
    await saveAll(inputs);
  }

  async function remove(id: string) {
    const inputs = channels.value.filter((channel) => channel.id !== id).map(toInput);
    if (await saveAll(inputs)) {
      toast.success(t("notifyChannel.deleted"));
    }
  }

  /** 测试发送:失败由后端返回的错误文案带出(已脱敏) */
  async function test(id: string) {
    if (testingIds.value.includes(id)) {
      return;
    }
    testingIds.value = [...testingIds.value, id];
    try {
      await cmd("test_notify_channel", { id });
      toast.success(t("notifyChannel.testSuccess"));
    } catch (e) {
      toast.error(t("notifyChannel.testFailed", { error: errorText(e) }));
    } finally {
      testingIds.value = testingIds.value.filter((item) => item !== id);
      await load();
    }
  }

  onCliDataChanged(["notify"], load);

  return { channels, logs, loading, loadFailed, testingIds, load, upsert, toggle, remove, test };
}

/** 渠道 → 保存入参(密钥留空表示保留) */
function toInput(channel: NotifyChannel): NotifyChannelInput {
  return {
    id: channel.id,
    name: channel.name,
    kind: channel.kind,
    webhookUrl: channel.webhookUrl,
    secret: "",
    clearSecret: false,
    options: { ...(channel.options ?? {}) },
    enabled: channel.enabled,
    events: channel.events,
  };
}

function errorText(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}
