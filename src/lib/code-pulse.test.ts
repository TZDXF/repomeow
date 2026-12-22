import { describe, expect, it } from "vitest";
import type { CodePulseCandle, CodePulseSeries } from "@/types";
import { resolveSeries, signedLines, toCandlestickValues } from "./code-pulse";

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
});
