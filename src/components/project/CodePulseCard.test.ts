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
      '<div\n      v-if="standalone"\n      data-tauri-drag-region="deep"',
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
      "'code-pulse-shell relative flex h-full flex-col overflow-hidden border border-border/80 bg-background select-none'",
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

  it("隐藏时顶部仍可拖拽，按钮组排除拖拽以免点击被窗口拖动吞掉", () => {
    expect(topbar).toContain('data-tauri-drag-region="deep"');
    expect(topbar).toContain("app-drag-region");
    expect(topbar).toContain("@dblclick.stop.prevent");
    expect(toolbar.match(/data-tauri-drag-region="false"/g)).toHaveLength(2);
    expect(toolbar.match(/app-no-drag/g)).toHaveLength(2);
    expect(toolbar).toContain("@click=\"mode = 'merged'\"");
    expect(toolbar).toContain("@click=\"mode = 'split'\"");
    expect(toolbar).toContain('@click="toggleAlwaysOnTop"');
    expect(toolbar).toContain('@click="getCurrentWindow().close()"');
  });

  it("小白条相对弹窗内容宽度绝对居中，不受左右按钮宽度差影响", () => {
    const handle = topbar.slice(topbar.lastIndexOf("<span"));
    expect(handle).toContain("left-1/2");
    expect(handle).toContain("-translate-x-1/2");
    expect(handle).toContain("top-1/2");
    expect(handle).toContain("-translate-y-1/2");
    expect(handle).toContain("pointer-events-none");
    expect(handle).toContain('aria-hidden="true"');
    expect(handle).toContain("code-pulse-drag-handle");
    expect(topbar).not.toContain("flex-1");
    expect(topbar.indexOf(handle)).toBeGreaterThan(topbar.indexOf("</header>"));

    // 悬浮栏浮现时小白条隐藏,避免盖在居中的模式组/按钮上;水平居中类名不变
    const handleHideRule = `${
      styleCss.match(/\.code-pulse-topbar:hover \.code-pulse-drag-handle,[\s\S]*?\{[^}]*\}/)?.[0]
    }`;
    expect(handleHideRule).toContain("opacity: 0");
    expect(handleHideRule).toContain('[data-pointer="touch"] .code-pulse-drag-handle');
  });

  it("macOS 悬浮工具栏按缩放倍率让出交通灯安全区,原生圆角半径与系统窗口对齐", () => {
    expect(cardSource).toContain("isMacOS()");
    expect(toolbar).toContain("macosCodePulseLeadInsetPx(settings.uiZoomPercent)");
    expect(toolbar).toContain("paddingLeft:");
    // 右侧关闭/置顶按钮不受左侧交通灯影响,继续保持右侧布局
    expect(toolbar).toContain("justify-between");
    expect(toolbar).toContain('@click="getCurrentWindow().close()"');
    expect(styleCss).toMatch(
      /\.code-pulse-macos \.code-pulse-shell\s*\{\s*--code-pulse-window-radius:\s*10px;\s*\}/,
    );
  });
});
