<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Compartment, EditorState, StateEffect, StateField } from "@codemirror/state";
import {
  EditorView,
  Decoration,
  drawSelection,
  lineNumbers,
  type DecorationSet,
  keymap,
} from "@codemirror/view";
import { codeFolding, foldGutter, syntaxHighlighting } from "@codemirror/language";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { cmViewerHighlight, cmViewerTheme } from "@/lib/cm-theme";
import { resolveCmLanguage } from "@/lib/cm-languages";
import { wholeLineMouseSelection } from "@/lib/cm-line-selection";
import { buildFindRegExp, collectMatches, type FindQuery, type TextRange } from "@/lib/text-search";

// ── 任务描述 ─────────────────────────────────────────────────────────────────
// CodeMirror 6 代码查看器(文件预览专用,默认只读):
// - 行号 + 代码折叠 + 语法高亮;换行经 wrap prop 由 Compartment 热切换;
// - 语言按 path 惰性解析,期间先以纯文本呈现、解析完成后 reconfigure;
// - 默认只读双保险(readOnly + editable:false),但保留鼠标选区——后续「选取代码
//   做批注」经 getView() 拿 EditorView,读 state.selection 或注 Decoration;
// - editable=true 时切换为可编辑(附 history 与默认键位),内容经 getText() 读回
//   (AI 面板抽屉的应用内编辑用);
// - 文件内查找:runFind/gotoMatch/clearFind 经 expose 驱动,匹配经 StateField
//   挂 Decoration.mark 高亮(当前项强调),文档替换时随 tr.map 保持定位。
// 滚动交给 CM 自带 scroller(行号槽固定、双向滚动),宿主须提供确定高度。

const props = withDefaults(
    defineProps<{ text: string; path: string; wrap: boolean; editable?: boolean }>(),
    { editable: false },
  ),
  host = ref<HTMLElement | null>(null);
let view: EditorView | null = null,
  langSeq = 0;

const languageConf = new Compartment(),
  wrapConf = new Compartment(),
  editableConf = new Compartment();

async function applyLanguage() {
  const mySeq = ++langSeq,
    lang = await resolveCmLanguage(props.path);
  // 卸载或期间已切换到别的文件:丢弃过期结果
  if (!view || mySeq !== langSeq) {
    return;
  }
  view.dispatch({ effects: languageConf.reconfigure(lang ?? []) });
}

// ── 折叠槽箭头 ────────────────────────────────────────────────────────────────
// 空心描边 chevron(同 lucide 图形),比文字三角更大更清晰;开/合各挂一个 class,
// 布局、显隐与配色交给 cm-theme(折叠槽覆盖行号槽,悬停行号列时全部箭头替换数字,
// 已折叠的常显以便发现)
const FOLD_ICON_OPEN =
    '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>',
  FOLD_ICON_CLOSED =
    '<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>';

function foldMarkerDOM(open: boolean): HTMLElement {
  const span = document.createElement("span");
  span.className = open ? "cm-fold-marker cm-fold-open" : "cm-fold-marker cm-fold-closed";
  span.innerHTML = open ? FOLD_ICON_OPEN : FOLD_ICON_CLOSED;
  return span;
}

// ── 文件内查找 ────────────────────────────────────────────────────────────────
const setFindRanges = StateEffect.define<{ ranges: TextRange[]; current: number }>(),
  findMarks = StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      let next = value.map(tr.changes);
      for (const e of tr.effects) {
        if (!e.is(setFindRanges)) {
          continue;
        }
        const { ranges, current } = e.value;
        next = Decoration.set(
          ranges.map((r, i) =>
            (i === current
              ? Decoration.mark({ class: "cm-find-match cm-find-match-current" })
              : Decoration.mark({ class: "cm-find-match" })
            ).range(r.from, r.to),
          ),
          true,
        );
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });

let findRanges: TextRange[] = [],
  findCursor = -1;

/** 在当前文档上执行查找并刷新高亮;返回带行号的全部匹配(空/非法查询为空数组) */
function runFind(query: FindQuery): TextRange[] {
  findRanges = [];
  findCursor = -1;
  if (!view) {
    return [];
  }
  const re = buildFindRegExp(query);
  if (re) {
    findRanges = collectMatches(view.state.doc.toString(), re);
    // 从光标处就近选定起始匹配,没有更靠后的则回到首个
    findCursor = findRanges.findIndex((r) => r.from >= view!.state.selection.main.head);
    if (findCursor === -1 && findRanges.length) {
      findCursor = 0;
    }
  }
  view.dispatch({ effects: setFindRanges.of({ ranges: findRanges, current: findCursor }) });
  return findRanges;
}

/** 当前匹配索引(runFind 后读取,-1 表示无) */
function getFindCursor(): number {
  return findCursor;
}

/** 清除查找高亮与状态 */
function clearFind() {
  findRanges = [];
  findCursor = -1;
  view?.dispatch({ effects: setFindRanges.of({ ranges: [], current: -1 }) });
}

/** 跳到第 index 个匹配(循环取模、选中并居中滚动),返回实际索引;无匹配返回 -1 */
function gotoMatch(index: number): number {
  if (!view || !findRanges.length) {
    return -1;
  }
  const i = ((index % findRanges.length) + findRanges.length) % findRanges.length,
    r = findRanges[i];
  findCursor = i;
  view.dispatch({
    selection: { anchor: r.from, head: r.to },
    effects: [
      EditorView.scrollIntoView(r.from, { y: "center" }),
      setFindRanges.of({ ranges: findRanges, current: i }),
    ],
  });
  return i;
}

/** 定位到 1-based 行号(全文搜索跳转用) */
function revealLine(line: number) {
  if (!view) {
    return;
  }
  const no = Math.min(Math.max(1, line), view.state.doc.lines),
    l = view.state.doc.line(no);
  view.dispatch({
    selection: { anchor: l.from },
    effects: EditorView.scrollIntoView(l.from, { y: "center" }),
  });
}

// ── 行区间高亮(wiki 来源文件 path:start-end 跳转) ─────────────────────────
const setCiteLines = StateEffect.define<{ from: number; to: number } | null>(),
  citeLineMarks = StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      const next = value.map(tr.changes);
      for (const e of tr.effects) {
        if (!e.is(setCiteLines)) {
          continue;
        }
        if (!e.value) {
          return Decoration.none;
        }
        const decos = [];
        for (let n = e.value.from; n <= e.value.to && n <= tr.state.doc.lines; n++) {
          decos.push(Decoration.line({ class: "cm-line-cite" }).range(tr.state.doc.line(n).from));
        }
        return Decoration.set(decos, true);
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });

/** 定位并高亮 1-based 行区间(闭区间,越界自动收敛;wiki 来源 chips 跳转用) */
function revealLines(start: number, end?: number) {
  if (!view) {
    return;
  }
  const total = view.state.doc.lines,
    from = Math.min(Math.max(1, Math.floor(start)), total),
    to = Math.min(Math.max(from, Math.floor(end ?? start)), total),
    pos = view.state.doc.line(from).from;
  view.dispatch({
    selection: { anchor: pos },
    effects: [EditorView.scrollIntoView(pos, { y: "center" }), setCiteLines.of({ from, to })],
  });
}

onMounted(() => {
  view = new EditorView({
    parent: host.value ?? undefined,
    state: EditorState.create({
      doc: props.text,
      extensions: [
        cmViewerTheme,
        syntaxHighlighting(cmViewerHighlight),
        lineNumbers(),
        // foldGutter 只渲染折叠槽标记,实际折叠状态/效果由 codeFolding 注册;
        // 箭头经 markerDOM 换成空心 SVG chevron(见上方 foldMarkerDOM)
        foldGutter({ markerDOM: foldMarkerDOM }),
        codeFolding(),
        drawSelection(),
        wholeLineMouseSelection,
        editableConf.of([
          EditorState.readOnly.of(!props.editable),
          EditorView.editable.of(props.editable),
          ...(props.editable ? [history(), keymap.of([...defaultKeymap, ...historyKeymap])] : []),
        ]),
        languageConf.of([]),
        wrapConf.of(props.wrap ? EditorView.lineWrapping : []),
        findMarks,
        citeLineMarks,
      ],
    }),
  });
  void applyLanguage();
});

watch(
  () => props.text,
  (text) => {
    if (!view) {
      return;
    }
    // 整体替换文档 = 切文件:旧匹配位置对新文档无意义,连同高亮/游标一并复位,
    // 由宿主在文档就位后重跑查找重铺高亮
    findRanges = [];
    findCursor = -1;
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
      effects: [
        setFindRanges.of({ ranges: [], current: -1 }),
        // 整体替换文档后从文件开头展示;滚动效果随本次事务测量,避免 CM 恢复旧文件的锚点
        EditorView.scrollIntoView(0, { y: "start", x: "start", yMargin: 0, xMargin: 0 }),
      ],
    });
  },
);

watch(
  () => props.path,
  () => {
    void applyLanguage();
  },
);

watch(
  () => props.wrap,
  (wrap) => {
    view?.dispatch({ effects: wrapConf.reconfigure(wrap ? EditorView.lineWrapping : []) });
  },
);

watch(
  () => props.editable,
  (editable) => {
    view?.dispatch({
      effects: editableConf.reconfigure([
        EditorState.readOnly.of(!editable),
        EditorView.editable.of(editable),
        ...(editable ? [history(), keymap.of([...defaultKeymap, ...historyKeymap])] : []),
      ]),
    });
  },
);

onBeforeUnmount(() => {
  view?.destroy();
  view = null;
});

/** 当前文档全文(editable 模式下宿主保存时读回) */
function getText(): string {
  return view?.state.doc.toString() ?? props.text;
}

/** 供批注/查找等扩展层访问编辑器实例(挂载后非空) */
function getView() {
  return view;
}

defineExpose({
  getView,
  runFind,
  clearFind,
  gotoMatch,
  getFindCursor,
  revealLine,
  revealLines,
  getText,
});
</script>

<template>
  <div ref="host" data-file-preview class="min-h-0 min-w-0 flex-1 overflow-hidden" />
</template>
