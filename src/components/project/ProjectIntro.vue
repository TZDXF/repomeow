<script setup lang="ts">
import { computed, onUnmounted, provide, ref, watch, type CSSProperties } from "vue";
import { useI18n } from "vue-i18n";
import { useElementSize, useLocalStorage } from "@vueuse/core";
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
import {
  clampIntroSidebarWidth,
  INTRO_SIDEBAR_DEFAULT_WIDTH,
  INTRO_SIDEBAR_KEYBOARD_STEP,
  INTRO_SIDEBAR_MAX_WIDTH,
  INTRO_SIDEBAR_MIN_WIDTH,
  introSidebarBounds,
  introSidebarWidthAfterDrag,
  introSidebarWidthAfterKey,
} from "@/lib/intro-layout";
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

// 右侧栏宽度与首页操作栏一致走 localStorage，窗口缩放时仅约束展示值，保留用户偏好。
const sidebarWidth = useLocalStorage("repomeow:intro-sidebar-width", INTRO_SIDEBAR_DEFAULT_WIDTH),
  splitRow = ref<HTMLElement>(),
  sidebarPanel = ref<HTMLElement>(),
  { width: splitRowWidth } = useElementSize(splitRow),
  resizingSidebar = ref(false),
  sidebarBounds = computed(() =>
    splitRowWidth.value > 0
      ? introSidebarBounds(splitRowWidth.value)
      : { min: INTRO_SIDEBAR_MIN_WIDTH, max: INTRO_SIDEBAR_MAX_WIDTH },
  ),
  renderedSidebarWidth = computed(() => {
    if (splitRowWidth.value > 0) {
      return clampIntroSidebarWidth(sidebarWidth.value, splitRowWidth.value);
    }
    const stored = Number(sidebarWidth.value);
    return Number.isFinite(stored) && stored > 0
      ? Math.min(stored, INTRO_SIDEBAR_MAX_WIDTH)
      : INTRO_SIDEBAR_DEFAULT_WIDTH;
  }),
  sidebarStyle = computed(
    (): CSSProperties =>
      ({ "--intro-sidebar-width": `${Math.round(renderedSidebarWidth.value)}px` }) as CSSProperties,
  );

let stopSidebarResize: (() => void) | undefined;

function startSidebarResize(event: PointerEvent) {
  const handle = event.currentTarget as HTMLElement | null,
    row = splitRow.value,
    panel = sidebarPanel.value;
  if (event.button !== 0 || !handle || !row || !panel) {
    return;
  }
  event.preventDefault();
  stopSidebarResize?.();

  const pointerId = event.pointerId,
    startX = event.clientX,
    startWidth = panel.getBoundingClientRect().width,
    previousCursor = document.body.style.cursor,
    previousUserSelect = document.body.style.userSelect;
  let stopped = false;

  resizingSidebar.value = true;
  document.body.style.cursor = "col-resize";
  document.body.style.userSelect = "none";
  try {
    handle.setPointerCapture(pointerId);
  } catch {
    // 指针已释放等边界场景仍由后续 up/cancel 收尾
  }

  const onMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) {
        return;
      }
      sidebarWidth.value = introSidebarWidthAfterDrag(
        startWidth,
        startX,
        moveEvent.clientX,
        row.clientWidth,
      );
    },
    onEnd = (endEvent?: Event) => {
      if (stopped || (endEvent && "pointerId" in endEvent && endEvent.pointerId !== pointerId)) {
        return;
      }
      stopped = true;
      resizingSidebar.value = false;
      document.body.style.cursor = previousCursor;
      document.body.style.userSelect = previousUserSelect;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      window.removeEventListener("lostpointercapture", onEnd);
      window.removeEventListener("blur", onEnd);
      try {
        if (handle.hasPointerCapture(pointerId)) {
          handle.releasePointerCapture(pointerId);
        }
      } catch {
        // 捕获已失效时无需主动释放
      }
      if (stopSidebarResize === onEnd) {
        stopSidebarResize = undefined;
      }
    };

  stopSidebarResize = onEnd;
  // 监听挂到 window:setPointerCapture 抛错或提前失效时,指针移出手柄再松开/取消/窗口失焦也能收尾
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onEnd);
  window.addEventListener("pointercancel", onEnd);
  window.addEventListener("lostpointercapture", onEnd);
  window.addEventListener("blur", onEnd);
}

function resizeSidebarWithKeyboard(event: KeyboardEvent) {
  const rowWidth = splitRowWidth.value || splitRow.value?.clientWidth || 0,
    nextWidth = introSidebarWidthAfterKey(
      event.key,
      renderedSidebarWidth.value,
      rowWidth,
      event.shiftKey ? INTRO_SIDEBAR_KEYBOARD_STEP * 3 : INTRO_SIDEBAR_KEYBOARD_STEP,
    );
  if (nextWidth == null || rowWidth <= 0) {
    return;
  }
  event.preventDefault();
  sidebarWidth.value = nextWidth;
}

function resetSidebarWidth() {
  sidebarWidth.value = INTRO_SIDEBAR_DEFAULT_WIDTH;
}

onUnmounted(() => stopSidebarResize?.());
</script>

<template>
  <div class="px-6 py-5" :class="{ 'select-none': resizingSidebar }">
    <div ref="splitRow" class="flex flex-col gap-4 lg:flex-row lg:items-start lg:gap-0">
      <section
        class="w-full min-w-0 overflow-hidden rounded-2xl border bg-card text-card-foreground shadow-sm lg:w-auto lg:flex-1"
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
        <div
          v-else
          class="flex flex-col items-center gap-2 py-16 text-center text-muted-foreground"
        >
          <BookOpenText class="size-9 opacity-40" />
          <p class="text-sm font-medium">{{ t("codePulse.noReadme") }}</p>
          <p class="text-xs">{{ t("codePulse.noReadmeHint") }}</p>
        </div>
      </section>

      <div
        role="separator"
        tabindex="0"
        aria-orientation="vertical"
        :aria-label="t('workbench.resizeSidebar')"
        :title="t('workbench.resizeSidebar')"
        :aria-valuemin="sidebarBounds.min"
        :aria-valuemax="sidebarBounds.max"
        :aria-valuenow="Math.round(renderedSidebarWidth)"
        class="hidden w-1.5 shrink-0 cursor-col-resize touch-none rounded-full select-none outline-none transition-colors hover:bg-primary/40 focus-visible:bg-primary/50 lg:block lg:self-stretch"
        :class="resizingSidebar ? 'bg-primary/50' : 'bg-transparent'"
        @pointerdown="startSidebarResize"
        @keydown="resizeSidebarWithKeyboard"
        @dblclick="resetSidebarWidth"
      />

      <aside
        ref="sidebarPanel"
        class="intro-aside flex shrink-0 flex-col gap-3"
        :style="sidebarStyle"
      >
        <slot name="worktree" />
        <CodePulseCard :key="project.id" :project="project" compact />
      </aside>
    </div>
  </div>
</template>

<style scoped>
.intro-aside {
  width: 100%;
}

@media (min-width: 1024px) {
  .intro-aside {
    width: var(--intro-sidebar-width);
  }
}

.readme-preview-fade {
  -webkit-mask-image: linear-gradient(to bottom, #000 0%, #000 calc(100% - 96px), transparent 100%);
  mask-image: linear-gradient(to bottom, #000 0%, #000 calc(100% - 96px), transparent 100%);
}
</style>
