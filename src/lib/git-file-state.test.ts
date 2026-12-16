import { describe, expect, it } from "vitest";
import { actionPaths, groupGitChanges, fileBadge, type GitFileState } from "./git-file-state";

const mixed: GitFileState = {
    path: "new",
    old_path: "old",
    index: "R",
    worktree: "M",
    conflicted: false,
  },
  untracked: GitFileState = {
    path: "x",
    old_path: null,
    index: null,
    worktree: "?",
    conflicted: false,
  },
  conflict: GitFileState = { ...mixed, path: "both", conflicted: true };
describe("file preview Git actions", () => {
  it("keeps mixed changes in both layers and isolates conflicts", () => {
    expect(groupGitChanges([mixed, untracked, conflict])).toEqual({
      index: [mixed],
      worktree: [mixed],
      untracked: [untracked],
      conflicted: [conflict],
    });
    expect(fileBadge(mixed)).toBe("RM");
  });
  it("only unstages both sides of a rename; discard never touches untracked files", () => {
    const files = [mixed, untracked, conflict];
    expect(actionPaths(files, "unstage")).toEqual(["old", "new"]);
    expect(actionPaths(files, "stage")).toEqual(["new", "x"]);
    expect(actionPaths(files, "discard")).toEqual(["new"]);
    expect(actionPaths(files, "ignore")).toEqual(["x"]);
    expect(actionPaths([{ ...untracked, path: ".gitignore" }], "ignore")).toEqual([]);
  });
});
