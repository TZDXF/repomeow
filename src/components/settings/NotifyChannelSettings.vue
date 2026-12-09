<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { BellRing, Plus } from "@lucide/vue";
import { toast } from "vue-sonner";
import { Button } from "@/components/ui/button";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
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
  { channels, logs, loading, loadFailed, testingIds, load, upsert, toggle, remove, test } =
    useNotifyChannels(),
  dialogOpen = ref(false),
  editing = ref<NotifyChannel | null>(null),
  /** 待确认删除的渠道(删除会一并丢掉 webhook 与密钥,不能一点即删) */
  pendingRemove = ref<NotifyChannel | null>(null),
  removeConfirmOpen = ref(false);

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
    toast.success(t("notifyChannel.saved"));
  }
}

function openRemoveConfirm(channel: NotifyChannel) {
  pendingRemove.value = channel;
  removeConfirmOpen.value = true;
}

async function confirmRemove() {
  const channel = pendingRemove.value;
  pendingRemove.value = null;
  if (channel) {
    await remove(channel.id);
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

    <!-- empty / load failed -->
    <div
      v-if="!loading && !channels.length"
      class="rounded-md border border-dashed p-8 text-center text-sm text-muted-foreground"
    >
      <BellRing class="mx-auto mb-2 h-8 w-8 opacity-40" />
      {{ loadFailed ? t("notifyChannel.loadFailedHint") : t("notifyChannel.empty") }}
    </div>

    <ScrollArea v-if="channels.length" class="min-h-0 flex-1">
      <div class="flex flex-col gap-4 pr-1">
        <NotifyChannelList
          :channels="channels"
          :testing-ids="testingIds"
          @toggle="toggle"
          @edit="openEdit"
          @remove="openRemoveConfirm"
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

    <!-- 删除确认:会一并删除 webhook 与签名密钥 -->
    <ConfirmDialog
      v-model:open="removeConfirmOpen"
      :title="t('notifyChannel.delete')"
      :description="t('notifyChannel.deleteConfirm')"
      :confirm-text="t('common.delete')"
      destructive
      @confirm="confirmRemove"
    />
  </section>
</template>
