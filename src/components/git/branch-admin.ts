/** 重命名后保留图谱的分支筛选/定位目标。 */
export function branchAfterRename(selected: string, oldName: string, newName: string): string {
  return selected === oldName ? newName : selected;
}

/** 去除输入两端空白后,仅在名称有效且确实变化时允许提交。 */
export function canRenameBranch(newName: string, oldName: string): boolean {
  const normalized = newName.trim();
  return normalized.length > 0 && normalized !== oldName;
}
