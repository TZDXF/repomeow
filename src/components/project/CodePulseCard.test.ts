import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const cardSource = readFileSync(new URL("./CodePulseCard.vue", import.meta.url), "utf8"),
  styleCss = readFileSync(new URL("../../style.css", import.meta.url), "utf8");

function extractBlock(source: string, startMarker: string, endMarker: string): string {
  const start = source.indexOf(startMarker);
  expect(start).toBeGreaterThanOrEqual(0);
  const end = source.indexOf(endMarker, start + startMarker.length);
  expect(end).toBeGreaterThan(start);
  return source.slice(start, end);
}

function cssRule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return styleCss.match(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`))?.[1] ?? "";
}

describe("CodePulseCard standalone overlay", () => {
  const topbar = extractBlock(
      cardSource,
      '<div\n      v-if="standalone"\n      class="code-pulse-topbar',
      '<header v-if="!standalone"',
    ),
    toolbar = extractBlock(topbar, "<header\n", "</header>");

  it("顶部操作栏绝对悬浮且不预留文档流高度，图表主体紧跟其后", () => {
    expect(topbar).toContain("absolute inset-x-0 top-0");
    expect(topbar).not.toContain("code-pulse-titlebar");
    expect(cardSource).not.toContain("code-pulse-titlebar");
    expect(styleCss).not.toContain(".code-pulse-titlebar");

    const bodyStart = cardSource.indexOf("standalone ? 'code-pulse-body gap-1'");
    expect(bodyStart).toBeGreaterThan(cardSource.indexOf('class="code-pulse-topbar'));
    expect(styleCss).toMatch(
      /\.code-pulse-body\s*\{\s*padding:\s*calc\(var\(--code-pulse-chart-inset\) - 1px\);\s*\}/,
    );
  });

  it("只在顶部触发区 hover、focus-within 或触屏交互时显示悬浮栏", () => {
    expect(cardSource).toContain(
      "'code-pulse-shell group relative flex h-full flex-col overflow-hidden border border-border/80 bg-background select-none'",
    );
    expect(toolbar).toContain("pointer-events-none");
    expect(toolbar).toContain("opacity-0");
    expect(toolbar).toContain("transition-opacity");
    expect(toolbar).toContain("backdrop-blur-md");

    expect(cssRule(".code-pulse-toolbar")).toContain("pointer-events: none");
    expect(cssRule(".code-pulse-toolbar")).toContain("opacity: 0");
    expect(styleCss).toMatch(
      /\.code-pulse-topbar:hover \.code-pulse-toolbar,\s*\.code-pulse-topbar:focus-within \.code-pulse-toolbar,\s*\[data-pointer="touch"\] \.code-pulse-toolbar\s*\{\s*pointer-events:\s*auto;\s*opacity:\s*1;\s*\}/,
    );
    expect(toolbar).not.toContain("group-hover");
  });

  it("顶栏由自定义 pointerdown 独占拖拽（不与 Tauri 原生/CSS 拖拽叠加），按钮组排除拖拽", () => {
    expect(topbar).toContain('@pointerdown="onTopbarPointerDown"');
    const topbarTag = topbar.slice(0, topbar.indexOf(">"));
    expect(topbarTag).not.toContain("data-tauri-drag-region");
    expect(topbarTag).not.toContain("app-drag-region");
    expect(topbar).toContain("@dblclick.stop.prevent");
    expect(toolbar.match(/data-tauri-drag-region="false"/g)).toHaveLength(2);
    expect(toolbar.match(/app-no-drag/g)).toHaveLength(2);
    expect(toolbar).toContain("@click=\"mode = 'merged'\"");
    expect(toolbar).toContain("@click=\"mode = 'split'\"");
    expect(toolbar).toContain('@click="toggleAlwaysOnTop"');
    expect(toolbar).toContain('@click="getCurrentWindow().close()"');
  });

  it("浮窗工具栏始终提供监听开关与状态，body 仅在监听开启且有快照时显示图表", () => {
    expect(toolbar).toContain('data-testid="code-pulse-standalone-toggle"');
    expect(toolbar).toContain('@click="toggleMonitoring"');
    expect(toolbar).toContain(':aria-pressed="enabled"');
    expect(toolbar).toContain("enabled ? t('codePulse.stopWatching') : t('codePulse.start')");
    expect(cardSource).toContain('<template v-if="enabled && snapshot">');
  });

  it("小白条默认透明、窗口 hover/focus-within 时显示且相对弹窗水平居中", () => {
    const handle = topbar.slice(topbar.lastIndexOf("<span"));
    expect(handle).toContain('v-if="!compactToolbar"');
    expect(handle).toContain("left-1/2");
    expect(handle).toContain("-translate-x-1/2");
    expect(handle).toContain("top-1/2");
    expect(handle).toContain("-translate-y-1/2");
    expect(handle).toContain("pointer-events-none");
    expect(handle).toContain("opacity-0");
    expect(handle).toContain("transition-opacity");
    expect(handle).toContain("duration-150");
    expect(handle).toContain("group-hover:opacity-100");
    expect(handle).toContain("group-focus-within:opacity-100");
    expect(handle).not.toContain("group-hover:opacity-0");
    expect(handle).toContain('aria-hidden="true"');
    expect(handle).toContain("code-pulse-drag-handle");
    expect(topbar).not.toContain("flex-1");
    expect(topbar.indexOf(handle)).toBeGreaterThan(topbar.indexOf("</header>"));

    // 不再有「顶部 hover 时隐藏小白条」的旧 CSS 覆盖 Tailwind group-hover
    expect(styleCss).not.toContain(".code-pulse-topbar:hover .code-pulse-drag-handle");
    expect(styleCss).not.toMatch(/\.code-pulse-drag-handle\s*\{/);
  });

  it("悬浮工具栏全平台无交通灯安全留白,左右内边距统一 12px 且保留 macOS 圆角适配", () => {
    expect(cardSource).not.toContain("macosCodePulseLeadInsetPx");
    expect(cardSource).not.toContain("isMacOS()");
    expect(toolbar).not.toContain("macosCodePulseLeadInsetPx");
    expect(toolbar).toContain("paddingLeft:");
    expect(toolbar).toContain("TITLEBAR_EDGE_INSET_PX");
    expect(toolbar).toContain("CODE_PULSE_COMPACT_RIGHT_INSET_PX");
    // 右侧关闭/置顶按钮继续保持右侧布局
    expect(toolbar).toContain("justify-between");
    expect(toolbar).toContain('@click="getCurrentWindow().close()"');
    expect(styleCss).toMatch(
      /\.code-pulse-macos \.code-pulse-shell\s*\{\s*--code-pulse-window-radius:\s*10px;\s*\}/,
    );
  });
});
