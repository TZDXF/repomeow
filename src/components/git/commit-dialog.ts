import type { GitWorktreeFile } from "@/types";

export interface GitLargeFile {
  path: string;
  size: number;
}

/** git_commit_preflight 的 IPC 形状；独立于全局类型，避免影响其他 Git 页面。 */
export interface GitCommitPreflight {
  files: GitWorktreeFile[];
  conflicts: string[];
  sensitive_files: string[];
  large_files: GitLargeFile[];
  large_file_threshold: number;
}

export function hasCommitRisk(preflight: GitCommitPreflight | null): boolean {
  return !!preflight && (preflight.sensitive_files.length > 0 || preflight.large_files.length > 0);
}
