<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { GitBranch, Radar } from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import ProjectTags from "./ProjectTags.vue";
import ProjectGitSummary from "./ProjectGitSummary.vue";
import FavoriteToggle from "@/components/project/FavoriteToggle.vue";
import ProjectActionsMenu from "@/components/project/ProjectActionsMenu.vue";
import type { Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{ project: Project }>(),
  router = useRouter();

function open() {
  router.push(`/projects/${props.project.id}`);
}
</script>

<template>
  <div
    class="project-card group flex min-w-0 cursor-pointer flex-col gap-2 rounded-lg border bg-card p-3 transition-colors hover:bg-accent/60"
    @click="open"
  >
    <div class="flex items-center justify-between gap-2">
      <span class="flex min-w-0 items-center gap-1.5">
        <button
          class="truncate text-left text-sm font-medium"
          :title="`${project.name}\n${project.path}`"
        >
          {{ project.name }}
        </button>
        <span v-if="project.auto_pull" class="shrink-0" :title="t('git.tracking.hint')">
          <Radar class="h-3.5 w-3.5 text-muted-foreground" />
        </span>
        <Badge
          v-if="!project.path_exists"
          variant="destructive"
          class="shrink-0 px-1.5 py-0 text-[11px]"
          :title="t('projects.status.pathMissingHint')"
        >
          {{ t("projects.status.pathMissing") }}
        </Badge>
      </span>
      <div class="flex shrink-0 items-center">
        <FavoriteToggle :project="project" />
        <div
          class="flex items-center opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100"
        >
          <ProjectActionsMenu :project="project" />
        </div>
      </div>
    </div>
    <p
      v-if="project.description"
      class="truncate text-xs text-muted-foreground"
      :title="project.description"
    >
      {{ project.description }}
    </p>
    <ProjectTags v-if="project.tags.length" :tags="project.tags" :limit="3" />
    <div
      v-if="project.git?.is_repo"
      class="mt-auto flex items-center justify-between gap-2 text-xs text-muted-foreground"
    >
      <span class="flex min-w-0 items-center gap-1">
        <GitBranch class="size-3 shrink-0" />
        <span class="truncate">{{ project.git.branch ?? t("common.unknown") }}</span>
      </span>
      <ProjectGitSummary :git="project.git" />
    </div>
  </div>
</template>
