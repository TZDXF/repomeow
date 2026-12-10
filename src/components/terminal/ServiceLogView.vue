<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { LoaderCircle } from "@lucide/vue";
import { getServiceSessionLogs } from "@/lib/service";
import type { ServiceSessionInfo } from "@/types";

/**
 * 项目服务日志(旧版非 PTY 服务的只读回放):服务运行在独立隐藏 runner 中,
 * 这里按 1s 轮询读取落盘日志;重启不会清空旧日志,分隔标记会一并显示。
 */
const props = defineProps<{ service: ServiceSessionInfo }>(),
  { t } = useI18n(),
  content = ref(""),
  loading = ref(false),
  error = ref(""),
  scroller = ref<HTMLElement | null>(null);

let timer: number | undefined;

async function refresh() {
  if (loading.value) {
    return;
  }
  loading.value = true;
  try {
    const logs = await getServiceSessionLogs(props.service.id, 800);
    error.value = "";
    const el = scroller.value,
      stickToBottom = !el || el.scrollHeight - el.scrollTop - el.clientHeight < 64;
    if (logs.content !== content.value) {
      content.value = logs.content;
      if (stickToBottom) {
        await nextTick();
        const node = scroller.value;
        if (node) {
          node.scrollTop = node.scrollHeight;
        }
      }
    }
  } catch (e) {
    error.value = String(e);
  } finally {
    loading.value = false;
  }
}

watch(
  () => props.service.id,
  () => {
    content.value = "";
    error.value = "";
    void refresh();
  },
);

onMounted(() => {
  void refresh();
  timer = window.setInterval(() => void refresh(), 1000);
});

onBeforeUnmount(() => {
  if (timer !== undefined) {
    window.clearInterval(timer);
  }
});
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex h-8 shrink-0 items-center gap-2 border-b px-3 text-xs text-muted-foreground">
      <span class="truncate font-mono">{{ service.command }}</span>
      <span
        v-if="service.restarts"
        class="shrink-0 rounded bg-muted px-1.5 py-0.5 text-[10px]"
        :title="t('terminal.serviceRestarts', { count: service.restarts })"
      >
        ↻ {{ service.restarts }}
      </span>
      <span v-if="service.status !== 'running'" class="shrink-0">
        {{ t("terminal.status." + service.status) }}
      </span>
      <span v-else class="flex shrink-0 items-center gap-1 text-emerald-600 dark:text-emerald-400">
        <LoaderCircle class="h-3 w-3 animate-spin" />
        {{ t("terminal.status.running") }}
      </span>
      <span
        v-if="service.exit_code !== null && service.status !== 'running'"
        class="shrink-0"
        :class="service.exit_code !== 0 && 'text-red-500'"
      >
        {{ t("terminal.exitCode", { code: service.exit_code }) }}
      </span>
      <span class="ml-auto shrink-0 font-mono text-[10px] opacity-60">
        {{ service.cwd }}
      </span>
    </div>
    <div ref="scroller" class="min-h-0 flex-1 overflow-auto bg-zinc-950 text-zinc-100">
      <pre v-if="!error" class="whitespace-pre-wrap break-words p-3 font-mono text-xs leading-5">{{
        content || t("terminal.serviceLogEmpty")
      }}</pre>
      <p v-else class="p-3 text-xs text-red-400">{{ error }}</p>
    </div>
  </div>
</template>
