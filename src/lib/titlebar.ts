/**
 * 标题栏布局决策(纯函数,便于单测)。
 *
 * RepoMeow 的窗口装饰按平台分两套:
 * - Windows/Linux:`src-tauri/tauri.conf.json` 的 `decorations: false`,标题栏完全自绘,
 *   右侧自带最小化/最大化/关闭三个按钮。
 * - macOS:`src-tauri/tauri.macos.conf.json` 覆写为 `decorations: true` +
 *   `titleBarStyle: Overlay` + `hiddenTitle: true`,窗口保留系统圆角与阴影,左上角由系统
 *   绘制红黄绿交通灯;前端标题栏只保留业务控件(tab 条、报告/设置/更新入口)。
 *
 * 因此 macOS 上前端需要:(1) 让出交通灯占用的左侧空间;(2) 不再渲染自绘窗口按钮;
 * (3) TitleBar 组件不重复处理双击缩放(见下)。
 *
 * 注意 `app.windows` 是数组,平台覆盖文件按 JSON Merge Patch(RFC 7396)整体替换数组元素,
 * 所以 `tauri.macos.conf.json` 里重述了尺寸等公共键;改动主配置的窗口尺寸时要同步这一份。
 *
 * 整页缩放(`composables/useUiZoom.ts` 的 `setZoom`)放大的是 WebView 里的 CSS px,
 * 标题栏高度与左内边距都随之前后变化,而系统交通灯是固定 14pt 的逻辑尺寸、位置只由
 * 构建期的 `trafficLightPosition` 决定(运行期 Tauri/JS 无入口)。所以这里额外给出
 * 两个与缩放倍率相关的量:
 * - {@link macosLeadInsetPx}:左内边距按倍率反算,保证内容永不压到交通灯右边缘;
 * - {@link macosTitlebarHeightPt}:标题栏在屏幕上的实际高度(pt),交给后端
 *   `sync_macos_traffic_lights` 把三个按钮垂直居中(见 commands/window.rs)。
 * 按钮本体不缩放(成员已明确不需要):只调标题栏几何与按钮位置。
 */

/** Windows 风格自绘标题栏的左内边距(12px,Tailwind 的 pl-3)。 */
export const TITLEBAR_EDGE_INSET_PX = 12;

/** 标题栏的 CSS 高度(px),与 `src/style.css` 的 `--titlebar-height: 2.25rem` 对应。 */
export const TITLEBAR_HEIGHT_CSS_PX = 36;

/**
 * macOS 交通灯的窗口坐标几何(逻辑 pt,由 `trafficLightPosition: {x:16, y:20}` 决定):
 * close 16..30、mini 39..53、zoom 62..76,每个 14×14,按钮间距 23。
 * 页面缩放不改变这些(pt),改变的是它们与 CSS px 的换算关系。
 */
export const MACOS_TRAFFIC_LIGHT_START_X_PT = 16,
  MACOS_TRAFFIC_LIGHT_SPACING_PT = 23,
  MACOS_TRAFFIC_LIGHT_SIZE_PT = 14,
  /** 最后一个是 zoom,右边缘 = 起点 + 2×间距 + 按钮宽 = 16 + 46 + 14 */
  MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT =
    MACOS_TRAFFIC_LIGHT_START_X_PT +
    2 * MACOS_TRAFFIC_LIGHT_SPACING_PT +
    MACOS_TRAFFIC_LIGHT_SIZE_PT;

/**
 * macOS 上给原生交通灯预留的最小左侧间距(px,100% 时的基准值)。
 * 实测:交通灯右边缘 76pt,留到 80px 让 tab 条从绿灯右侧 4px 起,不会被压住。
 * 100% 时就是它;更低倍率下 {@link macosLeadInsetPx} 会按 76pt 反算出更大的 CSS 值,
 * 更高倍率下交通灯占的 CSS px 变少,仍保持 80px(不再收紧,留白更充裕)。
 * 全屏时不做收放:系统全屏下标题栏自动隐藏、鼠标移到顶边才浮出交通灯(位置不变),
 * 一旦收成 12px,浮出的交通灯就会盖住 tab 条;80px 的空隙在业务上没有成本。
 */
export const MACOS_TRAFFIC_LIGHT_INSET_PX = 80;

export interface TitleBarLayout {
  /** 是否渲染自绘的最小化/最大化/关闭按钮 */
  showWindowControls: boolean;
  /** 双击自绘拖拽区是否由前端调用 toggleMaximize */
  handleDragRegionDblClick: boolean;
  /** 标题栏左内边距(px) */
  leadInsetPx: number;
}

/** 页面缩放倍率(1 = 100%);非法值按 100% 处理,避免把 NaN 传进布局与 IPC。 */
function safeFactor(zoomPercent: number): number {
  const factor = zoomPercent / 100;
  return Number.isFinite(factor) && factor > 0 ? factor : 1;
}

/**
 * macOS 标题栏的左内边距(CSS px):保证渲染后的 ≥ 交通灯右边缘(pt)。
 *
 * 页面缩放把 CSS px 放大了 `factor` 倍(1 CSS px = factor 个 pt),所以 100% 之外
 * 80px 的固定留白在缩小档位会不够(50% 时只剩 40pt,压住 16..76pt 的交通灯);
 * 这里按「右边缘 / 倍率」反算,50% → 152px、90% → 85px、100% 及以上 → 80px。
 * 只改内边距,不反缩放 tab 条与图标按钮(成员明确否掉了那套方案)。
 */
export function macosLeadInsetPx(zoomPercent: number): number {
  const needed = Math.ceil(MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT / safeFactor(zoomPercent));
  return Math.max(MACOS_TRAFFIC_LIGHT_INSET_PX, needed);
}

/**
 * 代码心跳独立浮窗在 macOS 悬浮工具栏左侧的安全内边距(CSS px):
 * 交通灯右边缘 76pt 之外再留 8pt 呼吸间隙,即 100% 时 84px;低倍率缩放按倍率反算,
 * 保证 50% 等档位下屏幕上的实际留白仍 ≥ 84pt,模式切换组不会压到交通灯。
 */
export const MACOS_CODE_PULSE_TRAFFIC_LIGHT_GAP_PT = 8;
export function macosCodePulseLeadInsetPx(zoomPercent: number): number {
  const minInsetPt = MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT + MACOS_CODE_PULSE_TRAFFIC_LIGHT_GAP_PT;
  return Math.max(minInsetPt, Math.ceil(minInsetPt / safeFactor(zoomPercent)));
}

/**
 * 代码心跳浮窗悬浮工具栏切换到紧凑形态的容器宽度阈值(CSS px)。
 * 非紧凑形态下 macOS 双按钮文字模式组约 120px + 右侧置顶/关闭约 58px，加上 84px 左安全距
 * 后需要 ~270px 才不拥挤，留到 300px 阈值保证常见窗口宽度也不换行。
 */
export const CODE_PULSE_TOOLBAR_COMPACT_BREAKPOINT_PX = 300;

/** 紧凑工具栏右侧内边距（对应 pr-1 的 4px，与内联 paddingLeft 搭配）。 */
export const CODE_PULSE_COMPACT_RIGHT_INSET_PX = 4;
/** 紧凑模式单图标按钮组外框宽度（size-6 按钮 24px + 两侧 p-0.5 各 2px）。 */
export const CODE_PULSE_COMPACT_MODE_WIDTH_PX = 28;
/** 紧凑模式单个置顶/关闭按钮宽度（Button size="icon-xs" 为 size-6）。 */
export const CODE_PULSE_COMPACT_ACTION_BUTTON_PX = 24;

export function isCodePulseCompactToolbar(widthCssPx: number): boolean {
  return !(widthCssPx >= CODE_PULSE_TOOLBAR_COMPACT_BREAKPOINT_PX);
}

export interface CodePulseCompactToolbarFit {
  leadInsetPx: number;
  rightInsetPx: number;
  availableContentPx: number;
  modeWidthPx: number;
  actionsWidthPx: number;
  /** 模式图标与右侧按钮组各自都能放进可用内容宽度（配合 flex-wrap 分行渲染）。 */
  fits: boolean;
}

/**
 * 核算紧凑工具栏在指定容器宽度下的单行/分行几何预算：
 * 外层 .code-pulse-toolbar 在窄宽度开启 flex-wrap，模式组与右侧按钮组各自作为 flex item，
 * 放不下时右侧按钮组（ml-auto）换到下一行并贴右对齐，所有行均从 leadInsetPx 之后开始，
 * 因此既不压交通灯安全区，也不溢出窗口右边缘。
 */
export function codePulseCompactToolbarFit(
  containerWidthPx: number,
  leadInsetPx: number,
): CodePulseCompactToolbarFit {
  const rightInsetPx = CODE_PULSE_COMPACT_RIGHT_INSET_PX,
    width = Number.isFinite(containerWidthPx) ? Math.max(0, containerWidthPx) : 0,
    availableContentPx = Math.max(0, width - leadInsetPx - rightInsetPx),
    modeWidthPx = CODE_PULSE_COMPACT_MODE_WIDTH_PX,
    actionsWidthPx = CODE_PULSE_COMPACT_ACTION_BUTTON_PX * 2;
  return {
    leadInsetPx,
    rightInsetPx,
    availableContentPx,
    modeWidthPx,
    actionsWidthPx,
    fits: modeWidthPx <= availableContentPx && actionsWidthPx <= availableContentPx,
  };
}

/**
 * macOS 标题栏在屏幕上的实际高度(pt):`--titlebar-height` 的 CSS px × 缩放倍率。
 * 后端 `sync_macos_traffic_lights` 用它设置交通灯容器高度并把按钮垂直居中。
 */
export function macosTitlebarHeightPt(zoomPercent: number): number {
  return TITLEBAR_HEIGHT_CSS_PX * safeFactor(zoomPercent);
}

/**
 * 交通灯垂直中心到标题栏顶边的距离(pt)。容器高度 = 标题栏高度、按钮在容器内居中,
 * 因此两条中线必然重合(守护「缩放时不偏离中线」这条验收标准)。
 */
export function macosTrafficLightCenterFromTopPt(zoomPercent: number): number {
  return macosTitlebarHeightPt(zoomPercent) / 2;
}

/**
 * @param macOS 运行平台是否为 macOS(见 `lib/platform.ts`)
 * @param zoomPercent 整页界面缩放百分比(50–200,默认 100,见 `lib/zoom.ts`)
 */
export function resolveTitleBarLayout({
  macOS,
  zoomPercent = 100,
}: {
  macOS: boolean;
  zoomPercent?: number;
}): TitleBarLayout {
  if (!macOS) {
    return {
      showWindowControls: true,
      handleDragRegionDblClick: true,
      leadInsetPx: TITLEBAR_EDGE_INSET_PX,
    };
  }
  return {
    // 交通灯已由系统绘制;自绘按钮会与它们重复,且「红点在左、关闭在右」不符合 macOS 习惯
    showWindowControls: false,
    // 原生手势层或 WebView 输入路径已处理 macOS 双击，组件再次切换会互相抵消
    handleDragRegionDblClick: false,
    leadInsetPx: macosLeadInsetPx(zoomPercent),
  };
}
