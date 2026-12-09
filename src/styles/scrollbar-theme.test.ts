import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// 回归守卫(TZD-213):应用内滚动条外观统一。node 环境渲染不出滚动条,所以这里锁住
// 「外观得以一致的那三条结构性前提」:
// 1) 全局 ::-webkit-scrollbar 只定了槽宽与滑块、没定 ::-webkit-scrollbar-button 时,
//    Windows/WebView2 会在滑块两端画出经典滚动条的上下箭头(终端右缘最显眼,
//    TZD-209 截图里「滑块与箭头不在一条线」就是箭头列 + 内侧自绘滑块两条并排);
//    必须显式 display:none 且不留宽高 —— 只写 display:none 时某些引擎仍按默认尺寸占位。
// 2) 这条规则必须是全局的(不能被 [data-theme=…] / 组件作用域包起来),否则只修到某个皮肤。
// 3) 终端自绘滑块的可见宽度要和全局 ::-webkit-scrollbar-thumb 一致:
//    默认皮肤 = 10px 盒 - 左右各 2px 透明边框 = 6px 胶囊;pixel 皮肤两边都是 10px 方块。
//    终端滑块的「盒宽」不是 CSS 里的 width,而是 xterm 的 overviewRuler.width(见设备断言),
//    所以这里把它从组件脚本里读出来一起算。
const rawStyleCss = readFileSync(new URL("../style.css", import.meta.url), "utf8");
/** 去掉注释再解析:注释里也有冒号、逗号与分号,否则会把手写说明当成声明 */
const styleCss = rawStyleCss.replace(/\/\*[\s\S]*?\*\//g, "");

const terminalView = readFileSync(
  new URL("../components/terminal/TerminalView.vue", import.meta.url),
  "utf8",
);
const terminalCss = (
  terminalView.match(/<style[^>]*>(?<body>[\s\S]*?)<\/style>/)?.groups?.body ?? ""
).replace(/\/\*[\s\S]*?\*\//g, "");

/**
 * 按 CSS 层叠取某选择器上「最后一条生效」的声明值(取不到返回 null)。
 * 组件里用 `:deep(sel)` / `:global(sel)` 包裹,这里统一剥掉包装再比对;
 * 按块序扫描、后写覆盖前写,避免「只要有一块合规就绿」而实际生效的是后追加那条。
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
      if (trimmed.slice(0, colon).trim() === property) {
        value = trimmed.slice(colon + 1).trim();
      }
    }
  }
  return value;
}

/** `10px` / `0` → 数字;取不到就抛,让守卫在声明缺失时直接变红而不是静默当 0 */
function px(value: string | null, what: string): number {
  const parsed = value?.match(/^(?<length>\d+(?:\.\d+)?)(?:px)?$/u);
  if (!parsed) {
    throw new Error(`${what} 取不到可用的像素值:${String(value)}`);
  }
  return Number(parsed.groups!.length);
}

/** 从 `border: 2px solid transparent` / `border: 0` 里取边框宽度 */
function borderWidth(shorthand: string | null, what: string): number {
  if (shorthand === "0") {
    return 0;
  }
  const parsed = shorthand?.match(/^(?<length>\d+(?:\.\d+)?)px\b/u);
  if (!parsed) {
    throw new Error(`${what} 的 border 简写无法解析为像素:${String(shorthand)}`);
  }
  return Number(parsed.groups!.length);
}

/**
 * 可见宽度:content-box 裁剪把左右两边框让出去(透明边框),border-box 则整盒都画实。
 */
function visibleWidth(boxWidth: number, border: number, clip: string | null): number {
  const inset = clip?.startsWith("content-box") ? border * 2 : 0;
  if (inset >= boxWidth) {
    throw new Error(`裁剪后无可视宽度:box=${boxWidth} border=${border} clip=${String(clip)}`);
  }
  return boxWidth - inset;
}

const THUMB = "::-webkit-scrollbar-thumb";
const PIXEL_THUMB = '[data-theme="pixel"] ::-webkit-scrollbar-thumb';
const SLIDER = ".xterm-scrollable-element > .scrollbar > .slider";
const PIXEL_SLIDER = '[data-theme="pixel"] .xterm .xterm-scrollable-element > .scrollbar > .slider';

/** 终端滑块盒宽由 xterm 的 overviewRuler.width 决定,不是 CSS width */
const terminalSliderBoxWidth = px(
  terminalView.match(/overviewRuler:\s*\{\s*width:\s*(?<width>\d+)/u)?.groups?.width ?? null,
  "TerminalView 的 overviewRuler.width",
);
const globalScrollbarWidth = px(
  lastDeclaration(styleCss, "::-webkit-scrollbar", "width"),
  "全局 ::-webkit-scrollbar 的 width",
);

describe("滚动条外观统一守卫(TZD-213)", () => {
  it("全局滚动条不再绘制箭头按钮,且不占位", () => {
    // display:none 是「不画」,宽高归零是「不留槽」:只写 display:none 时
    // 部分 Chromium 版本仍按默认按钮尺寸给滑块让出空间(滑块被挤到轨道中间)。
    expect(lastDeclaration(styleCss, "::-webkit-scrollbar-button", "display")).toBe("none");
    expect(lastDeclaration(styleCss, "::-webkit-scrollbar-button", "width")).toBe("0");
    expect(lastDeclaration(styleCss, "::-webkit-scrollbar-button", "height")).toBe("0");
  });

  it("箭头按钮规则是全局生效的,没有缩进到某个皮肤/容器里", () => {
    // 若它被写成 [data-theme="pixel"] ::-webkit-scrollbar-button,其余皮肤会重新长出箭头
    const buttonSelectors = [...styleCss.matchAll(/(?<selector>[^{}]+)\{/g)]
      .flatMap(({ groups }) => groups!.selector!.split(","))
      .map((part) => part.trim())
      .filter((selector) => selector.includes("::-webkit-scrollbar-button"));
    expect(buttonSelectors.length, "应该恰好有一条 button 规则").toBe(1);
    expect(buttonSelectors).toEqual(["::-webkit-scrollbar-button"]);
  });

  it("终端滑块的盒宽与全局槽宽一致(10px),不是另一套几何", () => {
    expect(terminalSliderBoxWidth).toBe(globalScrollbarWidth);
  });

  it("默认皮肤:终端滑块与全局滑块同为 6px 胶囊", () => {
    const thumbBorder = borderWidth(lastDeclaration(styleCss, THUMB, "border"), THUMB);
    const thumbClip = lastDeclaration(styleCss, THUMB, "background-clip");
    const slideBorder = borderWidth(
      lastDeclaration(terminalCss, SLIDER, "border"),
      `${SLIDER}(terminal)`,
    );
    const slideClip = lastDeclaration(terminalCss, SLIDER, "background-clip");
    // 全局滑块必须仍是 content-box 裁剪,否则全局本身变粗(10px),守卫会跟着滑走
    expect(thumbClip).toBe("content-box");
    // 终端滑块必须带 !important:见 terminal-viewport.test.ts 的层叠说明
    expect(slideClip).toBe("content-box !important");
    expect(visibleWidth(globalScrollbarWidth, thumbBorder, thumbClip)).toBe(6);
    expect(visibleWidth(terminalSliderBoxWidth, slideBorder, slideClip)).toBe(6);
    expect(lastDeclaration(styleCss, THUMB, "border-radius"), "全局滑块仍是胶囊").toBe("9999px");
    expect(lastDeclaration(terminalCss, SLIDER, "border-radius")).toBe("9999px");
  });

  it("pixel 皮肤:两边都是 10px 方块,不留下 6px 的例外", () => {
    const thumbBorder = borderWidth(lastDeclaration(styleCss, PIXEL_THUMB, "border"), PIXEL_THUMB);
    const thumbClip = lastDeclaration(styleCss, PIXEL_THUMB, "background-clip");
    const slideBorder = borderWidth(
      lastDeclaration(terminalCss, PIXEL_SLIDER, "border"),
      `${PIXEL_SLIDER}(terminal)`,
    );
    const slideClip = lastDeclaration(terminalCss, PIXEL_SLIDER, "background-clip");
    expect(thumbClip).toBe("border-box");
    // 基础规则的 content-box 也是 !important,所以这条 override 同样必须是 !important
    expect(slideClip).toBe("border-box !important");
    expect(visibleWidth(globalScrollbarWidth, thumbBorder, thumbClip)).toBe(10);
    expect(visibleWidth(terminalSliderBoxWidth, slideBorder, slideClip)).toBe(10);
  });
});
