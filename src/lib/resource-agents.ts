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

/** 所有资源相关 Agent 列表的统一显隐与排序入口;隐藏不区分是否已部署。 */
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
