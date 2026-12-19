<script setup lang="ts">
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import { computed, nextTick, ref } from "vue";
import { useI18n } from "vue-i18n";
import {
  Boxes,
  ChevronDown,
  FolderX,
  Radar,
  Search,
  SlidersHorizontal,
  Star,
  Tags,
  X,
} from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import TagCheckList from "@/components/tags/TagCheckList.vue";
import {
  deselectVisibleProjectIds,
  filterReportProjects,
  matchesReportProjectAttribute,
  reportProjectAttributes,
  selectVisibleProjectIds,
  type ReportProjectAttribute,
  type TagFilterMode,
} from "./project-selector";
import { useWorkbenchStore, type Workspace } from "@/stores/workbench";
import type { Project, Tag } from "@/types";

const ATTRIBUTE_LABEL_KEYS: Record<ReportProjectAttribute, string> = {
    favorite: "report.attributeFavorite",
    dirty: "report.attributeDirty",
    ahead: "report.attributeAhead",
    behind: "report.attributeBehind",
    missing: "report.attributeMissing",
    autoPull: "report.attributeAutoPull",
    wikiAutoUpdate: "report.attributeWikiAutoUpdate",
  },
  props = withDefaults(
    defineProps<{
      projects: Project[];
      tags: Tag[];
      /** 列表纵向撑满父容器,用于双栏对话框。 */
      fillHeight?: boolean;
      /** 多标签筛选方式;默认交集,报告历史生成入口显式使用 any 并集。 */
      tagFilterMode?: TagFilterMode;
    }>(),
    { fillHeight: false, tagFilterMode: "all" },
  ),
  selectedIds = defineModel<number[]>({ required: true }),
  { t } = useI18n(),
  workbench = useWorkbenchStore(),
  keyword = ref(""),
  workspaceKeyword = ref(""),
  workspaceSearchInput = ref<InstanceType<typeof Input> | null>(null),
  filterTagIds = ref<number[]>([]),
  filterWorkspaceIds = ref<string[]>([]),
  filterAttributes = ref<ReportProjectAttribute[]>([]),
  workspaces = computed<Workspace[]>(() => {
    const activeIds = new Set(props.projects.map((project) => project.id)),
      groups = workbench.groups.map((group) => ({
        ...group,
        ids: group.ids.filter((id) => activeIds.has(id)),
      })),
      assignedIds = new Set(groups.flatMap((group) => group.ids));
    return [
      ...groups,
      {
        id: "ungrouped",
        name: t("workbench.ungrouped"),
        ids: props.projects
          .filter((project) => !assignedIds.has(project.id))
          .map((project) => project.id),
      },
    ];
  }),
  filteredWorkspaces = computed(() => {
    const query = workspaceKeyword.value.trim().toLowerCase();
    return query
      ? workspaces.value.filter((workspace) => workspace.name.toLowerCase().includes(query))
      : workspaces.value;
  }),
  visibleProjects = computed(() =>
    filterReportProjects(props.projects, keyword.value, {
      tagIds: filterTagIds.value,
      tagFilterMode: props.tagFilterMode,
      attributes: filterAttributes.value,
      workspaces: workspaces.value,
      workspaceIds: filterWorkspaceIds.value,
    }),
  ),
  selectedFilterTags = computed(() =>
    props.tags.filter((tag) => filterTagIds.value.includes(tag.id)),
  ),
  selectedFilterWorkspaces = computed(() =>
    workspaces.value.filter((workspace) => filterWorkspaceIds.value.includes(workspace.id)),
  ),
  hasFilters = computed(
    () =>
      !!(
        keyword.value.trim() ||
        filterTagIds.value.length ||
        filterWorkspaceIds.value.length ||
        filterAttributes.value.length
      ),
  ),
  allVisibleSelected = computed(
    () =>
      visibleProjects.value.length > 0 &&
      visibleProjects.value.every((project) => selectedIds.value.includes(project.id)),
  );

function toggleTagFilter(id: number) {
  filterTagIds.value = filterTagIds.value.includes(id)
    ? filterTagIds.value.filter((value) => value !== id)
    : [...filterTagIds.value, id];
}

function onWorkspaceMenuOpen(open: boolean) {
  if (!open) {
    workspaceKeyword.value = "";
    return;
  }
  void nextTick(() => (workspaceSearchInput.value?.$el as HTMLInputElement | undefined)?.focus());
}

// 搜索字符不触发菜单 type-ahead,Escape 仍用于关闭菜单。
function onWorkspaceSearchKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape") {
    event.stopPropagation();
  }
}

function toggleWorkspaceFilter(id: string) {
  filterWorkspaceIds.value = filterWorkspaceIds.value.includes(id)
    ? filterWorkspaceIds.value.filter((value) => value !== id)
    : [...filterWorkspaceIds.value, id];
}

function toggleAttributeFilter(attribute: ReportProjectAttribute) {
  filterAttributes.value = filterAttributes.value.includes(attribute)
    ? filterAttributes.value.filter((value) => value !== attribute)
    : [...filterAttributes.value, attribute];
}

function attributeCount(attribute: ReportProjectAttribute) {
  return props.projects.filter((project) => matchesReportProjectAttribute(project, attribute))
    .length;
}

function clearFilters() {
  keyword.value = "";
  filterTagIds.value = [];
  filterWorkspaceIds.value = [];
  filterAttributes.value = [];
}

function toggleProject(id: number) {
  selectedIds.value = selectedIds.value.includes(id)
    ? selectedIds.value.filter((value) => value !== id)
    : [...selectedIds.value, id];
}

function toggleSelectVisible() {
  selectedIds.value = allVisibleSelected.value
    ? deselectVisibleProjectIds(selectedIds.value, visibleProjects.value)
    : selectVisibleProjectIds(selectedIds.value, visibleProjects.value);
}
</script>

<template>
  <div class="flex min-h-0 min-w-0 flex-col gap-3">
    <div class="flex min-h-6 flex-wrap items-center justify-between gap-2">
      <div class="flex min-w-0 items-center gap-2">
        <label class="shrink-0 text-sm font-medium">{{ t("report.selectProjects") }}</label>
        <span class="rounded-full bg-primary/10 px-2 py-0.5 text-[11px] text-primary">
          {{ t("report.selectedProjectCount", { count: selectedIds.length }) }}
        </span>
      </div>
      <div class="flex shrink-0 gap-0.5">
        <Button
          variant="ghost"
          size="sm"
          class="h-6 px-2 text-xs"
          :disabled="!visibleProjects.length"
          @click="toggleSelectVisible"
        >
          {{ allVisibleSelected ? t("report.clearVisible") : t("report.selectAll") }}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          class="h-6 px-2 text-xs"
          :disabled="!selectedIds.length"
          @click="selectedIds = []"
        >
          {{ t("report.clear") }}
        </Button>
      </div>
    </div>

    <!-- 调用方附加控件(如定时报告的「按标签包含」),与下方临时显示筛选明确分开。 -->
    <slot name="controls" />

    <div class="relative">
      <Search class="absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
      <Input
        v-model="keyword"
        :placeholder="t('report.projectSearchPlaceholder')"
        class="h-9 min-w-0 pl-8 pr-8 text-xs"
      />
      <button
        v-if="keyword"
        type="button"
        class="absolute right-2 top-1/2 -translate-y-1/2 rounded-sm p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
        :aria-label="t('projects.home.clearSearch')"
        @click="keyword = ''"
      >
        <X class="h-3.5 w-3.5" />
      </button>
    </div>

    <div class="grid grid-cols-[1.25fr_1fr_1fr] gap-2">
      <DropdownMenu @update:open="onWorkspaceMenuOpen">
        <DropdownMenuTrigger as-child>
          <Button
            :variant="filterWorkspaceIds.length ? 'secondary' : 'outline'"
            size="sm"
            class="h-9 min-w-0 justify-start gap-1.5 px-2.5 text-xs"
            :title="t('report.filterWorkspaces')"
          >
            <Boxes class="h-3.5 w-3.5 shrink-0" />
            <span class="truncate">{{ t("report.workspaces") }}</span>
            <span
              v-if="filterWorkspaceIds.length"
              class="ml-auto flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-primary/15 px-1 text-[11px] font-semibold text-primary"
            >
              {{ filterWorkspaceIds.length }}
            </span>
            <ChevronDown v-else class="ml-auto h-3 w-3 shrink-0 text-muted-foreground" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" class="w-64">
          <div class="p-1.5">
            <div class="relative">
              <Search
                class="absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
              />
              <Input
                ref="workspaceSearchInput"
                v-model="workspaceKeyword"
                :placeholder="t('report.workspaceSearchPlaceholder')"
                class="h-8 rounded-md pl-7 pr-2 text-xs md:text-xs"
                @keydown="onWorkspaceSearchKeydown"
              />
            </div>
          </div>
          <ScrollArea class="max-h-56">
            <DropdownMenuCheckboxItem
              v-for="workspace in filteredWorkspaces"
              :key="workspace.id"
              :model-value="filterWorkspaceIds.includes(workspace.id)"
              class="py-2 text-xs"
              @update:model-value="toggleWorkspaceFilter(workspace.id)"
              @select.prevent
            >
              <span class="mr-6 flex min-w-0 flex-1 items-center justify-between gap-2">
                <span class="truncate">{{ workspace.name }}</span>
                <span class="text-[11px] text-muted-foreground">{{ workspace.ids.length }}</span>
              </span>
            </DropdownMenuCheckboxItem>
            <p
              v-if="!filteredWorkspaces.length"
              class="px-2 py-3 text-center text-xs text-muted-foreground"
            >
              {{ t("report.workspaceSearchEmpty") }}
            </p>
          </ScrollArea>
          <template v-if="filterWorkspaceIds.length">
            <DropdownMenuSeparator />
            <DropdownMenuItem class="gap-2 text-xs" @click="filterWorkspaceIds = []">
              <X class="h-3.5 w-3.5" />
              {{ t("projects.home.clearFilter") }}
            </DropdownMenuItem>
          </template>
        </DropdownMenuContent>
      </DropdownMenu>

      <DropdownMenu>
        <DropdownMenuTrigger as-child>
          <Button
            :variant="filterTagIds.length ? 'secondary' : 'outline'"
            size="sm"
            class="h-9 min-w-0 justify-start gap-1.5 px-2.5 text-xs"
            :title="t('projects.home.filterTags')"
          >
            <Tags class="h-3.5 w-3.5 shrink-0" />
            <span class="truncate">{{ t("report.tags") }}</span>
            <span
              v-if="filterTagIds.length"
              class="ml-auto flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-primary/15 px-1 text-[11px] font-semibold text-primary"
            >
              {{ filterTagIds.length }}
            </span>
            <ChevronDown v-else class="ml-auto h-3 w-3 shrink-0 text-muted-foreground" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="center" class="w-56">
          <TagCheckList :tags="tags" :checked-ids="filterTagIds" @toggle="toggleTagFilter" />
          <template v-if="filterTagIds.length">
            <DropdownMenuSeparator />
            <DropdownMenuItem class="gap-2 text-xs" @click="filterTagIds = []">
              <X class="h-3.5 w-3.5" />
              {{ t("projects.home.clearFilter") }}
            </DropdownMenuItem>
          </template>
        </DropdownMenuContent>
      </DropdownMenu>

      <DropdownMenu>
        <DropdownMenuTrigger as-child>
          <Button
            :variant="filterAttributes.length ? 'secondary' : 'outline'"
            size="sm"
            class="h-9 min-w-0 justify-start gap-1.5 px-2.5 text-xs"
            :title="t('report.filterAttributes')"
          >
            <SlidersHorizontal class="h-3.5 w-3.5 shrink-0" />
            <span class="truncate">{{ t("report.attributes") }}</span>
            <span
              v-if="filterAttributes.length"
              class="ml-auto flex h-5 min-w-5 shrink-0 items-center justify-center rounded-full bg-primary/15 px-1 text-[11px] font-semibold text-primary"
            >
              {{ filterAttributes.length }}
            </span>
            <ChevronDown v-else class="ml-auto h-3 w-3 shrink-0 text-muted-foreground" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" class="w-64">
          <DropdownMenuCheckboxItem
            v-for="attribute in reportProjectAttributes"
            :key="attribute"
            :model-value="filterAttributes.includes(attribute)"
            class="py-2 text-xs"
            @update:model-value="toggleAttributeFilter(attribute)"
            @select.prevent
          >
            <span class="mr-6 flex min-w-0 flex-1 items-center justify-between gap-2">
              <span class="truncate">{{ t(ATTRIBUTE_LABEL_KEYS[attribute]) }}</span>
              <span class="text-[11px] text-muted-foreground">{{ attributeCount(attribute) }}</span>
            </span>
          </DropdownMenuCheckboxItem>
          <template v-if="filterAttributes.length">
            <DropdownMenuSeparator />
            <DropdownMenuItem class="gap-2 text-xs" @click="filterAttributes = []">
              <X class="h-3.5 w-3.5" />
              {{ t("projects.home.clearFilter") }}
            </DropdownMenuItem>
          </template>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>

    <div
      v-if="selectedFilterWorkspaces.length || selectedFilterTags.length || filterAttributes.length"
      class="flex flex-wrap items-center gap-1.5 py-0.5"
    >
      <button
        v-for="workspace in selectedFilterWorkspaces"
        :key="`workspace-${workspace.id}`"
        type="button"
        class="flex max-w-full items-center gap-1 rounded-md border bg-primary/10 px-2.5 py-1 text-[11px] text-primary transition-opacity hover:opacity-80"
        :title="t('report.removeWorkspaceFilter', { name: workspace.name })"
        @click="toggleWorkspaceFilter(workspace.id)"
      >
        <Boxes class="h-2.5 w-2.5 shrink-0" />
        <span class="truncate">{{ workspace.name }}</span>
        <X class="h-2.5 w-2.5 shrink-0" />
      </button>
      <button
        v-for="tag in selectedFilterTags"
        :key="`tag-${tag.id}`"
        type="button"
        class="flex max-w-full items-center gap-1 rounded-md border px-2.5 py-1 text-[11px] transition-opacity hover:opacity-80"
        :style="{ backgroundColor: tag.color, borderColor: tag.color, color: '#fff' }"
        :title="t('projects.home.removeFilterTag', { name: tag.name })"
        @click="toggleTagFilter(tag.id)"
      >
        <span class="truncate">{{ tag.name }}</span>
        <X class="h-2.5 w-2.5 shrink-0" />
      </button>
      <button
        v-for="attribute in filterAttributes"
        :key="`attribute-${attribute}`"
        type="button"
        class="flex max-w-full items-center gap-1 rounded-md border bg-secondary px-2.5 py-1 text-[11px] text-secondary-foreground transition-opacity hover:opacity-80"
        :title="t('report.removeAttributeFilter')"
        @click="toggleAttributeFilter(attribute)"
      >
        <span class="truncate">{{ t(ATTRIBUTE_LABEL_KEYS[attribute]) }}</span>
        <X class="h-2.5 w-2.5 shrink-0" />
      </button>
    </div>

    <ScrollArea
      :class="
        fillHeight
          ? 'min-h-40 flex-1 rounded-md border bg-background/60'
          : 'max-h-48 rounded-md border bg-background/60'
      "
    >
      <div class="grid grid-cols-1 content-start gap-0.5 p-1.5">
        <label
          v-for="project in visibleProjects"
          :key="project.id"
          class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 hover:bg-accent"
          :class="{ 'bg-accent/60': selectedIds.includes(project.id) }"
        >
          <input
            type="checkbox"
            class="h-3.5 w-3.5 shrink-0 accent-primary"
            :checked="selectedIds.includes(project.id)"
            @change="toggleProject(project.id)"
          />
          <span class="flex min-w-0 flex-1 flex-col">
            <span
              class="truncate text-sm"
              :class="{ 'font-medium': selectedIds.includes(project.id) }"
            >
              {{ project.name }}
            </span>
            <span class="truncate text-[11px] text-muted-foreground" :title="project.path">
              {{ project.path }}
            </span>
          </span>
          <span class="flex shrink-0 items-center gap-1.5">
            <Radar
              v-if="project.auto_pull"
              class="h-3.5 w-3.5 text-muted-foreground"
              :aria-label="t('report.attributeAutoPull')"
            />
            <Star
              v-if="project.favorited_at"
              class="h-3.5 w-3.5 fill-yellow-400 text-yellow-400"
              :aria-label="t('report.attributeFavorite')"
            />
            <FolderX
              v-if="!project.path_exists"
              class="h-3.5 w-3.5 text-destructive"
              :aria-label="t('report.attributeMissing')"
            />
          </span>
        </label>
        <div
          v-if="!visibleProjects.length"
          class="flex flex-col items-center gap-2 px-3 py-6 text-center"
        >
          <p class="text-xs text-muted-foreground">{{ t("report.noMatch") }}</p>
          <Button
            v-if="hasFilters"
            variant="outline"
            size="sm"
            class="h-7 text-xs"
            @click="clearFilters"
          >
            {{ t("projects.home.clearFilter") }}
          </Button>
        </div>
      </div>
    </ScrollArea>

    <div
      class="flex min-h-4 items-center justify-between gap-2 px-0.5 text-[11px] text-muted-foreground"
    >
      <span>
        {{
          t("report.visibleProjectCount", {
            visible: visibleProjects.length,
            total: projects.length,
          })
        }}
      </span>
      <button v-if="hasFilters" type="button" class="hover:text-foreground" @click="clearFilters">
        {{ t("projects.home.clearFilter") }}
      </button>
    </div>
  </div>
</template>
