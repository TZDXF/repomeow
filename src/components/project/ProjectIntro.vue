<script setup lang="ts">
import { computed, provide, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { openUrl } from "@tauri-apps/plugin-opener";
import { BookOpenText, ExternalLink } from "@lucide/vue";
import SafeMarkdown from "@/components/markdown/SafeMarkdown.vue";
import { MD_BASE_PATH_KEY, MD_ROOT_PATH_KEY } from "@/components/markdown/keys";
import { Button } from "@/components/ui/button";
import { useSettingsStore } from "@/stores/settings";
import { cmd } from "@/lib/tauri";
import { hasScheme, resolvePath, safeLinkHref, truncateMarkdownLines } from "@/lib/markdown";
import { isInsidePath } from "@/lib/path";
import { openLocalPath } from "@/lib/open-with";
import CodePulseCard from "./CodePulseCard.vue";
import type { Project, ProjectReadme } from "@/types";

const props = defineProps<{
    project: Project;
  }>(),
  { t } = useI18n(),
  router = useRouter(),
  settingsStore = useSettingsStore(),
  readme = ref<ProjectReadme | null>(null),
  loading = ref(false),
  errorMessage = ref("");

let loadGeneration = 0;

provide(MD_BASE_PATH_KEY, () => props.project.path);
provide(MD_ROOT_PATH_KEY, () => props.project.path);

const previewReadme = computed(() => truncateMarkdownLines(readme.value?.content ?? "")),
  showReadmeFade = computed(
    () => previewReadme.value.omittedLines > 0 || !!readme.value?.truncated,
  );

async function loadReadme() {
  const generation = ++loadGeneration;
  loading.value = true;
  errorMessage.value = "";
  try {
    const result = await cmd<ProjectReadme | null>("read_project_readme", {
      path: props.project.path,
    });
    if (generation === loadGeneration) {
      readme.value = result;
    }
  } catch (error) {
    if (generation === loadGeneration) {
      errorMessage.value = String(error instanceof Error ? error.message : error);
    }
  } finally {
    if (generation === loadGeneration) {
      loading.value = false;
    }
  }
}

async function onReadmeBodyClick(event: MouseEvent) {
  const anchor = (event.target as HTMLElement | null)?.closest("a"),
    href = safeLinkHref(anchor?.getAttribute("href") ?? null);
  if (!href || href.startsWith("#")) {
    return;
  }
  event.preventDefault();
  try {
    if (hasScheme(href)) {
      await openUrl(href);
      return;
    }
    const resolved = resolvePath(props.project.path, href);
    if (isInsidePath(props.project.path, resolved)) {
      await openLocalPath(resolved);
    }
  } catch {
    // README 中指向已移动文件的相对链接忽略
  }
}

watch(
  () => props.project.path,
  () => void loadReadme(),
  { immediate: true },
);
</script>

<template>
  <div class="grid items-start gap-4 px-6 py-5 lg:grid-cols-[minmax(0,1fr)_270px]">
    <section
      class="min-w-0 overflow-hidden rounded-2xl border bg-card text-card-foreground shadow-sm"
    >
      <header class="flex flex-wrap items-center gap-2 border-b px-4 py-3">
        <div
          class="flex size-8 items-center justify-center rounded-xl bg-indigo-500/10 text-indigo-500"
        >
          <BookOpenText class="size-4" />
        </div>
        <div class="min-w-0">
          <h2 class="text-sm font-semibold">{{ t("codePulse.readmeTitle") }}</h2>
          <p class="truncate text-xs text-muted-foreground">
            {{ readme?.fileName || t("codePulse.readmeSubtitle") }}
          </p>
        </div>
        <div class="ml-auto flex items-center gap-1">
          <Button
            variant="ghost"
            size="icon-sm"
            class="size-8"
            :title="t('codePulse.openInFiles')"
            :aria-label="t('codePulse.openInFiles')"
            @click="router.push(`/projects/${project.id}/files`)"
          >
            <ExternalLink class="size-3.5" />
          </Button>
        </div>
      </header>

      <div
        v-if="errorMessage"
        class="m-4 rounded-lg bg-destructive/10 px-3 py-2 text-xs text-destructive"
      >
        {{ errorMessage }}
      </div>
      <div v-else-if="loading && !readme" class="flex flex-col gap-3 p-6">
        <div class="h-5 w-2/5 animate-pulse rounded bg-muted" />
        <div class="h-3 w-4/5 animate-pulse rounded bg-muted" />
        <div class="h-3 w-3/5 animate-pulse rounded bg-muted" />
        <div class="h-24 w-full animate-pulse rounded bg-muted/60" />
      </div>
      <div v-else-if="readme" class="readme-surface min-w-0 px-6 py-5" @click="onReadmeBodyClick">
        <div :class="showReadmeFade ? 'readme-preview-fade' : ''">
          <SafeMarkdown
            mode="static"
            :content="previewReadme.content"
            :locale="settingsStore.language"
          />
        </div>
      </div>
      <div v-else class="flex flex-col items-center gap-2 py-16 text-center text-muted-foreground">
        <BookOpenText class="size-9 opacity-40" />
        <p class="text-sm font-medium">{{ t("codePulse.noReadme") }}</p>
        <p class="text-xs">{{ t("codePulse.noReadmeHint") }}</p>
      </div>
    </section>

    <aside class="flex min-w-0 flex-col gap-3">
      <CodePulseCard :key="project.id" :project="project" compact />
    </aside>
  </div>
</template>

<style scoped>
.readme-preview-fade {
  -webkit-mask-image: linear-gradient(to bottom, #000 0%, #000 calc(100% - 96px), transparent 100%);
  mask-image: linear-gradient(to bottom, #000 0%, #000 calc(100% - 96px), transparent 100%);
}
</style>
