<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { FlaskConical, Loader2, Pencil, Power, PowerOff, Trash2 } from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { kindDescriptor } from "@/lib/notifyChannels";
import { channelSummary, eventLabelKey, hasSecretField } from "@/lib/notify";
import type { NotifyChannel } from "@/types";

/** 通知渠道列表:展示配置摘要,发出启停/编辑/删除/测试发送事件(不直接改数据) */
defineProps<{ channels: NotifyChannel[]; testingIds: string[] }>();
const emit = defineEmits<{
  toggle: [channel: NotifyChannel];
  edit: [channel: NotifyChannel];
  /** 发出待删除的渠道对象:父组件要弹确认,需要名称等上下文 */
  remove: [channel: NotifyChannel];
  test: [id: string];
}>();
const { t } = useI18n();
</script>

<template>
  <div class="flex flex-col gap-2">
    <div v-for="c in channels" :key="c.id" class="flex items-center gap-3 rounded-md border p-3">
      <div class="min-w-0 flex-1">
        <div class="flex items-center gap-2">
          <span class="truncate text-sm font-medium">{{ c.name }}</span>
          <Badge variant="outline" class="text-[11px]">
            {{ t(kindDescriptor(c.kind).labelKey) }}
          </Badge>
          <Badge :variant="c.enabled ? 'default' : 'secondary'" class="text-[11px]">
            {{ c.enabled ? t("notifyChannel.enabled") : t("notifyChannel.disabled") }}
          </Badge>
          <Badge
            v-if="hasSecretField(c.kind) && c.secretSet"
            variant="secondary"
            class="text-[11px]"
          >
            {{ t("notifyChannel.secretSet") }}
          </Badge>
        </div>
        <div
          class="mt-0.5 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-muted-foreground"
        >
          <span class="max-w-64 truncate font-mono" :title="channelSummary(c)">
            {{ channelSummary(c) }}
          </span>
          <span v-for="event in c.events" :key="event">{{ t(eventLabelKey(event)) }}</span>
          <span v-if="!c.events.length" class="text-destructive">
            {{ t("notifyChannel.eventsRequired") }}
          </span>
        </div>
      </div>
      <div class="flex shrink-0 items-center gap-1">
        <Button
          variant="ghost"
          size="icon"
          class="h-7 w-7"
          :disabled="testingIds.includes(c.id)"
          :title="t('notifyChannel.test')"
          @click="emit('test', c.id)"
        >
          <Loader2 v-if="testingIds.includes(c.id)" class="h-3.5 w-3.5 animate-spin" />
          <FlaskConical v-else class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="h-7 w-7"
          :title="c.enabled ? t('notifyChannel.disabled') : t('notifyChannel.enabled')"
          @click="emit('toggle', c)"
        >
          <Power v-if="c.enabled" class="h-3.5 w-3.5 text-green-500" />
          <PowerOff v-else class="h-3.5 w-3.5 text-muted-foreground" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="h-7 w-7"
          :title="t('notifyChannel.edit')"
          @click="emit('edit', c)"
        >
          <Pencil class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="h-7 w-7 text-destructive hover:text-destructive"
          :title="t('notifyChannel.delete')"
          @click="emit('remove', c)"
        >
          <Trash2 class="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  </div>
</template>
