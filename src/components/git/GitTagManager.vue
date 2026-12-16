<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { useLatestRequest } from "@/composables/useLatestRequest";
import { cmd } from "@/lib/tauri";
import type { GitStatus } from "@/types";
import { CloudOff, Loader2, Plus, RefreshCw, Tags, Trash2, Upload } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";

interface GitTagInfo {
  name: string;
  oid: string;
  shortOid: string;
  annotated: boolean;
}

interface GitRemote {
  name: string;
  url: string;
}

interface DeleteTarget {
  kind: "local" | "remote";
  name: string;
  remote?: string;
}

const props = defineProps<{ path: string }>(),
  emit = defineEmits<{ changed: [] }>(),
  { t } = useI18n(),
  open = ref(false),
  tags = ref<GitTagInfo[]>([]),
  remotes = ref<GitRemote[]>([]),
  remote = ref(""),
  loading = ref(false),
  loadError = ref(""),
  request = useLatestRequest(),
  busy = ref(""),
  tagName = ref(""),
  commit = ref(""),
  deleteTarget = ref<DeleteTarget | null>(null),
  canCreate = computed(() => !!tagName.value.trim() && !busy.value),
  canUseRemote = computed(() => !!remote.value && !busy.value),
  deleteRemote = computed(() =>
    deleteTarget.value?.kind === "remote" ? deleteTarget.value.remote : undefined,
  );

function defaultRemote() {
  return remotes.value.some((item) => item.name === "origin")
    ? "origin"
    : (remotes.value[0]?.name ?? "");
}

async function load() {
  const path = props.path,
    current = request.begin();
  loading.value = true;
  loadError.value = "";
  try {
    const [tagList, remoteList] = await Promise.all([
      cmd<GitTagInfo[]>("list_git_tags", { path }),
      cmd<GitRemote[]>("list_git_remotes", { path }),
    ]);
    if (!current() || path !== props.path) {
      return;
    }
    tags.value = tagList;
    remotes.value = remoteList;
    if (!remoteList.some((item) => item.name === remote.value)) {
      remote.value = defaultRemote();
    }
  } catch (error) {
    if (current() && path === props.path) {
      loadError.value = String(error);
    }
  } finally {
    if (current()) {
      loading.value = false;
    }
  }
}

function setOpen(value: boolean) {
  if (!value && busy.value) {
    return;
  }
  open.value = value;
}

watch(open, (value) => {
  if (value) {
    void load();
  } else {
    request.invalidate();
    deleteTarget.value = null;
    tagName.value = "";
    commit.value = "";
  }
});

watch(
  () => props.path,
  () => {
    deleteTarget.value = null;
    if (open.value) {
      void load();
    }
  },
);

async function createTag() {
  if (!canCreate.value) {
    return;
  }
  const name = tagName.value.trim(),
    target = commit.value.trim();
  busy.value = "create";
  try {
    await cmd<GitStatus>("git_tag_create", {
      path: props.path,
      name,
      commit: target || null,
    });
    tagName.value = "";
    commit.value = "";
    toast.success(t("git.tagAdmin.created", { name }));
    await load();
    emit("changed");
  } catch (error) {
    toast.error(String(error));
  } finally {
    busy.value = "";
  }
}

async function pushTag(name: string) {
  if (!canUseRemote.value) {
    return;
  }
  const selectedRemote = remote.value;
  busy.value = `push:${name}`;
  try {
    await cmd<GitStatus>("git_tag_push", {
      path: props.path,
      remote: selectedRemote,
      name,
    });
    toast.success(t("git.tagAdmin.pushed", { name, remote: selectedRemote }));
    emit("changed");
  } catch (error) {
    toast.error(String(error));
  } finally {
    busy.value = "";
  }
}

function requestDelete(kind: DeleteTarget["kind"], name: string) {
  if (busy.value || (kind === "remote" && !remote.value)) {
    return;
  }
  deleteTarget.value = {
    kind,
    name,
    remote: kind === "remote" ? remote.value : undefined,
  };
}

function closeDelete(value: boolean) {
  if (!value && !busy.value) {
    deleteTarget.value = null;
  }
}

async function confirmDelete() {
  const target = deleteTarget.value;
  if (!target || busy.value) {
    return;
  }
  busy.value = `delete:${target.kind}`;
  try {
    const params =
      target.kind === "local"
        ? { path: props.path, name: target.name }
        : { path: props.path, remote: target.remote, name: target.name };
    await cmd<GitStatus>(
      target.kind === "local" ? "git_tag_delete_local" : "git_tag_delete_remote",
      params,
    );
    deleteTarget.value = null;
    toast.success(
      t(target.kind === "local" ? "git.tagAdmin.deletedLocal" : "git.tagAdmin.deletedRemote", {
        name: target.name,
        remote: target.remote,
      }),
    );
    if (target.kind === "local") {
      await load();
    }
    emit("changed");
  } catch (error) {
    toast.error(String(error));
  } finally {
    busy.value = "";
  }
}
</script>

<template>
  <Button variant="outline" size="sm" @click="setOpen(true)">
    <Tags class="h-3.5 w-3.5" />
    {{ t("git.tagAdmin.trigger") }}
  </Button>

  <Dialog :open="open" @update:open="setOpen">
    <DialogContent class="gap-0 overflow-hidden p-0 sm:max-w-2xl">
      <DialogHeader class="border-b px-5 py-4 pr-14">
        <div class="flex items-center justify-between gap-3">
          <div>
            <DialogTitle>{{ t("git.tagAdmin.title") }}</DialogTitle>
            <DialogDescription class="mt-1">
              {{ t("git.tagAdmin.description") }}
            </DialogDescription>
          </div>
          <Button
            variant="outline"
            size="icon-sm"
            :title="t('common.refresh')"
            :aria-label="t('common.refresh')"
            :disabled="loading || !!busy"
            @click="load"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
          </Button>
        </div>
      </DialogHeader>

      <ScrollArea class="max-h-[min(72vh,44rem)]">
        <div class="space-y-5 p-5">
          <form class="rounded-lg border p-4" @submit.prevent="createTag">
            <h3 class="mb-3 flex items-center gap-1.5 text-sm font-medium">
              <Plus class="h-4 w-4 text-muted-foreground" />
              {{ t("git.tagAdmin.createTitle") }}
            </h3>
            <div class="grid gap-3 sm:grid-cols-2">
              <label class="flex flex-col gap-1.5 text-xs text-muted-foreground">
                {{ t("git.tagAdmin.nameLabel") }}
                <Input
                  v-model="tagName"
                  :placeholder="t('git.tagAdmin.namePlaceholder')"
                  :disabled="!!busy"
                />
              </label>
              <label class="flex flex-col gap-1.5 text-xs text-muted-foreground">
                {{ t("git.tagAdmin.commitLabel") }}
                <Input
                  v-model="commit"
                  :placeholder="t('git.tagAdmin.commitPlaceholder')"
                  :disabled="!!busy"
                  class="font-mono"
                />
              </label>
            </div>
            <div class="mt-3 flex items-center justify-between gap-3">
              <p class="text-xs text-muted-foreground">{{ t("git.tagAdmin.commitHint") }}</p>
              <Button type="submit" size="sm" :disabled="!canCreate">
                <Loader2 v-if="busy === 'create'" class="h-3.5 w-3.5 animate-spin" />
                <Plus v-else class="h-3.5 w-3.5" />
                {{ busy === "create" ? t("git.tagAdmin.creating") : t("git.tagAdmin.create") }}
              </Button>
            </div>
          </form>

          <section aria-labelledby="git-tag-list-heading">
            <div class="mb-3 flex flex-wrap items-end justify-between gap-3">
              <div>
                <h3 id="git-tag-list-heading" class="text-sm font-medium">
                  {{ t("git.tagAdmin.tags") }}
                </h3>
                <p class="mt-0.5 text-xs text-muted-foreground">
                  {{ t("git.tagAdmin.noForceHint") }}
                </p>
              </div>
              <label class="flex items-center gap-2 text-xs text-muted-foreground">
                {{ t("git.tagAdmin.remote") }}
                <NativeSelect
                  v-model="remote"
                  size="sm"
                  class="min-w-32"
                  :disabled="!remotes.length || !!busy"
                  :aria-label="t('git.tagAdmin.remote')"
                >
                  <option v-if="!remotes.length" value="">
                    {{ t("git.tagAdmin.noRemote") }}
                  </option>
                  <option v-for="item in remotes" :key="item.name" :value="item.name">
                    {{ item.name }}
                  </option>
                </NativeSelect>
              </label>
            </div>

            <div
              v-if="loading && !tags.length"
              class="flex h-24 items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground"
            >
              <Loader2 class="mr-2 h-4 w-4 animate-spin" />
              {{ t("common.loading") }}
            </div>
            <div
              v-else-if="loadError"
              class="rounded-lg border border-destructive/40 bg-destructive/5 p-3 text-sm"
            >
              <p class="font-medium text-destructive">{{ t("git.tagAdmin.loadFailed") }}</p>
              <p class="mt-1 break-all text-xs text-muted-foreground">{{ loadError }}</p>
              <Button class="mt-3" variant="outline" size="sm" @click="load">
                <RefreshCw class="h-3.5 w-3.5" />
                {{ t("common.retry") }}
              </Button>
            </div>
            <div
              v-else-if="!tags.length"
              class="rounded-lg border border-dashed px-4 py-7 text-center text-sm text-muted-foreground"
            >
              {{ t("git.tagAdmin.empty") }}
            </div>
            <ul v-else class="divide-y rounded-lg border">
              <li v-for="tag in tags" :key="tag.name" class="flex items-center gap-3 p-3">
                <div class="min-w-0 flex-1">
                  <div class="flex flex-wrap items-center gap-2">
                    <p class="break-all text-sm font-medium">{{ tag.name }}</p>
                    <Badge v-if="tag.annotated" variant="secondary" class="text-[10px]">
                      {{ t("git.tagAdmin.annotated") }}
                    </Badge>
                  </div>
                  <p class="mt-0.5 font-mono text-xs text-muted-foreground" :title="tag.oid">
                    {{ tag.shortOid }}
                  </p>
                </div>
                <div class="flex shrink-0 items-center gap-1">
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    :title="t('git.tagAdmin.push')"
                    :aria-label="t('git.tagAdmin.pushTag', { name: tag.name })"
                    :disabled="!canUseRemote"
                    @click="pushTag(tag.name)"
                  >
                    <Loader2 v-if="busy === `push:${tag.name}`" class="h-3.5 w-3.5 animate-spin" />
                    <Upload v-else class="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    class="text-destructive hover:text-destructive"
                    :title="t('git.tagAdmin.deleteLocal')"
                    :aria-label="t('git.tagAdmin.deleteLocalTag', { name: tag.name })"
                    :disabled="!!busy"
                    @click="requestDelete('local', tag.name)"
                  >
                    <Trash2 class="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    class="text-destructive hover:text-destructive"
                    :title="t('git.tagAdmin.deleteRemote')"
                    :aria-label="t('git.tagAdmin.deleteRemoteTag', { name: tag.name })"
                    :disabled="!canUseRemote"
                    @click="requestDelete('remote', tag.name)"
                  >
                    <CloudOff class="h-3.5 w-3.5" />
                  </Button>
                </div>
              </li>
            </ul>
            <p v-if="!remotes.length && !loading" class="mt-2 text-xs text-muted-foreground">
              {{ t("git.tagAdmin.noRemoteHint") }}
            </p>
          </section>
        </div>
      </ScrollArea>
    </DialogContent>
  </Dialog>

  <Dialog :open="!!deleteTarget" @update:open="closeDelete">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>
          {{
            t(
              deleteTarget?.kind === "local"
                ? "git.tagAdmin.deleteLocalTitle"
                : "git.tagAdmin.deleteRemoteTitle",
            )
          }}
        </DialogTitle>
        <DialogDescription class="break-all">
          {{
            t(
              deleteTarget?.kind === "local"
                ? "git.tagAdmin.deleteLocalConfirm"
                : "git.tagAdmin.deleteRemoteConfirm",
              { name: deleteTarget?.name, remote: deleteRemote },
            )
          }}
        </DialogDescription>
      </DialogHeader>
      <p class="text-sm text-muted-foreground">
        {{
          t(
            deleteTarget?.kind === "local"
              ? "git.tagAdmin.deleteLocalHint"
              : "git.tagAdmin.deleteRemoteHint",
          )
        }}
      </p>
      <DialogFooter>
        <Button variant="outline" :disabled="!!busy" @click="closeDelete(false)">
          {{ t("common.cancel") }}
        </Button>
        <Button variant="destructive" :disabled="!!busy" @click="confirmDelete">
          <Loader2 v-if="busy" class="h-3.5 w-3.5 animate-spin" />
          <Trash2 v-else class="h-3.5 w-3.5" />
          {{ busy ? t("git.tagAdmin.deleting") : t("common.delete") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
