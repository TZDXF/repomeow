/** 仅重排当前可见的行，隐藏项保留原来的位置。 */
export function reorderVisible(all: readonly string[], visible: readonly string[]): string[] {
  const ids = new Set(visible);
  let index = 0;
  return all.map((id) => (ids.has(id) ? visible[index++] : id));
}

/** 按已保存的 id 顺序排列侧栏条目；未记录的新条目保持原顺序并追加到末尾。 */
export function sortByOrder<T>(
  items: readonly T[],
  order: readonly string[],
  getId: (item: T) => string,
): T[] {
  const ranks = new Map(order.map((id, index) => [id, index]));
  return items
    .map((item, index) => ({ item, index, rank: ranks.get(getId(item)) }))
    .sort(
      (a, b) =>
        (a.rank ?? order.length + a.index) - (b.rank ?? order.length + b.index) ||
        a.index - b.index,
    )
    .map(({ item }) => item);
}
