<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { ChevronDown, Search } from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Switch } from "@/components/ui/switch";
import NotifyChannelSettings from "@/components/settings/NotifyChannelSettings.vue";
import { cmd } from "@/lib/tauri";
import { matchesTrackingProject } from "@/lib/tracking";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import type { Project } from "@/types";

const { t } = useI18n(),
  store = useProjectsStore(),
  settings = useSettingsStore(),
  /**
   * 本页独立维护全量项目列表,不走 store.projects:
   * 后者会被首页的搜索/标签筛选裁剪(筛选条件在 fetchProjects 时随 list_projects 下发),
   * 跟踪更新配置需要看到全部项目,与首页筛选互不影响。
   */
  allProjects = ref<Project[]>([]);

onMounted(async () => {
  try {
    allProjects.value = await cmd<Project[]>("list_projects", { query: null, tagIds: null });
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  }
});

/** 搜索关键字,匹配名称/描述/路径/标签 */
const searchInput = ref(""),
  filteredProjects = computed(() => {
    return allProjects.value.filter((project) =>
      matchesTrackingProject(project, searchInput.value),
    );
  }),
  trackedCount = computed(() => allProjects.value.filter((p) => p.auto_pull).length),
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

// ── 通知渠道管理(与「追踪更新」推送直接相关,在本页提供同一份管理界面) ──────

/** 默认收起:渠道管理是低频操作,展开时按需挂载以避免无谓的后端查询 */
const channelsOpen = ref(false);

// ── Wiki 自动增量更新(跟踪联动) ──────────────────────────────────────────

async function toggleWikiAutoUpdate(enabled: boolean) {
  try {
    await settings.setWikiAutoUpdate(enabled);
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  }
}
</script>

<template>
  <section class="flex h-full flex-col">
    <h2 class="text-base font-semibold">{{ t("settings.tracking.title") }}</h2>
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

    <!-- 通知渠道管理:推送能否到达取决于渠道配置,与追踪更新同属一页 -->
    <div class="mt-3 shrink-0 rounded-md border">
      <button
        type="button"
        class="flex w-full items-center justify-between gap-3 px-3 py-2.5 text-left"
        :aria-expanded="channelsOpen"
        @click="channelsOpen = !channelsOpen"
      >
        <div class="min-w-0 flex-1">
          <p class="text-sm font-medium">{{ t("settings.tracking.notifyChannelsTitle") }}</p>
          <p class="mt-0.5 text-xs text-muted-foreground">
            {{ t("settings.tracking.notifyChannelsHint") }}
          </p>
        </div>
        <ChevronDown
          class="h-4 w-4 shrink-0 text-muted-foreground transition-transform"
          :class="channelsOpen ? 'rotate-180' : ''"
        />
      </button>
      <!-- 按需挂载:未展开不发请求;固定高度让内部滚动区有可用视口 -->
      <div v-if="channelsOpen" class="h-[45vh] min-h-[18rem] max-h-[26rem] border-t px-3 py-2">
        <NotifyChannelSettings />
      </div>
    </div>

    <div class="relative mt-4 w-80 max-w-full">
      <Search
        class="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
      />
      <Input
        v-model="searchInput"
        :placeholder="t('settings.tracking.searchPlaceholder')"
        class="h-8 pl-8 text-sm"
      />
    </div>

    <p v-if="trackedCount" class="mt-3 text-xs text-muted-foreground">
      {{ t("settings.tracking.trackedCount", { count: trackedCount }) }}
    </p>

    <!-- 表格区跟随窗口高度:切换开关仅更新当前行,不改变后端名称排序 -->
    <ScrollArea class="mt-3 min-h-0 flex-1 rounded-md border">
      <table class="w-full table-fixed text-sm">
        <thead class="sticky top-0 z-10 bg-background">
          <tr class="border-b text-left text-xs text-muted-foreground">
            <th class="px-3 py-2 font-medium">
              {{ t("settings.tracking.columns.project") }}
            </th>
            <th class="w-24 px-3 py-2 text-center font-medium">
              {{ t("settings.tracking.columns.wiki") }}
            </th>
            <th class="w-24 px-3 py-2 text-center font-medium">
              {{ t("settings.tracking.columns.tracking") }}
            </th>
            <th
              class="w-24 px-3 py-2 text-center font-medium"
              :title="t('settings.tracking.columns.notifyGitHint')"
            >
              {{ t("settings.tracking.columns.notifyGit") }}
            </th>
            <th
              class="w-24 px-3 py-2 text-center font-medium"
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
            class="border-b transition-colors last:border-0 hover:bg-accent/60"
          >
            <td class="px-3 py-2">
              <div class="flex items-center gap-1.5">
                <p class="truncate font-medium" :title="p.name">{{ p.name }}</p>
                <div v-if="p.tags.length" class="flex min-w-0 items-center gap-1 overflow-hidden">
                  <Badge
                    v-for="tag in p.tags"
                    :key="tag.id"
                    variant="secondary"
                    class="shrink-0 px-1.5 py-0 text-[11px]"
                    :style="{ backgroundColor: tag.color + '22', color: tag.color }"
                  >
                    {{ tag.name }}
                  </Badge>
                </div>
              </div>
              <p
                class="mt-0.5 truncate text-xs text-muted-foreground"
                :title="p.description || undefined"
              >
                {{ p.description || "-" }}
              </p>
            </td>
            <td class="px-3 py-2">
              <div class="flex justify-center">
                <!-- 全局已开启时项目值被忽略:这个 disabled 是语义需要,与切换中的 pending 无关 -->
                <Switch
                  :model-value="p.wiki_auto_update"
                  :disabled="settings.wikiAutoUpdate"
                  :aria-busy="wikiPendingIds.has(p.id)"
                  :title="wikiToggleTitle()"
                  @update:model-value="toggleWiki(p, $event)"
                />
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="flex justify-center">
                <Switch
                  :model-value="p.auto_pull"
                  :aria-busy="pendingIds.has(p.id)"
                  :title="t('settings.tracking.toggleHint')"
                  @update:model-value="toggle(p, $event)"
                />
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="flex justify-center">
                <Switch
                  :model-value="p.notify_git_update"
                  :aria-busy="gitNotifyPendingIds.has(p.id)"
                  :title="t('settings.tracking.notifyGitHint')"
                  @update:model-value="toggleGitNotify(p, $event)"
                />
              </div>
            </td>
            <td class="px-3 py-2">
              <div class="flex justify-center">
                <Switch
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
                allProjects.length ? t("settings.tracking.noMatch") : t("settings.tracking.empty")
              }}
            </td>
          </tr>
        </tbody>
      </table>
    </ScrollArea>
  </section>
</template>
