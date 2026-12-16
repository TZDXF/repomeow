<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Star, Search } from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Switch } from "@/components/ui/switch";
import { Button } from "@/components/ui/button";
import TrackingProjectPicker from "./TrackingProjectPicker.vue";
import { useTrackingProjects } from "@/composables/useTrackingProjects";
import { favoritesFirst, matchesTrackingProject, type TrackingChange } from "@/lib/tracking";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import type { Project } from "@/types";

const { t } = useI18n(),
  store = useProjectsStore(),
  settings = useSettingsStore(),
  { projects: allProjects, loading, saving, save } = useTrackingProjects(),
  pickerOpen = ref(false),
  searchInput = ref(""),
  projects = computed(() => favoritesFirst(allProjects.value)),
  favoriteCount = computed(() => allProjects.value.filter((p) => p.favorited_at != null).length),
  filteredProjects = computed(() =>
    projects.value.filter((p) => matchesTrackingProject(p, searchInput.value)),
  ),
  /**
   * 逐项目切换中的 pending 集合:只用来挡住连点(命令乱序),**不绑定 `disabled`**。
   * `Switch` 的 `disabled:cursor-not-allowed` / `opacity-50` 会让「关一下」看起来像
   * 被禁用(TZD-236 同源缺陷),这里改用 `aria-busy` 表示切换中。
   */
  pendingIds = ref<Set<number>>(new Set());

async function toggle(project: Project, enabled: boolean) {
  if (pendingIds.value.has(project.id)) {
    return;
  }
  pendingIds.value.add(project.id);
  try {
    await store.setAutoPull(project.id, enabled);
    project.auto_pull = enabled;
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    pendingIds.value.delete(project.id);
  }
}

/** Wiki 自动更新开关的切换中状态(与跟踪开关分开,互不阻塞) */
const wikiPendingIds = ref<Set<number>>(new Set());

async function toggleWiki(project: Project, enabled: boolean) {
  if (wikiPendingIds.value.has(project.id)) {
    return;
  }
  wikiPendingIds.value.add(project.id);
  try {
    await store.setWikiAutoUpdate(project.id, enabled);
    project.wiki_auto_update = enabled;
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    wikiPendingIds.value.delete(project.id);
  }
}

/** Wiki 开关提示:全局已开启时项目值被忽略,否则可独立配置。 */
function wikiToggleTitle(): string {
  if (settings.wikiAutoUpdate) {
    return t("settings.tracking.wikiToggleGloballyOn");
  }
  return t("settings.tracking.wikiToggleHint");
}

// ── 项目级更新通知(与「是否拉取/是否更新」互不影响) ───────────────────────

/** 两个通知开关各自维护 pending 集合,不阻塞拉取/更新开关 */
const gitNotifyPendingIds = ref<Set<number>>(new Set()),
  wikiNotifyPendingIds = ref<Set<number>>(new Set());

async function toggleGitNotify(project: Project, enabled: boolean) {
  if (gitNotifyPendingIds.value.has(project.id)) {
    return;
  }
  gitNotifyPendingIds.value.add(project.id);
  try {
    await store.setNotifyGitUpdate(project.id, enabled);
    project.notify_git_update = enabled;
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    gitNotifyPendingIds.value.delete(project.id);
  }
}

async function toggleWikiNotify(project: Project, enabled: boolean) {
  if (wikiNotifyPendingIds.value.has(project.id)) {
    return;
  }
  wikiNotifyPendingIds.value.add(project.id);
  try {
    await store.setNotifyWikiUpdate(project.id, enabled);
    project.notify_wiki_update = enabled;
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    wikiNotifyPendingIds.value.delete(project.id);
  }
}

// ── Wiki 自动增量更新(跟踪联动) ──────────────────────────────────────────

async function toggleWikiAutoUpdate(enabled: boolean) {
  try {
    await settings.setWikiAutoUpdate(enabled);
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  }
}
async function saveProjects(changes: TrackingChange[]) {
  if (await save(changes)) {
    pickerOpen.value = false;
  }
}
</script>

<template>
  <section class="flex h-full flex-col">
    <h2 class="text-base font-semibold">
      {{ t("settings.categories.tracking") }}
    </h2>
    <p class="mt-1 text-sm text-muted-foreground">
      {{ t("settings.tracking.description") }}
    </p>

    <!-- Wiki 自动增量更新(跟踪联动) -->
    <div class="mt-4 flex items-center justify-between gap-3 rounded-md border px-3 py-2.5">
      <div class="min-w-0 flex-1">
        <p class="text-sm font-medium">{{ t("settings.tracking.wikiAutoUpdateLabel") }}</p>
        <p class="mt-0.5 text-xs text-muted-foreground">
          {{ t("settings.tracking.wikiAutoUpdateHint") }}
        </p>
      </div>
      <Switch
        class="shrink-0"
        :model-value="settings.wikiAutoUpdate"
        :title="t('settings.tracking.wikiAutoUpdateLabel')"
        @update:model-value="toggleWikiAutoUpdate"
      />
    </div>

    <div class="mt-4 flex flex-wrap items-center gap-2">
      <span class="text-xs text-muted-foreground">{{
        t("settings.tracking.count", { count: favoriteCount, total: projects.length })
      }}</span>
      <div class="relative min-w-40 flex-1">
        <Search class="absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
        <Input
          v-model="searchInput"
          :placeholder="t('settings.tracking.searchPlaceholder')"
          class="h-8 pl-8 text-sm"
        />
      </div>
      <Button v-if="projects.length" size="sm" @click="pickerOpen = true">{{
        t("settings.tracking.batch")
      }}</Button>
    </div>
    <TrackingProjectPicker
      v-if="pickerOpen"
      :projects="projects"
      :saving="saving"
      @close="pickerOpen = false"
      @save="saveProjects"
    />

    <ScrollArea class="project-list mt-3 min-h-0 flex-1 rounded-md border">
      <table class="w-full table-fixed text-sm">
        <thead class="sticky top-0 z-10 bg-background">
          <tr class="border-b text-left text-xs text-muted-foreground">
            <th class="px-3 py-2 font-medium">
              {{ t("settings.tracking.columns.project") }}
            </th>
            <th class="w-20 px-1 py-2 text-center font-medium">
              {{ t("settings.tracking.columns.tracking") }}
            </th>
            <th class="w-20 px-1 py-2 text-center font-medium">
              {{ t("settings.tracking.columns.wiki") }}
            </th>
            <th
              class="w-20 px-1 py-2 text-center font-medium"
              :title="t('settings.tracking.columns.notifyGitHint')"
            >
              {{ t("settings.tracking.columns.notifyGit") }}
            </th>
            <th
              class="w-20 px-1 py-2 text-center font-medium"
              :title="t('settings.tracking.columns.notifyWikiHint')"
            >
              {{ t("settings.tracking.columns.notifyWiki") }}
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="p in filteredProjects"
            :key="p.id"
            class="project-row border-b transition-colors last:border-0 hover:bg-accent/60"
          >
            <td class="px-3 py-2">
              <div class="flex items-start gap-1.5">
                <button
                  type="button"
                  class="shrink-0 rounded p-1 hover:bg-accent"
                  :title="
                    t(
                      p.favorited_at != null
                        ? 'projects.actions.unfavorite'
                        : 'projects.actions.favorite',
                    )
                  "
                  :aria-label="`${t(p.favorited_at != null ? 'projects.actions.unfavorite' : 'projects.actions.favorite')}: ${p.name}`"
                  @click="
                    save([{ project: p, field: 'favorite', enabled: p.favorited_at == null }])
                  "
                >
                  <Star
                    class="size-4"
                    :class="
                      p.favorited_at != null
                        ? 'fill-yellow-400 text-yellow-500'
                        : 'text-muted-foreground'
                    "
                  />
                </button>
                <div class="min-w-0 flex-1">
                  <div class="flex flex-wrap items-center gap-x-1.5 gap-y-1">
                    <p
                      class="max-w-full font-medium leading-6 [overflow-wrap:anywhere]"
                      :title="p.path"
                    >
                      {{ p.name }}
                    </p>
                    <Badge
                      v-for="tag in p.tags"
                      :key="tag.id"
                      variant="secondary"
                      class="h-auto min-h-5 max-w-full whitespace-normal px-1.5 py-0 text-[11px] [overflow-wrap:anywhere]"
                      :style="{ backgroundColor: tag.color + '22', color: tag.color }"
                    >
                      {{ tag.name }}
                    </Badge>
                  </div>
                  <p
                    v-if="p.description"
                    class="mt-0.5 truncate text-xs text-muted-foreground"
                    :title="p.description"
                  >
                    {{ p.description }}
                  </p>
                </div>
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="project-option flex items-center justify-center gap-1.5">
                <span class="hidden text-xs text-muted-foreground">{{
                  t("settings.tracking.columns.tracking")
                }}</span>
                <Switch
                  :aria-label="`${p.name}: ${t('settings.tracking.columns.tracking')}`"
                  :model-value="p.auto_pull"
                  :aria-busy="pendingIds.has(p.id)"
                  :title="t('settings.tracking.toggleHint')"
                  @update:model-value="toggle(p, $event)"
                />
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="project-option flex items-center justify-center gap-1.5">
                <span class="hidden text-xs text-muted-foreground">{{
                  t("settings.tracking.columns.wiki")
                }}</span>
                <!-- 全局已开启时项目值被忽略:这个 disabled 是语义需要,与切换中的 pending 无关 -->
                <Switch
                  :aria-label="`${p.name}: ${t('settings.tracking.columns.wiki')}`"
                  :model-value="p.wiki_auto_update"
                  :disabled="settings.wikiAutoUpdate"
                  :aria-busy="wikiPendingIds.has(p.id)"
                  :title="wikiToggleTitle()"
                  @update:model-value="toggleWiki(p, $event)"
                />
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="project-option flex items-center justify-center gap-1.5">
                <span class="hidden text-xs text-muted-foreground">{{
                  t("settings.tracking.columns.notifyGit")
                }}</span>
                <Switch
                  :aria-label="`${p.name}: ${t('settings.tracking.columns.notifyGit')}`"
                  :model-value="p.notify_git_update"
                  :aria-busy="gitNotifyPendingIds.has(p.id)"
                  :title="t('settings.tracking.notifyGitHint')"
                  @update:model-value="toggleGitNotify(p, $event)"
                />
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="project-option flex items-center justify-center gap-1.5">
                <span class="hidden text-xs text-muted-foreground">{{
                  t("settings.tracking.columns.notifyWiki")
                }}</span>
                <Switch
                  :aria-label="`${p.name}: ${t('settings.tracking.columns.notifyWiki')}`"
                  :model-value="p.notify_wiki_update"
                  :aria-busy="wikiNotifyPendingIds.has(p.id)"
                  :title="t('settings.tracking.notifyWikiHint')"
                  @update:model-value="toggleWikiNotify(p, $event)"
                />
              </div>
            </td>
          </tr>
          <tr v-if="!filteredProjects.length">
            <td colspan="5" class="py-8 text-center text-xs text-muted-foreground">
              {{
                loading
                  ? t("common.loading")
                  : !allProjects.length
                    ? t("settings.tracking.empty")
                    : t("settings.tracking.noMatch")
              }}
            </td>
          </tr>
        </tbody>
      </table>
    </ScrollArea>
  </section>
</template>

<style scoped>
.project-list {
  container-type: inline-size;
}

/* 设置侧栏占宽可变，按列表实际宽度切换布局，而非按窗口宽度。 */
@container (width < 38rem) {
  table,
  tbody {
    display: block;
  }
  thead {
    display: none;
  }
  .project-row {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    padding: 0.75rem;
    gap: 0.625rem 0.5rem;
  }
  .project-row > td {
    min-width: 0;
    padding: 0;
  }
  .project-row > td:first-child {
    grid-column: 1 / -1;
  }
  .project-option > span {
    display: block;
  }
}

@container (width < 30rem) {
  .project-row {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .project-option {
    justify-content: space-between;
  }
}
</style>
