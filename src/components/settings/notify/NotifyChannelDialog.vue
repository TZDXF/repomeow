<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import {
  createEmptyChannelInput,
  hasEvents,
  isFeishuWebhook,
  isValidWebhookUrl,
  toggleEvent,
  toChannelInput,
} from "@/lib/notify";
import type { NotifyChannel, NotifyChannelInput, NotifyEvent } from "@/types";

/**
 * 通知渠道 新建/编辑 对话框:只负责表单与校验,持久化由父组件经 submit 事件完成。
 * 编辑既有渠道时不回填密钥明文,留空即保留原密钥。
 */
const props = defineProps<{ editing: NotifyChannel | null }>(),
  open = defineModel<boolean>("open", { required: true }),
  emit = defineEmits<{ submit: [data: NotifyChannelInput] }>(),
  { t } = useI18n(),
  form = ref<NotifyChannelInput>(createEmptyChannelInput(crypto.randomUUID()));

const events = computed<{ value: NotifyEvent; labelKey: string; hintKey: string }[]>(() => [
  {
    value: "git_update",
    labelKey: "notifyChannel.eventGitUpdate",
    hintKey: "notifyChannel.eventGitUpdateHint",
  },
  {
    value: "wiki_update",
    labelKey: "notifyChannel.eventWikiUpdate",
    hintKey: "notifyChannel.eventWikiUpdateHint",
  },
  {
    value: "app_update",
    labelKey: "notifyChannel.eventAppUpdate",
    hintKey: "notifyChannel.eventAppUpdateHint",
  },
  {
    value: "report",
    labelKey: "notifyChannel.eventReport",
    hintKey: "notifyChannel.eventReportHint",
  },
]);

// 每次打开时重建表单,避免上一次编辑的残留
watch(open, (isOpen) => {
  if (!isOpen) {
    return;
  }
  form.value = props.editing
    ? toChannelInput(props.editing)
    : createEmptyChannelInput(crypto.randomUUID());
});

const webhookOk = computed(() => isValidWebhookUrl(form.value.webhookUrl)),
  secretPlaceholder = computed(() =>
    props.editing?.secretSet
      ? t("notifyChannel.secretConfigured", { preview: props.editing.secretPreview })
      : t("notifyChannel.secretPlaceholder"),
  );

function submit() {
  if (!isValidWebhookUrl(form.value.webhookUrl)) {
    toast.error(t("notifyChannel.webhookInvalid"));
    return;
  }
  if (!hasEvents(form.value.events)) {
    toast.error(t("notifyChannel.eventsRequired"));
    return;
  }
  emit("submit", { ...form.value, name: form.value.name.trim() });
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent
      class="flex max-h-[calc(100dvh_-_var(--titlebar-height)_-_2rem)] flex-col sm:max-w-[min(34rem,calc(100%-2rem))]"
    >
      <DialogHeader class="shrink-0">
        <DialogTitle>{{
          editing ? t("notifyChannel.edit") : t("notifyChannel.create")
        }}</DialogTitle>
        <DialogDescription>{{ t("notifyChannel.description") }}</DialogDescription>
      </DialogHeader>

      <ScrollArea class="min-h-0 flex-1">
        <div class="flex flex-col gap-4 pr-1 py-2">
          <!-- name -->
          <div class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.nameLabel") }}</label>
            <Input
              v-model="form.name"
              :placeholder="t('notifyChannel.namePlaceholder')"
              class="h-8"
            />
          </div>

          <!-- kind:当前仅飞书,按只读徽标展示,避免给出无效选项 -->
          <div class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.kindLabel") }}</label>
            <div class="flex items-center gap-2">
              <span class="rounded-md border px-2 py-0.5 text-xs">
                {{ t("notifyChannel.kindFeishu") }}
              </span>
            </div>
            <p class="text-[11px] text-muted-foreground">{{ t("notifyChannel.kindHint") }}</p>
          </div>

          <!-- webhook -->
          <div class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.webhookLabel") }}</label>
            <Input
              v-model="form.webhookUrl"
              :placeholder="t('notifyChannel.webhookPlaceholder')"
              class="h-8 font-mono text-xs"
            />
            <p v-if="form.webhookUrl && !webhookOk" class="text-[11px] text-destructive">
              {{ t("notifyChannel.webhookInvalid") }}
            </p>
            <p
              v-else-if="isFeishuWebhook(form.webhookUrl)"
              class="text-[11px] text-muted-foreground"
            >
              {{ t("notifyChannel.webhookFeishuOk") }}
            </p>
          </div>

          <!-- secret -->
          <div class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.secretLabel") }}</label>
            <Input
              v-model="form.secret"
              type="password"
              autocomplete="new-password"
              :placeholder="secretPlaceholder"
              :disabled="form.clearSecret"
              class="h-8"
            />
            <label class="flex items-center gap-1.5 text-xs text-muted-foreground">
              <input v-model="form.clearSecret" type="checkbox" class="h-3 w-3 accent-primary" />
              {{ t("notifyChannel.clearSecret") }}
            </label>
            <p class="text-[11px] text-muted-foreground">{{ t("notifyChannel.secretHint") }}</p>
          </div>

          <!-- events -->
          <div class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.eventsLabel") }}</label>
            <div
              v-for="item in events"
              :key="item.value"
              class="flex items-start gap-2 rounded-md border p-2"
            >
              <input
                :id="`notify-event-${item.value}`"
                type="checkbox"
                class="mt-0.5 h-3.5 w-3.5 accent-primary"
                :checked="form.events.includes(item.value)"
                @change="
                  form.events = toggleEvent(
                    form.events,
                    item.value,
                    ($event.target as HTMLInputElement).checked,
                  )
                "
              />
              <div class="min-w-0">
                <label
                  :for="`notify-event-${item.value}`"
                  class="block cursor-pointer text-sm font-medium"
                >
                  {{ t(item.labelKey) }}
                </label>
                <p class="text-[11px] text-muted-foreground">{{ t(item.hintKey) }}</p>
              </div>
            </div>
          </div>
        </div>
      </ScrollArea>

      <DialogFooter class="shrink-0">
        <Button variant="outline" size="sm" @click="open = false">{{ t("common.cancel") }}</Button>
        <Button size="sm" @click="submit">{{ t("common.save") }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
