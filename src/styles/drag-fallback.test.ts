import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 回归守卫:简化视图命令卡片套了 ContextMenuTrigger(内联 pointer-events:auto),
// forceFallback 克隆跟随光标时必须整体不吃指针事件,否则拖拽命中克隆自身导致无法排序。
const rawStyleCss = readFileSync(new URL("../style.css", import.meta.url), "utf8"),
  styleCss = rawStyleCss.replace(/\/\*[\s\S]*?\*\//g, "");

describe("拖拽 fallback 克隆的指针事件屏蔽", () => {
  it("在 @layer 之外同时覆盖 fallback 元素及其子元素的 pointer-events: none !important", () => {
    const withoutLayers = styleCss.replace(/@layer\s+[^{]+\{(?:[^{}]|\{[^{}]*\})*\}/g, "");
    const rule = /(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g;
    let matchedBody = "";
    for (const match of withoutLayers.matchAll(rule)) {
      const selectors = match.groups!.selector!.split(",").map((s) => s.trim());
      if (selectors.includes(".sortable-fallback") && selectors.includes(".sortable-fallback *")) {
        matchedBody = match.groups!.body!;
      }
    }
    expect(matchedBody).toBeTruthy();
    const declarations = matchedBody
      .split(";")
      .map((d) => d.trim())
      .filter(Boolean)
      .map((d) => d.replace(/\s+/g, " "));
    expect(declarations).toContain("pointer-events: none !important");
  });
});
