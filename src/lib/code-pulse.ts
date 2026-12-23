import type {
  CodePulseCandle,
  CodePulseMarker,
  CodePulseMarkerKind,
  CodePulseSeries,
} from "@/types";

/** ECharts candlestick 数据格式：[时间, 开, 收, 低, 高]；以首根开盘为 0，只表达相对变化。 */
export function toCandlestickValues(candles: CodePulseCandle[]): number[][] {
  const baseline = candles[0]?.close ?? 0;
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

const MARKER_SYMBOLS: Record<CodePulseMarkerKind, string> = {
  commit: "circle",
  branch: "diamond",
  merge: "roundRect",
  pull: "arrow",
  rebase: "rect",
  reset: "triangle",
  tag: "pin",
  worktree_add: "roundRect",
  worktree_remove: "roundRect",
  surge: "triangle",
};

export interface CodePulseMarkerPoint {
  value: [number, number];
  marker: CodePulseMarker;
  symbol: string;
  symbolOffset: [number, number];
  itemStyle: { color: string; borderColor: string; borderWidth: number };
}

/** 取事件时刻对应的曲线收盘值（相对首根收盘的偏移），无更早蜡烛时对齐第一根。 */
export function relativeCloseAt(candles: CodePulseCandle[], timestampMs: number): number {
  if (!candles.length) {
    return 0;
  }
  let low = 0,
    high = candles.length - 1,
    found = -1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    if (candles[mid].timestampMs <= timestampMs) {
      found = mid;
      low = mid + 1;
    } else {
      high = mid - 1;
    }
  }
  const candle = candles[found >= 0 ? found : 0];
  return candle.close - candles[0].close;
}

/** 将事件落到对应 worktree（找不到时落到首条可见序列）并错开同一秒的重叠点。 */
export function buildMarkerPoints(
  seriesList: CodePulseSeries[],
  markers: CodePulseMarker[],
  isSplit: boolean,
): CodePulseMarkerPoint[] {
  const sorted = [...markers].sort(
      (a, b) => a.timestampMs - b.timestampMs || a.id.localeCompare(b.id),
    ),
    seenPerSecond = new Map<number, number>();
  return sorted.map((marker) => {
    const series =
        (isSplit && marker.worktreePath
          ? seriesList.find((item) => item.path === marker.worktreePath)
          : undefined) ?? seriesList[0],
      second = Math.floor(marker.timestampMs / 1000),
      collisionIndex = seenPerSecond.get(second) ?? 0;
    seenPerSecond.set(second, collisionIndex + 1);
    let offsetY = 0;
    if (collisionIndex > 0) {
      const step = Math.ceil(collisionIndex / 2) * 20;
      offsetY = collisionIndex % 2 === 1 ? -step : step;
    }
    return {
      value: [marker.timestampMs, relativeCloseAt(series?.candles ?? [], marker.timestampMs)],
      marker,
      symbol: MARKER_SYMBOLS[marker.kind],
      symbolOffset: [0, offsetY],
      itemStyle: {
        color: MARKER_COLORS[marker.kind],
        borderColor: "#ffffff",
        borderWidth: 1.5,
      },
    };
  });
}
