import { expect, it } from "vitest";
import { canEditPreview } from "./file-preview";

it("截断、二进制和未加载的预览不可回写，完整的空文件仍可编辑", () => {
  const preview = { text: "", truncated: false, tokenCount: null };
  expect(canEditPreview(preview)).toBe(true);
  expect(canEditPreview(null)).toBe(false);
  expect(canEditPreview({ ...preview, text: null })).toBe(false);
  expect(canEditPreview({ ...preview, text: "prefix", truncated: true })).toBe(false);
});
