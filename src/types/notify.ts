/** 通知渠道类型:12 种,与 Rust 侧 `commands::notify::ChannelKind` 一一对应 */
export const NOTIFY_KIND_IDS = [
  "feishu",
  "wecom",
  "dingtalk",
  "wechat",
  "qq",
  "telegram",
  "slack",
  "discord",
  "bark",
  "ntfy",
  "gotify",
  "generic",
] as const;
export type NotifyChannelKind = (typeof NOTIFY_KIND_IDS)[number];

/** 非敏感渠道配置(provider / targetId / topic / server / chatId 等) */
export type NotifyChannelOptions = Record<string, string>;

/**
 * 推送内容来源:项目代码更新(仅跟踪更新拉取) / Wiki 自动更新 / 应用新版本 / 日报周报
 * 顺序必须与后端 `normalize_events` 的白名单一致,否则保存后回显会跳序。
 */
export const NOTIFY_EVENTS = [
  "git_update",
  "wiki_update",
  "app_update",
  "report",
  "hook_failure",
] as const;
export type NotifyEvent = (typeof NOTIFY_EVENTS)[number];

/**
 * 通知渠道(设置页视图)。
 * 密钥与 webhook 都是凭据:后端只回显「是否已设置」与末 4 位预览,不回传明文。
 */
export interface NotifyChannel {
  id: string;
  name: string;
  kind: NotifyChannelKind;
  webhookUrl: string;
  /** 是否已保存凭据 */
  secretSet: boolean;
  /** 凭据脱敏预览(形如 ****abcd) */
  secretPreview: string;
  options: NotifyChannelOptions;
  enabled: boolean;
  events: NotifyEvent[];
  createdAt: number;
  updatedAt: number;
}

/** 保存渠道的入参:secret 留空表示保留原凭据,clearSecret 显式清除 */
export interface NotifyChannelInput {
  id: string;
  name: string;
  kind: NotifyChannelKind;
  webhookUrl: string;
  secret: string;
  clearSecret: boolean;
  options: NotifyChannelOptions;
  enabled: boolean;
  events: NotifyEvent[];
}

/** 投递结果(测试发送与投递记录共用) */
export interface NotifySendResult {
  ok: boolean;
  httpStatus: number | null;
  /** 排障详情(已脱敏) */
  detail: string;
}

/** 最近一次投递记录 */
export interface NotifyLogItem {
  id: number;
  channelId: string;
  channelName: string;
  /** git_update / wiki_update / app_update / report / test */
  event: string;
  ok: boolean;
  httpStatus: number | null;
  detail: string;
  createdAt: number;
}
