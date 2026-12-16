<script setup lang="ts">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  shallowRef,
  triggerRef,
  watch,
} from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { toast } from "vue-sonner";
import { Channel } from "@tauri-apps/api/core";
import { useElementSize, useLocalStorage, useVirtualList } from "@vueuse/core";
import { Loader2, PanelRightOpen } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { createGraphLayouter, type GraphEdgeLayout, type GraphNodeLayout } from "@/lib/git-graph";
import { revealCommit, toggleDetailByCommit } from "@/lib/git-graph-detail";
import { prepareGraphLoad } from "@/lib/git-graph-load";
import { cmd, onListen } from "@/lib/tauri";
import { toForwardSlash } from "@/lib/path";
import { onProjectPageReactivated, useProjectPageActive } from "@/composables/useProjectPageState";
import { useProjectsStore } from "@/stores/projects";
import {
  useGitGraphColumnSizing,
  useGitGraphDetailSizing,
} from "@/composables/git/useGitGraphSizing";
import { useGitGraphBranchActions } from "@/composables/git/useGitGraphBranchActions";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import ConflictDialog from "@/components/git/ConflictDialog.vue";
import CommitDetailPanel from "@/components/git/CommitDetailPanel.vue";
import GitBranchAdminDialogs from "@/components/git/GitBranchAdminDialogs.vue";
import GitBranchDeleteDialog from "@/components/git/GitBranchDeleteDialog.vue";
import GitCompareDialog from "@/components/git/GitCompareDialog.vue";
import GitGraphHeader from "@/components/git/GitGraphHeader.vue";
import GitGraphSidebar from "@/components/git/GitGraphSidebar.vue";
import GitGraphTable from "@/components/git/GitGraphTable.vue";
import GitAnalysisPanel from "@/components/git/analysis/GitAnalysisPanel.vue";
import { branchAfterRename } from "@/components/git/branch-admin";
import type { GitBranches, GitGraphCommit, GitProjectChangedPayload } from "@/types";

const { t } = useI18n(),
  route = useRoute(),
  router = useRouter(),
  store = useProjectsStore(),
  active = useProjectPageActive(),
  project = computed(() => {
    const id = Number(route.params.id);
    return Number.isFinite(id) ? store.getProjectById(id) : undefined;
  });

/** git_graph_log 流式批次(done = true 表示提交序列结束) */
interface GitGraphBatch {
  commits: GitGraphCommit[];
  done: boolean;
}

const branches = ref<GitBranches>({ local: [], remote: [], tracking: [] }),
  loading = ref(false),
  loadError = ref(""),
  streamDone = ref(false),
  selected = ref<GitGraphCommit | null>(null),
  // 分支筛选:"all" 显示所有分支;"current" 仅显示左侧列表中选中的分支(未选择时回退到当前检出的分支)
  filterValue = ref("all"),
  selectedBranch = ref(""),
  // 搜索:匹配提交信息 / hash / 作者
  searchQuery = ref(""),
  // 视图切换:graph = 提交图谱;analysis = 数据分析(全量历史统计面板),每次进入默认图谱,不持久化
  viewMode = ref<"graph" | "analysis">("graph"),
  // 分析面板懒激活:首次切入才挂载,之后保持存活,避免来回切换反复全量统计
  analysisActivated = ref(false),
  analysisPanel = ref<InstanceType<typeof GitAnalysisPanel> | null>(null);

watch(viewMode, (v) => {
  if (v === "analysis") {
    analysisActivated.value = true;
  }
});

/** 头部刷新按当前视图分发:图谱重新流式加载;分析重新统计 */
function onRefresh() {
  if (viewMode.value === "analysis") {
    analysisPanel.value?.reload();
  } else {
    load();
  }
}

const currentBranch = computed(() => project.value?.git?.branch ?? ""),
  ROW_H = 32,
  LANE_W = 16,
  GRAPH_PAD = 4,
  // 流式批次大小(后端钳制 50..2000)
  BATCH_SIZE = 500;

// --- 增量泳道布局:push 就地追加,批次到达后 triggerRef 触发视图更新 ---
let layouter = createGraphLayouter();
const nodes = shallowRef<GraphNodeLayout[]>(layouter.nodes),
  edges = shallowRef<GraphEdgeLayout[]>([]),
  laneCount = ref(1),
  totalCount = computed(() => nodes.value.length),
  /** 图形区自然宽度:泳道间距固定,空间不足时表格横向滚动或裁剪图谱列,而不是压缩泳道 */
  graphWidth = computed(() => laneCount.value * LANE_W + GRAPH_PAD * 2),
  // --- 虚拟列表:只渲染可视窗口内的行与连线 ---
  // 不用 vueuse 的 wrapperProps(它按"流式行 + marginTop 偏移"设计);
  // 本页行与 SVG 均按 row * ROW_H 绝对定位,容器用全高占位
  {
    list: visibleNodes,
    containerProps,
    scrollTo,
  } = useVirtualList(nodes, {
    itemHeight: ROW_H,
    overscan: 10,
  }),
  startIndex = computed(() => visibleNodes.value[0]?.index ?? 0),
  endIndex = computed(() => visibleNodes.value[visibleNodes.value.length - 1]?.index ?? 0),
  { width: containerWidth } = useElementSize(containerProps.ref),
  { colWidths, graphColWidth, graphClipPath, descColWidth, totalWidth, startColResize } =
    useGitGraphColumnSizing(containerWidth, graphWidth),
  // --- 分支筛选 ---
  /** 筛选目标分支:左侧选中的分支,未选择时回退到当前检出的分支 */
  resolvedFilterBranch = computed(() => selectedBranch.value || currentBranch.value),
  /** 后端修订范围参数:"current" 且有目标分支时按分支取日志,否则 --all 含远程 */
  graphParams = computed(() => {
    if (filterValue.value === "current" && resolvedFilterBranch.value) {
      return { branches: [resolvedFilterBranch.value] as string[] | null };
    }
    return { branches: null as string[] | null };
  }),
  filterLabel = computed(() => {
    if (filterValue.value === "current") {
      return resolvedFilterBranch.value || t("git.graph.filterCurrent");
    }
    return t("git.graph.filterAll");
  }),
  // --- 标签(从已加载提交的引用装饰中收集) ---
  tags = computed(() => {
    const seen: string[] = [];
    for (const n of nodes.value) {
      for (const r of n.commit.refs) {
        if (isTag(r)) {
          const name = tagName(r);
          if (!seen.includes(name)) {
            seen.push(name);
          }
        }
      }
    }
    return seen;
  }),
  hasSidebar = computed(
    () =>
      branches.value.local.length > 0 || branches.value.remote.length > 0 || tags.value.length > 0,
  ),
  /** 左侧分支/标签列表整体折叠(持久化) */
  sidebarOpen = useLocalStorage("repomeow:graph-sidebar-open", true),
  mainRowEl = ref<HTMLElement | null>(null),
  { detailOpen, effectiveDetailWidth, startDetailResize } = useGitGraphDetailSizing(
    hasSidebar,
    sidebarOpen,
    mainRowEl,
  ),
  // --- 搜索 ---
  searchResults = computed<GitGraphCommit[]>(() => {
    const q = searchQuery.value.trim().toLowerCase();
    if (!q) {
      return [];
    }
    const out: GitGraphCommit[] = [];
    for (const n of nodes.value) {
      const c = n.commit;
      if (
        c.subject.toLowerCase().includes(q) ||
        c.hash.toLowerCase().includes(q) ||
        c.author.toLowerCase().includes(q)
      ) {
        out.push(c);
        if (out.length >= 20) {
          break;
        }
      }
    }
    return out;
  }),
  matchHashes = computed(() => new Set(searchResults.value.map((c) => c.hash)));

// --- 流式加载 ---
// 递增序号使过期流的批次被丢弃(切换筛选/项目时旧流不污染新数据)
let loadSeq = 0;

function publishLayout() {
  nodes.value = layouter.nodes;
  triggerRef(nodes);
  edges.value = layouter.edges();
  laneCount.value = layouter.laneCount;
}

async function load(preserveView = false) {
  const currentProject = project.value;
  if (!currentProject) {
    return;
  }
  preserveView &&= streamDone.value;
  const seq = ++loadSeq,
    nextLayout = createGraphLayouter();
  loading.value = true;
  loadError.value = "";
  if (!preserveView) {
    streamDone.value = false;
    selected.value = null;
    layouter = nextLayout;
    publishLayout();
  }
  let autoLocated = false;

  // 分支列表先取先落,再据此校验筛选目标:日志的修订范围依赖它,且远程分支可能刚被
  // 删除(更新/prune 之后)。若与日志绑在同一个 Promise.all 里,坏修订会让新分支列表
  // 一起失败,侧栏继续显示已删除的分支与旧图谱。列表失败不阻断日志(沿用旧列表)。
  const preparation = await prepareGraphLoad(
    () => cmd<GitBranches>("list_git_branches", { path: currentProject.path }),
    branches.value,
    filterValue.value,
    selectedBranch.value,
  );
  if (seq !== loadSeq) {
    return;
  }
  if (preparation.branches) {
    branches.value = preparation.branches;
  }

  // 筛选目标失效(远端删除后被 prune):清空失效选择并回退到当前检出分支;
  // selectedBranch 的 watcher 会据此重新发起一次有效范围的加载。
  const { correction } = preparation;
  if (correction.dropped) {
    toast.info(t("git.graph.filterTargetGone", { name: correction.dropped }));
    selectedBranch.value = correction.branch;
    // 本次加载作废:selectedBranch 变化触发的新一轮加载会重新置 loading
    loading.value = false;
    return;
  }

  try {
    const channel = new Channel<GitGraphBatch>();
    channel.onmessage = (batch) => {
      if (seq !== loadSeq) {
        return;
      }
      nextLayout.push(batch.commits);
      if (!preserveView) {
        publishLayout();
      }
      // 重新激活时后台构建新图,完成后原子替换,不因清空列表丢失滚动和详情选择。
      if (batch.done && preserveView) {
        const scrollTop = containerProps.ref.value?.scrollTop ?? 0,
          hash = selected.value?.hash;
        layouter = nextLayout;
        publishLayout();
        selected.value = nextLayout.nodes.find((node) => node.commit.hash === hash)?.commit ?? null;
        void nextTick(() => {
          if (seq === loadSeq && containerProps.ref.value) {
            containerProps.ref.value.scrollTop = scrollTop;
          }
        });
      }
      // 主动切换筛选时自动定位到分支顶端,后台刷新不改变阅读位置。
      if (
        !preserveView &&
        !autoLocated &&
        filterValue.value === "current" &&
        selectedBranch.value
      ) {
        const tip = nextLayout.nodes.find((n) => n.commit.refs.includes(selectedBranch.value));
        if (tip) {
          autoLocated = true;
          locateNode(tip);
        }
      }
      if (batch.done) {
        streamDone.value = true;
        loading.value = false;
      }
    };
    await cmd("git_graph_log", {
      path: currentProject.path,
      ...graphParams.value,
      batchSize: BATCH_SIZE,
      onBatch: channel,
    });
  } catch (e) {
    if (seq === loadSeq) {
      if (preserveView) {
        toast.error(`${t("git.graph.loadFailed")}: ${String(e)}`);
      } else {
        loadError.value = String(e);
      }
      loading.value = false;
    }
  }
}

async function refreshCachedData() {
  await load(true);
  if (analysisActivated.value) {
    await analysisPanel.value?.reload();
  }
}
onProjectPageReactivated(refreshCachedData);

let unlistenGit: (() => void) | undefined,
  disposed = false;
onMounted(async () => {
  const unlisten = await onListen<GitProjectChangedPayload>("git://project-changed", (payload) => {
    if (
      active.value &&
      payload.head_changed &&
      project.value &&
      toForwardSlash(payload.path) === toForwardSlash(project.value.path)
    ) {
      void refreshCachedData();
    }
  });
  if (disposed) {
    unlisten();
  } else {
    unlistenGit = unlisten;
  }
});
onBeforeUnmount(() => {
  disposed = true;
  loadSeq++;
  unlistenGit?.();
});

// 切换项目时重置筛选与选择状态
watch(
  () => project.value?.id,
  () => {
    selectedBranch.value = "";
    filterValue.value = "all";
    searchQuery.value = "";
  },
);

watch([() => project.value?.id, filterValue], () => load(), { immediate: true });

// 筛选模式下切换左侧选中分支需要重新拉取该分支的日志
watch(selectedBranch, () => {
  if (filterValue.value === "current") {
    load();
  }
});

// --- 定位 ---
function locateNode(node: GraphNodeLayout) {
  // 定位是明确的「看这条提交」意图:详情已收起时一并展开
  const next = revealCommit(node.commit.hash);
  selected.value = node.commit;
  detailOpen.value = next.detailOpen;
  const el = containerProps.ref.value,
    viewRows = el ? Math.max(Math.floor(el.clientHeight / ROW_H), 1) : 10;
  scrollTo(Math.max(0, node.row - Math.floor(viewRows / 2)));
}

function locateCommit(commit: GitGraphCommit) {
  const node = layouter.nodes.find((n) => n.commit.hash === commit.hash);
  if (node) {
    locateNode(node);
  }
}

/** 定位分支顶端提交;尚未加载到时提示 */
function locateRef(name: string) {
  const node = layouter.nodes.find((n) => n.commit.refs.includes(name));
  if (node) {
    locateNode(node);
  } else {
    toast.info(t("git.graph.tipNotFound"));
  }
}

// ── ?commit=<sha> 定位(实体历史跳转):等流式加载完成后按完整/前缀 hash 定位 ──
function locateHash(hash: string) {
  const node = layouter.nodes.find((n) => n.commit.hash.startsWith(hash));
  if (node) {
    locateNode(node);
  } else {
    toast.info(t("git.graph.commitNotFound"));
  }
}

watch([() => route.query.commit, streamDone], ([hash, done]) => {
  if (typeof hash === "string" && hash && done) {
    locateHash(hash);
  }
});

function locateTag(tag: string) {
  const node = layouter.nodes.find((n) => n.commit.refs.some((r) => r === `tag: ${tag}`));
  if (node) {
    locateNode(node);
  }
}

/** 左侧点击分支:记为筛选目标分支;非筛选模式下定位其顶端提交(筛选模式由流式加载自动定位) */
function selectBranch(name: string) {
  selectedBranch.value = name;
  if (filterValue.value !== "current") {
    locateRef(name);
  }
}

const {
  askDeleteBranch,
  askDeleteRemoteBranch,
  branchOp,
  confirmDeleteBranch,
  conflictFiles,
  conflictOpen,
  deleteIsRemote,
  deleteNeedsForce,
  deleteOpen,
  deleteTarget,
  deleting,
  fetchRemoteBranch,
  pullBranch,
  pushBranch,
} = useGitGraphBranchActions(project, selectedBranch, load);

const branchAdminRef = ref<InstanceType<typeof GitBranchAdminDialogs> | null>(null);

function openMergeBranch(name: string) {
  branchAdminRef.value?.openMerge(name);
}

function openRenameBranch(name: string) {
  branchAdminRef.value?.openRename(name);
}

function onBranchRenamed(oldName: string, newName: string) {
  selectedBranch.value = branchAfterRename(selectedBranch.value, oldName, newName);
}

function onBranchAdminChanged() {
  // 分支引用可能变化而 HEAD 不变;显式刷新并保留滚动位置与详情选中态。
  load(true);
}

const compareDialogRef = ref<InstanceType<typeof GitCompareDialog> | null>(null);

function openCompare(refName: string) {
  compareDialogRef.value?.openCompare(refName, currentBranch.value || "HEAD");
}

const revertTarget = ref<{ hash: string; branch: string; path: string; subject: string } | null>(
    null,
  ),
  reverting = ref(false);
function askRevert(commit: GitGraphCommit) {
  if (!project.value || !currentBranch.value || reverting.value) {
    return;
  }
  revertTarget.value = {
    hash: commit.hash,
    subject: commit.subject,
    branch: currentBranch.value,
    path: project.value.path,
  };
}
async function doRevert() {
  const target = revertTarget.value;
  if (!target || target.path !== project.value?.path || reverting.value) {
    return;
  }
  reverting.value = true;
  try {
    await cmd("git_revert_commit", { path: target.path, hash: target.hash, branch: target.branch });
    toast.success(t("gitFiles.reverted"));
    onRefresh();
  } catch (e) {
    toast.error(String(e));
  } finally {
    reverting.value = false;
  }
}
function openCommitCompare(commit: GitGraphCommit) {
  openCompare(commit.hash);
}

function openTagCompare(tag: string) {
  // 明确限定 Tag 命名空间,避免同名分支导致 revparse 歧义。
  openCompare(`refs/tags/${tag}`);
}

/**
 * 右侧详情交互:
 * - 点另一条记录:选中并展开详情
 * - 点已选中的记录且详情展开:不取消选中,只收起详情(保留窄条与高亮)
 * - 点已选中的记录且详情已收起,或收起后点任意记录:展开详情
 */
function toggleSelect(commit: GitGraphCommit) {
  const next = toggleDetailByCommit(
    { selectedHash: selected.value?.hash ?? null, detailOpen: detailOpen.value },
    commit.hash,
  );
  selected.value = commit;
  detailOpen.value = next.detailOpen;
}

function isTag(refName: string) {
  return refName.startsWith("tag: ");
}
function tagName(refName: string) {
  return refName.slice(5);
}
</script>

<template>
  <div v-if="project" class="flex h-full flex-col">
    <GitGraphHeader
      v-model:search-query="searchQuery"
      v-model:filter-value="filterValue"
      v-model:view="viewMode"
      :project-name="project.name"
      :project-path="project.path"
      :search-results="searchResults"
      :filter-label="filterLabel"
      :resolved-filter-branch="resolvedFilterBranch"
      :total-count="totalCount"
      :loading="loading"
      @back="router.push(`/projects/${project.id}`)"
      @locate="locateCommit"
      @refresh="onRefresh"
    />

    <div v-show="viewMode === 'graph'" ref="mainRowEl" class="flex min-h-0 flex-1">
      <GitGraphSidebar
        v-if="hasSidebar"
        v-model:open="sidebarOpen"
        :branches="branches"
        :tags="tags"
        :current-branch="currentBranch"
        :selected-branch="selectedBranch"
        :branch-op="branchOp"
        @select-branch="selectBranch"
        @locate-tag="locateTag"
        @pull-branch="pullBranch"
        @push-branch="pushBranch"
        @compare-branch="openCompare"
        @compare-tag="openTagCompare"
        @merge-branch="openMergeBranch"
        @rename-branch="openRenameBranch"
        @delete-branch="askDeleteBranch"
        @fetch-remote-branch="fetchRemoteBranch"
        @fetch-all-remote-branches="fetchRemoteBranch('')"
        @delete-remote-branch="askDeleteRemoteBranch"
      />

      <div v-bind="containerProps" class="relative flex-1 overflow-auto">
        <div v-if="loading && !totalCount" class="flex h-full items-center justify-center">
          <Loader2 class="h-5 w-5 animate-spin text-muted-foreground" />
        </div>
        <div
          v-else-if="loadError"
          class="flex h-full flex-col items-center justify-center gap-3 text-sm text-muted-foreground"
        >
          <p>{{ t("git.graph.loadFailed") }}:{{ loadError }}</p>
          <Button variant="outline" size="sm" @click="load()">{{ t("git.graph.refresh") }}</Button>
        </div>
        <div
          v-else-if="streamDone && !totalCount"
          class="flex h-full items-center justify-center text-sm text-muted-foreground"
        >
          {{ t("git.graph.empty") }}
        </div>

        <GitGraphTable
          v-else
          :visible-nodes="visibleNodes"
          :edges="edges"
          :start-index="startIndex"
          :end-index="endIndex"
          :total-count="totalCount"
          :stream-done="streamDone"
          :selected-hash="selected?.hash"
          :match-hashes="matchHashes"
          :graph-width="graphWidth"
          :graph-col-width="graphColWidth"
          :graph-clip-path="graphClipPath"
          :desc-col-width="descColWidth"
          :total-width="totalWidth"
          :col-widths="colWidths"
          @select="toggleSelect"
          @compare="openCommitCompare"
          @revert="askRevert"
          @start-col-resize="startColResize"
          @reset-desc-width="colWidths.descDelta = 0"
        />
      </div>

      <!-- 右侧提交详情分栏:选中提交行时展示,拖拽分隔条调宽(把手以边线为中心);
           面板头部可折叠,折叠后保留窄条,点击窄条重新展开 -->
      <template v-if="selected">
        <template v-if="detailOpen">
          <div class="relative w-0 shrink-0">
            <div
              class="absolute inset-y-0 left-0 z-10 w-1.5 -translate-x-1/2 cursor-col-resize touch-none transition-colors hover:bg-primary/50"
              @pointerdown="startDetailResize"
            />
          </div>
          <aside class="shrink-0 border-l" :style="{ width: `${effectiveDetailWidth}px` }">
            <CommitDetailPanel
              :commit="selected"
              :project-path="project.path"
              @collapse="detailOpen = false"
            />
          </aside>
        </template>
        <!-- 折叠后的窄条:整条可点击重新展开 -->
        <button
          v-else
          class="flex w-8 shrink-0 items-start justify-center border-l pt-2.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
          :title="t('git.graph.toggleDetail')"
          @click="detailOpen = true"
        >
          <PanelRightOpen class="h-3.5 w-3.5" />
        </button>
      </template>
    </div>

    <!-- 数据分析视图:首次切入才挂载,之后保持存活;替换整个图谱主行(全宽仪表盘) -->
    <GitAnalysisPanel
      v-if="analysisActivated"
      v-show="viewMode === 'analysis'"
      ref="analysisPanel"
      class="min-h-0 flex-1"
      :path="project.path"
    />

    <GitBranchAdminDialogs
      ref="branchAdminRef"
      :project="project"
      @renamed="onBranchRenamed"
      @changed="onBranchAdminChanged"
    />

    <ConfirmDialog
      v-if="revertTarget"
      :open="true"
      :title="t('gitFiles.revert')"
      :description="
        t('gitFiles.revertHint', {
          branch: revertTarget.branch,
          commit: revertTarget.hash.slice(0, 8) + ' ' + revertTarget.subject,
        })
      "
      @update:open="
        (v) => {
          if (!v) revertTarget = null;
        }
      "
      @confirm="doRevert"
    />
    <GitCompareDialog
      ref="compareDialogRef"
      :project-path="project.path"
      :branches="branches"
      :tags="tags"
    />

    <!-- 拉取产生合并冲突时的解决引导(仅当前分支的 pull 可能出现) -->
    <ConflictDialog v-model:open="conflictOpen" :project="project" :conflicts="conflictFiles" />

    <!-- 删除分支确认:本地分支未合并时报错后切换为强制删除确认;
         远程分支走 push --delete,无 force 流程 -->
    <GitBranchDeleteDialog
      v-model:open="deleteOpen"
      :branch="deleteTarget"
      :remote="deleteIsRemote"
      :needs-force="deleteNeedsForce"
      :deleting="deleting"
      @confirm="confirmDeleteBranch"
    />
  </div>

  <div
    v-else
    class="flex h-full flex-col items-center justify-center gap-3 text-sm text-muted-foreground"
  >
    <p>{{ t("projects.detail.notFound") }}</p>
    <Button variant="outline" size="sm" @click="router.push('/')">{{
      t("projects.detail.backToListShort")
    }}</Button>
  </div>
</template>
