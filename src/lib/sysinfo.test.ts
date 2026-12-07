import { describe, expect, it } from "vitest";
import {
  archExplainKey,
  rosettaState,
  shouldWarnRosetta,
  shouldWarnRosettaJdk,
  systemInfoRows,
  type SystemInfo,
} from "./sysinfo";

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

describe("systemInfoRows", () => {
  it("非 macOS 一律空数组(整块不渲染)", () => {
    expect(systemInfoRows(full, false)).toEqual([]);
    expect(systemInfoRows(null, false)).toEqual([]);
  });

  it("macOS 全量字段逐行展开,顺序固定", () => {
    const rows = systemInfoRows(full, true);
    expect(rows.map((row) => row.key)).toEqual([
      "productVersion",
      "buildVersion",
      "machine",
      "arch",
    ]);
    expect(rows[0].value).toBe("27.3");
    expect(rows[1].value).toBe("26C5056a");
    expect(rows[0].labelKey).toBe("settings.about.productVersion");
  });

  it("缺值的行整行丢掉,不用连字符冒充真值", () => {
    const partial: SystemInfo = { ...full, buildVersion: null, arch: "  " };
    const rows = systemInfoRows(partial, true);
    expect(rows.map((row) => row.key)).toEqual(["productVersion", "machine"]);
  });

  it("探测结果为 null 时整块为空", () => {
    expect(systemInfoRows(null, true)).toEqual([]);
  });
});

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

describe("Rosetta 警告判据", () => {
  it("只有确证被翻译才提示,未知与原生都不提示", () => {
    expect(shouldWarnRosetta(translated, true)).toBe(true);
    expect(shouldWarnRosetta(full, true)).toBe(false);
    expect(shouldWarnRosetta(null, true)).toBe(false);
    expect(shouldWarnRosetta({ ...full, procTranslated: null }, true)).toBe(false);
    // 非 macOS 没有 Rosetta 这回事
    expect(shouldWarnRosetta(translated, false)).toBe(false);
  });

  it("JDK 安装提示与关于页同一判据(同输入同结论)", () => {
    for (const macOS of [true, false]) {
      for (const info of [translated, full, null, { ...full, procTranslated: null }]) {
        expect(shouldWarnRosettaJdk(info, macOS)).toBe(shouldWarnRosetta(info, macOS));
      }
    }
  });
});

describe("archExplainKey", () => {
  it("确证被 Rosetta 翻译时用 Rosetta 措辞", () => {
    expect(archExplainKey(translated, true)).toBe("settings.about.archRosettaNote");
  });

  it("不是 Rosetta 时(Intel 原生 / 未知)不能说「在 Rosetta 下」", () => {
    // 真实 Intel Mac:`arch` 同样报 i386(任何 x86_64 进程都如此),但该机器
    // 没有 sysctl.proc_translated 键 → procTranslated 为 null,不能用 Rosetta 措辞
    const intel: SystemInfo = {
      ...full,
      machine: "x86_64",
      procTranslated: null,
      arch: "i386",
      archDisagreesWithMachine: true,
    };
    expect(archExplainKey(intel, true)).toBe("settings.about.archLegacyNote");
    // 原生 arm64 上若出现分叉(理论上不该有)同样走遗留措辞,而不是 Rosetta
    expect(archExplainKey({ ...full, arch: "i386", archDisagreesWithMachine: true }, true)).toBe(
      "settings.about.archLegacyNote",
    );
  });

  it("两值一致、任一缺失、非 macOS 都不提示", () => {
    expect(archExplainKey(full, true)).toBeNull();
    expect(
      archExplainKey({ ...full, arch: null, archDisagreesWithMachine: false }, true),
    ).toBeNull();
    expect(archExplainKey(translated, false)).toBeNull();
    expect(archExplainKey(null, true)).toBeNull();
  });
});
