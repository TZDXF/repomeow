import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it } from "vitest";
import { copyFilters, useWorkbenchStore } from "./workbench";

describe("首页工作台", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
  });
  it("批量归组保证唯一，移回未分组不影响其他项目", () => {
    const store = useWorkbenchStore();
    store.groups = [
      { id: "a", name: "A", ids: [1, 2] },
      { id: "b", name: "B", ids: [3] },
    ];
    store.assign([2, 2, 3], store.groups[1]);
    expect(store.groups.map((g) => g.ids)).toEqual([[1], [2, 3]]);
    store.assign([2]);
    expect(store.groups.map((g) => g.ids)).toEqual([[1], [3]]);
  });
  it("保存的标签和状态不随当前条件编辑改变", () => {
    const store = useWorkbenchStore();
    store.filters = { query: "test", tags: [3], statuses: ["dirty"], scope: "recent" };
    const saved = copyFilters(store.filters);
    store.filters.tags.push(5);
    store.filters.statuses.splice(0);
    expect(saved).toEqual({ query: "test", tags: [3], statuses: ["dirty"], scope: "recent" });
  });
  it("只计算主动访问次数，不因搜索或归组改变", () => {
    const store = useWorkbenchStore();
    store.visit(1);
    store.visit(1);
    store.filters.query = "demo";
    store.assign([1]);
    expect(store.visits[1]?.count).toBe(2);
    expect(store.visits[2]).toBeUndefined();
  });
});
