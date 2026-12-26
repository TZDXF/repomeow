/** 按用户拖拽顺序排列 Agent;未记录的新目标保持后端默认顺序并排在末尾。 */
export function sortResourceAgents<T extends { id: string }>(
  targets: readonly T[],
  order: readonly string[],
): T[] {
  const positions = new Map(order.map((id, index) => [id, index]));
  return targets
    .map((target, index) => ({ target, index }))
    .sort((a, b) => {
      const aPosition = positions.get(a.target.id),
        bPosition = positions.get(b.target.id);
      if (aPosition !== undefined && bPosition !== undefined) {
        return aPosition - bPosition;
      }
      if (aPosition !== undefined) {
        return -1;
      }
      if (bPosition !== undefined) {
        return 1;
      }
      return a.index - b.index;
    })
    .map(({ target }) => target);
}

/** 资源列表/标签的展示过滤与排序入口;仅控制界面显隐(隐藏不区分是否已部署),不影响 Agent 资源查询与查看。 */
export function visibleSortedResourceAgents<T extends { id: string }>(
  targets: readonly T[],
  hiddenAgents: readonly string[],
  order: readonly string[],
): T[] {
  const hidden = new Set(hiddenAgents);
  return sortResourceAgents(
    targets.filter((target) => !hidden.has(target.id)),
    order,
  );
}

/** 只有 Agent 本地已有、尚未挂到资源库条目的记录才展示「添加到管理」。 */
export function canImportLocalResource(resource: { local: boolean }): boolean {
  return resource.local;
}
