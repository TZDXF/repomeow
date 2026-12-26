<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import type { UnlistenFn } from "@tauri-apps/api/event";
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
import { nanoid } from "nanoid";
import EChart from "@/components/common/EChart.vue";
import { Button } from "@/components/ui/button";
import { useChartTheme } from "@/composables/useChartTheme";
import {
  MARKER_COLORS,
  buildMarkerPoints,
  signedLines,
  toCandlestickValues,
} from "@/lib/code-pulse";
import { formatTimeWithSeconds } from "@/lib/format";
import { isMacOS } from "@/lib/platform";
import { macosCodePulseLeadInsetPx } from "@/lib/titlebar";
import { cmd, onListen } from "@/lib/tauri";
import { useSettingsStore } from "@/stores/settings";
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
  settings = useSettingsStore(),
  macOS = isMacOS(),
  UP_COLOR = "#10b981",
  DOWN_COLOR = "#f43f5e",
  LINE_COLOR = "#6366f1",
  MIN_WINDOW_WIDTH = 280,
  MIN_WINDOW_HEIGHT = 180,
  SERIES_COLORS = [
    "#10b981",
    "#6366f1",
    "#f59e0b",
    "#ec4899",
    "#06b6d4",
    "#8b5cf6",
    "#ef4444",
    "#84cc16",
  ];

const enabled = ref(props.standalone),
  snapshot = ref<CodePulseSnapshot | null>(null),
  loading = ref(false),
  errorMessage = ref(""),
  mode = ref<PulseMode>("merged"),
  hiddenMarkerKinds = ref<CodePulseMarkerKind[]>([]),
  alwaysOnTop = ref(true),
  resizing = ref(false);

let subscribed = false,
  subscriberId = `${getCurrentWindow().label}:${nanoid()}`,
  subscriptionGeneration = 0,
  disposed = false,
  unlistenPromise: Promise<UnlistenFn> | undefined;

/** 合并时仅合计序列；分 worktree 时全部工作区平铺展示，不做筛选。 */
const displayedSeries = computed<CodePulseSeries[]>(() => {
  const all = snapshot.value?.series ?? [];
  if (!all.length) {
    return [];
  }
  if (mode.value === "merged") {
    return all.slice(0, 1);
  }
  const worktrees = all.filter((series) => series.id !== "all");
  return worktrees.length ? worktrees : all.slice(0, 1);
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

function abbrev(value: number): string {
  const rounded = Math.round(value),
    abs = Math.abs(rounded);
  if (abs >= 1_000) {
    return `${Math.round(rounded / 1000)}k`;
  }
  return String(rounded);
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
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
  hiddenMarkerKinds.value = hiddenMarkerKinds.value.includes(kind)
    ? hiddenMarkerKinds.value.filter((item) => item !== kind)
    : [...hiddenMarkerKinds.value, kind];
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

function tooltipMarker(data: unknown): CodePulseMarker | undefined {
  if (data && typeof data === "object" && "marker" in data) {
    return (data as { marker?: CodePulseMarker }).marker;
  }
  return undefined;
}

function markersTooltipHtml(
  markers: CodePulseMarker[],
  borderColor: string,
  muted: string,
): string {
  if (!markers.length) {
    return "";
  }
  const rows = markers
    .map((marker) => {
      const branch = marker.branch
        ? ` <span style="color:${muted};font-size:10px">@${escapeHtml(marker.branch)}</span>`
        : "";
      return `<div style="margin:2px 0;line-height:1.35;overflow-wrap:anywhere"><span style="color:${MARKER_COLORS[marker.kind]}">●</span> <b>${escapeHtml(markerKindLabel(marker.kind))}</b> · ${escapeHtml(marker.detail)}${branch} <span style="color:${muted};font-size:10px">${formatTimeWithSeconds(marker.timestampMs)}</span></div>`;
    })
    .join("");
  return `<div style="margin-top:4px;padding-top:3px;border-top:1px solid ${borderColor}">${rows}</div>`;
}

function makeChartOption(
  list: CodePulseSeries[],
  markers: CodePulseMarker[],
  isSplit: boolean,
  isCompact: boolean,
): EChartsCoreOption {
  void themeStamp.value;
  const axisColor = resolveCssColor("--muted-foreground", "#888888"),
    borderColor = resolveCssColor("--border", "#e5e5e5"),
    mergedCandles = list[0]?.candles ?? [],
    mergedBaseline = mergedCandles[0]?.close ?? 0,
    surfaceColor = resolveCssColor("--background", "#ffffff"),
    markerPoints = buildMarkerPoints(list, markers, isSplit).map((point) => ({
      ...point,
      itemStyle: { ...point.itemStyle, borderColor: surfaceColor },
    })),
    markerBadges: Record<CodePulseMarkerKind, string> = {
      commit: markerBadge("commit"),
      branch: markerBadge("branch"),
      merge: markerBadge("merge"),
      pull: markerBadge("pull"),
      rebase: markerBadge("rebase"),
      reset: markerBadge("reset"),
      tag: markerBadge("tag"),
      worktree_add: markerBadge("worktree_add"),
      worktree_remove: markerBadge("worktree_remove"),
      surge: markerBadge("surge"),
    },
    visibleCandles = 80,
    maxPoints = isSplit ? Math.max(...list.map((s) => s.candles.length), 1) : mergedCandles.length,
    startPercent = maxPoints > visibleCandles ? (1 - visibleCandles / maxPoints) * 100 : 0;

  return {
    animationDuration: 180,
    grid: {
      left: 6,
      right: 10,
      top: isCompact ? 8 : 14,
      bottom: isCompact ? 4 : 22,
      containLabel: true,
    },
    tooltip: {
      trigger: "axis",
      // 原生窗口外的内容无法绘制，限制在图表可视区内避免被窗口边缘裁掉。
      confine: true,
      // 允许移入 tooltip 滚动查看超出最大高度的长 worktree 列表。
      enterable: true,
      extraCssText:
        "max-width:calc(100vw - 32px);max-height:calc(100% - 8px);overflow:auto;box-sizing:border-box",
      axisPointer: { type: isSplit ? "line" : "cross", label: { show: false } },
      backgroundColor: resolveCssColor("--popover", "#ffffff"),
      borderColor,
      textStyle: {
        color: resolveCssColor("--popover-foreground", "#111111"),
        fontSize: isCompact ? 11 : 12,
      },
      formatter: (params: unknown) => {
        interface TooltipItem {
          seriesName?: string;
          marker?: string;
          dataIndex?: number;
          value?: unknown;
          data?: unknown;
        }
        const items = (Array.isArray(params) ? params : [params]) as TooltipItem[],
          uniqueMarkers = [
            ...new Map(
              items
                .map((item) => tooltipMarker(item.data))
                .filter((marker): marker is CodePulseMarker => !!marker)
                .map((marker) => [marker.id, marker] as const),
            ).values(),
          ],
          normalItems = items.filter((item) => !tooltipMarker(item.data)),
          markerHtml = markersTooltipHtml(uniqueMarkers, borderColor, axisColor);
        if (isSplit) {
          const firstValue = normalItems[0]?.value,
            ts = Array.isArray(firstValue)
              ? Number(firstValue[0])
              : (uniqueMarkers[0]?.timestampMs ?? 0),
            rows = normalItems
              .map((item) => {
                const value = Array.isArray(item.value) ? Number(item.value[1]) : 0;
                return `<div style="display:flex;align-items:baseline;justify-content:space-between;gap:10px"><span style="min-width:0;overflow-wrap:anywhere">${item.marker ?? ""}${escapeHtml(item.seriesName ?? "")}</span><b style="flex-shrink:0">${signedLines(value)}</b></div>`;
              })
              .join("");
          if (!rows && !markerHtml) {
            return "";
          }
          return `<div style="font-weight:600;margin-bottom:3px">${formatTimeWithSeconds(ts)}</div>${rows}${markerHtml}`;
        }
        const candleItem = normalItems.find((item) => typeof item.dataIndex === "number"),
          index = candleItem?.dataIndex ?? -1,
          c = mergedCandles[index];
        if (!c && !markerHtml) {
          return "";
        }
        const candleDelta = c ? c.close - c.open : 0;
        let deltaColor: string | undefined;
        if (candleDelta > 0) {
          deltaColor = UP_COLOR;
        } else if (candleDelta < 0) {
          deltaColor = DOWN_COLOR;
        }
        const candleHtml = c
          ? [
              `<div style="font-weight:600">${formatTimeWithSeconds(c.timestampMs)}</div>`,
              `<div>${t("codePulse.netChange")}: <b${deltaColor ? ` style="color:${deltaColor}"` : ""}>${signedLines(candleDelta)}</b></div>`,
            ].join("")
          : `<div style="font-weight:600">${formatTimeWithSeconds(uniqueMarkers[0]?.timestampMs ?? 0)}</div>`;
        return `${candleHtml}${markerHtml}`;
      },
    },
    xAxis: {
      type: "time",
      axisTick: { show: false },
      axisLine: { lineStyle: { color: borderColor } },
      axisLabel: { color: axisColor, hideOverlap: true },
    },
    yAxis: {
      type: "value",
      scale: true,
      minInterval: 1,
      axisLabel: {
        color: axisColor,
        formatter: (v: number) => `${v > 0 ? "+" : ""}${abbrev(v)}`,
      },
      splitLine: { lineStyle: { color: borderColor, type: "dashed" } },
    },
    dataZoom: isCompact
      ? [{ type: "inside", start: startPercent, end: 100 }]
      : [
          { type: "inside", start: startPercent, end: 100 },
          {
            type: "slider",
            start: startPercent,
            end: 100,
            height: 10,
            bottom: 2,
            borderColor: "transparent",
            backgroundColor: "transparent",
            fillerColor: "rgba(99,102,241,0.16)",
            handleStyle: { color: LINE_COLOR },
            moveHandleStyle: { color: LINE_COLOR },
            dataBackground: { lineStyle: { color: axisColor }, areaStyle: { opacity: 0 } },
            textStyle: { color: "transparent" },
          },
        ],
    series: [
      ...(isSplit
        ? list.map((series, index) => {
            const color = SERIES_COLORS[index % SERIES_COLORS.length],
              candles = series.candles,
              baseline = candles[0]?.close ?? 0;
            return {
              name: seriesTitle(series),
              type: "line",
              data: candles.map((c) => [c.timestampMs, c.close - baseline]),
              showSymbol: false,
              symbolSize: 5,
              lineStyle: { color, width: isCompact ? 1.4 : 1.8 },
              itemStyle: { color },
              sampling: "lttb",
              emphasis: { focus: "series" },
            };
          })
        : [
            {
              type: "candlestick",
              data: toCandlestickValues(mergedCandles),
              barMaxWidth: 14,
              itemStyle: {
                color: UP_COLOR,
                color0: DOWN_COLOR,
                borderColor: UP_COLOR,
                borderColor0: DOWN_COLOR,
              },
            },
            {
              type: "line",
              data: mergedCandles.map((c) => [c.timestampMs, c.close - mergedBaseline]),
              showSymbol: false,
              lineStyle: { color: LINE_COLOR, width: 1.2, opacity: 0.65 },
              itemStyle: { color: LINE_COLOR },
              sampling: "lttb",
              emphasis: { disabled: true },
            },
          ]),
      {
        name: t("codePulse.markers.label"),
        type: "scatter",
        data: markerPoints,
        symbolSize: isCompact ? 10 : 17,
        label: {
          show: !isCompact,
          formatter: (params: { data?: { marker?: CodePulseMarker } }) =>
            params.data?.marker ? markerBadges[params.data.marker.kind] : "",
          color: "#ffffff",
          fontSize: 9,
          fontWeight: 700,
          lineHeight: 11,
        },
        emphasis: { focus: "none", scale: 1.2 },
        z: 12,
      },
    ],
  };
}

const chartOption = computed(() =>
  makeChartOption(
    displayedSeries.value,
    visibleMarkers.value,
    mode.value === "split",
    props.compact,
  ),
);

function seriesTitle(series: CodePulseSeries): string {
  return series.id === "all" ? t("codePulse.modeMerged") : series.branch || series.label;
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

async function unsubscribeBackend() {
  try {
    await cmd("unsubscribe_code_pulse", {
      projectId: props.project.id,
      subscriber: subscriberId,
    });
  } catch {
    // 窗口关闭或后端会话已回收时忽略
  }
}

async function startMonitoring() {
  const generation = ++subscriptionGeneration;
  loading.value = true;
  errorMessage.value = "";
  try {
    const next = await cmd<CodePulseSnapshot>("subscribe_code_pulse", {
      projectId: props.project.id,
      subscriber: subscriberId,
    });
    if (disposed || generation !== subscriptionGeneration) {
      await unsubscribeBackend();
      return;
    }
    snapshot.value = next;
    subscribed = true;
  } catch (error) {
    if (generation === subscriptionGeneration) {
      errorMessage.value = String(error instanceof Error ? error.message : error);
      enabled.value = false;
    }
  } finally {
    if (generation === subscriptionGeneration) {
      loading.value = false;
    }
  }
}

async function toggleMonitoring() {
  enabled.value = !enabled.value;
  if (enabled.value) {
    await startMonitoring();
    return;
  }
  subscriptionGeneration++;
  subscribed = false;
  loading.value = false;
  await unsubscribeBackend();
}

function onWindowFocus() {
  // 已存在的悬浮窗再次从卡片打开并聚焦时，若此前监听失败则自动恢复。
  if (props.standalone && !enabled.value && !loading.value) {
    void startMonitoring();
  }
}

async function openFloatingWindow() {
  try {
    await cmd("open_code_pulse_window", { projectId: props.project.id });
  } catch (error) {
    errorMessage.value = String(error instanceof Error ? error.message : error);
  }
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

async function startResize(event: PointerEvent) {
  if (!props.standalone) {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  const win = getCurrentWindow(),
    factor = await win.scaleFactor(),
    size = await win.innerSize(),
    startWidth = size.width / factor,
    startHeight = size.height / factor,
    startX = event.screenX,
    startY = event.screenY;
  resizing.value = true;
  const target = event.currentTarget as HTMLElement;
  target.setPointerCapture?.(event.pointerId);
  const onMove = (move: PointerEvent) => {
    const width = Math.max(MIN_WINDOW_WIDTH, Math.round(startWidth + move.screenX - startX)),
      height = Math.max(MIN_WINDOW_HEIGHT, Math.round(startHeight + move.screenY - startY));
    void win.setSize(new LogicalSize(width, height));
  };
  const onEnd = () => {
    resizing.value = false;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onEnd);
    window.removeEventListener("pointercancel", onEnd);
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onEnd);
  window.addEventListener("pointercancel", onEnd);
}

onMounted(async () => {
  unlistenPromise = onListen<CodePulseSnapshot>("code-pulse://snapshot", (payload) => {
    if (disposed || payload.projectId !== props.project.id) {
      return;
    }
    if (snapshot.value && sameChartContent(snapshot.value, payload)) {
      return;
    }
    snapshot.value = payload;
  });
  // 打开悬浮窗立即开始监听，不等待窗口置顶状态查询。
  if (enabled.value) {
    void startMonitoring();
  }
  if (props.standalone) {
    window.addEventListener("focus", onWindowFocus);
    try {
      alwaysOnTop.value = await getCurrentWindow().isAlwaysOnTop();
    } catch {
      // 保持默认置顶状态
    }
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("focus", onWindowFocus);
  disposed = true;
  subscriptionGeneration++;
  if (subscribed || enabled.value) {
    void unsubscribeBackend();
  }
  void unlistenPromise?.then((unlisten) => unlisten());
});
</script>

<template>
  <section
    :class="
      standalone
        ? 'code-pulse-shell relative flex h-full flex-col overflow-hidden border border-border/80 bg-background select-none'
        : compact
          ? 'overflow-hidden rounded-xl border bg-card text-card-foreground shadow-sm'
          : 'overflow-hidden rounded-2xl border bg-card text-card-foreground shadow-sm'
    "
  >
    <div
      v-if="standalone"
      data-tauri-drag-region="deep"
      class="code-pulse-topbar app-drag-region absolute inset-x-0 top-0 z-20 h-9"
      :title="t('codePulse.dragWindow')"
      @dblclick.stop.prevent
    >
      <header
        class="code-pulse-toolbar pointer-events-none flex h-9 items-center justify-between gap-2 bg-gradient-to-b from-background/95 via-background/85 to-background/70 px-3 opacity-0 backdrop-blur-md transition-opacity duration-150"
        :style="
          macOS
            ? { paddingLeft: `${macosCodePulseLeadInsetPx(settings.uiZoomPercent)}px` }
            : undefined
        "
      >
        <div
          data-tauri-drag-region="false"
          class="app-no-drag inline-flex shrink-0 rounded-lg bg-muted p-0.5"
        >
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
        </div>
        <div data-tauri-drag-region="false" class="app-no-drag flex shrink-0 items-center gap-0.5">
          <Button
            variant="ghost"
            size="icon-sm"
            class="size-7"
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
            size="icon-sm"
            class="size-7 hover:bg-destructive/10 hover:text-destructive"
            :title="t('common.close')"
            :aria-label="t('common.close')"
            @click="getCurrentWindow().close()"
          >
            <X class="size-4" />
          </Button>
        </div>
      </header>
      <span
        class="code-pulse-drag-handle pointer-events-none absolute left-1/2 top-1/2 h-1 w-8 -translate-x-1/2 -translate-y-1/2 rounded-full bg-muted-foreground/40"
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

      <template v-if="snapshot">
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
          v-if="displayedSeries.length"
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
          <div class="min-h-0 flex-1">
            <EChart :option="chartOption" />
          </div>
          <div
            v-if="mode === 'split'"
            class="flex shrink-0 flex-nowrap items-center gap-2.5 overflow-x-auto px-2 pb-1.5 text-[10px] text-muted-foreground"
          >
            <span
              v-for="(series, index) in displayedSeries"
              :key="series.id"
              class="inline-flex shrink-0 items-center gap-1"
            >
              <span
                class="size-1.5 rounded-full"
                :style="{ backgroundColor: SERIES_COLORS[index % SERIES_COLORS.length] }"
              />
              {{ seriesTitle(series) }}
            </span>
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
