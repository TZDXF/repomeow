import type { CodePulseCandle, CodePulseSeries } from "@/types";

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
