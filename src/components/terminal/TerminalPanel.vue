<script setup lang="ts">
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  Check,
  ChevronDown,
  ChevronUp,
  LoaderCircle,
  Plus,
  RotateCcw,
  Server,
  Square,
  SquareTerminal,
  Trash2,
  X,
} from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import ServiceLogView from "@/components/terminal/ServiceLogView.vue";
import ServiceTerminalView from "@/components/terminal/ServiceTerminalView.vue";
import TerminalView from "@/components/terminal/TerminalView.vue";
import { VueDraggable } from "vue-draggable-plus";
import {
  getTerminalCapabilities,
  terminalStatusDotClass,
  type TerminalCapabilities,
} from "@/lib/terminal";
import { useProjectPageActive } from "@/composables/useProjectPageState";
import {
  listServiceSessions,
  removeServiceSession,
  restartServiceSession,
  stopServiceSession,
} from "@/lib/service";
import { useSettingsStore, type TerminalKind } from "@/stores/settings";
import { useTerminalStore } from "@/stores/terminal";
import type { Project, ServiceSessionInfo, TerminalSessionInfo } from "@/types";

/**
 * 项目详情页底部内嵌终端面板:按项目过滤会话,页签可拖拽排序,
 * 顶部边缘拖拽调整高度;交互式 Shell 无停止/重启按钮;收起为底部细条。
 */
const pageActive = useProjectPageActive(),
  props = defineProps<{ project: Project }>(),
  { t } = useI18n(),
  settings = useSettingsStore(),
  store = useTerminalStore(),
  creating = ref(false),
  /** Windows 下各 shell 的可用性(决定新建菜单项是否禁用);非 Windows 不显示类型选择 */
  capabilities = ref<TerminalCapabilities | null>(null);

/** 当前项目由 RepoMeow 管理的长驻服务(与终端 Tab 分开,按项目 id 归属) */
const services = ref<ServiceSessionInfo[]>([]),
  /** 当前查看的服务;null 表示查看终端 Tab */
  activeServiceId = ref<number | null>(null),
  activeService = computed(
    () => services.value.find((s) => s.id === activeServiceId.value) ?? null,
  ),
  runningServiceCount = computed(() => services.value.filter((s) => s.status === "running").length);

let serviceTimer: number | undefined;

async function loadServices() {
  try {
    services.value = await listServiceSessions(props.project.id);
  } catch {
    // 后端不可用/项目未登记时静默失败,不影响终端本身
  }
  if (
    activeServiceId.value !== null &&
    !services.value.some((s) => s.id === activeServiceId.value)
  ) {
    activeServiceId.value = null;
  }
}

onMounted(() => {
  void store.init();
  void getTerminalCapabilities().then((c) => (capabilities.value = c));
  void loadServices();
  serviceTimer = window.setInterval(() => {
    if (pageActive.value) {
      void loadServices();
    }
  }, 2000);
});

onBeforeUnmount(() => {
  if (serviceTimer !== undefined) {
    window.clearInterval(serviceTimer);
  }
});

/** 新建终端可选的 shell 类型(仅 Windows 展示菜单) */
const shellChoices: { kind: TerminalKind; label: string }[] = [
    { kind: "cmd", label: "cmd" },
    { kind: "powershell", label: "PowerShell" },
    { kind: "gitbash", label: "Git Bash" },
  ],
  showShellPicker = computed(() => capabilities.value?.isWindows === true),
  /** 当前项目的会话(会话按 project_id 归属,worktree 副本共享同一 id) */
  list = computed(() => store.sessions.filter((s) => s.project_id === props.project.id)),
  /** 应用手工拖拽排序后的展示顺序:排序表内的优先,新会话按默认序附后 */
  orderedList = computed(() => {
    const order = store.tabOrders.get(props.project.id);
    if (!order?.length) {
      return list.value;
    }
    const byId = new Map(list.value.map((s) => [s.id, s])),
      used = new Set<number>(),
      out: TerminalSessionInfo[] = [];
    for (const id of order) {
      const s = byId.get(id);
      if (s && !used.has(id)) {
        out.push(s);
        used.add(id);
      }
    }
    for (const s of list.value) {
      if (!used.has(s.id)) {
        out.push(s);
      }
    }
    return out;
  }),
  runningCount = computed(() => list.value.filter((s) => s.status === "running").length),
  hasFinished = computed(() => list.value.some((s) => s.status !== "running")),
  active = computed(() => list.value.find((s) => s.id === store.activeId) ?? list.value[0] ?? null);

// 选中会话被移除/切换项目时,顺延到当前项目首个会话
watch(
  () => [props.project.id, list.value.length, pageActive.value],
  () => {
    if (pageActive.value && active.value && store.activeId !== active.value.id) {
      store.activeId = active.value.id;
    }
  },
  { immediate: true },
);

// ── 面板高度:顶部边缘拖拽 ─────────────────────────────────────────

const MIN_PANEL_HEIGHT = 160;

function startResize(e: PointerEvent) {
  const handle = e.currentTarget as HTMLElement,
    startY = e.clientY,
    startHeight = store.panelHeight,
    maxHeight = () => Math.round(window.innerHeight * 0.85);
  handle.setPointerCapture(e.pointerId);
  const onMove = (ev: PointerEvent) => {
      const next = startHeight + (startY - ev.clientY);
      store.panelHeight = Math.min(Math.max(next, MIN_PANEL_HEIGHT), maxHeight());
    },
    onUp = () => {
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
    };
  handle.addEventListener("pointermove", onMove);
  handle.addEventListener("pointerup", onUp);
  handle.addEventListener("pointercancel", onUp);
}

// ── 页签拖拽排序 ─────────────────────────────────────────────────

/** VueDraggable 拖拽完成:把新顺序回写进 store(排序表内的优先,新会话按默认序附后) */
function onTabReorder(sessions: TerminalSessionInfo[]) {
  store.setTabOrder(
    props.project.id,
    sessions.map((s) => s.id),
  );
}

// ── 会话操作 ─────────────────────────────────────────────────────

async function createTerminal(shell?: TerminalKind) {
  if (creating.value) {
    return;
  }
  creating.value = true;
  try {
    await store.create(props.project, shell);
  } catch (e) {
    toast.error(String(e));
  } finally {
    creating.value = false;
  }
}

async function stopActive() {
  if (!active.value) {
    return;
  }
  try {
    await store.stop(active.value.id);
  } catch (e) {
    toast.error(String(e));
  }
}

async function restartActive() {
  if (!active.value) {
    return;
  }
  try {
    await store.restart(active.value.id);
  } catch (e) {
    toast.error(String(e));
  }
}

async function removeSession(id: number) {
  try {
    await store.remove(id);
  } catch (e) {
    toast.error(String(e));
  }
}

async function clearFinished() {
  try {
    await store.clearFinished(props.project.id);
  } catch (e) {
    toast.error(String(e));
  }
}

// ── 服务操作(只读日志 + 重启/停止/删除)────────────────────────

defineExpose({ selectTerminal });

function selectTerminal(id: number) {
  store.open = true;
  activeServiceId.value = null;
  store.activeId = id;
}

function selectService(id: number) {
  activeServiceId.value = activeServiceId.value === id ? null : id;
}

function serviceDotClass(s: ServiceSessionInfo) {
  if (s.status === "running") {
    return "bg-emerald-500 animate-pulse";
  }
  if (s.status === "starting") {
    return "bg-sky-500 animate-pulse";
  }
  if (s.status === "stopped") {
    return "bg-amber-500";
  }
  return s.exit_code !== null && s.exit_code !== 0 ? "bg-red-500" : "bg-muted-foreground/50";
}

function serviceTitle(s: ServiceSessionInfo) {
  return [
    s.command,
    t(`terminal.status.${s.status}`),
    s.restarts ? t("terminal.serviceRestarts", { count: s.restarts }) : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

async function restartService() {
  if (!activeService.value) {
    return;
  }
  try {
    await restartServiceSession(activeService.value.id);
    toast.success(t("terminal.serviceRestarted"));
    await loadServices();
  } catch (e) {
    toast.error(String(e));
  }
}

async function stopService() {
  if (!activeService.value) {
    return;
  }
  try {
    await stopServiceSession(activeService.value.id);
    toast.success(t("terminal.serviceStopped"));
    await loadServices();
  } catch (e) {
    toast.error(String(e));
  }
}

async function removeService() {
  if (!activeService.value) {
    return;
  }
  const id = activeService.value.id;
  try {
    await removeServiceSession(id);
    activeServiceId.value = null;
    toast.success(t("terminal.serviceRemoved"));
    await loadServices();
  } catch (e) {
    toast.error(String(e));
  }
}

watch(
  () => props.project.id,
  () => {
    activeServiceId.value = null;
    void loadServices();
  },
);
</script>

<template>
  <div class="shrink-0" data-terminal-panel>
    <!-- 收起态:底部细条,显示运行中数量 -->
    <button
      v-if="!store.open"
      type="button"
      class="flex h-8 w-full items-center gap-2 border-t px-3 text-xs text-muted-foreground transition-colors hover:bg-accent"
      :title="t('terminal.expand')"
      @click="store.open = true"
    >
      <SquareTerminal class="h-3.5 w-3.5" />
      <span>{{ t("terminal.title") }}</span>
      <span
        v-if="runningCount"
        class="flex items-center gap-1 text-emerald-600 dark:text-emerald-400"
      >
        <LoaderCircle class="h-3 w-3 animate-spin" />
        {{ t("terminal.runningCount", { count: runningCount }) }}
      </span>
      <span
        v-if="runningServiceCount"
        class="flex items-center gap-1 text-emerald-600 dark:text-emerald-400"
      >
        <Server class="h-3 w-3" />
        {{ t("terminal.runningServices", { count: runningServiceCount }) }}
      </span>
      <ChevronUp class="ml-auto h-3.5 w-3.5" />
    </button>

    <!-- 展开态:顶部拖拽条 + 会话页签 + xterm -->
    <div v-else class="flex flex-col" :style="{ height: `${store.panelHeight}px` }">
      <!-- 顶部拖拽条:自身即顶部分隔线,悬停高亮,避免与边框叠成两条线 -->
      <div
        class="h-1.5 shrink-0 cursor-row-resize touch-none border-t transition-colors hover:border-primary"
        :title="t('terminal.resize')"
        @pointerdown="startResize"
      />
      <div class="flex h-9 shrink-0 items-center gap-1 border-b px-2">
        <SquareTerminal class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <div class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto">
          <!-- 页签拖拽排序走 VueDraggable(与标题栏项目 tab、设置页打开方式一致);
               WebView2 下原生 HTML5 拖拽的 dragover 不可靠,用 forceFallback(pointer 事件驱动)。
               页签带 touch-none:触屏上手指拖动才不会被当成横向滚动而中断(pointercancel) -->
          <VueDraggable
            :model-value="orderedList"
            :animation="150"
            :force-fallback="true"
            :fallback-on-body="true"
            :fallback-tolerance="10"
            drag-class="opacity-50"
            ghost-class="opacity-30"
            class="flex items-center gap-1"
            @update:model-value="onTabReorder"
          >
            <div
              v-for="s in orderedList"
              :key="s.id"
              class="group flex h-7 shrink-0 cursor-pointer touch-none items-center gap-1.5 rounded-md px-2 text-xs text-muted-foreground transition-colors hover:bg-accent"
              :class="!activeService && active?.id === s.id && 'bg-accent text-foreground'"
              :data-tab-active="(!activeService && active?.id === s.id) || undefined"
              :title="`${s.command} · ${t(`terminal.status.${s.status}`)}`"
              @click="selectTerminal(s.id)"
            >
              <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="terminalStatusDotClass(s)" />
              <span class="max-w-40 truncate">{{ s.label }}</span>
              <span
                v-if="s.status === 'exited' && s.exit_code !== null && s.exit_code !== 0"
                class="shrink-0 text-red-500"
              >
                {{ s.exit_code }}
              </span>
              <!-- 关闭按钮常驻占位,悬停仅切换透明度,避免页签宽度跳变 -->
              <button
                type="button"
                class="pointer-events-none flex h-4 w-4 shrink-0 items-center justify-center rounded-sm text-muted-foreground opacity-0 transition-opacity hover:text-foreground focus-visible:opacity-100 group-hover:pointer-events-auto group-hover:opacity-100"
                :title="t('terminal.remove')"
                @click.stop="removeSession(s.id)"
              >
                <X class="h-3 w-3" />
              </button>
            </div>
          </VueDraggable>
          <!-- 服务页签:由 CLI / AI 创建的长驻命令;PTY 服务可直接交互,可重启/停止/删除 -->
          <div v-if="services.length" class="ml-1 flex shrink-0 items-center gap-1 border-l pl-2">
            <span
              class="flex items-center gap-1 text-[10px] font-medium tracking-wide text-muted-foreground/70 uppercase"
              :title="t('terminal.servicesHint')"
            >
              <Server class="h-3 w-3" />
              {{ t("terminal.servicesTitle") }}
            </span>
            <button
              v-for="s in services"
              :key="`service-${s.id}`"
              type="button"
              class="flex h-7 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-2 text-xs transition-colors hover:bg-accent"
              :class="
                activeService?.id === s.id ? 'bg-accent text-foreground' : 'text-muted-foreground'
              "
              :title="serviceTitle(s)"
              @click="selectService(s.id)"
            >
              <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="serviceDotClass(s)" />
              <span class="max-w-32 truncate">{{ s.label || s.name }}</span>
              <span
                v-if="s.restarts"
                class="shrink-0 rounded bg-muted px-1 text-[10px]"
                :title="t('terminal.serviceRestarts', { count: s.restarts })"
              >
                ↻{{ s.restarts }}
              </span>
            </button>
          </div>
          <!-- 新建按钮:主按钮直接创建默认终端,旁边的箭头单独选择 shell 类型 -->
          <div class="flex shrink-0 items-center">
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7"
              :class="showShellPicker && 'rounded-r-none'"
              :disabled="creating"
              :title="t('terminal.create')"
              :aria-label="t('terminal.create')"
              @click="createTerminal()"
            >
              <LoaderCircle v-if="creating" class="h-3.5 w-3.5 animate-spin" />
              <Plus v-else class="h-3.5 w-3.5" />
            </Button>
            <DropdownMenu v-if="showShellPicker">
              <DropdownMenuTrigger as-child>
                <Button
                  variant="ghost"
                  size="icon"
                  class="h-7 w-5 rounded-l-none"
                  :disabled="creating"
                  :title="t('terminal.selectType')"
                  :aria-label="t('terminal.selectType')"
                >
                  <ChevronDown class="h-3 w-3" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" class="w-44">
                <DropdownMenuItem
                  v-for="choice in shellChoices"
                  :key="choice.kind"
                  class="flex items-center justify-between gap-2"
                  :disabled="capabilities?.shells[choice.kind] === false"
                  @click="createTerminal(choice.kind)"
                >
                  <span>{{ choice.label }}</span>
                  <Check
                    v-if="settings.terminal === choice.kind"
                    class="h-3.5 w-3.5 text-muted-foreground"
                  />
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </div>
        <!-- 服务操作:停止仅运行中可用;重启/删除始终可用(日志与历史保留) -->
        <template v-if="activeService">
          <Button
            v-if="activeService.status === 'running'"
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :title="t('terminal.serviceStop')"
            @click="stopService"
          >
            <Square class="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :title="t('terminal.serviceRestart')"
            @click="restartService"
          >
            <RotateCcw class="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :title="t('terminal.serviceRemove')"
            @click="removeService"
          >
            <Trash2 class="h-3.5 w-3.5" />
          </Button>
        </template>
        <!-- 交互式 Shell 没有停止/启动状态,仅命令会话展示停止与重启 -->
        <template v-else-if="active && !active.interactive">
          <Button
            v-if="active.status === 'running'"
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :title="t('terminal.stop')"
            @click="stopActive"
          >
            <Square class="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :title="t('terminal.restart')"
            @click="restartActive"
          >
            <RotateCcw class="h-3.5 w-3.5" />
          </Button>
        </template>
        <Button
          v-if="!activeService && hasFinished"
          variant="ghost"
          size="icon"
          class="h-7 w-7 shrink-0"
          :title="t('terminal.clearFinished')"
          @click="clearFinished"
        >
          <Trash2 class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="h-7 w-7 shrink-0"
          :title="t('terminal.collapse')"
          @click="store.open = false"
        >
          <ChevronDown class="h-3.5 w-3.5" />
        </Button>
      </div>
      <div class="min-h-0 flex-1">
        <ServiceTerminalView
          v-if="activeService?.pty"
          :key="`service-pty-${activeService.id}`"
          :service="activeService"
        />
        <ServiceLogView
          v-else-if="activeService"
          :key="`service-${activeService.id}`"
          :service="activeService"
        />
        <TerminalView v-else-if="active" :key="active.id" :session-id="active.id" />
        <div
          v-else
          class="flex h-full flex-col items-center justify-center gap-1 text-sm text-muted-foreground"
        >
          <p>{{ t("terminal.empty") }}</p>
          <p class="text-xs">{{ t("terminal.emptyHint") }}</p>
        </div>
      </div>
    </div>
  </div>
</template>
