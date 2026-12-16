import { HighlightStyle } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import { EditorView } from "@codemirror/view";

// ── 任务描述 ─────────────────────────────────────────────────────────────────
// CodeMirror 只读查看器的外观:结构色(背景/gutter/选区)走 shadcn CSS 变量,
// token 色走 --cm-* 变量(定义在 src/style.css 的 :root/.dark,色值取自原
// Shiki github-light/github-dark)——两者都随根节点 .dark 切换自动生效,
// 无需 JS 侧重建主题。字号/行高对齐原视图(13px/1.55)。

export const cmViewerTheme = EditorView.theme({
  "&": {
    height: "100%",
    backgroundColor: "transparent",
    color: "var(--color-foreground)",
  },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": {
    fontFamily:
      'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", "Courier New", monospace',
    fontSize: "13px",
    lineHeight: "1.55",
  },
  ".cm-content": {
    padding: "16px 8px 48px 8px",
  },
  ".cm-gutters": {
    // 横向滚动时行号槽固定在左侧，必须有实底遮住下方代码，避免文字重叠。
    backgroundColor: "var(--color-background)",
    color: "var(--color-muted-foreground)",
    border: "none",
    borderRight: "1px solid var(--color-border)",
  },
  ".cm-lineNumbers .cm-gutterElement": {
    minWidth: "2.75rem",
    padding: "0 8px 0 4px",
    opacity: "0.8",
  },
  ".cm-foldGutter .cm-gutterElement": {
    color: "var(--color-muted-foreground)",
    cursor: "pointer",
    display: "flex",
    alignItems: "center",
    justifyContent: "flex-end",
    padding: "0 7px 0 4px",
    pointerEvents: "auto",
  },
  // 折叠槽不再独占一列,而是覆盖在行号槽上;空行区域不拦截行号的指针事件。
  ".cm-foldGutter": {
    position: "absolute",
    inset: "0 auto auto 0",
    width: "100%",
    pointerEvents: "none",
  },
  // 折叠箭头(空心 SVG)默认隐藏,悬停整个行号列时全部显现;已折叠的常显以便找回。
  ".cm-fold-marker": {
    display: "flex",
    opacity: "0",
    transition: "opacity 0.12s ease",
  },
  ".cm-gutters:hover .cm-fold-marker, .cm-fold-marker.cm-fold-closed": {
    opacity: "0.8",
  },
  // 箭头覆盖数字时用 gutter 同底色遮住下面的行号,避免两者叠字。
  ".cm-gutters:hover .cm-foldGutter .cm-gutterElement, .cm-foldGutter .cm-gutterElement:has(.cm-fold-closed)":
    {
      backgroundColor: "var(--color-background)",
    },
  ".cm-foldGutter .cm-gutterElement:hover .cm-fold-marker": {
    opacity: "1",
    color: "var(--color-foreground)",
  },
  ".cm-foldPlaceholder": {
    backgroundColor: "var(--color-muted)",
    border: "none",
    color: "var(--color-muted-foreground)",
    borderRadius: "3px",
    margin: "0 4px",
    padding: "0 6px",
  },
  ".cm-selectionBackground, &.cm-focused .cm-selectionBackground": {
    backgroundColor: "var(--file-selection)",
  },
  // 文件内查找高亮:普通匹配黄底,当前项橙底描边(VS Code 观感)
  ".cm-find-match": {
    backgroundColor: "rgba(234, 179, 8, 0.35)",
    borderRadius: "2px",
  },
  ".cm-find-match.cm-find-match-current": {
    backgroundColor: "rgba(249, 115, 22, 0.5)",
    outline: "1px solid rgba(249, 115, 22, 0.9)",
  },
  // wiki 来源引用行高亮(path:start-end 跳转):主色淡底 + 左侧竖条
  ".cm-line-cite": {
    backgroundColor: "color-mix(in oklab, var(--color-primary) 12%, transparent)",
    boxShadow: "inset 2px 0 0 var(--color-primary)",
  },
});

export const cmViewerHighlight = HighlightStyle.define([
  {
    tag: [t.keyword, t.controlKeyword, t.moduleKeyword, t.operatorKeyword],
    color: "var(--cm-keyword)",
  },
  { tag: [t.string, t.special(t.string), t.regexp, t.escape], color: "var(--cm-string)" },
  {
    tag: [t.lineComment, t.blockComment, t.docComment, t.meta],
    color: "var(--cm-comment)",
    fontStyle: "italic",
  },
  { tag: [t.number, t.bool, t.null, t.atom], color: "var(--cm-number)" },
  {
    tag: [t.function(t.variableName), t.function(t.propertyName), t.macroName, t.labelName],
    color: "var(--cm-function)",
  },
  {
    tag: [t.typeName, t.className, t.namespace, t.definition(t.typeName)],
    color: "var(--cm-type)",
  },
  { tag: t.tagName, color: "var(--cm-tag)" },
  { tag: t.attributeName, color: "var(--cm-attribute)" },
  { tag: t.link, color: "var(--cm-string)", textDecoration: "underline" },
  { tag: t.heading, color: "var(--cm-function)", fontWeight: "bold" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strong, fontWeight: "bold" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  // 兜底放最后:变量/属性用近前景色,运算符/括号等留给默认前景
  { tag: [t.variableName, t.propertyName], color: "var(--cm-variable)" },
]);
