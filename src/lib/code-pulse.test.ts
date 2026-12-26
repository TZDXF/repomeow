import { describe, expect, it } from "vitest";
import type { CodePulseCandle, CodePulseMarker, CodePulseSeries } from "@/types";
import {
  DEFAULT_WINDOW_SPAN_MS,
  DOWN_COLOR,
  MARKER_COLORS,
  UP_COLOR,
  WINDOW_SPAN_PRESETS_MS,
  applyPanToViewport,
  applySpanPreset,
  buildCodePulseOption,
  buildMarkerClusters,
  buildMarkerPointsFromClusters,
  createInitialViewport,
  earliestPulseTimestamp,
  filterActiveWorktrees,
  latestPulseTimestamp,
  renderCodePulseTooltip,
  resolvePulseWindow,
  resolveSeries,
  signedLines,
  spanPresetLabel,
  toCandlestickValues,
} from "./code-pulse";

const MIN = 60_000,
  HOUR = 60 * MIN,
  T0 = 1_700_000_000_000;

const candle: CodePulseCandle = {
  timestampMs: T0,
  open: 100,
  close: 112,
  low: 96,
  high: 118,
  added: 20,
  removed: 8,
};

function makeSeries(
  id: string,
  candles: CodePulseCandle[],
  branch = id === "all" ? null : `feat/${id}`,
  path: string | null = id === "all" ? null : id,
): CodePulseSeries {
  return {
    id,
    label: branch ?? "all",
    branch,
    path,
    isMain: id === "/repo",
    totalLines: candles[candles.length - 1]?.close ?? 0,
    codeFiles: 10,
    netLines: 0,
    candles,
  };
}

function makeMarker(
  id: string,
  kind: CodePulseMarker["kind"],
  timestampMs: number,
  worktreePath: string | null = "/repo",
): CodePulseMarker {
  return {
    id,
    kind,
    timestampMs,
    detail: `detail-${id}`,
    worktreePath,
    branch: worktreePath ? "feat/x" : null,
  };
}

const theme = {
  axis: "#888888",
  border: "#e5e5e5",
  splitLine: "#e5e5e5",
  surface: "#ffffff",
  popover: "#ffffff",
  popoverForeground: "#111111",
};

const labels = {
  open: "开盘",
  close: "收盘",
  high: "最高",
  low: "最低",
  netChange: "净变化",
  lastChurn: "本根增删",
  ohlcHint: "实体=开收盘 · 影线=增删",
  markersLabel: "特殊节点",
  markerKind: (kind: CodePulseMarker["kind"]) => `kind:${kind}`,
  markerBadge: (kind: CodePulseMarker["kind"]) =>
    ({ commit: "提", worktree_add: "增" })[kind as "commit" | "worktree_add"] ?? kind.slice(0, 1),
  formatTime: (ts: number) => `t(${ts})`,
};

describe("code pulse helpers", () => {
  it("maps candles to echarts [time, open, close, low, high]", () => {
    expect(
      toCandlestickValues([{ ...candle, open: 100, close: 100, low: 100, high: 100 }, candle]),
    ).toEqual([
      [T0, 0, 0, 0, 0],
      [T0, 0, 12, -4, 18],
    ]);
  });

  it("formats signed changes and resolves series fallback", () => {
    expect(signedLines(12)).toBe("+12");
    expect(signedLines(-4)).toBe("−4");
    expect(signedLines(0)).toBe("0");
    const list = [{ id: "all" }, { id: "/repo/wt" }] as CodePulseSeries[];
    expect(resolveSeries(list, "/repo/gone")?.id).toBe("all");
    expect(resolveSeries(list, "/repo/wt")?.id).toBe("/repo/wt");
  });

  it("defaults to a full 30-minute window aligned to latest time even when history is shorter", () => {
    const latest = T0 + 10 * MIN;
    const w = resolvePulseWindow(latest, T0, DEFAULT_WINDOW_SPAN_MS, null);
    expect(w.end).toBe(latest);
    expect(w.start).toBe(latest - 30 * MIN);
    expect(w.end - w.start).toBe(30 * MIN);
    expect(w.axisMin).toBeLessThanOrEqual(w.start);
    expect(w.axisMax).toBeGreaterThanOrEqual(w.end);
    expect(WINDOW_SPAN_PRESETS_MS.map(spanPresetLabel)).toEqual(["15m", "30m", "1h", "3h"]);
  });

  it("keeps window span fixed when panning and does not snap back during history browsing", () => {
    const latest = T0 + 60 * MIN;
    let viewport = createInitialViewport();
    const targetEnd = latest - 2 * HOUR;
    viewport = applyPanToViewport(viewport, targetEnd, latest);
    expect(viewport.endMs).toBe(targetEnd);

    // 模拟后续两次快照刷新（最新时间推进）：视口不被拉回最右，跨度始终 30m。
    for (const nextLatest of [latest + 10_000, latest + 60_000]) {
      const w = resolvePulseWindow(nextLatest, T0, viewport.spanMs, viewport.endMs);
      expect(w.end).toBe(targetEnd);
      expect(w.end - w.start).toBe(30 * MIN);
    }

    // 切换档位跨度仍固定为新档位，且保持历史锚点。
    viewport = applySpanPreset(viewport, 15 * MIN);
    const presetWindow = resolvePulseWindow(latest + 60_000, T0, viewport.spanMs, viewport.endMs);
    expect(presetWindow.end).toBe(targetEnd);
    expect(presetWindow.end - presetWindow.start).toBe(15 * MIN);

    // 用户滑回接近最新位置时恢复跟随最新。
    viewport = applyPanToViewport(viewport, latest + 10_000 - 500, latest + 10_000);
    expect(viewport.endMs).toBeNull();
    const followWindow = resolvePulseWindow(latest + 30_000, T0, viewport.spanMs, viewport.endMs);
    expect(followWindow.end).toBe(latest + 30_000);
  });

  it("configures native candlestick styling, time axis and fixed-span dataZoom", () => {
    const latest = T0 + 10 * MIN,
      window = resolvePulseWindow(latest, T0, DEFAULT_WINDOW_SPAN_MS, null),
      candles = [
        { ...candle, close: 100 },
        { ...candle, timestampMs: T0 + MIN, open: 100, close: 118, high: 122, low: 104 },
      ],
      option = buildCodePulseOption({
        series: [makeSeries("all", candles)],
        markers: [],
        isSplit: false,
        isCompact: false,
        spanMs: DEFAULT_WINDOW_SPAN_MS,
        window,
        theme,
        labels,
        seriesTitle: (s) => s.label,
        seriesColors: ["#10b981"],
      }),
      types = option.series.map((s: { type: string }) => s.type);

    expect(option.xAxis.type).toBe("time");
    expect(types).toContain("candlestick");
    expect(types.filter((t: string) => t === "line")).toHaveLength(0);
    const candleSeries = option.series.find((s: { type: string }) => s.type === "candlestick") as {
      data: number[][];
      barWidth: number;
      barMaxWidth: number;
      itemStyle: Record<string, unknown>;
    };
    expect(candleSeries.data[0]).toEqual([T0, 0, 0, -4, 18]);
    expect(candleSeries.data[1]).toEqual([T0 + MIN, 0, 18, 4, 22]);
    expect(candleSeries.barMaxWidth).toBeLessThanOrEqual(20);
    expect(candleSeries.barWidth).toBeGreaterThanOrEqual(4);
    expect(candleSeries.itemStyle).toMatchObject({
      color: theme.surface,
      color0: DOWN_COLOR,
      borderColor: UP_COLOR,
      borderColor0: DOWN_COLOR,
      borderWidth: 1.5,
    });

    const inside = option.dataZoom[0] as Record<string, unknown>;
    expect(inside.startValue).toBe(window.start);
    expect(inside.endValue).toBe(window.end);
    expect(inside.minValueSpan).toBe(DEFAULT_WINDOW_SPAN_MS);
    expect(inside.maxValueSpan).toBe(DEFAULT_WINDOW_SPAN_MS);
    expect(inside.zoomLock).toBe(true);
    expect(inside.moveOnMouseDown).toBe(true);
    expect(inside.moveOnMouseWheel).toBe(true);
    expect(inside.zoomOnMouseWheel).toBe(false);

    expect(option.dataZoom).toHaveLength(2);
    const slider = option.dataZoom[1] as Record<string, unknown>;
    expect(slider.startValue).toBe(window.start);
    expect(slider.endValue).toBe(window.end);
    expect(slider.zoomLock).toBe(true);
    expect(slider.brushSelect).toBe(false);

    const compactOption = buildCodePulseOption({
      series: [makeSeries("all", candles)],
      markers: [],
      isSplit: false,
      isCompact: true,
      spanMs: DEFAULT_WINDOW_SPAN_MS,
      window,
      theme,
      labels,
      seriesTitle: (s) => s.label,
      seriesColors: ["#10b981"],
    });
    expect(compactOption.dataZoom).toHaveLength(1);
  });

  it("clusters nearby markers, prioritizes worktree_add lanes and styles high-visibility points", () => {
    const markers: CodePulseMarker[] = [
      makeMarker("c1", "commit", T0 + 1_000),
      makeMarker("c2", "commit", T0 + 2_000),
      makeMarker("wt", "worktree_add", T0 + 2_500, "/repo/wt-new"),
      makeMarker("far-outside", "commit", T0 - HOUR),
    ];
    const span = DEFAULT_WINDOW_SPAN_MS,
      clusters = buildMarkerClusters(markers, T0, T0 + span, span, false);
    expect(clusters.length).toBe(1);
    expect(clusters[0].primary.kind).toBe("worktree_add");
    expect(clusters[0].markers.map((m) => m.id)).toEqual(["c1", "c2", "wt"]);
    expect(clusters[0].laneY).toBe(90);

    const separate = buildMarkerClusters(
      [
        makeMarker("wt2", "worktree_add", T0, "/repo/a"),
        makeMarker("c3", "commit", T0 + span / 10),
      ],
      T0,
      T0 + span,
      span,
      false,
    );
    expect(separate.length).toBe(2);
    const wtPoint = buildMarkerPointsFromClusters(separate, false, theme, labels).find(
      (p) => p.marker.kind === "worktree_add",
    )!;
    expect(wtPoint.symbolSize).toBeGreaterThanOrEqual(20);
    expect(wtPoint.itemStyle.borderWidth).toBe(2);
    expect(wtPoint.itemStyle.color).toBe(MARKER_COLORS.worktree_add);
    expect(wtPoint.label.show).toBe(true);
    expect(wtPoint.label.formatter).toContain("+ ");
    expect(wtPoint.count).toBe(1);

    const clusterPoint = buildMarkerPointsFromClusters(clusters, false, theme, labels)[0];
    expect(clusterPoint.label.formatter).toBe("+3");

    const option = buildCodePulseOption({
      series: [makeSeries("all", [candle])],
      markers: markers.filter((m) => m.kind !== "worktree_add"),
      isSplit: false,
      isCompact: false,
      spanMs: span,
      window: resolvePulseWindow(T0 + span, T0, span, null),
      theme,
      labels,
      seriesTitle: (s) => s.label,
      seriesColors: ["#10b981"],
    });
    const scatter = option.series.find((s: { type: string }) => s.type === "scatter") as {
      yAxisIndex: number;
      data: { marker: CodePulseMarker }[];
      labelLayout: { hideOverlap: boolean };
    };
    expect(scatter.yAxisIndex).toBe(1);
    expect(scatter.labelLayout.hideOverlap).toBe(true);
    expect(scatter.data.every((d) => d.marker.kind !== "worktree_add")).toBe(true);
  });

  it("renders candle OHLC and full marker details in tooltip with escaped text", () => {
    const c0 = { ...candle, timestampMs: T0 },
      c1 = {
        ...candle,
        timestampMs: T0 + MIN,
        open: 112,
        close: 118,
        low: 105,
        high: 125,
        added: 10,
        removed: 2,
      },
      m = makeMarker("m1", "commit", T0 + MIN),
      dirty: CodePulseMarker = { ...m, detail: "<script>x</script>", branch: "feat/<b>" },
      html = renderCodePulseTooltip(
        [
          { seriesType: "candlestick", dataIndex: 1, value: [c1.timestampMs, 12, 18, 5, 25] },
          {
            seriesType: "scatter",
            value: [m.timestampMs, 90],
            data: { markers: [dirty] },
          },
        ],
        {
          candles: [c0, c1],
          isSplit: false,
          series: [makeSeries("all", [c0, c1])],
          theme,
          labels,
        },
      );
    for (const text of ["开盘", "收盘", "最高", "最低", "净变化", "本根增删", "kind:commit"]) {
      expect(html).toContain(text);
    }
    expect(html).toContain("−2");
    expect(html).toContain("@feat/&lt;b&gt;");
    expect(html).not.toContain("<script>");
    expect(html).toContain("/repo");
    expect(html).toContain(`t(${T0 + MIN})`);

    const markerOnly = renderCodePulseTooltip(
      [
        {
          seriesType: "scatter",
          value: [m.timestampMs, 90],
          data: { markers: [m] },
        },
      ],
      {
        candles: [c0, c1],
        isSplit: false,
        series: [makeSeries("all", [c0, c1])],
        theme,
        labels,
      },
    );
    expect(markerOnly).toContain("detail-m1");
  });

  it("filters split mode to active worktrees only and keeps time x-axis independent of worktree count", () => {
    const window = resolvePulseWindow(T0 + 35 * MIN, T0, DEFAULT_WINDOW_SPAN_MS, null),
      main = makeSeries(
        "/repo",
        [{ ...candle, timestampMs: T0 - HOUR, added: 0, removed: 0 }],
        "main",
        "/repo",
      ),
      activeChurn = makeSeries(
        "/repo/active",
        [
          { ...candle, timestampMs: T0, added: 0, removed: 0 },
          { ...candle, timestampMs: T0 + 10 * MIN, added: 6, removed: 1 },
        ],
        "feat/active",
        "/repo/active",
      ),
      newWt = makeSeries(
        "/repo/new",
        [{ ...candle, timestampMs: T0 + 5 * MIN, added: 0, removed: 0 }],
        "feat/new",
        "/repo/new",
      ),
      stale = makeSeries(
        "/repo/stale",
        [
          { ...candle, timestampMs: T0 - 2 * HOUR, added: 0, removed: 0 },
          { ...candle, timestampMs: T0 - HOUR, added: 50, removed: 10 },
        ],
        "feat/stale",
        "/repo/stale",
      ),
      markers = [makeMarker("wta", "worktree_add", T0 + 6 * MIN, "/repo/new")],
      all = [makeSeries("all", [candle]), main, activeChurn, newWt, stale],
      active = filterActiveWorktrees(all, markers, window.start, window.end);

    expect(active.map((s) => s.id)).toEqual(["/repo/active", "/repo/new"]);

    // 平移到 2 小时前历史窗口时，该时段活跃的 stale 也可重新出现。
    const histWindow = resolvePulseWindow(
      T0 - HOUR + 15 * MIN,
      T0 - 2 * HOUR,
      DEFAULT_WINDOW_SPAN_MS,
      null,
    );
    expect(
      filterActiveWorktrees(all, markers, histWindow.start, histWindow.end).map((s) => s.id),
    ).toContain("/repo/stale");

    const baseInput = {
      markers,
      isSplit: true,
      isCompact: false,
      spanMs: DEFAULT_WINDOW_SPAN_MS,
      window,
      theme,
      labels,
      seriesTitle: (s: CodePulseSeries) => s.branch || s.label,
      seriesColors: ["#10b981", "#6366f1"],
    };
    const optFew = buildCodePulseOption({ ...baseInput, series: active.slice(0, 1) }),
      manyWorktrees = Array.from({ length: 40 }, (_, i) =>
        makeSeries(
          `/repo/w${i}`,
          [candle],
          `very/long/branch/name/for/worktree/${i}`,
          `/repo/w${i}`,
        ),
      ),
      optMany = buildCodePulseOption({ ...baseInput, series: manyWorktrees });

    expect(optFew.xAxis.type).toBe("time");
    expect(optFew.xAxis.min).toBe(optMany.xAxis.min);
    expect(optFew.xAxis.max).toBe(optMany.xAxis.max);
    expect(optFew.series.filter((s: { type: string }) => s.type === "line")).toHaveLength(1);
    expect(optMany.series.filter((s: { type: string }) => s.type === "line")).toHaveLength(40);
    expect(optMany.series.some((s: { type: string }) => s.type === "candlestick")).toBe(false);

    // tooltip 在 split 模式展示完整分支名
    const splitHtml = renderCodePulseTooltip(
      [{ seriesType: "line", seriesIndex: 0, value: [T0, 12] }],
      { candles: [candle], isSplit: true, series: [activeChurn], theme, labels },
    );
    expect(splitHtml).toContain("feat/active");
    expect(splitHtml).toContain("+12");

    expect(latestPulseTimestamp([activeChurn], [], T0)).toBe(T0 + 10 * MIN);
    expect(earliestPulseTimestamp([activeChurn], [], T0)).toBe(T0);
  });
});
