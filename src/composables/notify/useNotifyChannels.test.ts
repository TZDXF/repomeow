import { beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick } from "vue";
import { applyCliRevisions } from "@/lib/cli-sync";
import { useNotifyChannels } from "./useNotifyChannels";
import type { NotifyChannel, NotifyLogItem } from "@/types";

/**
 * 通知渠道数据层(TZD-224 回归)。
 * 重点是「加载失败」这一条:后端报错时必须把原始错误带进 toast,
 * 否则用户只看到一句「通知渠道加载失败」,无法区分是迁移缺列还是 IPC 失败。
 */
const mocks = vi.hoisted(() => ({
  cmd: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
}));

vi.mock("@/lib/tauri", () => ({ cmd: mocks.cmd }));
vi.mock("vue-sonner", () => ({
  toast: { error: mocks.toastError, success: mocks.toastSuccess },
}));
vi.mock("vue-i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));

function channel(): NotifyChannel {
  return {
    id: "c1",
    name: "demo",
    kind: "feishu",
    webhookUrl: "https://open.feishu.cn/open-apis/bot/v2/hook/abc",
    secretSet: false,
    secretPreview: "",
    options: {},
    enabled: true,
    events: ["git_update"],
    createdAt: 1,
    updatedAt: 1,
  };
}

function log(): NotifyLogItem {
  return {
    id: 1,
    channelId: "c1",
    channelName: "demo",
    event: "test",
    ok: true,
    httpStatus: 200,
    detail: "success",
    createdAt: 1,
  };
}

describe("useNotifyChannels.load", () => {
  beforeEach(() => {
    mocks.cmd.mockReset();
    mocks.toastError.mockReset();
    mocks.toastSuccess.mockReset();
  });

  it("CLI 修改通知后回读渠道和日志，页面卸载后停止监听", async () => {
    const scope = effectScope();
    const flow = scope.run(useNotifyChannels)!;
    mocks.cmd.mockResolvedValueOnce([channel()]).mockResolvedValueOnce([log()]);
    applyCliRevisions({ notify: "1" });
    await vi.waitFor(() => expect(flow.channels.value).toEqual([channel()]));
    expect(flow.logs.value).toEqual([log()]);
    scope.stop();
    applyCliRevisions({ notify: "2" });
    await nextTick();
    expect(mocks.cmd).toHaveBeenCalledTimes(2);
  });

  it("两个命令成功时填充渠道与投递记录，不弹错误", async () => {
    mocks.cmd.mockImplementation((name: string) =>
      name === "list_notify_channels" ? Promise.resolve([channel()]) : Promise.resolve([log()]),
    );
    const flow = useNotifyChannels();
    await flow.load();
    expect(flow.channels.value).toEqual([channel()]);
    expect(flow.logs.value).toEqual([log()]);
    expect(flow.loading.value).toBe(false);
    expect(flow.loadFailed.value).toBe(false);
    expect(mocks.toastError).not.toHaveBeenCalled();
  });

  it("加载失败时把后端原始错误作为描述带出（缺列场景可定位）", async () => {
    mocks.cmd.mockRejectedValue(new Error("no such column: options"));
    const flow = useNotifyChannels();
    await flow.load();
    // 页面不再只是一句无信息文案
    expect(mocks.toastError).toHaveBeenCalledTimes(1);
    expect(mocks.toastError).toHaveBeenCalledWith("notifyChannel.loadFailed", {
      description: "no such column: options",
    });
    // 失败不能留下半份数据，也不应卡在 loading
    expect(flow.channels.value).toEqual([]);
    expect(flow.logs.value).toEqual([]);
    expect(flow.loading.value).toBe(false);
    // 失败态与「真的没有渠道」区分开，否则页面会把已有渠道说成「暂无」
    expect(flow.loadFailed.value).toBe(true);
  });

  it("重试成功后清除失败态", async () => {
    mocks.cmd.mockRejectedValue(new Error("no such column: options"));
    const flow = useNotifyChannels();
    await flow.load();
    expect(flow.loadFailed.value).toBe(true);

    mocks.cmd.mockImplementation((name: string) =>
      name === "list_notify_channels" ? Promise.resolve([channel()]) : Promise.resolve([]),
    );
    await flow.load();
    expect(flow.loadFailed.value).toBe(false);
    expect(flow.channels.value).toEqual([channel()]);
  });

  it("过期请求的失败不把最新成功结果标成失败态", async () => {
    let rejectFirst: (reason: unknown) => void = () => {};
    mocks.cmd.mockImplementation((name: string) => {
      if (name !== "list_notify_channels") {
        return Promise.resolve([]);
      }
      return new Promise<NotifyChannel[]>((_resolve, reject) => {
        rejectFirst = reject;
      });
    });
    const flow = useNotifyChannels();
    const first = flow.load();
    mocks.cmd.mockImplementation((name: string) =>
      name === "list_notify_channels" ? Promise.resolve([channel()]) : Promise.resolve([]),
    );
    await flow.load();
    rejectFirst(new Error("过期请求失败"));
    await first;
    expect(flow.loadFailed.value).toBe(false);
    expect(flow.channels.value).toEqual([channel()]);
  });

  it("后发起的 load 覆盖先前结果（并发进入页面不显示过期列表）", async () => {
    let resolveFirst: (value: NotifyChannel[]) => void = () => {};
    mocks.cmd.mockImplementation((name: string) => {
      if (name !== "list_notify_channels") {
        return Promise.resolve([]);
      }
      return new Promise<NotifyChannel[]>((resolve) => {
        resolveFirst = resolve;
      });
    });
    const flow = useNotifyChannels();
    const first = flow.load();
    mocks.cmd.mockImplementation((name: string) =>
      name === "list_notify_channels" ? Promise.resolve([channel()]) : Promise.resolve([log()]),
    );
    await flow.load();
    resolveFirst([]);
    await first;
    expect(flow.channels.value).toEqual([channel()]);
  });
});
