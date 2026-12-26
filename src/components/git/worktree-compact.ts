import { baseName, toForwardSlash } from "@/lib/path";
import type { GitWorktree } from "@/types";

/**
 * 紧凑列表主标题:分支名优先;游离 HEAD / 无分支记录用短 hash;
 * 目录失效且无 head 时退回目录名,保证行内始终有可辨识的名称。
 */
export function worktreeCompactLabel(w: GitWorktree): string {
  if (w.branch) {
    return w.branch;
  }
  if (w.head) {
    return w.head.slice(0, 7);
  }
  return baseName(w.path) || w.path;
}

/**
 * 路径中间省略:优先完整保留末尾目录名,再向前保留尽可能深的末尾路径段,
 * 同时保留根/首段目录前缀,结果长度不超过 maxLength。
 * 完整绝对路径由 title / tooltip 提供,CSS truncate 仅作极端窄度兜底。
 */
export function ellipsizePathMiddle(path: string, maxLength = 44): string {
  const clean = toForwardSlash(path) || path.trim();
  if (clean.length <= maxLength) {
    return clean;
  }
  if (maxLength < 10) {
    const half = Math.max(1, Math.floor((maxLength - 1) / 2));
    return `${clean.slice(0, half)}…${clean.slice(-(maxLength - 1 - half))}`;
  }
  const segments = clean.split("/").filter(Boolean);
  if (segments.length <= 1) {
    return `${clean.slice(0, maxLength - 2)}…${clean.slice(-1)}`;
  }

  const leaf = segments[segments.length - 1];
  let tail = leaf;
  // 末尾路径段栈:至少给前缀留约 6 字符,避免只剩首尾而失去中间层级上下文
  for (let i = segments.length - 2; i >= 1; i--) {
    const candidate = `${segments[i]}/${tail}`;
    if (candidate.length + 6 > maxLength) {
      break;
    }
    tail = candidate;
  }

  const isWindowsDrive = /^[A-Za-z]:\//.test(clean),
    prefix = isWindowsDrive || !clean.startsWith("/") ? (segments[0] ?? "") : "/",
    budget = maxLength - tail.length - 3; // `${left}/…/` 中的 "/…/" 占 3 字符

  if (budget < 0) {
    const keepTail = Math.max(1, Math.floor((maxLength - 1) * 0.75)),
      headLen = Math.max(0, maxLength - 1 - keepTail);
    return `${clean.slice(0, headLen)}…${clean.slice(-keepTail)}`;
  }

  const left = prefix.length <= budget ? prefix : prefix.slice(0, budget);
  return left && left !== "/" ? `${left}/…/${tail}` : `${left}…/${tail}`;
}
