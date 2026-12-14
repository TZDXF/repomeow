import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const baseCss = readFileSync(new URL("../style.css", import.meta.url), "utf8"),
  glassCss = readFileSync(new URL("./glassmorphism.css", import.meta.url), "utf8"),
  cmTheme = readFileSync(new URL("../lib/cm-theme.ts", import.meta.url), "utf8");

function declarations(css: string, selector: string): Map<string, string> {
  const normalized = (text: string) => text.replace(/\s+/g, " ").trim(),
    rule = [
      ...css.replace(/\/\*[^]*?\*\//g, "").matchAll(/(?<selector>[^{}]+)\{(?<body>[^{}]*)\}/g),
    ].find(({ groups }) => normalized(groups!.selector!) === normalized(selector));
  expect(rule, `缺少主题规则:${selector}`).toBeDefined();
  return new Map(
    [...rule!.groups!.body!.matchAll(/(?<name>--[\w-]+)\s*:\s*(?<value>[^;]+);/g)].map(
      ({ groups }) => [groups!.name!, groups!.value!.trim()],
    ),
  );
}

function luminance(hex: string): number {
  const channels = [1, 3, 5].map((offset) => {
      const value = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255;
      return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
    }),
    [r, g, b] = channels;
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrast(a: string, b: string): number {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light! + 0.05) / (dark! + 0.05);
}

const themes = [
  ["默认亮色", baseCss, ":root, .theme-preview"],
  ["默认暗色", baseCss, ".dark"],
  ["薄荷小岛亮色", baseCss, '[data-theme="island"]'],
  ["薄荷小岛暗色", baseCss, '[data-theme="island"].dark'],
  ["像素亮色", baseCss, '[data-theme="pixel"]'],
  ["像素暗色", baseCss, '[data-theme="pixel"].dark'],
  ["玻璃拟态亮色", glassCss, ':is(:root, .theme-preview)[data-theme="glassmorphism"]'],
  ["玻璃拟态暗色", glassCss, ':is(:root, .theme-preview)[data-theme="glassmorphism"].dark'],
] as const;

describe("文件预览文本选区", () => {
  it.each(themes)("%s使用不透明选区且原生文字对比度至少为 4.5:1", (_, css, selector) => {
    const tokens = declarations(css, selector),
      background = tokens.get("--file-selection"),
      foreground = tokens.get("--file-selection-foreground");
    expect(background).toMatch(/^#[0-9a-f]{6}$/i);
    expect(foreground).toMatch(/^#[0-9a-f]{6}$/i);
    expect(contrast(background!, foreground!)).toBeGreaterThanOrEqual(4.5);
  });

  it("CodeMirror 绘制选区与 Markdown 原生选区共用主题令牌", () => {
    expect(cmTheme).toContain('backgroundColor: "var(--file-selection)"');
    expect(baseCss).toContain("[data-file-preview] ::selection");
    expect(baseCss).toContain("color: var(--file-selection-foreground)");
  });
});
