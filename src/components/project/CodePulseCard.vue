<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { getCurrentWindow, LogicalPosition, LogicalSize } from "@tauri-apps/api/window";
import type { EChartsCoreOption } from "echarts/core";
import {
  Activity,
  GitBranch,
  Layers2,
  Milestone,
  PictureInPicture2,
  Pin,
  PinOff,
  Play,
  Square,
  X,
} from "@lucide/vue";
import EChart from "@/components/common/EChart.vue";
import { Button } from "@/components/ui/button";
import { useChartTheme } from "@/composables/useChartTheme";
import { useCodePulseMonitor } from "@/composables/useCodePulseMonitor";
import {
  DEFAULT_WINDOW_SPAN_MS,
  MARKER_COLORS,
  SERIES_COLORS,
  WINDOW_SPAN_PRESETS_MS,
  applyPanToViewport,
  applySpanPreset,
  buildCodePulseOption,
  buildMarkerPopoverEntries,
  earliestPulseTimestamp,
  filterActiveWorktrees,
  latestPulseTimestamp,
  resolvePulseWindow,
  spanPresetLabel,
} from "@/lib/code-pulse";
import { formatTimeWithSeconds } from "@/lib/format";
import {
  CODE_PULSE_COMPACT_RIGHT_INSET_PX,
  TITLEBAR_EDGE_INSET_PX,
  isCodePulseCompactToolbar,
} from "@/lib/titlebar";
import { cmd } from "@/lib/tauri";
import { startWindowDrag } from "@/lib/window-drag";
import type {
  CodePulseMarker,
  CodePulseMarkerKind,
  CodePulseSeries,
  CodePulseSnapshot,
  Project,
} from "@/types";

type PulseMode = "merged" | "split";

const props = withDefaults(
    defineProps<{
      project: Project;
      /** 独立无边框悬浮窗模式 */
      standalone?: boolean;
      /** 右侧栏迷你卡片模式 */
      compact?: boolean;
    }>(),
    { standalone: false, compact: false },
  ),
  { t } = useI18n(),
  { themeStamp } = useChartTheme(),
  MIN_WINDOW_WIDTH = 280,
  MIN_WINDOW_HEIGHT = 180;

const { enabled, snapshot, loading, errorMessage, toggleMonitoring } = useCodePulseMonitor({
    projectId: () => props.project.id,
    standalone: () => props.standalone,
    sameContent: sameChartContent,
  }),
  mode = ref<PulseMode>("merged"),
  spanMs = ref<number>(DEFAULT_WINDOW_SPAN_MS),
  followingLatest = ref(true),
  browsingEndMs = ref<number | null>(null),
  hiddenMarkerKinds = ref<CodePulseMarkerKind[]>([]),
  markerDetail = ref<{ markers: CodePulseMarker[]; x: number; y: number } | null>(null),
  chartWrapRef = ref<HTMLElement | null>(null),
  alwaysOnTop = ref(true),
  resizing = ref(false),
  toolbarRef = ref<HTMLElement | null>(null),
  toolbarWidthPx = ref(0),
  compactToolbar = computed(() => isCodePulseCompactToolbar(toolbarWidthPx.value)),
  compactModeTitle = computed(() =>
    t("codePulse.switchMode", {
      mode: mode.value === "merged" ? t("codePulse.modeMerged") : t("codePulse.modeSplit"),
    }),
  );

let toolbarResizeObserver: ResizeObserver | null = null,
  browseSyncTimer: ReturnType<typeof setTimeout> | null = null,
  pendingBrowseEndMs: number | null = null,
  cleanupResize: (() => void) | null = null,
  stopWindowDrag: (() => void) | null = null,
  lastAxisDomain = { min: 0, max: 1 };

function cyclePulseMode() {
  mode.value = mode.value === "merged" ? "split" : "merged";
}

function updateToolbarWidth() {
  const el = toolbarRef.value,
    measured = el?.clientWidth || (typeof window !== "undefined" ? window.innerWidth : 0);
  toolbarWidthPx.value = measured;
}

const pulseWindow = computed(() => {
  const s = snapshot.value,
    latest = s
      ? Math.max(s.updatedAtMs, latestPulseTimestamp(s.series, s.markers, s.updatedAtMs))
      : Date.now(),
    earliest = earliestPulseTimestamp(s?.series ?? [], s?.markers ?? [], latest - spanMs.value);
  return resolvePulseWindow(
    latest,
    earliest,
    spanMs.value,
    followingLatest.value ? null : browsingEndMs.value,
  );
});

/** 合并时仅合计序列；分 worktree 时仅展示当前窗口或近期活跃的 worktree（纯时间轴）。 */
const displayedSeries = computed<CodePulseSeries[]>(() => {
  const all = snapshot.value?.series ?? [];
  if (!all.length) {
    return [];
  }
  if (mode.value === "merged") {
    return all.slice(0, 1);
  }
  return filterActiveWorktrees(
    all,
    snapshot.value?.markers ?? [],
    pulseWindow.value.start,
    pulseWindow.value.end,
  );
});

function resolveCssColor(name: string, fallback: string): string {
  const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  if (!raw) {
    return fallback;
  }
  const ctx = document.createElement("canvas").getContext("2d");
  if (!ctx) {
    return fallback;
  }
  ctx.fillStyle = raw;
  return ctx.fillStyle;
}

const MARKER_KINDS: CodePulseMarkerKind[] = [
  "commit",
  "branch",
  "merge",
  "pull",
  "rebase",
  "reset",
  "tag",
  "worktree_add",
  "worktree_remove",
  "surge",
];

function markerKindLabel(kind: CodePulseMarkerKind): string {
  const labels: Record<CodePulseMarkerKind, string> = {
    commit: t("codePulse.markers.commit"),
    branch: t("codePulse.markers.branch"),
    merge: t("codePulse.markers.merge"),
    pull: t("codePulse.markers.pull"),
    rebase: t("codePulse.markers.rebase"),
    reset: t("codePulse.markers.reset"),
    tag: t("codePulse.markers.tag"),
    worktree_add: t("codePulse.markers.worktreeAdd"),
    worktree_remove: t("codePulse.markers.worktreeRemove"),
    surge: t("codePulse.markers.surge"),
  };
  return labels[kind];
}

function markerBadge(kind: CodePulseMarkerKind): string {
  const badges: Record<CodePulseMarkerKind, string> = {
    commit: t("codePulse.markerBadges.commit"),
    branch: t("codePulse.markerBadges.branch"),
    merge: t("codePulse.markerBadges.merge"),
    pull: t("codePulse.markerBadges.pull"),
    rebase: t("codePulse.markerBadges.rebase"),
    reset: t("codePulse.markerBadges.reset"),
    tag: t("codePulse.markerBadges.tag"),
    worktree_add: t("codePulse.markerBadges.worktreeAdd"),
    worktree_remove: t("codePulse.markerBadges.worktreeRemove"),
    surge: t("codePulse.markerBadges.surge"),
  };
  return badges[kind];
}

function toggleMarkerKind(kind: CodePulseMarkerKind) {
  markerDetail.value = null;
  hiddenMarkerKinds.value = hiddenMarkerKinds.value.includes(kind)
    ? hiddenMarkerKinds.value.filter((item) => item !== kind)
    : [...hiddenMarkerKinds.value, kind];
}

const markerDetailEntries = computed(() =>
    markerDetail.value ? buildMarkerPopoverEntries(markerDetail.value.markers) : [],
  ),
  markerDetailHeader = computed(() => {
    const markers = markerDetail.value?.markers ?? [];
    return markers.length === 1 ? markerKindLabel(markers[0].kind) : t("codePulse.markers.label");
  }),
  markerDetailStyle = computed(() => {
    if (!markerDetail.value) {
      return {};
    }
    const fallbackWidth = typeof window !== "undefined" ? window.innerWidth : 520,
      boxWidth = chartWrapRef.value?.clientWidth || fallbackWidth || 520,
      boxHeight = chartWrapRef.value?.clientHeight || 260,
      width = 288,
      left = Math.max(8, Math.min(markerDetail.value.x + 12, boxWidth - width - 8)),
      top = Math.max(8, Math.min(markerDetail.value.y + 14, Math.max(8, boxHeight - 120)));
    return { left: `${Math.round(left)}px`, top: `${Math.round(top)}px` };
  });

/** 点击图表上的事件节点本身时弹出完整详情；点击其它区域关闭弹层，不影响十字准星数值 tooltip。 */
function onChartClick(payload: unknown) {
  const params = payload as {
    seriesId?: string;
    data?: { markers?: CodePulseMarker[]; marker?: CodePulseMarker };
    event?: { offsetX?: number; offsetY?: number };
  } | null;
  if (!params || params.seriesId !== "pulse-markers") {
    markerDetail.value = null;
    return;
  }
  const data = params.data;
  let markers: CodePulseMarker[] = [];
  if (Array.isArray(data?.markers)) {
    markers = data.markers;
  } else if (data?.marker) {
    markers = [data.marker];
  }
  if (!markers.length) {
    markerDetail.value = null;
    return;
  }
  markerDetail.value = {
    markers,
    x: params.event?.offsetX ?? 64,
    y: params.event?.offsetY ?? 32,
  };
}

const availableMarkerKinds = computed(() => {
  const present = new Set((snapshot.value?.markers ?? []).map((marker) => marker.kind));
  return MARKER_KINDS.filter((kind) => present.has(kind));
});

const visibleMarkers = computed(() =>
  (snapshot.value?.markers ?? []).filter(
    (marker) => !hiddenMarkerKinds.value.includes(marker.kind),
  ),
);

function seriesTitle(series: CodePulseSeries): string {
  return series.id === "all" ? t("codePulse.modeMerged") : series.branch || series.label;
}

const chartOption = computed<EChartsCoreOption>(() => {
  void themeStamp.value;
  const option = buildCodePulseOption({
    series: displayedSeries.value,
    markers: visibleMarkers.value,
    isSplit: mode.value === "split",
    isCompact: props.compact,
    spanMs: spanMs.value,
    window: pulseWindow.value,
    spanControlsInFlow: props.standalone,
    theme: {
      axis: resolveCssColor("--muted-foreground", "#888888"),
      border: resolveCssColor("--border", "#e5e5e5"),
      splitLine: resolveCssColor("--border", "#e5e5e5"),
      surface: resolveCssColor("--background", "#ffffff"),
      popover: resolveCssColor("--popover", "#ffffff"),
      popoverForeground: resolveCssColor("--popover-foreground", "#111111"),
    },
    labels: {
      open: t("codePulse.open"),
      close: t("codePulse.close"),
      high: t("codePulse.high"),
      low: t("codePulse.low"),
      netChange: t("codePulse.netChange"),
      lastChurn: t("codePulse.lastChurn"),
      ohlcHint: t("codePulse.ohlcHint"),
      markersLabel: t("codePulse.markers.label"),
      markerKind: markerKindLabel,
      markerBadge,
      formatTime: formatTimeWithSeconds,
    },
    seriesTitle,
    seriesColors: SERIES_COLORS,
  });
  lastAxisDomain = {
    min: option.xAxis.min,
    max: option.xAxis.max,
  };
  return option as EChartsCoreOption;
});

function toFiniteNumber(value: unknown): number | undefined {
  if (value === null || value === undefined || value === "") {
    return undefined;
  }
  const num = Number(value);
  return Number.isFinite(num) ? num : undefined;
}

const BROWSE_SYNC_INTERVAL_MS = 60;

function clearBrowseSyncTimer() {
  if (browseSyncTimer !== null) {
    clearTimeout(browseSyncTimer);
    browseSyncTimer = null;
  }
  pendingBrowseEndMs = null;
}

/**
 * 平移时 ECharts 内部视口立即移动；这里以 60ms 节流把历史窗口终点写入响应式 ref，
 * 让窗口内事件标记与 split 活跃 worktree 跟随更新，同时 option 的 startValue/endValue
 * 始终对齐当前视口，不会因重建 option 而跳回最新。
 */
function onDataZoom(payload: unknown) {
  markerDetail.value = null;
  const raw = (payload ?? {}) as Record<string, unknown>,
    batch = Array.isArray(raw.batch)
      ? (raw.batch[0] as Record<string, unknown> | undefined)
      : undefined,
    entry = batch ?? raw,
    endValue = toFiniteNumber(entry.endValue),
    endPercent = toFiniteNumber(entry.end);
  let nextEndMs: number | undefined = endValue;
  if (nextEndMs === undefined && endPercent !== undefined) {
    nextEndMs = lastAxisDomain.min + (endPercent / 100) * (lastAxisDomain.max - lastAxisDomain.min);
  }
  if (nextEndMs === undefined) {
    return;
  }
  const next = applyPanToViewport(
    { spanMs: spanMs.value, endMs: browsingEndMs.value },
    nextEndMs,
    latestPulseTimestamp(
      snapshot.value?.series ?? [],
      snapshot.value?.markers ?? [],
      snapshot.value?.updatedAtMs ?? Date.now(),
    ),
  );
  pendingBrowseEndMs = next.endMs;
  if (browseSyncTimer === null) {
    browseSyncTimer = setTimeout(() => {
      browseSyncTimer = null;
      const committedEnd = pendingBrowseEndMs;
      pendingBrowseEndMs = null;
      browsingEndMs.value = committedEnd;
      followingLatest.value = committedEnd === null;
    }, BROWSE_SYNC_INTERVAL_MS);
  }
}

function selectSpanPreset(nextSpanMs: number) {
  markerDetail.value = null;
  if (spanMs.value === nextSpanMs) {
    return;
  }
  const currentEnd = browseSyncTimer !== null ? pendingBrowseEndMs : browsingEndMs.value;
  clearBrowseSyncTimer();
  const next = applySpanPreset({ spanMs: spanMs.value, endMs: currentEnd }, nextSpanMs);
  browsingEndMs.value = next.endMs;
  followingLatest.value = next.endMs === null;
  spanMs.value = next.spanMs;
}

function backToLatest() {
  markerDetail.value = null;
  clearBrowseSyncTimer();
  browsingEndMs.value = null;
  followingLatest.value = true;
}

/** 周期心跳内容未变时保留原对象，避免重置用户正在查看的缩放区间。 */
function sameChartContent(a: CodePulseSnapshot, b: CodePulseSnapshot): boolean {
  return (
    a.netLines === b.netLines &&
    a.sessionAdded === b.sessionAdded &&
    a.series.length === b.series.length &&
    a.markers.length === b.markers.length &&
    a.markers[a.markers.length - 1]?.id === b.markers[b.markers.length - 1]?.id &&
    a.series.every((series, index) => {
      const other = b.series[index],
        lastA = series.candles[series.candles.length - 1],
        lastB = other?.candles[other.candles.length - 1];
      return (
        !!other &&
        series.id === other.id &&
        series.label === other.label &&
        series.netLines === other.netLines &&
        series.candles.length === other.candles.length &&
        lastA?.timestampMs === lastB?.timestampMs
      );
    })
  );
}

async function openFloatingWindow() {
  try {
    await cmd("open_code_pulse_window", { projectId: props.project.id });
  } catch (error) {
    errorMessage.value = String(error instanceof Error ? error.message : error);
  }
}

function onTopbarPointerDown(event: PointerEvent) {
  if (!props.standalone) {
    return;
  }
  stopWindowDrag?.();
  const win = getCurrentWindow();
  stopWindowDrag = startWindowDrag(
    event,
    {
      outerPosition: () => win.outerPosition(),
      scaleFactor: () => win.scaleFactor(),
      setPosition: (x, y) => win.setPosition(new LogicalPosition(x, y)),
    },
    window,
  );
}

async function toggleAlwaysOnTop() {
  try {
    const win = getCurrentWindow(),
      next = !alwaysOnTop.value;
    await win.setAlwaysOnTop(next);
    alwaysOnTop.value = next;
  } catch {
    // 部分 Linux 窗口管理器不支持置顶
  }
}

function startResize(event: PointerEvent) {
  if (!props.standalone) {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  cleanupResize?.();

  // 必须在任何 await 之前同步取出 currentTarget / pointerId / 坐标：await 后事件对象会被回收。
  const handle = event.currentTarget as HTMLElement | null,
    pointerId = event.pointerId,
    startX = event.screenX,
    startY = event.screenY,
    win = getCurrentWindow();
  try {
    handle?.setPointerCapture?.(pointerId);
  } catch {
    // 指针已释放或不支持捕获时仍可依赖 window 级监听
  }

  let finished = false,
    sizeReady = false,
    startWidth = 0,
    startHeight = 0;
  const onMove = (move: PointerEvent) => {
    if (finished || !sizeReady) {
      return;
    }
    const width = Math.max(MIN_WINDOW_WIDTH, Math.round(startWidth + move.screenX - startX)),
      height = Math.max(MIN_WINDOW_HEIGHT, Math.round(startHeight + move.screenY - startY));
    void win.setSize(new LogicalSize(width, height));
  };
  const onEnd = () => {
    if (finished) {
      return;
    }
    finished = true;
    sizeReady = false;
    resizing.value = false;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onEnd);
    window.removeEventListener("pointercancel", onEnd);
    window.removeEventListener("blur", onEnd);
    try {
      if (handle?.hasPointerCapture?.(pointerId) !== false) {
        handle?.releasePointerCapture?.(pointerId);
      }
    } catch {
      // 浏览器/原生层已提前释放捕获时静默收尾
    }
    if (cleanupResize === onEnd) {
      cleanupResize = null;
    }
  };
  cleanupResize = onEnd;
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onEnd);
  window.addEventListener("pointercancel", onEnd);
  window.addEventListener("blur", onEnd);

  void (async () => {
    try {
      const factor = await win.scaleFactor(),
        size = await win.innerSize();
      if (finished) {
        return;
      }
      startWidth = size.width / factor;
      startHeight = size.height / factor;
      sizeReady = true;
      resizing.value = true;
    } catch {
      onEnd();
    }
  })();
}

onMounted(async () => {
  if (props.standalone) {
    updateToolbarWidth();
    if (typeof ResizeObserver !== "undefined" && toolbarRef.value) {
      toolbarResizeObserver = new ResizeObserver(() => updateToolbarWidth());
      toolbarResizeObserver.observe(toolbarRef.value);
    }
    try {
      alwaysOnTop.value = await getCurrentWindow().isAlwaysOnTop();
    } catch {
      // 保持默认置顶状态
    }
  }
});

onBeforeUnmount(() => {
  clearBrowseSyncTimer();
  cleanupResize?.();
  stopWindowDrag?.();
  toolbarResizeObserver?.disconnect();
  toolbarResizeObserver = null;
});
</script>

<template>
  <section
    :class="
      standalone
        ? 'code-pulse-shell group relative flex h-full flex-col overflow-hidden border border-border/80 bg-background select-none'
        : compact
          ? 'overflow-hidden rounded-xl border bg-card text-card-foreground shadow-sm'
          : 'overflow-hidden rounded-2xl border bg-card text-card-foreground shadow-sm'
    "
  >
    <div
      v-if="standalone"
      class="code-pulse-topbar absolute inset-x-0 top-0 z-20 h-9 cursor-move"
      :title="t('codePulse.dragWindow')"
      @pointerdown="onTopbarPointerDown"
      @dblclick.stop.prevent
    >
      <header
        ref="toolbarRef"
        class="code-pulse-toolbar pointer-events-none flex items-center justify-between bg-gradient-to-b from-background/95 via-background/85 to-background/70 opacity-0 backdrop-blur-md transition-opacity duration-150"
        :class="compactToolbar ? 'min-h-9 flex-wrap gap-x-2 gap-y-0.5 py-1' : 'h-9 gap-2'"
        :style="{
          paddingLeft: `${TITLEBAR_EDGE_INSET_PX}px`,
          paddingRight: `${compactToolbar ? CODE_PULSE_COMPACT_RIGHT_INSET_PX : TITLEBAR_EDGE_INSET_PX}px`,
        }"
      >
        <div
          data-tauri-drag-region="false"
          class="app-no-drag inline-flex shrink-0 rounded-lg bg-muted p-0.5"
        >
          <template v-if="!compactToolbar">
            <button
              type="button"
              class="rounded-md px-2 py-0.5 text-[11px] transition-colors"
              :class="
                mode === 'merged' ? 'bg-background font-medium shadow-sm' : 'text-muted-foreground'
              "
              :aria-pressed="mode === 'merged'"
              @click="mode = 'merged'"
            >
              {{ t("codePulse.modeMerged") }}
            </button>
            <button
              type="button"
              class="rounded-md px-2 py-0.5 text-[11px] transition-colors"
              :class="
                mode === 'split' ? 'bg-background font-medium shadow-sm' : 'text-muted-foreground'
              "
              :aria-pressed="mode === 'split'"
              @click="mode = 'split'"
            >
              {{ t("codePulse.modeSplit") }}
            </button>
          </template>
          <button
            v-else
            type="button"
            class="flex size-6 items-center justify-center rounded-md bg-background text-foreground shadow-sm transition-colors"
            data-testid="code-pulse-compact-mode"
            :title="compactModeTitle"
            :aria-label="compactModeTitle"
            @click="cyclePulseMode"
          >
            <Layers2 v-if="mode === 'merged'" class="size-3.5" />
            <GitBranch v-else class="size-3.5" />
          </button>
        </div>
        <div
          data-tauri-drag-region="false"
          class="app-no-drag ml-auto flex shrink-0 items-center"
          :class="compactToolbar ? 'gap-0' : 'gap-0.5'"
        >
          <Button
            variant="ghost"
            :size="compactToolbar ? 'icon-xs' : 'icon-sm'"
            :class="
              enabled
                ? 'text-emerald-600 hover:text-emerald-600 dark:text-emerald-400'
                : 'text-muted-foreground'
            "
            :title="enabled ? t('codePulse.stopWatching') : t('codePulse.start')"
            :aria-label="enabled ? t('codePulse.stopWatching') : t('codePulse.start')"
            :aria-pressed="enabled"
            data-testid="code-pulse-standalone-toggle"
            @click="toggleMonitoring"
          >
            <Square v-if="enabled" class="size-3" />
            <Play v-else class="size-3.5" />
          </Button>
          <Button
            variant="ghost"
            :size="compactToolbar ? 'icon-xs' : 'icon-sm'"
            :class="alwaysOnTop ? 'text-primary hover:text-primary' : 'text-muted-foreground'"
            :title="t('codePulse.alwaysOnTop')"
            :aria-label="t('codePulse.alwaysOnTop')"
            :aria-pressed="alwaysOnTop"
            @click="toggleAlwaysOnTop"
          >
            <Pin v-if="alwaysOnTop" class="size-3.5" />
            <PinOff v-else class="size-3.5" />
          </Button>
          <Button
            variant="ghost"
            :size="compactToolbar ? 'icon-xs' : 'icon-sm'"
            class="hover:bg-destructive/10 hover:text-destructive"
            :title="t('common.close')"
            :aria-label="t('common.close')"
            @click="getCurrentWindow().close()"
          >
            <X class="size-4" />
          </Button>
        </div>
      </header>
      <span
        v-if="!compactToolbar"
        class="code-pulse-drag-handle pointer-events-none absolute left-1/2 top-1/2 h-1 w-8 -translate-x-1/2 -translate-y-1/2 rounded-full bg-muted-foreground/40 opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-within:opacity-100"
        aria-hidden="true"
      />
    </div>

    <header v-if="!standalone" class="flex flex-wrap items-center gap-2 border-b px-2.5 py-2">
      <div class="flex min-w-0 items-center gap-2">
        <span
          class="relative flex shrink-0 items-center justify-center rounded-lg bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
          :class="compact ? 'size-6' : 'size-7'"
        >
          <Activity :class="compact ? 'size-3.5' : 'size-4'" />
          <span
            v-if="enabled"
            class="absolute -top-0.5 -right-0.5 size-1.5 rounded-full bg-emerald-500"
          />
        </span>
        <h2 class="truncate font-semibold" :class="compact ? 'text-xs' : 'text-sm'">
          {{ t("codePulse.title") }}
        </h2>
      </div>

      <div class="ml-auto flex items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon-sm"
          :class="compact ? 'size-6' : 'size-8'"
          :title="enabled ? t('codePulse.stopWatching') : t('codePulse.start')"
          :aria-label="enabled ? t('codePulse.stopWatching') : t('codePulse.start')"
          :aria-pressed="enabled"
          :disabled="loading"
          @click="toggleMonitoring"
        >
          <Square v-if="enabled" class="size-3" />
          <Play v-else class="size-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          :class="compact ? 'size-6' : 'size-8'"
          :title="t('codePulse.openWindow')"
          :aria-label="t('codePulse.openWindow')"
          @click="openFloatingWindow"
        >
          <PictureInPicture2 :class="compact ? 'size-3.5' : 'size-4'" />
        </Button>
      </div>
    </header>

    <div
      class="flex min-h-0 flex-1 flex-col"
      :class="standalone ? 'code-pulse-body gap-1' : compact ? 'gap-2 p-2' : 'gap-2 p-3'"
    >
      <div
        v-if="errorMessage"
        class="rounded-lg bg-destructive/10 px-2.5 py-1.5 text-xs text-destructive"
      >
        {{ errorMessage }}
      </div>

      <template v-if="enabled && snapshot">
        <div v-if="!standalone" class="flex shrink-0 items-center justify-between gap-2">
          <div class="inline-flex rounded-lg bg-muted p-0.5">
            <button
              type="button"
              class="flex items-center gap-1 rounded-md transition-colors"
              :class="[
                compact ? 'px-2 py-0.5 text-[11px]' : 'px-2.5 py-1 text-xs',
                mode === 'merged' ? 'bg-background font-medium shadow-sm' : 'text-muted-foreground',
              ]"
              :aria-pressed="mode === 'merged'"
              @click="mode = 'merged'"
            >
              <Layers2 v-if="!compact" class="size-3" />
              {{ t("codePulse.modeMerged") }}
            </button>
            <button
              type="button"
              class="flex items-center gap-1 rounded-md transition-colors"
              :class="[
                compact ? 'px-2 py-0.5 text-[11px]' : 'px-2.5 py-1 text-xs',
                mode === 'split' ? 'bg-background font-medium shadow-sm' : 'text-muted-foreground',
              ]"
              :aria-pressed="mode === 'split'"
              @click="mode = 'split'"
            >
              <GitBranch v-if="!compact" class="size-3" />
              {{ t("codePulse.modeSplit") }}
            </button>
          </div>
          <span v-if="!compact" class="text-[11px] text-muted-foreground tabular-nums">
            +{{ snapshot.sessionAdded.toLocaleString() }} / −{{
              snapshot.sessionRemoved.toLocaleString()
            }}
          </span>
        </div>

        <div
          ref="chartWrapRef"
          class="relative flex flex-col border bg-background/60"
          :class="[
            standalone ? 'code-pulse-chart' : 'rounded-xl',
            compact
              ? mode === 'split'
                ? 'h-32 flex-none'
                : 'h-28 flex-none'
              : standalone
                ? 'min-h-0 flex-1'
                : 'h-64 flex-none',
          ]"
        >
          <template v-if="displayedSeries.length">
            <div class="min-h-0 flex-1">
              <EChart :option="chartOption" @datazoom="onDataZoom" @chart-click="onChartClick" />
            </div>
            <div
              data-testid="code-pulse-span-controls"
              class="code-pulse-span-controls app-no-drag flex shrink-0 flex-wrap items-center justify-end"
              :class="
                standalone
                  ? 'gap-1 border-t border-border/40 bg-background/85 px-2 py-1 pr-6'
                  : 'absolute right-2 top-1.5 z-10 gap-0.5 rounded-md border border-border/60 bg-background/90 p-0.5 backdrop-blur-sm'
              "
            >
              <button
                v-if="!followingLatest"
                type="button"
                data-testid="code-pulse-back-to-latest"
                class="rounded px-1.5 py-0.5 font-medium text-primary transition-colors hover:bg-muted"
                :class="compact ? 'text-[9px]' : 'text-[10px]'"
                @click="backToLatest"
              >
                {{ t("codePulse.backToLatest") }}
              </button>
              <button
                v-for="preset in WINDOW_SPAN_PRESETS_MS"
                :key="preset"
                type="button"
                data-testid="code-pulse-span-preset"
                :aria-pressed="spanMs === preset"
                :title="spanPresetLabel(preset)"
                class="rounded tabular-nums transition-colors"
                :class="[
                  compact ? 'px-1 py-0.5 text-[9px]' : 'px-1.5 py-0.5 text-[10px]',
                  spanMs === preset
                    ? 'bg-muted font-semibold text-foreground shadow-sm'
                    : 'text-muted-foreground hover:text-foreground',
                ]"
                @click="selectSpanPreset(preset)"
              >
                {{ spanPresetLabel(preset) }}
              </button>
            </div>
            <div
              v-if="mode === 'split'"
              class="flex shrink-0 flex-wrap items-center gap-x-2.5 gap-y-1 px-2 pb-1.5 text-[10px] text-muted-foreground"
            >
              <span
                v-for="(series, index) in displayedSeries"
                :key="series.id"
                class="inline-flex min-w-0 max-w-full items-center gap-1"
                :title="seriesTitle(series)"
              >
                <span
                  class="size-1.5 shrink-0 rounded-full"
                  :style="{ backgroundColor: SERIES_COLORS[index % SERIES_COLORS.length] }"
                />
                <span class="max-w-40 truncate">{{ seriesTitle(series) }}</span>
              </span>
            </div>
          </template>
          <div
            v-else
            class="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 p-3 text-center text-muted-foreground"
          >
            <GitBranch class="size-5 opacity-60" />
            <p class="text-xs font-medium text-foreground">
              {{ t("codePulse.noActiveWorktrees") }}
            </p>
            <p v-if="!compact" class="max-w-md text-[11px] leading-relaxed">
              {{ t("codePulse.noActiveWorktreesHint") }}
            </p>
            <Button size="sm" variant="outline" @click="mode = 'merged'">
              {{ t("codePulse.switchToMerged") }}
            </Button>
          </div>
          <div
            v-if="markerDetail"
            class="app-no-drag absolute z-30 flex max-h-56 w-72 max-w-[calc(100%-16px)] flex-col rounded-lg border border-border bg-popover text-popover-foreground shadow-xl"
            :style="markerDetailStyle"
            data-tauri-drag-region="false"
            data-testid="code-pulse-marker-popover"
            @pointerdown.stop
            @click.stop
          >
            <div
              class="flex shrink-0 items-center justify-between gap-2 border-b border-border/60 px-2.5 py-1 text-[11px] font-medium"
            >
              <span>{{ markerDetailHeader }}</span>
              <button
                type="button"
                class="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                :aria-label="t('common.close')"
                @click="markerDetail = null"
              >
                <X class="size-3" />
              </button>
            </div>
            <div class="min-h-0 overflow-y-auto px-2.5 py-2">
              <div v-for="entry in markerDetailEntries" :key="entry.id" class="mb-1.5 last:mb-0">
                <div
                  v-if="markerDetail.markers.length > 1"
                  class="text-[10px] text-muted-foreground"
                >
                  {{ markerKindLabel(entry.kind) }}
                </div>
                <p
                  class="m-0 text-xs leading-relaxed text-foreground"
                  :style="{
                    whiteSpace: 'pre-wrap',
                    overflowWrap: 'anywhere',
                    wordBreak: 'break-word',
                  }"
                >
                  {{ entry.message }}
                </p>
              </div>
            </div>
          </div>

          <div
            v-if="!compact && availableMarkerKinds.length"
            class="flex shrink-0 flex-nowrap items-center gap-1.5 overflow-x-auto border-t border-border/50 px-2 py-1 text-[10px] text-muted-foreground"
          >
            <Milestone class="size-3 shrink-0" />
            <button
              v-for="kind in availableMarkerKinds"
              :key="kind"
              type="button"
              class="inline-flex shrink-0 items-center gap-1 rounded px-1 py-0.5 transition-opacity hover:bg-muted"
              :class="hiddenMarkerKinds.includes(kind) ? 'opacity-40' : 'opacity-100'"
              :aria-pressed="!hiddenMarkerKinds.includes(kind)"
              @click="toggleMarkerKind(kind)"
            >
              <span
                class="size-1.5 rounded-full"
                :style="{ backgroundColor: MARKER_COLORS[kind] }"
              />
              {{ markerKindLabel(kind) }}
            </button>
          </div>
        </div>
      </template>

      <div
        v-else
        class="flex flex-1 flex-col items-center justify-center gap-2 rounded-xl border border-dashed"
        :class="compact ? 'min-h-[120px]' : standalone ? 'min-h-0' : 'min-h-[240px]'"
      >
        <Button size="sm" :disabled="loading" @click="toggleMonitoring">
          <Play class="size-3.5" />
          {{ loading ? t("codePulse.starting") : t("codePulse.start") }}
        </Button>
      </div>
    </div>

    <button
      v-if="standalone"
      type="button"
      class="app-no-drag absolute right-0 bottom-0 z-20 size-5 touch-none cursor-nwse-resize text-muted-foreground/60 hover:text-primary"
      :aria-label="t('codePulse.resizeWindow')"
      :title="t('codePulse.resizeWindow')"
      @pointerdown="startResize"
    >
      <svg viewBox="0 0 20 20" class="size-full" aria-hidden="true">
        <path d="M18 10v8h-8M18 16v2h-2" fill="none" stroke="currentColor" stroke-width="1.5" />
      </svg>
    </button>
  </section>
</template>
