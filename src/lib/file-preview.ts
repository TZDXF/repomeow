import type { FilePreview } from "@/types";

/** 预览文本直接作为保存时的全文，只有完整、可解码的内容才能编辑。 */
export function canEditPreview(preview: FilePreview | null): boolean {
  return preview !== null && !preview.truncated && preview.text !== null;
}
