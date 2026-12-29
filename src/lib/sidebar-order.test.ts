import { describe, expect, it } from "vitest";
import { reorderVisible, sortByOrder } from "./sidebar-order";

describe("侧栏条目排序", () => {
  const items = [{ id: "a" }, { id: "b" }, { id: "c" }];

  it("拖动可见工作空间时保留隐藏项位置", () => {
    expect(reorderVisible(["a", "b", "c"], ["c", "a"])).toEqual(["c", "b", "a"]);
  });

  it("按保存顺序排列，新条目追加且忽略已删除条目", () => {
    expect(sortByOrder(items, ["removed", "c", "a"], (item) => item.id)).toEqual([
      { id: "c" },
      { id: "a" },
      { id: "b" },
    ]);
  });

  it("未保存顺序时不改变原列表", () => {
    expect(sortByOrder(items, [], (item) => item.id)).toEqual(items);
    expect(items.map((item) => item.id)).toEqual(["a", "b", "c"]);
  });
});
