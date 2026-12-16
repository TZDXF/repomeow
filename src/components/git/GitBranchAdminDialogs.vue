<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { GitMerge, Loader2, SquarePen } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { cmd } from "@/lib/tauri";
import { useProjectsStore } from "@/stores/projects";
import ConflictDialog from "@/components/git/ConflictDialog.vue";
import { canRenameBranch } from "@/components/git/branch-admin";
import type { GitStatus, Project } from "@/types";

/** 普通分支管理对话框:合并复用 store.mergeBranch(后端 git_merge),重命名直接调用独立命令。 */
const { t } = useI18n(),
  props = defineProps<{ project: Project }>(),
  emit = defineEmits<{
    changed: [];
    renamed: [oldName: string, newName: string];
  }>(),
  store = useProjectsStore(),
  mergeSource = ref(""),
  mergeTarget = ref(""),
  merging = ref(false),
  squash = ref(false),
  conflictOpen = ref(false),
  conflictFiles = ref<string[]>([]),
  renameOpen = ref(false),
  renameSource = ref(""),
  renameName = ref(""),
  renaming = ref(false);

function openMerge(branch: string) {
  const current = props.project.git?.branch;
  if (!current || branch === current || merging.value) {
    return;
  }
  squash.value = false;
  mergeSource.value = branch;
  mergeTarget.value = current;
}

function closeMerge(open: boolean) {
  if (!open && !merging.value) {
    mergeSource.value = "";
  }
}

async function confirmMerge() {
  const source = mergeSource.value,
    target = mergeTarget.value;
  if (!source || !target || merging.value) {
    return;
  }
  merging.value = true;
  try {
    const result = await store.mergeBranch(props.project, source, { target, squash: squash.value });
    mergeSource.value = "";
    if (result.conflicts.length) {
      conflictFiles.value = result.conflicts;
      conflictOpen.value = true;
    } else {
      toast.success(
        t(squash.value ? "git.worktree.squashStaged" : "git.branch.merged", {
          name: source,
          target,
        }),
      );
    }
    emit("changed");
  } catch (error) {
    toast.error(String(error));
  } finally {
    merging.value = false;
  }
}

function openRename(branch: string) {
  if (renaming.value) {
    return;
  }
  renameSource.value = branch;
  renameName.value = branch;
  renameOpen.value = true;
}

function closeRename(open: boolean) {
  if (!open && !renaming.value) {
    renameOpen.value = false;
  }
}

async function confirmRename() {
  const oldName = renameSource.value,
    newName = renameName.value.trim();
  if (!canRenameBranch(newName, oldName) || renaming.value) {
    return;
  }
  renaming.value = true;
  try {
    props.project.git = await cmd<GitStatus>("git_branch_rename", {
      path: props.project.path,
      branch: oldName,
      newName,
    });
    renameOpen.value = false;
    toast.success(t("git.branch.renamed", { oldName, newName }));
    emit("renamed", oldName, newName);
    emit("changed");
  } catch (error) {
    toast.error(String(error));
  } finally {
    renaming.value = false;
  }
}

defineExpose({ openMerge, openRename });
</script>

<template>
  <Dialog :open="!!mergeSource" @update:open="closeMerge">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>{{ t("git.branch.mergeTitle") }}</DialogTitle>
      </DialogHeader>
      <p class="text-sm break-all text-muted-foreground">
        {{ t("git.branch.mergeConfirm", { name: mergeSource, target: mergeTarget }) }}
      </p>
      <label class="flex items-center gap-2 text-sm"
        ><input v-model="squash" type="checkbox" :disabled="merging" />{{
          t("git.worktree.squash")
        }}</label
      >
      <DialogFooter>
        <Button variant="outline" :disabled="merging" @click="closeMerge(false)">
          {{ t("common.cancel") }}
        </Button>
        <Button :disabled="merging" @click="confirmMerge">
          <Loader2 v-if="merging" class="h-3.5 w-3.5 animate-spin" />
          <GitMerge v-else class="h-3.5 w-3.5" />
          {{ merging ? t("git.branch.merging") : t("git.branch.mergeAction") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>

  <Dialog :open="renameOpen" @update:open="closeRename">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>{{ t("git.branch.renameTitle") }}</DialogTitle>
      </DialogHeader>
      <form class="flex flex-col gap-4" @submit.prevent="confirmRename">
        <label class="flex flex-col gap-1.5 text-xs text-muted-foreground">
          {{ t("git.branch.renameLabel") }}
          <Input
            v-model="renameName"
            :placeholder="t('git.branch.renamePlaceholder')"
            :disabled="renaming"
            autofocus
          />
        </label>
        <DialogFooter>
          <Button type="button" variant="outline" :disabled="renaming" @click="closeRename(false)">
            {{ t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="renaming || !canRenameBranch(renameName, renameSource)">
            <Loader2 v-if="renaming" class="h-3.5 w-3.5 animate-spin" />
            <SquarePen v-else class="h-3.5 w-3.5" />
            {{ renaming ? t("git.branch.renaming") : t("git.branch.renameAction") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>

  <ConflictDialog v-model:open="conflictOpen" :project="project" :conflicts="conflictFiles" />
</template>
