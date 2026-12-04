import {
  NOTIFY_EVENTS,
  type NotifyChannel,
  type NotifyChannelInput,
  type NotifyEvent,
} from "@/types";

/**
 * 通知渠道的前端纯逻辑:webhook 校验、事件开关、编辑表单初值。
 * 校验规则与 Rust 侧 `validate_webhook_url` 保持一致(只接受 http(s) 且有 host),
 * 前端先拦一次可省一次往返;服务端仍会校验,二者不可互相替代。
 */
export function isValidWebhookUrl(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed || /\s/.test(trimmed)) {
    return false;
  }
  const rest = stripScheme(trimmed);
  if (rest == null) {
    return false;
  }
  const end = rest.search(/[/?#]/);
  return (end === -1 ? rest : rest.slice(0, end)).length > 0;
}

/** 是否形如飞书自定义机器人地址(仅用于提示,不做强制) */
export function isFeishuWebhook(value: string): boolean {
  return value.trim().toLowerCase().startsWith("https://open.feishu.cn/open-apis/bot/v2/hook/");
}

/** webhook 地址脱敏展示:保留 scheme+host 与末 4 位,中间打码 */
export function maskWebhookUrl(value: string): string {
  const trimmed = value.trim();
  const rest = stripScheme(trimmed);
  if (rest == null) {
    return trimmed ? "****" : "";
  }
  const end = rest.search(/[/?#]/);
  const origin = end === -1 ? rest : rest.slice(0, end);
  const prefix = trimmed.slice(0, trimmed.length - rest.length);
  const tail = trimmed.slice(-4);
  return `${prefix}${origin}${end === -1 ? "" : "/…"}${tail ? `…${tail}` : ""}`;
}

/** 去掉 http(s):// 前缀;非 http(s) 返回 null(不做大小写折叠以外的猜测) */
function stripScheme(value: string): string | null {
  const lower = value.toLowerCase();
  for (const scheme of ["https://", "http://"]) {
    if (lower.startsWith(scheme)) {
      return value.slice(scheme.length);
    }
  }
  return null;
}

/** 事件勾选状态切换(保持 NOTIFY_EVENTS 的稳定顺序) */
export function toggleEvent(
  events: NotifyEvent[],
  event: NotifyEvent,
  checked: boolean,
): NotifyEvent[] {
  return NOTIFY_EVENTS.filter((item) =>
    item === event ? checked : events.includes(item),
  ) as NotifyEvent[];
}

/** 是否至少勾选了一项推送内容(空订阅等于渠道静默,表单按无效拦下) */
export function hasEvents(events: readonly NotifyEvent[]): boolean {
  return NOTIFY_EVENTS.some((item) => events.includes(item));
}

/** 事件的中文/英文文案 key(设置页列表与投递记录复用) */
export function eventLabelKey(event: string): string {
  switch (event) {
    case "git_update":
      return "notifyChannel.eventGitUpdate";
    case "wiki_update":
      return "notifyChannel.eventWikiUpdate";
    case "app_update":
      return "notifyChannel.eventAppUpdate";
    case "report":
      return "notifyChannel.eventReport";
    case "test":
      return "notifyChannel.logEventTest";
    default:
      return "notifyChannel.eventUnknown";
  }
}

/** 事件的中英提示文案 key(设置页勾选卡片用;与 `eventLabelKey` 同源,避免手抄) */
export function eventHintKey(event: NotifyEvent): string {
  switch (event) {
    case "git_update":
      return "notifyChannel.eventGitUpdateHint";
    case "wiki_update":
      return "notifyChannel.eventWikiUpdateHint";
    case "app_update":
      return "notifyChannel.eventAppUpdateHint";
    case "report":
      return "notifyChannel.eventReportHint";
    default:
      return "notifyChannel.eventUnknown";
  }
}

/** 由已保存渠道构造编辑表单初值(密钥留空 = 保留,不回填明文) */
export function toChannelInput(channel: NotifyChannel): NotifyChannelInput {
  return {
    id: channel.id,
    name: channel.name,
    kind: channel.kind,
    webhookUrl: channel.webhookUrl,
    secret: "",
    clearSecret: false,
    enabled: channel.enabled,
    events: NOTIFY_EVENTS.filter((item) => channel.events.includes(item)),
  };
}

/** 新建渠道的表单初值(默认订阅全部内容) */
export function createEmptyChannelInput(id: string): NotifyChannelInput {
  return {
    id,
    name: "",
    kind: "feishu",
    webhookUrl: "",
    secret: "",
    clearSecret: false,
    enabled: true,
    events: [...NOTIFY_EVENTS],
  };
}
