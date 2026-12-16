<script setup lang="ts">
import { toggleInSet } from "@/lib/utils";
import Dialog from "@/components/common/ProjectDialog.vue";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { useLocalStorage } from "@vueuse/core";
import {
  ChevronDown,
  FileDiff,
  FolderTree,
  List,
  Loader2,
  ShieldAlert,
  Sparkles,
  Square,
  TriangleAlert,
} from "@lucide/vue";
import { Button } from "@/components/ui/button";
import ScrollArea from "@/components/common/ScrollArea.vue";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import FileTreeList from "@/components/common/FileTreeList.vue";
import DiffViewer from "@/components/git/DiffViewer.vue";
import GitFileActions from "@/components/git/GitFileActions.vue";
import { generateCommitMessage } from "@/lib/ai";
import { statusClass } from "@/lib/git-status";
import { formatBytes } from "@/lib/format";
import {
  buildFileTree,
  flatFileRows,
  flattenVisibleTree,
  type FileTreeNode,
} from "@/lib/file-tree";
import { openPathWith, sortOpenWithOptions } from "@/lib/open-with";
import { baseName, cleanPath } from "@/lib/path";
import { cmd } from "@/lib/tauri";
import { useLatestRequest } from "@/composables/useLatestRequest";
import { useGitDiffLoader } from "@/composables/git/useGitDiffLoader";
import { useCommitAndPush } from "@/composables/git/useCommitAndPush";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import { commitDialogMessages } from "@/components/git/CommitDialog.locale";
import { hasCommitRisk, type GitCommitPreflight } from "@/components/git/commit-dialog";
import type { GitWorktreeFile, Project } from "@/types";

type RiskAction = "commit" | "push";

const { t } = useI18n({ inheritLocale: true, messages: commitDialogMessages }),
  props = defineProps<{ project: Project }>(),
  open = defineModel<boolean>("open", { required: true }),
  stagedMode = ref(false),
  store = useProjectsStore(),
  settings = useSettingsStore(),
  message = ref(""),
  submitting = ref(false),
  submittingAndPushing = ref(false),
  checking = ref(false),
  generating = ref(false);
let generateController: AbortController | null = null;
// 未跟踪文件默认勾选纳入本次提交
const includeUntracked = ref(true),
  git = computed(() => props.project.git),
  untrackedCount = computed(() => git.value?.untracked ?? 0),
  // --- 变更预览:默认折叠,点击展开后加载文件清单与单文件 diff(相对 HEAD,含未跟踪文件) ---
  showChanges = ref(false),
  preflight = ref<GitCommitPreflight | null>(null),
  riskConfirmOpen = ref(false),
  pendingRiskAction = ref<RiskAction | null>(null),
  files = ref<GitWorktreeFile[]>([]),
  filesLoading = ref(false),
  filesError = ref(""),
  selectedPath = ref<string | null>(null),
  {
    diff,
    loading: diffLoading,
    error: diffError,
    load: loadDiff,
    reset: resetDiff,
  } = useGitDiffLoader({ keepPrevious: true }),
  /** 忽略空白差异模式(与提交详情面板同键同源):none 不忽略 / eol 行尾 / change 空白数量变化 / all 全部空白 */
  ignoreWs = useLocalStorage<"none" | "eol" | "change" | "all">(
    "repomeow:commit-diff-ignore-ws",
    "none",
  ),
  // --- 文件勾选:可提交子集;未跟踪文件仅在勾选"包含未跟踪文件"时可提交 ---
  checkedPaths = ref(new Set<string>()),
  /** 用户主动取消勾选的路径:收起再展开重新拉取清单时保留取消意图(新出现的文件默认勾选) */
  deselectedPaths = ref(new Set<string>());

const hasConflicts = computed(
  () => (preflight.value?.conflicts.length ?? 0) > 0 || (git.value?.conflicted ?? 0) > 0,
);

/** 未勾选"包含未跟踪文件"时未跟踪文件不可提交(勾选框禁用) */
function fileCommittable(file: GitWorktreeFile) {
  return !file.untracked || includeUntracked.value;
}

const committableFiles = computed(() => files.value.filter(fileCommittable)),
  checkedFiles = computed(() =>
    committableFiles.value.filter((f) => checkedPaths.value.has(f.path)),
  ),
  allChecked = computed(
    () =>
      committableFiles.value.length > 0 &&
      checkedFiles.value.length === committableFiles.value.length,
  ),
  someChecked = computed(() => checkedFiles.value.length > 0),
  /** 本次实际会提交的变更数:展开过预览(清单已加载)时按勾选数计,否则按状态计数 */
  committable = computed(() => {
    if (filesLoading.value || filesError.value) {
      return 0;
    }
    if (stagedMode.value) {
      return files.value.length;
    }
    if (files.value.length) {
      return checkedFiles.value.length;
    }
    if (!git.value) {
      return 0;
    }
    return (
      git.value.staged + git.value.modified + (includeUntracked.value ? git.value.untracked : 0)
    );
  }),
  /** 勾选子集时提交的路径清单(重命名新旧路径一并传入);全选 / 未展开为 null,走后端全量语义 */
  checkedPayload = computed<string[] | null>(() => {
    if (stagedMode.value || !files.value.length || allChecked.value) {
      return null;
    }
    const out: string[] = [];
    for (const f of checkedFiles.value) {
      if (f.old_path) {
        out.push(f.old_path);
      }
      out.push(f.path);
    }
    return out;
  });

/** 勾选 / 取消一组路径,并同步记录取消意图(供重新加载清单时恢复) */
function setChecked(paths: string[], checked: boolean) {
  preflight.value = null;
  const nextChecked = new Set(checkedPaths.value),
    nextDeselected = new Set(deselectedPaths.value);
  for (const p of paths) {
    if (checked) {
      nextChecked.add(p);
      nextDeselected.delete(p);
    } else {
      nextChecked.delete(p);
      nextDeselected.add(p);
    }
  }
  checkedPaths.value = nextChecked;
  deselectedPaths.value = nextDeselected;
}

function toggleFileChecked(file: GitWorktreeFile) {
  setChecked([file.path], !checkedPaths.value.has(file.path));
}

function toggleAllChecked() {
  setChecked(
    committableFiles.value.map((f) => f.path),
    !allChecked.value,
  );
}

// "包含未跟踪文件"勾选联动:未跟踪文件随之取消 / 恢复;
// 取消不算用户主动反选(不记 deselected),恢复时仅补回未被主动取消的
watch(includeUntracked, (v) => {
  preflight.value = null;
  if (!files.value.length) {
    return;
  }
  const next = new Set(checkedPaths.value);
  for (const f of files.value) {
    if (!f.untracked) {
      continue;
    }
    if (v) {
      if (!deselectedPaths.value.has(f.path)) {
        next.add(f.path);
      }
    } else {
      next.delete(f.path);
    }
  }
  checkedPaths.value = next;
});

// --- 树形展示:按目录层级聚合,折叠状态记忆;行化(树形/平铺)走 file-tree 统一辅助 ---
// 平铺 / 树形切换与提交详情面板共用持久化键
const treeMode = useLocalStorage("repomeow:commit-files-tree", false),
  collapsedFolders = ref(new Set<string>()),
  fileTree = computed(() => buildFileTree(files.value)),
  treeRows = computed(() =>
    flattenVisibleTree(fileTree.value, collapsedFolders.value, {
      dim: fileDimmed,
      title: fileTitle,
    }),
  ),
  flatRows = computed(() =>
    flatFileRows(files.value, {
      name: flatName,
      dim: fileDimmed,
      title: fileTitle,
    }),
  );

function toggleFolder(fullPath: string) {
  collapsedFolders.value = toggleInSet(collapsedFolders.value, fullPath);
}

/** 目录节点勾选信息(仅统计可提交文件;total = 0 时勾选框禁用),paths 供整目录勾选 */
const folderInfo = computed(() => {
  const map = new Map<string, { all: boolean; some: boolean; total: number; paths: string[] }>(),
    walk = (
      node: FileTreeNode<GitWorktreeFile>,
    ): { checked: number; total: number; paths: string[] } => {
      let total = 0,
        checked = 0;
      const paths: string[] = [];
      if (node.file && fileCommittable(node.file)) {
        total = 1;
        checked = checkedPaths.value.has(node.file.path) ? 1 : 0;
        paths.push(node.file.path);
      }
      for (const c of node.children) {
        const r = walk(c);
        total += r.total;
        checked += r.checked;
        paths.push(...r.paths);
      }
      if (!node.file && node.children.length) {
        map.set(node.fullPath, {
          all: total > 0 && checked === total,
          some: checked > 0,
          total,
          paths,
        });
      }
      return { checked, total, paths };
    };
  for (const n of fileTree.value) {
    walk(n);
  }
  return map;
});

/** 目录勾选:全选则整目录取消,否则整目录选中(只影响可提交文件) */
function toggleFolderChecked(fullPath: string) {
  const info = folderInfo.value.get(fullPath);
  if (!info || info.total === 0) {
    return;
  }
  setChecked(info.paths, !info.all);
}

/** 未勾选"包含未跟踪文件"时未跟踪文件不纳入本次提交,列表中降透明度提示 */
function fileDimmed(file: GitWorktreeFile) {
  return file.untracked && !includeUntracked.value;
}

/** 行 title:重命名文件展示「旧路径 → 新路径」 */
function fileTitle(file: GitWorktreeFile) {
  return file.old_path ? `${file.old_path} → ${file.path}` : file.path;
}

/** 平铺模式只显示文件名(重命名带箭头);baseName 走 @/lib/path */
function flatName(file: GitWorktreeFile) {
  return file.old_path
    ? `${baseName(file.old_path)} → ${baseName(file.path)}`
    : baseName(file.path);
}

const selectedFile = computed(() => files.value.find((f) => f.path === selectedPath.value) ?? null),
  canOpenInIde = computed(() => !!selectedFile.value && selectedFile.value.status !== "D"),
  /** 并排是否适用:新增/删除文件一侧必然全空,强制逐行视图(与提交详情面板一致) */
  splitApplicable = computed(
    () => selectedFile.value?.status !== "A" && selectedFile.value?.status !== "D",
  ),
  filesRequest = useLatestRequest();

async function loadChanges() {
  const isCurrent = filesRequest.begin(),
    previousPath = selectedPath.value;
  filesLoading.value = true;
  filesError.value = "";
  preflight.value = null;
  files.value = [];
  selectedPath.value = null;
  resetDiff();
  try {
    const staged = stagedMode.value
      ? await cmd<GitCommitPreflight>("git_commit_preflight", {
          path: props.project.path,
          stagedOnly: true,
        })
      : null;
    const result =
      staged?.files ??
      (await cmd<GitWorktreeFile[]>("git_worktree_files", { path: props.project.path }));
    if (!isCurrent()) {
      return;
    }
    preflight.value = staged;
    files.value = result;
    // 可提交文件默认勾选;保留用户之前主动取消的选择(收起再展开不丢),新出现的文件默认勾选
    checkedPaths.value = new Set(
      committableFiles.value.filter((f) => !deselectedPaths.value.has(f.path)).map((f) => f.path),
    );
    // 默认选中第一个文件,直接展示 diff
    if (files.value.length) {
      void selectFile(files.value.find((file) => file.path === previousPath) ?? files.value[0]);
    }
  } catch (e) {
    if (isCurrent()) {
      filesError.value = String(e);
    }
  } finally {
    if (isCurrent()) {
      filesLoading.value = false;
    }
  }
}

/** 文件操作可能同时改变工作区和索引，原清单、Diff 与预检结论都必须重取。 */
async function handleFilesChanged() {
  await loadChanges();
  await store
    .refreshGitStatus(props.project, { force: true, recheck: true })
    .catch((e) => toast.error(String(e)));
}

async function selectFile(file: GitWorktreeFile, force = false) {
  if (!force && selectedPath.value === file.path && diff.value) {
    return;
  }
  selectedPath.value = file.path;
  await loadDiff(() =>
    cmd(stagedMode.value ? "git_layer_diff" : "git_worktree_file_diff", {
      staged: stagedMode.value,
      path: props.project.path,
      filePath: file.path,
      oldPath: file.old_path,
      ignoreWs: ignoreWs.value === "none" ? null : ignoreWs.value,
    }),
  );
}

// 忽略空白模式变化:按新模式重取当前文件 diff(行集会变)
watch(ignoreWs, () => {
  if (selectedFile.value) {
    void selectFile(selectedFile.value, true);
  }
});

/** 在 IDE 打开(默认编辑器;未跟踪文件工作区已存在,同样可打开) */
async function openFile(file: GitWorktreeFile) {
  const option = sortOpenWithOptions(settings.openWithOrder, settings.customOpenWith).find(
    (candidate) => candidate.id === settings.defaultOpenWith,
  );
  if (!option) {
    return;
  }
  try {
    await openPathWith(option, `${props.project.path}/${file.path}`);
  } catch (e) {
    toast.error(String(e));
  }
}

/** 展开 / 收起变更预览;每次展开重新拉取(工作区可能已变化) */
function toggleChanges() {
  showChanges.value = !showChanges.value;
  if (showChanges.value) {
    void loadChanges();
  }
}

// 每次打开时重置为初始状态(清空预览清单与取消记录,避免上次的勾选状态影响提交计数);
// message 不在此清空:AI 生成或手动输入的提交信息在关闭再打开后保留,仅提交成功后清空
watch(open, (v) => {
  riskConfirmOpen.value = false;
  pendingRiskAction.value = null;
  preflight.value = null;
  if (!v) {
    filesRequest.invalidate();
    resetDiff();
    filesLoading.value = false;
  }
  if (v) {
    stagedMode.value = false;
    filesError.value = "";
    includeUntracked.value = true;
    showChanges.value = false;
    files.value = [];
    checkedPaths.value = new Set();
    deselectedPaths.value = new Set();
  }
});

function switchMode() {
  stagedMode.value = !stagedMode.value;
  showChanges.value = true;
  void loadChanges();
}

async function performSubmit() {
  if (!message.value.trim() || committable.value === 0 || submitting.value) {
    return;
  }
  submitting.value = true;
  try {
    await store.commitChanges(
      props.project,
      message.value.trim(),
      includeUntracked.value,
      checkedPayload.value,
      stagedMode.value,
    );
    toast.success(t("git.commit.success"));
    message.value = "";
    open.value = false;
  } catch (e) {
    toast.error(String(e));
  } finally {
    submitting.value = false;
  }
}

async function checkAndSubmit(push: boolean) {
  if (submitting.value || checking.value) {
    return;
  }
  if (push && pendingPush.value) {
    await performSubmitAndPush();
    return;
  }
  if (!message.value.trim() || committable.value === 0 || hasConflicts.value) {
    return;
  }
  checking.value = true;
  const target = props.project.path,
    branch = git.value?.branch,
    selection = checkedPayload.value;
  try {
    const result = await cmd<GitCommitPreflight>("git_commit_preflight", {
      path: props.project.path,
      stagedOnly: stagedMode.value,
      includeUntracked: includeUntracked.value,
      paths: selection,
    });
    if (
      !open.value ||
      props.project.path !== target ||
      git.value?.branch !== branch ||
      selection !== checkedPayload.value
    ) {
      return;
    }
    preflight.value = result;
    if (result.conflicts.length) {
      toast.error(t("commitDialog.conflictTitle"));
      return;
    }
    if (!result.files.length) {
      toast.error(t(stagedMode.value ? "commitDialog.noStaged" : "commitDialog.noChanges"));
      return;
    }
    if (hasCommitRisk(result)) {
      pendingRiskAction.value = push ? "push" : "commit";
      riskConfirmOpen.value = true;
      return;
    }
    if (push) {
      await performSubmitAndPush();
    } else {
      await performSubmit();
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    checking.value = false;
  }
}

async function submit() {
  await checkAndSubmit(false);
}

const { pendingPush, run: commitAndPush } = useCommitAndPush(
  async (target) => {
    await store.commitChanges(
      target.project,
      message.value.trim(),
      includeUntracked.value,
      checkedPayload.value,
      stagedMode.value,
    );
    // 本地提交已落盘，即使推送失败也不能保留旧的提交信息和文件选择。
    message.value = "";
    files.value = [];
    checkedPaths.value = new Set();
    deselectedPaths.value = new Set();
    selectedPath.value = null;
    diff.value = null;
    preflight.value = null;
    showChanges.value = false;
  },
  (target) => store.pushRepository(target.project, target.branch ?? undefined),
  () => ({
    key: JSON.stringify([cleanPath(props.project.path), git.value?.branch ?? null]),
    project: props.project,
    branch: git.value?.branch ?? null,
  }),
);

async function performSubmitAndPush() {
  if (submitting.value) {
    return;
  }
  if (!pendingPush.value && (!message.value.trim() || committable.value === 0)) {
    return;
  }
  submitting.value = true;
  submittingAndPushing.value = true;
  try {
    await commitAndPush();
    toast.success(t("git.commit.submitAndPushSuccess"));
    open.value = false;
  } catch (e) {
    const detail = e instanceof Error ? e.message : String(e);
    if (pendingPush.value) {
      toast.error(t("git.commit.pushFailedAfterCommit"), { description: detail });
    } else {
      toast.error(detail);
    }
  } finally {
    submitting.value = false;
    submittingAndPushing.value = false;
  }
}

async function submitAndPush() {
  await checkAndSubmit(true);
}

async function confirmRiskSubmit() {
  const action = pendingRiskAction.value;
  pendingRiskAction.value = null;
  if (action === "push") {
    await performSubmitAndPush();
  } else if (action === "commit") {
    await performSubmit();
  }
}

/** AI 生成提交信息:严格跟随本次提交的未跟踪开关与文件勾选范围;生成中再次点击即取消 */
async function generate() {
  if (generating.value || committable.value === 0) {
    return;
  }
  generating.value = true;
  const controller = new AbortController();
  generateController = controller;
  try {
    const result = await generateCommitMessage(
      props.project,
      settings.language,
      includeUntracked.value,
      checkedPayload.value,
      controller.signal,
    );
    if (result != null) {
      message.value = result;
    }
  } catch (e) {
    if (!controller.signal.aborted) {
      toast.error(e instanceof Error ? e.message : String(e));
    }
  } finally {
    generating.value = false;
    generateController = null;
  }
}

function cancelGenerate() {
  generateController?.abort();
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :class="showChanges ? 'sm:max-w-4xl' : ''">
      <DialogHeader>
        <DialogTitle>{{ t("git.commit.title") }}</DialogTitle>
        <div class="flex items-center justify-between gap-3">
          <DialogDescription>{{
            t(stagedMode ? "commitDialog.description" : "git.commit.description")
          }}</DialogDescription>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            :disabled="generating || checking || submitting || filesLoading"
            @click="switchMode"
          >
            {{ t(stagedMode ? "commitDialog.allChangesMode" : "commitDialog.stagedMode") }}
          </Button>
        </div>
      </DialogHeader>
      <!-- min-w-0:DialogContent 是 grid,表单子项默认按 min-content 撑宽,
           diff 长行会把内容顶出对话框;置 0 后收缩链路生效(预览区 overflow-hidden,diff 自滚动) -->
      <form class="flex min-w-0 flex-col gap-4" @submit.prevent="submit">
        <div
          v-if="hasConflicts"
          class="rounded-md border border-destructive/40 bg-destructive/5 p-3 text-sm"
          role="alert"
        >
          <div class="flex items-start gap-2">
            <TriangleAlert class="mt-0.5 h-4 w-4 shrink-0 text-destructive" />
            <div class="min-w-0">
              <p class="font-medium text-destructive">{{ t("commitDialog.conflictTitle") }}</p>
              <p class="mt-1 text-xs text-muted-foreground">
                {{ t("commitDialog.conflictHint") }}
              </p>
              <ul
                v-if="preflight?.conflicts.length"
                class="mt-1 max-h-20 overflow-auto font-mono text-xs"
              >
                <li v-for="path in preflight.conflicts" :key="path">{{ path }}</li>
              </ul>
            </div>
          </div>
        </div>

        <div v-if="git" class="flex items-center gap-3 text-xs text-muted-foreground">
          <span>
            {{ t("git.staged") }}
            <span class="font-medium text-emerald-600">{{ git.staged }}</span>
          </span>
          <span>
            {{ t("git.modified") }}
            <span class="font-medium text-amber-600">{{ git.modified }}</span>
          </span>
          <span>
            {{ t("git.untracked") }}
            <span class="font-medium text-sky-600">{{ git.untracked }}</span>
          </span>
          <button
            type="button"
            class="ml-auto flex items-center gap-1 rounded-sm px-1.5 py-0.5 transition-colors hover:bg-accent hover:text-foreground"
            :title="t(showChanges ? 'git.commit.hideChanges' : 'git.commit.showChanges')"
            @click="toggleChanges"
          >
            <FileDiff class="h-3.5 w-3.5" />
            {{ t(showChanges ? "git.commit.hideChanges" : "git.commit.showChanges") }}
            <span v-if="!stagedMode && files.length && !allChecked">
              ({{ checkedFiles.length }}/{{ committableFiles.length }})
            </span>
            <ChevronDown
              class="h-3 w-3 transition-transform"
              :class="showChanges ? 'rotate-180' : ''"
            />
          </button>
        </div>

        <!-- 变更预览:文件列表 + 单文件 diff(默认折叠) -->
        <div v-if="showChanges" class="flex h-80 overflow-hidden rounded-md border">
          <!-- 文件列表 -->
          <div class="flex w-60 shrink-0 flex-col border-r">
            <div class="flex shrink-0 items-center gap-2 border-b px-3 py-1.5">
              <input
                v-if="!stagedMode"
                type="checkbox"
                class="h-3 w-3 shrink-0 accent-primary"
                :checked="allChecked"
                :indeterminate.prop="someChecked && !allChecked"
                :disabled="!committableFiles.length"
                :title="t('git.commit.selectAll')"
                @change="toggleAllChecked"
              />
              <span class="min-w-0 flex-1 text-xs font-medium text-muted-foreground">
                {{ t("git.graph.detail.filesCount", { count: files.length }) }}
              </span>
              <button
                type="button"
                class="shrink-0 rounded-sm p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                :title="t(treeMode ? 'git.graph.detail.showFlat' : 'git.graph.detail.showTree')"
                @click="treeMode = !treeMode"
              >
                <List v-if="treeMode" class="h-3.5 w-3.5" />
                <FolderTree v-else class="h-3.5 w-3.5" />
              </button>
            </div>
            <ScrollArea class="min-h-0 flex-1 py-1">
              <div v-if="filesLoading" class="flex min-h-24 items-center justify-center">
                <Loader2 class="h-4 w-4 animate-spin text-muted-foreground" />
              </div>
              <p v-else-if="filesError" class="px-3 py-2 text-xs text-destructive">
                {{ t("git.graph.detail.filesLoadFailed") }}:{{ filesError }}
              </p>
              <p v-else-if="!files.length" class="px-3 py-2 text-xs text-muted-foreground">
                {{ t(stagedMode ? "commitDialog.noStaged" : "git.graph.detail.emptyFiles") }}
              </p>

              <!-- 平铺:只显示文件名,完整路径放 title -->
              <FileTreeList
                v-else-if="!treeMode"
                size="sm"
                flat
                :rows="flatRows"
                :selected="selectedPath"
                @select="(row) => selectFile(row.data!)"
              >
                <template #leading="{ row }">
                  <input
                    v-if="!stagedMode"
                    type="checkbox"
                    class="h-3 w-3 shrink-0 accent-primary"
                    :checked="checkedPaths.has(row.data!.path)"
                    :disabled="!fileCommittable(row.data!)"
                    :title="t('git.commit.includeFile')"
                    @click.stop
                    @change="toggleFileChecked(row.data!)"
                  />
                  <span
                    class="w-3 shrink-0 font-mono font-semibold"
                    :class="statusClass(row.data!.untracked ? 'U' : row.data!.status)"
                  >
                    {{ row.data!.untracked ? "U" : row.data!.status }}
                  </span>
                </template>
                <template #trailing="{ row }">
                  <span
                    v-if="row.data!.additions != null"
                    class="shrink-0 text-green-600 dark:text-green-400"
                  >
                    +{{ row.data!.additions }}
                  </span>
                  <span
                    v-if="row.data!.deletions != null"
                    class="shrink-0 text-red-600 dark:text-red-400"
                  >
                    -{{ row.data!.deletions }}
                  </span>
                </template>
              </FileTreeList>

              <!-- 树形:按目录层级聚合 -->
              <FileTreeList
                v-else
                size="sm"
                :rows="treeRows"
                :selected="selectedPath"
                @select="(row) => selectFile(row.data!)"
                @toggle="(row) => toggleFolder(row.fullPath)"
              >
                <template #leading="{ row }">
                  <input
                    v-if="row.isDir && !stagedMode"
                    type="checkbox"
                    class="h-3 w-3 shrink-0 accent-primary"
                    :checked="folderInfo.get(row.fullPath)?.all ?? false"
                    :indeterminate.prop="
                      (folderInfo.get(row.fullPath)?.some ?? false) &&
                      !(folderInfo.get(row.fullPath)?.all ?? false)
                    "
                    :disabled="!folderInfo.get(row.fullPath)?.total"
                    :title="t('git.commit.selectAll')"
                    @click.stop
                    @change="toggleFolderChecked(row.fullPath)"
                  />
                  <template v-else-if="!row.isDir">
                    <input
                      v-if="!stagedMode"
                      type="checkbox"
                      class="h-3 w-3 shrink-0 accent-primary"
                      :checked="checkedPaths.has(row.data!.path)"
                      :disabled="!fileCommittable(row.data!)"
                      :title="t('git.commit.includeFile')"
                      @click.stop
                      @change="toggleFileChecked(row.data!)"
                    />
                    <span
                      class="w-3 shrink-0 font-mono font-semibold"
                      :class="statusClass(row.data!.untracked ? 'U' : row.data!.status)"
                    >
                      {{ row.data!.untracked ? "U" : row.data!.status }}
                    </span>
                  </template>
                </template>
                <template #trailing="{ row }">
                  <template v-if="row.data">
                    <span
                      v-if="row.data.additions != null"
                      class="shrink-0 text-green-600 dark:text-green-400"
                    >
                      +{{ row.data.additions }}
                    </span>
                    <span
                      v-if="row.data.deletions != null"
                      class="shrink-0 text-red-600 dark:text-red-400"
                    >
                      -{{ row.data.deletions }}
                    </span>
                  </template>
                </template>
              </FileTreeList>
            </ScrollArea>
          </div>

          <div class="flex min-w-0 flex-1 flex-col">
            <div v-if="selectedFile" class="flex shrink-0 justify-end border-b px-2 py-1">
              <GitFileActions
                :root="project.path"
                :file="selectedFile"
                @changed="handleFilesChanged"
              />
            </div>
            <DiffViewer
              v-model:ignore-ws="ignoreWs"
              :diff="diff"
              :file-path="selectedPath"
              :loading="diffLoading"
              :error="diffError"
              :split-applicable="splitApplicable"
              :can-open-ide="canOpenInIde"
              @open-ide="selectedFile && openFile(selectedFile)"
            />
          </div>
        </div>

        <div class="flex flex-col gap-1.5">
          <div class="flex items-center justify-between">
            <label class="text-sm font-medium">{{ t("git.commit.messageLabel") }}</label>
            <Button
              v-if="!stagedMode"
              type="button"
              variant="ghost"
              size="icon"
              class="h-7 w-7 text-muted-foreground hover:text-foreground"
              :title="generating ? t('git.commit.cancelGenerate') : t('git.commit.generate')"
              :disabled="committable === 0"
              @click="generating ? cancelGenerate() : generate()"
            >
              <Square v-if="generating" class="h-3 w-3 fill-current" />
              <Sparkles v-else class="h-3.5 w-3.5" />
            </Button>
          </div>
          <textarea
            v-model="message"
            rows="3"
            :placeholder="t('git.commit.messagePlaceholder')"
            class="w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
            autofocus
            @keydown.enter.ctrl.prevent="submit"
          />
        </div>
        <label
          v-if="!stagedMode"
          class="flex w-fit items-center gap-2 text-sm"
          :class="untrackedCount === 0 ? 'cursor-not-allowed opacity-50' : 'cursor-pointer'"
        >
          <input
            v-model="includeUntracked"
            type="checkbox"
            :disabled="untrackedCount === 0"
            class="h-3.5 w-3.5 accent-primary"
          />
          {{ t("git.commit.includeUntracked") }}
          <span class="text-xs text-muted-foreground">({{ untrackedCount }})</span>
        </label>
        <p v-if="pendingPush" class="text-sm text-muted-foreground" role="status">
          {{ t("git.commit.pendingPushHint") }}
        </p>
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            :disabled="
              submitting ||
              checking ||
              (!pendingPush && (!message.trim() || committable === 0 || hasConflicts))
            "
            @click="submitAndPush"
          >
            {{
              submittingAndPushing
                ? pendingPush
                  ? t("git.commit.retryingPush")
                  : t("git.commit.submittingAndPushing")
                : pendingPush
                  ? t("git.commit.retryPush")
                  : t("git.commit.submitAndPush")
            }}
          </Button>
          <Button
            type="submit"
            :disabled="
              !message.trim() || committable === 0 || hasConflicts || submitting || checking
            "
          >
            {{
              submitting && !submittingAndPushing
                ? t("git.commit.submitting")
                : t("git.actions.commit")
            }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>

  <ConfirmDialog
    v-model:open="riskConfirmOpen"
    :title="t('commitDialog.riskConfirmTitle')"
    :description="t('commitDialog.riskConfirmDescription')"
    :confirm-text="
      t(pendingRiskAction === 'push' ? 'commitDialog.confirmPush' : 'commitDialog.confirmCommit')
    "
    @confirm="confirmRiskSubmit"
  >
    <div v-if="preflight" class="max-h-48 space-y-3 overflow-auto text-xs">
      <div v-if="preflight.sensitive_files.length">
        <p class="mb-1 font-medium">
          <ShieldAlert class="mr-1 inline h-3.5 w-3.5 text-amber-600" />
          {{ t("commitDialog.sensitiveFiles") }}
        </p>
        <ul class="space-y-0.5 font-mono text-muted-foreground">
          <li v-for="path in preflight.sensitive_files" :key="path">{{ path }}</li>
        </ul>
      </div>
      <div v-if="preflight.large_files.length">
        <p class="mb-1 font-medium">
          {{ t("commitDialog.largeFiles") }}
          (≥ {{ formatBytes(preflight.large_file_threshold) }})
        </p>
        <ul class="space-y-0.5 font-mono text-muted-foreground">
          <li v-for="file in preflight.large_files" :key="file.path">
            {{ file.path }} ({{ formatBytes(file.size) }})
          </li>
        </ul>
      </div>
    </div>
  </ConfirmDialog>
</template>
