/** 首页左侧操作栏的宽度约束；窄窗口下至少为主内容保留一半及 480px 中的较小值。 */
export const HOME_SIDEBAR_DEFAULT_WIDTH = 208;
export const HOME_SIDEBAR_MIN_WIDTH = 168;
export const HOME_SIDEBAR_MAX_WIDTH = 420;

export function homeSidebarBounds(containerWidth: number) {
  const max = Math.max(
    0,
    Math.min(HOME_SIDEBAR_MAX_WIDTH, containerWidth - Math.min(480, containerWidth * 0.5)),
  );
  return { min: Math.min(HOME_SIDEBAR_MIN_WIDTH, max), max };
}

export function clampHomeSidebarWidth(width: number, containerWidth: number) {
  const { min, max } = homeSidebarBounds(containerWidth);
  return Math.min(Math.max(width, min), max);
}
