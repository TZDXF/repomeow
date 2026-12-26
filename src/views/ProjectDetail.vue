<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { toast } from "vue-sonner";
import {
  BookMarked,
  BookOpenText,
  Bot,
  FolderOpen,
  FolderSync,
  FolderTree,
  Layers,
  MessageCircleMore,
  Pencil,
  Radar,
  Sparkles,
  Star,
  TriangleAlert,
  Waypoints,
  Webhook,
} from "@lucide/vue";
import { useLocalStorage } from "@vueuse/core";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import ScrollArea from "@/components/common/ScrollArea.vue";
import GitStatusBar from "@/components/git/GitStatusBar.vue";
import GitRemoteLink from "@/components/git/GitRemoteLink.vue";
import WorktreePanel from "@/components/git/WorktreePanel.vue";
import WorktreeSwitcher from "@/components/git/WorktreeSwitcher.vue";
import ChatDock from "@/components/chat/ChatDock.vue";
import OpenWithMenu from "@/components/open/OpenWithMenu.vue";
import DockerCompose from "@/components/project/DockerCompose.vue";
import AiAssetsView from "@/components/project/AiAssetsView.vue";
import SpringBootCard from "@/components/java/SpringBootCard.vue";
import RelocateProjectDialog from "@/components/project/RelocateProjectDialog.vue";
import ProjectNotifySettings from "@/components/project/ProjectNotifySettings.vue";
import ProjectIntro from "@/components/project/ProjectIntro.vue";
import CommandCards from "@/components/scripts/CommandCards.vue";
import CustomCommands from "@/components/scripts/CustomCommands.vue";
import ProjectHooks from "@/components/scripts/ProjectHooks.vue";
import PackageScripts from "@/components/scripts/PackageScripts.vue";
import ProjectWorkspaceMenu from "@/components/project/ProjectWorkspaceMenu.vue";
import TagPicker from "@/components/tags/TagPicker.vue";
import TerminalPanel from "@/components/terminal/TerminalPanel.vue";
import { useGitFocusRefresh } from "@/composables/git/useGitFocusRefresh";
import { hookNavigation } from "@/lib/project-hooks";
import { useProjectPageActive } from "@/composables/useProjectPageState";
import { usePinsStore } from "@/stores/pins";
import { useChatStore } from "@/stores/chat";
import { useProjectsStore } from "@/stores/projects";
import { useWorkbenchStore } from "@/stores/workbench";
import type { GitWorktree, Project } from "@/types";

const bench = useWorkbenchStore(),
  { t } = useI18n(),
  route = useRoute(),
  router = useRouter(),
  store = useProjectsStore(),
  chatOpen = ref(false),
  pins = usePinsStore(),
  terminalPanel = ref<InstanceType<typeof TerminalPanel>>(),
  commandViews = useLocalStorage<Record<string, boolean>>("repomeow.command-views.v2", {}),
  chat = useChatStore(),
  pageActive = useProjectPageActive(),
  project = computed(() => {
    const id = Number(route.params.id);
    return Number.isFinite(id) ? store.getProjectById(id) : undefined;
  });

watch(
  () => [pageActive.value, bench.chatTarget, project.value?.id],
  () => {
    if (pageActive.value && bench.chatTarget === project.value?.id) {
      chatOpen.value = true;
      bench.chatTarget = null;
    }
  },
  { immediate: true },
);
// 命令视图默认改为「简化」:旧键里的 true 有一部分来自「没有常用命令时强制全部」的旧逻辑,
// 无法与用户主动选择区分,换新键让所有项目统一按新默认展示,并清掉旧键。
try {
  localStorage.removeItem("repomeow.command-views");
} catch {
  // localStorage 不可用时忽略:本次会话内仍按新默认展示
}

// 默认展示「简化」(常用命令卡片);没有常用命令时也停留在简化视图,
// 由末尾的「增加」卡片引导新建命令或从完整命令列表里挑选。
const showAll = computed({
  get: () => !!commandViews.value[String(project.value?.id)],
  set(value: boolean) {
    if (project.value) {
      commandViews.value[project.value.id] = value;
    }
  },
});
/** 「执行」按钮的提示:说明再次点击会切到哪个命令视图 */
const viewToggleTitle = computed(() =>
  showAll.value ? t("pins.switchToSimplified") : t("pins.switchToAll"),
);

// 选中项目进入详情页时刷新本地工作区状态(走后端 15s 缓存,大仓库不重复跑 git status;
// 远端 fetch 由后端刷新循环调度,带退避治理,前端不再逐项目触发)
// 目录已失效的项目跳过,git 命令必然失败且没有展示意义
watch(
  () => project.value?.id,
  () => {
    if (project.value?.path_exists) {
      store.refreshGitStatus(project.value);
    }
  },
  { immediate: true },
);

// --- 重新指定目录弹窗 ---
const relocateOpen = ref(false);

// 切换项目时退出编辑态
watch(
  () => project.value?.id,
  () => {
    editingName.value = false;
    editingDesc.value = false;
  },
);

// --- worktree 工作区切换 ---
// activeWorktreePath: 详情页当前工作目录(null = 主工作区),按项目记忆在 localStorage;
// worktreeProject: 切到 worktree 时基于 project 的副本(覆盖 path/git),传给 git 状态/操作
// 与 npm/docker/自定义命令卡片——store 的 git 读写均以 project.path 执行并把结果回填 project.git,
// 用副本即可让操作落在 worktree 上,且不污染列表里主工作区的状态;自定义命令按 project_id
// 存取,副本保留原 id,增删改与「常用命令」标记仍跨工作区共享,仅执行目录跟随 worktree。
const worktrees = ref<GitWorktree[]>([]),
  worktreesLoading = ref(false),
  activeWorktreePath = ref<string | null>(null),
  worktreeProject = ref<Project | null>(null),
  /** 各项目记忆的工作区选择:projectId -> worktree 绝对路径(与 useCollapsibleOpen 同走 localStorage) */
  worktreeSelection = useLocalStorage<Record<string, string>>("repomeow.worktree-selection", {});

// 进入/切换项目时恢复记忆的工作区;选中的 worktree 是否仍存在由详情页加载
// 列表后校验,已删除时会把 activeWorktreePath 重置为 null(自动回退主工作区)
watch(
  () => project.value?.id,
  (id) => {
    activeWorktreePath.value = id != null ? (worktreeSelection.value[String(id)] ?? null) : null;
  },
  { immediate: true },
);

// 工作区变化:持久化选择;切到 worktree 时重建副本并拉取其 git 状态;切回主工作区
// (不含初始进入,初始刷新由上方 project.id watch 负责)时顺带刷新一次主工作区状态
watch(
  activeWorktreePath,
  (path, oldPath) => {
    const id = project.value?.id;
    if (id != null) {
      const next = { ...worktreeSelection.value };
      if (path) {
        next[String(id)] = path;
      } else {
        delete next[String(id)];
      }
      worktreeSelection.value = next;
    }
    if (path && project.value) {
      worktreeProject.value = { ...project.value, path, git: null };
      store.refreshGitStatus(worktreeProject.value);
    } else {
      worktreeProject.value = null;
      if (oldPath !== undefined && project.value?.path_exists) {
        store.refreshGitStatus(project.value);
      }
    }
  },
  { immediate: true },
);

// 项目基础信息变更(改名/改标签等会替换 store 中的对象)时同步副本的基础字段,
// 保留当前 worktree 路径与已拉取的 git 状态
watch(project, (p) => {
  if (p && worktreeProject.value) {
    worktreeProject.value = {
      ...p,
      path: worktreeProject.value.path,
      git: worktreeProject.value.git,
    };
  }
});

// 切换器与介绍页共用列表，避免旧查询覆盖增删结果。
let worktreeRequest = 0;
function applyWorktrees(rows: GitWorktree[]) {
  worktreeRequest++;
  worktreesLoading.value = false;
  worktrees.value = rows;
  if (activeWorktreePath.value && !rows.some((w) => w.path === activeWorktreePath.value)) {
    activeWorktreePath.value = null;
  }
}

async function reloadWorktrees() {
  const repo = project.value;
  if (!repo?.path_exists || !repo.git?.is_repo) {
    return;
  }
  const request = ++worktreeRequest;
  worktreesLoading.value = true;
  try {
    const rows = await store.listWorktrees(repo);
    if (request === worktreeRequest) {
      applyWorktrees(rows);
    }
  } catch (error) {
    if (request === worktreeRequest) {
      worktreesLoading.value = false;
      toast.error(String(error));
    }
  }
}

async function onWorktreeChanged(rows?: GitWorktree[]) {
  if (rows) {
    applyWorktrees(rows);
    await nextTick();
  } else {
    void reloadWorktrees();
  }
  const target = worktreeProject.value ?? project.value;
  if (target) {
    // 合回/变基刚改变了工作区,必须真正重扫:先丢弃该路径的检查记录再发起
    store.refreshGitStatus(target, { force: true, recheck: true });
  }
}

// 窗口失焦后重新聚焦时重查当前工作区:详情页的变更统计只靠后端定时检查刷新
// (间隔由设置项决定,默认 10 分钟),期间在编辑器里改动文件看不到变更。
// 只对当前展示的项目页生效(缓存的后台项目页不重复查询 active);同一路径
// 15s 内已被任何入口检查过时由共享协调器直接复用,不会因聚焦再叠一次扫描。
useGitFocusRefresh(
  () => {
    const target = worktreeProject.value ?? project.value;
    if (!target?.path_exists) {
      return;
    }
    return store.refreshGitStatus(target);
  },
  {
    active: () => pageActive.value,
    target: () => {
      const target = worktreeProject.value ?? project.value;
      return target?.path_exists ? target.path : null;
    },
  },
);

// --- 视图切换:执行(脚本/服务/命令卡片网格)、AI(项目 AI 资产,全宽非卡片)与 Hook(阶段 Hook 配置) ---
// 各项目独立记忆视图,避免另一个 tab 的选择覆盖当前项目。
type DetailView = "overview" | "ai" | "hooks" | "intro";
const detailViews = useLocalStorage<Record<string, DetailView>>(
    "repomeow.project-detail-views",
    {},
  ),
  detailView = computed<DetailView>({
    get: () => {
      const saved = detailViews.value[String(project.value?.id)];
      return saved === "overview" || saved === "ai" || saved === "hooks" || saved === "intro"
        ? saved
        : "overview";
    },
    set: (value) => {
      if (project.value) {
        detailViews.value = { ...detailViews.value, [project.value.id]: value };
      }
    },
  });

watch(
  [
    () => (project.value?.path_exists && project.value.git?.is_repo ? project.value.path : null),
    () => detailView.value === "intro",
  ],
  ([path, intro], [previousPath]) => {
    if (path !== previousPath) {
      worktreeRequest++;
      worktrees.value = [];
      worktreesLoading.value = false;
    }
    if (path && (path !== previousPath || intro)) {
      void reloadWorktrees();
    }
  },
  { immediate: true },
);

// 任务中心点击 Hook 任务:切回主工作区(终端会话归属主项目 id)并打开 Hook 视图。
// 具体打开历史还是聚焦终端会话由 ProjectHooks 消费同一 nonce 请求,避免多个 watcher 重复触发。
watch(
  [() => hookNavigation.nonce, () => project.value?.id],
  () => {
    if (
      hookNavigation.viewConsumed ||
      hookNavigation.nonce === 0 ||
      Date.now() - hookNavigation.requestedAt > 10_000
    ) {
      hookNavigation.viewConsumed = true;
      return;
    }
    if (!project.value || hookNavigation.projectId !== project.value.id) {
      return;
    }
    hookNavigation.viewConsumed = true;
    activeWorktreePath.value = null;
    detailView.value = "hooks";
  },
  { immediate: true },
);

// --- 「执行」按钮:从 AI/Hook 切回执行视图;已在执行视图时再次点击切换「简化 / 全部」 ---
function clickOverview() {
  if (detailView.value !== "overview") {
    detailView.value = "overview";
    return;
  }
  showAll.value = !showAll.value;
}
/** 按钮提示:在非执行视图时只说明切回执行,已在执行视图时提示再次点击会切到哪个命令视图 */
const overviewTitle = computed(() =>
  detailView.value === "overview" ? viewToggleTitle.value : t("projects.detail.viewOverview"),
);

// --- 收藏切换(收藏项目在列表中置顶) ---
async function toggleFavorite() {
  if (!project.value) {
    return;
  }
  const favorite = !project.value.favorited_at;
  try {
    await store.setFavorite(project.value.id, favorite);
    toast.success(
      t(favorite ? "projects.actions.favoriteSuccess" : "projects.actions.unfavoriteSuccess", {
        name: project.value.name,
      }),
    );
  } catch (e) {
    toast.error(String(e));
  }
}

// --- 跟踪更新:按项目维度生效,与当前展示的主工作区或 worktree 无关 ---
const trackingBusy = ref(false);

async function toggleTracking() {
  if (!project.value || trackingBusy.value) {
    return;
  }
  trackingBusy.value = true;
  const next = !project.value.auto_pull;
  try {
    await store.setAutoPull(project.value.id, next);
    toast.success(t(next ? "git.tracking.enabled" : "git.tracking.disabled"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    trackingBusy.value = false;
  }
}

// --- 名称内联编辑 ---
const editingName = ref(false),
  draftName = ref(""),
  nameInput = ref<InstanceType<typeof Input> | null>(null);

function startEditName() {
  if (!project.value) {
    return;
  }
  draftName.value = project.value.name;
  editingName.value = true;
  // Input 未 defineExpose,经 $el 取实际 input 元素
  nextTick(() => (nameInput.value?.$el as HTMLInputElement | undefined)?.select());
}

async function saveName() {
  if (!editingName.value || !project.value) {
    return;
  }
  editingName.value = false;
  const name = draftName.value.trim();
  if (!name || name === project.value.name) {
    return;
  }
  try {
    await store.updateProject(project.value.id, name, project.value.description);
    toast.success(t("projects.detail.saved"));
  } catch (e) {
    toast.error(String(e));
  }
}

// --- 描述内联编辑 ---
const editingDesc = ref(false),
  draftDesc = ref(""),
  descInput = ref<InstanceType<typeof Textarea> | null>(null);

function startEditDesc() {
  if (!project.value) {
    return;
  }
  draftDesc.value = project.value.description;
  editingDesc.value = true;
  // Textarea 未 defineExpose,经 $el 取实际 textarea 元素
  nextTick(() => (descInput.value?.$el as HTMLTextAreaElement | undefined)?.focus());
}

async function saveDesc() {
  if (!editingDesc.value || !project.value) {
    return;
  }
  editingDesc.value = false;
  const description = draftDesc.value.trim();
  if (description === project.value.description) {
    return;
  }
  try {
    await store.updateProject(project.value.id, project.value.name, description);
    toast.success(t("projects.detail.saved"));
  } catch (e) {
    toast.error(String(e));
  }
}
</script>

<template>
  <div v-if="project" class="flex h-full min-w-0 flex-col overflow-hidden">
    <!-- 左侧包含项目头部与内容,问答侧栏从详情顶部展开并占满高度。 -->
    <div class="flex min-h-0 min-w-0 flex-1 overflow-hidden">
      <div class="flex min-h-0 min-w-0 flex-1 overflow-hidden">
        <div class="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          <header class="@container shrink-0 border-b px-4 py-3">
            <div class="flex flex-wrap items-start gap-x-4 gap-y-2">
              <div class="flex min-w-0 flex-1 basis-48 flex-wrap items-center gap-x-3 gap-y-1.5">
                <div class="flex min-w-0 max-w-full items-center gap-1">
                  <Input
                    v-if="editingName"
                    ref="nameInput"
                    v-model="draftName"
                    class="h-8 w-72 max-w-full rounded-md px-2 text-lg font-semibold md:text-lg"
                    @keydown.enter.prevent="saveName"
                    @keydown.esc="editingName = false"
                    @blur="saveName"
                  />
                  <h1
                    v-else
                    class="group flex min-w-0 cursor-pointer items-center gap-1.5 text-lg font-semibold"
                    :title="`${project.name} · ${t('projects.detail.editName')}`"
                    @click="startEditName"
                  >
                    <span class="truncate">{{ project.name }}</span>
                    <Pencil
                      class="h-3.5 w-3.5 shrink-0 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100"
                    />
                  </h1>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    class="h-7 w-7 shrink-0 text-muted-foreground"
                    :title="
                      t(
                        project.favorited_at
                          ? 'projects.actions.unfavorite'
                          : 'projects.actions.favorite',
                      )
                    "
                    :aria-label="
                      t(
                        project.favorited_at
                          ? 'projects.actions.unfavorite'
                          : 'projects.actions.favorite',
                      )
                    "
                    :aria-pressed="!!project.favorited_at"
                    @click="toggleFavorite"
                  >
                    <Star
                      class="h-4 w-4"
                      :class="project.favorited_at ? 'fill-yellow-400 text-yellow-400' : ''"
                    />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    class="h-7 w-7 shrink-0"
                    :class="project.auto_pull ? 'text-emerald-600' : 'text-muted-foreground'"
                    :title="t(project.auto_pull ? 'git.tracking.stop' : 'git.tracking.action')"
                    :aria-label="t(project.auto_pull ? 'git.tracking.stop' : 'git.tracking.action')"
                    :aria-pressed="project.auto_pull"
                    :disabled="trackingBusy"
                    @click="toggleTracking"
                  >
                    <Radar class="h-4 w-4" />
                  </Button>
                  <GitRemoteLink
                    v-if="project.path_exists && project.git?.is_repo"
                    :project="project"
                  />
                </div>
                <TagPicker :project="project" />
              </div>
              <div class="ml-auto flex max-w-full flex-wrap items-center gap-1">
                <template v-if="project.path_exists">
                  <Button
                    variant="ghost"
                    size="sm"
                    class="px-2"
                    :title="t('files.entry')"
                    @click="router.push(`/projects/${project.id}/files`)"
                  >
                    <FolderTree class="h-4 w-4" />
                    <span class="sr-only @min-[36rem]:not-sr-only">{{ t("files.entry") }}</span>
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    class="px-2"
                    :title="t('wiki.entry')"
                    @click="router.push(`/projects/${project.id}/wiki`)"
                  >
                    <BookOpenText class="h-4 w-4" />
                    <span class="sr-only @min-[36rem]:not-sr-only">{{ t("wiki.entry") }}</span>
                  </Button>
                </template>
                <!-- 路径失效时仍允许修改项目通知。 -->
                <ProjectNotifySettings :project="project" />
                <OpenWithMenu
                  v-if="project.path_exists"
                  class="ml-1"
                  :project="worktreeProject ?? project"
                />
              </div>
            </div>

            <p
              class="mt-1 flex items-center gap-1.5 text-xs text-muted-foreground"
              :title="(worktreeProject ?? project).path"
            >
              <FolderOpen class="size-3.5 shrink-0" />
              <span class="truncate select-text">{{ (worktreeProject ?? project).path }}</span>
            </p>

            <div
              v-if="!project.path_exists"
              class="mt-2 flex items-center gap-2 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm text-destructive"
            >
              <TriangleAlert class="h-4 w-4 shrink-0" />
              <span class="min-w-0 flex-1">{{ t("projects.status.pathMissingHint") }}</span>
              <Button variant="outline" size="sm" class="shrink-0" @click="relocateOpen = true">
                <FolderSync class="h-4 w-4" />
                {{ t("projects.actions.relocate") }}
              </Button>
            </div>

            <div class="mt-1">
              <Textarea
                v-if="editingDesc"
                ref="descInput"
                v-model="draftDesc"
                rows="2"
                :placeholder="t('projects.detail.descPlaceholder')"
                class="min-h-0 w-full rounded-md px-3 py-2 text-sm"
                @keydown.esc="editingDesc = false"
                @keydown.enter.ctrl.prevent="saveDesc"
                @blur="saveDesc"
              />
              <p
                v-else
                class="group flex w-fit max-w-full cursor-pointer items-center gap-1.5 text-sm"
                :class="project.description ? '' : 'text-muted-foreground'"
                :title="project.description || t('projects.detail.editDesc')"
                @click="startEditDesc"
              >
                <span class="line-clamp-2 wrap-anywhere">{{
                  project.description || t("projects.detail.addDesc")
                }}</span>
                <Pencil
                  class="h-3 w-3 shrink-0 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100"
                />
              </p>
            </div>

            <div class="mt-3 flex flex-wrap items-center gap-2 border-t border-border/60 pt-2.5">
              <ProjectWorkspaceMenu :key="project.id" :project-id="project.id" />
              <template v-if="project.path_exists">
                <div class="flex min-w-0 flex-wrap items-center gap-2">
                  <WorktreeSwitcher
                    v-if="project.git?.is_repo"
                    :worktrees="worktrees"
                    :loading="worktreesLoading"
                    v-model:path="activeWorktreePath"
                    :project="project"
                    @refresh="reloadWorktrees"
                  />

                  <GitStatusBar :project="worktreeProject ?? project" />
                  <Button
                    v-if="project.git?.is_repo"
                    variant="outline"
                    size="xs"
                    @click="router.push(`/projects/${project.id}/graph`)"
                  >
                    <Waypoints class="h-3.5 w-3.5" />
                    {{ t("git.graph.title") }}
                  </Button>
                </div>
                <div class="ml-auto flex items-center">
                  <!-- 视图切换:执行(卡片网格)/ AI(全宽非卡片)/ Hook(独立配置页),固定在头部右下角。
                       「执行」已选中时再次点击,切换「简化 / 全部」命令视图(图标随之变化) -->
                  <div class="segmented-control view-toggle flex gap-1 rounded-lg bg-muted p-1">
                    <button
                      type="button"
                      class="view-toggle-btn flex items-center justify-center rounded-md px-2.5 py-1 text-sm transition-colors"
                      :class="
                        detailView === 'intro'
                          ? 'bg-background shadow-sm'
                          : 'text-muted-foreground hover:text-foreground'
                      "
                      :data-active="detailView === 'intro' || undefined"
                      :title="t('projects.detail.viewIntro')"
                      :aria-label="t('projects.detail.viewIntro')"
                      :aria-pressed="detailView === 'intro'"
                      @click="detailView = 'intro'"
                    >
                      <BookMarked class="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      class="view-toggle-btn group flex items-center gap-1.5 rounded-md px-3 py-1 text-sm transition-colors"
                      :class="
                        detailView === 'overview'
                          ? 'bg-background shadow-sm'
                          : 'text-muted-foreground hover:text-foreground'
                      "
                      :data-active="detailView === 'overview' || undefined"
                      :aria-pressed="detailView === 'overview'"
                      :title="overviewTitle"
                      @click="clickOverview"
                    >
                      <!-- 图标与当前状态文字:切换时旧的上滑退出、新的从下方滑入(点击也有动画)。
                           图标恒为当前视图的图标,与悬停时显示的当前状态一致 -->
                      <span class="relative h-3.5 w-3.5 shrink-0 overflow-hidden">
                        <Transition
                          mode="out-in"
                          enter-active-class="transition-transform duration-200 ease-out motion-reduce:transition-none"
                          enter-from-class="translate-y-full"
                          enter-to-class="translate-y-0"
                          leave-active-class="transition-transform duration-150 ease-in motion-reduce:transition-none"
                          leave-from-class="translate-y-0"
                          leave-to-class="-translate-y-full"
                        >
                          <Layers v-if="showAll" class="absolute inset-0 h-3.5 w-3.5" />
                          <Sparkles v-else class="absolute inset-0 h-3.5 w-3.5" />
                        </Transition>
                      </span>
                      <!-- 文字上下滑动互换:默认「执行」,悬停时它向上滑出,
                           当前状态(简化 / 全部)从下方滑入,提示这里可以切换 -->
                      <span
                        class="inline-grid justify-items-center overflow-hidden whitespace-nowrap"
                      >
                        <span
                          class="col-start-1 row-start-1 translate-y-0 transition-transform duration-300 ease-out group-hover:-translate-y-full motion-reduce:transition-none"
                          >{{ t("projects.detail.viewOverview") }}</span
                        >
                        <span
                          aria-hidden="true"
                          class="col-start-1 row-start-1 translate-y-full transition-transform duration-300 ease-out group-hover:translate-y-0 motion-reduce:transition-none"
                        >
                          <Transition
                            mode="out-in"
                            enter-active-class="transition-transform duration-200 ease-out motion-reduce:transition-none"
                            enter-from-class="translate-y-full"
                            enter-to-class="translate-y-0"
                            leave-active-class="transition-transform duration-150 ease-in motion-reduce:transition-none"
                            leave-from-class="translate-y-0"
                            leave-to-class="-translate-y-full"
                          >
                            <span :key="showAll ? 'all' : 'simplified'" class="block">{{
                              showAll ? t("pins.all") : t("pins.simplified")
                            }}</span>
                          </Transition>
                        </span>
                      </span>
                    </button>
                    <button
                      type="button"
                      class="view-toggle-btn flex items-center gap-1.5 rounded-md px-3 py-1 text-sm transition-colors"
                      :class="
                        detailView === 'ai'
                          ? 'bg-background shadow-sm'
                          : 'text-muted-foreground hover:text-foreground'
                      "
                      :data-active="detailView === 'ai' || undefined"
                      :aria-pressed="detailView === 'ai'"
                      @click="detailView = 'ai'"
                    >
                      <Bot class="h-3.5 w-3.5" />
                      {{ t("projects.detail.viewAi") }}
                    </button>
                    <button
                      type="button"
                      class="view-toggle-btn flex items-center gap-1.5 rounded-md px-3 py-1 text-sm transition-colors"
                      :class="
                        detailView === 'hooks'
                          ? 'bg-background shadow-sm'
                          : 'text-muted-foreground hover:text-foreground'
                      "
                      :data-active="detailView === 'hooks' || undefined"
                      :aria-pressed="detailView === 'hooks'"
                      @click="detailView = 'hooks'"
                    >
                      <Webhook class="h-3.5 w-3.5" />
                      {{ t("hooks.title") }}
                    </button>
                  </div>
                </div>
              </template>
            </div>
          </header>
          <!-- clip-path 限制玻璃卡片的背景采样边界,避免下方终端输出变化在卡片下沿形成闪烁暗带。
               单纯 overflow 裁剪或 contain:paint 无法隔离 backdrop-filter 的背景采样。 -->
          <ScrollArea
            v-if="project.path_exists && detailView !== 'hooks'"
            class="min-h-0 flex-1 [clip-path:inset(0)]"
          >
            <template v-if="detailView === 'overview'">
              <CommandCards
                v-if="!showAll"
                class="pt-3"
                @select-terminal="terminalPanel?.selectTerminal($event)"
                :key="project.id"
                :project="worktreeProject ?? project"
              />
              <!-- 卡片从顶部依次排布，未检测到对应命令的分组不占网格位置。 -->
              <div
                v-else-if="pins.loaded"
                class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,360px),1fr))] items-start gap-4 px-6 pt-3 pb-6"
              >
                <div class="min-w-0 [&:not(:has(>[data-slot=card]))]:hidden">
                  <PackageScripts :project="worktreeProject ?? project" />
                </div>
                <div class="min-w-0 [&:not(:has(>[data-slot=card]))]:hidden">
                  <DockerCompose :project="worktreeProject ?? project" />
                </div>
                <div class="min-w-0 [&:not(:has(>[data-slot=card]))]:hidden">
                  <SpringBootCard :project="worktreeProject ?? project" />
                </div>
                <div class="min-w-0">
                  <CustomCommands :project="worktreeProject ?? project" />
                </div>
              </div>
            </template>
            <AiAssetsView v-else-if="detailView === 'ai'" :project="worktreeProject ?? project" />
            <template v-else-if="detailView === 'intro'">
              <ProjectIntro
                :key="(worktreeProject ?? project).path"
                :project="worktreeProject ?? project"
              >
                <template v-if="project.git?.is_repo" #worktree>
                  <WorktreePanel
                    :key="project.path"
                    :project="project"
                    :worktrees="worktrees"
                    :loading="worktreesLoading"
                    :active-path="activeWorktreePath"
                    class="mx-0! mt-0!"
                    @refresh="reloadWorktrees"
                    @changed="onWorktreeChanged"
                  />
                </template>
              </ProjectIntro>
            </template>
          </ScrollArea>
          <!-- Hook 配置属于项目主工作区:后端校验/解析/触发都按 projects.path;
               切到 worktree 时用主 project 展示并禁用编辑。页面自身固定高度,避免阶段与命令被纵向滚动拆散。 -->
          <ProjectHooks
            v-if="project.path_exists && detailView === 'hooks'"
            class="min-h-0 flex-1"
            :project="project"
            :disabled="!!activeWorktreePath"
          />
          <!-- 介绍页与执行/AI 视图一样共用底部终端:ScrollArea 以 min-h-0 flex-1 让出高度,
               四个 tab 切换均不卸载 TerminalPanel,已有终端会话与面板展开状态保持存活(与原先执行/AI/Hook 一致)。 -->
          <TerminalPanel
            ref="terminalPanel"
            v-if="project.path_exists"
            :project="worktreeProject ?? project"
          />
        </div>
        <ChatDock
          v-if="project.path_exists"
          :id="`project-chat-${project.id}`"
          v-model:open="chatOpen"
          :project="worktreeProject ?? project"
        />
      </div>

      <!-- 入口固定在展开边缘,与问答面板相邻,不混入项目操作区。 -->
      <div
        v-if="project.path_exists"
        class="flex w-11 shrink-0 flex-col items-center border-l bg-muted/20 py-2"
      >
        <button
          type="button"
          class="relative flex w-9 flex-col items-center gap-2.5 rounded-md px-2 py-3 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
          :class="
            chatOpen ? 'bg-primary/10 text-primary hover:bg-primary/15 hover:text-primary' : ''
          "
          :title="chatOpen ? t('chat.close') : t('chat.entry')"
          :aria-label="t('chat.entry')"
          :aria-expanded="chatOpen"
          :aria-controls="`project-chat-${project.id}`"
          @click="chatOpen = !chatOpen"
        >
          <span
            v-if="chatOpen"
            class="absolute inset-y-3 -right-1 w-0.5 rounded-l bg-primary"
            aria-hidden="true"
          />
          <span class="relative flex size-4 items-center justify-center">
            <MessageCircleMore class="size-4 shrink-0" />
            <span
              v-if="chat.sessions[(worktreeProject ?? project).path]?.busy"
              class="absolute -right-1 -top-1 size-2 animate-pulse rounded-full bg-green-500 ring-2 ring-background"
              role="status"
              :aria-label="t('chat.responding')"
            />
          </span>
          <span class="text-xs font-medium tracking-wider [writing-mode:vertical-rl]">{{
            t("chat.entry")
          }}</span>
        </button>
      </div>
    </div>

    <RelocateProjectDialog v-model:open="relocateOpen" :project="project" />
  </div>

  <div
    v-else
    class="flex h-full flex-col items-center justify-center gap-3 text-sm text-muted-foreground"
  >
    <p>{{ t("projects.detail.notFound") }}</p>
  </div>
</template>
