<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  Check,
  Copy,
  FileDiff,
  FileText,
  History,
  Loader2,
  RefreshCw,
  RotateCcw,
  TriangleAlert,
} from "@lucide/vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import DiffViewer from "@/components/git/DiffViewer.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useLatestRequest } from "@/composables/useLatestRequest";
import { formatBytes } from "@/lib/format";
import { copyToClipboard } from "@/lib/utils";
import { cmd } from "@/lib/tauri";
import { gitFileHistoryMessages } from "@/i18n/locales/git-file-history";
import {
  defaultBaseVersionKey,
  EMPTY_VERSION,
  imageMimeOf,
  resolveComparisonSide,
  WORKTREE_VERSION,
  type GitFileHistoryDiff,
  type GitFileHistoryEntry,
  type GitFileVersion,
} from "./git-file-history";

const props = defineProps<{
    root: string;
    filePath: string;
  }>(),
  emit = defineEmits<{
    changed: [];
  }>(),
  { t, locale } = useI18n({
    useScope: "local",
    inheritLocale: true,
    messages: gitFileHistoryMessages,
  }),
  entries = ref<GitFileHistoryEntry[]>([]),
  historyLoading = ref(false),
  historyError = ref(""),
  selectedHash = ref(""),
  activeTab = ref<"diff" | "content">("diff"),
  oldKey = ref(EMPTY_VERSION),
  newKey = ref(WORKTREE_VERSION),
  ignoreWs = ref<"none" | "eol" | "change" | "all">("none"),
  version = ref<GitFileVersion | null>(null),
  versionLoading = ref(false),
  versionError = ref(""),
  diff = ref<GitFileHistoryDiff | null>(null),
  diffLoading = ref(false),
  diffError = ref(""),
  confirmOpen = ref(false),
  restoreAcknowledged = ref(false),
  restoring = ref(false),
  restoreError = ref(""),
  historyRequest = useLatestRequest(),
  versionRequest = useLatestRequest(),
  diffRequest = useLatestRequest();

const selectedEntry = computed(
    () => entries.value.find((entry) => entry.hash === selectedHash.value) ?? null,
  ),
  oldSide = computed(() => resolveComparisonSide(oldKey.value, entries.value, props.filePath)),
  newSide = computed(() => resolveComparisonSide(newKey.value, entries.value, props.filePath)),
  splitApplicable = computed(() => !!oldSide.value?.exists && !!newSide.value?.exists),
  selectedImageMime = computed(() =>
    selectedEntry.value ? imageMimeOf(selectedEntry.value.path) : null,
  ),
  versionImageSrc = computed(() => {
    const current = version.value,
      mime = selectedImageMime.value;
    return current?.exists && current.encoding === "base64" && mime
      ? `data:${mime};base64,${current.content}`
      : "";
  });

watch(
  () => [props.root, props.filePath],
  () => {
    historyRequest.invalidate();
    versionRequest.invalidate();
    diffRequest.invalidate();
    entries.value = [];
    selectedHash.value = "";
    version.value = null;
    diff.value = null;
    historyError.value = "";
    versionError.value = "";
    diffError.value = "";
    confirmOpen.value = false;
    void loadHistory();
  },
  { immediate: true },
);

watch(
  () => [oldKey.value, newKey.value, ignoreWs.value],
  () => void loadDiff(),
);

async function loadHistory() {
  if (!props.root || !props.filePath) {
    return;
  }
  const isCurrent = historyRequest.begin(),
    previousHash = selectedHash.value;
  historyLoading.value = true;
  historyError.value = "";
  try {
    const result = await cmd<GitFileHistoryEntry[]>("git_file_history", {
      root: props.root,
      filePath: props.filePath,
      limit: 500,
    });
    if (!isCurrent()) {
      return;
    }
    entries.value = result;
    const next = result.find((entry) => entry.hash === previousHash) ?? result[0];
    if (next) {
      selectEntry(next);
      // 同一个提交被保留时没有 watch 触发，显式刷新其内容和工作区 diff。
      if (next.hash === previousHash) {
        void loadVersion();
        void loadDiff();
      }
    } else {
      selectedHash.value = "";
      version.value = null;
      diff.value = null;
    }
  } catch (error) {
    if (isCurrent()) {
      historyError.value = String(error);
      entries.value = [];
    }
  } finally {
    if (isCurrent()) {
      historyLoading.value = false;
    }
  }
}

function selectEntry(entry: GitFileHistoryEntry) {
  selectedHash.value = entry.hash;
  oldKey.value = defaultBaseVersionKey(entries.value, entry.hash);
  newKey.value = entry.hash;
  void loadVersion();
}

async function loadVersion() {
  const entry = selectedEntry.value;
  if (!entry) {
    version.value = null;
    return;
  }
  const isCurrent = versionRequest.begin();
  versionLoading.value = true;
  versionError.value = "";
  version.value = null;
  try {
    const result = await cmd<GitFileVersion>("git_file_history_version", {
      root: props.root,
      hash: entry.hash,
      filePath: entry.path,
    });
    if (isCurrent()) {
      version.value = result;
    }
  } catch (error) {
    if (isCurrent()) {
      versionError.value = String(error);
    }
  } finally {
    if (isCurrent()) {
      versionLoading.value = false;
    }
  }
}

async function loadDiff() {
  const oldVersion = oldSide.value,
    newVersion = newSide.value;
  if (!selectedEntry.value || !oldVersion || !newVersion) {
    return;
  }
  const isCurrent = diffRequest.begin();
  diffLoading.value = true;
  diffError.value = "";
  diff.value = null;
  try {
    const result = await cmd<GitFileHistoryDiff>("git_file_history_diff", {
      root: props.root,
      filePath: props.filePath,
      oldHash: oldVersion.hash,
      oldPath: oldVersion.path,
      newHash: newVersion.hash,
      newPath: newVersion.path,
      ignoreWs: ignoreWs.value,
    });
    if (isCurrent()) {
      diff.value = result;
    }
  } catch (error) {
    if (isCurrent()) {
      diffError.value = String(error);
    }
  } finally {
    if (isCurrent()) {
      diffLoading.value = false;
    }
  }
}

function formatDate(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? value
    : new Intl.DateTimeFormat(locale.value, {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
      }).format(date);
}

function statusLabel(status: string) {
  const key = `status${status.toUpperCase()}`;
  return ["A", "M", "D", "R", "C", "T"].includes(status) ? t(key) : t("statusUnknown");
}

function statusClass(status: string) {
  if (status === "A") {
    return "bg-green-500/10 text-green-600 dark:text-green-400";
  }
  if (status === "D") {
    return "bg-red-500/10 text-red-600 dark:text-red-400";
  }
  if (status === "R" || status === "C") {
    return "bg-blue-500/10 text-blue-600 dark:text-blue-400";
  }
  return "bg-amber-500/10 text-amber-600 dark:text-amber-400";
}

async function copyVersion() {
  if (version.value?.encoding !== "utf8") {
    return;
  }
  try {
    await copyToClipboard(version.value.content);
    toast.success(t("copied"));
  } catch (error) {
    toast.error(`${t("copyFailed")}: ${String(error)}`);
  }
}

function requestRestore() {
  if (!selectedEntry.value || !version.value?.exists) {
    return;
  }
  restoreAcknowledged.value = false;
  restoreError.value = "";
  confirmOpen.value = true;
}

function setConfirmOpen(open: boolean) {
  if (!restoring.value) {
    confirmOpen.value = open;
  }
}

async function restoreSelected() {
  const entry = selectedEntry.value;
  if (!entry || !restoreAcknowledged.value || restoring.value) {
    return;
  }
  restoring.value = true;
  restoreError.value = "";
  try {
    await cmd("restore_git_file_version", {
      root: props.root,
      filePath: props.filePath,
      hash: entry.hash,
      revisionPath: entry.path,
    });
    confirmOpen.value = false;
    toast.success(t("restored", { path: props.filePath }));
    emit("changed");
    // 历史提交不变，但工作区对比与文件预览需要立即反映恢复结果。
    await loadDiff();
  } catch (error) {
    restoreError.value = String(error);
    toast.error(`${t("restoreFailed")}: ${String(error)}`);
  } finally {
    restoring.value = false;
  }
}
</script>

<template>
  <section class="flex h-full min-h-0 flex-col overflow-hidden rounded-lg border bg-background">
    <header class="flex min-w-0 items-center gap-2 border-b px-3 py-2.5">
      <History class="h-4 w-4 shrink-0 text-muted-foreground" />
      <div class="min-w-0 flex-1">
        <h2 class="text-sm font-semibold">{{ t("title") }}</h2>
        <p class="truncate font-mono text-xs text-muted-foreground" :title="filePath">
          {{ filePath }}
        </p>
      </div>
      <Badge v-if="entries.length" variant="secondary">
        {{ t("historyCount", { count: entries.length }) }}
      </Badge>
      <Button
        variant="ghost"
        size="icon-sm"
        :title="t('refresh')"
        :aria-label="t('refresh')"
        :disabled="historyLoading"
        @click="loadHistory"
      >
        <RefreshCw class="h-4 w-4" :class="historyLoading && 'animate-spin'" />
      </Button>
    </header>

    <div class="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-[18rem_minmax(0,1fr)]">
      <aside class="flex min-h-0 flex-col border-b md:border-r md:border-b-0">
        <div
          v-if="historyLoading && !entries.length"
          class="flex flex-1 items-center justify-center gap-2 p-4 text-sm text-muted-foreground"
        >
          <Loader2 class="h-4 w-4 animate-spin" />
          {{ t("loadingHistory") }}
        </div>
        <p v-else-if="historyError" class="p-4 text-sm whitespace-pre-wrap text-destructive">
          {{ t("loadFailed") }}: {{ historyError }}
        </p>
        <p v-else-if="!entries.length" class="p-4 text-sm text-muted-foreground">
          {{ t("emptyHistory") }}
        </p>
        <ScrollArea v-else class="min-h-0 flex-1">
          <div class="space-y-1 p-2">
            <button
              v-for="entry in entries"
              :key="entry.hash"
              type="button"
              class="w-full rounded-md border p-2.5 text-left transition-colors hover:bg-accent"
              :class="
                selectedHash === entry.hash ? 'border-primary/40 bg-accent' : 'border-transparent'
              "
              @click="selectEntry(entry)"
            >
              <span class="flex items-center gap-2">
                <Badge :class="statusClass(entry.status)" :title="statusLabel(entry.status)">
                  {{ entry.status }}
                </Badge>
                <code class="text-xs font-semibold">{{ entry.short_hash }}</code>
                <span class="min-w-0 flex-1 truncate text-xs font-medium" :title="entry.subject">
                  {{ entry.subject }}
                </span>
              </span>
              <span class="mt-1.5 block truncate text-xs text-muted-foreground">
                {{ entry.author }} · {{ formatDate(entry.date) }}
              </span>
              <span
                v-if="entry.path !== filePath"
                class="mt-1 block truncate font-mono text-[11px] text-muted-foreground"
                :title="entry.path"
              >
                {{ entry.path }}
              </span>
            </button>
          </div>
        </ScrollArea>
      </aside>

      <main class="flex min-h-0 min-w-0 flex-col">
        <template v-if="selectedEntry">
          <div class="flex flex-wrap items-center gap-2 border-b px-3 py-2">
            <div class="min-w-0 flex-1">
              <p class="truncate text-sm font-medium" :title="selectedEntry.subject">
                {{ selectedEntry.subject }}
              </p>
              <p class="font-mono text-xs text-muted-foreground">{{ selectedEntry.hash }}</p>
            </div>
            <Button
              variant="outline"
              size="sm"
              :disabled="!version?.exists || restoring"
              @click="requestRestore"
            >
              <RotateCcw class="h-4 w-4" />
              {{ t("restore") }}
            </Button>
          </div>

          <div class="flex items-center gap-1 border-b px-3 py-1.5">
            <Button
              :variant="activeTab === 'diff' ? 'secondary' : 'ghost'"
              size="sm"
              @click="activeTab = 'diff'"
            >
              <FileDiff class="h-4 w-4" />
              {{ t("diffTab") }}
            </Button>
            <Button
              :variant="activeTab === 'content' ? 'secondary' : 'ghost'"
              size="sm"
              @click="activeTab = 'content'"
            >
              <FileText class="h-4 w-4" />
              {{ t("contentTab") }}
            </Button>
          </div>

          <div v-if="activeTab === 'diff'" class="flex min-h-0 flex-1 flex-col">
            <div class="grid gap-2 border-b p-3 sm:grid-cols-2">
              <label class="space-y-1 text-xs text-muted-foreground">
                <span>{{ t("baseVersion") }}</span>
                <select
                  v-model="oldKey"
                  class="h-8 w-full rounded-md border bg-background px-2 font-mono text-xs text-foreground"
                >
                  <option :value="EMPTY_VERSION">{{ t("emptyVersion") }}</option>
                  <option v-for="entry in entries" :key="entry.hash" :value="entry.hash">
                    {{ entry.short_hash }} · {{ entry.subject }}
                  </option>
                </select>
              </label>
              <label class="space-y-1 text-xs text-muted-foreground">
                <span>{{ t("targetVersion") }}</span>
                <select
                  v-model="newKey"
                  class="h-8 w-full rounded-md border bg-background px-2 font-mono text-xs text-foreground"
                >
                  <option :value="WORKTREE_VERSION">{{ t("worktreeVersion") }}</option>
                  <option v-for="entry in entries" :key="entry.hash" :value="entry.hash">
                    {{ entry.short_hash }} · {{ entry.subject }}
                  </option>
                </select>
              </label>
            </div>
            <div
              v-if="diffLoading"
              class="flex flex-1 items-center justify-center gap-2 text-sm text-muted-foreground"
            >
              <Loader2 class="h-4 w-4 animate-spin" />
              {{ t("loadingDiff") }}
            </div>
            <p v-else-if="diffError" class="p-4 text-sm whitespace-pre-wrap text-destructive">
              {{ diffError }}
            </p>
            <p v-else-if="diff?.binary" class="p-4 text-sm text-muted-foreground">
              {{ t("binaryDiff") }}
            </p>
            <p v-else-if="diff?.truncated && !diff.diff" class="p-4 text-sm text-muted-foreground">
              {{ t("diffTooLarge") }}
            </p>
            <p v-else-if="diff && !diff.diff" class="p-4 text-sm text-muted-foreground">
              {{ t("noDiff") }}
            </p>
            <template v-else-if="diff">
              <p v-if="diff.truncated" class="border-b bg-amber-500/10 px-3 py-1.5 text-xs">
                {{ t("diffTruncated") }}
              </p>
              <DiffViewer
                v-model:ignore-ws="ignoreWs"
                :diff="diff"
                :file-path="newSide?.path ?? selectedEntry.path"
                :loading="diffLoading"
                :error="diffError"
                :split-applicable="splitApplicable"
                :can-open-ide="false"
              />
            </template>
          </div>

          <div v-else class="flex min-h-0 flex-1 flex-col">
            <div class="flex items-center gap-2 border-b px-3 py-2 text-xs text-muted-foreground">
              <div class="min-w-0 flex-1">
                <span>{{ t("versionPath") }}:</span>
                <code class="ml-1 break-all text-foreground">{{ selectedEntry.path }}</code>
                <p v-if="selectedEntry.old_path" class="mt-1 break-all">
                  {{ t("renamedFrom", { path: selectedEntry.old_path }) }}
                </p>
              </div>
              <Button
                v-if="version?.encoding === 'utf8' && version.exists"
                variant="ghost"
                size="sm"
                @click="copyVersion"
              >
                <Copy class="h-4 w-4" />
                {{ t("copyContent") }}
              </Button>
            </div>
            <div
              v-if="versionLoading"
              class="flex flex-1 items-center justify-center gap-2 text-sm text-muted-foreground"
            >
              <Loader2 class="h-4 w-4 animate-spin" />
              {{ t("loadingVersion") }}
            </div>
            <p v-else-if="versionError" class="p-4 text-sm whitespace-pre-wrap text-destructive">
              {{ versionError }}
            </p>
            <p v-else-if="version && !version.exists" class="p-4 text-sm text-muted-foreground">
              {{ t("versionMissing") }}
            </p>
            <p v-else-if="version?.truncated" class="p-4 text-sm text-muted-foreground">
              {{ t("versionTooLarge", { size: formatBytes(version.size) }) }}
            </p>
            <ScrollArea v-else-if="version?.encoding === 'utf8'" class="min-h-0 flex-1">
              <pre class="min-w-max p-4 font-mono text-xs leading-5">{{ version.content }}</pre>
            </ScrollArea>
            <div
              v-else-if="versionImageSrc"
              class="flex min-h-0 flex-1 items-center justify-center overflow-auto bg-muted/30 p-4"
            >
              <img
                :src="versionImageSrc"
                :alt="selectedEntry.path"
                class="max-h-full max-w-full object-contain"
              />
            </div>
            <p v-else-if="version" class="p-4 text-sm text-muted-foreground">
              {{ t("binaryContent", { size: formatBytes(version.size) }) }}
            </p>
          </div>
        </template>
        <div
          v-else-if="!historyLoading"
          class="flex flex-1 items-center justify-center p-6 text-sm text-muted-foreground"
        >
          {{ t("emptyHistory") }}
        </div>
      </main>
    </div>

    <Dialog :open="confirmOpen" @update:open="setConfirmOpen">
      <DialogContent :show-close-button="!restoring" class="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle class="flex items-center gap-2">
            <TriangleAlert class="h-5 w-5 text-amber-500" />
            {{ t("restoreTitle") }}
          </DialogTitle>
          <DialogDescription v-if="selectedEntry">
            {{
              t("restoreDescription", {
                path: filePath,
                hash: selectedEntry.short_hash,
              })
            }}
          </DialogDescription>
        </DialogHeader>
        <div class="space-y-3">
          <p
            v-if="selectedEntry && selectedEntry.path !== filePath"
            class="rounded-md bg-muted p-3 text-xs break-all text-muted-foreground"
          >
            {{ t("restoreRenameNote", { path: selectedEntry.path }) }}
          </p>
          <p class="rounded-md border border-amber-500/30 bg-amber-500/10 p-3 text-sm">
            {{ t("restoreWarning") }}
          </p>
          <label class="flex cursor-pointer items-start gap-2.5 text-sm">
            <input
              v-model="restoreAcknowledged"
              type="checkbox"
              class="mt-0.5 h-4 w-4 accent-primary"
              :disabled="restoring"
            />
            <span>{{ t("restoreAcknowledge") }}</span>
          </label>
          <p v-if="restoreError" class="text-sm whitespace-pre-wrap text-destructive">
            {{ restoreError }}
          </p>
        </div>
        <DialogFooter>
          <Button variant="outline" :disabled="restoring" @click="setConfirmOpen(false)">
            {{ t("cancel") }}
          </Button>
          <Button
            variant="destructive"
            :disabled="!restoreAcknowledged || restoring"
            @click="restoreSelected"
          >
            <Check v-if="!restoring" class="h-4 w-4" />
            <Loader2 v-else class="h-4 w-4 animate-spin" />
            {{ restoring ? t("restoring") : t("confirmRestore") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </section>
</template>
