<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { RotateCcw, ZoomIn, ZoomOut } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { isMacOS } from "@/lib/platform";
import {
  DEFAULT_UI_ZOOM_PERCENT,
  MAX_UI_ZOOM_PERCENT,
  MIN_UI_ZOOM_PERCENT,
  nextUiZoomPercent,
} from "@/lib/zoom";
import { useSettingsStore } from "@/stores/settings";

const { t } = useI18n(),
  settings = useSettingsStore(),
  // 快捷键提示按平台显示惯用修饰键:macOS 是 Cmd,其余是 Ctrl
  modifier = isMacOS() ? "⌘" : "Ctrl",
  percent = computed(() => settings.uiZoomPercent),
  canZoomOut = computed(() => percent.value > MIN_UI_ZOOM_PERCENT),
  canZoomIn = computed(() => percent.value < MAX_UI_ZOOM_PERCENT);

function step(action: "in" | "out" | "reset") {
  void settings.setUiZoomPercent(nextUiZoomPercent(settings.uiZoomPercent, action));
}
</script>

<template>
  <section>
    <h2 data-setting="settings.zoom.title" class="text-base font-semibold">
      {{ t("settings.zoom.title") }}
    </h2>
    <p class="mt-1 text-sm text-muted-foreground">
      {{ t("settings.zoom.description") }}
    </p>
    <div class="mt-4 flex items-center gap-2 rounded-lg border px-3 py-2.5">
      <div class="flex flex-1 flex-col gap-0.5">
        <span class="text-sm font-medium">{{ t("settings.zoom.current", { percent }) }}</span>
        <span class="text-xs text-muted-foreground">
          {{ t("settings.zoom.hint", { modifier }) }}
        </span>
      </div>
      <Button
        variant="outline"
        size="icon-sm"
        :disabled="!canZoomOut"
        :title="t('settings.zoom.zoomOut')"
        @click="step('out')"
      >
        <ZoomOut />
      </Button>
      <Button
        variant="outline"
        size="sm"
        :disabled="percent === DEFAULT_UI_ZOOM_PERCENT"
        :title="t('settings.zoom.reset')"
        @click="step('reset')"
      >
        <RotateCcw />
      </Button>
      <Button
        variant="outline"
        size="icon-sm"
        :disabled="!canZoomIn"
        :title="t('settings.zoom.zoomIn')"
        @click="step('in')"
      >
        <ZoomIn />
      </Button>
    </div>
  </section>
</template>
