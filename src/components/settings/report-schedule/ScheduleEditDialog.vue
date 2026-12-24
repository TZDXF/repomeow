<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Boxes, CalendarClock, ChevronDown, Search, Tags, X } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Switch } from "@/components/ui/switch";
import { TimeField } from "@/components/ui/time-field";
import ReportAuthorPicker from "@/components/report/ReportAuthorPicker.vue";
import ReportProjectSelector from "@/components/report/ReportProjectSelector.vue";
import TagCheckList from "@/components/tags/TagCheckList.vue";
import {
  buildScheduleFromForm,
  createEmptyScheduleForm,
  isScheduleFormValid,
  scheduleToForm,
  weekdayShortNames,
  type ScheduleFormState,
} from "@/composables/report-schedule/schedule-utils";
import { listReportAuthors } from "@/lib/ai";
import { formatDate } from "@/lib/format";
import { useProjectsStore } from "@/stores/projects";
import { useTagsStore } from "@/stores/tags";
import { useWorkbenchStore, type Workspace } from "@/stores/workbench";
import type { ReportAuthorCandidate, ReportSchedule } from "@/types";

/** 定时报告 新建/编辑 对话框:只负责表单与校验,持久化由父组件经 submit 事件完成 */
const props = defineProps<{ editing: ReportSchedule | null }>(),
  open = defineModel<boolean>("open", { required: true }),
  emit = defineEmits<{ submit: [data: ReportSchedule] }>(),
  { t, locale } = useI18n(),
  projectStore = useProjectsStore(),
  tagsStore = useTagsStore(),
  workbench = useWorkbenchStore(),
  form = ref<ScheduleFormState>(createEmptyScheduleForm()),
  nameInput = ref<InstanceType<typeof Input> | null>(null),
  /** 周一~周日的本地化短标签(浏览器 Intl,避免 i18n 数组不可靠);2024-01-01 是周一 */
  weekdayNames = computed(() => weekdayShortNames(locale.value)),
  activeProjects = computed(() => projectStore.projects.filter((p) => !p.archived_at)),
  workspaceOptions = computed<Workspace[]>(() => {
    const assignedIds = new Set(workbench.groups.flatMap((group) => group.ids));
    return [
      ...workbench.groups,
      {
        id: "ungrouped",
        name: t("workbench.ungrouped"),
        ids: activeProjects.value
          .filter((project) => !assignedIds.has(project.id))
          .map((project) => project.id),
      },
    ];
  }),
  workspaceIncludeKeyword = ref(""),
  workspaceIncludeSearchInput = ref<InstanceType<typeof Input> | null>(null),
  filteredWorkspaceOptions = computed(() => {
    const query = workspaceIncludeKeyword.value.trim().toLowerCase();
    return query
      ? workspaceOptions.value.filter((workspace) => workspace.name.toLowerCase().includes(query))
      : workspaceOptions.value;
  }),
  selectedWorkspaceIncludeItems = computed(() =>
    form.value.workspaceIds.map((id) => ({
      id,
      name: workspaceOptions.value.find((workspace) => workspace.id === id)?.name ?? id,
    })),
  ),
  /** 定时任务的作者候选:时间范围在保存时才知道,这里用最近 30 天做选人参考 */
  authorCandidates = ref<ReportAuthorCandidate[]>([]),
  loadingAuthors = ref(false),
  scopeValid = computed(
    () =>
      form.value.projectIds.length > 0 ||
      form.value.tagIds.length > 0 ||
      form.value.workspaceIds.length > 0,
  ),
  authorValid = computed(() => form.value.authorMode !== "custom" || form.value.authors.length > 0),
  canSubmit = computed(() => isScheduleFormValid(form.value)),
  scopeError = computed(() => {
    if (!scopeValid.value) {
      return t("reportSchedule.scopeRequired");
    }
    return authorValid.value ? "" : t("report.authorRequired");
  });
let authorsToken = 0;

/** 候选作者来自「任务覆盖项目最近 30 天」的提交;未选项目时用全部未归档项目 */
async function loadAuthors() {
  const ids = form.value.projectIds,
    token = ++authorsToken,
    today = new Date(),
    from = new Date(today);
  from.setDate(from.getDate() - 30);
  loadingAuthors.value = true;
  try {
    const candidates = await listReportAuthors({
      projectIds: ids,
      dateFrom: formatDate(from),
      dateTo: formatDate(today),
    });
    if (token === authorsToken) {
      authorCandidates.value = candidates;
    }
  } catch {
    if (token === authorsToken) {
      authorCandidates.value = [];
    }
  } finally {
    if (token === authorsToken) {
      loadingAuthors.value = false;
    }
  }
}

// 指定作者模式下,项目范围变化会改变候选来源;打开弹窗时也拉一次
watch(
  () => [open.value, form.value.authorMode, form.value.projectIds.join(",")].join("|"),
  () => {
    if (open.value && form.value.authorMode === "custom") {
      void loadAuthors();
    }
  },
);

// 每次打开时重建表单;关键词/筛选标签等临时筛选状态随对话框卸载自动重置
watch(open, (isOpen) => {
  if (!isOpen) {
    return;
  }
  form.value = props.editing ? scheduleToForm(props.editing) : createEmptyScheduleForm();
});

// ── 动态包含标签与工作空间(持久化进任务,执行时实时反查;与上方临时筛选无关) ──

const selectedIncludeTags = computed(() =>
  tagsStore.tags.filter((tag) => form.value.tagIds.includes(tag.id)),
);

function toggleTagInclude(id: number) {
  const ids = form.value.tagIds;
  form.value.tagIds = ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id];
}

function toggleWorkspaceInclude(id: string) {
  const ids = form.value.workspaceIds;
  form.value.workspaceIds = ids.includes(id) ? ids.filter((value) => value !== id) : [...ids, id];
}

function onWorkspaceIncludeOpen(isOpen: boolean) {
  if (!isOpen) {
    workspaceIncludeKeyword.value = "";
    return;
  }
  void nextTick(() =>
    (workspaceIncludeSearchInput.value?.$el as HTMLInputElement | undefined)?.focus(),
  );
}

function onWorkspaceIncludeSearchKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape") {
    event.stopPropagation();
  }
}

function focusNameInput(event: Event) {
  event.preventDefault();
  void nextTick(() => (nameInput.value?.$el as HTMLInputElement | undefined)?.focus());
}

function submit() {
  if (!canSubmit.value) {
    toast.error(scopeError.value || t("report.noProjects"));
    return;
  }
  emit("submit", buildScheduleFromForm(form.value, props.editing));
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent
      class="flex h-[min(48rem,calc(100dvh_-_var(--titlebar-height)_-_2rem))] max-h-[calc(100dvh_-_var(--titlebar-height)_-_2rem)] flex-col gap-4 overflow-hidden p-5 sm:max-w-[min(68rem,calc(100%-2rem))]"
      @open-auto-focus="focusNameInput"
    >
      <DialogHeader class="shrink-0 border-b pb-3.5">
        <div class="flex items-center gap-3 pr-8">
          <span
            class="flex size-10 shrink-0 items-center justify-center rounded-xl bg-primary/10 text-primary"
          >
            <CalendarClock class="h-5 w-5" />
          </span>
          <div class="min-w-0">
            <DialogTitle class="text-base">{{
              editing ? t("reportSchedule.edit") : t("reportSchedule.create")
            }}</DialogTitle>
            <DialogDescription class="mt-1">{{
              t("reportSchedule.editDescription")
            }}</DialogDescription>
          </div>
        </div>
      </DialogHeader>

      <div class="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_minmax(0,1.12fr)] gap-4">
        <!-- 左列:基本设置与触发规则分组为卡片,独立滚动。 -->
        <ScrollArea class="min-h-0 min-w-0 rounded-xl border bg-muted/20">
          <div class="flex min-w-0 flex-col gap-3.5 p-3.5">
            <section class="space-y-4 rounded-lg border bg-background/80 p-4 shadow-xs">
              <div class="flex flex-col gap-1.5">
                <label class="text-sm font-medium">{{ t("reportSchedule.nameLabel") }}</label>
                <Input
                  ref="nameInput"
                  v-model="form.name"
                  :placeholder="t('reportSchedule.namePlaceholder')"
                  class="h-9 bg-background"
                />
              </div>

              <div class="grid grid-cols-[minmax(0,1fr)_7.5rem] items-end gap-3">
                <div class="flex min-w-0 flex-col gap-1.5">
                  <label class="text-sm font-medium">{{ t("reportSchedule.reportType") }}</label>
                  <div class="grid grid-cols-2 gap-1.5 rounded-lg bg-muted/70 p-1">
                    <Button
                      size="sm"
                      class="h-7 text-xs"
                      :variant="form.reportType === 'daily' ? 'default' : 'ghost'"
                      @click="form.reportType = 'daily'"
                    >
                      {{ t("reportSchedule.typeDaily") }}
                    </Button>
                    <Button
                      size="sm"
                      class="h-7 text-xs"
                      :variant="form.reportType === 'weekly' ? 'default' : 'ghost'"
                      @click="form.reportType = 'weekly'"
                    >
                      {{ t("reportSchedule.typeWeekly") }}
                    </Button>
                  </div>
                </div>
                <div class="flex flex-col gap-1.5">
                  <label class="text-sm font-medium">{{ t("reportSchedule.timeLabel") }}</label>
                  <TimeField v-model="form.time" class="h-9 w-full bg-background" />
                </div>
              </div>
              <p class="text-[11px] leading-4 text-muted-foreground">
                {{
                  form.reportType === "daily"
                    ? t("reportSchedule.typeDailyHint")
                    : t("reportSchedule.typeWeeklyHint")
                }}
              </p>
            </section>

            <section class="space-y-4 rounded-lg border bg-background/80 p-4 shadow-xs">
              <template v-if="form.reportType === 'daily'">
                <div class="flex flex-col gap-2">
                  <label class="text-sm font-medium">{{
                    t("reportSchedule.dailyRangeLabel")
                  }}</label>
                  <div class="flex flex-wrap gap-1.5">
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="form.previousDay ? 'default' : 'outline'"
                      @click="form.previousDay = true"
                    >
                      {{ t("reportSchedule.dailyRangePrevious") }}
                    </Button>
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="!form.previousDay ? 'default' : 'outline'"
                      @click="form.previousDay = false"
                    >
                      {{ t("reportSchedule.dailyRangeToday") }}
                    </Button>
                  </div>
                  <p v-if="!form.previousDay" class="text-[11px] leading-4 text-muted-foreground">
                    {{ t("reportSchedule.dailyTodayHint") }}
                  </p>
                </div>

                <div class="flex flex-col gap-2 border-t pt-4">
                  <label class="text-sm font-medium">{{ t("reportSchedule.weekdayLabel") }}</label>
                  <div class="flex flex-wrap gap-1.5">
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="form.weekdayMode === 'everyday' ? 'default' : 'outline'"
                      @click="form.weekdayMode = 'everyday'"
                    >
                      {{ t("reportSchedule.everyday") }}
                    </Button>
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="form.weekdayMode === 'weekdays' ? 'default' : 'outline'"
                      @click="form.weekdayMode = 'weekdays'"
                    >
                      {{ t("reportSchedule.weekdaysOnly") }}
                    </Button>
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="form.weekdayMode === 'chineseWorkday' ? 'default' : 'outline'"
                      @click="form.weekdayMode = 'chineseWorkday'"
                    >
                      {{ t("reportSchedule.chineseWorkdayOnly") }}
                    </Button>
                  </div>
                  <p
                    v-if="form.weekdayMode === 'chineseWorkday'"
                    class="text-[11px] leading-4 text-muted-foreground"
                  >
                    {{ t("reportSchedule.chineseWorkdayHint") }}
                  </p>
                </div>
              </template>

              <template v-else>
                <div class="flex flex-col gap-2.5">
                  <label class="text-sm font-medium">{{ t("reportSchedule.weeklyMode") }}</label>
                  <div class="flex flex-wrap gap-1.5">
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="form.weeklyWorkweek ? 'default' : 'outline'"
                      @click="form.weeklyWorkweek = true"
                    >
                      {{ t("reportSchedule.weeklyModeWorkweek") }}
                    </Button>
                    <Button
                      size="sm"
                      class="h-8 text-xs"
                      :variant="!form.weeklyWorkweek ? 'default' : 'outline'"
                      @click="form.weeklyWorkweek = false"
                    >
                      {{ t("reportSchedule.weeklyModeCustom") }}
                    </Button>
                  </div>
                  <p v-if="form.weeklyWorkweek" class="text-[11px] leading-4 text-muted-foreground">
                    {{ t("reportSchedule.workweekHint") }}
                  </p>
                  <template v-else>
                    <div
                      class="grid grid-cols-[2.25rem_repeat(7,minmax(0,1fr))] items-center gap-1 pt-1"
                    >
                      <span class="text-xs text-muted-foreground">
                        {{ t("reportSchedule.weeklyStart") }}
                      </span>
                      <Button
                        v-for="(name, i) in weekdayNames"
                        :key="`start-${i}`"
                        size="sm"
                        class="h-7 min-w-0 px-0 text-xs"
                        :variant="form.weeklyStart === i + 1 ? 'default' : 'outline'"
                        @click="form.weeklyStart = i + 1"
                      >
                        {{ name }}
                      </Button>
                      <span class="text-xs text-muted-foreground">
                        {{ t("reportSchedule.weeklyEnd") }}
                      </span>
                      <Button
                        v-for="(name, i) in weekdayNames"
                        :key="`end-${i}`"
                        size="sm"
                        class="h-7 min-w-0 px-0 text-xs"
                        :variant="form.weeklyEnd === i + 1 ? 'default' : 'outline'"
                        @click="form.weeklyEnd = i + 1"
                      >
                        {{ name }}
                      </Button>
                    </div>
                    <p class="text-[11px] leading-4 text-muted-foreground">
                      {{ t("reportSchedule.weeklyCustomHint") }}
                    </p>
                  </template>
                </div>
              </template>
            </section>

            <section class="space-y-2.5 rounded-lg border bg-background/80 p-4 shadow-xs">
              <label class="text-sm font-medium">{{ t("reportSchedule.authorLabel") }}</label>
              <div class="flex flex-wrap gap-1.5">
                <Button
                  size="sm"
                  class="h-8 text-xs"
                  :variant="form.authorMode === 'me' ? 'default' : 'outline'"
                  @click="form.authorMode = 'me'"
                >
                  {{ t("reportSchedule.authorMe") }}
                </Button>
                <Button
                  size="sm"
                  class="h-8 text-xs"
                  :variant="form.authorMode === 'all' ? 'default' : 'outline'"
                  @click="form.authorMode = 'all'"
                >
                  {{ t("reportSchedule.authorAll") }}
                </Button>
                <Button
                  size="sm"
                  class="h-8 text-xs"
                  :variant="form.authorMode === 'custom' ? 'default' : 'outline'"
                  @click="form.authorMode = 'custom'"
                >
                  {{ t("reportSchedule.authorCustom") }}
                </Button>
              </div>

              <template v-if="form.authorMode === 'custom'">
                <ReportAuthorPicker
                  v-model="form.authors"
                  :candidates="authorCandidates"
                  :loading="loadingAuthors"
                />
                <label class="flex items-start gap-2 pt-1 text-xs">
                  <Switch
                    :model-value="form.splitByAuthor"
                    :disabled="form.authors.length < 2"
                    class="mt-0.5 shrink-0"
                    @update:model-value="form.splitByAuthor = $event === true"
                  />
                  <span class="flex flex-col gap-0.5">
                    <span class="font-medium">{{ t("reportSchedule.authorSplit") }}</span>
                    <span class="text-[11px] leading-4 text-muted-foreground">
                      {{
                        form.authors.length < 2
                          ? t("reportSchedule.authorSplitNeedTwo")
                          : t("reportSchedule.authorSplitHint", { count: form.authors.length })
                      }}
                    </span>
                  </span>
                </label>
              </template>
            </section>
          </div>
        </ScrollArea>

        <!-- 右列:持久化的「按标签包含」与上方临时筛选分区展示,共用新版项目卡片。 -->
        <ReportProjectSelector
          v-model="form.projectIds"
          :projects="activeProjects"
          :tags="tagsStore.tags"
          fill-height
          class="h-full min-h-0 rounded-xl border bg-muted/20 p-3"
        >
          <template #controls>
            <div class="rounded-lg border border-primary/20 bg-primary/[0.05] p-2.5">
              <div class="mb-2 flex items-center justify-between gap-2 px-0.5">
                <span class="text-xs font-medium">{{
                  t("reportSchedule.dynamicIncludeLabel")
                }}</span>
                <span class="text-[11px] text-muted-foreground">
                  {{ t("reportSchedule.dynamicIncludeHint") }}
                </span>
              </div>
              <div class="grid grid-cols-2 gap-2">
                <DropdownMenu>
                  <DropdownMenuTrigger as-child>
                    <Button
                      variant="outline"
                      size="sm"
                      class="h-8 w-full min-w-0 justify-start gap-1.5 bg-background px-2.5 text-xs font-normal"
                      :title="t('reportSchedule.tagIncludeLabel')"
                    >
                      <Tags class="h-3.5 w-3.5 shrink-0 text-primary" />
                      <span class="min-w-0 flex-1 truncate text-left">
                        {{ t("reportSchedule.tagIncludeLabel") }}
                      </span>
                      <span
                        v-if="form.tagIds.length"
                        class="rounded-full bg-primary px-1.5 text-[11px] leading-4 font-semibold text-primary-foreground"
                      >
                        {{ form.tagIds.length }}
                      </span>
                      <ChevronDown class="h-3 w-3 shrink-0 text-muted-foreground" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start" class="w-72 max-w-[calc(100vw-1rem)]">
                    <TagCheckList
                      :tags="tagsStore.tags"
                      :checked-ids="form.tagIds"
                      @toggle="toggleTagInclude"
                    />
                    <template v-if="form.tagIds.length">
                      <DropdownMenuSeparator />
                      <DropdownMenuItem class="gap-2 text-xs" @click="form.tagIds = []">
                        <X class="h-3.5 w-3.5" />
                        {{ t("projects.home.clearFilter") }}
                      </DropdownMenuItem>
                    </template>
                  </DropdownMenuContent>
                </DropdownMenu>

                <DropdownMenu @update:open="onWorkspaceIncludeOpen">
                  <DropdownMenuTrigger as-child>
                    <Button
                      variant="outline"
                      size="sm"
                      class="h-8 w-full min-w-0 justify-start gap-1.5 bg-background px-2.5 text-xs font-normal"
                      :title="t('reportSchedule.workspaceIncludeLabel')"
                    >
                      <Boxes class="h-3.5 w-3.5 shrink-0 text-primary" />
                      <span class="min-w-0 flex-1 truncate text-left">
                        {{ t("reportSchedule.workspaceIncludeLabel") }}
                      </span>
                      <span
                        v-if="form.workspaceIds.length"
                        class="rounded-full bg-primary px-1.5 text-[11px] leading-4 font-semibold text-primary-foreground"
                      >
                        {{ form.workspaceIds.length }}
                      </span>
                      <ChevronDown class="h-3 w-3 shrink-0 text-muted-foreground" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start" class="w-80 max-w-[calc(100vw-1rem)]">
                    <div class="p-1.5 pb-2">
                      <div class="relative">
                        <Search
                          class="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
                        />
                        <Input
                          ref="workspaceIncludeSearchInput"
                          v-model="workspaceIncludeKeyword"
                          :placeholder="t('report.workspaceSearchPlaceholder')"
                          class="h-8 rounded-md bg-background pl-8 pr-2 text-xs md:text-xs"
                          @keydown="onWorkspaceIncludeSearchKeydown"
                        />
                      </div>
                    </div>
                    <ScrollArea class="max-h-64">
                      <DropdownMenuCheckboxItem
                        v-for="workspace in filteredWorkspaceOptions"
                        :key="workspace.id"
                        :model-value="form.workspaceIds.includes(workspace.id)"
                        class="py-2 pr-9 text-xs"
                        :title="workspace.name"
                        @update:model-value="toggleWorkspaceInclude(workspace.id)"
                        @select.prevent
                      >
                        <span class="flex min-w-0 flex-1 items-center justify-between gap-3">
                          <span class="min-w-0 whitespace-normal break-words leading-5">
                            {{ workspace.name }}
                          </span>
                          <span
                            class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-[10px] tabular-nums text-muted-foreground"
                          >
                            {{ workspace.ids.length }}
                          </span>
                        </span>
                      </DropdownMenuCheckboxItem>
                      <p
                        v-if="!filteredWorkspaceOptions.length"
                        class="px-2 py-3 text-center text-xs text-muted-foreground"
                      >
                        {{ t("report.workspaceSearchEmpty") }}
                      </p>
                    </ScrollArea>
                    <template v-if="form.workspaceIds.length">
                      <DropdownMenuSeparator />
                      <DropdownMenuItem class="gap-2 text-xs" @click="form.workspaceIds = []">
                        <X class="h-3.5 w-3.5" />
                        {{ t("projects.home.clearFilter") }}
                      </DropdownMenuItem>
                    </template>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>

              <div
                v-if="selectedIncludeTags.length || selectedWorkspaceIncludeItems.length"
                class="mt-2 flex flex-wrap items-center gap-1.5"
              >
                <button
                  v-for="tag in selectedIncludeTags"
                  :key="`tag-${tag.id}`"
                  type="button"
                  class="flex max-w-full items-center gap-1.5 rounded-md bg-background px-2 py-1 text-[11px] shadow-xs ring-1 ring-border/70 transition-colors hover:bg-accent"
                  :title="tag.name"
                  @click="toggleTagInclude(tag.id)"
                >
                  <span
                    class="h-2 w-2 shrink-0 rounded-full"
                    :style="{ backgroundColor: tag.color }"
                  />
                  <span class="truncate">{{ tag.name }}</span>
                  <X class="h-3 w-3 shrink-0 text-muted-foreground" />
                </button>
                <button
                  v-for="workspace in selectedWorkspaceIncludeItems"
                  :key="`workspace-${workspace.id}`"
                  type="button"
                  class="flex max-w-64 items-center gap-1 rounded-md bg-primary/10 px-2 py-1 text-[11px] text-primary transition-opacity hover:opacity-80"
                  :title="workspace.name"
                  @click="toggleWorkspaceInclude(workspace.id)"
                >
                  <Boxes class="h-3 w-3 shrink-0" />
                  <span class="truncate">{{ workspace.name }}</span>
                  <X class="h-3 w-3 shrink-0" />
                </button>
              </div>
            </div>
          </template>
        </ReportProjectSelector>
      </div>

      <div
        class="flex shrink-0 flex-wrap items-center justify-between gap-3 rounded-xl border bg-muted/25 px-4 py-2.5"
      >
        <div
          class="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground"
        >
          <span>
            {{
              t("reportSchedule.selectionSummary", {
                projects: form.projectIds.length,
                tags: form.tagIds.length,
                workspaces: form.workspaceIds.length,
              })
            }}
          </span>
          <span v-if="scopeError" class="font-medium text-amber-600 dark:text-amber-400">
            · {{ scopeError }}
          </span>
        </div>
        <div class="flex shrink-0 gap-2">
          <Button variant="outline" class="h-9 px-4" @click="open = false">
            {{ t("common.cancel") }}
          </Button>
          <Button class="h-9 min-w-24 px-4" :disabled="!canSubmit" @click="submit">
            {{ t("common.save") }}
          </Button>
        </div>
      </div>
    </DialogContent>
  </Dialog>
</template>
