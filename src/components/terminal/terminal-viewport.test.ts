import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 回归守卫(TZD-209 / TZD-213):macOS(WKWebView)下终端右侧白条 / 薄荷小岛主题下右缘竖条,
// 以及终端自绘滑块与应用其它滚动条的粗细不一致。
//
// node 环境渲染不出原生滚动条,所以这里锁住「竖条得以出现的那几个结构性前提」:
// 1) .xterm-viewport 不能再带原生滚动条槽位 —— xterm 6 的滚动由自绘
//    ScrollableElement 承担,这个原生视口的 scrollHeight === clientHeight(没有可滚量),
//    overflow:scroll 只是给系统留一条永远画不出内容的空轨道。而它恰好落在 .xterm 的右内边距里
//    (视口 right:0 绝对定位盖住了内边距),所以任何主题都会在那里显示一条竖条:
//    Chromium/WebView2 上被全局 ::-webkit-scrollbar 主题化成透明轨道(看不见),
//    WKWebView 只认 ::-webkit-scrollbar 的几何(width),轨道由系统绘制且外观跟随页面的
//    color-scheme(即应用亮/暗主题:`:root` 为 light、`.dark` 为 dark),亮色下是近白轨道、
//    暗色下是带 vibrancy 的棕调轨道,且不取主题的 --scrollbar-thumb 令牌 ——
//    这就是「薄荷小岛」奶油底/深棕底上那条很明显的竖条(默认浅色主题里同一个槽位也在,
//    只是白底上看不出来)。
// 2) overview ruler 画布不画 —— 它的几何正好是「10px 宽 + 屏幕高度 + 贴右边缘」,
//    与竖条形状一致(也是 TZD-144 那条白线的成因),本应用只借它的 width 给自绘滚动条定宽。
// 3) 终端 chrome 除了自绘滑块外不得有任何不透明绘制面 —— 右缘那条 8px 内边距里只要有人
//    画底色/描边/阴影,就会借任意主题变成一条竖条。
// 4) 反过来别把该留的东西删掉:.xterm 的内边距仍由 FitAddon 扣除、自绘滚动条仍被主题化,
//    否则竖条会换成「末行溢出」或「滚动条不可见」的回退。
const terminalView = readFileSync(new URL("./TerminalView.vue", import.meta.url), "utf8");

/** 取出 <style scoped> 块并去掉注释(注释里也有冒号与分号,不剥会把注文当声明) */
const styleCss = (
  terminalView.match(/<style[^>]*>(?<body>[\s\S]*?)<\/style>/)?.groups?.body ?? ""
).replace(/\/\*[\s\S]*?\*\//g, "");

/**
 * 按 CSS 层叠取某选择器上「最后一条生效」的声明值(取不到返回 null)。
 * 组件里用 `:deep(sel)`(:global(sel))包裹,这里统一剥掉包装再比对;按块序扫描让后写覆盖前写,
 * 避免「只要有一块合规就绿」而实际生效的是后追加那条。
 */
function lastDeclaration(css: string, selector: string, property: string): string | null {
  let value: string | null = null;
  for (const { groups } of css.matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g)) {
    const selectors = groups!
      .selector!.split(",")
      .map((part) => part.trim().replace(/^:(?:deep|global)\(\s*(?<inner>.*?)\s*\)$/, "$<inner>"));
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

describe("终端右缘竖条回归守卫(TZD-209)", () => {
  it("原生视口不再保留系统滚动条槽位,底色保持透明", () => {
    const overflow = lastDeclaration(styleCss, ".xterm-viewport", "overflow");
    const overflowY = lastDeclaration(styleCss, ".xterm-viewport", "overflow-y");
    // hidden 才是「不显示也不占位」;scroll / auto 都会让系统在 macOS 上画出轨道
    expect(overflow).toBe("hidden");
    expect(overflowY).not.toBe("scroll");
    expect(overflowY).not.toBe("auto");
    expect(lastDeclaration(styleCss, ".xterm-viewport", "background-color")).toBe("transparent");
    // 第二道防线:即使 overflow 被改回 scroll/auto,也不留槽、不画轨道
    expect(lastDeclaration(styleCss, ".xterm-viewport", "scrollbar-width")).toBe("none");
    expect(lastDeclaration(styleCss, ".xterm-viewport::-webkit-scrollbar", "width")).toBe("0");
    expect(lastDeclaration(styleCss, ".xterm-viewport::-webkit-scrollbar", "height")).toBe("0");
  });

  it("overview ruler 画布不参与绘制,且优先级高于 xterm 的内联 display", () => {
    // xterm 在 Buffers.activateNormalBuffer() 的 onBufferActivate 回调里给这块画布写内联
    // `style.display = 'block'`(进出全屏 TUI 一次就写一回),内联样式压过 scoped 样式表,
    // 所以这条规则必须是 !important;否则「第二绘制面不画」的防线只在首次 alt buffer 前有效。
    expect(lastDeclaration(styleCss, ".xterm-decoration-overview-ruler", "display")).toBe(
      "none !important",
    );
  });

  // 右缘竖条的共性根源是「终端 chrome 上有第二个绘制面」:自绘滑块之外,任何不透明底色 /
  // 描边 / 阴影 / 外轮廓都会落在右内边距或屏幕边缘,在不同主题下显成一条竖条
  // (薄荷小岛只是底色调对比最明显的那一个)。
  it("终端 chrome 除自绘滑块外不得有不透明绘制面", () => {
    const offenders: string[] = [];
    for (const { groups } of styleCss.matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g)) {
      const selectors = groups!.selector!.split(",").map((part) => part.trim());
      const declarationList = groups!
        .body!.split(";")
        .map((declaration) => declaration.trim())
        .filter(Boolean)
        .map((declaration) => {
          const colon = declaration.indexOf(":");
          return {
            name: declaration.slice(0, colon).trim(),
            value: declaration.slice(colon + 1).trim(),
          };
        });
      for (const selector of selectors) {
        const target = selector.replace(/^:deep\(\s*(?<inner>.*?)\s*\)$/, "$<inner>");
        if (!target.includes(".xterm") || target.includes(".slider")) {
          continue;
        }
        for (const { name, value } of declarationList) {
          const isBackground = /^background(?<level>-color)?$/.test(name);
          const isBorder =
            /^border(?<side>-(?<lane>top|right|bottom|left|width|style|color))?$/.test(name);
          const isPaint = isBackground || isBorder || /^(?<paint>box-shadow|outline)$/.test(name);
          if (!isPaint) {
            continue;
          }
          const harmless =
            ["transparent", "none", "0", "0px"].includes(value) ||
            (isBorder && /^(?<clean>0|solid transparent|none)/.test(value));
          if (!harmless) {
            offenders.push(`${target} { ${name}: ${value} }`);
          }
        }
      }
    }
    expect(offenders).toEqual([]);
    // 自绘滑块是终端唯一允许的“有色块”,它的胶囊几何必须仍在(存上方用例覆盖圆角/裁剪)
    expect(
      lastDeclaration(styleCss, ".xterm-scrollable-element > .scrollbar > .slider", "border"),
    ).toBe("2px solid transparent");
  });

  it("内边距仍留在 .xterm 内、自绘滚动条仍被主题化", () => {
    // FitAddon 只扣除 .xterm 自身的内边距,挪到外层容器会让末行溢出可视区
    expect(lastDeclaration(styleCss, ".xterm", "padding")).toBe("0.5rem");
    expect(lastDeclaration(styleCss, ".xterm", "height")).toBe("100%");
    // 原生滚动条不再可见后,终端唯一的滚动条就是这条自绘滑块,不能失去圆角
    expect(
      lastDeclaration(
        styleCss,
        ".xterm-scrollable-element > .scrollbar > .slider",
        "border-radius",
      ),
    ).toBe("9999px");
  });

  // TZD-213:滑块的颜色不在这份样式表里 —— xterm 自己往 `.xterm` 里注入 <style>
  // (DOM 中在组件样式表之后)
  //   `.xterm .xterm-scrollable-element > .scrollbar > .slider { background: <色> }`
  // 而 `background` 简写会把 background-clip 重置回 border-box:基础态特异性 (0,4,0)
  // 与本规则经 scoped 编译后相同、hover/active 态 (0,5,0) 还更高,顺序与特异性都救不了。
  // 所以这条断言的考点不是「写了 content-box」而是「能活过层叠」——去掉 !important 时
  // 产物里 getComputedStyle(slider).backgroundClip 实测为 border-box(滑块铺满 10px 盒、
  // 只剩圆角,比全局 ::-webkit-scrollbar-thumb 的 6px 胶囊粗 4px)。
  it("滑块裁剪带 !important,能压过 xterm 注入的 background 简写", () => {
    expect(
      lastDeclaration(
        styleCss,
        ".xterm-scrollable-element > .scrollbar > .slider",
        "background-clip",
      ),
    ).toBe("content-box !important");
  });

  // pixel 皮肤的全局滚动条是有意做的 10px 方块(style.css 里 border:0 + 圆角 0 +
  // clip border-box),终端滑块不跟着改就会成为该系统里唯一的 6px 胶囊。
  it("pixel 皮肤下滑块跟全局一样是满宽方块", () => {
    const pixelSlider =
      '[data-theme="pixel"] .xterm .xterm-scrollable-element > .scrollbar > .slider';
    expect(lastDeclaration(styleCss, pixelSlider, "border")).toBe("0");
    expect(lastDeclaration(styleCss, pixelSlider, "border-radius")).toBe("0");
    // 同样必须是 !important:基础规则的 content-box 也是 !important,
    // 非 important 的 border-box 永远压不过它
    expect(lastDeclaration(styleCss, pixelSlider, "background-clip")).toBe("border-box !important");
  });
});
