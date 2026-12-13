<script setup lang="ts">
import { useProjectPageActive } from "@/composables/useProjectPageState";
import { onBeforeUnmount, onMounted, ref } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { activateTerminalLink } from "@/lib/terminal-links";
import "@xterm/xterm/css/xterm.css";
import { resizeCommandSession, writeCommandSession } from "@/lib/terminal";
import { getServicePtyOutput } from "@/lib/service";
import { useTerminalStore } from "@/stores/terminal";
import {
  terminalAnsiColors,
  terminalChromeTheme,
  TERMINAL_MINIMUM_CONTRAST_RATIO,
} from "@/lib/terminal-theme";

/**
 * 单会话 xterm 视图:挂载时回放 store 输出缓存,此后按 Runner 字节偏移续读。
 * 会话重启(generation 变化)时重新渲染;由父组件 :key 控制会话切换时的重建。
 */
const pageActive = useProjectPageActive(),
  props = defineProps<{ sessionId: number }>(),
  store = useTerminalStore(),
  container = ref<HTMLDivElement | null>(null);
let term: Terminal | null = null,
  fit: FitAddon | null = null,
  detachOutput: (() => void) | null = null,
  resizeObserver: ResizeObserver | null = null,
  themeObserver: MutationObserver | null = null,
  // PTY 尺寸去重:与上次同步值相同则跳过(重启后归零强制重发)
  syncedCols = 0,
  syncedRows = 0,
  // 终端配色直接取自应用主题变量(xterm 需要具体色值,不读 CSS 变量),
  // 亮/暗色与 pixel / glassmorphism / island 等皮肤都能自动适配。
  colorProbe: HTMLDivElement | null = null;

/** 用探针元素把 var(--xxx)(含 oklch)解析成 xterm 可消费的 rgb() 字符串 */
function resolveThemeColor(varName: string): string | undefined {
  if (!colorProbe) {
    colorProbe = document.createElement("div");
    colorProbe.style.display = "none";
    document.body.appendChild(colorProbe);
  }
  colorProbe.style.color = `var(${varName})`;
  return getComputedStyle(colorProbe).color || undefined;
}

function currentTheme() {
  const isDark = document.documentElement.classList.contains("dark"),
    background = resolveThemeColor("--background") ?? (isDark ? "#0d1117" : "#ffffff"),
    foreground = resolveThemeColor("--foreground") ?? (isDark ? "#e6edf3" : "#1f2328"),
    mutedForeground = resolveThemeColor("--muted-foreground") ?? "#8b949e";
  return {
    // 所有皮肤均透出外层面板背景,并让 overview ruler 描边不可见(见 terminal-theme.ts)
    ...terminalChromeTheme({
      foreground,
      background,
      scrollbar: resolveThemeColor("--scrollbar-thumb"),
      scrollbarHover: resolveThemeColor("--scrollbar-thumb-hover"),
    }),
    ...terminalAnsiColors(isDark, mutedForeground),
  };
}

function sessionOf(id: number) {
  return store.sessions.find((s) => s.id === id);
}

/** 把 xterm 当前尺寸同步给会话 PTY(脚本与常驻 Shell 共用) */
function syncPtySize() {
  if (!term || sessionOf(props.sessionId)?.status !== "running") {
    return;
  }
  if (term.cols === syncedCols && term.rows === syncedRows) {
    return;
  }
  syncedCols = term.cols;
  syncedRows = term.rows;
  void resizeCommandSession(props.sessionId, term.rows, term.cols).catch(() => {});
}

/** 清空并回放当前缓存(挂载/重启时调用;缓存为空即只是清屏) */
function renderBuffer() {
  term?.reset();
  const buffered = store.outputOf(props.sessionId);
  if (buffered) {
    term?.write(buffered);
  }
}

onMounted(() => {
  if (!container.value) {
    return;
  }
  term = new Terminal({
    // 所有会话均使用 PTY,换行与回显由终端驱动/子进程处理。
    convertEol: false,
    linkHandler: { activate: activateTerminalLink },
    fontSize: 13,
    cursorBlink: false,
    scrollback: 5000,
    minimumContrastRatio: TERMINAL_MINIMUM_CONTRAST_RATIO,
    // 初始化时开启透明支持,让终端背景透出外层面板。
    allowTransparency: true,
    overviewRuler: { width: 10 },
    theme: currentTheme(),
  });
  fit = new FitAddon();
  term.loadAddon(fit);
  term.loadAddon(new WebLinksAddon(activateTerminalLink));
  term.open(container.value);
  fit.fit();
  syncPtySize();
  renderBuffer();
  if (pageActive.value) {
    term.focus();
  }

  let offset: number | undefined,
    disposed = false,
    timer: number | undefined;
  const decoder = new TextDecoder(),
    generation = sessionOf(props.sessionId)?.generation;
  async function pump() {
    try {
      if (!pageActive.value) {
        return;
      }
      const chunk = await getServicePtyOutput(props.sessionId, offset);
      if (disposed || chunk.generation !== generation) {
        return;
      }
      if (chunk.content) {
        if (offset === undefined || offset !== chunk.offset) {
          term?.reset();
          store.resetOutput(props.sessionId);
          decoder.decode();
        }
        const bytes = Uint8Array.from(atob(chunk.content), (c) => c.charCodeAt(0));
        const text = decoder.decode(bytes, { stream: chunk.running || chunk.truncated });
        store.appendOutput(props.sessionId, text);
        term?.write(text);
      }
      offset = chunk.next_offset;
      if (!chunk.running && !chunk.truncated) {
        finished = true;
      }
    } catch {
      /* a runner may still be starting */
    } finally {
      if (!disposed && !finished) {
        timer = window.setTimeout(() => void pump(), pageActive.value ? 80 : 500);
      }
    }
  }
  let finished = false;
  void pump();
  detachOutput = () => {
    disposed = true;
    window.clearTimeout(timer);
  };

  /** 键盘输入与剪贴板粘贴共用的写入逻辑 */
  function handleInput(data: string) {
    const session = sessionOf(props.sessionId);
    if (session?.status !== "running") {
      return;
    }
    // PTY 统一处理回显、行编辑与 Ctrl+C,前端不能补画输入,否则会重复回显。
    void writeCommandSession(props.sessionId, data).catch(() => {});
  }

  term.onData(handleInput);

  // 复制粘贴:有选区时 Ctrl/Cmd+C 复制选区(无选区保持 ^C 语义);
  // Ctrl/Cmd+V 读取剪贴板走与键盘输入相同的写入路径(支持多行逐行提交)。
  // 注意:回调返回 false 只能让 xterm 内部忽略按键,不能阻止浏览器默认行为,
  // 否则原生 paste 事件仍会触发 xterm 内置粘贴(onData)导致内容写入两次,
  // 因此命中 Ctrl+C/Ctrl+V 时必须显式 preventDefault 阻止默认粘贴/复制。
  term.attachCustomKeyEventHandler((e) => {
    if (e.type !== "keydown" || !(e.ctrlKey || e.metaKey)) {
      return true;
    }
    const key = e.key.toLowerCase();
    if (key === "c" && term?.hasSelection()) {
      e.preventDefault();
      e.stopPropagation();
      void navigator.clipboard.writeText(term.getSelection()).catch(() => {});
      return false;
    }
    if (key === "v") {
      e.preventDefault();
      e.stopPropagation();
      void navigator.clipboard
        .readText()
        .then((text) => {
          if (text) {
            handleInput(text.replace(/\r\n/g, "\n"));
          }
        })
        .catch(() => {});
      return false;
    }
    return true;
  });

  resizeObserver = new ResizeObserver(() => {
    if (!pageActive.value) {
      return;
    }
    fit?.fit();
    syncPtySize();
  });
  resizeObserver.observe(container.value);

  themeObserver = new MutationObserver(() => {
    if (term) {
      term.options.theme = currentTheme();
    }
  });
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["class", "data-theme"],
  });
});

onBeforeUnmount(() => {
  detachOutput?.();
  resizeObserver?.disconnect();
  themeObserver?.disconnect();
  term?.dispose();
  colorProbe?.remove();
  colorProbe = null;
});
</script>

<template>
  <div ref="container" class="h-full w-full overflow-hidden bg-transparent" />
</template>

<style scoped>
/* FitAddon 只扣除 .xterm 自身的内边距,不能放在外层容器,否则末行会超出可视区域。 */
:deep(.xterm) {
  height: 100%;
  padding: 0.5rem;
}

/* xterm 6 的原生滚动视口仍带默认黑底,独立于 theme.background 的透明设置。 */
:deep(.xterm-viewport) {
  background-color: transparent;
  /* 终端的滚动全部由 xterm 自绘的 ScrollableElement 承担(见下方 slider 样式),
     这个原生视口只是测量/裁剪容器,从没有人滚它。xterm.css 默认给它
     overflow-y: scroll,于是原生滚动条槽位一直存在 —— 而它恰好落在 .xterm 的右内边距里
     (视口是 right: 0 绝对定位,盖住了内边距),所以任何主题下都会在那里显示一条竖条:
     ‣ Chromium/WebView2 上被全局 ::-webkit-scrollbar 主题化成透明轨道,看不见;
     ‣ macOS 的 WKWebView 对 ::-webkit-scrollbar 只认几何(width),轨道由系统绘制且外观
       跟随页面 color-scheme(即应用亮/暗主题:`:root` 为 light、`.dark` 为 dark)——
       亮色下是近白轨道 + 235 边线,暗色下是带 vibrancy 的棕调轨道(用户截图实测 island 亮
       `250,250,250` / 暗 `55,50,41`),且不取 `--scrollbar-thumb` 这些皮肤令牌,
       所以在「薄荷小岛」的奶油底/深棕底上尤其明显(同一个槽位在默认浅色主题里也在,
       只是白底上看不出来)。
     改成 hidden:原生滚动条既不显示也不占位,滚动能力由自绘滚动条保留。 */
  overflow: hidden;
  /* 再压一道:即便将来有人把上面的 overflow 改回 scroll/auto(比如为了测量),
     这两条也让原生槽位既不留宽也不画轨道,避免同一个竖条借任何主题回归。 */
  scrollbar-width: none;
}

:deep(.xterm-viewport::-webkit-scrollbar) {
  width: 0;
  height: 0;
}

/* overview ruler 在本应用只借 width 给自绘滚动条定宽(见 terminal-theme.ts),
   从不注册装饰;它的画布恰好是「10px 宽 + 屏幕高度 + 贴右边缘」——与本次
   白条的形状完全一致(也是 TZD-144 那条白线的成因)。既然不使用就直接不画,
   免得任何引擎的透明画布/清屏差异再把这块区域画实。
   必须带 !important:xterm 在 Buffers.activateNormalBuffer() 的 onBufferActivate 回调里
   给画布写内联 `style.display = 'block'`,内联样式压过 scoped 样式表 —— 用户进/出
   全屏 TUI(vim/less/top, DECSET/DECRST 1049)一次,ruler 就会复活并回到右缘上。 */
:deep(.xterm-decoration-overview-ruler) {
  display: none !important;
}

/* xterm 6 使用自绘滚动条;透明边框保留点击区域,视觉滑块与应用其它滚动条完全同形 ——
   10px 宽的盒(宽度由 overviewRuler.width 给,见 terminal-theme.ts)左右各挖掉 2px 透明
   边框,剩下 6px 胶囊,和全局 `::-webkit-scrollbar-thumb`(style.css)同一套几何。
   background-clip 必须带 !important:滑块的颜色不在这份样式表里,是 xterm 自己往 `.xterm`
   元素注入 <style>(DOM 中位于组件样式表之后)写的
   `.xterm .xterm-scrollable-element > .scrollbar > .slider { background: <色> }`,
   而 `background` 简写会把 background-clip 重置回 border-box —— 基础态特异性 (0,4,0)
   与这份经 scoped 编译的规则相同、hover/active 态 (0,5,0) 还更高,靠顺序或特异性都压不住
   (实测 getComputedStyle(slider).backgroundClip 就是 border-box,滑块铺满 10px 盒只剩
   圆角,比应用其它滚动条粗 4px)。
   也不用给 hover/active 另写一遍:xterm 那两条同样用 `background` 简写,一条 !important
   在三个状态下都继续生效。 */
:deep(.xterm-scrollable-element > .scrollbar > .slider) {
  border: 2px solid transparent;
  border-radius: 9999px;
  background-clip: content-box !important;
}

/* pixel 皮肤的全局滚动条是有意做成 10px 方块(style.css 里去掉圆角、边框与 content-box 裁剪),
   自绘滑块跟上同一套几何,否则方块皮肤里它是唯一的 6px 胶囊,宽度与其它面板对不齐。
   特异性 (0,5,0) 高于上面基础规则经 scoped 编译后的 (0,4,0),两条都是 !important 时
   由特异性决定,所以这里能压过基础规则的 content-box。 */
:global([data-theme="pixel"] .xterm .xterm-scrollable-element > .scrollbar > .slider) {
  border: 0;
  border-radius: 0;
  background-clip: border-box !important;
}
</style>
