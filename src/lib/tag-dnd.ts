export const TAG_DRAG_TYPE = "application/x-repomeow-tag";

export type ProjectDropArea = "recent" | "results";
export interface ProjectDropTarget {
  area: ProjectDropArea;
  projectId: number;
}

export const TAG_POINTER_DRAG_EVENT = "repomeow:tag-pointer-drag";

export interface TagPointerDragDetail {
  phase: "start" | "move" | "end" | "cancel";
  tagId: number;
  clientX: number;
  clientY: number;
}

interface PointerPoint {
  clientX: number;
  clientY: number;
}

type TagPointerDragHost = Pick<
  EventTarget,
  "addEventListener" | "removeEventListener" | "dispatchEvent"
>;

function pointerPoint(event: Event | undefined): PointerPoint | undefined {
  const source = event as
    | (Event & {
        clientX?: number;
        clientY?: number;
        changedTouches?: ArrayLike<PointerPoint>;
      })
    | undefined;
  const touch = source?.changedTouches?.[0];
  if (touch) {
    return { clientX: touch.clientX, clientY: touch.clientY };
  }
  return typeof source?.clientX === "number" && typeof source.clientY === "number"
    ? { clientX: source.clientX, clientY: source.clientY }
    : undefined;
}

/**
 * Sortable 的 forceFallback 不经过原生 DataTransfer。拖动期间单独广播指针位置，
 * 让首页项目卡片可以复用同一套高亮和落点逻辑；end 由 Sortable 的 onEnd 触发，
 * 避免 document 上 pointerup 与 Sortable 自身监听器的注册顺序影响投递。
 */
export function trackTagPointerDrag(
  tagId: number,
  originalEvent: Event,
  host: TagPointerDragHost = window,
) {
  let active = true,
    point = pointerPoint(originalEvent) ?? { clientX: 0, clientY: 0 };

  function emit(phase: TagPointerDragDetail["phase"], event?: Event) {
    point = pointerPoint(event) ?? point;
    host.dispatchEvent(
      new CustomEvent<TagPointerDragDetail>(TAG_POINTER_DRAG_EVENT, {
        detail: { phase, tagId, ...point },
      }),
    );
  }
  function move(event: Event) {
    if (active) {
      emit("move", event);
    }
  }
  function removeListeners() {
    host.removeEventListener("pointermove", move, true);
    host.removeEventListener("touchmove", move, true);
  }

  host.addEventListener("pointermove", move, true);
  // supportPointer=false 的旧 WebView 仍由 Sortable 使用 touch 事件驱动。
  host.addEventListener("touchmove", move, true);
  emit("start", originalEvent);

  return {
    finish(event?: Event) {
      if (!active) {
        return;
      }
      if (event?.type === "pointercancel" || event?.type === "touchcancel") {
        this.cancel();
        return;
      }
      active = false;
      removeListeners();
      emit("end", event);
    },
    cancel() {
      if (!active) {
        return;
      }
      active = false;
      removeListeners();
      emit("cancel");
    },
  };
}

/** 同一项目可能同时出现在最近使用和结果列表，高亮目标必须包含所在区域。 */
export function projectDropKey(area: ProjectDropArea, projectId: number) {
  return `${area}:${projectId}`;
}

export function setTagDrag(data: DataTransfer | null | undefined, tagId: number) {
  data?.setData(TAG_DRAG_TYPE, String(tagId));
  if (data) {
    data.effectAllowed = "copy";
  }
}

export function isTagDrag(data: Pick<DataTransfer, "types"> | null | undefined) {
  return !!data && Array.from(data.types).includes(TAG_DRAG_TYPE);
}

export function droppedTagId(data: Pick<DataTransfer, "getData"> | null | undefined) {
  const value = data?.getData(TAG_DRAG_TYPE) ?? "",
    id = Number(value);
  return value && Number.isSafeInteger(id) && id > 0 ? id : undefined;
}
