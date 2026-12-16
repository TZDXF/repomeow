import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const manager = readFileSync(new URL("./GitIdentityManager.vue", import.meta.url), "utf8"),
  statusBar = readFileSync(new URL("./GitStatusBar.vue", import.meta.url), "utf8");

describe("仓库 Git 身份管理", () => {
  it("读取、保存、删除覆盖使用独立身份命令", () => {
    expect(manager).toContain('"get_git_identity"');
    expect(manager).toContain('"set_git_identity"');
    expect(manager).toContain('"unset_git_identity"');
    expect(manager).toContain('name: key === "name"');
    expect(manager).toContain('email: key === "email"');
  });

  it("只提交修改过的字段,未修改字段继续继承", () => {
    expect(manager).toContain("name: submitted.name ? form.value.name.trim() : null");
    expect(manager).toContain("email: submitted.email ? form.value.email.trim() : null");
    expect(manager).toMatch(/async function save\(\)\s*\{\s*if \(!canSave\.value\)/);
  });

  it("展示来源与继承预览,并提供逐字段恢复入口", () => {
    expect(manager).toContain("sourceLabel(identity[key].effective)");
    expect(manager).toContain("sourceLabel(identity[key].inherited)");
    expect(manager).toContain("git.identity.localOverride");
    expect(manager).toContain("removeOverride(key)");
  });

  it("身份入口紧邻远端管理且只在仓库状态区出现", () => {
    const remoteAt = statusBar.indexOf('<GitRemoteManager v-model:open="remoteManagerOpen"'),
      identityAt = statusBar.indexOf('<GitIdentityManager v-model:open="identityManagerOpen"');
    expect(remoteAt).toBeGreaterThan(-1);
    expect(identityAt).toBeGreaterThan(remoteAt);
    expect(statusBar).toContain("identityManagerOpen = true");
  });
});
