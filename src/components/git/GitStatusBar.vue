<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronDown, FolderGit2, GitBranch, Loader2, Settings2, UserRoundCog } from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import GitBranchMenu from "@/components/git/GitBranchMenu.vue";
import GitBranchTrackBadges from "@/components/git/GitBranchTrackBadges.vue";
import GitInitDialog from "@/components/git/GitInitDialog.vue";
import GitStashDialog from "@/components/git/GitStashDialog.vue";
import GitRemoteManager from "@/components/git/GitRemoteManager.vue";
import GitIdentityManager from "@/components/git/GitIdentityManager.vue";
import type { Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{ project: Project }>(),
  git = computed(() => props.project.git),
  /** 非 git 仓库时展示「初始化仓库」配置对话框 */
  initDialogOpen = ref(false),
  stashDialogOpen = ref(false),
  remoteManagerOpen = ref(false),
  identityManagerOpen = ref(false),
  ahead = computed(() => git.value?.ahead ?? 0),
  behind = computed(() => git.value?.behind ?? 0),
  /** 未提交变更总数(已暂存 + 已修改 + 未跟踪) */
  changes = computed(() => {
    const g = git.value;
    return g ? g.staged + g.modified + g.untracked : 0;
  }),
  /** 变更标记悬浮提示:三类变更明细 */
  changesTitle = computed(
    () =>
      `${t("git.staged")} ${git.value?.staged ?? 0} · ${t("git.modified")} ${git.value?.modified ?? 0} · ${t("git.untracked")} ${git.value?.untracked ?? 0}`,
  );
</script>

<template>
  <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-muted-foreground">
    <Button v-if="git && !git.is_repo" variant="outline" size="xs" @click="initDialogOpen = true">
      <FolderGit2 class="h-3.5 w-3.5" />
      {{ t("git.init.action") }}
    </Button>
    <GitInitDialog v-if="git && !git.is_repo" v-model:open="initDialogOpen" :project="project" />
    <template v-else-if="git">
      <GitBranchMenu :project="project" @open-stash="stashDialogOpen = true">
        <!-- 拉取/推送进行中:菜单点击后已关闭,loading 展示在触发徽标上 -->
        <template #default="{ op }">
          <Badge
            variant="secondary"
            class="cursor-pointer gap-1 transition-colors hover:bg-accent"
            :title="
              op === 'pull'
                ? t('git.pull.pulling')
                : op === 'push'
                  ? t('git.push.pushing')
                  : op === 'unshallow'
                    ? t('git.unshallow.loading')
                    : t('git.branch.switch')
            "
          >
            <Loader2 v-if="op" class="h-3 w-3 animate-spin" />
            <GitBranch v-else class="h-3 w-3" />
            <span class="max-w-40 truncate" :title="git.branch ?? undefined">{{
              git.branch ?? t("git.unknownBranch")
            }}</span>
            <!-- 远端更新(领先/落后)与未提交变更标记,点开下拉可执行对应操作 -->
            <GitBranchTrackBadges :ahead="ahead" :behind="behind" />
            <span
              v-if="changes > 0"
              class="h-1.5 w-1.5 rounded-full bg-amber-500"
              :title="changesTitle"
            />
            <ChevronDown class="h-3 w-3 opacity-60" />
          </Badge>
        </template>
      </GitBranchMenu>
      <GitStashDialog v-model:open="stashDialogOpen" :project="project" />
      <Button
        variant="ghost"
        size="icon-xs"
        :title="t('git.remoteAdmin.title')"
        :aria-label="t('git.remoteAdmin.title')"
        @click="remoteManagerOpen = true"
      >
        <Settings2 class="h-3.5 w-3.5" />
      </Button>
      <GitRemoteManager v-model:open="remoteManagerOpen" :project="project" />
      <Button
        variant="ghost"
        size="icon-xs"
        :title="t('git.identity.action')"
        :aria-label="t('git.identity.action')"
        @click="identityManagerOpen = true"
      >
        <UserRoundCog class="h-3.5 w-3.5" />
      </Button>
      <GitIdentityManager v-model:open="identityManagerOpen" :project="project" />
    </template>
  </div>
</template>
