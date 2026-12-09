import { describe, expect, it } from "vitest";
import { rosettaState, shouldWarnRosettaJdk, type SystemInfo } from "./sysinfo";

const full: SystemInfo = {
  productVersion: "27.3",
  buildVersion: "26C5056a",
  machine: "arm64",
  procTranslated: false,
  arch: "arm64",
  archDisagreesWithMachine: false,
};

const translated: SystemInfo = {
  ...full,
  machine: "x86_64",
  procTranslated: true,
  arch: "i386",
  archDisagreesWithMachine: true,
};

describe("rosettaState", () => {
  it("非 macOS 是 not_applicable,不看探测值", () => {
    expect(rosettaState(translated, false)).toBe("not_applicable");
    expect(rosettaState(null, false)).toBe("not_applicable");
  });

  it("true/false/null 三种探测值各自映射,不把未知猜成原生", () => {
    expect(rosettaState(translated, true)).toBe("translated");
    expect(rosettaState(full, true)).toBe("native");
    expect(rosettaState({ ...full, procTranslated: null }, true)).toBe("unknown");
    // 探测整份拿不到 → 未知,不是原生
    expect(rosettaState(null, true)).toBe("unknown");
  });

  it("两两交叉:每种平台 × 每种探测值都不串台", () => {
    for (const [info, macOS, expected] of [
      [translated, true, "translated"],
      [full, true, "native"],
      [null, true, "unknown"],
      [translated, false, "not_applicable"],
    ] as const) {
      expect(rosettaState(info, macOS)).toBe(expected);
    }
  });
});

describe("shouldWarnRosettaJdk", () => {
  it("只有确证被翻译才提示,未知与原生都不提示", () => {
    expect(shouldWarnRosettaJdk(translated, true)).toBe(true);
    expect(shouldWarnRosettaJdk(full, true)).toBe(false);
    expect(shouldWarnRosettaJdk(null, true)).toBe(false);
    expect(shouldWarnRosettaJdk({ ...full, procTranslated: null }, true)).toBe(false);
    // 非 macOS 没有 Rosetta 这回事
    expect(shouldWarnRosettaJdk(translated, false)).toBe(false);
  });

  it("与 rosettaState 的结论一致(避免两处判据漂移)", () => {
    for (const macOS of [true, false]) {
      for (const info of [translated, full, null, { ...full, procTranslated: null }]) {
        expect(shouldWarnRosettaJdk(info, macOS)).toBe(rosettaState(info, macOS) === "translated");
      }
    }
  });
});
