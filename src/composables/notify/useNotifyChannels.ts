import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { onCliDataChanged } from "@/lib/cli-sync";
import { cmd } from "@/lib/tauri";
import { hasEvents, validateChannel } from "@/lib/notify";
import type { NotifyChannel, NotifyChannelInput, NotifyLogItem } from "@/types";

/**
 * 通知渠道的数据层:渠道列表/发送记录的加载、单渠道增量保存、启停、删除与测试发送。
 * 写操作走后端按 id 增量接口(绝不整表覆盖),避免删掉内存尚未回读的 CLI 新增渠道。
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

  function reportSaveError(e: unknown) {
    toast.error(t("notifyChannel.saveFailed"), { description: errorText(e) });
  }

  /** 新建/编辑提交:按 id 增量 upsert,后端不删除其它渠道 */
  async function upsert(input: NotifyChannelInput): Promise<boolean> {
    const error = validate(input);
    if (error) {
      toast.error(error);
      return false;
    }
    try {
      channels.value = await cmd<NotifyChannel[]>("upsert_notify_channel", { channel: input });
      return true;
    } catch (e) {
      reportSaveError(e);
      return false;
    }
  }

  /** 启停切换:只提交目标 id 与 enabled,后端事务内读取当前行合并其余字段 */
  async function toggle(channel: NotifyChannel): Promise<boolean> {
    try {
      channels.value = await cmd<NotifyChannel[]>("patch_notify_channel", {
        id: channel.id,
        enabled: !channel.enabled,
        events: null,
      });
      return true;
    } catch (e) {
      reportSaveError(e);
      return false;
    }
  }

  /** 删除单个渠道:后端按 id DELETE,绝不碰并发新增的其它渠道 */
  async function remove(id: string): Promise<boolean> {
    try {
      channels.value = await cmd<NotifyChannel[]>("delete_notify_channel_by_id", { id });
      toast.success(t("notifyChannel.deleted"));
      return true;
    } catch (e) {
      reportSaveError(e);
      return false;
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

function errorText(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}
