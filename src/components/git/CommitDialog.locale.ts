/** CommitDialog 的独立文案域；合入全局 locale 前保持组件级作用域。 */
export const commitDialogMessages = {
  "zh-CN": {
    commitDialog: {
      stagedMode: "仅提交已暂存",
      allChangesMode: "提交全部更改",
      noChanges: "当前没有可提交的更改。",
      description: "仅提交已暂存的更改；未暂存修改和未跟踪文件不会进入本次提交。",
      noStaged: "当前没有已暂存的更改。",
      checkFailed: "提交前检查失败，请重试。",
      retryCheck: "重新检查",
      conflictTitle: "存在未解决的合并冲突，无法提交。",
      conflictHint: "请先解决冲突并重新暂存以下文件：",
      sensitiveTitle: "暂存区包含敏感文件",
      sensitiveHint: "请确认其中没有密码、访问令牌或私钥。",
      largeTitle: "暂存区包含超大文件",
      largeHint: "大文件会永久进入 Git 历史，请确认是否需要提交。",
      riskConfirmTitle: "确认提交风险文件？",
      riskConfirmDescription: "本次提交包含敏感文件或超大文件。请逐项检查后再继续。",
      sensitiveFiles: "敏感文件",
      largeFiles: "超大文件",
      confirmCommit: "我已检查，仍要提交",
      confirmPush: "我已检查，仍要提交并推送",
    },
  },
  "en-US": {
    commitDialog: {
      stagedMode: "Commit staged only",
      allChangesMode: "Commit all changes",
      noChanges: "There are no changes to commit.",
      description:
        "Only staged changes will be committed; unstaged changes and untracked files are excluded.",
      noStaged: "There are no staged changes.",
      checkFailed: "The pre-commit check failed. Please try again.",
      retryCheck: "Check again",
      conflictTitle: "Unresolved merge conflicts prevent committing.",
      conflictHint: "Resolve the conflicts and stage these files again:",
      sensitiveTitle: "The index contains sensitive files",
      sensitiveHint: "Make sure they contain no passwords, access tokens, or private keys.",
      largeTitle: "The index contains very large files",
      largeHint:
        "Large files remain in Git history permanently. Confirm that they belong in this commit.",
      riskConfirmTitle: "Commit files with risk warnings?",
      riskConfirmDescription:
        "This commit contains sensitive or very large files. Review each item before continuing.",
      sensitiveFiles: "Sensitive files",
      largeFiles: "Large files",
      confirmCommit: "Reviewed, commit anyway",
      confirmPush: "Reviewed, commit and push anyway",
    },
  },
} as const;
