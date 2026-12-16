import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const manager = readFileSync(new URL("./GitRemoteManager.vue", import.meta.url), "utf8"),
  statusBar = readFileSync(new URL("./GitStatusBar.vue", import.meta.url), "utf8"),
  remoteLink = readFileSync(new URL("./GitRemoteLink.vue", import.meta.url), "utf8");

// node 环境不挂载 Reka UI;这里钉住 IPC 协议与关键交互,真实 Git 配置效果由
// remote_admin.rs 的临时仓库集成测试覆盖。
describe("已有仓库远端管理", () => {
  it("覆盖添加、修改、删除和复制原始地址", () => {
    expect(manager).toContain('"git_remote_add"');
    expect(manager).toContain('"git_remote_set_url"');
    expect(manager).toContain('"git_remote_remove"');
    expect(manager).toContain("copyToClipboard(remote.url)");
    expect(manager).toContain("git.remoteAdmin.deleteConfirm");
  });

  it("上游设置和取消跟踪传递独立参数并防止重复提交", () => {
    expect(manager).toContain('"git_branch_set_upstream"');
    expect(manager).toContain("remoteBranch: upstreamBranch.value.trim()");
    expect(manager).toContain('"git_branch_unset_upstream"');
    expect(manager).toMatch(/async function setUpstream\(\)\s*\{\s*if \(!canSetUpstream\.value\)/);
    expect(manager).toMatch(
      /async function removeRemote\(\)[\s\S]*?if \(!target \|\| mutation\.value\)/,
    );
  });

  it("状态栏提供入口且打开时才加载", () => {
    expect(statusBar).toContain('<GitRemoteManager v-model:open="remoteManagerOpen"');
    expect(statusBar).toContain("remoteManagerOpen = true");
    expect(manager).toMatch(/watch\(open, \(value\) => \{\s*if \(value\) \{\s*void load\(\)/);
  });

  it("链接监听同路径 remote 写事件,复制不替换成网页地址", () => {
    expect(remoteLink).toContain('payload.source?.startsWith("remote_")');
    expect(remoteLink).toContain("toForwardSlash(payload.path)");
    expect(remoteLink).toContain("copyToClipboard(r.url)");
    expect(remoteLink).toContain("generation !== requestGeneration");
  });
});
