import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 同源缺陷(TZD-236 D3):设置 → 追踪更新的逐项目开关也绑过 `:disabled="…PendingIds.has(p.id)"`,
// `Switch` 的 disabled:cursor-not-allowed / opacity-50 会让「关一下」看起来像被禁用。
// node 环境装不了 WebView,hover/点击观感只能真机回归;这里把「pending 不得走 disabled」
// 钉在源码上,防止回退。
const source = readFileSync(new URL("./TrackingSettings.vue", import.meta.url), "utf8");

/** 取模板里所有 `:disabled="…"` 的表达式 */
function disabledBindings(): string[] {
  return [...source.matchAll(/:disabled="(?<expr>[^"]*)"/g)].map((m) => m.groups?.expr ?? "");
}

describe("设置-追踪更新的逐项目开关", () => {
  it("切换中(pending)不再绑定 disabled,任何状态都可点", () => {
    const bindings = disabledBindings();
    expect(bindings.filter((b) => /pendingIds|PendingIds|\.has\(p\.id\)/i.test(b))).toEqual([]);
  });

  it("保留唯一一处语义禁用:全局 wiki 自动更新开启时项目值被忽略", () => {
    expect(disabledBindings()).toEqual(["settings.wikiAutoUpdate"]);
  });

  it("四个开关都用 aria-busy 表达切换中", () => {
    expect(source.match(/:aria-busy="/g)?.length).toBe(4);
    expect(source).toMatch(/:aria-busy="pendingIds\.has\(p\.id\)"/);
    expect(source).toMatch(/:aria-busy="wikiPendingIds\.has\(p\.id\)"/);
    expect(source).toMatch(/:aria-busy="gitNotifyPendingIds\.has\(p\.id\)"/);
    expect(source).toMatch(/:aria-busy="wikiNotifyPendingIds\.has\(p\.id\)"/);
  });

  it("连点仍由 pending 守卫挡住(去掉置灰不能顺带去掉守卫)", () => {
    for (const set of [
      "pendingIds",
      "wikiPendingIds",
      "gitNotifyPendingIds",
      "wikiNotifyPendingIds",
    ]) {
      expect(source).toMatch(
        new RegExp(`if \\(${set}\\.value\\.has\\(project\\.id\\)\\) \\{\\s*return;`),
      );
    }
  });
});
