import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { wholeLineRange } from "@/lib/cm-line-selection";

const doc = EditorState.create({
  doc: "root:\n  - first\n  - second\n  - third\n",
}).doc;

function selected(startPos: number, endPos: number): string {
  const range = wholeLineRange(doc, startPos, endPos);
  return doc.sliceString(range.from, range.to);
}

describe("wholeLineRange", () => {
  it("三击从行首缩进选到行尾，不包含换行符或下一行", () => {
    const line = doc.line(2),
      range = wholeLineRange(doc, line.from + 4, line.from + 4);
    expect(range.from).toBe(line.from);
    expect(range.to).toBe(line.to);
    expect(doc.sliceString(range.from, range.to)).toBe("  - first");
  });

  it("向下拖动按完整行扩展，末行换行符不在选区内", () => {
    expect(selected(doc.line(2).from + 5, doc.line(3).from + 6)).toBe("  - first\n  - second");
  });

  it("向上拖动保持反向选区并覆盖完整行", () => {
    const range = wholeLineRange(doc, doc.line(3).from + 5, doc.line(2).from + 3);
    expect(range.anchor).toBe(doc.line(3).to);
    expect(range.head).toBe(doc.line(2).from);
    expect(doc.sliceString(range.from, range.to)).toBe("  - first\n  - second");
  });
});
