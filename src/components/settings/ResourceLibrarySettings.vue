<script setup lang="ts">
import { computed, nextTick, ref, type Component } from "vue";
import { useI18n } from "vue-i18n";
import { Bot, Boxes, Cable, DatabaseBackup, Store } from "@lucide/vue";
import { resourceSettingsTabs, type ResourceSettingsTab } from "@/lib/settings-search";
import ResourceBackupTab from "./ResourceBackupTab.vue";
import ResourceMcpTab from "./ResourceMcpTab.vue";
import ResourceMarketplaceTab from "./ResourceMarketplaceTab.vue";
import ResourceAgentsTab from "./ResourceAgentsTab.vue";
import ResourceSkillsTab from "./ResourceSkillsTab.vue";

const { t } = useI18n();

type ResourceTabId = ResourceSettingsTab;

const tabComponents: Record<ResourceTabId, { icon: Component; component: Component }> = {
    skills: { icon: Boxes, component: ResourceSkillsTab },
    mcp: { icon: Cable, component: ResourceMcpTab },
    agents: { icon: Bot, component: ResourceAgentsTab },
    backup: { icon: DatabaseBackup, component: ResourceBackupTab },
    market: { icon: Store, component: ResourceMarketplaceTab },
  },
  tabs = resourceSettingsTabs.map((id) => ({ id, ...tabComponents[id] })),
  activeTab = ref<ResourceTabId>("skills"),
  tablistRef = ref<HTMLElement | null>(null),
  activeComponent = computed(
    () => tabs.find((tab) => tab.id === activeTab.value)?.component ?? ResourceSkillsTab,
  );

function selectTab(tab: ResourceTabId) {
  activeTab.value = tab;
}
defineExpose({ selectTab });

/** 方向键在 Tab 间循环切换(简单 keyboard navigation);选中跟随焦点,
    让键盘焦点环落在刚切到的页签上而不是留在原来那个 */
function onTablistKeydown(event: KeyboardEvent) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
    return;
  }
  const index = tabs.findIndex((tab) => tab.id === activeTab.value);
  if (index === -1) {
    return;
  }
  const delta = event.key === "ArrowRight" ? 1 : -1,
    next = tabs[(index + delta + tabs.length) % tabs.length];
  event.preventDefault();
  activeTab.value = next.id;
  void nextTick(() => {
    tablistRef.value
      ?.querySelector<HTMLElement>(`[data-setting="settings.resources.tabs.${next.id}"]`)
      ?.focus();
  });
}
</script>

<template>
  <section>
    <h2 class="text-base font-semibold">{{ t("settings.resources.title") }}</h2>
    <p class="mt-1 text-sm text-muted-foreground">
      {{ t("settings.resources.description") }}
    </p>

    <div
      ref="tablistRef"
      role="tablist"
      class="segmented-control mt-5 inline-flex items-center gap-1 rounded-lg border bg-muted/40 p-1"
      @keydown="onTablistKeydown"
    >
      <button
        v-for="tab in tabs"
        :key="tab.id"
        type="button"
        role="tab"
        :data-setting="`settings.resources.tabs.${tab.id}`"
        :aria-selected="activeTab === tab.id"
        :tabindex="activeTab === tab.id ? 0 : -1"
        class="flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors"
        :class="
          activeTab === tab.id
            ? 'bg-background text-foreground shadow-sm'
            : 'text-muted-foreground hover:text-foreground'
        "
        @click="activeTab = tab.id"
      >
        <component :is="tab.icon" class="h-3.5 w-3.5" />
        {{ t(`settings.resources.tabs.${tab.id}`) }}
      </button>
    </div>

    <div role="tabpanel" class="mt-5">
      <KeepAlive>
        <component :is="activeComponent" />
      </KeepAlive>
    </div>
  </section>
</template>
