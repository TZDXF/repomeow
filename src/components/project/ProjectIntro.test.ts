import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const introSource = readFileSync(new URL("./ProjectIntro.vue", import.meta.url), "utf8"),
  detailSource = readFileSync(new URL("../../views/ProjectDetail.vue", import.meta.url), "utf8");

describe("项目介绍页布局结构", () => {
  it("Worktree 由详情页传入右侧栏插槽并位于代码心跳之上，原独立位置不再渲染", () => {
    const introTemplate = detailSource.slice(detailSource.indexOf("<ProjectIntro"));
    expect(introTemplate).toMatch(/<template v-if="project\.git\?\.is_repo" #worktree>/);
    expect(introTemplate).toMatch(/<WorktreePanel[\s\S]*?\bcompact\b/);
    expect(introTemplate).not.toContain("mx-0!");
    expect(detailSource.match(/<WorktreePanel\b/g)).toHaveLength(1);

    const asideStart = introSource.indexOf("<aside"),
      slotIndex = introSource.indexOf('<slot name="worktree" />', asideStart),
      pulseIndex = introSource.indexOf("<CodePulseCard", asideStart);
    expect(asideStart).toBeGreaterThan(0);
    expect(slotIndex).toBeGreaterThan(asideStart);
    expect(pulseIndex).toBeGreaterThan(slotIndex);
    expect(introSource.slice(asideStart, slotIndex)).not.toContain("<div");
  });

  it("README 与右侧栏之间提供桌面分隔条、持久化与指针捕获收尾", () => {
    expect(introSource).toContain('useLocalStorage("repomeow:intro-sidebar-width"');
    expect(introSource).toMatch(/role="separator"/);
    expect(introSource).toMatch(/tabindex="0"/);
    expect(introSource).toMatch(/aria-orientation="vertical"/);
    expect(introSource).toMatch(/:aria-valuenow=/);
    expect(introSource).toMatch(/@pointerdown="startSidebarResize"/);
    expect(introSource).toMatch(/@keydown="resizeSidebarWithKeyboard"/);
    expect(introSource).toContain("handle.setPointerCapture(pointerId)");
    expect(introSource).toContain('window.addEventListener("pointermove", onMove)');
    for (const event of ["pointerup", "pointercancel", "lostpointercapture"]) {
      expect(introSource).toContain(`window.addEventListener("${event}", onEnd)`);
      expect(introSource).toContain(`window.removeEventListener("${event}", onEnd)`);
    }
    expect(introSource).toContain('window.removeEventListener("pointermove", onMove)');
    expect(introSource).toContain('window.addEventListener("blur", onEnd)');
    expect(introSource).toContain('window.removeEventListener("blur", onEnd)');
    expect(introSource).toContain("onUnmounted(() => stopSidebarResize?.())");
  });
});
