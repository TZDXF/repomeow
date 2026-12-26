/** 项目介绍页右侧栏宽度约束；窄分栏下优先为 README 保留可读空间。 */
export const INTRO_SIDEBAR_DEFAULT_WIDTH = 360;
export const INTRO_SIDEBAR_MIN_WIDTH = 280;
export const INTRO_SIDEBAR_MAX_WIDTH = 640;
export const INTRO_README_MIN_WIDTH = 360;
export const INTRO_SIDEBAR_MAX_RATIO = 0.45;
export const INTRO_SIDEBAR_KEYBOARD_STEP = 16;

export function introSidebarBounds(availableWidth: number) {
  if (!Number.isFinite(availableWidth) || availableWidth <= 0) {
    return { min: 0, max: 0 };
  }
  const maxByRatio = Math.floor(availableWidth * INTRO_SIDEBAR_MAX_RATIO),
    maxByReadme = Math.floor(
      availableWidth - Math.min(INTRO_README_MIN_WIDTH, availableWidth * 0.5),
    ),
    max = Math.max(0, Math.min(INTRO_SIDEBAR_MAX_WIDTH, maxByRatio, maxByReadme));
  return { min: Math.min(INTRO_SIDEBAR_MIN_WIDTH, max), max };
}

export function clampIntroSidebarWidth(width: number, availableWidth: number) {
  const { min, max } = introSidebarBounds(availableWidth),
    safeWidth = Number.isFinite(width) ? width : INTRO_SIDEBAR_DEFAULT_WIDTH;
  return Math.min(Math.max(safeWidth, min), max);
}

/** 分隔条位于右侧栏左侧：向右拖动分隔条会收窄右侧栏。 */
export function introSidebarWidthAfterDrag(
  startWidth: number,
  startX: number,
  currentX: number,
  availableWidth: number,
) {
  return clampIntroSidebarWidth(startWidth - (currentX - startX), availableWidth);
}

/** 键盘方向键模拟分隔条移动方向：左移分隔条加宽右侧栏，右移则收窄。 */
export function introSidebarWidthAfterKey(
  key: string,
  currentWidth: number,
  availableWidth: number,
  step = INTRO_SIDEBAR_KEYBOARD_STEP,
) {
  switch (key) {
    case "ArrowLeft":
      return clampIntroSidebarWidth(currentWidth + step, availableWidth);
    case "ArrowRight":
      return clampIntroSidebarWidth(currentWidth - step, availableWidth);
    default:
      return null;
  }
}
