import { expect, it } from "vitest";
import { titlebarTouchRegion } from "./titlebar-touch-region";

it("Windows/Linux 不创建原生覆盖层，也不调用 macOS 命令", () => {
  expect(titlebarTouchRegion(false, 1000, 300, 900, 36, false)).toBeNull();
});
it("只覆盖标签轨道末尾到右侧按钮之间，保持页面缩放比例", () => {
  expect(titlebarTouchRegion(true, 1000, 300, 900, 36, false)).toEqual({
    left: 0.3,
    right: 0.9,
    height: 0.036,
  });
  expect(titlebarTouchRegion(true, 500, 150, 450, 36, false)?.height).toBe(0.072);
});
it("溢出或布局未稳定时移除原生区域", () => {
  for (const rect of [
    [1000, 300, 900, 36],
    [1000, 902, 900, 36],
    [0, 0, 0, 0],
  ] as const) {
    const [width, left, right, height] = rect;
    expect(titlebarTouchRegion(true, width, left, right, height, left === 300)).toEqual({
      left: 0,
      right: 0,
      height: 0,
    });
  }
});
