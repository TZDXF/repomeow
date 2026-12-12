// DOM 使用 CSS px；AppKit 以 WebView 实际宽度换算成 pt。溢出时移除覆盖层，
// 即使滚动到列表末尾也不遮住 Tab、更多按钮或横向滚动条。
export function titlebarTouchRegion(
  macOS: boolean,
  viewport: number,
  left: number,
  right: number,
  height: number,
  overflow: boolean,
) {
  if (!macOS) {
    return null;
  }
  if (
    overflow ||
    !(
      viewport > 0 &&
      left >= 0 &&
      right <= viewport &&
      right - left >= 2 &&
      height > 0 &&
      height <= viewport
    )
  ) {
    return { left: 0, right: 0, height: 0 };
  }
  return { left: left / viewport, right: right / viewport, height: height / viewport };
}
