import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  MACOS_TRAFFIC_LIGHT_INSET_PX,
  MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT,
  MACOS_TRAFFIC_LIGHT_SIZE_PT,
  MACOS_TRAFFIC_LIGHT_SPACING_PT,
  MACOS_TRAFFIC_LIGHT_START_X_PT,
  MACOS_CODE_PULSE_TRAFFIC_LIGHT_GAP_PT,
  TITLEBAR_EDGE_INSET_PX,
  TITLEBAR_HEIGHT_CSS_PX,
  macosCodePulseLeadInsetPx,
  macosLeadInsetPx,
  macosTitlebarHeightPt,
  macosTrafficLightCenterFromTopPt,
  resolveTitleBarLayout,
} from "./titlebar";

// macOS 走系统原生装饰(tauri.macos.conf.json),Windows/Linux 保持自绘标题栏。
// 这两条路径互斥,任何一条回退都会在真机上直接可见:macOS 上重复的关闭按钮、
// 压住交通灯的 tab 条,或 Windows 上消失的窗口按钮。
describe("标题栏布局决策", () => {
  // 整页缩放支持的档位(与 lib/zoom.ts 的 50–200 / 步长 10 一致,这里取验收用的五点)
  const ZOOM_LEVELS = [50, 90, 100, 150, 200];

  it("Windows/Linux 保持原有自绘标题栏", () => {
    for (const zoomPercent of ZOOM_LEVELS) {
      expect(resolveTitleBarLayout({ macOS: false, zoomPercent })).toEqual({
        showWindowControls: true,
        handleDragRegionDblClick: true,
        leadInsetPx: TITLEBAR_EDGE_INSET_PX,
      });
    }
    // 非 macOS 仍用 Tailwind 的 pl-3,与改动前的视觉一致
    expect(TITLEBAR_EDGE_INSET_PX).toBe(12);
  });

  it("macOS 隐藏自绘窗口按钮,由系统交通灯接管", () => {
    const layout = resolveTitleBarLayout({ macOS: true });
    expect(layout.showWindowControls).toBe(false);
    expect(layout.leadInsetPx).toBe(MACOS_TRAFFIC_LIGHT_INSET_PX);
  });

  it("macOS 双击缩放由输入层处理，TitleBar 不重复调用", () => {
    expect(resolveTitleBarLayout({ macOS: true }).handleDragRegionDblClick).toBe(false);
  });

  it("交通灯占位盖过配置文件里三个按钮的实际右边缘", () => {
    // 阈值从 tauri.macos.conf.json 的 trafficLightPosition 推导,避免配置改了却还在守旧基线:
    // tao 的 inset_traffic_lights() 按「close 落在 x、间距与按钮尺寸取系统默认值」摆位,
    // 本机实测间距 23pt、按钮 14pt,故右边缘 = x + 2×23 + 14 = x + 60。
    // {x:16} → 76px,占位 80px 才留出 4px 余量;把常量降到 70~76 时这条必须失败。
    const config = JSON.parse(
      readFileSync(
        path.resolve(import.meta.dirname, "../../src-tauri/tauri.macos.conf.json"),
        "utf8",
      ),
    ) as {
      app: { windows: { trafficLightPosition?: { x: number } }[] };
    };
    const trafficLightX = config.app.windows[0].trafficLightPosition?.x;
    expect(trafficLightX).toBeTypeOf("number");
    const rightEdgePx = (trafficLightX ?? 0) + 60;
    expect(MACOS_TRAFFIC_LIGHT_INSET_PX).toBeGreaterThan(rightEdgePx);
    expect(MACOS_TRAFFIC_LIGHT_INSET_PX).toBeGreaterThan(TITLEBAR_EDGE_INSET_PX);
    // 常量推导与配置 x 必须一致(16 + 2×23 + 14 = 76)
    expect(MACOS_TRAFFIC_LIGHT_START_X_PT).toBe(trafficLightX);
    expect(MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT).toBe(rightEdgePx);
  });

  it("交通灯几何常量与实测一致(间距 23pt、按钮 14pt)", () => {
    expect(MACOS_TRAFFIC_LIGHT_SPACING_PT).toBe(23);
    expect(MACOS_TRAFFIC_LIGHT_SIZE_PT).toBe(14);
  });

  // 验收标准:任何受支持档位下标题栏内容都不遮挡交通灯。
  it("各档位左内边距都不小于交通灯右边缘(pt)", () => {
    for (const zoomPercent of ZOOM_LEVELS) {
      const layout = resolveTitleBarLayout({ macOS: true, zoomPercent });
      // CSS px × 倍率 = 屏幕 pt:内边距渲染后必须盖住 16..76pt 的按钮区域
      const insetPt = layout.leadInsetPx * (zoomPercent / 100);
      expect(insetPt).toBeGreaterThanOrEqual(MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT);
    }
  });

  it("代码心跳浮窗 macOS 模式组在所有倍率下都避开交通灯(右边缘 + 8pt 间隙)", () => {
    const minInsetPt = MACOS_TRAFFIC_LIGHT_RIGHT_EDGE_PT + MACOS_CODE_PULSE_TRAFFIC_LIGHT_GAP_PT;
    expect(minInsetPt).toBe(84);
    expect(macosCodePulseLeadInsetPx(100)).toBe(84);
    expect(macosCodePulseLeadInsetPx(50)).toBe(168);
    for (const zoomPercent of ZOOM_LEVELS) {
      const renderedInsetPt = macosCodePulseLeadInsetPx(zoomPercent) * (zoomPercent / 100);
      expect(renderedInsetPt).toBeGreaterThanOrEqual(minInsetPt);
    }
  });

  it("100% 观感与改动前一致(内边距仍是 80px)", () => {
    expect(macosLeadInsetPx(100)).toBe(MACOS_TRAFFIC_LIGHT_INSET_PX);
    for (const zoomPercent of [100, 110, 150, 200]) {
      expect(macosLeadInsetPx(zoomPercent)).toBe(MACOS_TRAFFIC_LIGHT_INSET_PX);
    }
  });

  it("低倍率按右边缘反算内边距(50% → 152px,90% → 85px)", () => {
    expect(macosLeadInsetPx(50)).toBe(152);
    expect(macosLeadInsetPx(90)).toBe(85);
  });

  // 验收标准:任何受支持档位下交通灯都在标题栏内纵向居中(后端按此高度设容器)。
  it("各档位交给后端的标题栏高度 = 36 CSS px × 倍率", () => {
    for (const zoomPercent of ZOOM_LEVELS) {
      expect(macosTitlebarHeightPt(zoomPercent)).toBeCloseTo(
        TITLEBAR_HEIGHT_CSS_PX * (zoomPercent / 100),
        10,
      );
    }
  });

  it("各档位交通灯中线与标题栏中线重合", () => {
    for (const zoomPercent of ZOOM_LEVELS) {
      // 后端把容器高度设成标题栏高度、按钮在容器内居中 ⇒ 中线 = 高度/2,
      // 即按钮中心到顶边 = 标题栏中线;两者相等的守护就是「纵向居中不漂移」
      expect(macosTrafficLightCenterFromTopPt(zoomPercent)).toBeCloseTo(
        macosTitlebarHeightPt(zoomPercent) / 2,
        10,
      );
      // 且按钮必须整体落在标题栏内(上方不被裁、下方不越界)
      const barHeight = macosTitlebarHeightPt(zoomPercent);
      const center = macosTrafficLightCenterFromTopPt(zoomPercent);
      expect(center - MACOS_TRAFFIC_LIGHT_SIZE_PT / 2).toBeGreaterThanOrEqual(0);
      expect(center + MACOS_TRAFFIC_LIGHT_SIZE_PT / 2).toBeLessThanOrEqual(barHeight);
    }
  });

  it("标题栏 CSS 高度与 style.css 的 --titlebar-height 一致", () => {
    // 两处硬编码必须同步:后端靠这个值算交通灯容器高度,漂移后按钮就不再居中
    const css = readFileSync(path.resolve(import.meta.dirname, "../style.css"), "utf8");
    const match = /--titlebar-height:\s*(?<rem>[0-9.]+)rem/.exec(css);
    expect(match).not.toBeNull();
    expect(Number(match?.groups?.rem) * 16).toBe(TITLEBAR_HEIGHT_CSS_PX);
  });
});
