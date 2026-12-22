<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useRoute } from "vue-router";
import { useI18n } from "vue-i18n";
import CodePulseCard from "@/components/project/CodePulseCard.vue";
import { cmd } from "@/lib/tauri";
import type { Project } from "@/types";

const route = useRoute(),
  { t } = useI18n(),
  project = ref<Project | null>(null),
  error = ref("");

onMounted(async () => {
  const id = Number(route.params.id);
  if (!Number.isFinite(id)) {
    error.value = t("projects.detail.notFound");
    return;
  }
  try {
    project.value = await cmd<Project>("get_project", { id });
  } catch (e) {
    error.value = String(e instanceof Error ? e.message : e);
  }
});
</script>

<template>
  <div class="h-full w-full overflow-hidden bg-transparent text-foreground">
    <CodePulseCard v-if="project" :project="project" standalone />
    <div v-else class="flex h-full items-center justify-center p-6 text-sm text-muted-foreground">
      {{ error || t("codePulse.loadingProject") }}
    </div>
  </div>
</template>
