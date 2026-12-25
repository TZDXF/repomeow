<script setup lang="ts">
import { SelectContent } from "@/components/common/project-floating-content";
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { FolderGit2, GitBranchPlus, Loader2, RefreshCw, TriangleAlert, Undo2 } from "@lucide/vue";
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
import WorktreeOpsDialogs from "@/components/git/WorktreeOpsDialogs.vue";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import type { GitBranches, GitWorktree, Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{
    project: Project;
    worktrees: GitWorktree[];
    loading: boolean;
    /** 详情页当前选中的工作区路径(树形图上高亮),null = 主工作区 */
    activePath?: string | null;
  }>(),
  emit = defineEmits<{ changed: [rows?: GitWorktree[]]; refresh: [] }>(),
  store = useProjectsStore(),
  settings = useSettingsStore(),
  branches = ref<GitBranches>({ local: [], remote: [], tracking: [] }),
  // --- 新建 worktree 表单 ---
  createOpen = ref(false),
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

async function create() {
  const isNew = branchMode.value === "new",
    name = isNew ? newBranch.value.trim() : existingBranch.value,
    dir = dirPath.value.trim();
  if (!name || !dir || creating.value) {
    return;
  }
  creating.value = true;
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
    toast.error(String(e));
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
    class="mx-6 mt-5 min-w-0 overflow-hidden rounded-2xl border bg-card text-card-foreground shadow-sm"
  >
    <header class="flex flex-wrap items-center gap-2 border-b px-4 py-3">
      <div class="flex size-8 items-center justify-center rounded-xl bg-primary/10 text-primary">
        <FolderGit2 class="size-4" />
      </div>
      <h2 class="text-sm font-semibold">{{ t("git.worktree.title") }}</h2>
      <Badge v-if="worktrees.length" variant="secondary" class="font-normal">
        {{ t("git.worktree.count", { count: worktrees.length }) }}
      </Badge>
      <Button
        variant="ghost"
        size="icon-sm"
        class="ml-auto"
        :title="t('common.refresh')"
        :aria-label="t('common.refresh')"
        :disabled="loading || creating || removing"
        @click="emit('refresh')"
      >
        <RefreshCw class="size-3.5" :class="{ 'animate-spin': loading }" />
      </Button>
      <Button
        v-if="!createOpen && worktrees.length > 1"
        variant="outline"
        size="sm"
        @click="createOpen = true"
      >
        <GitBranchPlus class="h-3.5 w-3.5" />
        {{ t("git.worktree.create") }}
      </Button>
    </header>
    <div class="grid min-w-0 grid-cols-1 gap-3 p-4">
      <!-- 主工作区合并冲突进行中:提供中止入口 -->
      <div
        v-if="(project.git?.conflicted ?? 0) > 0"
        class="flex items-center gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs"
      >
        <TriangleAlert class="h-3.5 w-3.5 shrink-0 text-amber-500" />
        <span class="flex-1">{{ t("git.worktree.mergeConflictPending") }}</span>
        <Button variant="outline" size="xs" :disabled="aborting" @click="abortMerge">
          <Undo2 class="h-3 w-3" />
          {{ t("git.worktree.abortMerge") }}
        </Button>
      </div>

      <div
        v-if="loading && !worktrees.length"
        class="flex items-center gap-2 py-6 text-xs text-muted-foreground"
      >
        <Loader2 class="h-3.5 w-3.5 animate-spin" />
        {{ t("common.loading") }}
      </div>

      <div v-else-if="worktrees.length" class="max-h-80 overflow-auto">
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
            @remove="((removeTarget = $event), (removeForce = false), (removeDeleteBranch = false))"
            @create="createOpen = true"
          />
        </div>
      </div>
      <Button v-else variant="outline" size="sm" @click="emit('refresh')">{{
        t("common.retry")
      }}</Button>
      <form v-if="createOpen" class="flex flex-col gap-3 border-t pt-3" @submit.prevent="create">
        <div class="grid grid-cols-2 gap-3">
          <label class="flex flex-col gap-1.5 text-xs text-muted-foreground">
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
            class="flex flex-col gap-1.5 text-xs text-muted-foreground"
          >
            {{ t("git.worktree.branchLabel") }}
            <Input
              v-model="newBranch"
              :placeholder="t('git.worktree.branchPlaceholder')"
              autofocus
            />
          </label>
          <label v-else class="flex flex-col gap-1.5 text-xs text-muted-foreground">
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
            class="col-span-2 flex flex-col gap-1.5 text-xs text-muted-foreground"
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
        <label class="flex flex-col gap-1.5 text-xs text-muted-foreground">
          {{ t("git.worktree.pathLabel") }}
          <Input v-model="dirPath" class="font-mono" @input="dirTouched = true" />
          <span class="text-[11px]">{{ t("git.worktree.pathHint") }}</span>
        </label>
        <div class="flex justify-end gap-2">
          <Button type="button" variant="ghost" size="sm" @click="createOpen = false">
            {{ t("common.cancel") }}
          </Button>
          <Button
            type="submit"
            size="sm"
            :disabled="!effectiveBranch || !dirPath.trim() || creating"
          >
            {{ creating ? t("git.worktree.creating") : t("common.create") }}
          </Button>
        </div>
      </form>
    </div>
  </section>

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
