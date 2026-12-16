/** 普通分支合并与本地重命名;接线时浅合并到 git.branch。 */
export default {
  merge: "合并到当前分支",
  mergeTitle: "合并分支",
  mergeConfirm: "确定将「{name}」合并到当前分支「{target}」吗？",
  mergeAction: "合并",
  merging: "合并中...",
  merged: "已将「{name}」合并到「{target}」",
  rename: "重命名...",
  renameAction: "重命名",
  renameTitle: "重命名本地分支",
  renameLabel: "新分支名称",
  renamePlaceholder: "请输入新分支名称",
  renaming: "重命名中...",
  renamed: "已将分支「{oldName}」重命名为「{newName}」",
} as const;
