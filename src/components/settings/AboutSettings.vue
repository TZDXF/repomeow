<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { AlertTriangle, ExternalLink, RefreshCw } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import UpdateSettings from "@/components/settings/UpdateSettings.vue";
import { isMacOS } from "@/lib/platform";
import { archExplainKey, shouldWarnRosetta, systemInfoRows } from "@/lib/sysinfo";
import { cmd } from "@/lib/tauri";
import { useUpdateStore } from "@/stores/update";
import type { SystemInfo } from "@/types";

const { t } = useI18n(),
  updateStore = useUpdateStore(),
  /** 系统信息只在 macOS 上渲染(后端该命令在其他平台返回全 null) */
  macOS = isMacOS(),
  info = ref<SystemInfo | null>(null),
  loading = ref(false),
  /**
   * 展示的行由纯函数算好(缺值行整行丢掉):探测失败时少一行,而不是给一个
   * 看起来像真值的占位。
   */
  rows = computed(() => systemInfoRows(info.value, macOS)),
  /** 只有确证「被 Rosetta 翻译」才提示;未知与原生都不制造噪音 */
  rosettaWarning = computed(() => shouldWarnRosetta(info.value, macOS)),
  /** `arch` 与内核架构不一致时补一句解释(Rosetta 下 arch 报 i386) */
  archNote = computed(() => archExplainKey(info.value, macOS));

async function loadSystemInfo() {
  if (!macOS || loading.value) {
    return;
  }
  loading.value = true;
  try {
    info.value = await cmd<SystemInfo>("get_system_info");
  } catch {
    // 系统信息是纯展示项:失败就让整块消失,不弹错、不影响版本与更新按钮
    info.value = null;
  } finally {
    loading.value = false;
  }
}

function onCheck() {
  if (updateStore.hasUpdate) {
    updateStore.dialogOpen = true;
  } else {
    updateStore.checkForUpdate(true);
  }
}

onMounted(loadSystemInfo);
</script>

<template>
  <div class="flex flex-col gap-6">
    <section>
      <h2 class="text-base font-semibold">{{ t("settings.about.title") }}</h2>
      <div class="mt-4 flex items-center gap-3">
        <div class="flex flex-col gap-0.5">
          <span class="text-base font-medium">{{ t("app.title") }}</span>
          <span class="text-xs text-muted-foreground">{{ t("app.name") }}</span>
        </div>
        <span class="rounded-md bg-muted px-2 py-0.5 font-mono text-xs">
          v{{ updateStore.currentVersion || "-" }}
        </span>
        <Button
          variant="outline"
          size="sm"
          :disabled="updateStore.status === 'checking' || updateStore.status === 'downloading'"
          @click="onCheck"
        >
          <RefreshCw v-if="updateStore.status === 'checking'" class="h-3.5 w-3.5 animate-spin" />
          <template v-else>{{ t("update.check") }}</template>
        </Button>
        <span v-if="updateStore.hasUpdate" class="text-sm text-primary">
          {{ t("update.available", { version: updateStore.update?.version ?? "" }) }}
        </span>
      </div>
      <p class="mt-1 text-sm text-muted-foreground">
        {{ t("settings.about.description") }}
      </p>
      <!-- 系统信息(macOS 专属):版本 / 构建号 / 架构;探测失败时整块不渲染 -->
      <dl
        v-if="rows.length"
        class="mt-3 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-xs"
      >
        <template v-for="row in rows" :key="row.key">
          <dt class="text-muted-foreground">{{ t(row.labelKey) }}</dt>
          <dd class="truncate font-mono">{{ row.value }}</dd>
        </template>
      </dl>
      <!-- arch 与内核架构不一致的解释:Rosetta 下该命令报 i386 属自身行为 -->
      <p v-if="archNote" class="mt-1.5 text-xs text-muted-foreground">
        {{ t(archNote) }}
      </p>
      <!-- Rosetta 警告:仅确证被翻译时出现,并给出「换原生包」的具体动作 -->
      <div
        v-if="rosettaWarning"
        class="mt-3 flex items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs"
      >
        <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-500" />
        <span class="min-w-0 flex-1">
          {{ t("settings.about.rosettaWarning", { machine: info?.machine ?? "" }) }}
        </span>
      </div>
      <a
        href="https://github.com/TZDXF/repomeow"
        target="_blank"
        rel="noopener noreferrer"
        class="mt-2 inline-flex items-center gap-1.5 text-sm text-muted-foreground transition-colors hover:text-foreground"
      >
        <ExternalLink class="h-3.5 w-3.5" />
        <span>{{ t("app.repo") }}</span>
      </a>
    </section>
    <Separator />
    <UpdateSettings />
  </div>
</template>
