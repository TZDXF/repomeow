<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { formatLocalDateTime } from "@/lib/format";
import { eventLabelKey } from "@/lib/notify";
import type { NotifyLogItem } from "@/types";

/** 最近投递记录:排障用,展示渠道、事件、结果与(已脱敏的)详情 */
defineProps<{ logs: NotifyLogItem[] }>();
const { t } = useI18n();
</script>

<template>
  <div class="flex flex-col gap-1">
    <p
      v-if="!logs.length"
      class="rounded-md border border-dashed p-4 text-center text-xs text-muted-foreground"
    >
      {{ t("notifyChannel.logEmpty") }}
    </p>
    <div
      v-for="log in logs"
      :key="log.id"
      class="flex items-start gap-2 rounded-md border px-2.5 py-1.5 text-xs"
    >
      <Badge :variant="log.ok ? 'default' : 'destructive'" class="shrink-0 text-[10px]">
        {{ log.ok ? t("notifyChannel.logSuccess") : t("notifyChannel.logFailed") }}
      </Badge>
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-x-2 text-muted-foreground">
          <span class="truncate text-foreground">{{ log.channelName }}</span>
          <span>{{ t(eventLabelKey(log.event)) }}</span>
          <span v-if="log.httpStatus">HTTP {{ log.httpStatus }}</span>
          <span>{{ formatLocalDateTime(log.createdAt) }}</span>
        </div>
        <div class="mt-0.5 break-all font-mono text-[11px] text-muted-foreground">
          {{ log.detail }}
        </div>
      </div>
    </div>
  </div>
</template>
