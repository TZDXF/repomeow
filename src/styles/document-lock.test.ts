import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 回归守卫(TZD-166):文档层滚动锁只能留在文档层。
// node 环境无法真的滚动,这里锁住三件容易在后续改动里被悄悄破坏的事:
// 1) html/body 仍然钉死视口高度并关掉溢出与弹性(rubber-band),否则触屏注入的
//    带 phase 连续滚动会重新落到文档层,把整窗内容当刚体平移;
// 2) #app 仍按视口定尺寸,不跟着内容长高;
// 3) 内层滚动容器没有被一起收走 —— 文件树、diff、终端、项目详情仍各自 overflow-*。
const rawStyleCss = readFileSync(new URL("../style.css", import.meta.url), "utf8");
/** 去掉注释再解析:注释里也会有逗号与分号,否则选择器切分与声明切分会把注文当成 CSS */
const styleCss = rawStyleCss.replace(/\/\*[\s\S]*?\*\//g, "");
const appVue = readFileSync(new URL("../App.vue", import.meta.url), "utf8");

/**
 * 按 CSS 层叠取某选择器上「最后一条生效」的声明值(取不到返回 null)。
 *
 * 两道坑都要避开,否则守卫会退化成永远绿:
 * - 未锚定的 `/height:\s*100%/` 会被 `min-height: 100%` 命中。`#app` 写 min-height
 *   时它会跟着内容长高,再被文档层的 `overflow:hidden` 静默裁掉(看不到也够不着),
 *   而这正是守卫声称要拦的退化。=> 按 `;` 切声明、属性名精确比对。
 * - 同一选择器可以出现多次,浏览器取后写覆盖前写。若只判「有一块合规就过」,
 *   在锁之后追加 `#app { height: auto }` / `html, body { overflow: visible }`
 *   仍会绿,而实际生效的恰恰是后一条。=> 按块序扫描、后写覆盖前写。
 *
 * 只按出现顺序取最后一条(本守卫关心的同选择器场景特异性相同);不模拟跨特异性
 * 层叠与 @layer 优先级,那需要完整的 cascade 实现,超出这条守卫的意图。
 */
function lastDeclaration(css: string, selector: string, property: string): string | null {
  let value: string | null = null;
  for (const { groups } of css.matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g)) {
    const selectors = groups!.selector!.split(",").map((part) => part.trim());
    if (!selectors.includes(selector)) {
      continue;
    }
    for (const declaration of groups!.body!.split(";")) {
      const trimmed = declaration.trim();
      const colon = trimmed.indexOf(":");
      if (colon <= 0) {
        continue;
      }
      if (trimmed.slice(0, colon).trim() !== property) {
        continue;
      }
      value = trimmed
        .slice(colon + 1)
        .replace(/\s+/gu, "")
        .replace(/!important$/u, "");
    }
  }
  return value;
}

describe("document layer scroll lock", () => {
  it("pins html/body to the viewport and disables document overflow + rubber-band", () => {
    for (const selector of ["html", "body"]) {
      expect(lastDeclaration(styleCss, selector, "height"), `${selector} 最终生效的 height`).toBe(
        "100%",
      );
      expect(
        lastDeclaration(styleCss, selector, "overflow"),
        `${selector} 最终生效的 overflow`,
      ).toBe("hidden");
      expect(
        lastDeclaration(styleCss, selector, "overscroll-behavior"),
        `${selector} 最终生效的 overscroll-behavior`,
      ).toBe("none");
    }
  });

  it("sizes #app from the viewport instead of content", () => {
    expect(lastDeclaration(styleCss, "#app", "height"), "#app 最终生效的 height").toBe("100%");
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
