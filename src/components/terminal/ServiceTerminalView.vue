<script setup lang="ts">
import { useProjectPageActive } from "@/composables/useProjectPageState";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { activateTerminalLink } from "@/lib/terminal-links";
import "@xterm/xterm/css/xterm.css";
import { getServicePtyOutput, resizeServiceSession, writeServiceInput } from "@/lib/service";
import type { ServiceSessionInfo } from "@/types";
import {
  terminalAnsiColors,
  terminalChromeTheme,
  TERMINAL_MINIMUM_CONTRAST_RATIO,
} from "@/lib/terminal-theme";

/**
 * 服务 PTY 视图:通过日志偏移轮询 runner 的原始 PTY 输出,键盘输入写入服务输入队列。
 * 服务 id/日志/进程由后端持久化,本组件只负责“附加”和重新渲染终端画面。
 */
const pageActive = useProjectPageActive(),
  props = defineProps<{ service: ServiceSessionInfo }>(),
  container = ref<HTMLDivElement | null>(null);
let term: Terminal | null = null,
  fit: FitAddon | null = null,
  resizeObserver: ResizeObserver | null = null,
  themeObserver: MutationObserver | null = null,
  colorProbe: HTMLDivElement | null = null,
  pollTimer: number | null = null,
  inputFlushTimer: number | null = null,
  pendingInput = "",
  pumping = false,
  disposed = false,
  offset = 0,
  syncedCols = 0,
  syncedRows = 0;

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
    ...terminalChromeTheme({
      foreground,
      background,
      scrollbar: resolveThemeColor("--scrollbar-thumb"),
      scrollbarHover: resolveThemeColor("--scrollbar-thumb-hover"),
    }),
    ...terminalAnsiColors(isDark, mutedForeground),
  };
}

/** 把 xterm 当前尺寸同步给 runner 的 PTY(服务重启后归零强制重发) */
function syncSize() {
  if (!term || props.service.status !== "running") {
    return;
  }
  if (term.cols === syncedCols && term.rows === syncedRows) {
    return;
  }
  syncedCols = term.cols;
  syncedRows = term.rows;
  void resizeServiceSession(props.service.id, term.cols, term.rows).catch(() => {});
}

/** 后端返回 base64 原始字节:按字节写 xterm,避免 UTF-8 多字节在分片边界被截断。 */
function decodeChunk(content: string): Uint8Array {
  if (!content) {
    return new Uint8Array();
  }
  const binary = atob(content);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

async function poll() {
  if (!term || pumping || disposed) {
    return;
  }
  pumping = true;
  try {
    const chunk = await getServicePtyOutput(props.service.id, offset);
    if (!term || disposed) {
      return;
    }
    // 日志被外部清理/轮转时从头重新附加
    if (chunk.total_bytes < offset) {
      offset = 0;
      term.reset();
    }
    if (chunk.content) {
      term.write(decodeChunk(chunk.content));
    }
    offset = chunk.next_offset;
  } catch {
    // 服务可能已被删除或正在重启;下一轮继续尝试
  } finally {
    pumping = false;
  }
}

async function attach() {
  try {
    const chunk = await getServicePtyOutput(props.service.id);
    if (!term || disposed) {
      return;
    }
    term.reset();
    if (chunk.content) {
      term.write(decodeChunk(chunk.content));
    }
    offset = chunk.next_offset;
  } catch {
    offset = 0;
  }
  if (!disposed) {
    pollTimer = window.setInterval(() => void poll(), 80);
  }
}

function flushInput() {
  inputFlushTimer = null;
  if (!pendingInput || !term) {
    return;
  }
  const data = pendingInput;
  pendingInput = "";
  void writeServiceInput(props.service.id, data).catch(() => {});
}

/** 键盘输入与剪贴板粘贴共用:小批量合并后写输入队列,避免逐键 IPC。 */
function handleInput(data: string) {
  if (props.service.status !== "running") {
    return;
  }
  pendingInput += data;
  if (inputFlushTimer === null) {
    inputFlushTimer = window.setTimeout(flushInput, 16);
  }
}

onMounted(() => {
  if (!container.value) {
    return;
  }
  term = new Terminal({
    convertEol: false,
    linkHandler: { activate: activateTerminalLink },
    fontSize: 13,
    cursorBlink: true,
    scrollback: 5000,
    minimumContrastRatio: TERMINAL_MINIMUM_CONTRAST_RATIO,
    allowTransparency: true,
    overviewRuler: { width: 10 },
    theme: currentTheme(),
  });
  fit = new FitAddon();
  term.loadAddon(fit);
  term.loadAddon(new WebLinksAddon(activateTerminalLink));
  term.open(container.value);
  fit.fit();
  syncSize();
  if (pageActive.value) {
    term.focus();
  }

  term.onData(handleInput);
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
    syncSize();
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

  void attach();
});

// 服务重启/重新运行时,新 generation 的尺寸文件是空的,归零去重标记强制重发一次
watch(
  () => [props.service.generation, props.service.status],
  () => {
    syncedCols = 0;
    syncedRows = 0;
    syncSize();
  },
);

onBeforeUnmount(() => {
  disposed = true;
  if (pollTimer !== null) {
    window.clearInterval(pollTimer);
    pollTimer = null;
  }
  if (inputFlushTimer !== null) {
    window.clearTimeout(inputFlushTimer);
    inputFlushTimer = null;
  }
  flushInput();
  resizeObserver?.disconnect();
  themeObserver?.disconnect();
  term?.dispose();
  term = null;
  colorProbe?.remove();
  colorProbe = null;
});
</script>

<template>
  <div ref="container" class="h-full w-full overflow-hidden bg-transparent" />
</template>

<style scoped>
:deep(.xterm) {
  height: 100%;
  padding: 0.5rem;
}

:deep(.xterm-viewport) {
  background-color: transparent;
  overflow: hidden;
  scrollbar-width: none;
}

:deep(.xterm-viewport::-webkit-scrollbar) {
  width: 0;
  height: 0;
}

:deep(.xterm-decoration-overview-ruler) {
  display: none !important;
}

:deep(.xterm-scrollable-element > .scrollbar > .slider) {
  border: 2px solid transparent;
  border-radius: 9999px;
  background-clip: content-box !important;
}

:global([data-theme="pixel"] .xterm .xterm-scrollable-element > .scrollbar > .slider) {
  border: 0;
  border-radius: 0;
  background-clip: border-box !important;
}
</style>
