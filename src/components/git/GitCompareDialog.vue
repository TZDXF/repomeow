<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useLocalStorage } from "@vueuse/core";
import { ArrowLeftRight, GitCompareArrows, Loader2 } from "@lucide/vue";
import DiffViewer from "@/components/git/DiffViewer.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { cmd } from "@/lib/tauri";
import { statusClass } from "@/lib/git-status";
import { useGitDiffLoader } from "@/composables/git/useGitDiffLoader";
import { useLatestRequest } from "@/composables/useLatestRequest";
import {
  canCompareRefs,
  compareRefOptions,
  swapCompareEndpoints,
} from "@/components/git/git-compare";
import type { GitBranches, GitCommitFile } from "@/types";

const props = defineProps<{
    projectPath: string;
    branches: GitBranches;
    tags: string[];
  }>(),
  { t } = useI18n(),
  open = ref(false),
  left = ref(""),
  right = ref(""),
  loadedLeft = ref(""),
  loadedRight = ref(""),
  files = ref<GitCommitFile[]>([]),
  filesLoading = ref(false),
  filesError = ref(""),
  selectedFile = ref<GitCommitFile | null>(null),
  filesRequest = useLatestRequest(),
  {
    diff,
    loading: diffLoading,
    error: diffError,
    load: loadDiff,
    reset: resetDiff,
  } = useGitDiffLoader({ keepPrevious: false }),
  ignoreWs = useLocalStorage<"none" | "eol" | "change" | "all">(
    "repomeow:commit-diff-ignore-ws",
    "none",
  ),
  refOptions = computed(() => compareRefOptions(props.branches, props.tags)),
  canCompare = computed(() => canCompareRefs({ left: left.value, right: right.value })),
  splitApplicable = computed(
    () => selectedFile.value?.status !== "A" && selectedFile.value?.status !== "D",
  );

function openCompare(oldRef: string, newRef: string) {
  left.value = oldRef;
  right.value = newRef;
  if (open.value) {
    void loadFiles();
  } else {
    open.value = true;
  }
}

defineExpose({ openCompare });

watch(open, (value) => {
  if (value) {
    void loadFiles();
    return;
  }
  filesRequest.invalidate();
  resetDiff();
  files.value = [];
  selectedFile.value = null;
  filesLoading.value = false;
  filesError.value = "";
});

async function loadFiles() {
  const oldRef = left.value.trim(),
    newRef = right.value.trim();
  if (!canCompareRefs({ left: oldRef, right: newRef })) {
    return;
  }
  const isCurrent = filesRequest.begin();
  loadedLeft.value = oldRef;
  loadedRight.value = newRef;
  filesLoading.value = true;
  filesError.value = "";
  files.value = [];
  selectedFile.value = null;
  resetDiff();
  try {
    const result = await cmd<GitCommitFile[]>("git_compare_files", {
      path: props.projectPath,
      left: oldRef,
      right: newRef,
    });
    if (!isCurrent()) {
      return;
    }
    files.value = result;
    if (result[0]) {
      await selectFile(result[0]);
    }
  } catch (error) {
    if (isCurrent()) {
      filesError.value = String(error);
    }
  } finally {
    if (isCurrent()) {
      filesLoading.value = false;
    }
  }
}

function swapRefs() {
  const next = swapCompareEndpoints({ left: left.value, right: right.value });
  left.value = next.left;
  right.value = next.right;
  if (canCompare.value) {
    void loadFiles();
  }
}

async function selectFile(file: GitCommitFile) {
  selectedFile.value = file;
  await loadDiff(() =>
    cmd("git_compare_file_diff", {
      path: props.projectPath,
      left: loadedLeft.value,
      right: loadedRight.value,
      filePath: file.path,
      oldPath: file.old_path,
      ignoreWs: ignoreWs.value === "none" ? null : ignoreWs.value,
    }),
  );
}

watch(ignoreWs, () => {
  if (open.value && selectedFile.value) {
    void selectFile(selectedFile.value);
  }
});
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="flex h-[min(86vh,58rem)] max-h-[58rem] flex-col sm:max-w-7xl">
      <DialogHeader class="shrink-0">
        <DialogTitle>{{ t("git.compare.title") }}</DialogTitle>
        <DialogDescription>{{ t("git.compare.description") }}</DialogDescription>
      </DialogHeader>

      <form
        class="grid shrink-0 grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)_auto] items-end gap-2"
        @submit.prevent="loadFiles"
      >
        <label class="flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground">
          {{ t("git.compare.leftLabel") }}
          <Input
            v-model="left"
            list="git-compare-refs"
            class="font-mono text-xs"
            :placeholder="t('git.compare.placeholder')"
          />
        </label>
        <Button
          type="button"
          variant="outline"
          size="icon-sm"
          :title="t('git.compare.swapTitle')"
          :disabled="!canCompare || filesLoading"
          @click="swapRefs"
        >
          <ArrowLeftRight class="h-4 w-4" />
        </Button>
        <label class="flex min-w-0 flex-col gap-1.5 text-xs text-muted-foreground">
          {{ t("git.compare.rightLabel") }}
          <Input
            v-model="right"
            list="git-compare-refs"
            class="font-mono text-xs"
            :placeholder="t('git.compare.placeholder')"
          />
        </label>
        <Button type="submit" :disabled="!canCompare || filesLoading">
          <Loader2 v-if="filesLoading" class="h-3.5 w-3.5 animate-spin" />
          <GitCompareArrows v-else class="h-3.5 w-3.5" />
          {{ filesLoading ? t("git.compare.comparing") : t("git.compare.compare") }}
        </Button>
        <datalist id="git-compare-refs">
          <option v-for="name in refOptions" :key="name" :value="name" />
        </datalist>
      </form>

      <div class="flex min-h-0 flex-1 overflow-hidden rounded-md border">
        <aside class="flex w-72 shrink-0 flex-col border-r bg-muted/10">
          <div class="border-b px-3 py-2 text-xs font-medium text-muted-foreground">
            {{ t("git.compare.files", { count: files.length }) }}
          </div>
          <div v-if="filesLoading" class="flex min-h-0 flex-1 items-center justify-center">
            <Loader2 class="h-4 w-4 animate-spin text-muted-foreground" />
          </div>
          <p v-else-if="filesError" class="p-3 text-xs break-all text-destructive">
            {{ t("git.compare.loadFailed") }}: {{ filesError }}
          </p>
          <p v-else-if="!files.length" class="p-3 text-xs text-muted-foreground">
            {{ t("git.compare.empty") }}
          </p>
          <ScrollArea v-else class="min-h-0 flex-1 p-1.5">
            <button
              v-for="file in files"
              :key="`${file.status}:${file.old_path ?? ''}:${file.path}`"
              class="flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-xs transition-colors hover:bg-accent"
              :data-selection-active="selectedFile?.path === file.path"
              :class="selectedFile?.path === file.path && 'bg-accent'"
              :title="file.old_path ? `${file.old_path} → ${file.path}` : file.path"
              @click="selectFile(file)"
            >
              <span class="w-3 shrink-0 font-mono font-semibold" :class="statusClass(file.status)">
                {{ file.status }}
              </span>
              <span class="min-w-0 flex-1 truncate">{{ file.path }}</span>
              <span v-if="file.additions" class="shrink-0 text-green-600 dark:text-green-400">
                +{{ file.additions }}
              </span>
              <span v-if="file.deletions" class="shrink-0 text-red-600 dark:text-red-400">
                -{{ file.deletions }}
              </span>
            </button>
          </ScrollArea>
        </aside>
        <DiffViewer
          v-model:ignore-ws="ignoreWs"
          :diff="diff"
          :file-path="selectedFile?.path ?? null"
          :loading="diffLoading"
          :error="diffError"
          :split-applicable="splitApplicable"
          :can-open-ide="false"
        />
      </div>
    </DialogContent>
  </Dialog>
</template>
