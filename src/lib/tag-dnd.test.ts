import { describe, expect, it } from "vitest";
import {
  droppedTagId,
  isTagDrag,
  projectDropKey,
  setTagDrag,
  TAG_DRAG_TYPE,
  TAG_POINTER_DRAG_EVENT,
  trackTagPointerDrag,
  type TagPointerDragDetail,
} from "./tag-dnd";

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

describe("标签 pointer 拖放桥接", () => {
  function pointEvent(type: string, clientX: number, clientY: number) {
    return Object.assign(new Event(type), { clientX, clientY });
  }

  it("广播当前位置，结束只投递一次并移除移动监听", () => {
    const host = new EventTarget(),
      details: TagPointerDragDetail[] = [];
    host.addEventListener(TAG_POINTER_DRAG_EVENT, (event) => {
      details.push((event as CustomEvent<TagPointerDragDetail>).detail);
    });
    const session = trackTagPointerDrag(7, pointEvent("pointerdown", 1, 2), host);
    host.dispatchEvent(pointEvent("pointermove", 30, 40));
    session.finish(pointEvent("pointerup", 50, 60));
    session.finish(pointEvent("pointerup", 70, 80));
    host.dispatchEvent(pointEvent("pointermove", 90, 100));

    expect(details).toEqual([
      { phase: "start", tagId: 7, clientX: 1, clientY: 2 },
      { phase: "move", tagId: 7, clientX: 30, clientY: 40 },
      { phase: "end", tagId: 7, clientX: 50, clientY: 60 },
    ]);
  });

  it("触摸结束读取 changedTouches，取消不产生投递", () => {
    const host = new EventTarget(),
      details: TagPointerDragDetail[] = [];
    host.addEventListener(TAG_POINTER_DRAG_EVENT, (event) => {
      details.push((event as CustomEvent<TagPointerDragDetail>).detail);
    });
    const ended = trackTagPointerDrag(8, pointEvent("touchstart", 1, 2), host);
    ended.finish(
      Object.assign(new Event("touchend"), {
        changedTouches: [{ clientX: 12, clientY: 34 }],
      }),
    );
    const cancelled = trackTagPointerDrag(9, pointEvent("pointerdown", 1, 2), host);
    cancelled.finish(pointEvent("pointercancel", 0, 0));

    expect(details.map((item) => item.phase)).toEqual(["start", "end", "start", "cancel"]);
    expect(details[1]).toMatchObject({ tagId: 8, clientX: 12, clientY: 34 });
  });
});
