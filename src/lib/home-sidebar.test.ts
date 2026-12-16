import { describe, expect, it } from "vitest";
import {
  clampHomeSidebarWidth,
  HOME_SIDEBAR_MAX_WIDTH,
  HOME_SIDEBAR_MIN_WIDTH,
  homeSidebarBounds,
} from "@/lib/home-sidebar";

describe("首页操作栏宽度", () => {
  it("限制在常规最小与最大宽度之间", () => {
    expect(homeSidebarBounds(1280)).toEqual({
      min: HOME_SIDEBAR_MIN_WIDTH,
      max: HOME_SIDEBAR_MAX_WIDTH,
    });
    expect(clampHomeSidebarWidth(100, 1280)).toBe(HOME_SIDEBAR_MIN_WIDTH);
    expect(clampHomeSidebarWidth(280, 1280)).toBe(280);
    expect(clampHomeSidebarWidth(600, 1280)).toBe(HOME_SIDEBAR_MAX_WIDTH);
  });

  it("窄窗口中收缩最小宽度并为主内容保留空间", () => {
    expect(homeSidebarBounds(600)).toEqual({ min: 168, max: 300 });
    expect(clampHomeSidebarWidth(420, 600)).toBe(300);
    expect(homeSidebarBounds(320)).toEqual({ min: 160, max: 160 });
  });

  it("容器尚未测量时不产生负宽度", () => {
    expect(homeSidebarBounds(0)).toEqual({ min: 0, max: 0 });
    expect(clampHomeSidebarWidth(208, 0)).toBe(0);
  });
});
