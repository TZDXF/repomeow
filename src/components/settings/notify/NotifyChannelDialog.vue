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
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import ScrollArea from "@/components/common/ScrollArea.vue";
import {
  NOTIFY_KIND_DESCRIPTORS,
  kindDescriptor,
  type NotifyKindOptionField,
} from "@/lib/notifyChannels";
import {
  createEmptyChannelInput,
  eventHintKey,
  eventLabelKey,
  hasEvents,
  isFeishuWebhook,
  needsWebhookField,
  switchChannelKind,
  toChannelInput,
  toggleEvent,
  validateChannel,
} from "@/lib/notify";
import {
  NOTIFY_EVENTS,
  type NotifyChannel,
  type NotifyChannelInput,
  type NotifyEvent,
} from "@/types";

/**
 * 通知渠道 新建/编辑 对话框:只负责表单与校验,持久化由父组件经 submit 事件完成。
 * 字段全部按 `NOTIFY_KIND_DESCRIPTORS` 动态渲染(单一来源,不在组件里写 kind 分支);
 * 编辑既有渠道时不回填凭据明文,留空即保留原凭据。
 */
const props = defineProps<{ editing: NotifyChannel | null }>(),
  open = defineModel<boolean>("open", { required: true }),
  emit = defineEmits<{ submit: [data: NotifyChannelInput] }>(),
  { t } = useI18n(),
  form = ref<NotifyChannelInput>(createEmptyChannelInput(crypto.randomUUID()));

const events: { value: NotifyEvent; labelKey: string; hintKey: string }[] = NOTIFY_EVENTS.map(
  (event) => ({
    value: event,
    labelKey: eventLabelKey(event),
    hintKey: eventHintKey(event),
  }),
);

/** 当前 kind 的描述符(表单字段、文案、必填规则都从这里取) */
const isEdit = computed(() => props.editing !== null),
  descriptor = computed(() => kindDescriptor(form.value.kind)),
  showWebhook = computed(() => needsWebhookField(form.value.kind, form.value.options)),
  /** 编辑且未换类型时:后端仍有旧凭据,留空即保留 */
  hasStoredSecret = computed(
    () =>
      Boolean(props.editing?.secretSet) &&
      props.editing?.kind === form.value.kind &&
      !form.value.clearSecret,
  ),
  webhookPlaceholder = computed(() =>
    descriptor.value.webhookPlaceholderKey ? t(descriptor.value.webhookPlaceholderKey) : "",
  ),
  secretPlaceholder = computed(() => {
    const secret = descriptor.value.secret;
    if (!secret) {
      return "";
    }
    return hasStoredSecret.value
      ? t("notifyChannel.secretConfigured", { preview: props.editing?.secretPreview ?? "" })
      : t(secret.placeholderKey);
  });

// 每次打开时重建表单,避免上一次编辑的残留
watch(open, (isOpen) => {
  if (!isOpen) {
    return;
  }
  form.value = props.editing
    ? toChannelInput(props.editing)
    : createEmptyChannelInput(crypto.randomUUID());
});

/** 切换渠道类型:保留名称/启停/订阅内容,清空旧 kind 的 options 与凭据(仅新建态允许) */
function changeKind(value: unknown) {
  if (props.editing) {
    return;
  }
  const kind = String(value);
  form.value = switchChannelKind(form.value, kind as NotifyChannelInput["kind"]);
}

function setOption(field: NotifyKindOptionField, value: unknown) {
  form.value.options = { ...form.value.options, [field.key]: String(value) };
}

function optionValue(field: NotifyKindOptionField): string {
  return form.value.options[field.key] ?? "";
}

function submit() {
  const errorKey = validateChannel(form.value, {
    hasStoredSecret: hasStoredSecret.value,
  });
  if (errorKey) {
    toast.error(t(errorKey));
    return;
  }
  if (!hasEvents(form.value.events)) {
    toast.error(t("notifyChannel.eventsRequired"));
    return;
  }
  // 归一:去掉未填的 options,名称 trim(后端还会再按白名单过滤一次)
  const options: Record<string, string> = {};
  for (const field of descriptor.value.options) {
    const value = (form.value.options[field.key] ?? "").trim();
    if (value) {
      options[field.key] = value;
    }
  }
  emit("submit", { ...form.value, name: form.value.name.trim(), options });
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

          <!-- kind:12 种渠道,字段随描述符动态渲染 -->
          <div class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.kindLabel") }}</label>
            <Select :model-value="form.kind" :disabled="isEdit" @update:model-value="changeKind">
              <SelectTrigger class="h-8 w-full text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem
                    v-for="item in NOTIFY_KIND_DESCRIPTORS"
                    :key="item.kind"
                    :value="item.kind"
                  >
                    {{ t(item.labelKey) }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
            <p class="text-[11px] text-muted-foreground">{{ t(descriptor.hintKey) }}</p>
          </div>

          <!-- options(provider / targetId / topic / server / chatId …) -->
          <div v-for="field in descriptor.options" :key="field.key" class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t(field.labelKey) }}</label>
            <Select
              v-if="field.type === 'select'"
              :model-value="optionValue(field)"
              :disabled="isEdit && field.key === 'provider'"
              @update:model-value="(value) => setOption(field, value)"
            >
              <SelectTrigger class="h-8 w-full text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  <SelectItem
                    v-for="choice in field.choices ?? []"
                    :key="choice.value"
                    :value="choice.value"
                  >
                    {{ t(choice.labelKey) }}
                  </SelectItem>
                </SelectGroup>
              </SelectContent>
            </Select>
            <Input
              v-else
              :model-value="optionValue(field)"
              :placeholder="field.placeholderKey ? t(field.placeholderKey) : ''"
              :inputmode="field.type === 'number' ? 'numeric' : 'text'"
              class="h-8 font-mono text-xs"
              @update:model-value="(value) => setOption(field, value)"
            />
            <p v-if="field.hintKey" class="text-[11px] text-muted-foreground">
              {{ t(field.hintKey) }}
            </p>
          </div>

          <!-- webhook:只有需要用户填地址的 kind 才显示 -->
          <div v-if="showWebhook" class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t("notifyChannel.webhookLabel") }}</label>
            <Input
              v-model="form.webhookUrl"
              :placeholder="webhookPlaceholder"
              class="h-8 font-mono text-xs"
            />
            <p v-if="isFeishuWebhook(form.webhookUrl)" class="text-[11px] text-muted-foreground">
              {{ t("notifyChannel.webhookFeishuOk") }}
            </p>
          </div>

          <!-- secret:没有凭据语义的 kind(企业微信/Slack/Discord/ntfy)不显示 -->
          <div v-if="descriptor.secret" class="flex flex-col gap-1.5">
            <label class="text-sm font-medium">{{ t(descriptor.secret.labelKey) }}</label>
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
            <p class="text-[11px] text-muted-foreground">{{ t(descriptor.secret.hintKey) }}</p>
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
