<script setup lang="ts">
import { Check, GitBranch, SquareTerminal, Terminal } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import type { MacTerminalCapabilities, TerminalCapabilities } from "@/lib/terminal";
import { useSettingsStore, type MacTerminalApp, type TerminalKind } from "@/stores/settings";

// availability 为 null 时(探测失败)或非 Windows 时仅展示内置终端说明
defineProps<{
  availability: TerminalCapabilities | null;
  /** macOS 终端应用安装状态;null(非 macOS 或探测失败)时不渲染该节 */
  macAvailability: MacTerminalCapabilities | null;
}>();

const { t } = useI18n(),
  store = useSettingsStore(),
  OPTIONS: { value: TerminalKind; icon: typeof Terminal; labelKey: string; descKey: string }[] = [
    {
      value: "cmd",
      icon: Terminal,
      labelKey: "settings.terminal.cmd",
      descKey: "settings.terminal.cmdHint",
    },
    {
      value: "powershell",
      icon: SquareTerminal,
      labelKey: "settings.terminal.powershell",
      descKey: "settings.terminal.powershellHint",
    },
    {
      value: "gitbash",
      icon: GitBranch,
      labelKey: "settings.terminal.gitbash",
      descKey: "settings.terminal.gitbashHint",
    },
  ],
  /**
   * 「该应用没有脚本执行接口,只能打开目录」的说明 key。
   *
   * 与后端 `supports_scripted_command` 一一对应:Warp / Ghostty 没有可用的
   * AppleScript 命令接口,点「在终端打开」只会打开项目目录、不会执行命令。
   * 必须在**选中前**就显示(渲染条件含「已安装」),不能等用户点了才什么都没有
   * —— 那正是「看起来执行了其实没有」的假象。
   */
  noScriptHint = (value: MacTerminalApp, caps: MacTerminalCapabilities | null): string | null => {
    if (!caps) {
      return null;
    }
    if (value === "warp" && caps.warp) {
      return "settings.terminal.macWarpHint";
    }
    if (value === "ghostty" && caps.ghostty) {
      return "settings.terminal.macGhosttyHint";
    }
    return null;
  },
  MAC_OPTIONS: {
    value: MacTerminalApp;
    label: string;
    availableKey: keyof MacTerminalCapabilities;
  }[] = [
    { value: "terminal", label: "Terminal", availableKey: "terminal" },
    { value: "iterm", label: "iTerm", availableKey: "iterm" },
    { value: "warp", label: "Warp", availableKey: "warp" },
    { value: "ghostty", label: "Ghostty", availableKey: "ghostty" },
  ];
</script>

<template>
  <section>
    <h2 class="text-base font-semibold">{{ t("settings.terminal.title") }}</h2>
    <p class="mt-1 text-sm text-muted-foreground">
      {{ t("settings.terminal.description") }}
    </p>
    <template v-if="availability?.isWindows">
      <p
        v-if="store.terminal !== 'cmd' && !availability.shells[store.terminal]"
        class="mt-2 text-xs text-amber-600 dark:text-amber-400"
      >
        {{ t("settings.terminal.selectedUnavailable") }}
      </p>
      <div class="mt-4 flex flex-col gap-2">
        <button
          v-for="opt in OPTIONS"
          :key="opt.value"
          type="button"
          class="flex items-center gap-3 rounded-lg border px-3 py-2.5 text-left transition-colors hover:bg-accent disabled:cursor-not-allowed disabled:opacity-60 disabled:hover:bg-transparent"
          :class="store.terminal === opt.value && 'border-primary'"
          :disabled="!availability.shells[opt.value]"
          @click="store.setTerminal(opt.value)"
        >
          <component :is="opt.icon" class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="flex-1">
            <span class="block text-sm font-medium">{{ t(opt.labelKey) }}</span>
            <span class="block text-xs text-muted-foreground">{{ t(opt.descKey) }}</span>
          </span>
          <Badge
            :variant="availability.shells[opt.value] ? 'secondary' : 'outline'"
            :class="!availability.shells[opt.value] && 'text-muted-foreground'"
          >
            {{
              t(
                availability.shells[opt.value]
                  ? "settings.terminal.available"
                  : "settings.terminal.notDetected",
              )
            }}
          </Badge>
          <Check v-if="store.terminal === opt.value" class="h-4 w-4 shrink-0 text-primary" />
        </button>
      </div>
    </template>

    <!-- macOS:终端应用选择。`macAvailability` 为 null 表示非 macOS 或探测失败,
         此时整节不渲染(Windows 用户不该看到 Mac 专属选项)。
         授权提示是可回看的正文,不是一次性 toast —— 用户换机器/换终端应用后
         还会再遇到同一个授权框,需要能回到设置页查到「这是预期行为」。 -->
    <template v-if="macAvailability">
      <h3 class="mt-6 text-sm font-semibold">{{ t("settings.terminal.macApp") }}</h3>
      <p class="mt-1 text-xs text-muted-foreground">
        {{ t("settings.terminal.macAppHint") }}
      </p>
      <div class="mt-3 flex flex-col gap-2">
        <button
          v-for="opt in MAC_OPTIONS"
          :key="opt.value"
          type="button"
          class="flex items-center gap-3 rounded-lg border px-3 py-2.5 text-left transition-colors hover:bg-accent"
          :class="store.macTerminal === opt.value && 'border-primary'"
          @click="store.setMacTerminal(opt.value)"
        >
          <Terminal class="h-4 w-4 shrink-0 text-muted-foreground" />
          <span class="min-w-0 flex-1">
            <span class="block text-sm font-medium">{{ opt.label }}</span>
            <!-- Warp 的说明单独一行(它不支持脚本内执行命令,这一点必须显式说清) -->
            <span
              v-if="noScriptHint(opt.value, macAvailability)"
              class="block text-xs text-muted-foreground"
            >
              {{ t(noScriptHint(opt.value, macAvailability)!) }}
            </span>
            <span
              v-else-if="!macAvailability[opt.availableKey]"
              class="block text-xs text-muted-foreground"
            >
              {{ t("settings.terminal.macUnavailable") }}
            </span>
          </span>
          <Badge :variant="macAvailability[opt.availableKey] ? 'secondary' : 'outline'">
            {{
              t(
                macAvailability[opt.availableKey]
                  ? "settings.terminal.available"
                  : "settings.terminal.notDetected",
              )
            }}
          </Badge>
          <Check v-if="store.macTerminal === opt.value" class="h-4 w-4 shrink-0 text-primary" />
        </button>
      </div>
      <!-- 常驻说明(不是 toast):首次使用会弹系统授权框,ad-hoc 签名下更新后再问 -->
      <p class="mt-3 text-xs leading-relaxed text-muted-foreground">
        {{ t("settings.terminal.macPermissionHint") }}
      </p>
    </template>
  </section>
</template>
