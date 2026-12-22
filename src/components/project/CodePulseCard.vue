<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useLocalStorage } from "@vueuse/core";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { EChartsCoreOption } from "echarts/core";
import {
  Activity,
  GitBranch,
  Layers2,
  PictureInPicture2,
  Pin,
  PinOff,
  Play,
  RefreshCw,
  Square,
  X,
} from "@lucide/vue";
import { nanoid } from "nanoid";
import EChart from "@/components/common/EChart.vue";
import { Button } from "@/components/ui/button";
import { useChartTheme } from "@/composables/useChartTheme";
import { signedLines, toCandlestickValues } from "@/lib/code-pulse";
import { formatTimeWithSeconds } from "@/lib/format";
import { cmd, onListen } from "@/lib/tauri";
import type { CodePulseSeries, CodePulseSnapshot, Project } from "@/types";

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
  savedEnabled = useLocalStorage<Record<string, boolean>>("repomeow.code-pulse-enabled", {}),
  UP_COLOR = "#10b981",
  DOWN_COLOR = "#f43f5e",
  LINE_COLOR = "#6366f1",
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

const enabled = ref(props.standalone || props.compact || !!savedEnabled.value[props.project.id]),
  snapshot = ref<CodePulseSnapshot | null>(null),
  loading = ref(false),
  errorMessage = ref(""),
  mode = ref<PulseMode>("merged"),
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
  const abs = Math.abs(value);
  if (abs >= 10_000) {
    return `${Math.round(value / 1000)}k`;
  }
  if (abs >= 1_000) {
    return `${(value / 1000).toFixed(1)}k`;
  }
  return String(value);
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function makeChartOption(
  list: CodePulseSeries[],
  isSplit: boolean,
  isCompact: boolean,
): EChartsCoreOption {
  void themeStamp.value;
  const axisColor = resolveCssColor("--muted-foreground", "#888888"),
    borderColor = resolveCssColor("--border", "#e5e5e5"),
    mergedCandles = list[0]?.candles ?? [],
    mergedBaseline = mergedCandles[0]?.close ?? 0,
    visibleCandles = 80,
    maxPoints = isSplit ? Math.max(...list.map((s) => s.candles.length), 1) : mergedCandles.length,
    startPercent = maxPoints > visibleCandles ? (1 - visibleCandles / maxPoints) * 100 : 0;

  return {
    animationDuration: 180,
    grid: {
      left: 6,
      right: 10,
      top: isCompact ? 8 : 12,
      bottom: isCompact ? 4 : 22,
      containLabel: true,
    },
    tooltip: {
      trigger: "axis",
      axisPointer: { type: isSplit ? "line" : "cross", label: { show: false } },
      backgroundColor: resolveCssColor("--popover", "#ffffff"),
      borderColor,
      textStyle: {
        color: resolveCssColor("--popover-foreground", "#111111"),
        fontSize: isCompact ? 11 : 12,
      },
      formatter: (params: unknown) => {
        const items = (Array.isArray(params) ? params : [params]) as {
          seriesName?: string;
          marker?: string;
          dataIndex?: number;
          value?: unknown;
        }[];
        if (isSplit) {
          const firstValue = items[0]?.value,
            ts = Array.isArray(firstValue) ? Number(firstValue[0]) : 0,
            rows = items
              .map((item) => {
                const value = Array.isArray(item.value) ? Number(item.value[1]) : 0;
                return `<div style="display:flex;align-items:center;justify-content:space-between;gap:12px"><span>${item.marker ?? ""}${escapeHtml(item.seriesName ?? "")}</span><b>${signedLines(value)}</b></div>`;
              })
              .join("");
          return `<div style="font-weight:600;margin-bottom:3px">${formatTimeWithSeconds(ts)}</div>${rows}`;
        }
        const index = typeof items[0]?.dataIndex === "number" ? items[0].dataIndex : -1,
          c = mergedCandles[index];
        if (!c) {
          return "";
        }
        return [
          `<div style="font-weight:600">${formatTimeWithSeconds(c.timestampMs)}</div>`,
          `<div>${t("codePulse.netChange")}: <b>${signedLines(c.close - mergedBaseline)}</b></div>`,
          `<div style="color:${UP_COLOR}">+${c.added.toLocaleString()}</div><div style="color:${DOWN_COLOR}">−${c.removed.toLocaleString()}</div>`,
        ].join("");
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
    series: isSplit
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
        ],
  };
}

const chartOption = computed(() =>
  makeChartOption(displayedSeries.value, mode.value === "split", props.compact),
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

function persistEnabled(value: boolean) {
  if (props.standalone) {
    return;
  }
  savedEnabled.value = { ...savedEnabled.value, [props.project.id]: value };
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
      persistEnabled(false);
    }
  } finally {
    if (generation === subscriptionGeneration) {
      loading.value = false;
    }
  }
}

async function toggleMonitoring() {
  enabled.value = !enabled.value;
  persistEnabled(enabled.value);
  if (enabled.value) {
    await startMonitoring();
    return;
  }
  subscriptionGeneration++;
  subscribed = false;
  loading.value = false;
  await unsubscribeBackend();
}

async function refreshNow() {
  if (!enabled.value || loading.value) {
    return;
  }
  loading.value = true;
  try {
    snapshot.value = await cmd<CodePulseSnapshot>("refresh_code_pulse", {
      projectId: props.project.id,
    });
  } catch (error) {
    errorMessage.value = String(error instanceof Error ? error.message : error);
  } finally {
    loading.value = false;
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

function onWindowPointerDown(event: PointerEvent) {
  if (!props.standalone || event.button !== 0 || resizing.value) {
    return;
  }
  const target = event.target as HTMLElement | null;
  if (target?.closest("button, input, select, a, [data-no-window-drag]")) {
    return;
  }
  void getCurrentWindow().startDragging();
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
    const width = Math.max(460, Math.round(startWidth + move.screenX - startX)),
      height = Math.max(340, Math.round(startHeight + move.screenY - startY));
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
  if (props.standalone) {
    try {
      alwaysOnTop.value = await getCurrentWindow().isAlwaysOnTop();
    } catch {
      // 保持默认置顶状态
    }
  }
  if (enabled.value) {
    void startMonitoring();
  }
});

onBeforeUnmount(() => {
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
    @pointerdown="onWindowPointerDown"
  >
    <header
      class="flex items-center gap-2 border-b"
      :class="[compact ? 'px-2.5 py-2' : 'px-3 py-2.5', standalone ? 'flex-nowrap' : 'flex-wrap']"
    >
      <div v-if="!standalone" class="flex min-w-0 items-center gap-2">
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
        <span
          v-if="snapshot"
          class="text-xs font-semibold tabular-nums"
          :class="
            snapshot.netLines > 0
              ? 'text-emerald-600 dark:text-emerald-400'
              : snapshot.netLines < 0
                ? 'text-rose-500'
                : 'text-muted-foreground'
          "
        >
          {{ signedLines(snapshot.netLines) }}
        </span>
      </div>

      <div v-else class="inline-flex rounded-lg bg-muted p-0.5">
        <button
          type="button"
          class="rounded-md px-2.5 py-1 text-xs transition-colors"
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
          class="rounded-md px-2.5 py-1 text-xs transition-colors"
          :class="
            mode === 'split' ? 'bg-background font-medium shadow-sm' : 'text-muted-foreground'
          "
          :aria-pressed="mode === 'split'"
          @click="mode = 'split'"
        >
          {{ t("codePulse.modeSplit") }}
        </button>
      </div>

      <div class="ml-auto flex items-center gap-0.5">
        <span
          v-if="standalone && snapshot"
          class="mr-1.5 text-xs font-semibold tabular-nums"
          :class="
            snapshot.netLines > 0
              ? 'text-emerald-600 dark:text-emerald-400'
              : snapshot.netLines < 0
                ? 'text-rose-500'
                : 'text-muted-foreground'
          "
        >
          {{ signedLines(snapshot.netLines) }}
        </span>
        <Button
          v-if="!standalone"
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
          v-if="!compact"
          variant="ghost"
          size="icon-sm"
          class="size-8"
          :disabled="!enabled || loading"
          :title="t('codePulse.refresh')"
          :aria-label="t('codePulse.refresh')"
          @click="refreshNow"
        >
          <RefreshCw class="size-3.5" :class="loading ? 'animate-spin' : ''" />
        </Button>
        <Button
          v-if="!standalone"
          variant="ghost"
          size="icon-sm"
          :class="compact ? 'size-6' : 'size-8'"
          :title="t('codePulse.openWindow')"
          :aria-label="t('codePulse.openWindow')"
          @click="openFloatingWindow"
        >
          <PictureInPicture2 :class="compact ? 'size-3.5' : 'size-4'" />
        </Button>
        <template v-if="standalone">
          <Button
            variant="ghost"
            size="icon-sm"
            class="size-8"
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
            class="size-8 hover:bg-destructive/10 hover:text-destructive"
            :title="t('common.close')"
            :aria-label="t('common.close')"
            @click="getCurrentWindow().close()"
          >
            <X class="size-4" />
          </Button>
        </template>
      </div>
    </header>

    <div class="flex min-h-0 flex-1 flex-col gap-2" :class="compact ? 'p-2' : 'p-3'">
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
          class="relative flex flex-col rounded-xl border bg-background/60"
          :class="
            compact
              ? mode === 'split'
                ? 'h-32 flex-none'
                : 'h-28 flex-none'
              : standalone
                ? 'min-h-[170px] flex-1'
                : 'h-64 flex-none'
          "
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
        </div>
      </template>

      <div
        v-else
        class="flex flex-1 flex-col items-center justify-center gap-2 rounded-xl border border-dashed"
        :class="compact ? 'min-h-[120px]' : 'min-h-[240px]'"
      >
        <Button v-if="!standalone" size="sm" :disabled="loading" @click="toggleMonitoring">
          <Play class="size-3.5" />
          {{ loading ? t("codePulse.starting") : t("codePulse.start") }}
        </Button>
      </div>
    </div>

    <button
      v-if="standalone"
      type="button"
      class="absolute right-0 bottom-0 z-20 size-5 cursor-nwse-resize text-muted-foreground/60 hover:text-primary"
      :aria-label="t('codePulse.resizeWindow')"
      :title="t('codePulse.resizeWindow')"
      data-no-window-drag
      @pointerdown="startResize"
    >
      <svg viewBox="0 0 20 20" class="size-full" aria-hidden="true">
        <path d="M18 10v8h-8M18 16v2h-2" fill="none" stroke="currentColor" stroke-width="1.5" />
      </svg>
    </button>
  </section>
</template>
