export const TAG_DRAG_TYPE = "application/x-repomeow-tag";

export type ProjectDropArea = "recent" | "results";
export interface ProjectDropTarget {
  area: ProjectDropArea;
  projectId: number;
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
