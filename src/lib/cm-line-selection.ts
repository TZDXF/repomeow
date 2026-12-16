import { EditorSelection, type Text } from "@codemirror/state";
import { EditorView, type MouseSelectionStyle, type ViewUpdate } from "@codemirror/view";

// CodeMirror 默认的三击选行会把行尾换行符一并纳入选区。绘制选区时，这个换行符
// 既会把当前行背景延长到右侧，也会在下一行开头画出一块，视觉上像“选到了下一行”。
// 文件预览的三击改为只选完整文本行；拖动时仍按整行扩展，且不包含末行的换行符。
export function wholeLineRange(doc: Text, startPos: number, endPos: number) {
  const start = doc.lineAt(startPos),
    end = doc.lineAt(endPos),
    backward = end.from < start.from;
  return EditorSelection.range(backward ? start.to : start.from, backward ? end.from : end.to);
}

function mousePos(view: EditorView, event: MouseEvent): number {
  return view.posAtCoords({ x: event.clientX, y: event.clientY }, false);
}

export const wholeLineMouseSelection = EditorView.mouseSelectionStyle.of(
  (view, event): MouseSelectionStyle | null => {
    if (event.button !== 0 || event.detail < 3) {
      return null;
    }
    let startPos = mousePos(view, event),
      startSel = view.state.selection;
    return {
      get(curEvent, extend, multiple) {
        const range = wholeLineRange(view.state.doc, startPos, mousePos(view, curEvent));
        if (extend) {
          return startSel.replaceRange(startSel.main.extend(range.from, range.to));
        }
        if (multiple) {
          return startSel.addRange(range);
        }
        return EditorSelection.create([range]);
      },
      update(update: ViewUpdate) {
        if (update.docChanged) {
          startPos = update.changes.mapPos(startPos);
          startSel = startSel.map(update.changes);
        }
      },
    };
  },
);
