<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Ellipsis, Loader2 } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import Dialog from "@/components/common/ProjectDialog.vue";
import {
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuItem,
  DropdownMenuLabel,
} from "@/components/ui/dropdown-menu";
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import {
  actionPaths,
  type FileAction,
  type GitChangeSet,
  type GitFileState,
  type GitGroup,
} from "@/lib/git-file-state";
import { cmd } from "@/lib/tauri";
import type { GitWorktreeFile } from "@/types";
import { useLatestRequest } from "@/composables/useLatestRequest";

const props = defineProps<{
    root: string;
    file: GitWorktreeFile | GitFileState;
    batch?: GitFileState[];
    group?: GitGroup;
  }>(),
  emit = defineEmits<{ changed: [] }>(),
  { t } = useI18n(),
  busy = ref(false),
  loading = ref(false),
  lookup = ref<GitFileState[]>([]),
  request = useLatestRequest(),
  pending = ref<{ action: FileAction | "resolved"; paths: string[]; root: string } | null>(null),
  actions: FileAction[] = ["stage", "unstage", "ignore", "discard"],
  items = computed(() => props.batch ?? ("index" in props.file ? [props.file] : lookup.value)),
  choices = computed(() =>
    actions
      .filter(
        (action) =>
          !props.group || (props.group === "index" ? action === "unstage" : action !== "unstage"),
      )
      .map((action) => ({ action, paths: actionPaths(items.value, action) }))
      .filter((item) => item.paths.length),
  );
watch(
  () => [props.root, props.file.path],
  () => {
    pending.value = null;
    lookup.value = [];
    request.invalidate();
  },
);
async function onOpen(open: boolean) {
  if (!open || "index" in props.file) {
    return;
  }
  const current = request.begin();
  loading.value = true;
  lookup.value = [];
  try {
    const result = await cmd<GitChangeSet | null>("git_file_states", { path: props.root });
    if (current()) {
      lookup.value = result?.files.filter((entry) => entry.path === props.file.path) ?? [];
    }
  } catch (e) {
    if (current()) {
      toast.error(String(e));
    }
  } finally {
    if (current()) {
      loading.value = false;
    }
  }
}
function choose(action: FileAction | "resolved", paths: string[]) {
  pending.value = { action, paths, root: props.root };
  if (
    action === "unstage" ||
    (action === "stage" && !props.batch && !items.value.some((f) => f.index))
  ) {
    void run();
  }
}
async function run() {
  const operation = pending.value;
  if (!operation || busy.value) {
    return;
  }
  busy.value = true;
  try {
    const resolved = operation.action === "resolved";
    await cmd(resolved ? "git_stage_files" : `git_${operation.action}_files`, {
      path: operation.root,
      paths: operation.paths,
      allowConflicts: resolved,
    });
    toast.success(t("gitFiles.done", { action: t(`gitFiles.${operation.action}`) }));
    if (props.root === operation.root) {
      emit("changed");
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    busy.value = false;
    pending.value = null;
  }
}
</script>
<template>
  <DropdownMenu @update:open="onOpen">
    <DropdownMenuTrigger as-child>
      <Button
        type="button"
        size="xs"
        variant="ghost"
        :title="t('gitFiles.actions')"
        :aria-label="t('gitFiles.actions')"
        :disabled="busy"
      >
        <Loader2 v-if="busy" class="size-4 animate-spin" /><Ellipsis v-else class="size-4" />
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end">
      <DropdownMenuLabel v-if="loading">{{ t("common.loading") }}</DropdownMenuLabel>
      <DropdownMenuItem
        v-else-if="!batch && items[0]?.conflicted"
        @select="choose('resolved', [file.path])"
        >{{ t("gitFiles.resolved") }}</DropdownMenuItem
      >
      <DropdownMenuLabel v-else-if="!choices.length">{{ t("gitFiles.clean") }}</DropdownMenuLabel>
      <DropdownMenuItem
        v-for="{ action, paths } in choices"
        :key="action"
        :class="{ 'text-destructive': action === 'discard' }"
        @select="choose(action, paths)"
        >{{ t(`gitFiles.${action}`) }}
        <span v-if="batch">({{ paths.length }})</span></DropdownMenuItem
      >
    </DropdownMenuContent>
  </DropdownMenu>
  <Dialog
    :open="
      !!pending &&
      pending.action !== 'unstage' &&
      (pending.action !== 'stage' || !!batch || items.some((f) => f.index))
    "
    @update:open="
      (value) => {
        if (!value && !busy) pending = null;
      }
    "
  >
    <DialogContent v-if="pending">
      <DialogHeader
        ><DialogTitle>{{ t(`gitFiles.${pending.action}`) }}</DialogTitle>
        <DialogDescription>{{ t(`gitFiles.${pending.action}Hint`) }}</DialogDescription>
      </DialogHeader>
      <ul class="max-h-52 overflow-auto rounded-md bg-muted p-3 font-mono text-xs break-all">
        <li v-for="path in pending.paths" :key="path">{{ path }}</li>
      </ul>
      <DialogFooter
        ><Button variant="outline" :disabled="busy" @click="pending = null">{{
          t("common.cancel")
        }}</Button
        ><Button
          :variant="pending.action === 'discard' ? 'destructive' : 'default'"
          :disabled="busy"
          @click="run"
          >{{ t(`gitFiles.${pending.action}`) }}</Button
        ></DialogFooter
      >
    </DialogContent>
  </Dialog>
</template>
