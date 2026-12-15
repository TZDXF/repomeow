<script setup lang="ts">
import { useI18n } from "vue-i18n";
import type { GitStatus } from "@/types";

defineProps<{ git: GitStatus | null }>();
const { t } = useI18n();
</script>
<template>
  <span
    v-if="git?.is_repo"
    class="inline-flex min-w-0 items-center gap-1 truncate text-xs tabular-nums"
  >
    <span v-if="git.staged" :title="t('git.staged')" class="text-emerald-600"
      >+{{ git.staged }}</span
    >
    <span v-if="git.modified" :title="t('git.modified')" class="text-amber-600"
      >~{{ git.modified }}</span
    >
    <span v-if="git.untracked" :title="t('git.untracked')">?{{ git.untracked }}</span>
    <span v-if="git.ahead" :title="t('projects.summary.unpushed')" class="text-sky-600"
      >↑{{ git.ahead }}</span
    >
    <span v-if="git.remote_ahead" :title="t('projects.summary.remoteAhead')" class="text-amber-600"
      >↓{{ git.remote_ahead }}</span
    >
    <span
      v-if="!(git.staged || git.modified || git.untracked || git.ahead || git.remote_ahead)"
      class="text-muted-foreground"
      >{{ t("projects.summary.clean") }}</span
    >
  </span>
</template>
