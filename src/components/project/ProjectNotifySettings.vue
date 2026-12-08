<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { BellRing } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Popover, PopoverTrigger } from "@/components/ui/popover";
import { PopoverContent } from "@/components/common/project-floating-content";
import { useProjectsStore } from "@/stores/projects";
import type { Project } from "@/types";

/**
 * 项目详情页的「更新通知」设置入口。
 * 只控制「该项目的变化要不要推到通知渠道」,与跟踪更新(auto_pull)/
 * Wiki 自动更新(wiki_auto_update)是两回事:那两项决定要不要自动动作。
 * 渠道本身在 设置 → 通知渠道 里配置。
 */
const { t } = useI18n(),
  props = defineProps<{ project: Project }>(),
  store = useProjectsStore(),
  open = ref(false),
  /** 两个开关各自置灰,避免连点乱序;值以 store 为准,失败时不改 */
  pendingGit = ref(false),
  pendingWiki = ref(false),
  notifyGit = computed(() => props.project.notify_git_update),
  notifyWiki = computed(() => props.project.notify_wiki_update),
  /** 任一通知关闭时触发按钮上加一个小提示点,提示用户这里有「不全推送」的状态 */
  muted = computed(() => !props.project.notify_git_update || !props.project.notify_wiki_update),
  triggerTitle = computed(() =>
    muted.value ? t("projects.notify.partiallyOff") : t("projects.notify.title"),
  );

watch(
  () => props.project.id,
  () => {
    open.value = false;
    pendingGit.value = false;
    pendingWiki.value = false;
  },
);

async function toggleGit(enabled: boolean) {
  if (pendingGit.value) {
    return;
  }
  pendingGit.value = true;
  try {
    await store.setNotifyGitUpdate(props.project.id, enabled);
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    pendingGit.value = false;
  }
}

async function toggleWiki(enabled: boolean) {
  if (pendingWiki.value) {
    return;
  }
  pendingWiki.value = true;
  try {
    await store.setNotifyWikiUpdate(props.project.id, enabled);
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    pendingWiki.value = false;
  }
}
</script>

<template>
  <Popover v-model:open="open">
    <PopoverTrigger as-child>
      <Button
        variant="outline"
        size="icon"
        class="relative h-8 w-8 shrink-0"
        :title="triggerTitle"
        :aria-label="triggerTitle"
      >
        <BellRing class="h-4 w-4" :class="muted ? 'text-muted-foreground' : ''" />
        <span
          v-if="muted"
          class="absolute -right-0.5 -top-0.5 size-1.5 rounded-full bg-amber-500"
          aria-hidden="true"
        />
      </Button>
    </PopoverTrigger>

    <PopoverContent align="end" class="z-[70] w-80 gap-0 p-0" @mousedown.stop>
      <div class="border-b px-3 py-2.5">
        <p class="font-medium">{{ t("projects.notify.title") }}</p>
        <p class="mt-0.5 text-xs text-muted-foreground">{{ t("projects.notify.description") }}</p>
      </div>

      <div class="flex flex-col gap-0.5 p-1.5">
        <div class="flex items-start justify-between gap-3 rounded-md px-2 py-2">
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium">{{ t("projects.notify.gitLabel") }}</p>
            <p class="mt-0.5 text-xs text-muted-foreground">
              {{ t("projects.notify.gitHint") }}
            </p>
          </div>
          <Switch
            class="mt-1 shrink-0"
            :model-value="notifyGit"
            :disabled="pendingGit"
            :title="t('projects.notify.gitLabel')"
            @update:model-value="toggleGit"
          />
        </div>

        <div class="flex items-start justify-between gap-3 rounded-md px-2 py-2">
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium">{{ t("projects.notify.wikiLabel") }}</p>
            <p class="mt-0.5 text-xs text-muted-foreground">
              {{ t("projects.notify.wikiHint") }}
            </p>
          </div>
          <Switch
            class="mt-1 shrink-0"
            :model-value="notifyWiki"
            :disabled="pendingWiki"
            :title="t('projects.notify.wikiLabel')"
            @update:model-value="toggleWiki"
          />
        </div>
      </div>

      <p class="border-t px-3 py-2 text-xs text-muted-foreground">
        {{ t("projects.notify.channelHint") }}
      </p>
    </PopoverContent>
  </Popover>
</template>
