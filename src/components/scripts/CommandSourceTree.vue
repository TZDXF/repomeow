<script setup lang="ts">
import { ref, type Component } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronRight, Container, Leaf, Package, TerminalSquare } from "@lucide/vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import type { CommandSourceSection, CommandSourceSectionKey } from "@/lib/command-source-tree";

const props = withDefaults(
    defineProps<{
      sections: CommandSourceSection[];
      loading?: boolean;
      emptyText: string;
      fillHeight?: boolean;
      /** 搜索时强制展开所有匹配分支。 */
      forceOpen?: boolean;
    }>(),
    { loading: false, fillHeight: false, forceOpen: false },
  ),
  { t } = useI18n(),
  openStates = ref<Record<string, boolean>>({});

const SECTION_ICONS: Record<CommandSourceSectionKey, Component> = {
  custom: TerminalSquare,
  package: Package,
  compose: Container,
  java: Leaf,
};

function isOpen(key: string): boolean {
  return props.forceOpen || (openStates.value[key] ?? true);
}

function setOpen(key: string, value: boolean) {
  openStates.value = { ...openStates.value, [key]: value };
}
</script>

<template>
  <ScrollArea :class="fillHeight ? 'min-h-0 flex-1' : 'h-[26rem]'">
    <div class="flex flex-col gap-1 pr-1">
      <p v-if="loading" class="px-2 py-1 text-sm text-muted-foreground">
        {{ t("common.loading") }}
      </p>
      <p v-else-if="!sections.length" class="px-2 py-1 text-sm text-muted-foreground">
        {{ emptyText }}
      </p>
      <!-- 来源分组:自定义命令 / 包脚本 / Docker Compose / Spring Boot,均可折叠 -->
      <Collapsible
        v-for="section in sections"
        :key="section.key"
        v-slot="{ open: sectionOpen }"
        :open="isOpen(section.key)"
        @update:open="setOpen(section.key, $event)"
      >
        <CollapsibleTrigger
          class="flex min-h-9 w-full items-center gap-2 rounded-md px-2 py-1 text-left hover:bg-accent"
        >
          <ChevronRight
            class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
            :class="{ 'rotate-90': sectionOpen }"
          />
          <component :is="SECTION_ICONS[section.key]" class="h-4 w-4 shrink-0" />
          <span class="min-w-0 flex-1 truncate text-sm font-medium">{{ section.title }}</span>
          <span class="shrink-0 text-xs text-muted-foreground">{{ section.count }}</span>
        </CollapsibleTrigger>
        <CollapsibleContent>
          <Collapsible
            v-for="group in section.groups"
            :key="group.key"
            :open="group.collapsible ? isOpen(group.key) : true"
            @update:open="group.collapsible && setOpen(group.key, $event)"
          >
            <div
              v-if="group.title"
              class="flex min-h-8 items-center gap-2 rounded-md px-2 py-1 hover:bg-accent"
            >
              <CollapsibleTrigger
                v-if="group.collapsible"
                class="flex min-w-0 flex-1 items-center gap-2 text-left"
              >
                <ChevronRight
                  class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
                  :class="{ 'rotate-90': isOpen(group.key) }"
                />
                <component :is="group.icon" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                <span class="min-w-0 flex-1 truncate font-mono text-xs" :title="group.title">
                  {{ group.title }}
                </span>
              </CollapsibleTrigger>
              <template v-else>
                <component :is="group.icon" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                <span class="min-w-0 flex-1 truncate font-mono text-xs" :title="group.title">
                  {{ group.title }}
                </span>
              </template>
              <slot name="group-action" :group="group" />
            </div>

            <CollapsibleContent v-if="group.collapsible">
              <div class="pl-6">
                <slot name="group-rows" :group="group">
                  <div class="flex flex-col">
                    <div
                      v-for="row in group.rows"
                      :key="row.id"
                      class="flex min-h-9 items-center gap-2 rounded-md px-2 py-1 hover:bg-accent"
                    >
                      <span class="min-w-0 flex-1">
                        <span class="block truncate text-sm">{{ row.label }}</span>
                        <span
                          class="block truncate font-mono text-xs text-muted-foreground"
                          :title="row.command"
                        >
                          {{ row.command }}
                        </span>
                      </span>
                      <span
                        v-if="row.hint"
                        class="max-w-32 shrink-0 truncate text-xs text-muted-foreground"
                        :title="row.hint"
                      >
                        {{ row.hint }}
                      </span>
                      <slot name="row-action" :row="row" />
                    </div>
                  </div>
                </slot>
              </div>
            </CollapsibleContent>
            <div v-else :class="{ 'pl-6': group.title }">
              <slot name="group-rows" :group="group">
                <div class="flex flex-col">
                  <div
                    v-for="row in group.rows"
                    :key="row.id"
                    class="flex min-h-9 items-center gap-2 rounded-md px-2 py-1 hover:bg-accent"
                  >
                    <span class="min-w-0 flex-1">
                      <span class="block truncate text-sm">{{ row.label }}</span>
                      <span
                        class="block truncate font-mono text-xs text-muted-foreground"
                        :title="row.command"
                      >
                        {{ row.command }}
                      </span>
                    </span>
                    <span
                      v-if="row.hint"
                      class="max-w-32 shrink-0 truncate text-xs text-muted-foreground"
                      :title="row.hint"
                    >
                      {{ row.hint }}
                    </span>
                    <slot name="row-action" :row="row" />
                  </div>
                </div>
              </slot>
            </div>
          </Collapsible>
        </CollapsibleContent>
      </Collapsible>
    </div>
  </ScrollArea>
</template>
