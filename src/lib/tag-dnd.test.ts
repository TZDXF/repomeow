import { describe, expect, it } from "vitest";
import { droppedTagId, isTagDrag, projectDropKey, setTagDrag, TAG_DRAG_TYPE } from "./tag-dnd";

describe("标签拖放数据", () => {
  it("写入 copy 拖拽和标签 id，并能读取", () => {
    const values = new Map<string, string>(),
      data = {
        types: [TAG_DRAG_TYPE],
        effectAllowed: "none",
        setData: (type: string, value: string) => values.set(type, value),
        getData: (type: string) => values.get(type) ?? "",
      };
    setTagDrag(data as unknown as DataTransfer, 7);
    expect(data.effectAllowed).toBe("copy");
    expect(isTagDrag(data)).toBe(true);
    expect(droppedTagId(data)).toBe(7);
  });

  it("同一项目在不同区域使用不同的高亮目标", () => {
    expect(projectDropKey("recent", 7)).toBe("recent:7");
    expect(projectDropKey("results", 7)).toBe("results:7");
    expect(projectDropKey("recent", 7)).not.toBe(projectDropKey("results", 7));
  });

  it("忽略其它拖拽和无效标签 id", () => {
    expect(isTagDrag({ types: ["text/plain"] })).toBe(false);
    expect(droppedTagId({ getData: () => "" })).toBeUndefined();
    expect(droppedTagId({ getData: () => "-1" })).toBeUndefined();
    expect(droppedTagId({ getData: () => "1.5" })).toBeUndefined();
  });
});
