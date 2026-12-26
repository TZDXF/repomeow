<script setup lang="ts">
import { ExternalLink } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import { composePortUrl, openComposePort } from "@/lib/docker-ports";
import type { ComposePort } from "@/types";

defineProps<{ ports: readonly ComposePort[] }>();
const { t } = useI18n();
</script>

<template>
  <!-- flex-wrap + min-w-0 保证窄卡片下多端口自动换行、不横向溢出;无端口时整体不渲染 -->
  <div
    v-if="ports.length"
    class="flex min-w-0 max-w-full flex-wrap items-center gap-1"
    :aria-label="t('docker.openPort')"
  >
    <button
      v-for="p in ports"
      :key="p.published"
      type="button"
      class="card-action inline-flex max-w-full shrink-0 cursor-pointer items-center gap-0.5 rounded border border-sky-500/30 bg-sky-500/5 px-1.5 py-0.5 font-mono text-[11px] leading-4 text-sky-700 transition-colors hover:border-sky-500/60 hover:bg-sky-500/15 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring dark:text-sky-300 dark:hover:bg-sky-500/10"
      :title="`${t('docker.openPort')}: ${composePortUrl(p)}`"
      :aria-label="`${t('docker.openPort')}: ${composePortUrl(p)}`"
      @click.stop="openComposePort(p)"
    >
      <ExternalLink class="size-2.5 shrink-0" aria-hidden="true" />
      <span>{{ p.published }}:{{ p.target }}</span>
    </button>
  </div>
</template>
