<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { SelectContent } from "@/components/common/project-floating-content";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  Copy,
  GitBranch,
  Link2,
  Loader2,
  Pencil,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  Unlink,
} from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useLatestRequest } from "@/composables/useLatestRequest";
import { cmd } from "@/lib/tauri";
import { copyToClipboard } from "@/lib/utils";
import type { GitBranches, GitRemote, GitStatus, Project } from "@/types";

type Mutation = "remote" | "delete" | "upstream" | "unset" | "";

const props = defineProps<{ project: Project }>(),
  open = defineModel<boolean>("open", { required: true }),
  { t } = useI18n(),
  remotes = ref<GitRemote[]>([]),
  branches = ref<GitBranches>({ local: [], remote: [], tracking: [] }),
  loading = ref(false),
  loadError = ref(""),
  request = useLatestRequest(),
  mutation = ref<Mutation>(""),
  editorOpen = ref(false),
  editingName = ref<string | null>(null),
  remoteName = ref(""),
  remoteUrl = ref(""),
  deleteTarget = ref<GitRemote | null>(null),
  selectedBranch = ref(""),
  selectedRemote = ref(""),
  upstreamBranch = ref(""),
  selectedTrack = computed(() =>
    branches.value.tracking.find((track) => track.name === selectedBranch.value),
  ),
  currentUpstream = computed(() => selectedTrack.value?.upstream ?? null),
  canSaveRemote = computed(
    () => !!remoteName.value.trim() && !!remoteUrl.value.trim() && !mutation.value,
  ),
  canSetUpstream = computed(
    () =>
      !!selectedBranch.value &&
      !!selectedRemote.value &&
      !!upstreamBranch.value.trim() &&
      !mutation.value,
  );

function defaultRemote() {
  return (
    remotes.value.find((remote) => remote.name === "origin")?.name ?? remotes.value[0]?.name ?? ""
  );
}

function syncUpstreamForm() {
  const upstream = currentUpstream.value,
    configuredRemote = upstream?.split("/")[0];
  selectedRemote.value =
    configuredRemote && remotes.value.some((remote) => remote.name === configuredRemote)
      ? configuredRemote
      : defaultRemote();
  upstreamBranch.value = upstream
    ? upstream.slice((configuredRemote?.length ?? 0) + 1)
    : selectedBranch.value;
}

async function load() {
  const path = props.project.path,
    current = request.begin();
  loading.value = true;
  loadError.value = "";
  try {
    const [remoteList, branchList] = await Promise.all([
      cmd<GitRemote[]>("list_git_remotes", { path }),
      cmd<GitBranches>("list_git_branches", { path }),
    ]);
    if (!current() || path !== props.project.path) {
      return;
    }
    remotes.value = remoteList;
    branches.value = branchList;
    const currentBranch = props.project.git?.branch;
    if (!branchList.local.includes(selectedBranch.value)) {
      selectedBranch.value =
        currentBranch && branchList.local.includes(currentBranch)
          ? currentBranch
          : (branchList.local[0] ?? "");
    }
    syncUpstreamForm();
  } catch (error) {
    if (current() && path === props.project.path) {
      loadError.value = String(error);
    }
  } finally {
    if (current()) {
      loading.value = false;
    }
  }
}

watch(open, (value) => {
  if (value) {
    void load();
  } else {
    request.invalidate();
    editorOpen.value = false;
    deleteTarget.value = null;
    mutation.value = "";
  }
});

watch(
  () => props.project.path,
  () => {
    if (open.value) {
      void load();
    }
  },
);

watch(selectedBranch, syncUpstreamForm);
watch(selectedRemote, (remote) => {
  const prefix = `${remote}/`;
  if (!currentUpstream.value?.startsWith(prefix)) {
    upstreamBranch.value = selectedBranch.value;
  }
});

function openEditor(remote?: GitRemote) {
  editingName.value = remote?.name ?? null;
  remoteName.value =
    remote?.name ?? (remotes.value.some((item) => item.name === "origin") ? "" : "origin");
  remoteUrl.value = remote?.url ?? "";
  editorOpen.value = true;
}

async function saveRemote() {
  if (!canSaveRemote.value) {
    return;
  }
  const originalName = editingName.value,
    name = remoteName.value.trim(),
    url = remoteUrl.value.trim();
  mutation.value = "remote";
  try {
    props.project.git = await cmd<GitStatus>(
      originalName ? "git_remote_set_url" : "git_remote_add",
      { path: props.project.path, name: originalName ?? name, url },
    );
    editorOpen.value = false;
    toast.success(t(originalName ? "git.remoteAdmin.updated" : "git.remoteAdmin.added", { name }));
    await load();
  } catch (error) {
    toast.error(String(error));
  } finally {
    mutation.value = "";
  }
}

async function removeRemote() {
  const target = deleteTarget.value;
  if (!target || mutation.value) {
    return;
  }
  mutation.value = "delete";
  try {
    props.project.git = await cmd<GitStatus>("git_remote_remove", {
      path: props.project.path,
      name: target.name,
    });
    deleteTarget.value = null;
    toast.success(t("git.remoteAdmin.deleted", { name: target.name }));
    await load();
  } catch (error) {
    toast.error(String(error));
  } finally {
    mutation.value = "";
  }
}

async function setUpstream() {
  if (!canSetUpstream.value) {
    return;
  }
  mutation.value = "upstream";
  try {
    props.project.git = await cmd<GitStatus>("git_branch_set_upstream", {
      path: props.project.path,
      branch: selectedBranch.value,
      remote: selectedRemote.value,
      remoteBranch: upstreamBranch.value.trim(),
    });
    toast.success(
      t("git.remoteAdmin.upstreamSet", {
        branch: selectedBranch.value,
        upstream: `${selectedRemote.value}/${upstreamBranch.value.trim()}`,
      }),
    );
    await load();
  } catch (error) {
    toast.error(String(error));
  } finally {
    mutation.value = "";
  }
}

async function unsetUpstream() {
  if (!selectedTrack.value || mutation.value) {
    return;
  }
  mutation.value = "unset";
  try {
    props.project.git = await cmd<GitStatus>("git_branch_unset_upstream", {
      path: props.project.path,
      branch: selectedBranch.value,
    });
    toast.success(t("git.remoteAdmin.upstreamUnset", { branch: selectedBranch.value }));
    await load();
  } catch (error) {
    toast.error(String(error));
  } finally {
    mutation.value = "";
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="gap-0 overflow-hidden p-0 sm:max-w-2xl">
      <DialogHeader class="border-b px-5 py-4 pr-14">
        <div class="flex items-center justify-between gap-3">
          <div>
            <DialogTitle>{{ t("git.remoteAdmin.title") }}</DialogTitle>
            <DialogDescription class="mt-1">
              {{ t("git.remoteAdmin.description") }}
            </DialogDescription>
          </div>
          <Button
            variant="outline"
            size="icon-sm"
            :title="t('common.refresh')"
            :aria-label="t('common.refresh')"
            :disabled="loading || !!mutation"
            @click="load"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
          </Button>
        </div>
      </DialogHeader>

      <ScrollArea class="max-h-[min(70vh,42rem)]">
        <div class="space-y-5 p-5">
          <section aria-labelledby="git-remotes-heading">
            <div class="mb-2 flex items-center justify-between gap-3">
              <h3 id="git-remotes-heading" class="flex items-center gap-1.5 text-sm font-medium">
                <Server class="h-4 w-4 text-muted-foreground" />
                {{ t("git.remoteAdmin.remotes") }}
              </h3>
              <Button size="sm" :disabled="!!mutation" @click="openEditor()">
                <Plus class="h-3.5 w-3.5" />
                {{ t("git.remoteAdmin.add") }}
              </Button>
            </div>

            <div
              v-if="loading && !remotes.length"
              class="flex h-24 items-center justify-center rounded-lg border border-dashed text-sm text-muted-foreground"
            >
              <Loader2 class="mr-2 h-4 w-4 animate-spin" />
              {{ t("common.loading") }}
            </div>
            <div
              v-else-if="loadError"
              class="rounded-lg border border-destructive/40 bg-destructive/5 p-3 text-sm"
            >
              <p class="font-medium text-destructive">{{ t("git.remoteAdmin.loadFailed") }}</p>
              <p class="mt-1 break-all text-xs text-muted-foreground">{{ loadError }}</p>
              <Button class="mt-3" variant="outline" size="sm" @click="load">
                <RefreshCw class="h-3.5 w-3.5" />
                {{ t("common.retry") }}
              </Button>
            </div>
            <div
              v-else-if="!remotes.length"
              class="rounded-lg border border-dashed px-4 py-7 text-center text-sm text-muted-foreground"
            >
              {{ t("git.remoteAdmin.empty") }}
            </div>
            <ul v-else class="divide-y rounded-lg border">
              <li v-for="remote in remotes" :key="remote.name" class="flex items-center gap-2 p-3">
                <div class="min-w-0 flex-1">
                  <p class="text-sm font-medium">{{ remote.name }}</p>
                  <p
                    class="mt-0.5 truncate font-mono text-xs text-muted-foreground"
                    :title="remote.url"
                  >
                    {{ remote.url }}
                  </p>
                </div>
                <div class="flex shrink-0 items-center gap-1">
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    :title="t('git.remoteAdmin.copy')"
                    :aria-label="t('git.remoteAdmin.copyRemote', { name: remote.name })"
                    @click="copyToClipboard(remote.url)"
                  >
                    <Copy class="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    :title="t('common.edit')"
                    :aria-label="t('git.remoteAdmin.editRemote', { name: remote.name })"
                    :disabled="!!mutation"
                    @click="openEditor(remote)"
                  >
                    <Pencil class="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    class="text-destructive hover:text-destructive"
                    :title="t('common.delete')"
                    :aria-label="t('git.remoteAdmin.deleteRemote', { name: remote.name })"
                    :disabled="!!mutation"
                    @click="deleteTarget = remote"
                  >
                    <Trash2 class="h-3.5 w-3.5" />
                  </Button>
                </div>
              </li>
            </ul>
          </section>

          <section aria-labelledby="git-upstream-heading" class="rounded-lg border p-4">
            <div class="mb-1 flex items-center gap-1.5">
              <GitBranch class="h-4 w-4 text-muted-foreground" />
              <h3 id="git-upstream-heading" class="text-sm font-medium">
                {{ t("git.remoteAdmin.upstreamTitle") }}
              </h3>
            </div>
            <p class="text-xs text-muted-foreground">
              {{ t("git.remoteAdmin.upstreamDescription") }}
            </p>

            <div class="mt-4 grid gap-3 sm:grid-cols-3">
              <label class="space-y-1.5 text-xs font-medium">
                <span>{{ t("git.remoteAdmin.localBranch") }}</span>
                <Select v-model="selectedBranch" :disabled="!branches.local.length || !!mutation">
                  <SelectTrigger class="w-full" :aria-label="t('git.remoteAdmin.localBranch')">
                    <SelectValue :placeholder="t('git.remoteAdmin.noBranch')" />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem v-for="branch in branches.local" :key="branch" :value="branch">
                      {{ branch }}
                    </SelectItem>
                  </SelectContent>
                </Select>
              </label>
              <label class="space-y-1.5 text-xs font-medium">
                <span>{{ t("git.remoteAdmin.remote") }}</span>
                <Select v-model="selectedRemote" :disabled="!remotes.length || !!mutation">
                  <SelectTrigger class="w-full" :aria-label="t('git.remoteAdmin.remote')">
                    <SelectValue :placeholder="t('git.remoteAdmin.noRemote')" />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem v-for="remote in remotes" :key="remote.name" :value="remote.name">
                      {{ remote.name }}
                    </SelectItem>
                  </SelectContent>
                </Select>
              </label>
              <label class="space-y-1.5 text-xs font-medium" for="git-upstream-branch">
                <span>{{ t("git.remoteAdmin.remoteBranch") }}</span>
                <Input
                  id="git-upstream-branch"
                  v-model="upstreamBranch"
                  :placeholder="t('git.remoteAdmin.remoteBranchPlaceholder')"
                  :disabled="!remotes.length || !!mutation"
                />
              </label>
            </div>

            <div class="mt-3 flex flex-wrap items-center justify-between gap-3">
              <p class="min-w-0 text-xs text-muted-foreground">
                {{ t("git.remoteAdmin.currentUpstream") }}:
                <code v-if="currentUpstream" class="break-all text-foreground">{{
                  currentUpstream
                }}</code>
                <span v-else>{{ t("git.remoteAdmin.noUpstream") }}</span>
              </p>
              <div class="flex items-center gap-2">
                <Button
                  v-if="selectedTrack"
                  variant="outline"
                  size="sm"
                  :disabled="!!mutation"
                  @click="unsetUpstream"
                >
                  <Loader2 v-if="mutation === 'unset'" class="h-3.5 w-3.5 animate-spin" />
                  <Unlink v-else class="h-3.5 w-3.5" />
                  {{
                    t(mutation === "unset" ? "git.remoteAdmin.unsetting" : "git.remoteAdmin.unset")
                  }}
                </Button>
                <Button size="sm" :disabled="!canSetUpstream" @click="setUpstream">
                  <Loader2 v-if="mutation === 'upstream'" class="h-3.5 w-3.5 animate-spin" />
                  <Link2 v-else class="h-3.5 w-3.5" />
                  {{
                    t(mutation === "upstream" ? "git.remoteAdmin.setting" : "git.remoteAdmin.set")
                  }}
                </Button>
              </div>
            </div>
            <p v-if="!remotes.length" class="mt-3 text-xs text-amber-600 dark:text-amber-400">
              {{ t("git.remoteAdmin.noRemotesHint") }}
            </p>
          </section>
        </div>
      </ScrollArea>
      <DialogFooter class="border-t px-5 py-3">
        <Button variant="outline" :disabled="!!mutation" @click="open = false">
          {{ t("common.close") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>

  <Dialog v-model:open="editorOpen">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>
          {{ t(editingName ? "git.remoteAdmin.editTitle" : "git.remoteAdmin.addTitle") }}
        </DialogTitle>
        <DialogDescription>{{ t("git.remoteAdmin.editorDescription") }}</DialogDescription>
      </DialogHeader>
      <form class="space-y-4" @submit.prevent="saveRemote">
        <div class="space-y-1.5">
          <label class="text-sm font-medium" for="git-remote-name">
            {{ t("git.remoteAdmin.nameLabel") }}
          </label>
          <Input
            id="git-remote-name"
            v-model="remoteName"
            :placeholder="t('git.remoteAdmin.namePlaceholder')"
            :disabled="!!editingName || mutation === 'remote'"
            autofocus
          />
          <p v-if="editingName" class="text-xs text-muted-foreground">
            {{ t("git.remoteAdmin.nameLocked") }}
          </p>
        </div>
        <div class="space-y-1.5">
          <label class="text-sm font-medium" for="git-remote-url">
            {{ t("git.remoteAdmin.urlLabel") }}
          </label>
          <Input
            id="git-remote-url"
            v-model="remoteUrl"
            :placeholder="t('git.remoteAdmin.urlPlaceholder')"
            :disabled="mutation === 'remote'"
            spellcheck="false"
          />
        </div>
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            :disabled="mutation === 'remote'"
            @click="editorOpen = false"
          >
            {{ t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="!canSaveRemote">
            <Loader2 v-if="mutation === 'remote'" class="h-3.5 w-3.5 animate-spin" />
            {{ t(mutation === "remote" ? "common.saving" : "common.save") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>

  <Dialog :open="!!deleteTarget" @update:open="!$event && (deleteTarget = null)">
    <DialogContent>
      <DialogHeader>
        <DialogTitle>{{ t("git.remoteAdmin.deleteTitle") }}</DialogTitle>
        <DialogDescription>
          {{ t("git.remoteAdmin.deleteConfirm", { name: deleteTarget?.name ?? "" }) }}
        </DialogDescription>
      </DialogHeader>
      <p v-if="deleteTarget" class="break-all rounded-md bg-muted p-2 font-mono text-xs">
        {{ deleteTarget.url }}
      </p>
      <p class="text-xs text-muted-foreground">{{ t("git.remoteAdmin.deleteHint") }}</p>
      <DialogFooter>
        <Button variant="outline" :disabled="mutation === 'delete'" @click="deleteTarget = null">
          {{ t("common.cancel") }}
        </Button>
        <Button variant="destructive" :disabled="mutation === 'delete'" @click="removeRemote">
          <Loader2 v-if="mutation === 'delete'" class="h-3.5 w-3.5 animate-spin" />
          <Trash2 v-else class="h-3.5 w-3.5" />
          {{ t(mutation === "delete" ? "git.remoteAdmin.deleting" : "common.delete") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
