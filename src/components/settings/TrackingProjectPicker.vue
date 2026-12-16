<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { X } from "@lucide/vue";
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
    <DialogContent class="sm:max-w-lg max-h-[90vh] overflow-y-auto" :show-close-button="!saving">
      <DialogHeader>
        <DialogTitle>{{ t("settings.tracking.batch") }}</DialogTitle>
        <DialogDescription>{{ t("settings.tracking.batchHint") }}</DialogDescription>
      </DialogHeader>
      <Input v-model="query" :placeholder="t('settings.tracking.searchPlaceholder')" />
      <label v-if="visible.length" class="flex cursor-pointer items-center gap-3 px-3 text-xs">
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
      <ScrollArea class="h-44 rounded-md border">
        <label
          v-for="p in visible"
          :key="p.id"
          class="flex cursor-pointer items-center gap-3 px-3 py-2 hover:bg-accent"
        >
          <input
            type="checkbox"
            v-model="selected"
            :value="p.id"
            :disabled="saving"
            class="size-4 shrink-0 accent-primary"
          />
          <span class="min-w-0"
            ><span class="block truncate font-medium">{{ p.name }}</span
            ><span class="block truncate text-xs text-muted-foreground" :title="p.path">{{
              p.path
            }}</span></span
          >
        </label>
        <p v-if="!visible.length" class="p-6 text-center text-muted-foreground">
          {{ t("settings.tracking.noMatch") }}
        </p>
      </ScrollArea>
      <ScrollArea v-if="chosen.length" class="max-h-16">
        <div class="flex flex-wrap gap-1">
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
      <div class="space-y-2 border-t pt-3">
        <div
          v-for="key in trackingFields"
          :key="key"
          class="flex items-center justify-between gap-2"
        >
          <span>{{ t(`settings.tracking.columns.${labels[key]}`) }}</span>
          <span
            v-if="key === 'wiki_auto_update' && settings.wikiAutoUpdate"
            class="text-xs text-muted-foreground"
            >{{ t("settings.tracking.global") }}</span
          >
          <div
            v-else
            class="flex rounded-md bg-muted p-0.5"
            role="group"
            :aria-label="t(`settings.tracking.columns.${labels[key]}`)"
          >
            <Button
              v-for="option in [undefined, true, false]"
              :key="String(option)"
              size="sm"
              variant="ghost"
              class="h-7 px-3 text-xs"
              :class="fields[key] === option ? 'bg-background shadow-sm' : 'text-muted-foreground'"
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
      <div v-if="needsTracking || needsWiki" class="text-xs text-muted-foreground" role="status">
        <p v-if="needsTracking">{{ t("settings.tracking.needsTracking") }}</p>
        <p v-if="needsWiki">{{ t("settings.tracking.needsWiki") }}</p>
      </div>
      <DialogFooter class="items-center"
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
