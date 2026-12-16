<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/textarea";
import { cmd } from "@/lib/tauri";
import enUS from "@/i18n/locales/git-last-commit.en-US";
import zhCN from "@/i18n/locales/git-last-commit.zh-CN";
import type { GitStatus } from "@/types";
import { FilePlus2, Loader2, MessageSquareText, RefreshCw, ShieldAlert, Undo2 } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";

type LastCommitAction = "undo" | "reword" | "amend";
type LastCommitBlockReason =
  | "no_commit"
  | "detached_head"
  | "operation_in_progress"
  | "unresolved_conflicts"
  | "merge_commit"
  | "shallow_repository"
  | "pushed"
  | "no_upstream"
  | "diverged";

interface LastCommitSnapshot {
  oid: string;
  short_oid: string;
  subject: string;
  message: string;
  parent_count: number;
}

interface LastCommitInfo {
  commit: LastCommitSnapshot | null;
  block_reason: LastCommitBlockReason | null;
  upstream: string | null;
  has_staged_changes: boolean;
}

interface LastCommitUpdatedPayload {
  action: LastCommitAction;
  status: GitStatus;
}

type OperationBlockReason = LastCommitBlockReason | "root_commit" | "no_staged_changes";

const { t } = useI18n({
    useScope: "local",
    messages: { "zh-CN": zhCN, "en-US": enUS },
  }),
  props = defineProps<{ path: string }>(),
  open = defineModel<boolean>("open", { required: true }),
  emit = defineEmits<{
    updated: [payload: LastCommitUpdatedPayload];
  }>(),
  info = ref<LastCommitInfo | null>(null),
  loading = ref(false),
  loadError = ref(""),
  operationError = ref(""),
  submitting = ref(false),
  action = ref<LastCommitAction>("reword"),
  message = ref("");
let loadGeneration = 0;

const actions: { id: LastCommitAction; icon: typeof Undo2 }[] = [
    { id: "undo", icon: Undo2 },
    { id: "reword", icon: MessageSquareText },
    { id: "amend", icon: FilePlus2 },
  ],
  currentBlock = computed(() => blockFor(action.value)),
  canSubmit = computed(
    () =>
      !!info.value?.commit &&
      !currentBlock.value &&
      !loading.value &&
      !submitting.value &&
      (action.value !== "reword" || !!message.value.trim()),
  );

function reasonText(reason: OperationBlockReason | "head_changed") {
  return t(`reasons.${reason}`);
}

function blockFor(kind: LastCommitAction): OperationBlockReason | null {
  const current = info.value;
  if (!current) {
    return null;
  }
  if (current.block_reason) {
    return current.block_reason;
  }
  if (!current.commit) {
    return "no_commit";
  }
  if (kind === "undo" && current.commit.parent_count === 0) {
    return "root_commit";
  }
  if (kind === "amend" && !current.has_staged_changes) {
    return "no_staged_changes";
  }
  return null;
}

function markerOf(error: unknown): string | null {
  const cause = error instanceof Error ? (error as Error & { cause?: unknown }).cause : null;
  if (!cause || typeof cause !== "object") {
    return null;
  }
  const marker = (cause as { message?: unknown }).message;
  if (typeof marker !== "string" || !marker.startsWith("last_commit_blocked:")) {
    return null;
  }
  return marker.slice("last_commit_blocked:".length);
}

async function load() {
  const generation = ++loadGeneration;
  loading.value = true;
  loadError.value = "";
  operationError.value = "";
  try {
    const next = await cmd<LastCommitInfo>("git_last_commit_info", { path: props.path });
    if (generation !== loadGeneration) {
      return;
    }
    info.value = next;
    message.value = next.commit?.message ?? "";
    if (blockFor(action.value) && !blockFor("reword")) {
      action.value = "reword";
    }
  } catch (error) {
    if (generation === loadGeneration) {
      info.value = null;
      loadError.value = String(error);
    }
  } finally {
    if (generation === loadGeneration) {
      loading.value = false;
    }
  }
}

async function submit() {
  const current = info.value?.commit;
  if (!current || !canSubmit.value) {
    return;
  }
  submitting.value = true;
  operationError.value = "";
  const kind = action.value;
  try {
    let status: GitStatus;
    if (kind === "undo") {
      status = await cmd<GitStatus>("git_undo_last_commit", {
        path: props.path,
        expectedOid: current.oid,
      });
    } else if (kind === "reword") {
      status = await cmd<GitStatus>("git_reword_last_commit", {
        path: props.path,
        expectedOid: current.oid,
        message: message.value,
      });
    } else {
      status = await cmd<GitStatus>("git_amend_last_commit", {
        path: props.path,
        expectedOid: current.oid,
      });
    }
    emit("updated", { action: kind, status });
    toast.success(t(`success.${kind}`));
    open.value = false;
  } catch (error) {
    const marker = markerOf(error);
    if (marker) {
      operationError.value = reasonText(marker as OperationBlockReason | "head_changed");
      // 校验失败通常意味着状态已变化;刷新摘要,避免用旧 OID 重试。
      await load();
      operationError.value = marker === "head_changed" ? reasonText("head_changed") : "";
    } else {
      operationError.value = String(error);
    }
  } finally {
    submitting.value = false;
  }
}

watch(
  open,
  (visible) => {
    if (visible) {
      action.value = "reword";
      void load();
    } else {
      loadGeneration += 1;
    }
  },
  { immediate: true },
);
watch(
  () => props.path,
  () => {
    if (open.value) {
      void load();
    }
  },
);
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="sm:max-w-xl">
      <DialogHeader>
        <DialogTitle>{{ t("title") }}</DialogTitle>
        <DialogDescription>{{ t("description") }}</DialogDescription>
      </DialogHeader>

      <div
        v-if="loading"
        class="flex items-center justify-center gap-2 py-8 text-sm text-muted-foreground"
      >
        <Loader2 class="h-4 w-4 animate-spin" />
        {{ t("working") }}
      </div>
      <div v-else-if="loadError" class="space-y-3">
        <p
          class="whitespace-pre-wrap rounded-md bg-destructive/10 p-3 text-sm text-destructive"
          role="alert"
        >
          {{ loadError }}
        </p>
        <Button type="button" variant="outline" size="sm" @click="load">
          <RefreshCw class="h-3.5 w-3.5" />
          {{ t("refresh") }}
        </Button>
      </div>

      <form v-else-if="info" class="flex min-w-0 flex-col gap-4" @submit.prevent="submit">
        <div v-if="info.commit" class="min-w-0 rounded-md border bg-muted/30 p-3">
          <div class="text-xs font-medium text-muted-foreground">{{ t("commit") }}</div>
          <div class="mt-1 flex items-start gap-2">
            <code class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-xs">{{
              info.commit.short_oid
            }}</code>
            <span class="min-w-0 flex-1 truncate text-sm font-medium" :title="info.commit.subject">
              {{ info.commit.subject }}
            </span>
          </div>
          <div class="mt-2 text-xs text-muted-foreground">
            {{ t("upstream") }}: {{ info.upstream || t("noUpstream") }}
          </div>
        </div>

        <div class="grid gap-2 sm:grid-cols-3">
          <label
            v-for="item in actions"
            :key="item.id"
            class="flex min-w-0 cursor-pointer flex-col gap-1 rounded-md border p-3 transition-colors"
            :class="[
              action === item.id ? 'border-primary bg-primary/5' : 'hover:bg-accent/50',
              blockFor(item.id) ? 'cursor-not-allowed opacity-50' : '',
            ]"
          >
            <input
              v-model="action"
              type="radio"
              name="last-commit-action"
              :value="item.id"
              :disabled="!!blockFor(item.id) || submitting"
              class="sr-only"
            />
            <span class="flex items-center gap-1.5 text-sm font-medium">
              <component :is="item.icon" class="h-4 w-4 shrink-0" />
              {{ t(`actions.${item.id}`) }}
            </span>
            <span class="text-xs leading-5 text-muted-foreground">{{
              t(`actions.${item.id}Hint`)
            }}</span>
          </label>
        </div>

        <div
          v-if="currentBlock"
          class="flex gap-2 rounded-md bg-amber-500/10 p-3 text-sm text-amber-700 dark:text-amber-400"
          role="alert"
        >
          <ShieldAlert class="mt-0.5 h-4 w-4 shrink-0" />
          <span>{{ reasonText(currentBlock) }}</span>
        </div>

        <label v-if="action === 'reword' && !currentBlock" class="space-y-2 text-sm font-medium">
          {{ t("messageLabel") }}
          <Textarea v-model="message" class="max-h-48 min-h-24 resize-y" :disabled="submitting" />
        </label>
        <p v-else-if="action === 'amend' && !currentBlock" class="text-sm text-muted-foreground">
          {{ t("stagedReady") }}
        </p>
        <p
          v-else-if="action === 'undo' && !currentBlock"
          class="text-sm text-amber-700 dark:text-amber-400"
        >
          {{ t("undoWarning") }}
        </p>

        <p v-if="operationError" class="whitespace-pre-wrap text-sm text-destructive" role="alert">
          {{ operationError }}
        </p>
        <DialogFooter>
          <Button type="button" variant="ghost" :disabled="submitting" @click="open = false">
            {{ t("cancel") }}
          </Button>
          <Button
            type="submit"
            :variant="action === 'undo' ? 'destructive' : 'default'"
            :disabled="!canSubmit"
          >
            <Loader2 v-if="submitting" class="h-4 w-4 animate-spin" />
            {{ submitting ? t("working") : t(`confirm.${action}`) }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
