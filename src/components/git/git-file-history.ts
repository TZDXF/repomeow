export interface GitFileHistoryEntry {
  hash: string;
  short_hash: string;
  author: string;
  email: string;
  date: string;
  subject: string;
  path: string;
  old_path: string | null;
  status: string;
}

export interface GitFileVersion {
  exists: boolean;
  encoding: "utf8" | "base64";
  content: string;
  size: number;
  truncated: boolean;
}

export interface GitFileHistoryDiff {
  diff: string;
  truncated: boolean;
  binary: boolean;
}

export interface GitFileRestoreResult {
  path: string;
  bytes_written: number;
}

export const EMPTY_VERSION = "empty";
export const WORKTREE_VERSION = "worktree";

export interface HistoryComparisonSide {
  key: string;
  hash: string | null;
  path: string;
  exists: boolean;
  entry: GitFileHistoryEntry | null;
}

/** 将 select 的稳定 key 还原成后端需要的版本/路径；空版本与工作区是两种不同语义。 */
export function resolveComparisonSide(
  key: string,
  entries: GitFileHistoryEntry[],
  currentPath: string,
): HistoryComparisonSide | null {
  if (key === EMPTY_VERSION) {
    return { key, hash: null, path: currentPath, exists: false, entry: null };
  }
  if (key === WORKTREE_VERSION) {
    return { key, hash: null, path: currentPath, exists: true, entry: null };
  }
  const entry = entries.find((candidate) => candidate.hash === key);
  return entry
    ? {
        key,
        hash: entry.hash,
        path: entry.path,
        exists: entry.status !== "D",
        entry,
      }
    : null;
}

/** 选择某提交时，默认展示它相对上一个文件版本的差异；首个版本相对空文件。 */
export function defaultBaseVersionKey(
  entries: GitFileHistoryEntry[],
  selectedHash: string,
): string {
  const index = entries.findIndex((entry) => entry.hash === selectedHash);
  return index >= 0 && entries[index + 1] ? entries[index + 1].hash : EMPTY_VERSION;
}

const IMAGE_MIME: Record<string, string> = {
  avif: "image/avif",
  bmp: "image/bmp",
  gif: "image/gif",
  ico: "image/x-icon",
  jpeg: "image/jpeg",
  jpg: "image/jpeg",
  png: "image/png",
  svg: "image/svg+xml",
  webp: "image/webp",
};

export function imageMimeOf(path: string): string | null {
  const name = path.split("/").pop() ?? path;
  const dot = name.lastIndexOf(".");
  return dot >= 0 ? (IMAGE_MIME[name.slice(dot + 1).toLowerCase()] ?? null) : null;
}
