import {
  NOTIFY_EVENTS,
  type NotifyChannel,
  type NotifyChannelInput,
  type NotifyChannelKind,
  type NotifyEvent,
} from "@/types";
import {
  defaultOptionsFor,
  isNotifyChannelKind,
  kindDescriptor,
  secretRequiredFor,
  webhookRequiredFor,
} from "@/lib/notifyChannels";

/**
 * 通知渠道的前端纯逻辑:webhook 校验、渠道校验、kind 切换、事件开关、编辑表单初值。
 * 校验规则与 Rust 侧 `commands::notify::validate_channel` 一一对应(见
 * `docs/notify-channels.md` 的「前后端校验对照」),前端先拦一次可省一次往返;
 * 服务端仍会校验,二者不可互相替代。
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
    case "hook_failure":
      return "notifyChannel.eventHookFailure";
    case "test":
      return "notifyChannel.logEventTest";
    default:
      return "notifyChannel.eventUnknown";
  }
}

// ── 渠道校验(与 Rust 侧规则一一对应) ─────────────────────────────────

/** select 类 options 缺失/取值非法时的错误 key(未列出的 key 用通用文案) */
const OPTION_ERROR_KEYS: Record<string, string> = {
  "wechat.provider": "notifyChannel.error.providerRequired",
  "qq.provider": "notifyChannel.error.providerRequired",
  "qq.targetType": "notifyChannel.error.targetTypeRequired",
  "telegram.chatId": "notifyChannel.error.chatIdRequired",
  "ntfy.topic": "notifyChannel.error.topicRequired",
  "gotify.server": "notifyChannel.error.serverRequired",
};

export interface NotifyValidationContext {
  /**
   * 编辑且**未切换渠道类型**时,后端已存有该 kind 的凭据(留空即保留)。
   * 切换 kind 后必须传 false:不同渠道的凭据互不相容,后端也不会继承旧凭据。
   */
  hasStoredSecret?: boolean;
}

/**
 * 校验渠道表单,返回 i18n key 或 null。
 *
 * 与后端一致的点:必填 webhook、必填 options、targetId 数字、WxPusher 至少一个 uid、
 * 必填凭据(考虑「留空=保留原密钥」)。
 */
export function validateChannel(
  input: NotifyChannelInput,
  context: NotifyValidationContext = {},
): string | null {
  if (!isNotifyChannelKind(input.kind)) {
    return "notifyChannel.error.kindUnknown";
  }
  const descriptor = kindDescriptor(input.kind);
  const options = input.options ?? {};

  if (webhookRequiredFor(input.kind, options) && !isValidWebhookUrl(input.webhookUrl)) {
    return "notifyChannel.webhookInvalid";
  }

  for (const field of descriptor.options) {
    const value = (options[field.key] ?? "").trim();
    const valid =
      field.type === "select"
        ? (field.choices ?? []).some((choice) => choice.value === value)
        : value.length > 0;
    if (field.required && !valid) {
      return (
        OPTION_ERROR_KEYS[`${input.kind}.${field.key}`] ?? "notifyChannel.error.optionRequired"
      );
    }
  }

  // 按 provider 收紧的规则(后端同样只在对应 provider 下要求)
  if (input.kind === "wechat" && options.provider === "wxpusher") {
    if (!(options.uids ?? "").trim()) {
      return "notifyChannel.error.uidsRequired";
    }
  }
  if (input.kind === "qq") {
    const targetId = (options.targetId ?? "").trim();
    if (options.provider === "onebot") {
      // 与 Rust 侧一致:先判 targetType,再判 targetId 必须是数字
      if (options.targetType !== "group" && options.targetType !== "private") {
        return "notifyChannel.error.targetTypeRequired";
      }
      if (!/^\d+$/.test(targetId)) {
        return "notifyChannel.error.targetIdRequired";
      }
    } else if (targetId && !/^\d+$/.test(targetId)) {
      return "notifyChannel.error.targetIdDigits";
    }
  }
  if (input.kind === "gotify" && !isValidWebhookUrl(options.server ?? "")) {
    return "notifyChannel.error.serverInvalid";
  }
  if (input.kind === "ntfy" && (options.server ?? "").trim()) {
    if (!isValidWebhookUrl(options.server ?? "")) {
      return "notifyChannel.error.serverInvalid";
    }
  }

  const secretRequired = secretRequiredFor(input.kind, options);
  const providesSecret =
    input.secret.trim().length > 0 || (Boolean(context.hasStoredSecret) && !input.clearSecret);
  if (secretRequired && !providesSecret) {
    return "notifyChannel.error.credentialRequired";
  }

  return null;
}

/** 对话框按描述符渲染 webhook 字段(固定端点的渠道不显示) */
export function needsWebhookField(kind: string, options: Record<string, string>): boolean {
  const descriptor = kindDescriptor(kind);
  if (descriptor.webhook === "unused") {
    return false;
  }
  if (descriptor.webhook === "provider") {
    return webhookRequiredFor(kind, options);
  }
  return true;
}

/** 该渠道是否有「已设置凭据」徽标 */
export function hasSecretField(kind: string): boolean {
  return kindDescriptor(kind).secret !== null;
}

/**
 * 切换渠道类型:保留 name / enabled / events / id,清空上一个 kind 专属的
 * options 与凭据(防止把 A 渠道的密钥存到 B 渠道),并写入新 kind 的 select 默认值。
 *
 * `clearSecret` 置 false:新 kind 本来就没有已存凭据,置 true 会让对话框禁用凭据输入框
 * (看起来像「不能填」)。旧凭据的丢弃由后端保证 —— kind 变化时不继承已存 secret。
 */
export function switchChannelKind(
  input: NotifyChannelInput,
  kind: NotifyChannelKind,
): NotifyChannelInput {
  if (input.kind === kind) {
    return input;
  }
  return {
    id: input.id,
    name: input.name,
    kind,
    // OneBot 是自建本地地址,QQ 手工填;其它 kind 切过来即空,避免残留旧地址
    webhookUrl: "",
    secret: "",
    clearSecret: false,
    options: defaultOptionsFor(kind),
    enabled: input.enabled,
    events: input.events,
  };
}

/**
 * 列表摘要行:webhook 类渠道打码展示地址,固定端点/中继类展示
 * provider + 目标(topic / chatId / targetId / server),没有可展示信息时给凭据末 4 位。
 */
export function channelSummary(
  channel: Pick<NotifyChannel, "kind" | "webhookUrl" | "options" | "secretSet" | "secretPreview">,
): string {
  const options = channel.options ?? {};
  if (webhookRequiredFor(channel.kind, options) || channel.webhookUrl.trim()) {
    return maskWebhookUrl(channel.webhookUrl);
  }
  const parts: string[] = [];
  if (options.provider) {
    parts.push(options.provider);
  }
  const target = options.targetId || options.chatId || options.topic;
  if (target) {
    parts.push(target);
  }
  if (options.uids) {
    const count = options.uids.split(",").filter(Boolean).length;
    parts.push(`${count} uid`);
  }
  if (options.server) {
    parts.push(options.server);
  }
  if (!parts.length && channel.secretSet) {
    return channel.secretPreview;
  }
  return parts.join(" · ");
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
    case "hook_failure":
      return "notifyChannel.eventHookFailureHint";
    default:
      return "notifyChannel.eventUnknown";
  }
}

/** 由已保存渠道构造编辑表单初值(凭据留空 = 保留,不回填明文) */
export function toChannelInput(channel: NotifyChannel): NotifyChannelInput {
  return {
    id: channel.id,
    name: channel.name,
    kind: channel.kind,
    webhookUrl: channel.webhookUrl,
    secret: "",
    clearSecret: false,
    options: { ...(channel.options ?? {}) },
    enabled: channel.enabled,
    events: NOTIFY_EVENTS.filter((item) => channel.events.includes(item)),
  };
}

/** 新建渠道的表单初值(默认飞书 + 订阅全部内容) */
export function createEmptyChannelInput(id: string): NotifyChannelInput {
  return {
    id,
    name: "",
    kind: "feishu",
    webhookUrl: "",
    secret: "",
    clearSecret: false,
    options: defaultOptionsFor("feishu"),
    enabled: true,
    events: [...NOTIFY_EVENTS],
  };
}
