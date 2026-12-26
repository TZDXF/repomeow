import { describe, expect, it } from "vitest";
import { ellipsizePathMiddle, worktreeCompactLabel } from "./worktree-compact";
import type { GitWorktree } from "@/types";

function wt(overrides: Partial<GitWorktree>): GitWorktree {
  return {
    path: "/repo/wt",
    branch: null,
    head: "1234567890abcdef",
    is_main: false,
    detached: false,
    missing: false,
    base_branch: null,
    base_behind: null,
    ...overrides,
  };
}

describe("ellipsizePathMiddle", () => {
  it("短路径原样保留且不省略", () => {
    expect(ellipsizePathMiddle("/Users/me/proj", 44)).toBe("/Users/me/proj");
    expect(ellipsizePathMiddle("/Users/me/proj/.worktrees/feat", 44)).toBe(
      "/Users/me/proj/.worktrees/feat",
    );
  });

  it("长绝对路径保留末尾目录名与根前缀，且不超过最大长度", () => {
    const full =
        "/Users/zhangsan/company/products/repomeow/.worktrees/feature-compact-worktree-panel",
      out = ellipsizePathMiddle(full, 44);
    expect(out.length).toBeLessThanOrEqual(44);
    expect(out).toContain("…");
    expect(out.endsWith("feature-compact-worktree-panel")).toBe(true);
    expect(out.startsWith("/")).toBe(true);
  });

  it("多层长目录名时优先保留完整末级目录并补充上级目录", () => {
    const full = "/Volumes/ssd0/Users/developer/orca/workspaces/repomeow/worktrees/feature-x",
      out = ellipsizePathMiddle(full, 40);
    expect(out.length).toBeLessThanOrEqual(40);
    expect(out.endsWith("/feature-x")).toBe(true);
    expect(out.startsWith("/…/")).toBe(true);
  });

  it("末级目录名本身超长时仍保证不超过 maxLength", () => {
    const out = ellipsizePathMiddle(`/Users/me/proj/${"very-long-leaf-name-".repeat(5)}end`, 30);
    expect(out.length).toBeLessThanOrEqual(30);
    expect(out).toContain("…");
    expect(out.endsWith("end")).toBe(true);
  });

  it("Windows 盘符路径归一为正斜杠并保留盘符前缀", () => {
    const full = "C:\\Users\\alice\\projects\\repomeow\\.worktrees\\fix-compact-panel",
      out = ellipsizePathMiddle(full, 36);
    expect(out).not.toContain("\\");
    expect(out.startsWith("C:")).toBe(true);
    expect(out.endsWith("fix-compact-panel")).toBe(true);
    expect(out.length).toBeLessThanOrEqual(36);
  });
});

describe("worktreeCompactLabel", () => {
  it("优先分支名，游离 HEAD 用短 hash，无分支/head 退回目录名", () => {
    expect(worktreeCompactLabel(wt({ branch: "feat/a", head: "abcdef1234" }))).toBe("feat/a");
    expect(worktreeCompactLabel(wt({ branch: null, detached: true, head: "abcdef1234" }))).toBe(
      "abcdef1",
    );
    expect(
      worktreeCompactLabel(wt({ branch: null, head: "", missing: true, path: "/tmp/wt-b" })),
    ).toBe("wt-b");
  });
});
