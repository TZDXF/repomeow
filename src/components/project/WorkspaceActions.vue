<script setup lang="ts">
import { ref, defineAsyncComponent } from "vue";
import { useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { FileText, FolderGit2, GitBranch, Layers, PanelsTopLeft } from "@lucide/vue";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import ScrollArea from "@/components/common/ScrollArea.vue";
import ProjectGitSummary from "@/components/project/ProjectGitSummary.vue";
import ProjectTags from "@/components/project/ProjectTags.vue";
import { useTabsStore } from "@/stores/tabs";
import type { Project } from "@/types";

const DailyReportDialog = defineAsyncComponent(
    () => import("@/components/report/DailyReportDialog.vue"),
  ),
  props = defineProps<{ projects: Project[] }>(),
  emit = defineEmits<{ close: [] }>(),
  { t } = useI18n(),
  router = useRouter(),
  tabs = useTabsStore(),
  report = ref(false);
function openTabs() {
  tabs.openProjects(props.projects.map((p) => p.id));
  const first = props.projects[0];
  if (first) {
    void router.push(tabs.getProjectPath(first.id));
  }
  emit("close");
}
</script>
<template>
  <DailyReportDialog
    v-if="report"
    :open="report"
    :initial-project-ids="projects.map((p) => p.id)"
    @update:open="!$event && emit('close')"
  />
  <Dialog v-else :open="true" @update:open="!$event && emit('close')">
    <DialogContent
      class="flex max-h-[calc(100vh-2rem)] flex-col gap-0 overflow-hidden p-0 sm:max-w-2xl"
    >
      <header class="border-b px-5 py-4 pr-12">
        <div class="flex items-center gap-3">
          <span
            class="flex size-10 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary"
          >
            <Layers class="size-5" />
          </span>
          <div class="min-w-0">
            <DialogTitle class="flex items-center gap-2">
              {{ t("workbench.batch") }}
              <Badge variant="secondary" class="px-1.5 tabular-nums">{{ projects.length }}</Badge>
            </DialogTitle>
            <DialogDescription class="mt-1">
              {{ t("workbench.batchDescription") }}
            </DialogDescription>
          </div>
        </div>
      </header>

      <div class="min-h-0 px-5 py-4">
        <div class="mb-2 flex items-center justify-between gap-3">
          <h3 class="text-xs font-medium text-muted-foreground">
            {{ t("workbench.batchProjects") }}
          </h3>
          <span class="text-xs tabular-nums text-muted-foreground">{{ projects.length }}</span>
        </div>
        <ScrollArea class="max-h-[min(420px,50vh)] rounded-lg border bg-muted/10">
          <ul class="divide-y divide-border/70">
            <li
              v-for="project in projects"
              :key="project.id"
              class="flex gap-3 px-3 py-3 transition-colors hover:bg-accent/40"
            >
              <span
                class="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-md bg-background text-muted-foreground shadow-sm ring-1 ring-border/60"
              >
                <FolderGit2 class="size-4" />
              </span>
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <span class="truncate text-sm font-medium" :title="project.name">
                    {{ project.name }}
                  </span>
                  <Badge
                    v-if="!project.path_exists"
                    variant="destructive"
                    class="shrink-0 px-1.5 py-0 text-[11px]"
                  >
                    {{ t("projects.status.pathMissing") }}
                  </Badge>
                  <div
                    v-if="project.git?.is_repo"
                    class="ml-auto flex shrink-0 items-center gap-2 text-xs text-muted-foreground"
                  >
                    <span class="hidden items-center gap-1 sm:flex">
                      <GitBranch class="size-3" />
                      <span class="max-w-32 truncate">{{
                        project.git.branch ?? t("common.unknown")
                      }}</span>
                    </span>
                    <ProjectGitSummary :git="project.git" />
                  </div>
                </div>
                <p
                  class="mt-1 truncate font-mono text-xs text-muted-foreground"
                  :title="project.path"
                >
                  {{ project.path }}
                </p>
                <ProjectTags
                  v-if="project.tags.length"
                  :tags="project.tags"
                  :limit="4"
                  class="mt-2"
                />
              </div>
            </li>
          </ul>
        </ScrollArea>
      </div>

      <footer
        class="flex flex-col-reverse gap-2 border-t bg-muted/20 px-5 py-4 sm:flex-row sm:justify-end"
      >
        <Button variant="outline" @click="report = true">
          <FileText />
          {{ t("report.title") }}
        </Button>
        <Button @click="openTabs">
          <PanelsTopLeft />
          {{ t("workbench.openTabs") }}
        </Button>
      </footer>
    </DialogContent>
  </Dialog>
</template>
