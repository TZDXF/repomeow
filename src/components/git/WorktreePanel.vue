<script setup lang="ts">
import { SelectContent } from "@/components/common/project-floating-content";
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, ref, watch } from "vue";
import { useElementSize } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  ArrowUpToLine,
  Copy,
  FolderGit2,
  GitBranch,
  GitBranchPlus,
  GitMerge,
  Loader2,
  RefreshCw,
  Trash2,
  TriangleAlert,
  Undo2,
} from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import WorktreeGraph from "@/components/git/WorktreeGraph.vue";
import { ellipsizePathMiddle, worktreeCompactLabel } from "@/components/git/worktree-compact";
import { copyToClipboard } from "@/lib/utils";
import WorktreeOpsDialogs from "@/components/git/WorktreeOpsDialogs.vue";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import type { GitBranches, GitWorktree, Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{
    project: Project;
    worktrees: GitWorktree[];
    loading: boolean;
    /** 详情页当前选中的工作区路径(列表/树形图上高亮),null = 主工作区 */
    activePath?: string | null;
    /** 右侧栏紧凑模式:无外 margin、纵向双行行卡片、限高滚动 */
    compact?: boolean;
  }>(),
  emit = defineEmits<{ changed: [rows?: GitWorktree[]]; refresh: [] }>(),
  store = useProjectsStore(),
  settings = useSettingsStore(),
  branches = ref<GitBranches>({ local: [], remote: [], tracking: [] }),
  // --- 新建 worktree 弹窗 ---
  createOpen = ref(false),
  createError = ref<string | null>(null),
  /** new = 新建分支挂载;existing = 挂载已有分支 */
  branchMode = ref<"new" | "existing">("new"),
  newBranch = ref(""),
  existingBranch = ref(""),
  baseBranch = ref(""),
  dirPath = ref(""),
  /** 用户手动改过目录后不再随分支名联动 */
  dirTouched = ref(false),
  creating = ref(false),
  // --- 合并/变基确认(对话框与执行逻辑在 WorktreeOpsDialogs,此处仅持有状态标记) ---
  opsRef = ref<InstanceType<typeof WorktreeOpsDialogs> | null>(null),
  /** 变基(按 worktree 路径标记进行中/中断),与树形图行状态联动 */
  rebasingPath = ref<string | null>(null),
  rebaseInterruptedPath = ref<string | null>(null),
  aborting = ref(false),
  // --- 删除确认 ---
  removeTarget = ref<GitWorktree | null>(null),
  removeForce = ref(false),
  removeDeleteBranch = ref(false),
  removing = ref(false),
  currentBranch = computed(() => props.project.git?.branch ?? null);

/** 远程分支去掉远端名前缀: "origin/team/x" -> "team/x" */
function remoteShortName(remote: string) {
  return remote.slice(remote.indexOf("/") + 1);
}

// 已被某个 worktree 检出的分支名(挂载已有分支时不可再选)
const checkedOutBranches = computed(() => {
    return new Set(props.worktrees.map((w) => w.branch).filter((b): b is string => !!b));
  }),
  // 可挂载的已有分支:本地/远程均排除已被检出的。远程分支全量列出——本地与远程
  // 可能不同步,同名时两者是不同提交,由用户选择挂载哪一侧(后端按远程语义对齐)
  attachableLocal = computed(() =>
    branches.value.local.filter((b) => !checkedOutBranches.value.has(b)),
  ),
  attachableRemote = computed(() =>
    branches.value.remote.filter((r) => !checkedOutBranches.value.has(remoteShortName(r))),
  ),
  /** 当前选定的挂载分支名(用于目录模板联动与提交校验);
   * 远程引用(origin/x)落地后的本地名是去掉首段前缀的部分 */
  effectiveBranch = computed(() => {
    if (branchMode.value === "new") {
      return newBranch.value.trim();
    }
    const b = existingBranch.value;
    if (!b) {
      return "";
    }
    return branches.value.local.includes(b) ? b : remoteShortName(b);
  });

// 展开新建表单时:基点默认当前分支,目录按设置模板预填
watch(createOpen, async (v, _, onCleanup) => {
  if (!v) {
    return;
  }
  createError.value = null;
  branchMode.value = "new";
  baseBranch.value = currentBranch.value ?? "";
  existingBranch.value = "";
  dirTouched.value = false;
  dirPath.value = applyTemplate(effectiveBranch.value);
  let cancelled = false;
  onCleanup(() => {
    cancelled = true;
  });
  try {
    const list = await store.listBranches(props.project);
    if (!cancelled) {
      branches.value = list;
    }
  } catch (error) {
    if (!cancelled) {
      toast.error(String(error));
    }
  }
});

// 分支名变化且目录未被手动修改时,同步模板中的 {branch}
watch(effectiveBranch, (name) => {
  if (!dirTouched.value) {
    dirPath.value = applyTemplate(name);
  }
});

function applyTemplate(branch: string) {
  return settings.worktreeDirTemplate.replace("{branch}", branch.trim().replace(/\//g, "-"));
}

function setCreateOpen(open: boolean) {
  // 提交中不允许 Esc/遮罩关闭,避免创建状态不可见;创建失败保持打开且不丢输入
  if (!open && creating.value) {
    return;
  }
  createOpen.value = open;
}

function openRemove(w: GitWorktree) {
  removeTarget.value = w;
  removeForce.value = false;
  removeDeleteBranch.value = false;
}

function isActiveWorktree(w: GitWorktree) {
  return w.is_main ? !props.activePath || props.activePath === w.path : props.activePath === w.path;
}

function rebaseTitle(w: GitWorktree) {
  return (w.base_behind ?? 0) > 0
    ? t("git.worktree.rebaseUpdates", { count: w.base_behind })
    : t("git.worktree.rebase");
}

const compactListEl = ref<HTMLElement | null>(null),
  { width: compactListWidth } = useElementSize(compactListEl),
  /** 按列表实际像素宽折算等宽字符预算,避免 CSS truncate 再切掉已保留的末尾目录名 */
  compactPathMaxLen = computed(() =>
    compactListWidth.value > 0 ? Math.max(18, Math.floor((compactListWidth.value - 38) / 6.6)) : 34,
  );

/** 主工作区置顶,其余保持后端返回顺序(稳定排序) */
const compactWorktrees = computed(() =>
  [...props.worktrees].sort((a, b) => Number(b.is_main) - Number(a.is_main)),
);

async function create() {
  const isNew = branchMode.value === "new",
    name = isNew ? newBranch.value.trim() : existingBranch.value,
    dir = dirPath.value.trim();
  if (!name || !dir || creating.value) {
    return;
  }
  creating.value = true;
  createError.value = null;
  try {
    const current = currentBranch.value,
      startPoint =
        isNew && baseBranch.value && baseBranch.value !== current ? baseBranch.value : undefined;
    const rows = await store.addWorktree(props.project, dir, name, {
      createBranch: isNew,
      startPoint,
      // 新建分支时记录创建来源(默认即当前分支),供合并/变基默认回到来源分支
      baseBranch: isNew ? baseBranch.value || (current ?? undefined) : undefined,
    });
    toast.success(t("git.worktree.created", { name: effectiveBranch.value || name }));
    emit("changed", rows);
    createOpen.value = false;
    newBranch.value = "";
  } catch (e) {
    const message = e && typeof e === "object" && "message" in e ? String(e.message) : String(e);
    createError.value = message;
    toast.error(message);
  } finally {
    creating.value = false;
  }
}

async function abortRebase(w: GitWorktree) {
  if (aborting.value) {
    return;
  }
  aborting.value = true;
  try {
    await store.abortRebase(props.project, w.path);
    rebaseInterruptedPath.value = null;
    toast.success(t("git.worktree.aborted"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    aborting.value = false;
  }
}

/** 主工作区合并冲突进行中时提供兜底中止入口 */
async function abortMerge() {
  if (aborting.value) {
    return;
  }
  aborting.value = true;
  try {
    await store.abortMerge(props.project);
    toast.success(t("git.worktree.aborted"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    aborting.value = false;
  }
}

async function remove() {
  const w = removeTarget.value;
  if (!w || removing.value) {
    return;
  }
  removing.value = true;
  try {
    const rows = await store.removeWorktree(props.project, w.path, {
      force: removeForce.value,
      deleteBranch: removeDeleteBranch.value,
      branch: w.branch,
    });
    toast.success(t("git.worktree.removed"));
    emit("changed", rows);
    removeTarget.value = null;
  } catch (e) {
    toast.error(String(e));
  } finally {
    removing.value = false;
  }
}
</script>

<template>
  <section
    class="min-w-0 overflow-hidden border bg-card text-card-foreground shadow-sm"
    :class="compact ? 'rounded-xl' : 'mx-6 mt-5 rounded-2xl'"
  >
    <header
      class="flex items-center border-b"
      :class="compact ? 'gap-2 px-2.5 py-2' : 'flex-wrap gap-2 px-4 py-3'"
    >
      <div
        class="flex shrink-0 items-center justify-center bg-primary/10 text-primary"
        :class="compact ? 'size-6 rounded-lg' : 'size-8 rounded-xl'"
      >
        <FolderGit2 :class="compact ? 'size-3.5' : 'size-4'" />
      </div>
      <h2 class="truncate font-semibold" :class="compact ? 'text-xs' : 'text-sm'">
        {{ t("git.worktree.title") }}
      </h2>
      <Badge
        v-if="worktrees.length"
        variant="secondary"
        class="shrink-0 font-normal"
        :class="compact ? 'px-1.5 text-[10px]' : ''"
      >
        {{ t("git.worktree.count", { count: worktrees.length }) }}
      </Badge>
      <div class="ml-auto flex shrink-0 items-center" :class="compact ? 'gap-0.5' : 'gap-1'">
        <Button
          variant="ghost"
          :size="compact ? 'icon-xs' : 'icon-sm'"
          :title="t('common.refresh')"
          :aria-label="t('common.refresh')"
          :disabled="loading || creating || removing"
          @click="emit('refresh')"
        >
          <RefreshCw class="size-3.5" :class="{ 'animate-spin': loading }" />
        </Button>
        <Button
          :variant="compact ? 'ghost' : 'outline'"
          :size="compact ? 'icon-xs' : 'sm'"
          :title="t('git.worktree.create')"
          :aria-label="t('git.worktree.create')"
          data-testid="worktree-create-open"
          @click="setCreateOpen(true)"
        >
          <GitBranchPlus class="size-3.5" />
          <span v-if="!compact">{{ t("git.worktree.create") }}</span>
        </Button>
      </div>
    </header>

    <div class="grid min-w-0 grid-cols-1" :class="compact ? 'gap-2 p-2' : 'gap-3 p-4'">
      <!-- 主工作区合并冲突进行中:提供中止入口 -->
      <div
        v-if="(project.git?.conflicted ?? 0) > 0"
        class="flex items-center gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 text-xs"
        :class="compact ? 'px-2 py-1.5' : 'px-3 py-2'"
      >
        <TriangleAlert class="h-3.5 w-3.5 shrink-0 text-amber-500" />
        <span class="min-w-0 flex-1">{{ t("git.worktree.mergeConflictPending") }}</span>
        <Button
          variant="outline"
          size="xs"
          class="shrink-0"
          :disabled="aborting"
          @click="abortMerge"
        >
          <Undo2 class="h-3 w-3" />
          {{ t("git.worktree.abortMerge") }}
        </Button>
      </div>

      <div
        v-if="loading && !worktrees.length"
        class="flex items-center justify-center gap-2 text-xs text-muted-foreground"
        :class="compact ? 'py-3' : 'py-6'"
      >
        <Loader2 class="h-3.5 w-3.5 animate-spin" />
        {{ t("common.loading") }}
      </div>

      <!-- 紧凑模式:扁平双行卡片列表,主工作区置顶,限高内部滚动且无横向滚动 -->
      <ul
        v-else-if="compact && worktrees.length"
        ref="compactListEl"
        data-testid="worktree-compact-list"
        class="flex max-h-56 min-w-0 flex-col gap-1.5 overflow-x-hidden overflow-y-auto"
      >
        <li
          v-for="w in compactWorktrees"
          :key="w.path"
          data-testid="worktree-compact-item"
          class="flex min-w-0 flex-col gap-1 rounded-lg border px-2 py-1.5"
          :class="
            isActiveWorktree(w) ? 'border-primary/60 bg-primary/5' : w.is_main ? 'bg-muted/30' : ''
          "
        >
          <div class="flex min-w-0 items-start justify-between gap-1.5">
            <div class="flex min-w-0 flex-1 flex-wrap items-center gap-x-1.5 gap-y-1">
              <span class="inline-flex min-w-0 items-center gap-1">
                <FolderGit2 v-if="w.is_main" class="size-3.5 shrink-0 text-muted-foreground" />
                <GitBranch v-else class="size-3.5 shrink-0 text-muted-foreground" />
                <span
                  class="line-clamp-2 min-w-0 text-xs font-medium leading-4 [overflow-wrap:anywhere]"
                  :title="w.branch ?? worktreeCompactLabel(w)"
                  data-testid="worktree-branch-label"
                >
                  {{ worktreeCompactLabel(w) }}
                </span>
              </span>
              <Badge
                v-if="w.is_main"
                variant="secondary"
                class="h-[18px] shrink-0 px-1.5 py-0 text-[10px] font-normal leading-none"
              >
                {{ t("git.worktree.main") }}
              </Badge>
              <Badge
                v-if="isActiveWorktree(w)"
                class="h-[18px] shrink-0 px-1.5 py-0 text-[10px] font-normal leading-none"
              >
                {{ t("git.worktree.current") }}
              </Badge>
              <Badge
                v-if="w.missing"
                variant="outline"
                class="h-[18px] shrink-0 border-amber-500/50 px-1.5 py-0 text-[10px] font-normal leading-none text-amber-600"
                :title="t('git.worktree.missingHint')"
              >
                {{ t("git.worktree.missing") }}
              </Badge>
              <Badge
                v-if="w.detached"
                variant="outline"
                class="h-[18px] shrink-0 px-1.5 py-0 text-[10px] font-normal leading-none"
              >
                {{ t("git.worktree.detached") }}
              </Badge>
            </div>
            <div v-if="!w.is_main" class="flex shrink-0 items-center gap-0.5">
              <Button
                variant="ghost"
                size="icon-xs"
                :disabled="!w.branch || w.missing"
                :title="t('git.worktree.mergeBack')"
                :aria-label="t('git.worktree.mergeBack')"
                @click.stop="opsRef?.openMerge(w)"
              >
                <GitMerge class="size-3.5" />
              </Button>
              <Button
                v-if="rebaseInterruptedPath === w.path"
                variant="ghost"
                size="icon-xs"
                class="text-amber-600"
                :disabled="aborting"
                :title="t('git.worktree.abortRebase')"
                :aria-label="t('git.worktree.abortRebase')"
                @click.stop="abortRebase(w)"
              >
                <Undo2 class="size-3.5" />
              </Button>
              <Button
                v-else
                variant="ghost"
                :size="(w.base_behind ?? 0) > 0 ? 'xs' : 'icon-xs'"
                :class="(w.base_behind ?? 0) > 0 ? 'h-6 gap-0.5 px-1' : ''"
                :disabled="!w.branch || w.missing || rebasingPath === w.path"
                :title="rebaseTitle(w)"
                :aria-label="rebaseTitle(w)"
                @click.stop="opsRef?.openRebase(w)"
              >
                <Loader2 v-if="rebasingPath === w.path" class="size-3.5 animate-spin" />
                <template v-else>
                  <ArrowUpToLine
                    class="size-3.5"
                    :class="(w.base_behind ?? 0) > 0 ? 'text-amber-600' : ''"
                  />
                  <span
                    v-if="(w.base_behind ?? 0) > 0"
                    class="text-[10px] font-medium leading-none text-amber-600"
                  >
                    {{ w.base_behind }}
                  </span>
                </template>
              </Button>
              <Button
                variant="ghost"
                size="icon-xs"
                class="text-destructive"
                :title="t('git.worktree.remove')"
                :aria-label="t('git.worktree.remove')"
                @click.stop="openRemove(w)"
              >
                <Trash2 class="size-3.5" />
              </Button>
            </div>
          </div>
          <div class="flex min-w-0 items-center gap-1">
            <p
              class="min-w-0 flex-1 truncate font-mono text-[11px] leading-[18px] text-muted-foreground"
              :title="w.path"
              data-testid="worktree-path"
            >
              {{ ellipsizePathMiddle(w.path, compactPathMaxLen) }}
            </p>
            <Button
              variant="ghost"
              size="icon-xs"
              class="size-4 shrink-0 rounded text-muted-foreground"
              :title="t('git.worktree.copyPath')"
              :aria-label="t('git.worktree.copyPath')"
              @click.stop="copyToClipboard(w.path)"
            >
              <Copy class="size-3" />
            </Button>
          </div>
        </li>
      </ul>

      <div v-else-if="!compact && worktrees.length" class="max-h-80 overflow-auto">
        <div class="min-w-[460px]">
          <WorktreeGraph
            :worktrees="worktrees"
            :active-path="activePath ?? null"
            :rebasing-path="rebasingPath"
            :rebase-interrupted-path="rebaseInterruptedPath"
            :aborting="aborting"
            @merge="(w) => opsRef?.openMerge(w)"
            @rebase="(w) => opsRef?.openRebase(w)"
            @abort-rebase="abortRebase"
            @remove="openRemove"
            @create="setCreateOpen(true)"
          />
        </div>
      </div>
      <div
        v-else
        class="flex items-center justify-between gap-2 text-xs text-muted-foreground"
        :class="compact ? 'px-1 py-1' : ''"
      >
        <span v-if="compact">{{ t("git.worktree.empty") }}</span>
        <Button :variant="compact ? 'ghost' : 'outline'" size="sm" @click="emit('refresh')">
          {{ t("common.retry") }}
        </Button>
      </div>
    </div>
  </section>

  <!-- 新建 worktree 弹窗:不再在卡片内部展开行内表单 -->
  <Dialog :open="createOpen" @update:open="setCreateOpen">
    <DialogContent class="sm:max-w-md" :aria-describedby="undefined">
      <DialogHeader>
        <DialogTitle>{{ t("git.worktree.create") }}</DialogTitle>
      </DialogHeader>
      <form v-if="createOpen" class="grid gap-3" @submit.prevent="create">
        <p
          v-if="createError"
          role="alert"
          class="rounded-md bg-destructive/10 px-2.5 py-1.5 text-xs text-destructive"
        >
          {{ createError }}
        </p>
        <div class="grid grid-cols-2 gap-3">
          <label class="flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground">
            {{ t("git.worktree.sourceLabel") }}
            <Select v-model="branchMode">
              <SelectTrigger class="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="new">{{ t("git.worktree.sourceNew") }}</SelectItem>
                <SelectItem value="existing">{{ t("git.worktree.sourceExisting") }}</SelectItem>
              </SelectContent>
            </Select>
          </label>
          <label
            v-if="branchMode === 'new'"
            class="flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground"
          >
            {{ t("git.worktree.branchLabel") }}
            <Input
              v-model="newBranch"
              :placeholder="t('git.worktree.branchPlaceholder')"
              autofocus
            />
          </label>
          <label v-else class="flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground">
            {{ t("git.worktree.existingBranchLabel") }}
            <Select v-model="existingBranch">
              <SelectTrigger class="w-full">
                <SelectValue :placeholder="t('git.worktree.existingBranchLabel')" />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup v-if="attachableLocal.length">
                  <SelectLabel>{{ t("git.branch.local") }}</SelectLabel>
                  <SelectItem v-for="b in attachableLocal" :key="b" :value="b">
                    {{ b }}
                  </SelectItem>
                </SelectGroup>
                <SelectGroup v-if="attachableRemote.length">
                  <SelectLabel>{{ t("git.branch.remote") }}</SelectLabel>
                  <SelectItem v-for="r in attachableRemote" :key="r" :value="r">
                    {{ r }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </label>
          <label
            v-if="branchMode === 'new'"
            class="col-span-2 flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground"
          >
            {{ t("git.worktree.baseLabel") }}
            <Select v-model="baseBranch">
              <SelectTrigger class="w-full">
                <SelectValue :placeholder="t('git.worktree.baseLabel')" />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectLabel>{{ t("git.branch.local") }}</SelectLabel>
                  <SelectItem v-for="b in branches.local" :key="b" :value="b">
                    {{ b }}
                  </SelectItem>
                </SelectGroup>
                <SelectGroup v-if="branches.remote.length">
                  <SelectLabel>{{ t("git.branch.remote") }}</SelectLabel>
                  <SelectItem v-for="r in branches.remote" :key="r" :value="r">
                    {{ r }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
          </label>
        </div>
        <label class="flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground">
          {{ t("git.worktree.pathLabel") }}
          <Input v-model="dirPath" class="font-mono" @input="dirTouched = true" />
          <span class="text-[11px]">{{ t("git.worktree.pathHint") }}</span>
        </label>
        <DialogFooter class="gap-2">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            :disabled="creating"
            @click="setCreateOpen(false)"
          >
            {{ t("common.cancel") }}
          </Button>
          <Button
            type="submit"
            size="sm"
            :disabled="!effectiveBranch || !dirPath.trim() || creating"
          >
            {{ creating ? t("git.worktree.creating") : t("common.create") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>

  <!-- 删除确认(可选强制/删分支) -->
  <Dialog :open="!!removeTarget" @update:open="removeTarget = null">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>{{ t("git.worktree.removeTitle") }}</DialogTitle>
      </DialogHeader>
      <p class="text-sm text-muted-foreground">
        {{ t("git.worktree.removeConfirm", { path: removeTarget?.path ?? "" }) }}
      </p>
      <div class="flex flex-col gap-2">
        <label class="flex items-center gap-2 text-sm">
          <Switch v-model="removeForce" />
          {{ t("git.worktree.removeForce") }}
        </label>
        <label v-if="removeTarget?.branch" class="flex items-center gap-2 text-sm">
          <Switch v-model="removeDeleteBranch" />
          {{ t("git.worktree.removeDeleteBranch", { name: removeTarget.branch }) }}
        </label>
      </div>
      <DialogFooter class="gap-2">
        <Button variant="ghost" @click="removeTarget = null">{{ t("common.cancel") }}</Button>
        <Button variant="destructive" :disabled="removing" @click="remove">
          {{ removing ? t("git.worktree.removing") : t("git.worktree.remove") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>

  <!-- 合并/变基/冲突引导对话框(与分支下拉 worktree 模式共用) -->
  <WorktreeOpsDialogs
    ref="opsRef"
    v-model:rebasing-path="rebasingPath"
    v-model:rebase-interrupted-path="rebaseInterruptedPath"
    :project="project"
    @changed="emit('changed')"
  />
</template>
