import { describe, expect, it } from "vitest";
import {
  DEFAULT_UI_ZOOM_PERCENT,
  MAX_UI_ZOOM_PERCENT,
  MIN_UI_ZOOM_PERCENT,
  UI_ZOOM_STEP_PERCENT,
  clampUiZoomPercent,
  matchUiZoomShortcut,
  nextUiZoomPercent,
  parseUiZoomPercent,
  resolveUiZoomAction,
  uiZoomFactor,
  type UiZoomKeyEvent,
} from "@/lib/zoom";

/** 构造键盘事件的最小字段集合(Ctrl/Cmd 分支逐平台验证) */
const key = (overrides: Partial<UiZoomKeyEvent> & Pick<UiZoomKeyEvent, "key">): UiZoomKeyEvent => ({
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  ...overrides,
});

const withModifier = (modifier: "ctrl" | "meta") =>
  modifier === "ctrl" ? { ctrlKey: true } : { metaKey: true };

describe("整页缩放:倍率夹取", () => {
  it("区间为 50–200,步长 10", () => {
    expect(MIN_UI_ZOOM_PERCENT).toBe(50);
    expect(MAX_UI_ZOOM_PERCENT).toBe(200);
    expect(UI_ZOOM_STEP_PERCENT).toBe(10);
    expect(DEFAULT_UI_ZOOM_PERCENT).toBe(100);
  });

  it("越界值夹到边界,区间内值吸附到步长网格", () => {
    expect(clampUiZoomPercent(10)).toBe(50);
    expect(clampUiZoomPercent(500)).toBe(200);
    expect(clampUiZoomPercent(97)).toBe(100);
    expect(clampUiZoomPercent(103)).toBe(100);
    expect(clampUiZoomPercent(150)).toBe(150);
  });

  it("非有限数( NaN / Infinity / -Infinity)回退 100", () => {
    for (const bad of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      expect(clampUiZoomPercent(bad)).toBe(100);
    }
  });

  it("上限与下限本身保持不变(不会越界一步)", () => {
    expect(clampUiZoomPercent(MIN_UI_ZOOM_PERCENT)).toBe(50);
    expect(clampUiZoomPercent(MAX_UI_ZOOM_PERCENT)).toBe(200);
  });
});

describe("整页缩放:持久化值解析", () => {
  it("settings.json 里的字符串值正常解析", () => {
    expect(parseUiZoomPercent("100")).toBe(100);
    expect(parseUiZoomPercent("150")).toBe(150);
    expect(parseUiZoomPercent(" 140 ")).toBe(140);
  });

  it("手工编辑成数字也能读", () => {
    expect(parseUiZoomPercent(120)).toBe(120);
    expect(parseUiZoomPercent(80.4)).toBe(80);
  });

  it("缺失、空串、非法文本回退 100", () => {
    for (const bad of [undefined, null, "", "   ", "abc", "zoom", {}]) {
      expect(parseUiZoomPercent(bad)).toBe(100);
    }
  });

  it("越界持久值视为不可信,回退 100(不按边界起步)", () => {
    expect(parseUiZoomPercent("5")).toBe(100);
    expect(parseUiZoomPercent("9999")).toBe(100);
    expect(parseUiZoomPercent("-30")).toBe(100);
    expect(parseUiZoomPercent(49)).toBe(100);
    expect(parseUiZoomPercent(201)).toBe(100);
    expect(parseUiZoomPercent(Number.POSITIVE_INFINITY)).toBe(100);
  });

  it("边界值本身是合法持久值", () => {
    expect(parseUiZoomPercent("50")).toBe(50);
    expect(parseUiZoomPercent("200")).toBe(200);
  });

  it("区间内的非网格持久值吸附到最近的步长", () => {
    expect(parseUiZoomPercent("97")).toBe(100);
    expect(parseUiZoomPercent("143")).toBe(140);
  });

  it("WebView 倍率 = 百分比 / 100", () => {
    expect(uiZoomFactor(100)).toBe(1);
    expect(uiZoomFactor(150)).toBe(1.5);
    expect(uiZoomFactor(50)).toBe(0.5);
    // 越界值同样先夹取,避免把 3.0 传给 setZoom
    expect(uiZoomFactor(300)).toBe(2);
  });
});

describe("整页缩放:步进序列", () => {
  it("缩小按 10% 递减,到 50% 停住", () => {
    const seen: number[] = [];
    let current = 100;
    for (let i = 0; i < 8; i += 1) {
      current = nextUiZoomPercent(current, "out");
      seen.push(current);
    }
    expect(seen).toEqual([90, 80, 70, 60, 50, 50, 50, 50]);
  });

  it("放大按 10% 递增,到 200% 停住", () => {
    const seen: number[] = [];
    let current = 100;
    for (let i = 0; i < 12; i += 1) {
      current = nextUiZoomPercent(current, "in");
      seen.push(current);
    }
    expect(seen.slice(0, 10)).toEqual([110, 120, 130, 140, 150, 160, 170, 180, 190, 200]);
    expect(new Set(seen.slice(10))).toEqual(new Set([200]));
  });

  it("重置回到 100(不论当前倍率)", () => {
    expect(nextUiZoomPercent(50, "reset")).toBe(100);
    expect(nextUiZoomPercent(200, "reset")).toBe(100);
  });

  it("起点是脏值(非网格/越界)时先夹取再步进", () => {
    expect(nextUiZoomPercent(63, "in")).toBe(70);
    expect(nextUiZoomPercent(1, "in")).toBe(60);
    expect(nextUiZoomPercent(999, "out")).toBe(190);
  });
});

describe("整页缩放:按键判定(Windows / macOS 修饰键分支)", () => {
  it("Windows:Ctrl 是缩放修饰键", () => {
    expect(matchUiZoomShortcut(key({ key: "-", ...withModifier("ctrl") }), false)).toBe("out");
    expect(matchUiZoomShortcut(key({ key: "=", ...withModifier("ctrl") }), false)).toBe("in");
    expect(matchUiZoomShortcut(key({ key: "+", ...withModifier("ctrl") }), false)).toBe("in");
    expect(matchUiZoomShortcut(key({ key: "0", ...withModifier("ctrl") }), false)).toBe("reset");
  });

  it("Windows:单独的 Cmd / 无修饰键 / Alt 组合不触发", () => {
    expect(matchUiZoomShortcut(key({ key: "-", metaKey: true }), false)).toBeNull();
    expect(matchUiZoomShortcut(key({ key: "-" }), false)).toBeNull();
    expect(matchUiZoomShortcut(key({ key: "-", ctrlKey: true, altKey: true }), false)).toBeNull();
  });

  it("Windows:别的按键不触发(Ctrl+C / Ctrl+V / Ctrl+F 等保持原语义)", () => {
    for (const other of ["c", "v", "f", "g", "a", "1", "Escape"]) {
      expect(matchUiZoomShortcut(key({ key: other, ...withModifier("ctrl") }), false)).toBeNull();
    }
  });

  it("macOS:Cmd 是缩放修饰键", () => {
    expect(matchUiZoomShortcut(key({ key: "-", ...withModifier("meta") }), true)).toBe("out");
    expect(matchUiZoomShortcut(key({ key: "=", ...withModifier("meta") }), true)).toBe("in");
    expect(matchUiZoomShortcut(key({ key: "+", ...withModifier("meta") }), true)).toBe("in");
    expect(matchUiZoomShortcut(key({ key: "0", ...withModifier("meta") }), true)).toBe("reset");
  });

  it("macOS:Ctrl 组合留给终端/编辑器,不当作缩放", () => {
    for (const k of ["-", "=", "+", "0"]) {
      expect(matchUiZoomShortcut(key({ key: k, ...withModifier("ctrl") }), true)).toBeNull();
    }
  });

  it("macOS:Cmd + Shift + = 与 Shift + + 仍算放大(美式键盘需要 Shift)", () => {
    expect(matchUiZoomShortcut(key({ key: "+", metaKey: true, shiftKey: true }), true)).toBe("in");
    expect(matchUiZoomShortcut(key({ key: "=", metaKey: true, shiftKey: true }), true)).toBe("in");
  });

  it("Alt 参与的组合一律不触发(Alt+方向/AltGr 等输入法语义)", () => {
    expect(matchUiZoomShortcut(key({ key: "=", metaKey: true, altKey: true }), true)).toBeNull();
  });
});

describe("整页缩放:环境条件(终端 / 已消费 / 托盘弹窗)", () => {
  const zoomOutWithCtrl = key({ key: "-", ...withModifier("ctrl") });
  const zoomOutWithCmd = key({ key: "-", ...withModifier("meta") });

  it("终端聚焦时不拦截:xterm 里 Ctrl + - 要作为 PTY 输入", () => {
    expect(resolveUiZoomAction(zoomOutWithCtrl, { isMac: false, inTerminal: true })).toBeNull();
    expect(resolveUiZoomAction(zoomOutWithCmd, { isMac: true, inTerminal: true })).toBeNull();
  });

  it("事件已被其它处理器消费(defaultPrevented)时不重复动作", () => {
    expect(resolveUiZoomAction(zoomOutWithCtrl, { isMac: false, consumed: true })).toBeNull();
    expect(resolveUiZoomAction(zoomOutWithCmd, { isMac: true, consumed: true })).toBeNull();
  });

  it("托盘迷你弹窗不参与主工作区缩放", () => {
    expect(resolveUiZoomAction(zoomOutWithCtrl, { isMac: false, trayPopup: true })).toBeNull();
  });

  it("无豁免时按平台修饰键正常缩放", () => {
    expect(resolveUiZoomAction(zoomOutWithCtrl, { isMac: false })).toBe("out");
    expect(resolveUiZoomAction(zoomOutWithCmd, { isMac: true })).toBe("out");
    expect(resolveUiZoomAction(key({ key: "0", ...withModifier("meta") }), { isMac: true })).toBe(
      "reset",
    );
  });
});
