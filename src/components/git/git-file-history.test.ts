import { describe, expect, it } from "vitest";
import {
  defaultBaseVersionKey,
  EMPTY_VERSION,
  imageMimeOf,
  resolveComparisonSide,
  WORKTREE_VERSION,
  type GitFileHistoryEntry,
} from "./git-file-history";

const entries: GitFileHistoryEntry[] = [
  {
    hash: "new",
    short_hash: "new",
    author: "A",
    email: "a@example.com",
    date: "2026-01-02T00:00:00Z",
    subject: "rename",
    path: "new.txt",
    old_path: "old.txt",
    status: "R",
  },
  {
    hash: "old",
    short_hash: "old",
    author: "A",
    email: "a@example.com",
    date: "2026-01-01T00:00:00Z",
    subject: "initial",
    path: "old.txt",
    old_path: null,
    status: "A",
  },
];

describe("GitFileHistory 版本选择", () => {
  it("默认将所选版本与其上一个文件版本比较", () => {
    expect(defaultBaseVersionKey(entries, "new")).toBe("old");
    expect(defaultBaseVersionKey(entries, "old")).toBe(EMPTY_VERSION);
    expect(defaultBaseVersionKey(entries, "missing")).toBe(EMPTY_VERSION);
  });

  it("保留重命名版本自己的路径，并区分空版本与工作区", () => {
    expect(resolveComparisonSide("old", entries, "new.txt")?.path).toBe("old.txt");
    expect(resolveComparisonSide(EMPTY_VERSION, entries, "new.txt")).toMatchObject({
      hash: null,
      exists: false,
    });
    expect(resolveComparisonSide(WORKTREE_VERSION, entries, "new.txt")).toMatchObject({
      hash: null,
      path: "new.txt",
      exists: true,
    });
    expect(resolveComparisonSide("missing", entries, "new.txt")).toBeNull();
  });

  it("识别图片预览 MIME，忽略查询串以外的路径目录与大小写", () => {
    expect(imageMimeOf("assets/Logo.PNG")).toBe("image/png");
    expect(imageMimeOf("icon.svg")).toBe("image/svg+xml");
    expect(imageMimeOf("README.md")).toBeNull();
  });
});
