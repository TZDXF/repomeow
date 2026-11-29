/**
 * 整页界面缩放(等价浏览器「页面缩放」,不是字号/行高偏好)的纯逻辑层。
 *
 * 为什么不启用 Tauri 的 `zoomHotkeysEnabled`(WebviewAttributes::zoom_hotkeys_enabled):
 * - Windows 由 WebView2 自己处理 `Ctrl` + `-`/`=`/`+`/`0`,倍率按 user-data-dir 持久化;
 * - macOS/Linux 注入 polyfill,每次启动回到 100%,且依赖 `core:webview:allow-set-webview-zoom`。
 * 两平台「重启保留 + 跨平台一致」都不达标,同时开两套入口还会一次按键走两格,
 * 因此缩放入口只留前端:按键在这里判定,倍率写进 settings.json,启动时套用
 * (见 composables/useUiZoom.ts、src-tauri/tauri.conf.json 的 zoomHotkeysEnabled: false)。
 *
 * 倍率以「百分比整数」为持久化单位(settings.json 的 uiZoomPercent,字符串 "50"–"200"),
 * 避免浮点数在 JSON 里写成 1.2000000000000002 这类脏值。
 */

/** 最小/最大缩放(百分比):再小布局会崩,再大有效视口过窄。 */
export const MIN_UI_ZOOM_PERCENT = 50,
  MAX_UI_ZOOM_PERCENT = 200,
  /** 单次按键步长(百分比) */
  UI_ZOOM_STEP_PERCENT = 10,
  /** 默认 100% */
  DEFAULT_UI_ZOOM_PERCENT = 100;

export type UiZoomAction = "in" | "out" | "reset";

/** 把任意值夹取到 50–200 并吸附到 10% 步长网格;非有限数回退 100。 */
export function clampUiZoomPercent(value: number): number {
  if (!Number.isFinite(value)) {
    return DEFAULT_UI_ZOOM_PERCENT;
  }
  const snapped = Math.round(value / UI_ZOOM_STEP_PERCENT) * UI_ZOOM_STEP_PERCENT;
  return Math.min(MAX_UI_ZOOM_PERCENT, Math.max(MIN_UI_ZOOM_PERCENT, snapped));
}

/**
 * 解析 settings.json 里读回的值(存字符串;手工编辑可能给数字)。
 *
 * 缺失、非数字、非有限数、以及落在 50–200 之外的值一律回退 100 —— 越界说明这份
 * 持久值已经不可信(手工改坏/旧版本遗留),按 100 起步比按边界起步更可预期;
 * 只有运行期步进走 {@link clampUiZoomPercent} 的边界夹取。
 */
export function parseUiZoomPercent(saved: unknown): number {
  let raw = Number.NaN;
  if (typeof saved === "number") {
    raw = saved;
  } else if (typeof saved === "string" && saved.trim()) {
    raw = Number.parseInt(saved, 10);
  }
  if (!Number.isFinite(raw) || raw < MIN_UI_ZOOM_PERCENT || raw > MAX_UI_ZOOM_PERCENT) {
    return DEFAULT_UI_ZOOM_PERCENT;
  }
  return clampUiZoomPercent(raw);
}

/** 百分比整数 → WebView 缩放倍率(`setZoom` 用 1 表示 100%)。 */
export function uiZoomFactor(percent: number): number {
  return clampUiZoomPercent(percent) / 100;
}

/** 在夹取区间内单步进/退;到边界后保持不变(按键仍由调用方吃掉,避免被当作其它动作)。 */
export function nextUiZoomPercent(current: number, action: UiZoomAction): number {
  if (action === "reset") {
    return DEFAULT_UI_ZOOM_PERCENT;
  }
  const base = clampUiZoomPercent(current),
    step = action === "in" ? UI_ZOOM_STEP_PERCENT : -UI_ZOOM_STEP_PERCENT;
  return clampUiZoomPercent(base + step);
}

/** 参与快捷键判定的按键字段(便于单测直接构造,不依赖真实 KeyboardEvent)。 */
export interface UiZoomKeyEvent {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  /** Shift 参与 `Ctrl` + `Shift` + `=` 产出 `+`,不能排除,故默认 false */
  shiftKey?: boolean;
}

/** 判定缩放快捷键时的环境条件。 */
export interface UiZoomKeyContext {
  /** macOS 用平台惯用修饰键 `Cmd`;其余平台用 `Ctrl` */
  isMac: boolean;
  /** 事件发生在内嵌终端(.xterm)内:终端里 `Ctrl` + 按键 有 PTY 语义,不拦截 */
  inTerminal?: boolean;
  /** 事件已被其它处理器消费(defaultPrevented)或正在输入法组合中 */
  consumed?: boolean;
  /** 托盘迷你弹窗:固定 360×480 速览窗口,不参与主工作区缩放 */
  trayPopup?: boolean;
}

/**
 * 判定按键对应的缩放动作;不命中返回 null。
 *
 * 键位沿用浏览器/编辑器通行约定:`-` 缩小、`=` 与 `+` 放大、`0` 回 100%。
 * macOS 上按 `Ctrl` 的组合(终端/编辑器语义)不当作缩放修饰键。
 */
export function matchUiZoomShortcut(event: UiZoomKeyEvent, isMac: boolean): UiZoomAction | null {
  const modifier = isMac ? event.metaKey : event.ctrlKey;
  if (!modifier || event.altKey) {
    return null;
  }
  // macOS 上 Ctrl 留给终端与编辑器,不参与缩放
  if (isMac && event.ctrlKey) {
    return null;
  }
  switch (event.key) {
    case "-":
      return "out";
    case "=":
    case "+":
      return "in";
    case "0":
      return "reset";
    default:
      return null;
  }
}

/** 组合键盘事件与环境条件(终端/已被消费/托盘弹窗),得到最终要执行的缩放动作。 */
export function resolveUiZoomAction(
  event: UiZoomKeyEvent,
  context: UiZoomKeyContext,
): UiZoomAction | null {
  if (context.trayPopup || context.consumed || context.inTerminal) {
    return null;
  }
  return matchUiZoomShortcut(event, context.isMac);
}
