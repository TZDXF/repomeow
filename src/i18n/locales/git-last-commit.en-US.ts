export default {
  title: "Manage last commit",
  description:
    "Only ordinary commits that have not been pushed can be changed. Repository state is checked again before writing.",
  commit: "Current HEAD",
  upstream: "Upstream",
  noUpstream: "Not configured",
  refresh: "Check again",
  actions: {
    undo: "Undo commit",
    undoHint: "Stage the commit contents while preserving the existing index and worktree",
    reword: "Edit commit message",
    rewordHint: "Change only the message without including staged changes",
    amend: "Add to last commit",
    amendHint: "Add only staged changes and keep the original message",
  },
  messageLabel: "Commit message",
  stagedReady: "Staged changes are ready to add.",
  undoWarning: "HEAD will move to the parent commit. File contents will be preserved.",
  cancel: "Cancel",
  confirm: {
    undo: "Undo last commit",
    reword: "Save commit message",
    amend: "Add staged changes",
  },
  working: "Working…",
  success: {
    undo: "Last commit undone; changes preserved",
    reword: "Commit message updated",
    amend: "Staged changes added to the last commit",
  },
  reasons: {
    no_commit: "This repository has no commits yet.",
    detached_head: "HEAD is detached. Switch to a local branch first.",
    operation_in_progress:
      "A merge, rebase, cherry-pick, revert, or similar operation is still in progress.",
    unresolved_conflicts: "Resolve outstanding conflicts before changing the commit.",
    merge_commit:
      "The last commit is a merge commit. Rewriting it is blocked to protect branch topology.",
    shallow_repository: "A shallow clone cannot reliably establish parent and push state.",
    pushed: "The last commit already exists on a remote-tracking branch and cannot be changed.",
    no_upstream:
      "A remote is configured but this branch has no upstream, so push state cannot be confirmed.",
    diverged: "This branch has diverged from its upstream. Reconcile the branches first.",
    root_commit:
      "The root commit has no parent and cannot be undone. You can still edit it or add staged changes.",
    no_staged_changes: "There are no staged changes. Stage the content you want to add first.",
    head_changed: "HEAD has changed. Check the repository state again before continuing.",
  },
};
