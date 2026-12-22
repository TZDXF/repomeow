/** 「代码心跳」单次去抖后的代码量变化 K 线 */
export interface CodePulseCandle {
  timestampMs: number;
  open: number;
  close: number;
  low: number;
  high: number;
  added: number;
  removed: number;
}

/** 聚合或单个 worktree 的 K 线序列 */
export interface CodePulseSeries {
  /** "all" 或 worktree 绝对路径 */
  id: string;
  label: string;
  branch: string | null;
  path: string | null;
  isMain: boolean;
  totalLines: number;
  codeFiles: number;
  netLines: number;
  candles: CodePulseCandle[];
}

export interface CodePulseWorktree {
  path: string;
  branch: string | null;
  head: string;
  isMain: boolean;
  totalLines: number;
  codeFiles: number;
  netLines: number;
}

export interface CodePulseSnapshot {
  projectId: number;
  projectName: string;
  rootPath: string;
  updatedAtMs: number;
  totalLines: number;
  codeFiles: number;
  netLines: number;
  sessionAdded: number;
  sessionRemoved: number;
  worktrees: CodePulseWorktree[];
  series: CodePulseSeries[];
}
