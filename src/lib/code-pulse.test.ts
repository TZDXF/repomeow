import { describe, expect, it } from "vitest";
import type { CodePulseCandle, CodePulseMarker, CodePulseSeries } from "@/types";
import {
  buildMarkerPoints,
  relativeCloseAt,
  resolveSeries,
  signedLines,
  toCandlestickValues,
} from "./code-pulse";

const candle: CodePulseCandle = {
  timestampMs: 123,
  open: 100,
  close: 112,
  low: 96,
  high: 118,
  added: 20,
  removed: 8,
};

describe("code pulse helpers", () => {
  it("maps candles to echarts [time, open, close, low, high]", () => {
    expect(
      toCandlestickValues([{ ...candle, open: 100, close: 100, low: 100, high: 100 }, candle]),
    ).toEqual([
      [123, 0, 0, 0, 0],
      [123, 0, 12, -4, 18],
    ]);
  });

  it("formats signed changes", () => {
    expect(signedLines(12)).toBe("+12");
    expect(signedLines(-4)).toBe("−4");
    expect(signedLines(0)).toBe("0");
  });

  it("falls back to the aggregate series when a worktree disappears", () => {
    const list = [{ id: "all" }, { id: "/repo/wt" }] as CodePulseSeries[];
    expect(resolveSeries(list, "/repo/gone")?.id).toBe("all");
    expect(resolveSeries(list, "/repo/wt")?.id).toBe("/repo/wt");
  });

  it("positions markers on matching worktrees and staggers same-second collisions", () => {
    const series: CodePulseSeries[] = [
      {
        ...({} as CodePulseSeries),
        id: "all",
        candles: [
          { ...candle, close: 100 },
          { ...candle, timestampMs: 200, close: 110 },
        ],
      },
      {
        ...({} as CodePulseSeries),
        id: "/repo/wt",
        path: "/repo/wt",
        candles: [
          { ...candle, close: 50 },
          { ...candle, timestampMs: 200, close: 65 },
        ],
      },
    ];
    const marker = (id: string, ts: number, path: string | null): CodePulseMarker => ({
      id,
      kind: "commit",
      timestampMs: ts,
      detail: id,
      worktreePath: path,
      branch: null,
    });
    const points = buildMarkerPoints(
      series,
      [marker("b", 1_100, null), marker("a", 1_100, "/repo/wt")],
      true,
    );
    expect(points[0].value).toEqual([1_100, 15]);
    expect(points[1].value).toEqual([1_100, 10]);
    expect(points.map((point) => point.symbolOffset[1])).toEqual([0, -20]);
    expect(relativeCloseAt(series[1].candles, 1)).toBe(0);
  });
});
