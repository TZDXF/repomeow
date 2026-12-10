import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// node 环境装不了 WebView,TZD-236 的三条交互约束(可点、非禁用样式、全关无标记点)
// 只有真实窗口能完整回归;这里把「不能再出现」的元素与绑定钉在源码上,防止回退。
const source = readFileSync(new URL("./ProjectNotifySettings.vue", import.meta.url), "utf8");

describe("项目详情页更新通知面板", () => {
  it("两个开关都不绑定 disabled,未保存/部分关/全关三种状态都保持可点", () => {
    // disabled 会给 Switch 加上 disabled:cursor-not-allowed / opacity-50,
    // 正是用户看到的「鼠标变成禁用样式」
    expect(source).not.toMatch(/:disabled=/);
    expect(source.match(/<Switch\b/g)?.length).toBe(2);
  });

  it("连点仍然被 pending 标志挡住,不靠置灰", () => {
    expect(source).toMatch(/if \(pendingGit\.value\) \{\s*return;/);
    expect(source).toMatch(/if \(pendingWiki\.value\) \{\s*return;/);
  });

  it("不再渲染全关/部分关闭的标记点(元素级移除,不是只删样式)", () => {
    expect(source).not.toMatch(/bg-amber-500/);
    expect(source).not.toMatch(/partiallyOff/);
    expect(source).not.toMatch(/-top-0\.5/);
  });
});
