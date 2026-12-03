import { describe, expect, it } from "vitest";
import {
  createEmptyChannelInput,
  eventLabelKey,
  hasEvents,
  isFeishuWebhook,
  isValidWebhookUrl,
  maskWebhookUrl,
  toChannelInput,
  toggleEvent,
} from "./notify";
import type { NotifyChannel } from "@/types";

const channel: NotifyChannel = {
  id: "c1",
  name: "研发群",
  kind: "feishu",
  webhookUrl: "https://open.feishu.cn/open-apis/bot/v2/hook/token-1234",
  secretSet: true,
  secretPreview: "****1234",
  enabled: true,
  events: ["report", "git_update"],
  createdAt: 1,
  updatedAt: 2,
};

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
    // 未知事件不计入
    expect(hasEvents(["unknown" as never])).toBe(false);
  });

  it("投递记录事件都有文案 key", () => {
    expect(eventLabelKey("git_update")).toBe("notifyChannel.eventGitUpdate");
    expect(eventLabelKey("report")).toBe("notifyChannel.eventReport");
    expect(eventLabelKey("test")).toBe("notifyChannel.logEventTest");
    expect(eventLabelKey("future")).toBe("notifyChannel.eventUnknown");
  });
});

describe("表单初值", () => {
  it("编辑既有渠道时不回填密钥", () => {
    const input = toChannelInput(channel);
    expect(input.secret).toBe("");
    expect(input.clearSecret).toBe(false);
    expect(input.webhookUrl).toBe(channel.webhookUrl);
    // 事件顺序归一化
    expect(input.events).toEqual(["git_update", "report"]);
  });

  it("新建渠道默认订阅两类内容", () => {
    const input = createEmptyChannelInput("new-id");
    expect(input.id).toBe("new-id");
    expect(input.kind).toBe("feishu");
    expect(input.events).toEqual(["git_update", "report"]);
    expect(input.enabled).toBe(true);
  });
});
