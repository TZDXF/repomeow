export interface GitFileState {
  path: string;
  old_path: string | null;
  index: string | null;
  worktree: string | null;
  conflicted: boolean;
}
export type GitLayer = "index" | "worktree";
export type GitGroup = GitLayer | "untracked" | "conflicted";

export function groupGitChanges(files: GitFileState[]) {
  const groups: Record<GitGroup, GitFileState[]> = {
    conflicted: [],
    index: [],
    worktree: [],
    untracked: [],
  };
  for (const file of files) {
    if (file.conflicted) {
      groups.conflicted.push(file);
      continue;
    }
    if (file.index) {
      groups.index.push(file);
    }
    if (file.worktree) {
      groups[file.worktree === "?" ? "untracked" : "worktree"].push(file);
    }
  }
  return groups;
}

export function fileBadge(file: GitFileState) {
  return file.conflicted ? "!" : `${file.index ?? ""}${file.worktree ?? ""}`;
}

export type FileAction = "stage" | "unstage" | "discard" | "ignore";
export function actionPaths(files: GitFileState[], action: FileAction) {
  const paths = new Set<string>();
  for (const file of files) {
    if (file.conflicted) {
      continue;
    }
    if (action === "unstage") {
      if (!file.index) {
        continue;
      }
      if (file.old_path) {
        paths.add(file.old_path);
      }
    } else {
      if (!file.worktree) {
        continue;
      }
      if (action === "discard" && file.worktree === "?") {
        continue;
      }
      if (
        action === "ignore" &&
        (file.worktree !== "?" || file.index || file.path === ".gitignore")
      ) {
        continue;
      }
    }
    paths.add(file.path);
  }
  return [...paths];
}

export interface GitChangeSet {
  files: GitFileState[];
  operation: "merge" | "rebase" | null;
}
