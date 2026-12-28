<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Search, X } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import {
  matchesTrackingProject,
  trackingChanges,
  trackingFields,
  type TrackingField,
  type TrackingChange,
} from "@/lib/tracking";
import { useSettingsStore } from "@/stores/settings";
import type { Project } from "@/types";

const props = defineProps<{
    projects: Project[];
    saving: boolean;
  }>(),
  emit = defineEmits<{ close: []; save: [changes: TrackingChange[]] }>(),
  { t } = useI18n(),
  settings = useSettingsStore(),
  labels = {
    favorite: "favorite",
    auto_pull: "tracking",
    wiki_auto_update: "wiki",
    notify_git_update: "notifyGit",
    notify_wiki_update: "notifyWiki",
  },
  query = ref(""),
  fields = ref<Partial<Record<TrackingField, boolean>>>({}),
  candidates = [...props.projects],
  selected = ref(new Set<number>()),
  chosen = computed(() => candidates.filter((p) => selected.value.has(p.id))),
  visible = computed(() => candidates.filter((p) => matchesTrackingProject(p, query.value))),
  allVisibleSelected = computed(() => visible.value.every((p) => selected.value.has(p.id))),
  changes = computed(() => trackingChanges(candidates, selected.value, fields.value)),
  needsTracking = computed(() =>
    changes.value.some(
      ({ project, field, enabled }) =>
        enabled && field === "notify_git_update" && !(fields.value.auto_pull ?? project.auto_pull),
    ),
  ),
  needsWiki = computed(
    () =>
      !settings.wikiAutoUpdate &&
      changes.value.some(
        ({ project, field, enabled }) =>
          enabled &&
          field === "notify_wiki_update" &&
          !(fields.value.wiki_auto_update ?? project.wiki_auto_update),
      ),
  );

function toggleVisible() {
  const next = new Set(selected.value),
    remove = allVisibleSelected.value;
  for (const project of visible.value) {
    if (remove) {
      next.delete(project.id);
    } else {
      next.add(project.id);
    }
  }
  selected.value = next;
}
</script>
<template>
  <Dialog :open="true" @update:open="!$event && !saving && emit('close')">
    <DialogContent
      class="grid-cols-1 grid-rows-[auto_minmax(0,1fr)_auto] overflow-hidden sm:max-w-[min(52rem,calc(100%-2rem))]"
      :show-close-button="!saving"
    >
      <DialogHeader class="pr-6">
        <DialogTitle>{{ t("settings.tracking.batch") }}</DialogTitle>
        <DialogDescription>{{ t("settings.tracking.batchHint") }}</DialogDescription>
      </DialogHeader>
      <div class="grid min-h-0 grid-cols-1 gap-5 overflow-y-auto md:grid-cols-2">
        <div class="flex h-80 min-w-0 flex-col gap-3 md:h-96">
          <div class="relative m-1">
            <Search
              class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
            />
            <Input
              v-model="query"
              class="pl-8"
              :placeholder="t('settings.tracking.searchPlaceholder')"
            />
          </div>
          <div class="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border">
            <label
              v-if="visible.length"
              class="flex cursor-pointer items-center gap-3 border-b bg-muted/50 px-3 py-2 text-xs font-medium"
            >
              <input
                type="checkbox"
                class="size-4 accent-primary"
                :disabled="saving"
                :checked="allVisibleSelected"
                :indeterminate="!allVisibleSelected && visible.some((p) => selected.has(p.id))"
                @change="toggleVisible"
              />
              {{ t("settings.tracking.selectVisible", { count: visible.length }) }}
            </label>
            <ScrollArea class="min-h-0 flex-1">
              <label
                v-for="p in visible"
                :key="p.id"
                class="flex cursor-pointer items-center gap-3 px-3 py-2 [contain:inline-size] hover:bg-accent has-checked:bg-primary/10"
              >
                <input
                  type="checkbox"
                  v-model="selected"
                  :value="p.id"
                  :disabled="saving"
                  class="size-4 shrink-0 accent-primary"
                />
                <span class="min-w-0"
                  ><span class="block truncate font-medium" :title="p.name">{{ p.name }}</span
                  ><span class="block truncate text-xs text-muted-foreground" :title="p.path">{{
                    p.path
                  }}</span></span
                >
              </label>
              <p
                v-if="!visible.length"
                class="flex h-32 items-center justify-center text-center text-sm text-muted-foreground"
              >
                {{ t("settings.tracking.noMatch") }}
              </p>
            </ScrollArea>
          </div>
          <ScrollArea v-if="chosen.length" class="max-h-13 shrink-0">
            <div class="flex flex-wrap gap-1 [contain:inline-size]">
              <button
                v-for="p in chosen"
                :key="p.id"
                :title="p.path"
                :disabled="saving"
                class="inline-flex items-center gap-1 rounded-md bg-secondary px-2 py-1 text-xs hover:bg-accent"
                @click="selected.delete(p.id)"
              >
                <span class="max-w-40 truncate">{{ p.name }}</span
                ><X class="size-3" />
              </button>
            </div>
          </ScrollArea>
        </div>
        <div class="min-w-0 md:border-l md:pl-5">
          <div class="divide-y">
            <div
              v-for="key in trackingFields"
              :key="key"
              class="flex min-h-14 flex-wrap items-center justify-between gap-2 py-2"
            >
              <span>{{ t(`settings.tracking.columns.${labels[key]}`) }}</span>
              <span
                v-if="key === 'wiki_auto_update' && settings.wikiAutoUpdate"
                class="text-xs text-muted-foreground"
                >{{ t("settings.tracking.global") }}</span
              >
              <div
                v-else
                class="grid grid-cols-3 rounded-lg bg-muted p-0.5"
                role="group"
                :aria-label="t(`settings.tracking.columns.${labels[key]}`)"
              >
                <Button
                  v-for="option in [undefined, true, false]"
                  :key="String(option)"
                  size="sm"
                  :variant="fields[key] === option && option !== undefined ? 'default' : 'ghost'"
                  class="rounded-md px-2 text-xs"
                  :class="{
                    'bg-background shadow-sm': option === undefined && fields[key] === undefined,
                    'text-muted-foreground': fields[key] !== option,
                  }"
                  :aria-pressed="fields[key] === option"
                  :disabled="saving"
                  @click="fields[key] = option"
                >
                  {{
                    t(
                      option === undefined
                        ? "settings.tracking.unchanged"
                        : option
                          ? "settings.tracking.enable"
                          : "settings.tracking.disable",
                    )
                  }}
                </Button>
              </div>
            </div>
          </div>
          <div
            v-if="needsTracking || needsWiki"
            class="mt-2 space-y-1 rounded-md bg-muted/60 px-3 py-2 text-xs leading-5 text-muted-foreground"
            role="status"
          >
            <p v-if="needsTracking">{{ t("settings.tracking.needsTracking") }}</p>
            <p v-if="needsWiki">{{ t("settings.tracking.needsWiki") }}</p>
          </div>
        </div>
      </div>
      <DialogFooter class="flex-row items-center py-3"
        ><span class="mr-auto text-xs text-muted-foreground">{{
          t("settings.tracking.selected", { count: selected.size })
        }}</span>
        <Button variant="outline" :disabled="saving" @click="emit('close')">{{
          t("common.cancel")
        }}</Button>
        <Button :disabled="saving || !changes.length" @click="emit('save', changes)">{{
          t("common.save")
        }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
