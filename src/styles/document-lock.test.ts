import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 回归守卫(TZD-166):文档层滚动锁只能留在文档层。
// node 环境无法真的滚动,这里锁住三件容易在后续改动里被悄悄破坏的事:
// 1) html/body 仍然钉死视口高度并关掉溢出与弹性(rubber-band),否则触屏注入的
//    带 phase 连续滚动会重新落到文档层,把整窗内容当刚体平移;
// 2) #app 仍按视口定尺寸,不跟着内容长高;
// 3) 内层滚动容器没有被一起收走 —— 文件树、diff、终端、项目详情仍各自 overflow-*。
const rawStyleCss = readFileSync(new URL("../style.css", import.meta.url), "utf8");
/** 去掉注释再解析:注释里也会有逗号,否则选择器切分会把注文当成选择器 */
const styleCss = rawStyleCss.replace(/\/\*[\s\S]*?\*\//g, "");
const appVue = readFileSync(new URL("../App.vue", import.meta.url), "utf8");

/** 取出选择器列表里精确含某个选择器的声明块 */
function declarationsOf(css: string, selector: string): string[] {
  return [...css.matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g)]
    .filter(({ groups }) =>
      groups!
        .selector!.split(",")
        .map((part) => part.trim())
        .includes(selector),
    )
    .map(({ groups }) => groups!.body!);
}

describe("document layer scroll lock", () => {
  it("pins html/body to the viewport and disables document overflow + rubber-band", () => {
    for (const selector of ["html", "body"]) {
      const blocks = declarationsOf(styleCss, selector);
      const locked = blocks.some(
        (body) =>
          /height:\s*100%/u.test(body) &&
          /overflow:\s*hidden/u.test(body) &&
          /overscroll-behavior:\s*none/u.test(body),
      );
      expect(
        locked,
        `${selector} 必须同时有 height:100% / overflow:hidden / overscroll-behavior:none`,
      ).toBe(true);
    }
  });

  it("sizes #app from the viewport instead of content", () => {
    const blocks = declarationsOf(styleCss, "#app");
    expect(blocks.some((body) => /height:\s*100%/u.test(body))).toBe(true);
  });

  it("leaves inner scroll containers scrolling", () => {
    // 外壳仍是 h-screen + overflow-hidden,把滚动下放给内层容器。
    expect(appVue).toMatch(/<main\b[^>]*class="flex h-screen flex-col overflow-hidden/);
    // 内层容器没有被文档锁波及:它们自己声明 overflow-auto/overflow-y-auto。
    for (const file of [
      "../components/git/DiffViewer.vue",
      "../views/ProjectFiles.vue",
      "../views/Settings.vue",
      "../views/GitGraph.vue",
    ]) {
      const source = readFileSync(new URL(file, import.meta.url), "utf8");
      expect(source, `${file} 仍应保留内层滚动声明`).toMatch(/overflow(?:-[xy])?-(?:auto|scroll)/);
    }
  });
});
