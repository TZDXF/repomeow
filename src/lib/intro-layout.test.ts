import { describe, expect, it } from "vitest";
import {
  clampIntroSidebarWidth,
  INTRO_SIDEBAR_DEFAULT_WIDTH,
  INTRO_SIDEBAR_MAX_WIDTH,
  INTRO_SIDEBAR_MIN_WIDTH,
  introSidebarBounds,
  introSidebarWidthAfterDrag,
  introSidebarWidthAfterKey,
} from "./intro-layout";

describe("项目介绍页右侧栏宽度", () => {
  it("常规桌面宽度下限制在最小与最大宽度之间", () => {
    expect(introSidebarBounds(1600)).toEqual({
      min: INTRO_SIDEBAR_MIN_WIDTH,
      max: INTRO_SIDEBAR_MAX_WIDTH,
    });
    expect(clampIntroSidebarWidth(120, 1600)).toBe(INTRO_SIDEBAR_MIN_WIDTH);
    expect(clampIntroSidebarWidth(420, 1600)).toBe(420);
    expect(clampIntroSidebarWidth(900, 1600)).toBe(INTRO_SIDEBAR_MAX_WIDTH);
  });

  it("分栏收窄时同时受视口比例与 README 最小宽度约束", () => {
    // 右侧栏最多占 45%，且 README 至少保留 min(360, 50%) 的宽度
    expect(introSidebarBounds(970)).toEqual({ min: 280, max: 436 });
    expect(introSidebarBounds(600)).toEqual({ min: 270, max: 270 });
    expect(clampIntroSidebarWidth(500, 600)).toBe(270);
    // 更窄时最小宽度随上限收缩，不产生负值或挤压 README
    expect(introSidebarBounds(400)).toEqual({ min: 180, max: 180 });
    expect(introSidebarBounds(0)).toEqual({ min: 0, max: 0 });
    expect(introSidebarBounds(Number.NaN)).toEqual({ min: 0, max: 0 });
  });

  it("持久化宽度异常值回退到默认宽度或合法区间", () => {
    expect(clampIntroSidebarWidth(Number.NaN, 1600)).toBe(INTRO_SIDEBAR_DEFAULT_WIDTH);
    expect(clampIntroSidebarWidth(0, 1600)).toBe(INTRO_SIDEBAR_MIN_WIDTH);
  });

  it("向右拖动分隔条收窄右侧栏，向左拖动加宽并受边界限制", () => {
    expect(introSidebarWidthAfterDrag(360, 500, 560, 1600)).toBe(300);
    expect(introSidebarWidthAfterDrag(360, 500, 420, 1600)).toBe(440);
    expect(introSidebarWidthAfterDrag(360, 500, 900, 1600)).toBe(INTRO_SIDEBAR_MIN_WIDTH);
    expect(introSidebarWidthAfterDrag(360, 500, 0, 1600)).toBe(INTRO_SIDEBAR_MAX_WIDTH);
  });

  it("键盘左右方向键微调分隔条位置，其他按键不处理", () => {
    expect(introSidebarWidthAfterKey("ArrowLeft", 360, 1600)).toBe(376);
    expect(introSidebarWidthAfterKey("ArrowRight", 360, 1600)).toBe(344);
    expect(introSidebarWidthAfterKey("ArrowLeft", 630, 1600)).toBe(INTRO_SIDEBAR_MAX_WIDTH);
    expect(introSidebarWidthAfterKey("ArrowUp", 360, 1600)).toBeNull();
  });
});
