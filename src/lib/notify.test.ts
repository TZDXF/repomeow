import { describe, expect, it } from "vitest";
import zhCN from "@/i18n/locales/zh-CN";
import enUS from "@/i18n/locales/en-US";
import {
  NOTIFY_KIND_DESCRIPTORS,
  defaultOptionsFor,
  isNotifyChannelKind,
  kindDescriptor,
  optionKeysFor,
  secretRequiredFor,
  webhookRequiredFor,
} from "@/lib/notifyChannels";
import {
  channelSummary,
  createEmptyChannelInput,
  eventHintKey,
  eventLabelKey,
  hasEvents,
  hasSecretField,
  isFeishuWebhook,
  isValidWebhookUrl,
  maskWebhookUrl,
  needsWebhookField,
  switchChannelKind,
  toChannelInput,
  toggleEvent,
  validateChannel,
} from "@/lib/notify";
import {
  NOTIFY_KIND_IDS,
  NOTIFY_EVENTS,
  type NotifyChannel,
  type NotifyChannelInput,
} from "@/types";

const channel: NotifyChannel = {
  id: "c1",
  name: "研发群",
  kind: "feishu",
  webhookUrl: "https://open.feishu.cn/open-apis/bot/v2/hook/token-1234",
  secretSet: true,
  secretPreview: "****1234",
  options: {},
  enabled: true,
  events: ["report", "git_update"],
  createdAt: 1,
  updatedAt: 2,
};

/** 由描述符构造该 kind 的最小合法输入(与后端单测的 minimal_config 对应) */
function minimalInput(kind: NotifyChannelInput["kind"]): NotifyChannelInput {
  const base = createEmptyChannelInput("c-test");
  const input: NotifyChannelInput = {
    ...base,
    kind,
    options: defaultOptionsFor(kind),
  };
  switch (kind) {
    case "feishu":
      return { ...input, webhookUrl: "https://open.feishu.cn/open-apis/bot/v2/hook/abc" };
    case "wecom":
      return {
        ...input,
        webhookUrl: "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc",
      };
    case "dingtalk":
      return {
        ...input,
        webhookUrl: "https://oapi.dingtalk.com/robot/send?access_token=abc",
      };
    case "wechat": {
      const options = { ...input.options, provider: "pushplus" };
      return { ...input, options, secret: "pushplus-token-1234" };
    }
    case "qq": {
      const options = {
        ...input.options,
        provider: "onebot",
        targetType: "group",
        targetId: "123456",
      };
      return { ...input, options, webhookUrl: "http://127.0.0.1:3000" };
    }
    case "telegram":
      return {
        ...input,
        options: { ...input.options, chatId: "@repomeow" },
        secret: "12345:bot-token",
      };
    case "slack":
      return { ...input, webhookUrl: "https://hooks.slack.com/services/T000/B000/xxx" };
    case "discord":
      return { ...input, webhookUrl: "https://discord.com/api/webhooks/1/token-abc" };
    case "bark":
      return { ...input, secret: "device-key-1234" };
    case "ntfy":
      return { ...input, options: { ...input.options, topic: "repomeow" } };
    case "gotify":
      return {
        ...input,
        options: { ...input.options, server: "https://gotify.example.com" },
        secret: "gotify-token-1234",
      };
    case "generic":
      return { ...input, webhookUrl: "https://example.com/hook" };
  }
}

/** 取文案树里的字符串(点路径) */
function lookupAt(messages: unknown, path: string): unknown {
  return path
    .split(".")
    .reduce<unknown>(
      (node, key) =>
        node && typeof node === "object" ? (node as Record<string, unknown>)[key] : undefined,
      messages,
    );
}

describe("isValidWebhookUrl", () => {
  it("接受带 host 的 http(s) 地址", () => {
    expect(isValidWebhookUrl("https://open.feishu.cn/open-apis/bot/v2/hook/abc")).toBe(true);
    expect(isValidWebhookUrl("http://127.0.0.1:8080/hook")).toBe(true);
    expect(isValidWebhookUrl("  https://example.com  ")).toBe(true);
  });

  it("拒绝非 http(s)、缺 host 与含空白的地址", () => {
    for (const bad of [
      "",
      "   ",
      "open.feishu.cn/open-apis/bot/v2/hook/abc",
      "file:///etc/passwd",
      ["javascript", ":alert(1)"].join(""),
      "https://",
      "https://open feishu.cn/hook",
    ]) {
      expect(isValidWebhookUrl(bad), bad).toBe(false);
    }
  });
});

describe("isFeishuWebhook", () => {
  it("识别飞书自定义机器人地址", () => {
    expect(isFeishuWebhook("https://open.feishu.cn/open-apis/bot/v2/hook/abc")).toBe(true);
    expect(isFeishuWebhook("https://example.com/hook/abc")).toBe(false);
  });
});

describe("maskWebhookUrl", () => {
  it("保留 host 与末 4 位,隐藏中间 token", () => {
    const masked = maskWebhookUrl("https://open.feishu.cn/open-apis/bot/v2/hook/token-1234");
    expect(masked.includes("token-1234")).toBe(false);
    expect(masked.startsWith("https://open.feishu.cn")).toBe(true);
    expect(masked.endsWith("1234")).toBe(true);
  });

  it("无法解析时整体打码", () => {
    expect(maskWebhookUrl("not-a-url-but-secret")).toBe("****");
    expect(maskWebhookUrl("")).toBe("");
  });
});

describe("事件开关", () => {
  it("切换后保持稳定顺序", () => {
    expect(toggleEvent([], "report", true)).toEqual(["report"]);
    expect(toggleEvent(["report"], "git_update", true)).toEqual(["git_update", "report"]);
    expect(toggleEvent(["report", "git_update"], "report", false)).toEqual(["git_update"]);
  });

  it("空订阅视为无内容", () => {
    expect(hasEvents([])).toBe(false);
    expect(hasEvents(["report"])).toBe(true);
    expect(hasEvents(["unknown" as never])).toBe(false);
  });

  it("投递记录事件都有文案 key", () => {
    expect(eventLabelKey("git_update")).toBe("notifyChannel.eventGitUpdate");
    expect(eventLabelKey("wiki_update")).toBe("notifyChannel.eventWikiUpdate");
    expect(eventLabelKey("app_update")).toBe("notifyChannel.eventAppUpdate");
    expect(eventLabelKey("report")).toBe("notifyChannel.eventReport");
    expect(eventLabelKey("hook_failure")).toBe("notifyChannel.eventHookFailure");
    expect(eventLabelKey("test")).toBe("notifyChannel.logEventTest");
    expect(eventLabelKey("future")).toBe("notifyChannel.eventUnknown");
  });

  it("事件表与后端白名单同序,且五项都可勾选", () => {
    expect([...NOTIFY_EVENTS]).toEqual([
      "git_update",
      "wiki_update",
      "app_update",
      "report",
      "hook_failure",
    ]);
    for (const event of NOTIFY_EVENTS) {
      expect(toggleEvent([], event, true)).toEqual([event]);
    }
  });

  it("每个事件的 label/hint 词条在中英两份里都存在", () => {
    for (const event of NOTIFY_EVENTS) {
      const label = eventLabelKey(event),
        hint = eventHintKey(event);
      expect(label).not.toBe("notifyChannel.eventUnknown");
      expect(hint).not.toBe("notifyChannel.eventUnknown");
      for (const messages of [zhCN, enUS] as Record<string, unknown>[]) {
        expect(typeof lookupAt(messages, label), label).toBe("string");
        expect(typeof lookupAt(messages, hint), hint).toBe("string");
      }
    }
  });
});

describe("渠道描述符", () => {
  it("覆盖全部 12 种 kind 且与类型清单一致", () => {
    expect(NOTIFY_KIND_DESCRIPTORS).toHaveLength(12);
    const kinds = NOTIFY_KIND_DESCRIPTORS.map((item) => item.kind);
    expect(new Set(kinds).size).toBe(12);
    expect(kinds).toEqual([...NOTIFY_KIND_IDS]);
    for (const kind of NOTIFY_KIND_IDS) {
      expect(isNotifyChannelKind(kind)).toBe(true);
    }
    expect(isNotifyChannelKind("unknown")).toBe(false);
  });

  it("webhook / 凭据语义与后端一致", () => {
    const webhookKinds = ["feishu", "wecom", "dingtalk", "slack", "discord", "generic"];
    for (const descriptor of NOTIFY_KIND_DESCRIPTORS) {
      if (descriptor.kind === "qq") {
        // qq 是否需要地址由 provider 决定
        expect(descriptor.webhook).toBe("provider");
        expect(webhookRequiredFor("qq", { provider: "onebot" })).toBe(true);
        expect(webhookRequiredFor("qq", { provider: "qmsg" })).toBe(false);
        continue;
      }
      expect(webhookRequiredFor(descriptor.kind, {})).toBe(webhookKinds.includes(descriptor.kind));
      expect(needsWebhookField(descriptor.kind, {})).toBe(webhookKinds.includes(descriptor.kind));
    }
    // 无凭据语义的渠道:不为它们显示「已设置凭据」徽标与凭据字段
    for (const kind of ["wecom", "slack", "discord", "ntfy"]) {
      expect(hasSecretField(kind)).toBe(false);
      expect(kindDescriptor(kind).secret).toBeNull();
    }
  });

  it("选项白名单与后端 option_keys 一致", () => {
    expect(optionKeysFor("wechat")).toEqual(["provider", "uids"]);
    expect(optionKeysFor("qq")).toEqual(["provider", "targetType", "targetId"]);
    expect(optionKeysFor("telegram")).toEqual(["chatId"]);
    expect(optionKeysFor("ntfy")).toEqual(["topic", "server"]);
    expect(optionKeysFor("gotify")).toEqual(["server"]);
    for (const kind of ["feishu", "wecom", "dingtalk", "slack", "discord", "bark", "generic"]) {
      expect(optionKeysFor(kind)).toEqual([]);
    }
  });

  it("QQ 的凭据仅在 Qmsg 中必填", () => {
    expect(secretRequiredFor("qq", { provider: "qmsg" })).toBe(true);
    expect(secretRequiredFor("qq", { provider: "onebot" })).toBe(false);
    for (const kind of ["feishu", "wecom", "slack", "discord", "ntfy", "generic"]) {
      expect(secretRequiredFor(kind, {})).toBe(false);
    }
    for (const kind of ["wechat", "telegram", "bark", "gotify"]) {
      expect(secretRequiredFor(kind, {})).toBe(true);
    }
  });

  it("未知 kind 不会崩溃且给出兜底文案", () => {
    const descriptor = kindDescriptor("legacy-unknown");
    expect(descriptor.labelKey).toBe("notifyChannel.kindUnknown");
    expect(descriptor.options).toEqual([]);
    expect(needsWebhookField("legacy-unknown", {})).toBe(false);
  });
});

describe("validateChannel", () => {
  it("每个 kind 的最小合法输入都能通过", () => {
    for (const kind of NOTIFY_KIND_IDS) {
      expect(validateChannel(minimalInput(kind)), kind).toBeNull();
    }
  });

  it("未知 kind 被拒", () => {
    expect(validateChannel({ ...createEmptyChannelInput("x"), kind: "unknown" as never })).toBe(
      "notifyChannel.error.kindUnknown",
    );
  });

  it("需要用户地址的 kind 必填 webhook", () => {
    for (const kind of ["feishu", "wecom", "dingtalk", "slack", "discord", "generic"] as const) {
      const input = { ...minimalInput(kind), webhookUrl: "" };
      expect(validateChannel(input), kind).toBe("notifyChannel.webhookInvalid");
    }
  });

  it("固定端点的 kind 不要求 webhook", () => {
    for (const kind of ["wechat", "telegram", "bark", "ntfy", "gotify"] as const) {
      expect(validateChannel({ ...minimalInput(kind), webhookUrl: "" }), kind).toBeNull();
      // 用户填了也允许提交,后端会归一为空串
      expect(
        validateChannel({ ...minimalInput(kind), webhookUrl: "https://example.com/ignored" }),
        kind,
      ).toBeNull();
    }
  });

  it("必填 options 缺失时返回对应错误 key", () => {
    const cases: [NotifyChannelInput, string][] = [
      [
        { ...minimalInput("wechat"), options: { provider: "wxpusher" } },
        "notifyChannel.error.uidsRequired",
      ],
      [
        { ...minimalInput("wechat"), options: { provider: "" } },
        "notifyChannel.error.providerRequired",
      ],
      [
        { ...minimalInput("qq"), options: { provider: "onebot" } },
        "notifyChannel.error.targetTypeRequired",
      ],
      [
        { ...minimalInput("qq"), options: { provider: "onebot", targetType: "group" } },
        "notifyChannel.error.targetIdRequired",
      ],
      [
        { ...minimalInput("qq"), options: { provider: "bogus" } },
        "notifyChannel.error.providerRequired",
      ],
      [{ ...minimalInput("telegram"), options: {} }, "notifyChannel.error.chatIdRequired"],
      [{ ...minimalInput("ntfy"), options: {} }, "notifyChannel.error.topicRequired"],
      [{ ...minimalInput("gotify"), options: {} }, "notifyChannel.error.serverRequired"],
      [
        { ...minimalInput("gotify"), options: { server: "gotify.example.com" } },
        "notifyChannel.error.serverInvalid",
      ],
      [
        { ...minimalInput("ntfy"), options: { topic: "t", server: "not-a-url" } },
        "notifyChannel.error.serverInvalid",
      ],
    ];
    for (const [input, expected] of cases) {
      expect(validateChannel(input)).toBe(expected);
    }
  });

  it("targetId 必须是数字(OneBot 必填、Qmsg 可空)", () => {
    const qq = minimalInput("qq");
    expect(
      validateChannel({
        ...qq,
        options: { provider: "onebot", targetType: "group", targetId: "abc123" },
      }),
    ).toBe("notifyChannel.error.targetIdRequired");
    expect(
      validateChannel({
        ...qq,
        options: { provider: "qmsg", targetId: "abc123" },
        secret: "qmsg-key",
      }),
    ).toBe("notifyChannel.error.targetIdDigits");
    // Qmsg 留空 = 默认接收者
    expect(
      validateChannel({ ...qq, options: { provider: "qmsg" }, secret: "qmsg-key" }),
    ).toBeNull();
  });

  it("WxPusher 的 uids 会去空白判定", () => {
    const wechat = minimalInput("wechat");
    expect(validateChannel({ ...wechat, options: { provider: "wxpusher", uids: "   " } })).toBe(
      "notifyChannel.error.uidsRequired",
    );
    expect(
      validateChannel({ ...wechat, options: { provider: "wxpusher", uids: "UID1,UID2" } }),
    ).toBeNull();
  });

  it("必填凭据:留空且无已存凭据时报错,编辑时留空可保留", () => {
    for (const kind of ["telegram", "bark", "gotify"] as const) {
      const input = { ...minimalInput(kind), secret: "" };
      expect(validateChannel(input), kind).toBe("notifyChannel.error.credentialRequired");
      expect(
        validateChannel(input, { hasStoredSecret: true }),
        `${kind} 留空保留原凭据`,
      ).toBeNull();
      // 显式清除后必须重新填写
      expect(validateChannel({ ...input, clearSecret: true }, { hasStoredSecret: true })).toBe(
        "notifyChannel.error.credentialRequired",
      );
    }
  });

  it("QQ 的 OneBot 允许没有 access token", () => {
    const qq = { ...minimalInput("qq"), secret: "" };
    expect(validateChannel(qq)).toBeNull();
    expect(validateChannel({ ...qq, options: { provider: "qmsg" } })).toBe(
      "notifyChannel.error.credentialRequired",
    );
  });
});

describe("kind 切换", () => {
  it("保留 name/enabled/events,清空旧 kind 的 options 与凭据", () => {
    const input: NotifyChannelInput = {
      ...minimalInput("wechat"),
      name: "研发群",
      enabled: false,
      events: ["report"],
    };
    const switched = switchChannelKind(input, "telegram");
    expect(switched.kind).toBe("telegram");
    expect(switched.name).toBe("研发群");
    expect(switched.enabled).toBe(false);
    expect(switched.events).toEqual(["report"]);
    expect(switched.webhookUrl).toBe("");
    expect(switched.secret).toBe("");
    // 新 kind 没有已存凭据:不置 clearSecret(否则凭据输入框会被禁用),
    // 旧凭据的丢弃由后端「kind 变化不继承 secret」保证
    expect(switched.clearSecret).toBe(false);
    // 新 kind 的 select 默认值已写入(QQ 是 onebot/group)
    expect(switchChannelKind(input, "qq").options).toEqual({
      provider: "onebot",
      targetType: "group",
    });
    expect(switchChannelKind(input, "feishu").options).toEqual({});
  });

  it("切到同一 kind 不改变输入", () => {
    const input = minimalInput("wechat");
    expect(switchChannelKind(input, "wechat")).toBe(input);
  });

  it("切换后旧凭据不会被当成新渠道的凭据复用(校验失败)", () => {
    const wechat = minimalInput("wechat");
    const switched = switchChannelKind(wechat, "telegram");
    // 补齐新 kind 的必填项后,仍然缺新渠道自己的凭据。
    // 调用方在「kind 已变化」时必须传 hasStoredSecret=false(对话框与组合式函数都按
    // `editing.kind === form.kind` 判定),否则旧凭据会被误当成新渠道的凭据。
    expect(
      validateChannel(
        { ...switched, options: { chatId: "@repomeow" } },
        { hasStoredSecret: false },
      ),
    ).toBe("notifyChannel.error.credentialRequired");
  });
});

describe("列表摘要", () => {
  it("webhook 类渠道打码展示地址", () => {
    expect(channelSummary(channel)).toBe(maskWebhookUrl(channel.webhookUrl));
    const slack: NotifyChannel = {
      ...channel,
      kind: "slack",
      webhookUrl: "https://hooks.slack.com/services/T000/B000/token-1234",
    };
    expect(channelSummary(slack)).toContain("hooks.slack.com");
    expect(channelSummary(slack)).not.toContain("token-1234");
  });

  it("固定端点/中继类展示 provider、目标与凭据末 4 位", () => {
    const wechat: NotifyChannel = {
      ...channel,
      kind: "wechat",
      webhookUrl: "",
      options: { provider: "wxpusher", uids: "UID1,UID2", targetId: "123456" },
    };
    expect(channelSummary(wechat)).toBe("wxpusher · 123456 · 2 uid");

    const bark: NotifyChannel = { ...channel, kind: "bark", webhookUrl: "", options: {} };
    expect(channelSummary(bark)).toBe("****1234");

    const telegram: NotifyChannel = {
      ...channel,
      kind: "telegram",
      webhookUrl: "",
      options: { chatId: "@repomeow" },
    };
    expect(channelSummary(telegram)).toBe("@repomeow");

    const gotify: NotifyChannel = {
      ...channel,
      kind: "gotify",
      webhookUrl: "",
      options: { server: "https://gotify.example.com" },
    };
    expect(channelSummary(gotify)).toBe("https://gotify.example.com");

    const ntfy: NotifyChannel = {
      ...channel,
      kind: "ntfy",
      webhookUrl: "",
      secretSet: false,
      options: { topic: "repomeow", server: "https://ntfy.sh" },
    };
    expect(channelSummary(ntfy)).toBe("repomeow · https://ntfy.sh");
  });

  it("无凭据、无目标的渠道返回空串", () => {
    const ntfy: NotifyChannel = {
      ...channel,
      kind: "ntfy",
      webhookUrl: "",
      secretSet: false,
      options: {},
    };
    expect(channelSummary(ntfy)).toBe("");
  });
});

describe("表单初值", () => {
  it("编辑既有渠道时不回填凭据并带上 options", () => {
    const input = toChannelInput({
      ...channel,
      kind: "wechat",
      options: { provider: "pushplus", uids: "UID1" },
    });
    expect(input.secret).toBe("");
    expect(input.clearSecret).toBe(false);
    expect(input.webhookUrl).toBe(channel.webhookUrl);
    expect(input.options).toEqual({ provider: "pushplus", uids: "UID1" });
    expect(input.events).toEqual(["git_update", "report"]);
  });

  it("新建渠道默认飞书 + 订阅全部内容", () => {
    const input = createEmptyChannelInput("new-id");
    expect(input.id).toBe("new-id");
    expect(input.kind).toBe("feishu");
    expect(input.events).toEqual([
      "git_update",
      "wiki_update",
      "app_update",
      "report",
      "hook_failure",
    ]);
    expect(input.enabled).toBe(true);
    expect(input.options).toEqual({});
  });

  it("存量渠道保持原订阅,新事件不自动补订", () => {
    // channel.events 就是升级前的 ["report", "git_update"]
    expect(toChannelInput(channel).events).toEqual(["git_update", "report"]);
  });
});

describe("i18n 完整性", () => {
  const locales = [
    ["zh-CN", zhCN as unknown],
    ["en-US", enUS as unknown],
  ] as const;

  it("描述符引用的每个 key 在两种语言里都存在且非空", () => {
    const keys: string[] = [];
    for (const descriptor of NOTIFY_KIND_DESCRIPTORS) {
      keys.push(descriptor.labelKey, descriptor.hintKey);
      if (descriptor.webhookPlaceholderKey) {
        keys.push(descriptor.webhookPlaceholderKey);
      }
      if (descriptor.secret) {
        keys.push(
          descriptor.secret.labelKey,
          descriptor.secret.hintKey,
          descriptor.secret.placeholderKey,
        );
      }
      for (const field of descriptor.options) {
        keys.push(field.labelKey);
        if (field.placeholderKey) {
          keys.push(field.placeholderKey);
        }
        if (field.hintKey) {
          keys.push(field.hintKey);
        }
        for (const choice of field.choices ?? []) {
          keys.push(choice.labelKey);
        }
      }
    }
    // 校验错误/列表/日志的固定 key
    keys.push(
      "notifyChannel.kindUnknown",
      "notifyChannel.kindUnknownHint",
      "notifyChannel.webhookInvalid",
      "notifyChannel.webhookFeishuOk",
      "notifyChannel.secretConfigured",
      "notifyChannel.secretSet",
      "notifyChannel.clearSecret",
      "notifyChannel.eventsLabel",
      "notifyChannel.eventsRequired",
      "notifyChannel.eventGitUpdate",
      "notifyChannel.eventGitUpdateHint",
      "notifyChannel.eventReport",
      "notifyChannel.eventReportHint",
      "notifyChannel.testSuccess",
      "notifyChannel.testFailed",
      "notifyChannel.logEventTest",
      "notifyChannel.eventUnknown",
      "notifyChannel.error.kindUnknown",
      "notifyChannel.error.optionRequired",
      "notifyChannel.error.providerRequired",
      "notifyChannel.error.targetTypeRequired",
      "notifyChannel.error.chatIdRequired",
      "notifyChannel.error.topicRequired",
      "notifyChannel.error.serverRequired",
      "notifyChannel.error.serverInvalid",
      "notifyChannel.error.uidsRequired",
      "notifyChannel.error.targetIdRequired",
      "notifyChannel.error.targetIdDigits",
      "notifyChannel.error.credentialRequired",
    );
    for (const [locale, messages] of locales) {
      for (const key of keys) {
        const value = lookupAt(messages, key);
        expect(typeof value, `${locale} 缺少 ${key}`).toBe("string");
        expect((value as string).trim().length, `${locale} 的 ${key} 为空`).toBeGreaterThan(0);
      }
    }
  });

  it("渠道描述不再写死「飞书」", () => {
    const zhDescription = lookupAt(zhCN, "notifyChannel.description") as string;
    const enDescription = lookupAt(enUS, "notifyChannel.description") as string;
    expect(zhDescription.includes("飞书群聊")).toBe(false);
    expect(zhDescription.includes("企业微信")).toBe(true);
    expect(enDescription.includes("Feishu groups")).toBe(false);
    expect(enDescription.includes("12")).toBe(true);
  });

  it("中英文案 key 集合一致", () => {
    const flatten = (node: unknown, prefix = ""): string[] => {
      if (!node || typeof node !== "object") {
        return [prefix];
      }
      return Object.entries(node as Record<string, unknown>).flatMap(([key, value]) =>
        flatten(value, prefix ? `${prefix}.${key}` : key),
      );
    };
    const zhKeys = flatten(lookupAt(zhCN, "notifyChannel"), "notifyChannel").sort();
    const enKeys = flatten(lookupAt(enUS, "notifyChannel"), "notifyChannel").sort();
    expect(zhKeys).toEqual(enKeys);
  });

  it("存量渠道保持原订阅,新事件不自动补订", () => {
    // channel.events 就是升级前的 ["report", "git_update"]
    expect(toChannelInput(channel).events).toEqual(["git_update", "report"]);
  });
});
