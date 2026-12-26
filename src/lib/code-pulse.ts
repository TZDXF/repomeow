import type {
  CodePulseCandle,
  CodePulseMarker,
  CodePulseMarkerKind,
  CodePulseSeries,
} from "@/types";

export const UP_COLOR = "#10b981";
export const DOWN_COLOR = "#f43f5e";

/** 默认时间窗：最近 30 分钟 */
export const DEFAULT_WINDOW_SPAN_MS = 30 * 60_000;
/** 离散时间跨度档位：15m / 30m / 1h / 3h */
export const WINDOW_SPAN_PRESETS_MS = [
  15 * 60_000,
  DEFAULT_WINDOW_SPAN_MS,
  60 * 60_000,
  3 * 60 * 60_000,
] as const;
/** split 模式「最近活跃」判定回看阈值（30 分钟） */
export const ACTIVE_WORKTREE_LOOKBACK_MS = 30 * 60_000;

export function spanPresetLabel(spanMs: number): string {
  if (spanMs % (60 * 60_000) === 0) {
    return `${spanMs / (60 * 60_000)}h`;
  }
  return `${Math.round(spanMs / 60_000)}m`;
}

/** 后端 1m 基础桶在前端按档位聚合为均匀展示桶（对齐整周期边界）。 */
export const DISPLAY_BUCKET_SIZES_MS = {
  1: 60_000,
  2: 2 * 60_000,
  5: 5 * 60_000,
} as const;

export function displayBucketSizeMs(spanMs: number): number {
  if (spanMs <= 30 * 60_000) {
    return DISPLAY_BUCKET_SIZES_MS[1];
  }
  if (spanMs <= 60 * 60_000) {
    return DISPLAY_BUCKET_SIZES_MS[2];
  }
  return DISPLAY_BUCKET_SIZES_MS[5];
}

/**
 * 标准 OHLC 聚合：open 取首、close 取尾、high 取 max、low 取 min、added/removed 求和，
 * timestampMs 取整周期对齐的展示桶起点，保证相邻桶中心距不小于 bucketMs。
 */
export function aggregateCandlesToBuckets(
  candles: CodePulseCandle[],
  bucketMs: number,
): CodePulseCandle[] {
  const buckets = new Map<number, CodePulseCandle[]>();
  for (const c of candles) {
    const start = Math.floor(c.timestampMs / bucketMs) * bucketMs,
      list = buckets.get(start);
    if (list) {
      list.push(c);
    } else {
      buckets.set(start, [c]);
    }
  }
  return [...buckets.entries()]
    .sort((a, b) => a[0] - b[0])
    .map(([bucketStart, list]) => {
      let high = Number.NEGATIVE_INFINITY,
        low = Number.POSITIVE_INFINITY,
        added = 0,
        removed = 0;
      for (const c of list) {
        high = Math.max(high, c.high);
        low = Math.min(low, c.low);
        added += c.added;
        removed += c.removed;
      }
      return {
        timestampMs: bucketStart,
        open: list[0].open,
        close: list[list.length - 1].close,
        low,
        high,
        added,
        removed,
      };
    });
}

/** ECharts candlestick 数据格式：[时间, 开, 收, 低, 高]；默认以首桶 open 为基线只表达相对变化。 */
export function toCandlestickValues(
  candles: CodePulseCandle[],
  baseline = candles[0]?.open ?? 0,
): number[][] {
  return candles.map((c) => [
    c.timestampMs,
    c.open - baseline,
    c.close - baseline,
    c.low - baseline,
    c.high - baseline,
  ]);
}

export function signedLines(value: number): string {
  if (value > 0) {
    return `+${value.toLocaleString()}`;
  }
  if (value < 0) {
    return `−${Math.abs(value).toLocaleString()}`;
  }
  return "0";
}

/** 选中的序列可能因 worktree 被删除而消失，此时回退到合计序列。 */
export function resolveSeries(
  series: CodePulseSeries[],
  selectedId: string,
): CodePulseSeries | undefined {
  return series.find((item) => item.id === selectedId) ?? series[0];
}

export const MARKER_COLORS: Record<CodePulseMarkerKind, string> = {
  commit: "#3b82f6",
  branch: "#8b5cf6",
  merge: "#6366f1",
  pull: "#06b6d4",
  rebase: "#f59e0b",
  reset: "#ef4444",
  tag: "#14b8a6",
  worktree_add: "#22c55e",
  worktree_remove: "#64748b",
  surge: "#ec4899",
};

export const MARKER_SYMBOLS: Record<CodePulseMarkerKind, string> = {
  commit: "diamond",
  branch: "triangle",
  merge: "roundRect",
  pull: "arrow",
  rebase: "rect",
  reset: "triangle",
  tag: "pin",
  worktree_add: "pin",
  worktree_remove: "roundRect",
  surge: "triangle",
};

const MARKER_PRIORITY: Record<CodePulseMarkerKind, number> = {
  worktree_add: 100,
  worktree_remove: 95,
  commit: 85,
  tag: 75,
  merge: 70,
  reset: 65,
  branch: 60,
  pull: 55,
  rebase: 50,
  surge: 40,
};

export interface PulseWindowRange {
  start: number;
  end: number;
  axisMin: number;
  axisMax: number;
}

export interface PulseViewportState {
  spanMs: number;
  /** null 表示跟随最新实时位置；有值表示用户手动平移到历史窗口末端。 */
  endMs: number | null;
}

export function createInitialViewport(spanMs: number = DEFAULT_WINDOW_SPAN_MS): PulseViewportState {
  return { spanMs, endMs: null };
}

/** 解析窗口坐标；数据不足窗口跨度时依然展示满 spanMs 宽度。 */
export function resolvePulseWindow(
  latestMs: number,
  earliestMs: number,
  spanMs: number,
  windowEndMs: number | null,
): PulseWindowRange {
  const end = windowEndMs ?? latestMs;
  const start = end - spanMs;
  const axisMin = Math.min(earliestMs, start);
  // 右侧留 2% 余量，避免最新蜡烛紧贴时间轴右边缘；同时保证窗口完整落在轴域内。
  const axisMax = Math.max(latestMs, end) + Math.max(500, Math.round(spanMs * 0.02));
  return { start, end, axisMin, axisMax };
}

/** 用户拖拽/滚轮平移后更新视口：跨度固定不变，滑回最新位置则恢复跟随。 */
export function applyPanToViewport(
  state: PulseViewportState,
  nextEndMs: number,
  latestMs: number,
): PulseViewportState {
  const tolerance = Math.max(2_000, Math.round(state.spanMs * 0.01));
  const following = nextEndMs >= latestMs - tolerance;
  return {
    spanMs: state.spanMs,
    endMs: following ? null : nextEndMs,
  };
}

/** 切换离散时间跨度档位：跟随最新时保持跟随，浏览历史时保持历史锚点。 */
export function applySpanPreset(state: PulseViewportState, nextSpanMs: number): PulseViewportState {
  return { spanMs: nextSpanMs, endMs: state.endMs };
}

export function latestPulseTimestamp(
  series: CodePulseSeries[],
  markers: CodePulseMarker[],
  fallbackMs: number,
): number {
  let latest = fallbackMs;
  for (const item of series) {
    const last = item.candles[item.candles.length - 1];
    if (last) {
      latest = Math.max(latest, last.timestampMs);
    }
  }
  for (const marker of markers) {
    latest = Math.max(latest, marker.timestampMs);
  }
  return latest;
}

export function earliestPulseTimestamp(
  series: CodePulseSeries[],
  markers: CodePulseMarker[],
  fallbackMs: number,
): number {
  let earliest = Number.POSITIVE_INFINITY;
  for (const item of series) {
    const first = item.candles[0];
    if (first) {
      earliest = Math.min(earliest, first.timestampMs);
    }
  }
  for (const marker of markers) {
    earliest = Math.min(earliest, marker.timestampMs);
  }
  return Number.isFinite(earliest) ? earliest : fallbackMs;
}

/**
 * 过滤 split 模式展示的活跃 worktree：
 * - 在当前可视时间窗内，或最近活跃阈值（30 分钟）内有代码增删蜡烛（排除初始零变动占位蜡烛），
 *   或有归属该 worktree 的事件节点（如 worktree_add 刚创建尚未产生提交）即视为活跃。
 * - 返回纯 worktree 序列（不含 id === "all" 的合计序列），序列数量与 x 轴时间范围无关。
 */
export function filterActiveWorktrees(
  allSeries: CodePulseSeries[],
  markers: CodePulseMarker[],
  windowStart: number,
  windowEnd: number,
): CodePulseSeries[] {
  const worktrees = allSeries.filter((item) => item.id !== "all");
  if (!worktrees.length) {
    return allSeries.slice(0, 1);
  }
  const latestTime = Math.max(windowEnd, latestPulseTimestamp(worktrees, markers, windowEnd));
  const recentStart = latestTime - ACTIVE_WORKTREE_LOOKBACK_MS;
  const rangeStart = Math.min(windowStart, recentStart);

  return worktrees.filter((item) => {
    const hasChurn = item.candles.some(
      (c) =>
        c.timestampMs >= rangeStart && c.timestampMs <= windowEnd && (c.added > 0 || c.removed > 0),
    );
    if (hasChurn) {
      return true;
    }
    const path = item.path ?? item.id;
    return markers.some(
      (marker) =>
        marker.worktreePath === path &&
        marker.timestampMs >= rangeStart &&
        marker.timestampMs <= windowEnd,
    );
  });
}

export interface CodePulseMarkerCluster {
  key: string;
  timestampMs: number;
  primary: CodePulseMarker;
  markers: CodePulseMarker[];
  laneIndex: number;
  laneY: number;
}

/** 事件标记带使用的 y 轴坐标（挂在隐藏 0–100 副 y 轴上，位于蜡烛上方预留的头部空间）。 */
export const MARKER_LANE_Y = [90, 77] as const;
export const COMPACT_MARKER_LANE_Y = [90] as const;

/**
 * 将时间接近的事件聚合为簇，避免徽章互相盖住；按类型优先级分配 1–2 条横向车道。
 * worktree 新增等关键事件优先级最高，优先占据顶层车道与标签位置。
 */
export function buildMarkerClusters(
  markers: CodePulseMarker[],
  windowStart: number,
  windowEnd: number,
  spanMs: number,
  isCompact: boolean,
): CodePulseMarkerCluster[] {
  const inWindow = markers
    .filter((m) => m.timestampMs >= windowStart && m.timestampMs <= windowEnd)
    .sort((a, b) => a.timestampMs - b.timestampMs || a.id.localeCompare(b.id));
  const clusterGapMs = spanMs / (isCompact ? 26 : 44),
    groups: CodePulseMarker[][] = [];
  for (const marker of inWindow) {
    const current = groups[groups.length - 1];
    if (current && marker.timestampMs - current[current.length - 1].timestampMs <= clusterGapMs) {
      current.push(marker);
    } else {
      groups.push([marker]);
    }
  }
  const laneYs: readonly number[] = isCompact ? COMPACT_MARKER_LANE_Y : MARKER_LANE_Y,
    laneGapMs = spanMs / (isCompact ? 18 : 24),
    laneLastX = laneYs.map(() => Number.NEGATIVE_INFINITY);
  const clusters: CodePulseMarkerCluster[] = groups.map((group) => {
    const sortedByPriority = [...group].sort(
        (a, b) =>
          MARKER_PRIORITY[b.kind] - MARKER_PRIORITY[a.kind] ||
          a.timestampMs - b.timestampMs ||
          a.id.localeCompare(b.id),
      ),
      primary = sortedByPriority[0];
    return {
      key: group.map((m) => m.id).join(":"),
      timestampMs: primary.timestampMs,
      primary,
      markers: group,
      laneIndex: 0,
      laneY: laneYs[0],
    };
  });
  const anchorXOf = (cluster: (typeof clusters)[number]) => cluster.markers[0].timestampMs,
    placementOrder = [...clusters].sort(
      (a, b) =>
        MARKER_PRIORITY[b.primary.kind] - MARKER_PRIORITY[a.primary.kind] ||
        anchorXOf(a) - anchorXOf(b) ||
        a.key.localeCompare(b.key),
    );
  for (const cluster of placementOrder) {
    const anchorX = anchorXOf(cluster),
      found = laneLastX.findIndex(
        (lastX, index) => anchorX - lastX >= laneGapMs || index === laneYs.length - 1,
      ),
      lane = found >= 0 ? found : laneYs.length - 1;
    cluster.laneIndex = lane;
    cluster.laneY = laneYs[lane];
    laneLastX[lane] = Math.max(laneLastX[lane], anchorX);
  }
  return clusters.sort((a, b) => a.timestampMs - b.timestampMs || a.key.localeCompare(b.key));
}

export interface CodePulseMarkerPoint {
  value: [number, number];
  marker: CodePulseMarker;
  markers: CodePulseMarker[];
  count: number;
  symbol: string;
  symbolSize: number;
  itemStyle: {
    color: string;
    borderColor: string;
    borderWidth: number;
    shadowBlur: number;
    shadowColor: string;
    shadowOffsetY: number;
  };
  label: {
    show: boolean;
    position: string;
    distance: number;
    formatter: string;
    color: string;
    backgroundColor: string;
    borderColor: string;
    borderWidth: number;
    fontSize: number;
    fontWeight: number;
    lineHeight: number;
    padding: number[];
    borderRadius: number;
  };
}

export function truncateLabel(text: string, maxChars: number): string {
  const trimmed = text.trim();
  return trimmed.length > maxChars ? `${trimmed.slice(0, Math.max(1, maxChars - 1))}…` : trimmed;
}

export interface CodePulseThemeColors {
  axis: string;
  border: string;
  splitLine: string;
  surface: string;
  popover: string;
  popoverForeground: string;
}

export interface CodePulseLabels {
  open: string;
  close: string;
  high: string;
  low: string;
  netChange: string;
  lastChurn: string;
  ohlcHint: string;
  markersLabel: string;
  markerKind: (kind: CodePulseMarkerKind) => string;
  markerBadge: (kind: CodePulseMarkerKind) => string;
  formatTime: (ts: number) => string;
}

export interface BuildCodePulseOptionInput {
  series: CodePulseSeries[];
  markers: CodePulseMarker[];
  isSplit: boolean;
  isCompact: boolean;
  spanMs: number;
  window: PulseWindowRange;
  /** 跨度档位控件位于图表底部文档流中（独立浮窗），网格顶部无需为其预留悬浮控件高度。 */
  spanControlsInFlow?: boolean;
  theme: CodePulseThemeColors;
  labels: CodePulseLabels;
  seriesTitle: (series: CodePulseSeries) => string;
  seriesColors: readonly string[];
}

export const SERIES_COLORS: readonly string[] = [
  "#10b981",
  "#6366f1",
  "#f59e0b",
  "#ec4899",
  "#06b6d4",
  "#8b5cf6",
  "#ef4444",
  "#84cc16",
];

function abbrevValue(value: number): string {
  const rounded = Math.round(value),
    abs = Math.abs(rounded);
  if (abs >= 1_000) {
    return `${Math.round(rounded / 1000)}k`;
  }
  return String(rounded);
}

export function escapePulseHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function buildMarkerPointsFromClusters(
  clusters: CodePulseMarkerCluster[],
  isCompact: boolean,
  theme: CodePulseThemeColors,
  labels: CodePulseLabels,
): CodePulseMarkerPoint[] {
  return clusters.map((cluster) => {
    const kind = cluster.primary.kind,
      color = MARKER_COLORS[kind],
      isKeyWorktree = kind === "worktree_add" || kind === "worktree_remove",
      badge = labels.markerBadge(kind);
    let symbolSize = isCompact ? 14 : 17;
    if (isCompact && isKeyWorktree) {
      symbolSize = 20;
    } else if (!isCompact && kind === "worktree_add") {
      symbolSize = 24;
    } else if (!isCompact && (kind === "worktree_remove" || kind === "commit")) {
      symbolSize = 19;
    }
    let labelText = badge;
    if (cluster.markers.length > 1) {
      labelText = `+${cluster.markers.length}`;
    } else if (kind === "worktree_add") {
      labelText = `+ ${truncateLabel(cluster.primary.branch || cluster.primary.detail || badge, 12)}`;
    } else if (kind === "commit" && !isCompact) {
      labelText = `${badge} ${truncateLabel(cluster.primary.detail, 8)}`;
    }
    return {
      value: [cluster.timestampMs, cluster.laneY],
      marker: cluster.primary,
      markers: cluster.markers,
      count: cluster.markers.length,
      symbol: MARKER_SYMBOLS[kind],
      symbolSize,
      itemStyle: {
        color,
        borderColor: theme.surface,
        borderWidth: 2,
        shadowBlur: 6,
        shadowColor: "rgba(0,0,0,0.24)",
        shadowOffsetY: 1,
      },
      label: {
        show: !isCompact || isKeyWorktree || cluster.markers.length > 1,
        position: "right",
        distance: 5,
        formatter: labelText,
        color: "#ffffff",
        backgroundColor: color,
        borderColor: theme.surface,
        borderWidth: 1,
        fontSize: isCompact ? 9 : 10,
        fontWeight: 700,
        lineHeight: 13,
        padding: isCompact ? [1, 4] : [2, 5],
        borderRadius: 4,
      },
    };
  });
}

function markerListHtml(
  markers: CodePulseMarker[],
  theme: CodePulseThemeColors,
  labels: CodePulseLabels,
): string {
  if (!markers.length) {
    return "";
  }
  const rows = markers
    .map((marker) => {
      const branch = marker.branch
          ? ` <span style="color:${theme.axis};font-size:10px">@${escapePulseHtml(marker.branch)}</span>`
          : "",
        path = marker.worktreePath
          ? `<div style="margin:1px 0 0 10px;color:${theme.axis};font-size:10px;overflow-wrap:anywhere">${escapePulseHtml(marker.worktreePath)}</div>`
          : "",
        detail = marker.detail
          ? `<span style="overflow-wrap:anywhere"> ${escapePulseHtml(marker.detail)}</span>`
          : "";
      return `<div style="margin:3px 0;line-height:1.35;overflow-wrap:anywhere"><span style="display:inline-block;width:8px;height:8px;border-radius:50%;background:${MARKER_COLORS[marker.kind]};margin-right:4px"></span><b>${escapePulseHtml(labels.markerKind(marker.kind))}</b>${detail}${branch} <span style="color:${theme.axis};font-size:10px;margin-left:4px">${escapePulseHtml(labels.formatTime(marker.timestampMs))}</span>${path}</div>`;
    })
    .join("");
  return `<div style="margin-top:5px;padding-top:4px;border-top:1px solid ${theme.border}">${rows}</div>`;
}

interface TooltipParamItem {
  seriesId?: string;
  seriesName?: string;
  seriesType?: string;
  seriesIndex?: number;
  marker?: string;
  dataIndex?: number;
  value?: unknown;
  data?: unknown;
}

function itemClusterMarkers(data: unknown): CodePulseMarker[] {
  if (data && typeof data === "object" && "markers" in data) {
    const list = (data as { markers?: CodePulseMarker[] }).markers;
    if (Array.isArray(list)) {
      return list;
    }
  }
  return [];
}

/** 十字准星 tooltip：展示该桶 OHLC / 增删与全部命中事件节点的完整信息。 */
export function renderCodePulseTooltip(
  params: unknown,
  context: {
    candles: CodePulseCandle[];
    isSplit: boolean;
    series: CodePulseSeries[];
    theme: CodePulseThemeColors;
    labels: CodePulseLabels;
  },
): string {
  const items = (Array.isArray(params) ? params : [params]) as TooltipParamItem[],
    uniqueMarkers = [
      ...new Map(
        items
          .flatMap((item) => itemClusterMarkers(item.data))
          .map((marker) => [marker.id, marker] as const),
      ).values(),
    ].sort((a, b) => a.timestampMs - b.timestampMs),
    markerHtml = markerListHtml(uniqueMarkers, context.theme, context.labels),
    normalItems = items.filter(
      (item) =>
        itemClusterMarkers(item.data).length === 0 &&
        (item.seriesType === "candlestick" || item.seriesType === "line"),
    ),
    firstValue = normalItems.find((item) => Array.isArray(item.value))?.value,
    ts =
      (Array.isArray(firstValue) ? Number(firstValue[0]) : undefined) ??
      uniqueMarkers[0]?.timestampMs ??
      context.candles[0]?.timestampMs;

  if (context.isSplit) {
    const rows = normalItems
      .map((item) => {
        const value = Array.isArray(item.value) ? Number(item.value[1]) : 0,
          seriesIndex = item.seriesIndex ?? 0,
          matched = context.series[seriesIndex],
          fullName = matched ? matched.branch || matched.label : (item.seriesName ?? "");
        return `<div style="display:flex;align-items:baseline;justify-content:space-between;gap:12px"><span style="min-width:0;overflow-wrap:anywhere">${item.marker ?? ""}${escapePulseHtml(fullName)}</span><b style="flex-shrink:0">${signedLines(value)}</b></div>`;
      })
      .join("");
    if (!rows && !markerHtml) {
      return "";
    }
    return `<div style="font-weight:600;margin-bottom:3px">${escapePulseHtml(context.labels.formatTime(ts))}</div>${rows}${markerHtml}`;
  }

  const candleItem = normalItems.find((item) => item.seriesType === "candlestick"),
    index = candleItem?.dataIndex ?? -1,
    candle = index >= 0 ? context.candles[index] : undefined;
  if (!candle && !markerHtml) {
    return "";
  }
  const baseline = context.candles[0]?.open ?? 0;
  if (!candle) {
    return `<div style="font-weight:600">${escapePulseHtml(context.labels.formatTime(ts))}</div>${markerHtml}`;
  }
  const delta = candle.close - candle.open,
    rel = (v: number) => signedLines(v - baseline),
    row = (label: string, valueHtml: string) =>
      `<div style="display:flex;justify-content:space-between;gap:16px"><span style="color:${context.theme.axis}">${escapePulseHtml(label)}</span><b>${valueHtml}</b></div>`,
    churnHtml = `<span style="color:${UP_COLOR}">+${candle.added.toLocaleString()}</span> / <span style="color:${DOWN_COLOR}">−${candle.removed.toLocaleString()}</span>`;
  let deltaColor: string | undefined;
  if (delta > 0) {
    deltaColor = UP_COLOR;
  } else if (delta < 0) {
    deltaColor = DOWN_COLOR;
  }
  return (
    [
      `<div style="font-weight:600;margin-bottom:3px">${escapePulseHtml(context.labels.formatTime(candle.timestampMs))}</div>`,
      row(context.labels.open, rel(candle.open)),
      row(context.labels.close, rel(candle.close)),
      row(context.labels.high, rel(candle.high)),
      row(context.labels.low, rel(candle.low)),
      row(
        context.labels.netChange,
        `<b${deltaColor ? ` style="color:${deltaColor}"` : ""}>${signedLines(delta)}</b>`,
      ),
      row(context.labels.lastChurn, churnHtml),
      `<div style="margin-top:4px;color:${context.theme.axis};font-size:10px">${escapePulseHtml(context.labels.ohlcHint)}</div>`,
    ].join("") + markerHtml
  );
}

/**
 * 构建代码心跳 ECharts option：
 * - merged 为原生 candlestick（阳线浅色/背景空心 + 实色边框，阴线实色填充），叠加隐藏副 y 轴顶部事件标记带；
 * - x 轴为纯时间轴（min/max 限定总时间域），dataZoom 用 startValue/endValue + 等值 min/maxValueSpan 固定窗口跨度；
 * - inside 不能用 zoomLock:true（ECharts 会将其归为 move-only 而不绑滚轮），改以 zoomLock:false +
 *   minValueSpan=maxValueSpan 锁定跨度，滚轮仅平移（moveOnMouseWheel:true, zoomOnMouseWheel:false）且拖拽平移生效；
 *   slider 自身仍保留 zoomLock:true 与等值跨度约束。
 */
function pulseGridTop(isCompact: boolean, spanControlsInFlow: boolean): number {
  if (spanControlsInFlow) {
    return isCompact ? 24 : 28;
  }
  return isCompact ? 32 : 44;
}

export function buildCodePulseOption(input: BuildCodePulseOptionInput) {
  const {
      series,
      markers,
      isSplit,
      isCompact,
      spanMs,
      window: timeWindow,
      theme,
      labels,
      seriesTitle,
      seriesColors,
    } = input,
    bucketMs = displayBucketSizeMs(spanMs),
    mergedSeries = series[0],
    displayCandles = aggregateCandlesToBuckets(mergedSeries?.candles ?? [], bucketMs),
    displaySeriesList = series.map((item) => aggregateCandlesToBuckets(item.candles, bucketMs)),
    baselines = displaySeriesList.map((item) => item[0]?.open ?? 0),
    clusters = buildMarkerClusters(markers, timeWindow.start, timeWindow.end, spanMs, isCompact),
    markerPoints = buildMarkerPointsFromClusters(clusters, isCompact, theme, labels),
    insideZoom: Record<string, unknown> = {
      type: "inside",
      xAxisIndex: 0,
      filterMode: "none",
      startValue: timeWindow.start,
      endValue: timeWindow.end,
      minValueSpan: spanMs,
      maxValueSpan: spanMs,
      zoomLock: false,
      moveOnMouseDown: true,
      moveOnMouseMove: true,
      moveOnMouseWheel: true,
      zoomOnMouseWheel: false,
      preventDefaultMouseMove: false,
    };

  const dataZoom: Record<string, unknown>[] = isCompact
    ? [insideZoom]
    : [
        insideZoom,
        {
          type: "slider",
          xAxisIndex: 0,
          filterMode: "none",
          startValue: timeWindow.start,
          endValue: timeWindow.end,
          minValueSpan: spanMs,
          maxValueSpan: spanMs,
          zoomLock: true,
          brushSelect: false,
          showDetail: false,
          height: 10,
          bottom: 2,
          borderColor: "transparent",
          backgroundColor: "transparent",
          fillerColor: "rgba(16,185,129,0.16)",
          handleStyle: { color: UP_COLOR, borderColor: theme.surface, borderWidth: 1 },
          moveHandleSize: 5,
          moveHandleStyle: { color: UP_COLOR },
          emphasis: { moveHandleStyle: { color: UP_COLOR } },
          dataBackground: {
            lineStyle: { color: theme.axis, opacity: 0.4 },
            areaStyle: { color: theme.axis, opacity: 0.08 },
          },
          selectedDataBackground: {
            lineStyle: { color: UP_COLOR, opacity: 0.5 },
            areaStyle: { color: UP_COLOR, opacity: 0.14 },
          },
        },
      ];

  return {
    animationDuration: 160,
    animationDurationUpdate: 120,
    grid: {
      left: 8,
      right: 14,
      top: pulseGridTop(isCompact, Boolean(input.spanControlsInFlow)),
      bottom: isCompact ? 8 : 22,
      containLabel: true,
    },
    tooltip: {
      trigger: "axis",
      confine: true,
      enterable: true,
      extraCssText:
        "max-width:calc(100vw - 32px);max-height:calc(100% - 8px);overflow:auto;box-sizing:border-box",
      axisPointer: {
        type: isSplit ? "line" : "cross",
        lineStyle: { color: theme.axis, opacity: 0.5 },
        crossStyle: { color: theme.axis, opacity: 0.5 },
        label: { show: false },
      },
      backgroundColor: theme.popover,
      borderColor: theme.border,
      textStyle: {
        color: theme.popoverForeground,
        fontSize: isCompact ? 11 : 12,
      },
      formatter: (params: unknown) =>
        renderCodePulseTooltip(params, {
          candles: displayCandles,
          isSplit,
          series,
          theme,
          labels,
        }),
    },
    xAxis: {
      type: "time",
      min: timeWindow.axisMin,
      max: timeWindow.axisMax,
      axisTick: { show: false },
      axisLine: { lineStyle: { color: theme.border } },
      axisLabel: {
        color: theme.axis,
        hideOverlap: true,
        fontSize: isCompact ? 10 : 11,
      },
      splitLine: { show: false },
    },
    yAxis: [
      {
        type: "value",
        scale: true,
        gridIndex: 0,
        minInterval: 1,
        min: (value: { min: number; max: number }) =>
          value.min - Math.max(value.max - value.min, 4) * 0.08,
        // 顶部预留 ~28% 高度给事件标记带，蜡烛/曲线不与标记重叠
        max: (value: { min: number; max: number }) =>
          value.max + Math.max(value.max - value.min, 4) * 0.42,
        axisLine: { show: false },
        axisTick: { show: false },
        axisLabel: {
          color: theme.axis,
          fontSize: isCompact ? 10 : 11,
          formatter: (v: number) => `${v > 0 ? "+" : ""}${abbrevValue(v)}`,
        },
        splitLine: {
          lineStyle: { color: theme.splitLine, type: "dashed", opacity: 0.7 },
        },
      },
      {
        type: "value",
        gridIndex: 0,
        min: 0,
        max: 100,
        show: false,
      },
    ],
    dataZoom,
    series: [
      ...(isSplit
        ? series.map((item, index) => {
            const color = seriesColors[index % seriesColors.length],
              baseline = baselines[index] ?? 0;
            return {
              id: `pulse-line-${item.id}`,
              name: seriesTitle(item),
              type: "line",
              yAxisIndex: 0,
              data: displaySeriesList[index].map((c) => [c.timestampMs, c.close - baseline]),
              showSymbol: false,
              connectNulls: true,
              lineStyle: { color, width: isCompact ? 1.4 : 1.8 },
              itemStyle: { color },
              emphasis: { focus: "series" },
            };
          })
        : [
            {
              id: "pulse-candles",
              type: "candlestick",
              yAxisIndex: 0,
              data: toCandlestickValues(displayCandles),
              // 不指定固定像素 barWidth：均匀桶下由 ECharts 按桶间距自适应（默认 ≤ 桶间距一半），
              // barMaxWidth 仅在大间距档位封顶实体宽度，保证任何缩放下都不重叠。
              barMaxWidth: 14,
              itemStyle: {
                // 阳线空心（主题底色填充）+ 绿色实色边框；阴线实色填充
                color: theme.surface,
                color0: DOWN_COLOR,
                borderColor: UP_COLOR,
                borderColor0: DOWN_COLOR,
                borderWidth: 1.5,
              },
              emphasis: {
                itemStyle: { borderWidth: 2 },
              },
            },
          ]),
      {
        id: "pulse-markers",
        name: labels.markersLabel,
        type: "scatter",
        yAxisIndex: 1,
        data: markerPoints,
        symbolSize: (_value: unknown, params?: { data?: CodePulseMarkerPoint }) =>
          params?.data?.symbolSize ?? (isCompact ? 14 : 18),
        labelLayout: {
          hideOverlap: true,
          moveOverlap: "shiftY",
        },
        emphasis: {
          focus: "none",
          scale: 1.2,
        },
        z: 20,
      },
    ],
  };
}
