import { runPool } from "@/lib/async-pool";
import { cmd } from "@/lib/tauri";
import type { GitStatus, Project } from "@/types";

export type GitBatchSyncMode = "fetch" | "pull";
export type GitBatchSyncPhase = "pending" | "running" | "success" | "error";

export interface GitBatchSyncResult {
  projectId: number;
  phase: GitBatchSyncPhase;
  message?: string;
}

export const GIT_BATCH_SYNC_CONCURRENCY = 4;

/**
 * 逐项目隔离错误并即时回报结果。Fetch 复用现有全远端接口;
 * pull 使用独立 FF-only 命令,不调用普通 pull、push 或 stash。
 */
export async function runGitBatchSync(
  projects: Project[],
  mode: GitBatchSyncMode,
  onResult: (result: GitBatchSyncResult) => void,
  signal: AbortSignal = new AbortController().signal,
): Promise<void> {
  const tasks = projects.map((project) => async () => {
    onResult({ projectId: project.id, phase: "running" });
    try {
      const status = await cmd<GitStatus>(
        mode === "fetch" ? "git_remote_branches_fetch" : "git_ff_only_pull",
        { path: project.path },
      );
      project.git = status;
      onResult({ projectId: project.id, phase: "success" });
    } catch (error) {
      onResult({ projectId: project.id, phase: "error", message: String(error) });
    }
  });
  await runPool(GIT_BATCH_SYNC_CONCURRENCY, tasks, signal);
}
