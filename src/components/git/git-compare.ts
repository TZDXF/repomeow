import type { GitBranches } from "@/types";

export interface GitCompareEndpoints {
  left: string;
  right: string;
}

export function swapCompareEndpoints(endpoints: GitCompareEndpoints): GitCompareEndpoints {
  return { left: endpoints.right.trim(), right: endpoints.left.trim() };
}

export function canCompareRefs(endpoints: GitCompareEndpoints): boolean {
  return !!endpoints.left.trim() && !!endpoints.right.trim();
}

/** 输入框候选:本地、远程、Tag 去重,仍允许手动输入任意提交哈希或 Git revision。 */
export function compareRefOptions(branches: GitBranches, tags: string[]): string[] {
  return [...new Set([...branches.local, ...branches.remote, ...tags])];
}
