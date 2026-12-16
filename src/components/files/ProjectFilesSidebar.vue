<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { GitPullRequest, FolderTree, Search, X } from "@lucide/vue";
import { Icon } from "@iconify/vue";
import GitChangeList from "./GitChangeList.vue";
import { fileBadge, type GitFileState, type GitLayer } from "@/lib/git-file-state";
import { statusClass } from "@/lib/git-status";
import FileTreeList from "@/components/common/FileTreeList.vue";
import TextSearchPanel from "@/components/files/TextSearchPanel.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { fileIcon } from "@/lib/file-icons";
import type { FileTreeRow } from "@/lib/file-tree";
import type { FindQuery } from "@/lib/text-search";
import { cmd } from "@/lib/tauri";
import { debounce } from "@/lib/utils";
import type { ProjectFileEntry } from "@/types";

const FILE_SEARCH_LIMIT = 50,
  props = defineProps<{
    changes: GitFileState[] | null;
    byPath: Map<string, GitFileState>;
    gitLoading: boolean;
    gitError: string;
    layer: GitLayer | null;
    empty: boolean;
    error: boolean;
    loading: boolean;
    root: string;
    rows: FileTreeRow<ProjectFileEntry>[];
    selected: string | null;
  }>();

const emit = defineEmits<{
    gitSelect: [path: string, layer: GitLayer | null];
    gitRefresh: [];
    gitChanged: [];
    open: [path: string, line: number, query: FindQuery];
    openFile: [path: string];
    select: [path: string];
    toggle: [path: string];
  }>(),
  view = defineModel<"tree" | "search" | "git">("view", { required: true }),
  { t } = useI18n(),
  searchPanel = ref<InstanceType<typeof TextSearchPanel> | null>(null),
  fileQuery = ref(""),
  fileActiveIndex = ref(0),
  fileResults = ref<ProjectFileEntry[]>([]),
  fileSearchLimited = ref(false);
let fileSearchSeq = 0;

const debouncedFileSearch = debounce((query: string) => void runFileSearch(query), 200);

watch(fileQuery, () => {
  fileActiveIndex.value = 0;
  const query = fileQuery.value.trim();
  if (!query) {
    debouncedFileSearch.cancel();
    fileResults.value = [];
    fileSearchLimited.value = false;
    return;
  }
  debouncedFileSearch(query);
});

watch(
  () => props.root,
  () => clearFileSearch(),
);

onBeforeUnmount(() => debouncedFileSearch.cancel());

async function runFileSearch(query: string) {
  if (!props.root) {
    return;
  }
  const seq = ++fileSearchSeq;
  try {
    const entries = await cmd<ProjectFileEntry[]>("search_project_files", {
      path: props.root,
      query,
      limit: FILE_SEARCH_LIMIT + 1,
    });
    if (seq !== fileSearchSeq) {
      return;
    }
    fileSearchLimited.value = entries.length > FILE_SEARCH_LIMIT;
    fileResults.value = entries.slice(0, FILE_SEARCH_LIMIT);
  } catch {
    if (seq !== fileSearchSeq) {
      return;
    }
    fileResults.value = [];
    fileSearchLimited.value = false;
  }
}

function clearFileSearch() {
  fileQuery.value = "";
  fileActiveIndex.value = 0;
  debouncedFileSearch.cancel();
  fileSearchSeq++;
  fileResults.value = [];
  fileSearchLimited.value = false;
}

function openFileResult(path: string) {
  emit("openFile", path);
  clearFileSearch();
}

async function onFileSearchKeydown(event: KeyboardEvent) {
  const total = fileResults.value.length;
  if (event.key === "ArrowDown") {
    event.preventDefault();
    if (total) {
      fileActiveIndex.value = (fileActiveIndex.value + 1) % total;
    }
  } else if (event.key === "ArrowUp") {
    event.preventDefault();
    if (total) {
      fileActiveIndex.value = (fileActiveIndex.value - 1 + total) % total;
    }
  } else if (event.key === "Enter") {
    event.preventDefault();
    debouncedFileSearch.cancel();
    const query = fileQuery.value.trim();
    if (query) {
      await runFileSearch(query);
    }
    const hit = fileResults.value[fileActiveIndex.value] ?? fileResults.value[0];
    if (hit) {
      openFileResult(hit.path);
    }
  } else if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    clearFileSearch();
  }
}

async function focusSearch() {
  await nextTick();
  searchPanel.value?.focusInput();
}

defineExpose({ focusSearch });

function setView(next: "tree" | "search" | "git") {
  view.value = next;
}
</script>

<template>
  <div class="flex shrink-0 items-center gap-1.5 border-b px-2 py-2">
    <div v-if="view === 'tree'" class="relative min-w-0 flex-1">
      <Search
        class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
      />
      <Input
        v-model="fileQuery"
        :placeholder="t('files.searchPlaceholder')"
        class="h-7 pl-8 pr-7 text-xs"
        @keydown="onFileSearchKeydown"
      />
      <Button
        v-if="fileQuery"
        variant="ghost"
        size="icon"
        class="absolute right-1 top-1/2 h-5 w-5 -translate-y-1/2"
        :title="t('files.clearSearch')"
        :aria-label="t('files.clearSearch')"
        @click="clearFileSearch"
      >
        <X class="h-3 w-3" />
      </Button>
    </div>
    <span v-else class="min-w-0 flex-1 truncate text-xs font-medium text-muted-foreground">
      {{ t(view === "git" ? "gitFiles.changes" : "files.textSearchTitle") }}
    </span>
    <div class="flex shrink-0 items-center gap-0.5">
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :class="view === 'tree' ? 'bg-accent' : ''"
        :title="t('files.treeView')"
        @click="setView('tree')"
      >
        <FolderTree class="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :class="view === 'search' ? 'bg-accent' : ''"
        :title="t('files.searchView')"
        @click="setView('search')"
      >
        <Search class="h-3.5 w-3.5" />
      </Button>
      <Button
        v-if="changes !== null"
        variant="ghost"
        size="icon"
        class="h-7 w-7"
        :class="view === 'git' ? 'bg-accent' : ''"
        :title="t('gitFiles.changes')"
        @click="setView('git')"
      >
        <GitPullRequest class="size-3.5" />
      </Button>
    </div>
  </div>
  <template v-if="view === 'tree'">
    <ScrollArea class="min-h-0 flex-1">
      <div v-if="fileQuery.trim()" class="p-1">
        <p v-if="!fileResults.length" class="px-2 py-3 text-center text-xs text-muted-foreground">
          {{ t("files.noMatch") }}
        </p>
        <template v-else>
          <button
            v-for="(file, index) in fileResults"
            :key="file.path"
            type="button"
            class="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-xs transition-colors hover:bg-accent"
            :data-selection-active="index === fileActiveIndex"
            :class="index === fileActiveIndex ? 'bg-accent text-accent-foreground' : ''"
            :title="file.path"
            @mouseenter="fileActiveIndex = index"
            @click="openFileResult(file.path)"
          >
            <Icon
              :icon="fileIcon(file.path.slice(file.path.lastIndexOf('/') + 1))"
              class="h-3.5 w-3.5 shrink-0"
            />
            <span class="min-w-0 truncate">{{ file.path }}</span>
          </button>
          <p
            v-if="fileSearchLimited"
            class="border-t px-2 py-1.5 text-center text-xs text-muted-foreground"
          >
            {{ t("files.searchLimited", { count: FILE_SEARCH_LIMIT }) }}
          </p>
        </template>
      </div>
      <template v-else>
        <p v-if="loading" class="p-4 text-sm text-muted-foreground">
          {{ t("common.loading") }}
        </p>
        <p v-else-if="error" class="p-4 text-sm text-destructive">
          {{ t("files.listFailed") }}
        </p>
        <p v-else-if="empty" class="p-4 text-sm text-muted-foreground">
          {{ t("files.empty") }}
        </p>
        <FileTreeList
          v-else
          :rows="rows"
          :selected="selected"
          @select="(row) => emit('select', row.fullPath)"
          @toggle="(row) => emit('toggle', row.fullPath)"
        >
          <template #trailing="{ row }">
            <span
              v-if="byPath.has(row.fullPath)"
              class="font-mono text-xs font-semibold"
              :class="
                statusClass(
                  byPath.get(row.fullPath)?.worktree ?? byPath.get(row.fullPath)?.index ?? 'D',
                )
              "
              >{{ fileBadge(byPath.get(row.fullPath)!) }}</span
            >
          </template>
        </FileTreeList>
      </template>
    </ScrollArea>
  </template>
  <GitChangeList
    :root="root"
    @changed="emit('gitChanged')"
    v-else-if="view === 'git'"
    :files="changes ?? []"
    :selected="selected"
    :layer="layer"
    :loading="gitLoading"
    :error="gitError"
    @select="(...args) => emit('gitSelect', ...args)"
    @refresh="emit('gitRefresh')"
  />
  <TextSearchPanel
    v-else
    ref="searchPanel"
    :root="root"
    @open="(...args) => emit('open', ...args)"
  />
</template>
