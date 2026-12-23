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

/** 特殊节点类型 */
export type CodePulseMarkerKind =
  | "commit"
  | "branch"
  | "merge"
  | "pull"
  | "rebase"
  | "reset"
  | "tag"
  | "worktree_add"
  | "worktree_remove"
  | "surge";

/** 代码量曲线上的特殊事件节点 */
export interface CodePulseMarker {
  id: string;
  kind: CodePulseMarkerKind;
  timestampMs: number;
  /** 提交摘要、分支切换区间、标签名等事件详情 */
  detail: string;
  worktreePath: string | null;
  branch: string | null;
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
  markers: CodePulseMarker[];
}
