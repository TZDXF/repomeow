import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// TZD-222 回归守卫:分段控件(.segmented-control)选中/未选中/悬停三态。
// node 环境不能真实渲染,这里从 src/style.css 的皮肤令牌块解析「实际生效」的填充与文字色,
// 再按 WCAG 2.x 相对亮度断言三件事:
// 1) 5 皮肤 × 亮/暗 都定义了整套 --segmented-* 令牌,且取值只由现有令牌派生(无颜色字面量);
// 2) 选中文字 vs 选中底、未选中文字 vs 各类宿主底、悬停文字 vs 悬停底,全部 ≥ 4.5:1;
// 3) 悬停底不得回落成与选中底同值(否则「悬停的未选中项」又会与「选中项」同貌),
//    pixel 皮肤的 Palette Swap 例外显式列白:它的悬停底必须等于 --accent(#ffec27)。
// 玻璃皮肤不在本规则作用域内(继续走 --tab-active-*,由 glass-tabs.test.ts 单独守卫)。
const styleCss = readFileSync(new URL("../style.css", import.meta.url), "utf8"),
  ruleCss = readFileSync(new URL("./segmented-control.css", import.meta.url), "utf8"),
  // 去注释 + 压平空白:断言只看真正生效的规则文本,不被注释里的示例色值/选择器文本干扰
  ruleCssCode = ruleCss.replace(/\/\*[^]*?\*\//g, "").replace(/\s+/g, " ");

/** WCAG 相对亮度 */
function luminance([r, g, b]: number[]): number {
  const channel = (value: number) => {
    const v = value / 255;
    return v <= 0.039_28 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(r!) + 0.7152 * channel(g!) + 0.0722 * channel(b!);
}

/** WCAG 对比度 */
function contrast(foreground: number[], background: number[]): number {
  const [l1, l2] = [luminance(foreground), luminance(background)].sort((a, b) => b - a);
  return (l1! + 0.05) / (l2! + 0.05);
}

function hex(rgb: number[]): string {
  return `#${rgb.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;
}

/** 按块抽规则(去注释),避免注释里的选择器文本/花括号干扰匹配 */
function rules(css: string) {
  return [
    ...css.replace(/\/\*[^]*?\*\//g, "").matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g),
  ].map(({ groups }) => ({ selector: groups!.selector!.trim(), body: groups!.body!.trim() }));
}

/** 取选择器归一化(去掉换行与多余空白)后等于 target 的块体;找不到返回 undefined */
function blockBody(css: string, target: string): string | undefined {
  const normalized = (text: string) => text.replace(/\s+/g, " ");
  return rules(css).find(({ selector }) => normalized(selector) === normalized(target))?.body;
}

function declarations(bodies: (string | undefined)[]): Map<string, string> {
  const map = new Map<string, string>();
  for (const body of bodies) {
    if (!body) {
      continue;
    }
    for (const { groups } of body.matchAll(/(?<name>--[a-z0-9-]+)\s*:\s*(?<value>[^;]+);/g)) {
      map.set(groups!.name!, groups!.value!.trim().replace(/\s+/g, " "));
    }
  }
  return map;
}

/** 按顶层逗号切分参数(忽略括号内的逗号),用于解析 color-mix 的内层函数 */
function splitTopLevel(text: string): string[] {
  const out: string[] = [];
  let depth = 0,
    current = "";
  for (const char of text) {
    if (char === "(") {
      depth += 1;
    } else if (char === ")") {
      depth -= 1;
    }
    if (char === "," && depth === 0) {
      out.push(current);
      current = "";
      continue;
    }
    current += char;
  }
  out.push(current);
  return out;
}

/**
 * 选择器特异性,压成「id × 10^6 + class × 10^3 + element」的可比较数值。
 * 只覆盖本仓库实际用到的形态(:root / .class / [attr] / 伪类),
 * :is() / :not() / :has() 取参数中最高的一项累加,:where() 恒为 0。
 * 用途见 TZD-223 回归守卫:同名冲突时靠数值比较抓「特异性被基础规则压掉」的 bug。
 */
function specificity(selector: string): number {
  const scan = (text: string): number => {
    let score = 0,
      i = 0;
    const readIdent = () => {
      while (i < text.length && /[\w-]/.test(text[i]!)) {
        i += 1;
      }
    };
    while (i < text.length) {
      const char = text[i]!;
      if (char === "#") {
        score += 1_000_000;
        i += 1;
        readIdent();
      } else if (char === ".") {
        score += 1000;
        i += 1;
        readIdent();
      } else if (char === "[") {
        score += 1000;
        i += 1;
        while (i < text.length && text[i] !== "]") {
          i += 1;
        }
        i += 1;
      } else if (char === ":") {
        i += 1;
        let name = "";
        while (i < text.length && /[a-z]/.test(text[i]!)) {
          name += text[i];
          i += 1;
        }
        if (text[i] === "(") {
          let depth = 1;
          i += 1;
          const start = i;
          while (i < text.length && depth > 0) {
            if (text[i] === "(") {
              depth += 1;
            } else if (text[i] === ")") {
              depth -= 1;
              if (depth === 0) {
                break;
              }
            }
            i += 1;
          }
          const inner = text.slice(start, i);
          i += 1;
          if (name === "where") {
            continue;
          }
          if (name === "is" || name === "not" || name === "has") {
            score += Math.max(0, ...splitTopLevel(inner).map((part) => scan(part)));
          } else {
            score += 1000;
          }
        } else {
          score += 1000;
        }
      } else {
        i += 1;
      }
    }
    return score;
  };
  return scan(selector.replace(/>/g, " ").replace(/\s+/g, " ").trim());
}

/** OKLCH -> sRGB(0–255),CSS Color 4 的 OKLab 矩阵 */
function oklchToRgb(lightness: number, chroma: number, hue: number): number[] {
  const a = chroma * Math.cos((hue * Math.PI) / 180),
    b = chroma * Math.sin((hue * Math.PI) / 180);
  const lPrime = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b) ** 3,
    mPrime = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b) ** 3,
    sPrime = (lightness - 0.089_484_177_5 * a - 1.291_485_548 * b) ** 3;
  const linear = [
    4.076_741_662_1 * lPrime - 3.307_711_591_3 * mPrime + 0.230_969_929_2 * sPrime,
    -1.268_438_004_6 * lPrime + 2.609_757_401_1 * mPrime - 0.341_319_396_5 * sPrime,
    -0.004_196_086_3 * lPrime - 0.703_418_614_7 * mPrime + 1.707_614_701 * sPrime,
  ];
  return linear.map((value) => {
    const v = Math.min(1, Math.max(0, value));
    return (v <= 0.003_130_8 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055) * 255;
  });
}

const NAMED_COLORS: Record<string, number[]> = {
  transparent: [0, 0, 0],
  white: [255, 255, 255],
  black: [0, 0, 0],
};

/**
 * 解析 hex / rgb() / oklch() / var() / color-mix(),返回 [r, g, b]。
 * 令牌层里的颜色都是不透明的;透明度只用于描边环(不参与文字对比度断言)。
 */
function resolve(value: string, vars: Map<string, string>, depth = 0): number[] {
  if (depth > 12) {
    throw new Error(`变量解析层级过深: ${value}`);
  }
  const text = value.trim();

  const variable = text.match(/^var\((?<name>--[a-z0-9-]+)/);
  if (variable) {
    const declared = vars.get(variable.groups!.name!);
    if (!declared) {
      throw new Error(`未定义的变量 ${variable.groups!.name}`);
    }
    return resolve(declared, vars, depth + 1);
  }

  if (text.startsWith("color-mix(")) {
    const parts = splitTopLevel(text.slice("color-mix(".length, -1));
    if (parts.length !== 3 || !parts[0]!.trim().startsWith("in srgb")) {
      throw new Error(`无法解析的 color-mix: ${text}`);
    }
    const firstPart = parts[1]!.trim(),
      weighted = firstPart.match(/^(?<color>.*?)(?<weight>\d+(?:\.\d+)?)%$/);
    if (!weighted) {
      throw new Error(`color-mix 缺少百分比权重: ${firstPart}`);
    }
    const weight = Number(weighted.groups!.weight) / 100,
      first = resolve(weighted.groups!.color!.trim(), vars, depth + 1),
      second = resolve(parts[2]!.trim(), vars, depth + 1);
    return first.map((channel, index) => channel * weight + (second[index] ?? 0) * (1 - weight));
  }

  const hexMatch = text.match(/^#(?<hex>[0-9a-f]{6})(?:[0-9a-f]{2})?$/i);
  if (hexMatch) {
    const raw = hexMatch.groups!.hex!;
    return [0, 2, 4].map((offset) => Number.parseInt(raw.slice(offset, offset + 2), 16));
  }

  const rgb = text.match(/^rgb\(\s*(?<r>\d+)\s+(?<g>\d+)\s+(?<b>\d+)\s*\)$/);
  if (rgb) {
    return [rgb.groups!.r, rgb.groups!.g, rgb.groups!.b].map(Number);
  }

  const oklch = text.match(
    /^oklch\(\s*(?<l>\d+(?:\.\d+)?%?)\s+(?<c>\d+(?:\.\d+)?)\s+(?<h>\d+(?:\.\d+)?)(?:deg)?\s*\)$/,
  );
  if (oklch) {
    const lightnessText = oklch.groups!.l!,
      lightness = lightnessText.endsWith("%")
        ? Number(lightnessText.slice(0, -1)) / 100
        : Number(lightnessText);
    return oklchToRgb(lightness, Number(oklch.groups!.c), Number(oklch.groups!.h));
  }

  const named = NAMED_COLORS[text.toLowerCase()];
  if (named) {
    return named;
  }
  throw new Error(`无法解析的颜色值: ${value}`);
}

const rootBlock = blockBody(styleCss, ":root, .theme-preview"),
  darkBlock = blockBody(styleCss, ".dark"),
  islandBlock = blockBody(styleCss, '[data-theme="island"]'),
  islandDarkBlock = blockBody(styleCss, '[data-theme="island"].dark'),
  pixelBlock = blockBody(styleCss, '[data-theme="pixel"]'),
  pixelDarkBlock = blockBody(styleCss, '[data-theme="pixel"].dark');

/** 暗色块只覆盖部分令牌,按真实层叠把亮色块垫在下面 */
const skins = {
  "default 亮": [rootBlock],
  "default 暗": [rootBlock, darkBlock],
  "island 亮": [islandBlock],
  "island 暗": [islandBlock, islandDarkBlock],
  "pixel 亮": [pixelBlock],
  "pixel 暗": [pixelBlock, pixelDarkBlock],
} as Record<string, (string | undefined)[]>;

const SEGMENTED_TOKENS = [
  "--segmented-active-surface",
  "--segmented-active-foreground",
  "--segmented-inactive-foreground",
  "--segmented-hover-surface",
  "--segmented-hover-foreground",
  "--segmented-active-ring",
] as const;

/** 未选中标签可能落在这些宿主面上(页面底 / 弹窗底 / muted 容器 / 卡片) */
const HOST_TOKENS = ["--background", "--popover", "--muted", "--card"] as const;

const skinVars = Object.fromEntries(
  Object.entries(skins).map(([label, bodies]) => [label, declarations(bodies)]),
) as Record<string, Map<string, string>>;

/** 每个皮肤亮/暗的生效取值 */
function paletteOf(label: string) {
  const vars = skinVars[label]!,
    token = (name: string) => {
      const value = vars.get(name);
      if (!value) {
        throw new Error(`${label} 缺少 ${name}`);
      }
      return resolve(value, vars);
    };
  return {
    activeSurface: token("--segmented-active-surface"),
    activeForeground: token("--segmented-active-foreground"),
    inactiveForeground: token("--segmented-inactive-foreground"),
    hoverSurface: token("--segmented-hover-surface"),
    hoverForeground: token("--segmented-hover-foreground"),
    activeRing: token("--segmented-active-ring"),
    muted: token("--muted"),
    accent: token("--accent"),
    hosts: Object.fromEntries(HOST_TOKENS.map((name) => [name, token(name)])),
  };
}

describe("分段控件三态令牌(TZD-222)", () => {
  it("三种皮肤 × 亮/暗各定义一整套 --segmented-* 令牌", () => {
    for (const [label, vars] of Object.entries(skinVars)) {
      for (const token of SEGMENTED_TOKENS) {
        expect(vars.has(token), `${label} 缺少 ${token}`).toBe(true);
      }
    }
    // 灯下黑:令牌必须落在皮肤块内(而不是只写在 :root 让暗色/皮肤继承亮色取值)
    for (const token of SEGMENTED_TOKENS) {
      expect(islandBlock, `island 亮缺少 ${token}`).toContain(`${token}:`);
      expect(islandDarkBlock, `island 暗缺少 ${token}`).toContain(`${token}:`);
      expect(pixelBlock, `pixel 亮缺少 ${token}`).toContain(`${token}:`);
      expect(pixelDarkBlock, `pixel 暗缺少 ${token}`).toContain(`${token}:`);
      expect(darkBlock, `default 暗缺少 ${token}`).toContain(`${token}:`);
    }
  });

  it("令牌取值只由现有令牌派生,不新增颜色字面量", () => {
    for (const body of [
      rootBlock,
      darkBlock,
      islandBlock,
      islandDarkBlock,
      pixelBlock,
      pixelDarkBlock,
    ]) {
      const flat = body!.replace(/\s+/g, " ");
      for (const { groups } of flat.matchAll(
        /(?<name>--segmented-[a-z-]+)\s*:\s*(?<value>[^;]+);/g,
      )) {
        expect(groups!.value!, `${groups!.name} 用了颜色字面量`).not.toMatch(
          /#(?:[0-9a-f]{3,8})|rgb\(|rgba\(|hsl\(|oklch\(|lab\(|lch\(/i,
        );
        // 允许的写法只有 var(...) 与 color-mix(in srgb, ...) 两种
        expect(groups!.value!, `${groups!.name} 取值形态不在契约内`).toMatch(
          /^(?:var\(--[a-z0-9-]+\)|color-mix\(\s*in srgb,\s*var\(--[a-z0-9-]+\)\s+\d+(?:\.\d+)?%,\s+(?:var\(--[a-z0-9-]+\)|transparent)\s*\))$/,
        );
      }
    }
  });

  it("选中底不得等于 --muted(否则悬停与选中又同貌)", () => {
    for (const label of Object.keys(skins)) {
      const palette = paletteOf(label),
        ratio = contrast(palette.activeSurface, palette.muted);
      expect(
        hex(palette.activeSurface),
        `${label} 选中底与 --muted 同值 ${hex(palette.activeSurface)}`,
      ).not.toBe(hex(palette.muted));
      expect(ratio, `${label} 选中底/muted 比值 ${ratio.toFixed(2)}:1`).toBeGreaterThan(1);
    }
  });

  it("选中文字 vs 选中填充 ≥ 4.5:1(12px 标签不适用大字号 3:1 例外)", () => {
    for (const label of Object.keys(skins)) {
      const palette = paletteOf(label),
        ratio = contrast(palette.activeForeground, palette.activeSurface);
      expect(
        ratio,
        `${label} 选中文字 ${hex(palette.activeForeground)} on ${hex(palette.activeSurface)} ${ratio.toFixed(2)}:1`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("未选中文字 vs 各类宿主底 ≥ 4.5:1(island 亮 2.52–2.94 的回归点)", () => {
    for (const label of Object.keys(skins)) {
      const palette = paletteOf(label);
      for (const [hostName, hostColor] of Object.entries(palette.hosts)) {
        const ratio = contrast(palette.inactiveForeground, hostColor);
        expect(
          ratio,
          `${label} 未选中文字 on ${hostName}(${hex(hostColor)}) ${ratio.toFixed(2)}:1`,
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("悬停文字 vs 悬停填充 ≥ 4.5:1", () => {
    for (const label of Object.keys(skins)) {
      const palette = paletteOf(label),
        ratio = contrast(palette.hoverForeground, palette.hoverSurface);
      expect(
        ratio,
        `${label} 悬停文字 ${hex(palette.hoverForeground)} on ${hex(palette.hoverSurface)} ${ratio.toFixed(2)}:1`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("悬停底不得回落成与选中底同值;pixel 的 Palette Swap 例外显式列白", () => {
    for (const label of Object.keys(skins)) {
      const palette = paletteOf(label);
      expect(
        hex(palette.hoverSurface),
        `${label} 悬停底与选中底同值 ${hex(palette.hoverSurface)}`,
      ).not.toBe(hex(palette.activeSurface));
    }
    // pixel 保留 Palette Swap:未选中悬停底必须正好是 --accent 黄,选中底必须是卡片底
    for (const label of ["pixel 亮", "pixel 暗"] as const) {
      const palette = paletteOf(label);
      expect(hex(palette.hoverSurface), `${label} 悬停底应为 Palette Swap 黄`).toBe("#ffec27");
      expect(hex(palette.hoverSurface), `${label} 悬停底应等于 --accent`).toBe(hex(palette.accent));
      expect(hex(palette.activeSurface), `${label} 选中底应为卡片底`).toBe(
        label === "pixel 亮" ? "#ffffff" : "#1d2b53",
      );
    }
  });

  it("默认皮肤亮色:选中底与悬停底不再是同一个 oklch(0.97) 值", () => {
    // 回归点:default 亮的 --muted 与 --accent 同为 oklch(0.97 0 0),旧实现里
    // 「悬停的未选中项」与「选中项」完全同貌(填充 1.09 / 1.09)。
    const palette = paletteOf("default 亮");
    expect(hex(palette.activeSurface)).not.toBe(hex(palette.hoverSurface));
    expect(contrast(palette.activeSurface, palette.hoverSurface)).toBeGreaterThan(1.1);
  });
});

describe("分段控件统一规则作用域与线索", () => {
  const normalized = ruleCss.replace(/\s+/g, " ");

  it("显式排除两种玻璃皮肤,玻璃继续走自己的 --tab-active-*", () => {
    // 皮肤只挂在 documentElement 上,所以作用域必须是 :root:not(...):
    // 裸 :not(:is(...)) 前缀会命中玻璃皮肤里的任意非玻璃祖先,反而漏进玻璃作用域。
    expect(normalized).toMatch(
      /:root:not\(:is\(\[data-theme="glassmorphism"\], \[data-theme="glass-pro"\]\)\)/,
    );
    // 反向守卫:每条命中 .segmented-control 的规则都必须带玻璃排除作用域或 pixel 皮肤前缀,
    // 不允许出现「裸 .segmented-control」规则漏进玻璃皮肤。
    const scopedSelectors = rules(ruleCssCode)
      .map(({ selector }) => selector)
      .filter((selector) => selector.includes(".segmented-control"));
    expect(scopedSelectors.length).toBeGreaterThan(0);
    for (const selector of scopedSelectors) {
      expect(selector, `规则缺少玻璃排除作用域: ${selector}`).toMatch(
        /^(?::root:not\(:is\(\[data-theme="glassmorphism"\], \[data-theme="glass-pro"\]\)\)|:root\[data-theme="pixel"\]:not\(:is\(\[data-theme="glassmorphism"\], \[data-theme="glass-pro"\]\)\))(?:\.dark)?\s*\.segmented-control/,
      );
    }
    // 玻璃的激活态令牌与规则保持原样(本文件不得声明 --tab-active-*)
    expect(ruleCssCode).not.toMatch(/--tab-active-/);
  });

  it("命中范围覆盖选中态与未选中项的悬停态(原生 button 与 data-slot 控件统一)", () => {
    for (const state of ['[aria-pressed="true"]', '[aria-selected="true"]', "[data-active]"]) {
      expect(normalized, `缺少选中态 ${state}`).toContain(state);
    }
    expect(normalized).toContain(".segmented-control >");
    // 未选中项 = 选中态取反;悬停规则必须存在,且不能只换文字不换底
    expect(normalized).toMatch(
      /\.segmented-control > :not\(:is\(\[aria-pressed="true"\], \[aria-selected="true"\], \[data-active\]\)\):not\(\s*:disabled\s*\):hover/,
    );
    expect(normalized).toMatch(
      /:hover\s*\{ background-color: var\(--segmented-hover-surface\); color: var\(--segmented-hover-foreground\); \}/,
    );
  });

  it("选中态同时具备至少两条差异线索:填充 + 文字色 + 600 字重 + 描边环", () => {
    const activeRule = rules(ruleCss).find(
      ({ body }) =>
        body.includes("var(--segmented-active-surface)") &&
        body.includes("box-shadow:") &&
        !body.includes(":hover"),
    );
    expect(activeRule, "缺少选中态规则").toBeTruthy();
    expect(activeRule!.selector).toContain('[aria-pressed="true"]');
    expect(activeRule!.body).toMatch(/background-color: var\(--segmented-active-surface\)/);
    expect(activeRule!.body).toMatch(/color: var\(--segmented-active-foreground\)/);
    expect(activeRule!.body).toMatch(/font-weight: 600/);
    expect(activeRule!.body).toMatch(/box-shadow: inset 0 0 0 1px var\(--segmented-active-ring\)/);
  });

  it("选中态悬停重申整套选中取值,不会被组件 hover 工具类或 Palette Swap 换回 accent", () => {
    const hoverRule = rules(ruleCss).find(
      ({ selector }) => selector.includes(":hover") && selector.includes('[aria-pressed="true"]'),
    );
    expect(hoverRule, "缺少选中态悬停规则").toBeTruthy();
    expect(hoverRule!.body).toMatch(/background-color: var\(--segmented-active-surface\)/);
    expect(hoverRule!.body).toMatch(/color: var\(--segmented-active-foreground\)/);
    expect(hoverRule!.body).toMatch(/font-weight: 600/);
    // pixel 的 Palette Swap 是无层规则且位于 style.css 末尾,同特异性时后者胜出,
    // 因此悬停规则必须多带一级特异性(:not(:disabled))才能压住它。
    expect(hoverRule!.selector).toContain(":not(:disabled)");
  });

  it("pixel 4a:选中项 = 卡片底 + 2px 硬边投影 + 1px 内描边 + 加粗(亮/暗同形)", () => {
    const pixelRules = rules(ruleCss).filter(
      ({ selector }) =>
        selector.includes('[data-theme="pixel"]') && selector.includes(".segmented-control"),
    );
    const pick = (hover: boolean) => {
      const rule = pixelRules.find(({ selector }) => selector.includes(":hover") === hover);
      expect(rule, hover ? "缺少 pixel 选中项悬停规则" : "缺少 pixel 选中静态规则").toBeTruthy();
      return rule!.body.replace(/\s+/g, " ");
    };
    const staticBody = pick(false),
      hoverBody = pick(true);
    for (const [label, flat] of [
      ["静止", staticBody],
      ["悬停", hoverBody],
    ] as const) {
      // TZD-223 回归点:亮色曾只拿到 1px 内环(缺 2px 硬投影)
      expect(flat, `pixel 选中${label}态缺少 2px 硬投影 + 1px 内描边`).toContain(
        "box-shadow: 2px 2px 0 0 var(--segmented-active-ring), inset 0 0 0 1px var(--segmented-active-ring);",
      );
      // 选中项的填充/文字仍由令牌驱动,不在 pixel 块里写死颜色
      expect(flat, `pixel 选中${label}态不得写死颜色`).not.toMatch(/#[0-9a-f]{3,8}|rgb\(|oklch\(/i);
    }
    // 悬停投影必须与静止态逐字一致(不得退化为 1px 内环 + 3px 内高光)
    expect(hoverBody.match(/box-shadow: [^;]+;/)?.[0]).toBe(
      staticBody.match(/box-shadow: [^;]+;/)?.[0],
    );
    // 选中项悬停必须保持静止态偏移量,不能被 Pixel Perfect Drop 推着位移
    expect(hoverBody).toContain("transform: none");
  });

  it("TZD-223:像素选中态的选择器特异性盖过基础规则与 Palette Swap", () => {
    const base = rules(ruleCss).filter(
      ({ selector }) =>
        !selector.includes('[data-theme="pixel"]') && selector.includes('[aria-pressed="true"]'),
    );
    const baseStatic = base.find(({ selector }) => !selector.includes(":hover"));
    const baseHover = base.find(({ selector }) => selector.includes(":hover"));
    const pixelStatic = rules(ruleCss).find(
      ({ selector }) =>
        selector.includes('[data-theme="pixel"]') &&
        selector.includes(".segmented-control") &&
        !selector.includes(":hover"),
    );
    const pixelHover = rules(ruleCss).find(
      ({ selector }) =>
        selector.includes('[data-theme="pixel"]') &&
        selector.includes(".segmented-control") &&
        selector.includes(":hover"),
    );
    // Palette Swap 的幽灵/描边悬停:无层、位于 style.css 末尾,同特异性时会抢走 transform
    const paletteSwap = rules(styleCss).find(
      ({ selector, body }) =>
        selector.includes('[data-theme="pixel"]') &&
        selector.includes(":hover") &&
        body.includes("#ffec27"),
    );
    expect(
      baseStatic && baseHover && pixelStatic && pixelHover && paletteSwap,
      "缺少参与比较的规则(基础选中/基础选中悬停/pixel 选中/pixel 选中悬停/Palette Swap)",
    ).toBeTruthy();
    const score = (rule: { selector: string }) => specificity(rule.selector);
    // 基础选中规则是 (0,4,0)、基础选中悬停是 (0,6,0)、Palette Swap 是 (0,5,0)
    expect(score(pixelStatic!), `pixel 选中静态 ${score(pixelStatic!)}`).toBeGreaterThan(
      score(baseStatic!),
    );
    expect(score(pixelHover!), `pixel 选中悬停 ${score(pixelHover!)}`).toBeGreaterThan(
      score(baseHover!),
    );
    expect(score(pixelHover!), `pixel 选中悬停 ${score(pixelHover!)}`).toBeGreaterThan(
      score(paletteSwap!),
    );
  });

  it("规则文件不含颜色字面量(描边环只取 --segmented-active-ring)", () => {
    expect(ruleCssCode).not.toMatch(/#[0-9a-f]{3,8}|rgba?\(|hsla?\(|oklch\(/i);
  });

  it("在 style.css 里排在两个玻璃皮肤文件之后导入", () => {
    const imports = [...styleCss.matchAll(/@import "(?<path>\.\/styles\/[^"]+)";/g)].map(
      ({ groups }) => groups!.path!,
    );
    expect(imports.indexOf("./styles/segmented-control.css"), "缺少或错位 @import").toBeGreaterThan(
      imports.indexOf("./styles/glass-pro.css"),
    );
  });
});

describe("7 处分段控件仍在同一挂点(TZD-222 覆盖矩阵)", () => {
  const controls = {
    "ProjectsHome 视图切换": "./../views/ProjectsHome.vue",
    "ProjectDetail 执行/AI": "./../views/ProjectDetail.vue",
    GitGraphHeader图谱分析: "./../components/git/GitGraphHeader.vue",
    "AddProjectDialog 页签": "./../components/project/AddProjectDialog.vue",
    "ResourceMarketplaceTab 全部/热门": "./../components/settings/ResourceMarketplaceTab.vue",
    "ResourceMcpEditDialog 表单/JSON": "./../components/settings/ResourceMcpEditDialog.vue",
    "ResourceLibrarySettings 页签": "./../components/settings/ResourceLibrarySettings.vue",
  } as const;

  it("7 处容器都带 .segmented-control,选中态仍用 aria-pressed/aria-selected/data-active 表达", () => {
    for (const [label, relative] of Object.entries(controls)) {
      const source = readFileSync(new URL(relative, import.meta.url), "utf8");
      expect(source, `${label} 缺少 .segmented-control 容器`).toMatch(
        /class="segmented-control|"segmented-control /,
      );
      expect(source, `${label} 缺少选中语义挂点`).toMatch(
        /:aria-pressed=|:aria-selected=|:data-active=/,
      );
    }
  });
});
