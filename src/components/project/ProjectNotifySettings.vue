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
  /**
   * 两个开关各自防连点(命令乱序),值以 store 为准,失败时不改。
   * 刻意不用 `disabled`:那会给开关加上 disabled:cursor-not-allowed / opacity-50,
   * 让「关一下」看起来像被禁用(TZD-236 的「鼠标变成禁用样式」)。连点由 pending
   * 标志直接忽略,视觉上开关始终可点。
   */
  pendingGit = ref(false),
  pendingWiki = ref(false),
  notifyGit = computed(() => props.project.notify_git_update),
  notifyWiki = computed(() => props.project.notify_wiki_update);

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
    <!-- 旧实现在任一开关关闭时给触发按钮画一个琥珀色小点,全关时它也在;更新通知
         默认关闭后「全关」是常态,标记点元素连同只为它存在的 i18n 文案一起移除(TZD-236)。 -->
    <PopoverTrigger as-child>
      <Button
        variant="outline"
        size="icon"
        class="relative h-8 w-8 shrink-0"
        :title="t('projects.notify.title')"
        :aria-label="t('projects.notify.title')"
      >
        <BellRing class="h-4 w-4" />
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
            :aria-busy="pendingGit"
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
            :aria-busy="pendingWiki"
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
