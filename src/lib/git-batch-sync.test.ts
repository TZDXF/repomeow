import { beforeEach, describe, expect, it, vi } from "vitest";
import { cmd } from "@/lib/tauri";
import enUS from "@/i18n/locales/git-batch-sync.en-US";
import zhCN from "@/i18n/locales/git-batch-sync.zh-CN";
import { runGitBatchSync } from "./git-batch-sync";
import type { GitStatus, Project } from "@/types";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

function project(id: number): Project {
  return {
    id,
    path: `/repo/${id}`,
    name: `Project ${id}`,
    description: "",
    tags: [],
    git: null,
    path_exists: true,
    archived_at: null,
    favorited_at: null,
    auto_pull: false,
    wiki_auto_update: false,
    notify_git_update: false,
    notify_wiki_update: false,
    created_at: 0,
    updated_at: 0,
  };
}

const status = { is_repo: true } as GitStatus;

function leafKeys(value: unknown, prefix = ""): string[] {
  if (!value || typeof value !== "object") {
    return [prefix];
  }
  return Object.entries(value).flatMap(([key, child]) =>
    leafKeys(child, prefix ? `${prefix}.${key}` : key),
  );
}

beforeEach(() => vi.mocked(cmd).mockReset());

describe("多项目 Git 批量同步", () => {
  it("Fetch 复用现有全远端接口并回填各项目状态", async () => {
    const projects = [project(1), project(2)];
    vi.mocked(cmd).mockResolvedValue(status);
    const results: string[] = [];

    await runGitBatchSync(projects, "fetch", (result) => {
      if (result.phase === "success") {
        results.push(String(result.projectId));
      }
    });

    expect(cmd).toHaveBeenCalledTimes(2);
    expect(cmd).toHaveBeenCalledWith("git_remote_branches_fetch", { path: "/repo/1" });
    expect(projects.every((item) => item.git === status)).toBe(true);
    expect(results.sort()).toEqual(["1", "2"]);
  });

  it("FF-only 拉取单项目失败不影响其他项目,且不调用普通 pull/push/stash", async () => {
    const projects = [project(1), project(2), project(3)];
    vi.mocked(cmd).mockImplementation(async (_command, args) => {
      if (args?.path === "/repo/2") {
        throw new Error("diverged");
      }
      return status;
    });
    const results = new Map<number, string>();

    await runGitBatchSync(projects, "pull", (result) => {
      results.set(result.projectId, result.phase);
    });

    expect(results.get(2)).toBe("error");
    expect(results.get(1)).toBe("success");
    expect(results.get(3)).toBe("success");
    expect(cmd).toHaveBeenCalledTimes(3);
    for (const call of vi.mocked(cmd).mock.calls) {
      expect(call[0]).toBe("git_ff_only_pull");
      expect(call[0]).not.toMatch(/push|stash/);
    }
  });

  it("独立语言包的中英文叶子键一致", () => {
    expect(leafKeys(zhCN).sort()).toEqual(leafKeys(enUS).sort());
  });
});
