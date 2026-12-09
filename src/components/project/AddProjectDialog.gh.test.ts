import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const source = readFileSync(new URL("./AddProjectDialog.vue", import.meta.url), "utf8");

/** 取「账号仓库」里 gh 状态提示块(从状态提示注释到下一段注释之前) */
function ghStatusBlock(): string {
  const start = source.indexOf("<!-- gh 已启用且已知状态");
  expect(start).toBeGreaterThan(-1);
  const end = source.indexOf("<!-- 探测命令本身失败", start);
  expect(end).toBeGreaterThan(start);
  return source.slice(start, end);
}

describe("添加项目 → 账号仓库:gh 状态提示与账号来源", () => {
  it("沿用上次成功结果(stale available)时同样有就地「重新探测」入口", () => {
    // 回归 D1:stale 分支曾只有一句说明、没有按钮,用户只能切到设置页才能重探
    const block = ghStatusBlock();
    expect(block).toContain("ghStale");
    expect(block).toMatch(/<Button/);
    expect(block).toContain("ghStore.refresh()");
  });

  it("提示块只在已有 gh 状态且确有内容时渲染(加载期不出现误导性的「尚未探测」)", () => {
    expect(ghStatusBlock()).toMatch(
      /v-if="settingsStore\.enableGhCli && ghStore\.status && \(ghHint \|\| ghStale\)"/,
    );
  });

  it("虚拟账号从 store 状态派生,不取 ensure() 的返回值(探测命令失败时不丢账号)", () => {
    // 回归 D2:按 ensure() 返回值判定会在 IPC 报错时静默去掉「GitHub CLI」账号,
    // 而 store 仍保留上次可用结果,导致弹窗与设置页不一致
    expect(source).toContain("ghCliAccountFromStatus(ghStore.status, GH_CLI_ACCOUNT_ID)");
    expect(source).not.toContain("ghCliAccountFromStatus(status, GH_CLI_ACCOUNT_ID)");
    expect(source).not.toMatch(/status\s*=\s*[^;]*await ghStore\.ensure\(\)/);
  });
});
