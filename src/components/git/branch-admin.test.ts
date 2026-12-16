import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import branchAdminEnUS from "@/i18n/locales/git-branch-admin.en-US";
import branchAdminZhCN from "@/i18n/locales/git-branch-admin.zh-CN";
import { branchAfterRename, canRenameBranch } from "./branch-admin";

describe("分支重命名视图状态", () => {
  it("只同步正在筛选的旧分支名", () => {
    expect(branchAfterRename("feature/old", "feature/old", "feature/new")).toBe("feature/new");
    expect(branchAfterRename("main", "feature/old", "feature/new")).toBe("main");
    expect(branchAfterRename("", "feature/old", "feature/new")).toBe("");
  });

  it("拒绝空名称与无变化名称,并接受两端留白的新名称", () => {
    expect(canRenameBranch("", "main")).toBe(false);
    expect(canRenameBranch("   ", "main")).toBe(false);
    expect(canRenameBranch(" main ", "main")).toBe(false);
    expect(canRenameBranch(" feature/next ", "main")).toBe(true);
  });
});

describe("普通分支管理入口", () => {
  it("分支菜单与图谱共用对话框,合并复用现有 store.mergeBranch", () => {
    const dialogs = readFileSync(new URL("./GitBranchAdminDialogs.vue", import.meta.url), "utf8");
    const menu = readFileSync(new URL("./GitBranchMenu.vue", import.meta.url), "utf8");
    const graph = readFileSync(new URL("../../views/GitGraph.vue", import.meta.url), "utf8");
    const sidebar = readFileSync(new URL("./GitGraphSidebar.vue", import.meta.url), "utf8");

    expect(dialogs).toContain(
      "store.mergeBranch(props.project, source, { target, squash: squash.value })",
    );
    expect(dialogs).toContain('cmd<GitStatus>("git_branch_rename"');
    expect(dialogs).not.toContain('cmd<GitMergeResult>("git_merge"');
    expect(menu).toContain('@merge="openMergeBranch"');
    expect(menu).toContain('@rename="openRenameBranch"');
    expect(sidebar).toContain("emit('mergeBranch'");
    expect(sidebar).toContain("emit('renameBranch'");
    expect(graph).toContain('@merge-branch="openMergeBranch"');
    expect(graph).toContain('@rename-branch="openRenameBranch"');
  });
});

describe("分支管理独立语言包", () => {
  it("中英文键保持一致", () => {
    expect(Object.keys(branchAdminZhCN).sort()).toEqual(Object.keys(branchAdminEnUS).sort());
  });
});
