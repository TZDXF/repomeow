import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import compareEnUS from "@/i18n/locales/git-compare.en-US";
import compareZhCN from "@/i18n/locales/git-compare.zh-CN";
import { canCompareRefs, compareRefOptions, swapCompareEndpoints } from "./git-compare";
import type { GitBranches } from "@/types";

const branches: GitBranches = {
  local: ["main", "feature/topic"],
  remote: ["origin/main", "origin/feature/topic"],
  tracking: [],
};

describe("Git 引用比较", () => {
  it("交换左右版本并清理两端空白", () => {
    expect(swapCompareEndpoints({ left: " main ", right: " feature/topic " })).toEqual({
      left: "feature/topic",
      right: "main",
    });
  });

  it("要求两端都有 ref,相同 ref 也允许用于确认无差异", () => {
    expect(canCompareRefs({ left: "main", right: "HEAD" })).toBe(true);
    expect(canCompareRefs({ left: "main", right: "main" })).toBe(true);
    expect(canCompareRefs({ left: " ", right: "HEAD" })).toBe(false);
    expect(canCompareRefs({ left: "main", right: "" })).toBe(false);
  });

  it("合并本地、远程和 Tag 候选并去重", () => {
    expect(compareRefOptions(branches, ["v1", "main"])).toEqual([
      "main",
      "feature/topic",
      "origin/main",
      "origin/feature/topic",
      "v1",
    ]);
  });

  it("独立语言包的中英文键一致", () => {
    expect(Object.keys(compareZhCN).sort()).toEqual(Object.keys(compareEnUS).sort());
  });
});

describe("Git 图谱比较入口", () => {
  it("分支、提交、Tag 均接入同一个复用 DiffViewer 的对话框", () => {
    const dialog = readFileSync(new URL("./GitCompareDialog.vue", import.meta.url), "utf8");
    const sidebar = readFileSync(new URL("./GitGraphSidebar.vue", import.meta.url), "utf8");
    const table = readFileSync(new URL("./GitGraphTable.vue", import.meta.url), "utf8");
    const graph = readFileSync(new URL("../../views/GitGraph.vue", import.meta.url), "utf8");

    expect(dialog).toContain('cmd<GitCommitFile[]>("git_compare_files"');
    expect(dialog).toContain('cmd("git_compare_file_diff"');
    expect(dialog).toContain("<DiffViewer");
    expect(sidebar).toContain("emit('compareBranch'");
    expect(sidebar).toContain("emit('compareTag'");
    expect(table).toContain("emit('compare', node.commit)");
    expect(graph).toContain('@compare-branch="openCompare"');
    expect(graph).toContain('@compare-tag="openTagCompare"');
    expect(graph).toContain("refs/tags/");
    expect(graph).toContain('@compare="openCommitCompare"');
  });
});
