<script setup lang="ts">
import { onMounted, ref } from "vue";
import { Separator } from "@/components/ui/separator";
import ThemeSettings from "@/components/settings/ThemeSettings.vue";
import MdThemeSettings from "@/components/settings/MdThemeSettings.vue";
import LanguageSettings from "@/components/settings/LanguageSettings.vue";
import ZoomSettings from "@/components/settings/ZoomSettings.vue";
import OpenWithSettings from "@/components/settings/OpenWithSettings.vue";
import TerminalSettings from "@/components/settings/TerminalSettings.vue";
import WorktreeSettings from "@/components/settings/WorktreeSettings.vue";
import TraySettings from "@/components/settings/TraySettings.vue";
import AutostartSettings from "@/components/settings/AutostartSettings.vue";
import DeveloperSettings from "@/components/settings/DeveloperSettings.vue";
import {
  getMacTerminalCapabilities,
  getTerminalCapabilities,
  type MacTerminalCapabilities,
  type TerminalCapabilities,
} from "@/lib/terminal";

const terminalCapabilities = ref<TerminalCapabilities | null>(null);
/** macOS 终端应用探测;非 macOS 上后端恒返 false,那一节不渲染 */
const macTerminalCapabilities = ref<MacTerminalCapabilities | null>(null);

onMounted(async () => {
  [terminalCapabilities.value, macTerminalCapabilities.value] = await Promise.all([
    getTerminalCapabilities(),
    getMacTerminalCapabilities(),
  ]);
});
</script>

<template>
  <div class="flex flex-col gap-6">
    <ThemeSettings />
    <Separator />
    <MdThemeSettings />
    <Separator />
    <OpenWithSettings />
    <Separator />
    <TerminalSettings
      :availability="terminalCapabilities"
      :mac-availability="macTerminalCapabilities"
    />
    <Separator />
    <WorktreeSettings />
    <Separator />
    <TraySettings />
    <Separator />
    <LanguageSettings />
    <Separator />
    <ZoomSettings />
    <Separator />
    <DeveloperSettings />
    <AutostartSettings />
  </div>
</template>
