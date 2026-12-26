<script setup lang="ts">
import { defineAsyncComponent, watch, onMounted, onUnmounted } from "vue";
import { useEventListener } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { toast } from "vue-sonner";
import { Toaster } from "@/components/ui/sonner";
import WorkspaceRouterView from "@/components/common/WorkspaceRouterView.vue";
import TitleBar from "@/components/TitleBar.vue";
import BatchProgressFloat from "@/components/report/BatchProgressFloat.vue";
import { cmd, onListen } from "@/lib/tauri";
import { listenOpenSettingsMenu } from "@/lib/app-menu";
import {
  applyCliRevisions,
  onCliDataChanged,
  PROJECT_ASSET_CHANGED_DOMAINS,
  type CliRevisions,
} from "@/lib/cli-sync";
import { scheduleHourly } from "@/lib/hourly-scheduler";
import { useStreamMarkdownWheelZoom } from "@/composables/useStreamMarkdownWheelZoom";
import { useUiZoom } from "@/composables/useUiZoom";
import { useWindowFocusSignal } from "@/composables/git/useGitFocusRefresh";
import { usePinsStore } from "@/stores/pins";
import { useBackgroundTasksStore } from "@/stores/background-tasks";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import { useTagsStore } from "@/stores/tags";
import { useUpdateStore } from "@/stores/update";
import { useWorkbenchStore } from "@/stores/workbench";
import { useWikiStore } from "@/stores/wiki";
import { useProjectOverviewStore } from "@/stores/project-overview";
import { useProjectAssetsStore } from "@/stores/project-assets";
import type {
  BackgroundTaskProgressPayload,
  ConflictResolutionFinishedPayload,
  GitProjectChangedPayload,
  ReportGeneratedPayload,
} from "@/types";

const ProjectLauncher = defineAsyncComponent(
    () => import("@/components/project/ProjectLauncher.vue"),
  ),
  bench = useWorkbenchStore(),
  router = useRouter(),
  { t } = useI18n(),
  store = useProjectsStore(),
  pinsStore = usePinsStore(),
  tagsStore = useTagsStore(),
  settingsStore = useSettingsStore(),
  updateStore = useUpdateStore(),
  wikiStore = useWikiStore(),
  backgroundTasksStore = useBackgroundTasksStore(),
  // 托盘迷你弹窗窗口:仅加载主题/语言与项目列表,跳过标题栏、更新检查等主窗口专属逻辑
  isTrayPopup = getCurrentWindow().label === "tray-popup",
  isCodePulseWindow = getCurrentWindow().label.startsWith("code-pulse-"),
  isAuxiliaryWindow = isTrayPopup || isCodePulseWindow;

// markdown 全屏弹窗(teleport 到 body)内直接滚轮缩放 mermaid/图片,无需 ctrl
useStreamMarkdownWheelZoom();

// 整页界面缩放:Ctrl/Cmd + (- / = / + / 0),倍率持久化到 settings.json 并在启动恢复;
// 托盘迷你弹窗窗口(另一个 webview)内部自动跳过。
useUiZoom();

// 主窗口唯一实例订阅窗口焦点:失焦→重新聚焦时递增聚焦版本号,页面侧的
// useGitFocusRefresh 据此重查当前工作区的 Git 状态;托盘迷你弹窗内部自动跳过。
useWindowFocusSignal();

onCliDataChanged(["project", "tag"], () => store.refreshFromExternal());
onCliDataChanged(["tag"], () => tagsStore.fetchTags());
onCliDataChanged(["pin"], () => pinsStore.fetchPins());
const overviewStore = useProjectOverviewStore(),
  assetsStore = useProjectAssetsStore();
onCliDataChanged(["hidden", "script", "file"], () => {
  overviewStore.invalidate();
});
onCliDataChanged(PROJECT_ASSET_CHANGED_DOMAINS, () => {
  assetsStore.invalidate();
});
onCliDataChanged(["workbench"], () => bench.reload());

let syncTimer: ReturnType<typeof setTimeout> | undefined;
let unlistenCli: UnlistenFn | undefined;
async function pollCliChanges() {
  try {
    const revisions = await cmd<CliRevisions | null>("cli_data_revisions");
    if (!unmounted && revisions) {
      applyCliRevisions(revisions);
    }
  } catch {
    // Transient disk/IPC failures retry without advancing the observed revision.
  } finally {
    if (!unmounted) {
      syncTimer = setTimeout(() => void pollCliChanges(), 750);
    }
  }
}

let stopHourlyUpdateCheck: (() => void) | undefined,
  unmounted = false,
  unlistenGit: UnlistenFn | undefined,
  unlistenBackgroundTasks: UnlistenFn | undefined,
  unlistenConflictResolution: UnlistenFn | undefined,
  unlistenOpenSettingsMenu: UnlistenFn | undefined;

if (!isAuxiliaryWindow) {
  useEventListener(
    window,
    "keydown",
    (e: KeyboardEvent) => {
      if (
        e.isComposing ||
        e.altKey ||
        e.shiftKey ||
        !(e.ctrlKey || e.metaKey) ||
        e.key.toLowerCase() !== "k"
      ) {
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) {
        bench.launcher = !bench.launcher;
      }
    },
    { capture: true },
  );
  watch(
    () => router.currentRoute.value.path,
    () => {
      const route = router.currentRoute.value;
      if (route.path.startsWith("/projects/") && store.getProjectById(Number(route.params.id))) {
        bench.visit(Number(route.params.id));
      }
    },
  );
}
onMounted(async () => {
  // 托盘弹窗窗口已开 OS 级透明,body 不再刷底色,让玻璃皮肤能透出桌面
  if (isTrayPopup) {
    document.body.classList.add("tray-popup-window");
  }
  await settingsStore.init();
  if (unmounted) {
    return;
  }
  // 首页工作空间与访问记录以 SQLite 为准：等 settings.init() 得到数据根后加载，
  // 并在首页搜索/渲染前完成（旧 localStorage 迁移失败只记录，不阻断 App 其余初始化）。
  await bench.init().catch((error) => console.warn("Failed to initialize workbench state", error));
  if (!isCodePulseWindow) {
    unlistenCli = await onListen<CliRevisions>("data://cli-changed", (revisions) => {
      if (!unmounted) {
        applyCliRevisions(revisions);
      }
    });
    if (unmounted) {
      unlistenCli();
      return;
    }
    void pollCliChanges();
  }
  if (!isAuxiliaryWindow) {
    updateStore.init();
    // 启动及每个本地整点静默检查;每次读取开关,设置变更即时生效。
    if (!import.meta.env.DEV) {
      const checkAutomatically = () => {
        if (settingsStore.autoCheckUpdate) {
          void updateStore.checkForUpdate(false);
        }
      };
      checkAutomatically();
      stopHourlyUpdateCheck = scheduleHourly(checkAutomatically);
    }
  }
  if (!isAuxiliaryWindow) {
    unlistenBackgroundTasks = await onListen<BackgroundTaskProgressPayload>(
      "background://task-progress",
      (payload) => backgroundTasksStore.applyProgress(payload),
    );
    unlistenConflictResolution = await onListen<ConflictResolutionFinishedPayload>(
      "agent://conflict-resolution-finished",
      (payload) => {
        if (payload.success) {
          toast.success(t("git.conflict.agentResolved"));
        } else if (payload.error) {
          toast.error(t("git.conflict.agentFailed", { error: payload.error }));
        } else {
          toast.warning(t("git.conflict.agentIncomplete", { count: payload.remaining.length }));
        }
      },
    );
    // 先订阅再拉取首批状态,避免启动阶段后台检查事件先于监听器到达。
    unlistenGit = await onListen<GitProjectChangedPayload>("git://project-changed", (payload) => {
      store.applyGitProjectEvent(payload);
      if (!payload.head_changed) {
        return;
      }
      if (payload.project_id == null) {
        return;
      }
      if (!settingsStore.wikiAutoUpdate && !payload.wiki_auto_update) {
        return;
      }
      const name = payload.name ?? payload.path;
      wikiStore
        .autoUpdate({ id: payload.project_id, path: payload.path, name }, settingsStore.language)
        .then((count) => {
          if (count > 0) {
            toast.success(t("wiki.autoUpdated", { name, count }));
          }
        })
        .catch((e) => {
          toast.error(t("wiki.autoUpdateFailed", { name, error: String(e) }));
        });
    });
  }
  if (!isCodePulseWindow) {
    store.fetchProjects({ withGit: !isTrayPopup });
    void (isTrayPopup ? pinsStore.fetchPins() : pinsStore.initialize());
  }
  // 另一窗口(托盘弹窗/主窗口)切换收藏后同步刷新;保留已有 git 状态避免闪烁
  onListen("projects://favorite-changed", () => {
    store.fetchProjects({ withGit: false });
  });
  // 另一窗口变更「常用命令」标记后同步刷新
  onListen("projects://pins-changed", () => {
    pinsStore.fetchPins();
  });
  // 另一窗口变更主题/皮肤/MD 主题后同步当前窗口的 DOM(主要是托盘弹窗跟随主窗口)
  // 托盘窗口仅在 init 时从 settings.json 读一次主题,期间切换需要靠广播同步。
  // 广播带全量最新值,接收方先覆盖自己的 ref(各 webview 的 Pinia store 互相独立)再 apply,
  // 否则 applyTheme 用的是本地 ref,等于用旧值覆盖,主题不会变
  onListen<{ theme: string; themeSkin: string; mdTheme: string }>(
    "settings://theme-changed",
    (payload) => {
      settingsStore.syncThemeFromExternal(payload);
    },
  );
  // 另一窗口变更打开方式(自定义项/排序/默认项)后同步当前窗口(托盘弹窗菜单与主窗口设置页保持一致)
  onListen<{ customOpenWith: unknown; order: unknown; defaultOpenWith: unknown }>(
    "settings://open-with-changed",
    (payload) => {
      settingsStore.syncOpenWithFromExternal(payload);
    },
  );
  if (isAuxiliaryWindow) {
    return;
  }
  // macOS 系统菜单「设置…」(Cmd+,):后端还原主窗口后发来事件,这里跳转设置路由
  unlistenOpenSettingsMenu = await listenOpenSettingsMenu(() => {
    if (router.currentRoute.value.name !== "settings") {
      return router.push({ name: "settings" });
    }
  });
  if (unmounted) {
    unlistenOpenSettingsMenu();
    unlistenOpenSettingsMenu = undefined;
  }
  tagsStore.fetchTags();
  onListen<ReportGeneratedPayload>("report://generated", (payload) => {
    // 手动/批量生成的 scheduleName 为空:单条生成在对话框内展示结果,
    // 批量有右下角浮窗与完成 toast,这里只提示定时任务自动生成的报告
    if (!payload.scheduleName) {
      return;
    }
    toast.success(
      t("reportSchedule.autoGenerated", {
        scheduleName: payload.scheduleName,
        dateFrom: payload.dateFrom,
      }),
      {
        action: {
          label: t("common.view"),
          onClick: () => router.push("/report-history"),
        },
      },
    );
  });
  // 托盘弹窗/菜单请求跳转到项目详情页
  onListen<{ projectId: number }>("main://navigate", async (payload) => {
    // 全量索引里没有时才单点拉取注入(搜索/标签筛选不影响索引,不会误判);
    // 后端 get_project 抛出 project_not_found 时跳过注入,详情页会显示 not-found。
    if (!store.getProjectById(payload.projectId)) {
      try {
        await store.ensureProjectLoaded(payload.projectId);
      } catch {
        /* 项目真实不存在:仍跳转,详情页会显示 not-found 状态 */
      }
    }
    router.push(`/projects/${payload.projectId}`);
  });
});

onUnmounted(() => {
  unmounted = true;
  clearTimeout(syncTimer);
  unlistenCli?.();
  stopHourlyUpdateCheck?.();
  unlistenGit?.();
  unlistenBackgroundTasks?.();
  unlistenConflictResolution?.();
  unlistenOpenSettingsMenu?.();
});
</script>

<template>
  <!-- 托盘弹窗窗口:整体透明,背景交给 TrayPopup 根节点(玻璃皮肤下透出系统模糊) -->
  <main
    class="flex h-screen flex-col overflow-hidden text-foreground"
    :class="
      isTrayPopup
        ? 'bg-transparent'
        : isCodePulseWindow
          ? 'bg-transparent'
          : 'app-surface bg-background'
    "
  >
    <TitleBar v-if="!isAuxiliaryWindow" />
    <div class="min-h-0 flex-1">
      <WorkspaceRouterView />
    </div>
  </main>
  <ProjectLauncher v-if="!isAuxiliaryWindow && bench.launcher" />
  <Toaster position="bottom-right" />
  <BatchProgressFloat v-if="!isAuxiliaryWindow" />
</template>
