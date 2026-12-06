import { NOTIFY_KIND_IDS, type NotifyChannelKind, type NotifyChannelOptions } from "@/types";

/**
 * 渠道描述符:每种 kind 的「表单字段、必填规则、展示文案」的唯一来源。
 * 对话框、校验、列表徽标与摘要行全部从这里生成,不要在多个组件里各写一份 kind 分支。
 *
 * 规则与 Rust 侧 `commands::notify::validate_channel` 一一对应:
 * 后端仍会独立校验(前端只省一次往返),两边改动必须同步。
 */

/** webhook 字段的填写要求 */
export type NotifyWebhookMode =
  /** 用户必须填自己的 webhook 地址 */
  | "required"
  /** 固定端点,用户填了也会被后端归一为空串 */
  | "unused"
  /** 由某个 option(目前只有 qq 的 provider)决定是否需要地址 */
  | "provider";

/** 一个 options 字段(i18n key 由描述符给出) */
export interface NotifyKindOptionField {
  key: string;
  labelKey: string;
  placeholderKey?: string;
  hintKey?: string;
  required: boolean;
  type: "text" | "select" | "number";
  /** type = "select" 时的选项 */
  choices?: { value: string; labelKey: string }[];
  defaultValue?: string;
}

/** 凭据字段;`secret: null` 表示该渠道没有凭据语义 */
export interface NotifyKindSecretField {
  labelKey: string;
  hintKey: string;
  placeholderKey: string;
  /** 是否必填 */
  required: boolean;
  /**
   * 仅在 `options.provider` 等于该值时必填(QQ:OneBot 的 access token 可选,
   * Qmsg酱必须填 key)。设置后覆盖 `required`。
   */
  requiredProviderValue?: string;
}

export interface NotifyKindDescriptor {
  kind: NotifyChannelKind;
  /** 渠道中文/英文名 */
  labelKey: string;
  /** 获取方式与限制说明(微信/QQ 会写明经过第三方) */
  hintKey: string;
  webhook: NotifyWebhookMode;
  /** webhook === "provider" 时:provider 取该值需要用户填地址 */
  webhookProviderValue?: string;
  webhookPlaceholderKey?: string;
  secret: NotifyKindSecretField | null;
  options: NotifyKindOptionField[];
}

/** 微信中继的 provider 选项(值必须与 Rust 侧一致) */
const WECHAT_PROVIDER_CHOICES = [
  { value: "serverchan", labelKey: "notifyChannel.choices.serverchan" },
  { value: "pushplus", labelKey: "notifyChannel.choices.pushplus" },
  { value: "wxpusher", labelKey: "notifyChannel.choices.wxpusher" },
];

/** QQ 接入方式的选项 */
const QQ_PROVIDER_CHOICES = [
  { value: "onebot", labelKey: "notifyChannel.choices.onebot" },
  { value: "qmsg", labelKey: "notifyChannel.choices.qmsg" },
];

export const NOTIFY_KIND_DESCRIPTORS: NotifyKindDescriptor[] = [
  {
    kind: "feishu",
    labelKey: "notifyChannel.kindNames.feishu",
    hintKey: "notifyChannel.kindHints.feishu",
    webhook: "required",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.feishu",
    secret: {
      labelKey: "notifyChannel.secret.feishu.label",
      hintKey: "notifyChannel.secret.feishu.hint",
      placeholderKey: "notifyChannel.secret.feishu.placeholder",
      required: false,
    },
    options: [],
  },
  {
    kind: "wecom",
    labelKey: "notifyChannel.kindNames.wecom",
    hintKey: "notifyChannel.kindHints.wecom",
    webhook: "required",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.wecom",
    secret: null,
    options: [],
  },
  {
    kind: "dingtalk",
    labelKey: "notifyChannel.kindNames.dingtalk",
    hintKey: "notifyChannel.kindHints.dingtalk",
    webhook: "required",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.dingtalk",
    secret: {
      labelKey: "notifyChannel.secret.dingtalk.label",
      hintKey: "notifyChannel.secret.dingtalk.hint",
      placeholderKey: "notifyChannel.secret.dingtalk.placeholder",
      required: false,
    },
    options: [],
  },
  {
    kind: "wechat",
    labelKey: "notifyChannel.kindNames.wechat",
    hintKey: "notifyChannel.kindHints.wechat",
    webhook: "unused",
    secret: {
      labelKey: "notifyChannel.secret.wechat.label",
      hintKey: "notifyChannel.secret.wechat.hint",
      placeholderKey: "notifyChannel.secret.wechat.placeholder",
      required: true,
    },
    options: [
      {
        key: "provider",
        labelKey: "notifyChannel.option.wechat.provider",
        hintKey: "notifyChannel.optionHints.wechat.provider",
        required: true,
        type: "select",
        choices: WECHAT_PROVIDER_CHOICES,
        defaultValue: "serverchan",
      },
      {
        key: "uids",
        labelKey: "notifyChannel.option.wechat.uids",
        placeholderKey: "notifyChannel.optionPlaceholders.wechat.uids",
        hintKey: "notifyChannel.optionHints.wechat.uids",
        // 仅 WxPusher 需要;必填判定在 validateChannel 里按 provider 收紧
        required: false,
        type: "text",
      },
    ],
  },
  {
    kind: "qq",
    labelKey: "notifyChannel.kindNames.qq",
    hintKey: "notifyChannel.kindHints.qq",
    webhook: "provider",
    webhookProviderValue: "onebot",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.qq",
    secret: {
      labelKey: "notifyChannel.secret.qq.label",
      hintKey: "notifyChannel.secret.qq.hint",
      placeholderKey: "notifyChannel.secret.qq.placeholder",
      required: false,
      requiredProviderValue: "qmsg",
    },
    options: [
      {
        key: "provider",
        labelKey: "notifyChannel.option.qq.provider",
        hintKey: "notifyChannel.optionHints.qq.provider",
        required: true,
        type: "select",
        choices: QQ_PROVIDER_CHOICES,
        defaultValue: "onebot",
      },
      {
        key: "targetType",
        labelKey: "notifyChannel.option.qq.targetType",
        hintKey: "notifyChannel.optionHints.qq.targetType",
        // 仅 OneBot 需要
        required: false,
        type: "select",
        choices: [
          { value: "group", labelKey: "notifyChannel.choices.group" },
          { value: "private", labelKey: "notifyChannel.choices.private" },
        ],
        defaultValue: "group",
      },
      {
        key: "targetId",
        labelKey: "notifyChannel.option.qq.targetId",
        placeholderKey: "notifyChannel.optionPlaceholders.qq.targetId",
        hintKey: "notifyChannel.optionHints.qq.targetId",
        required: false,
        type: "text",
      },
    ],
  },
  {
    kind: "telegram",
    labelKey: "notifyChannel.kindNames.telegram",
    hintKey: "notifyChannel.kindHints.telegram",
    webhook: "unused",
    secret: {
      labelKey: "notifyChannel.secret.telegram.label",
      hintKey: "notifyChannel.secret.telegram.hint",
      placeholderKey: "notifyChannel.secret.telegram.placeholder",
      required: true,
    },
    options: [
      {
        key: "chatId",
        labelKey: "notifyChannel.option.telegram.chatId",
        placeholderKey: "notifyChannel.optionPlaceholders.telegram.chatId",
        hintKey: "notifyChannel.optionHints.telegram.chatId",
        required: true,
        type: "text",
      },
    ],
  },
  {
    kind: "slack",
    labelKey: "notifyChannel.kindNames.slack",
    hintKey: "notifyChannel.kindHints.slack",
    webhook: "required",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.slack",
    secret: null,
    options: [],
  },
  {
    kind: "discord",
    labelKey: "notifyChannel.kindNames.discord",
    hintKey: "notifyChannel.kindHints.discord",
    webhook: "required",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.discord",
    secret: null,
    options: [],
  },
  {
    kind: "bark",
    labelKey: "notifyChannel.kindNames.bark",
    hintKey: "notifyChannel.kindHints.bark",
    webhook: "unused",
    secret: {
      labelKey: "notifyChannel.secret.bark.label",
      hintKey: "notifyChannel.secret.bark.hint",
      placeholderKey: "notifyChannel.secret.bark.placeholder",
      required: true,
    },
    options: [],
  },
  {
    kind: "ntfy",
    labelKey: "notifyChannel.kindNames.ntfy",
    hintKey: "notifyChannel.kindHints.ntfy",
    webhook: "unused",
    secret: null,
    options: [
      {
        key: "topic",
        labelKey: "notifyChannel.option.ntfy.topic",
        placeholderKey: "notifyChannel.optionPlaceholders.ntfy.topic",
        hintKey: "notifyChannel.optionHints.ntfy.topic",
        required: true,
        type: "text",
      },
      {
        key: "server",
        labelKey: "notifyChannel.option.ntfy.server",
        placeholderKey: "notifyChannel.optionPlaceholders.ntfy.server",
        hintKey: "notifyChannel.optionHints.ntfy.server",
        required: false,
        type: "text",
      },
    ],
  },
  {
    kind: "gotify",
    labelKey: "notifyChannel.kindNames.gotify",
    hintKey: "notifyChannel.kindHints.gotify",
    webhook: "unused",
    secret: {
      labelKey: "notifyChannel.secret.gotify.label",
      hintKey: "notifyChannel.secret.gotify.hint",
      placeholderKey: "notifyChannel.secret.gotify.placeholder",
      required: true,
    },
    options: [
      {
        key: "server",
        labelKey: "notifyChannel.option.gotify.server",
        placeholderKey: "notifyChannel.optionPlaceholders.gotify.server",
        hintKey: "notifyChannel.optionHints.gotify.server",
        required: true,
        type: "text",
      },
    ],
  },
  {
    kind: "generic",
    labelKey: "notifyChannel.kindNames.generic",
    hintKey: "notifyChannel.kindHints.generic",
    webhook: "required",
    webhookPlaceholderKey: "notifyChannel.webhookPlaceholder.generic",
    secret: {
      labelKey: "notifyChannel.secret.generic.label",
      hintKey: "notifyChannel.secret.generic.hint",
      placeholderKey: "notifyChannel.secret.generic.placeholder",
      required: false,
    },
    options: [],
  },
];

/** 未知 kind 的兜底(旧库数据或手工改库时仍能渲染,不崩) */
const FALLBACK_DESCRIPTOR: NotifyKindDescriptor = {
  kind: "feishu",
  labelKey: "notifyChannel.kindUnknown",
  hintKey: "notifyChannel.kindUnknownHint",
  webhook: "unused",
  secret: null,
  options: [],
};

/** 取描述符;未知 kind 回退到飞书描述符但用「未知渠道」文案 */
export function kindDescriptor(kind: string): NotifyKindDescriptor {
  const found = NOTIFY_KIND_DESCRIPTORS.find((item) => item.kind === kind);
  if (found) {
    return found;
  }
  return {
    ...FALLBACK_DESCRIPTOR,
    kind: kind as NotifyChannelKind,
  };
}

/** 该 kind 的 options 白名单 key(与 Rust 侧 `option_keys` 一致) */
export function optionKeysFor(kind: string): string[] {
  return kindDescriptor(kind).options.map((field) => field.key);
}

/** 新选 kind 时的默认 options(切换 kind 用;只填 select 的默认值) */
export function defaultOptionsFor(kind: string): NotifyChannelOptions {
  const options: NotifyChannelOptions = {};
  for (const field of kindDescriptor(kind).options) {
    if (field.type === "select" && field.defaultValue) {
      options[field.key] = field.defaultValue;
    }
  }
  return options;
}

/** 该 kind 是否必须由用户填 webhook 地址 */
export function webhookRequiredFor(kind: string, options: NotifyChannelOptions): boolean {
  const descriptor = kindDescriptor(kind);
  if (descriptor.webhook === "required") {
    return true;
  }
  if (descriptor.webhook === "provider") {
    return options.provider === descriptor.webhookProviderValue;
  }
  return false;
}

/** 凭据是否必填(QQ 的 OneBot 允许不填 access token) */
export function secretRequiredFor(kind: string, options: NotifyChannelOptions): boolean {
  const secret = kindDescriptor(kind).secret;
  if (!secret) {
    return false;
  }
  if (secret.requiredProviderValue) {
    return options.provider === secret.requiredProviderValue;
  }
  return secret.required;
}

/** 全部 kind 的联合类型守卫(接线/测试用) */
export function isNotifyChannelKind(value: string): value is NotifyChannelKind {
  return (NOTIFY_KIND_IDS as readonly string[]).includes(value);
}
