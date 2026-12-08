import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 回归守卫(TZD-209):macOS(WKWebView)下终端右侧白条。
//
// node 环境渲染不出原生滚动条,所以这里锁住「白条得以出现的那几个结构性前提」:
// 1) .xterm-viewport 不能再带原生滚动条槽位 —— xterm 6 的滚动由自绘
//    ScrollableElement 承担,这个原生视口的 scrollHeight === clientHeight(没有可滚量),
//    overflow:scroll 只是给系统留了一条永远画不出内容的空轨道;Chromium/WebView2 上
//    它被全局 ::-webkit-scrollbar 主题化成透明轨道(不可见),但 WKWebView 不实现
//    ::-webkit-scrollbar,系统按 NSWindow 外观(与应用内亮/暗主题无关)把这条空轨道
//    画成浅色,于是深色终端右侧出现贯穿整个终端高度的白条。
// 2) overview ruler 画布不画 —— 它的几何正好是「10px 宽 + 屏幕高度 + 贴右边缘」,
//    与白条形状一致(也是 TZD-144 那条白线的成因),本应用只借它的 width 给自绘滚动条定宽。
// 3) 反过来别把该留的东西删掉:.xterm 的内边距仍由 FitAddon 扣除、自绘滚动条仍被主题化,
//    否则白条会换成「末行溢出」或「滚动条不可见」的回退。
const terminalView = readFileSync(new URL("./TerminalView.vue", import.meta.url), "utf8");

/** 取出 <style scoped> 块并去掉注释(注释里也有冒号与分号,不剥会把注文当声明) */
const styleCss = (
  terminalView.match(/<style[^>]*>(?<body>[\s\S]*?)<\/style>/)?.groups?.body ?? ""
).replace(/\/\*[\s\S]*?\*\//g, "");

/**
 * 按 CSS 层叠取某选择器上「最后一条生效」的声明值(取不到返回 null)。
 * 组件里用 `:deep(sel)` 包裹,这里统一剥掉包装再比对;按块序扫描让后写覆盖前写,
 * 避免「只要有一块合规就绿」而实际生效的是后追加那条。
 */
function lastDeclaration(css: string, selector: string, property: string): string | null {
  let value: string | null = null;
  for (const { groups } of css.matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g)) {
    const selectors = groups!
      .selector!.split(",")
      .map((part) => part.trim().replace(/^:deep\(\s*(?<inner>.*?)\s*\)$/, "$<inner>"));
    if (!selectors.includes(selector)) {
      continue;
    }
    for (const declaration of groups!.body!.split(";")) {
      const trimmed = declaration.trim();
      const colon = trimmed.indexOf(":");
      if (colon <= 0) {
        continue;
      }
      const name = trimmed.slice(0, colon).trim();
      if (name === property) {
        value = trimmed.slice(colon + 1).trim();
      }
    }
  }
  return value;
}

describe("终端右侧白条回归守卫(TZD-209)", () => {
  it("原生视口不再保留系统滚动条槽位,底色保持透明", () => {
    const overflow = lastDeclaration(styleCss, ".xterm-viewport", "overflow");
    const overflowY = lastDeclaration(styleCss, ".xterm-viewport", "overflow-y");
    // hidden 才是「不显示也不占位」;scroll / auto 都会让系统在 macOS 上画出空轨道
    expect(overflow).toBe("hidden");
    expect(overflowY).not.toBe("scroll");
    expect(overflowY).not.toBe("auto");
    expect(lastDeclaration(styleCss, ".xterm-viewport", "background-color")).toBe("transparent");
  });

  it("overview ruler 画布不参与绘制,且优先级高于 xterm 的内联 display", () => {
    // xterm 在 Buffers.activateNormalBuffer() 的 onBufferActivate 回调里给这块画布写内联
    // `style.display = 'block'`(进出全屏 TUI 一次就写一回),内联样式压过 scoped 样式表,
    // 所以这条规则必须是 !important;否则「第二绘制面不画」的防线只在首次 alt buffer 前有效。
    expect(lastDeclaration(styleCss, ".xterm-decoration-overview-ruler", "display")).toBe(
      "none !important",
    );
  });

  it("内边距仍留在 .xterm 内、自绘滚动条仍被主题化", () => {
    // FitAddon 只扣除 .xterm 自身的内边距,挪到外层容器会让末行溢出可视区
    expect(lastDeclaration(styleCss, ".xterm", "padding")).toBe("0.5rem");
    expect(lastDeclaration(styleCss, ".xterm", "height")).toBe("100%");
    // 原生滚动条不再可见后,终端唯一的滚动条就是这条自绘滑块,不能失去圆角/内缩胶囊样式
    expect(
      lastDeclaration(
        styleCss,
        ".xterm-scrollable-element > .scrollbar > .slider",
        "background-clip",
      ),
    ).toBe("content-box");
    expect(
      lastDeclaration(
        styleCss,
        ".xterm-scrollable-element > .scrollbar > .slider",
        "border-radius",
      ),
    ).toBe("9999px");
  });
});
