import type { UnlistenFn } from "@tauri-apps/api/event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cmd, onListen } from "@/lib/tauri";
import { listenOpenSettingsMenu, OPEN_SETTINGS_MENU_EVENT, syncAppMenuLanguage } from "./app-menu";

vi.mock("@/lib/tauri", () => ({
  cmd: vi.fn(),
  onListen: vi.fn(),
}));

describe("app-menu 原生菜单前端桥接", () => {
  beforeEach(() => {
    vi.mocked(cmd).mockReset();
    vi.mocked(onListen).mockReset();
  });

  it("收到设置菜单事件后跳转 settings 路由,取消监听后不再触发", async () => {
    type Handler = (payload: unknown) => void;
    const handlers = new Set<Handler>();
    const unlistenSpy = vi.fn();
    vi.mocked(onListen).mockImplementation(async (event, handler) => {
      expect(event).toBe(OPEN_SETTINGS_MENU_EVENT);
      const wrapped = handler as Handler;
      handlers.add(wrapped);
      return () => {
        handlers.delete(wrapped);
        unlistenSpy();
      };
    });

    const router = {
      push: vi.fn(async (_location: { name: string }) => undefined),
    };
    const unlisten: UnlistenFn = await listenOpenSettingsMenu(() =>
      router.push({ name: "settings" }),
    );

    expect(onListen).toHaveBeenCalledWith(OPEN_SETTINGS_MENU_EVENT, expect.any(Function));
    expect(handlers.size).toBe(1);

    for (const handler of handlers) {
      handler(undefined);
    }
    expect(router.push).toHaveBeenCalledTimes(1);
    expect(router.push).toHaveBeenCalledWith({ name: "settings" });

    unlisten();
    expect(unlistenSpy).toHaveBeenCalledTimes(1);
    expect(handlers.size).toBe(0);

    for (const handler of handlers) {
      handler(undefined);
    }
    expect(router.push).toHaveBeenCalledTimes(1);
  });

  it("同步菜单语言调用后端命令,失败时静默降级不抛出", async () => {
    vi.mocked(cmd).mockResolvedValueOnce(undefined);
    await syncAppMenuLanguage("en-US");
    expect(cmd).toHaveBeenCalledWith("set_app_menu_language", { language: "en-US" });

    vi.mocked(cmd).mockRejectedValueOnce(new Error("unsupported platform"));
    await expect(syncAppMenuLanguage("zh-CN")).resolves.toBeUndefined();
  });
});
