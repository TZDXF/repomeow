<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { BellRing, Plus } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { useNotifyChannels } from "@/composables/notify/useNotifyChannels";
import NotifyChannelDialog from "./notify/NotifyChannelDialog.vue";
import NotifyChannelList from "./notify/NotifyChannelList.vue";
import NotifyLogList from "./notify/NotifyLogList.vue";
import type { NotifyChannel, NotifyChannelInput } from "@/types";

/**
 * 设置页「通知渠道」板块:编排层。
 * 数据与持久化在 useNotifyChannels;列表/对话框/发送记录拆到 notify/ 子组件。
 */
const { t } = useI18n(),
  { channels, logs, loading, testingIds, load, upsert, toggle, remove, test } = useNotifyChannels(),
  dialogOpen = ref(false),
  editing = ref<NotifyChannel | null>(null);

onMounted(() => {
  void load();
});

function openCreate() {
  editing.value = null;
  dialogOpen.value = true;
}

function openEdit(channel: NotifyChannel) {
  editing.value = channel;
  dialogOpen.value = true;
}

async function submit(data: NotifyChannelInput) {
  if (await upsert(data)) {
    dialogOpen.value = false;
  }
}
</script>

<template>
  <section class="flex h-full flex-col gap-4">
    <div class="flex shrink-0 items-center justify-between">
      <div>
        <h2 class="text-base font-semibold">{{ t("notifyChannel.title") }}</h2>
        <p class="text-sm text-muted-foreground">{{ t("notifyChannel.description") }}</p>
      </div>
      <Button size="sm" class="gap-1.5" @click="openCreate">
        <Plus class="h-3.5 w-3.5" />
        {{ t("notifyChannel.create") }}
      </Button>
    </div>

    <!-- empty -->
    <div
      v-if="!loading && !channels.length"
      class="rounded-md border border-dashed p-8 text-center text-sm text-muted-foreground"
    >
      <BellRing class="mx-auto mb-2 h-8 w-8 opacity-40" />
      {{ t("notifyChannel.empty") }}
    </div>

    <ScrollArea v-if="channels.length" class="min-h-0 flex-1">
      <div class="flex flex-col gap-4 pr-1">
        <NotifyChannelList
          :channels="channels"
          :testing-ids="testingIds"
          @toggle="toggle"
          @edit="openEdit"
          @remove="remove"
          @test="test"
        />

        <div class="flex flex-col gap-2">
          <h3 class="text-sm font-medium">{{ t("notifyChannel.logTitle") }}</h3>
          <NotifyLogList :logs="logs" />
        </div>
      </div>
    </ScrollArea>

    <!-- create / edit dialog -->
    <NotifyChannelDialog v-model:open="dialogOpen" :editing="editing" @submit="submit" />
  </section>
</template>
