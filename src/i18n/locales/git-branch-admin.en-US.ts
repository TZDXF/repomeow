/** Regular branch merge and local rename; shallow-merge into git.branch when wiring. */
export default {
  merge: "Merge into current branch",
  mergeTitle: "Merge branch",
  mergeConfirm: 'Merge "{name}" into the current branch "{target}"?',
  mergeAction: "Merge",
  merging: "Merging...",
  merged: 'Merged "{name}" into "{target}"',
  rename: "Rename...",
  renameAction: "Rename",
  renameTitle: "Rename local branch",
  renameLabel: "New branch name",
  renamePlaceholder: "Enter a new branch name",
  renaming: "Renaming...",
  renamed: 'Renamed branch "{oldName}" to "{newName}"',
} as const;
