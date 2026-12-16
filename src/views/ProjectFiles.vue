<script setup lang="ts">
import { onCliDataChanged } from "@/lib/cli-sync";
import { computed, nextTick, onBeforeUnmount, onMounted, provide, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { openUrl } from "@tauri-apps/plugin-opener";
import { toast } from "vue-sonner";
import {
  ArrowLeft,
  Code,
  ExternalLink,
  Eye,
  FileQuestion,
  FolderTree,
  GitCommitHorizontal,
  History,
  WrapText,
} from "@lucide/vue";
import { useLocalStorage } from "@vueuse/core";
import type { ControlsConfig } from "vue-stream-markdown";
import SafeMarkdown from "@/components/markdown/SafeMarkdown.vue";
import { Button } from "@/components/ui/button";
import CommitDialog from "@/components/git/CommitDialog.vue";
import GitFileHistory from "@/components/git/GitFileHistory.vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import { DialogContent, DialogTitle } from "@/components/ui/dialog";
import GitFileActions from "@/components/git/GitFileActions.vue";
import GitIntegrationBar from "@/components/files/GitIntegrationBar.vue";
import GitLayerDiff from "@/components/files/GitLayerDiff.vue";
import { useGitFiles } from "@/composables/files/useGitFiles";
import type { GitLayer } from "@/lib/git-file-state";
import CodeViewer from "@/components/files/CodeViewer.vue";
import FindBar from "@/components/files/FindBar.vue";
import ProjectFilesSidebar from "@/components/files/ProjectFilesSidebar.vue";
import MdImage from "@/components/markdown/MdImage.vue";
import MdLink from "@/components/markdown/MdLink.vue";
import { MD_BASE_PATH_KEY, MD_ROOT_PATH_KEY } from "@/components/markdown/keys";
import ImageViewer from "@/components/files/ImageViewer.vue";
import VideoViewer from "@/components/files/VideoViewer.vue";
import { cmd, onListen } from "@/lib/tauri";
import { extOf, IMAGE_EXTS, isIgnoreRulePath, VIDEO_EXTS } from "@/lib/file-kind";
import { hasScheme, resolvePath, safeLinkHref } from "@/lib/markdown";
import { withVisibleMarkdownFrontmatter } from "@/lib/markdown-frontmatter";
import { openLocalPath, openPathWith, sortOpenWithOptions } from "@/lib/open-with";
import { createBeforeDownload, createTableCustomize } from "@/lib/markdown-download";
import { isInsidePath, toForwardSlash } from "@/lib/path";
import type { FindQuery } from "@/lib/text-search";
import { useProjectPageActive } from "@/composables/useProjectPageState";
import { useFileFind } from "@/composables/files/useFileFind";
import { useImagePreview } from "@/composables/files/useImagePreview";
import { useLazyProjectFiles } from "@/composables/files/useLazyProjectFiles";
import { useSettingsStore } from "@/stores/settings";
import { useProjectsStore } from "@/stores/projects";
import type { FilePreview, FilesTreeChangedPayload, Project } from "@/types";

const active = useProjectPageActive(),
  { t } = useI18n(),
  route = useRoute(),
  router = useRouter(),
  store = useProjectsStore(),
  settingsStore = useSettingsStore(),
  project = computed<Project | undefined>(() => {
    const id = Number(route.params.id);
    return Number.isFinite(id) ? store.getProjectById(id) : undefined;
  }),
  // ── 工作区跟随:与 ProjectDetail 同一 localStorage 键(projectId -> worktree 绝对路径) ──
  // 文件树/预览/搜索全部以当前工作区为根,未选择 worktree 时回退主工作区路径;
  // 选中的 worktree 已被删除时由详情页 WorktreeSwitcher 校验并重置该键
  worktreeSelection = useLocalStorage<Record<string, string>>("repomeow.worktree-selection", {}),
  rootPath = computed(() => {
    const id = project.value?.id;
    return (
      (id != null ? worktreeSelection.value[String(id)] : undefined) ?? project.value?.path ?? ""
    );
  }),
  // ── 选中与预览 ──────────────────────────────────────────────────────────────
  selected = ref<string | null>(null),
  {
    listError,
    listLoading,
    refreshDirs,
    refreshDescendants,
    revealPath,
    rootEmpty,
    toggleFolder,
    visibleRows,
  } = useLazyProjectFiles({ rootPath, selected });

const {
    files: changes,
    operation,
    byPath,
    refresh: refreshChanges,
    schedule: scheduleChanges,
    error: gitError,
    loading: gitLoading,
  } = useGitFiles(rootPath, active),
  historyOpen = ref(false),
  commitOpen = ref(false),
  openingCommit = ref(false),
  commitProject = ref<Project | null>(null),
  gitLayer = ref<GitLayer | null>(null),
  currentChange = computed(() => byPath.value.get(selected.value ?? ""));

// 文件页也可直接提交。切到关联工作树时不要把它的 Git 状态写进主项目。
async function openCommit() {
  const current = project.value,
    path = rootPath.value;
  if (!current || !path || openingCommit.value) {
    return;
  }
  openingCommit.value = true;
  try {
    const target = current.path === path ? current : { ...current, path, git: null };
    await store.refreshGitStatus(target, { force: true, recheck: true });
    if (active.value && rootPath.value === path) {
      commitProject.value = target;
      commitOpen.value = true;
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    openingCommit.value = false;
  }
}
function selectPreview(path: string, layer: GitLayer | null = null) {
  selected.value = path;
  gitLayer.value = layer;
}
watch(currentChange, (file) => {
  if (gitLayer.value && (!file?.[gitLayer.value] || file.conflicted)) {
    gitLayer.value = null;
  }
});
function afterGitWrite() {
  void refreshChanges();
  previewRevision.value++;
  refreshDirs(null);
}
async function openFileFromSearch(path: string) {
  gitLayer.value = null;
  selected.value = path;
  leftView.value = "tree";
  await revealPath(path);
}

const previewError = ref(false),
  // 选中文件已被移动/删除(预览失败或树变更时经存在性复核确认)
  previewGone = ref(false),
  previewText = ref<string | null>(null),
  // 当前 previewText 所属文件(与 text 同步赋值/清空):区分「选中了什么」与「内容就位没有」,
  // 旧文件残留内容不得进新文件的渲染分支(代码→MD 切换闪旧文本即此因)
  previewPath = ref<string | null>(null),
  previewTruncated = ref(false),
  previewBinary = ref(false);
let previewSeq = 0;

// 根路径变化(切项目/切工作区)时清掉选中与在途预览:旧工作区的文件在新根下无意义,
// 序号递增作废旧根的在途读取,防止其内容回填到新工作区视图
watch(rootPath, () => {
  selected.value = null;
  historyOpen.value = false;
  commitOpen.value = false;
  commitProject.value = null;
  gitLayer.value = null;
  previewSeq++;
});

const MD_EXTS = new Set(["md", "markdown"]),
  // 图片预览公共逻辑(与 ResourceSkillPreview 共用):asset 直显 + svg 预览/源码切换
  { selectedExt, isImage, isSvg, svgMode, svgSource, imageSrc, onSelectImage, isVideo, videoSrc } =
    useImagePreview(selected, (path) => (project.value ? resolvePath(rootPath.value, path) : null)),
  isMarkdown = computed(() => MD_EXTS.has(selectedExt.value));

// 切换文件不显示 loading:本地读取很快,loading 只会闪烁;
// 保留旧内容直到新内容就位(序号防串台),仅错误/二进制等状态标记随切换即清
const previewRevision = ref(0);
watch([selected, svgSource, previewRevision], async ([path]) => {
  const mySeq = ++previewSeq;
  previewError.value = false;
  previewGone.value = false;
  previewBinary.value = false;
  previewTruncated.value = false;
  if (!path || !project.value) {
    previewText.value = null;
    previewPath.value = null;
    return;
  }
  const selExt = extOf(path);
  if ((IMAGE_EXTS.has(selExt) && !svgSource.value) || VIDEO_EXTS.has(selExt)) {
    previewText.value = null; // 图片/视频走 asset 协议直显,不读内容(svg 源码模式除外)
    previewPath.value = null;
    return;
  }
  try {
    const res = await cmd<FilePreview>("read_file_preview", {
      root: rootPath.value,
      relPath: path,
    });
    if (mySeq !== previewSeq) {
      return;
    }
    if (res.text === null) {
      previewText.value = null;
      previewPath.value = null;
      previewBinary.value = true;
    } else {
      previewText.value = res.text;
      previewPath.value = path;
      previewTruncated.value = res.truncated;
    }
  } catch (e) {
    if (mySeq !== previewSeq) {
      return;
    }
    previewText.value = null;
    previewPath.value = null;
    // 路径类错误(文件被移动/删除/无权限读取):复核存在性,确认不存在给明确提示,
    // 仍存在则按通用加载失败展示
    const code = (e as { code?: string }).code;
    if (code === "invalid_path" || code === "io_error") {
      try {
        const exists = await cmd<boolean>("project_file_exists", {
          root: rootPath.value,
          relPath: path,
        });
        if (mySeq !== previewSeq) {
          return;
        }
        if (!exists) {
          previewGone.value = true;
          refreshDirs(new Set([parentDirOf(path), path]));
          return;
        }
      } catch {
        if (mySeq !== previewSeq) {
          return;
        }
        // 复核请求本身失败:按通用错误展示
      }
    }
    previewError.value = true;
  }
});

// ── 代码视图:CodeMirror 只读查看(行号/折叠/语法高亮/换行由 CodeViewer 承担) ───
const mdMode = ref<"rendered" | "source">("rendered"),
  // 代码自动换行(持久化),经 prop 驱动 CodeViewer 的 lineWrapping 热切换
  codeWrap = useLocalStorage("repomeow:files-code-wrap", false),
  /** 是否以代码视图展示(Markdown 渲染模式下不显示代码) */
  codeVisible = computed(
    () =>
      !gitLayer.value &&
      previewText.value !== null &&
      !(isMarkdown.value && mdMode.value === "rendered"),
  );

// ── 在编辑器中打开当前文件(用设置里的默认打开方式,与提交详情面板同一逻辑) ──
async function openSelectedInIde() {
  const path = selected.value;
  if (!path) {
    return;
  }
  const option = sortOpenWithOptions(
    settingsStore.openWithOrder,
    settingsStore.customOpenWith,
  ).find((candidate) => candidate.id === settingsStore.defaultOpenWith);
  if (!option) {
    return;
  }
  try {
    await openPathWith(option, resolvePath(rootPath.value, path));
  } catch (e) {
    toast.error(String(e));
  }
}

/** Markdown 渲染分支可否使用当前内容:残留内容须本身来自 md 文件——
 *  代码文件的旧文本以 MD 渲染会闪现错内容,等待新内容期间显示空白(md→md 仍保留旧文防闪) */
const mdRenderable = computed(
    () => previewPath.value !== null && MD_EXTS.has(extOf(previewPath.value)),
  ),
  // ── 搜索:左栏全文搜索面板 + 文件内查找条 ─────────────────────────────────────
  codeViewer = ref<InstanceType<typeof CodeViewer> | null>(null),
  findBarRef = ref<InstanceType<typeof FindBar> | null>(null),
  sidebarRef = ref<InstanceType<typeof ProjectFilesSidebar> | null>(null),
  leftView = ref<"tree" | "search" | "git">("tree");
watch(changes, (files) => {
  if (!files && leftView.value === "git") {
    leftView.value = "tree";
  }
});

// ── 文件树变更监听:后端递归 notify + 去抖,事件驱动增量刷新(不轮询) ──────────
let watchedRoot: string | null = null;

async function syncTreeWatch(root: string) {
  if (watchedRoot === root) {
    return;
  }
  if (watchedRoot) {
    const old = watchedRoot;
    watchedRoot = null;
    cmd("unwatch_project_files", { root: old }).catch(() => {});
  }
  if (!root) {
    return;
  }
  try {
    await cmd("watch_project_files", { root });
    watchedRoot = root;
  } catch {
    // 监听安装失败(权限/平台限制)静默降级:文件树退化为不自动刷新
  }
}

watch(rootPath, (root) => void syncTreeWatch(root), { immediate: true });

function parentDirOf(path: string): string {
  const idx = path.lastIndexOf("/");
  return idx === -1 ? "" : path.slice(0, idx);
}

/** 选中文件可能已被删除/移动:复核存在性,确认后给出「文件已不存在」提示并刷新所在目录 */
async function verifySelectedExists(path: string) {
  const mySeq = previewSeq;
  try {
    const exists = await cmd<boolean>("project_file_exists", {
      root: rootPath.value,
      relPath: path,
    });
    if (exists || mySeq !== previewSeq || selected.value !== path) {
      return;
    }
    previewSeq++; // 作废在途读取,残留内容不得回填
    previewText.value = null;
    previewPath.value = null;
    previewGone.value = true;
    refreshDirs(new Set([parentDirOf(path), path]));
  } catch {
    // 复核失败保持现状,不打扰当前预览
  }
}

let unlistenTreeChanged: (() => void) | null = null;
onMounted(async () => {
  unlistenTreeChanged = await onListen<FilesTreeChangedPayload>(
    "files://tree-changed",
    (payload) => {
      if (toForwardSlash(payload.root) !== toForwardSlash(rootPath.value)) {
        return;
      }
      if (active.value && changes.value !== null) {
        scheduleChanges();
      }
      if (payload.paths.length === 0) {
        // 大规模变更/事件丢失:全量刷新并复核选中文件
        refreshDirs(null);
        if (selected.value) {
          void verifySelectedExists(selected.value);
        }
        return;
      }
      const dirs = new Set<string>();
      for (const p of payload.paths) {
        dirs.add(parentDirOf(p));
        dirs.add(p); // 变更对象本身可能是目录:其子树缓存同样作废
      }
      refreshDirs(dirs);
      // 根层 ignore 规则文件(.gitignore/.ignore)决定**全部后代**的 ignored(灰显)口径,
      // 但 refreshDirs 对根层只重列根层自身,深层会停在旧口径:连带重列已缓存的下级目录
      if (payload.paths.some((p) => parentDirOf(p) === "" && isIgnoreRulePath(p))) {
        refreshDescendants("");
      }
      const sel = selected.value;
      if (sel && payload.paths.includes(sel) && active.value) {
        previewRevision.value++;
      } else if (sel && payload.paths.some((p) => sel.startsWith(`${p}/`))) {
        void verifySelectedExists(sel);
      }
    },
  );
});
onBeforeUnmount(() => {
  unlistenTreeChanged?.();
  if (watchedRoot) {
    cmd("unwatch_project_files", { root: watchedRoot }).catch(() => {});
    watchedRoot = null;
  }
});

const {
    closeFind,
    findCase,
    findIndex,
    findInvalid,
    findOpen,
    findRegex,
    findStep,
    findText,
    findTotal,
    findWord,
    onFindToggle,
    openFind,
  } = useFileFind({ codeViewer, codeVisible, findBarRef, previewText }),
  // ── 全文搜索结果跳转:打开文件并定位到命中行 ──────────────────────────────────
  pendingJump = ref<{ path: string; line: number; query: FindQuery } | null>(null);

function onSearchOpen(path: string, line: number, query: FindQuery) {
  gitLayer.value = null;
  selected.value = path;
  // 渲染态(Markdown/SVG)没有代码视图,强制源码模式保证可定位
  if (MD_EXTS.has(extOf(path))) {
    mdMode.value = "source";
  }
  onSelectImage(path);
  pendingJump.value = { path, line, query };
  tryJump();
}

function tryJump() {
  const j = pendingJump.value;
  // 目标文件内容就位(previewPath 对上)才跳,防止在残留文本上定位到错误位置
  if (!j || selected.value !== j.path || !codeVisible.value || previewPath.value !== j.path) {
    return;
  }
  pendingJump.value = null;
  const cv = codeViewer.value;
  if (!cv) {
    return;
  }
  // 文件内跑同一查询,优先精确定位到命中行上的匹配;行上无匹配退化到行首
  const ranges = cv.runFind(j.query),
    idx = ranges.findIndex((r) => r.line === j.line);
  if (idx >= 0) {
    findTotal.value = ranges.length;
    findIndex.value = cv.gotoMatch(idx);
  } else {
    cv.revealLine(j.line);
  }
}

watch([selected, previewText, codeVisible], () => void nextTick(tryJump), { flush: "post" });

// ── 快捷键:Ctrl+F 文件内查找 / Ctrl+Shift+F 全文搜索 / F3 与 Esc ────────────
function onKeydown(e: KeyboardEvent) {
  if (!active.value) {
    return;
  }
  const key = e.key.toLowerCase();
  if (e.ctrlKey && key === "f") {
    if (e.shiftKey) {
      e.preventDefault();
      leftView.value = "search";
      sidebarRef.value?.focusSearch();
    } else if (codeVisible.value) {
      e.preventDefault();
      openFind();
    }
  } else if (e.key === "F3" || (e.ctrlKey && key === "g")) {
    if (findOpen.value) {
      e.preventDefault();
      findStep(e.shiftKey ? -1 : 1);
    }
  } else if (e.key === "Escape" && findOpen.value) {
    closeFind();
  }
}

onMounted(() => window.addEventListener("keydown", onKeydown));
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));

// ── Markdown 渲染 ────────────────────────────────────────────────────────────
// 相对路径图片/链接的解析基准 = 文件所在目录
const mdBasePath = computed(() =>
  project.value && selected.value
    ? resolvePath(rootPath.value, selected.value.split("/").slice(0, -1).join("/") || ".")
    : rootPath.value,
);
provide(MD_BASE_PATH_KEY, () => mdBasePath.value);
provide(MD_ROOT_PATH_KEY, () => rootPath.value);

const mdContent = computed(() => withVisibleMarkdownFrontmatter(previewText.value ?? "")),
  mdComponents = {
    img: MdImage,
    a: MdLink,
  },
  controls: ControlsConfig = {
    table: {
      copy: true,
      download: true,
      fullscreen: true,
      customize: createTableCustomize(t),
    },
    code: { copy: true, collapse: true },
  },
  beforeDownload = createBeforeDownload(t),
  // 阻止库把 shadcn 变量内联成非法色值,MD 主题交给 CSS 层
  detachedThemeEl = document.createElement("div"),
  themeElement = () => detachedThemeEl;

/** 渲染态链接点击:外链交给系统浏览器,相对路径用系统默认程序打开 */
async function onBodyClick(e: MouseEvent) {
  const a = (e.target as HTMLElement).closest("a");
  if (!a) {
    return;
  }
  // MdLink 已按协议白名单过滤,这里再过一遍 safeLinkHref 兜底(防其他来源的 <a>)
  const href = safeLinkHref(a.getAttribute("href"));
  e.preventDefault();
  if (!href || href.startsWith("#")) {
    return;
  }
  try {
    // safeLinkHref 放行后即只剩白名单协议(http/https/mailto),可安全交系统浏览器
    if (hasScheme(href)) {
      await openUrl(href);
    } else {
      const resolved = resolvePath(mdBasePath.value, href);
      // Markdown 链接来自不可信仓库内容:仅允许打开项目根内的路径,防止
      // 绝对路径链接把本机任意文件交给系统默认程序
      if (!isInsidePath(rootPath.value, resolved)) {
        return;
      }
      await openLocalPath(resolved);
    }
  } catch {
    // 目标不存在等情况静默忽略
  }
}

// ── 左栏宽度拖拽 ────────────────────────────────────────────────────────────
const treeWidth = useLocalStorage("repomeow:files-tree-w", 280),
  TREE_MIN_W = 180,
  TREE_MAX_W = 560;

function startTreeResize(e: PointerEvent) {
  e.preventDefault();
  const startX = e.clientX,
    startW = treeWidth.value,
    onMove = (ev: PointerEvent) => {
      treeWidth.value = Math.min(TREE_MAX_W, Math.max(TREE_MIN_W, startW + ev.clientX - startX));
    },
    onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
  // 触屏拖动被系统取消时只有 pointercancel、没有 pointerup,不接住会一直挂着
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onUp);
}

onCliDataChanged(["file"], async () => {
  refreshDirs(null);
  previewRevision.value++;
});
</script>

<template>
  <div v-if="project" class="flex h-full flex-col">
    <header class="flex shrink-0 items-center gap-2 border-b px-4 py-3">
      <Button
        variant="ghost"
        size="icon"
        class="h-8 w-8 shrink-0"
        :title="t('files.back')"
        @click="router.push(`/projects/${project.id}`)"
      >
        <ArrowLeft class="h-4 w-4" />
      </Button>
      <FolderTree class="h-4 w-4 shrink-0 text-muted-foreground" />
      <span class="min-w-0 flex-1 truncate text-sm font-medium" :title="rootPath">
        {{ project.name }}
      </span>
      <Button
        v-if="changes?.length && !operation"
        size="sm"
        variant="outline"
        :disabled="openingCommit || changes.some((file) => file.conflicted)"
        @click="openCommit"
        ><GitCommitHorizontal class="size-3.5" />{{ t("git.actions.commit") }} ({{
          changes.length
        }})</Button
      >
    </header>
    <CommitDialog v-if="commitProject" :project="commitProject" v-model:open="commitOpen" />
    <Dialog v-if="selected" v-model:open="historyOpen">
      <DialogContent class="flex h-[88vh] w-[94vw] flex-col p-3 pt-9 sm:max-w-[94vw]">
        <DialogTitle class="sr-only">{{ t("gitFiles.history") }}</DialogTitle>
        <GitFileHistory :root="rootPath" :file-path="selected" @changed="afterGitWrite" />
      </DialogContent>
    </Dialog>

    <GitIntegrationBar
      v-if="operation"
      :key="rootPath + operation"
      :root="rootPath"
      :operation="operation"
      :conflicts="changes?.filter((f) => f.conflicted).length ?? 0"
      @changed="afterGitWrite"
      @show="leftView = 'git'"
    />
    <div class="flex min-h-0 flex-1">
      <!-- 左侧:文件树 / 全文搜索 / Git 变动 -->
      <div
        class="flex h-full min-h-0 shrink-0 flex-col border-r"
        :style="{ width: `${treeWidth}px` }"
      >
        <ProjectFilesSidebar
          ref="sidebarRef"
          v-model:view="leftView"
          :changes="changes"
          :by-path="byPath"
          :git-loading="gitLoading"
          :git-error="gitError"
          :layer="gitLayer"
          @git-changed="afterGitWrite"
          @git-select="selectPreview"
          @git-refresh="refreshChanges"
          :empty="rootEmpty"
          :error="listError"
          :loading="listLoading"
          :root="rootPath"
          :rows="visibleRows"
          :selected="selected"
          @open="onSearchOpen"
          @open-file="openFileFromSearch"
          @select="selectPreview"
          @toggle="toggleFolder"
        />
      </div>

      <!-- 拖拽条 -->
      <div
        class="w-1.5 shrink-0 cursor-col-resize touch-none transition-colors hover:bg-primary/50"
        @pointerdown="startTreeResize"
      />

      <!-- 右侧预览 -->
      <div class="flex h-full min-h-0 min-w-0 flex-1 flex-col">
        <div class="flex shrink-0 items-center gap-2 border-b px-3 py-2">
          <span
            class="min-w-0 flex-1 truncate text-sm text-muted-foreground"
            :title="selected ?? undefined"
          >
            {{ selected ?? t("files.selectHint") }}
          </span>
          <div
            v-if="currentChange && !currentChange.conflicted"
            class="flex shrink-0 items-center gap-1"
          >
            <Button v-if="gitLayer" size="xs" variant="ghost" @click="gitLayer = null">{{
              t("gitFiles.preview")
            }}</Button>
            <Button
              v-if="currentChange.index"
              size="xs"
              :variant="gitLayer === 'index' ? 'secondary' : 'ghost'"
              @click="gitLayer = 'index'"
              >{{ t("gitFiles.index") }}</Button
            >
            <Button
              v-if="currentChange.worktree"
              size="xs"
              :variant="gitLayer === 'worktree' ? 'secondary' : 'ghost'"
              @click="gitLayer = 'worktree'"
              >{{
                t(currentChange.worktree === "?" ? "gitFiles.untracked" : "gitFiles.worktree")
              }}</Button
            >
          </div>
          <Button
            v-if="changes && selected"
            size="icon"
            class="size-7 shrink-0"
            variant="ghost"
            :title="t('gitFiles.history')"
            :aria-label="t('gitFiles.history')"
            @click="historyOpen = true"
            ><History class="size-4"
          /></Button>
          <GitFileActions
            v-if="currentChange"
            :root="rootPath"
            :file="currentChange"
            @changed="afterGitWrite"
          />
          <div
            v-if="!gitLayer && isMarkdown && previewText !== null"
            class="flex shrink-0 items-center gap-1"
          >
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7"
              :class="mdMode === 'rendered' ? 'bg-accent' : ''"
              :title="t('files.rendered')"
              @click="mdMode = 'rendered'"
            >
              <Eye class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7"
              :class="mdMode === 'source' ? 'bg-accent' : ''"
              :title="t('files.source')"
              @click="mdMode = 'source'"
            >
              <Code class="h-3.5 w-3.5" />
            </Button>
          </div>
          <div v-if="!gitLayer && isSvg" class="flex shrink-0 items-center gap-1">
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7"
              :class="svgMode === 'preview' ? 'bg-accent' : ''"
              :title="t('files.rendered')"
              @click="svgMode = 'preview'"
            >
              <Eye class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7"
              :class="svgMode === 'source' ? 'bg-accent' : ''"
              :title="t('files.source')"
              @click="svgMode = 'source'"
            >
              <Code class="h-3.5 w-3.5" />
            </Button>
          </div>
          <Button
            v-if="codeVisible"
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :class="codeWrap ? 'bg-accent' : ''"
            :title="t('files.wrap')"
            @click="codeWrap = !codeWrap"
          >
            <WrapText class="h-3.5 w-3.5" />
          </Button>
          <Button
            v-if="selected"
            variant="ghost"
            size="icon"
            class="h-7 w-7 shrink-0"
            :title="t('files.openInIde')"
            @click="openSelectedInIde"
          >
            <ExternalLink class="h-3.5 w-3.5" />
          </Button>
        </div>

        <div
          v-if="!gitLayer && previewTruncated"
          class="shrink-0 border-b bg-muted/50 px-3 py-1.5 text-xs text-muted-foreground"
        >
          {{ t("files.truncated") }}
        </div>

        <!-- 文件内查找条(Ctrl+F) -->
        <FindBar
          v-if="findOpen && codeVisible"
          ref="findBarRef"
          v-model:text="findText"
          :modes="{ caseSensitive: findCase, wholeWord: findWord, useRegex: findRegex }"
          :total="findTotal"
          :current="findIndex"
          :invalid="findInvalid"
          @toggle="onFindToggle"
          @next="findStep(1)"
          @prev="findStep(-1)"
          @close="closeFind"
        />

        <!-- 非代码分支(空态/错误/二进制/图片/MD 渲染):原生双向滚动容器 -->
        <GitLayerDiff
          v-if="gitLayer && currentChange"
          :root="rootPath"
          :file="currentChange"
          :layer="gitLayer"
        />
        <div v-else-if="!codeVisible" :key="selected ?? ''" class="min-h-0 flex-1 overflow-auto">
          <div
            v-if="!selected"
            class="flex h-full flex-col items-center justify-center gap-2 p-10 text-muted-foreground"
          >
            <FileQuestion class="h-8 w-8" />
            <p class="text-sm">{{ t("files.selectHint") }}</p>
          </div>
          <p v-else-if="previewGone" class="p-6 text-sm text-muted-foreground">
            {{ t("files.fileGone") }}
          </p>
          <p v-else-if="previewError" class="p-6 text-sm text-destructive">
            {{ t("files.loadFailed") }}
          </p>
          <p v-else-if="previewBinary" class="p-6 text-sm text-muted-foreground">
            {{ t("files.binary") }}
          </p>
          <VideoViewer v-else-if="isVideo" :src="videoSrc" :name="selected ?? undefined" />
          <ImageViewer
            v-else-if="isImage && !svgSource"
            :src="imageSrc"
            :svg="isSvg"
            :alt="selected ?? undefined"
          />
          <!-- md 内容未就位(残留文本来自非 md 文件)时短暂空白,防止上一个文件的文本被当 Markdown 渲染闪现 -->
          <div v-else-if="!mdRenderable" />
          <div v-else data-file-preview class="p-6 text-sm" @click="onBodyClick">
            <SafeMarkdown
              mode="static"
              :content="mdContent"
              :controls="controls"
              :components="mdComponents"
              :theme-element="themeElement"
              :locale="settingsStore.language"
              :before-download="beforeDownload"
            />
          </div>
        </div>
        <!-- 代码视图:CodeMirror 只读,行号/折叠/换行/滚动均由其自带能力承担;path 传 previewPath
             保证语言高亮与文本恒为同一文件(保留旧内容期间不会旧文本配新扩展名高亮) -->
        <CodeViewer
          v-else
          ref="codeViewer"
          :text="previewText ?? ''"
          :path="previewPath ?? ''"
          :wrap="codeWrap"
        />
      </div>
    </div>
  </div>

  <div
    v-else
    class="flex h-full flex-col items-center justify-center gap-3 text-sm text-muted-foreground"
  >
    <p>{{ t("projects.detail.notFound") }}</p>
    <Button variant="outline" size="sm" @click="router.push('/')">
      {{ t("projects.detail.backToListShort") }}
    </Button>
  </div>
</template>
