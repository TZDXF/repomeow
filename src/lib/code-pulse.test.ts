import { init as initECharts } from "echarts";
import { describe, expect, it } from "vitest";
import type { CodePulseCandle, CodePulseMarker, CodePulseSeries } from "@/types";
import {
  DEFAULT_WINDOW_SPAN_MS,
  DOWN_COLOR,
  MARKER_COLORS,
  UP_COLOR,
  WINDOW_SPAN_PRESETS_MS,
  aggregateCandlesToBuckets,
  applyPanToViewport,
  applySpanPreset,
  buildCodePulseOption,
  buildMarkerClusters,
  buildMarkerPointsFromClusters,
  buildMarkerPopoverEntries,
  createInitialViewport,
  displayBucketSizeMs,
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
  T0 = Math.floor(1_700_000_000_000 / MIN) * MIN;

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
      barWidth?: number;
      barMaxWidth: number;
      itemStyle: Record<string, unknown>;
    };
    expect(candleSeries.data[0]).toEqual([T0, 0, 0, -4, 18]);
    expect(candleSeries.data[1]).toEqual([T0 + MIN, 0, 18, 4, 22]);
    expect(candleSeries.barMaxWidth).toBe(14);
    expect(candleSeries.barWidth).toBeUndefined();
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
    // ECharts 6 中 zoomLock:true 会被归为 move-only 而不绑定滚轮；跨度改由等值 min/maxValueSpan 锁定。
    expect(inside.zoomLock).toBe(false);
    expect(inside.moveOnMouseDown).toBe(true);
    expect(inside.moveOnMouseMove).toBe(true);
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

  it("supports inside pan datazoom actions with fixed span and non-overlapping option window", () => {
    const latest = T0 + 180 * MIN,
      span = DEFAULT_WINDOW_SPAN_MS,
      baseWindow = resolvePulseWindow(latest, T0, span, latest - 60 * MIN),
      candles = Array.from({ length: 181 }, (_, i) => ({
        ...candle,
        timestampMs: T0 + i * MIN,
        open: 100 + i,
        close: 101 + i,
      })),
      option = buildCodePulseOption({
        series: [makeSeries("all", candles)],
        markers: [],
        isSplit: false,
        isCompact: false,
        spanMs: span,
        window: baseWindow,
        spanControlsInFlow: true,
        theme,
        labels,
        seriesTitle: (s) => s.label,
        seriesColors: ["#10b981"],
      });
    expect(option.grid.top).toBe(28);
    expect(option.dataZoom[0]).toMatchObject({
      zoomLock: false,
      moveOnMouseDown: true,
      moveOnMouseMove: true,
      moveOnMouseWheel: true,
      zoomOnMouseWheel: false,
      minValueSpan: span,
      maxValueSpan: span,
    });
    expect(option.dataZoom[1]).toMatchObject({
      zoomLock: true,
      minValueSpan: span,
      maxValueSpan: span,
    });

    const chart = initECharts(null, undefined, {
      renderer: "svg",
      ssr: true,
      width: 500,
      height: 240,
    });
    try {
      chart.setOption(option);
      const ranges: { start: number; end: number; span: number }[] = [];
      chart.on("datazoom", (event: unknown) => {
        const raw = event as Record<string, unknown>,
          entry = (Array.isArray(raw.batch) ? raw.batch[0] : raw) as Record<string, unknown>,
          domainSpan = baseWindow.axisMax - baseWindow.axisMin,
          start =
            entry.startValue !== undefined
              ? Number(entry.startValue)
              : baseWindow.axisMin + (Number(entry.start) / 100) * domainSpan,
          end =
            entry.endValue !== undefined
              ? Number(entry.endValue)
              : baseWindow.axisMin + (Number(entry.end) / 100) * domainSpan;
        ranges.push({ start, end, span: end - start });
      });
      for (const agoMinutes of [20, 60, 100, 140]) {
        const targetEnd = latest - agoMinutes * MIN;
        chart.dispatchAction({
          type: "dataZoom",
          startValue: targetEnd - span,
          endValue: targetEnd,
        });
      }
      expect(ranges).toHaveLength(4);
      for (const range of ranges) {
        expect(range.span).toBeCloseTo(span, 6);
      }
      expect(ranges.map((r) => Math.round((latest - r.end) / MIN))).toEqual([20, 60, 100, 140]);
    } finally {
      chart.dispose();
    }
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
    expect(wtPoint.label.formatter).toBe(labels.markerBadge("worktree_add"));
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

  it("画布节点 label 只放短标识不截断提交日志，节点详情条目保留完整长日志且无路径", () => {
    const longMessage = `feat(code-pulse): ${"支持超长提交说明的完整换行展示与多段详情解析".repeat(20)}`,
      m = {
        ...makeMarker("long-commit", "commit", T0),
        detail: longMessage,
        branch: "feat/very-long-branch-name",
        worktreePath: "/Users/someone/worktrees/super-long-path/repomeow",
      },
      points = buildMarkerPointsFromClusters(
        buildMarkerClusters([m], T0 - MIN, T0 + MIN, 30 * MIN, false),
        false,
        theme,
        labels,
      ),
      entries = buildMarkerPopoverEntries([m]);

    // 画布 label 只保留「提」badge，不拼 detail、不 slice、不带省略号
    expect(points[0].label.formatter).toBe("提");
    expect(points[0].label.formatter).not.toContain("…");
    expect(points[0].label).not.toHaveProperty("overflow");

    // 详情条目只含 id/kind/message，完整 message 一字不差且不含路径字段
    expect(entries).toEqual([{ id: "long-commit", kind: "commit", message: longMessage }]);
    expect(entries[0].message.length).toBe(longMessage.length);
    expect(entries[0]).not.toHaveProperty("worktreePath");
    expect(entries[0]).not.toHaveProperty("branch");
    expect(entries[0].message).not.toContain("…");

    // 数值十字准星 tooltip 仍只含净变化（不含 commit message 或路径）
    const axisHtml = renderCodePulseTooltip(
      [
        { seriesType: "candlestick", dataIndex: 0, value: [T0, 1, 2, 0, 3] },
        { seriesType: "scatter", data: { markers: [m] } },
      ],
      {
        candles: [{ ...candle, timestampMs: T0 }],
        isSplit: false,
        series: [makeSeries("all", [candle])],
        theme,
        labels,
      },
    );
    expect(axisHtml).toContain("净变化");
    expect(axisHtml).not.toContain(longMessage.slice(0, 20));
    expect(axisHtml).not.toContain("/Users/someone");
  });

  it("hover tooltip 只保留变化数量，去掉 OHLC/描述提示/事件明细且保留原有 axis 触发", () => {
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
      ctx = {
        candles: [c0, c1],
        isSplit: false,
        series: [makeSeries("all", [c0, c1])],
        theme,
        labels,
      },
      html = renderCodePulseTooltip(
        [
          { seriesType: "candlestick", dataIndex: 1, value: [c1.timestampMs, 12, 18, 5, 25] },
          {
            seriesType: "scatter",
            value: [m.timestampMs, 90],
            data: { markers: [dirty] },
          },
        ],
        ctx,
      );

    // 只保留单行「净变化」标签 + 净变化数值（close-open = +6），无本根增删等其它行
    expect(html).toContain("净变化");
    expect(html).toContain("+6");
    expect(html.match(/<div\b/g)).toHaveLength(1);
    expect(html).not.toContain("本根增删");
    expect(html).not.toContain("+10");
    expect(html).not.toContain("−2");
    // 不含 OHLC 基线项、描述提示文案、时间标题或事件描述/分支/路径
    for (const banned of [
      "开盘",
      "收盘",
      "最高",
      "最低",
      labels.ohlcHint,
      "实体=",
      "kind:commit",
      "detail-m1",
      "feat/",
      "/repo",
      "<script>",
      `t(${T0 + MIN})`,
    ]) {
      expect(html).not.toContain(banned);
    }

    // 只落在标记点上时也按对应蜡烛给出变化数量，不弹描述文字
    const markerOnly = renderCodePulseTooltip(
      [
        {
          seriesType: "scatter",
          value: [m.timestampMs, 90],
          data: { markers: [m] },
        },
      ],
      ctx,
    );
    expect(markerOnly).toContain("净变化");
    expect(markerOnly).not.toContain("detail-m1");

    // 原有 hover 触发方式与防裁切配置不变
    const opt = buildCodePulseOption({
      series: [makeSeries("all", [c0, c1])],
      markers: [],
      isSplit: false,
      isCompact: false,
      spanMs: DEFAULT_WINDOW_SPAN_MS,
      window: resolvePulseWindow(T0 + MIN, T0, DEFAULT_WINDOW_SPAN_MS, null),
      theme,
      labels,
      seriesTitle: (s) => s.label,
      seriesColors: ["#10b981"],
    }) as { tooltip: Record<string, unknown> };
    expect(opt.tooltip.trigger).toBe("axis");
    expect(opt.tooltip.confine).toBe(true);
    expect(String(opt.tooltip.extraCssText)).toContain("max-width:");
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
    const dotHtml = '<span style="display:inline-block">●</span>',
      splitHtml = renderCodePulseTooltip(
        [{ seriesType: "line", seriesIndex: 0, value: [T0, 12], marker: dotHtml }],
        { candles: [candle], isSplit: true, series: [activeChurn], theme, labels },
      );
    expect(splitHtml).toContain("feat/active");
    expect(splitHtml).toContain("+12");
    expect(splitHtml).toContain(dotHtml);
    expect(splitHtml).not.toContain("本根增删");

    expect(latestPulseTimestamp([activeChurn], [], T0)).toBe(T0 + 10 * MIN);
    expect(earliestPulseTimestamp([activeChurn], [], T0)).toBe(T0);
  });

  it("aggregates raw candles into aligned uniform OHLC buckets per span preset", () => {
    expect(displayBucketSizeMs(15 * MIN)).toBe(MIN);
    expect(displayBucketSizeMs(DEFAULT_WINDOW_SPAN_MS)).toBe(MIN);
    expect(displayBucketSizeMs(HOUR)).toBe(2 * MIN);
    expect(displayBucketSizeMs(3 * HOUR)).toBe(5 * MIN);

    const raw: CodePulseCandle[] = [
      { timestampMs: T0 + 3_000, open: 100, close: 106, low: 98, high: 110, added: 8, removed: 2 },
      {
        timestampMs: T0 + 40_000,
        open: 106,
        close: 104,
        low: 101,
        high: 108,
        added: 3,
        removed: 5,
      },
      {
        timestampMs: T0 + 61_000,
        open: 104,
        close: 112,
        low: 104,
        high: 114,
        added: 9,
        removed: 1,
      },
    ];
    const merged1m = aggregateCandlesToBuckets(raw, MIN);
    expect(merged1m).toEqual([
      { timestampMs: T0, open: 100, close: 104, low: 98, high: 110, added: 11, removed: 7 },
      { timestampMs: T0 + MIN, open: 104, close: 112, low: 104, high: 114, added: 9, removed: 1 },
    ]);

    // 模拟持续 2 小时高频编码（每分钟多根事件合并为 1m 基础桶后再按 30m/1h/3h 聚合）。
    const baseBuckets: CodePulseCandle[] = Array.from({ length: 240 }, (_, i) => ({
      timestampMs: T0 + i * MIN,
      open: 1000 + i * 2,
      close: 1000 + i * 2 + 5,
      low: 998 + i * 2,
      high: 1008 + i * 2,
      added: 12,
      removed: 7,
    }));
    for (const [span, expectedCount, expectedBucketMs] of [
      [15 * MIN, 15, MIN],
      [DEFAULT_WINDOW_SPAN_MS, 30, MIN],
      [HOUR, 30, 2 * MIN],
      [3 * HOUR, 36, 5 * MIN],
    ] as const) {
      const latest = T0 + 240 * MIN,
        window = resolvePulseWindow(latest, T0, span, null),
        option = buildCodePulseOption({
          series: [makeSeries("all", baseBuckets)],
          markers: [],
          isSplit: false,
          isCompact: false,
          spanMs: span,
          window,
          theme,
          labels,
          seriesTitle: (s) => s.label,
          seriesColors: ["#10b981"],
        }),
        candleSeries = option.series.find((s: { type: string }) => s.type === "candlestick") as {
          data: number[][];
        };
      const visible = candleSeries.data.filter((d) => d[0] >= window.start && d[0] < window.end);
      expect(visible.length).toBe(expectedCount);
      expect(visible.every((d) => d[0] % expectedBucketMs === 0)).toBe(true);
      for (let i = 1; i < visible.length; i++) {
        expect(visible[i][0] - visible[i - 1][0]).toBe(expectedBucketMs);
      }
    }
  });

  it("keeps candle bodies strictly narrower than adjacent spacing under ECharts SSR getItemLayout", () => {
    const baseBuckets: CodePulseCandle[] = Array.from({ length: 240 }, (_, i) => ({
      timestampMs: T0 + i * MIN,
      open: 1000 + i,
      close: 1000 + i + 6,
      low: 996 + i,
      high: 1012 + i,
      added: 20,
      removed: 14,
    }));
    const getRects = (
      chart: ReturnType<typeof initECharts>,
      indices: number[],
    ): { x: number; width: number }[] => {
      const data = (
        chart as unknown as {
          getModel: () => {
            getSeriesByIndex: (i: number) => {
              getData: () => { getItemLayout: (idx: number) => unknown };
            };
          };
        }
      )
        .getModel()
        .getSeriesByIndex(0)
        .getData();
      return indices.map((i) => {
        const layout = data.getItemLayout(i) as
          | { brushRect?: { x: number; width: number } }
          | undefined;
        return layout?.brushRect ?? { x: 0, width: 0 };
      });
    };

    for (const span of [15 * MIN, DEFAULT_WINDOW_SPAN_MS, HOUR, 3 * HOUR] as const) {
      const latest = T0 + 240 * MIN,
        window = resolvePulseWindow(latest, T0, span, null),
        option = buildCodePulseOption({
          series: [makeSeries("all", baseBuckets)],
          markers: [],
          isSplit: false,
          isCompact: false,
          spanMs: span,
          window,
          theme,
          labels,
          seriesTitle: (s) => s.label,
          seriesColors: ["#10b981"],
        }),
        chart = initECharts(null, undefined, {
          renderer: "svg",
          ssr: true,
          width: 450,
          height: 220,
        });
      try {
        chart.setOption(option);
        const candleSeries = option.series.find(
            (s: { type: string }) => s.type === "candlestick",
          ) as { data: number[][] },
          visibleIndices = candleSeries.data
            .map((d, i) => (d[0] >= window.start && d[0] < window.end ? i : -1))
            .filter((i) => i >= 0),
          rects = getRects(chart, visibleIndices),
          centers = rects.map((r) => r.x + r.width / 2),
          widths = rects.map((r) => r.width);
        const gaps = centers.slice(1).map((c, i) => c - centers[i]),
          minGap = Math.min(...gaps),
          maxWidth = Math.max(...widths);
        expect(centers.length).toBeGreaterThanOrEqual(14);
        for (let i = 0; i < gaps.length; i++) {
          expect(gaps[i]).toBeGreaterThan(widths[i]);
        }
        expect(minGap - maxWidth).toBeGreaterThan(1.5);
      } finally {
        chart.dispose();
      }
    }

    // 额外校验疏密交错的稀疏桶（部分分钟无活动缺桶）：任何相邻蜡烛仍不得重叠。
    const sparseBuckets = baseBuckets.filter((_, i) => i % 7 < 3),
      latest = T0 + 240 * MIN,
      window = resolvePulseWindow(latest, T0, DEFAULT_WINDOW_SPAN_MS, null),
      option = buildCodePulseOption({
        series: [makeSeries("all", sparseBuckets)],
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
      chart = initECharts(null, undefined, { renderer: "svg", ssr: true, width: 450, height: 220 });
    try {
      chart.setOption(option);
      const candleSeries = option.series.find(
          (s: { type: string }) => s.type === "candlestick",
        ) as { data: number[][] },
        visibleIdx = candleSeries.data
          .map((d, i) => (d[0] >= window.start && d[0] < window.end ? i : -1))
          .filter((i) => i >= 0),
        rects = getRects(chart, visibleIdx);
      expect(rects.length).toBeGreaterThan(5);
      for (let i = 1; i < rects.length; i++) {
        expect(rects[i].x - (rects[i - 1].x + rects[i - 1].width)).toBeGreaterThan(0);
      }
    } finally {
      chart.dispose();
    }
  });
});
