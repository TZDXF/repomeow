<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Search } from "@lucide/vue";
import { DropdownMenuCheckboxItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import type { Tag } from "@/types";

const { t } = useI18n(),
  props = defineProps<{ tags: Tag[]; checkedIds: number[] }>(),
  emit = defineEmits<{ toggle: [tagId: number] }>(),
  keyword = ref(""),
  searchInput = ref<InstanceType<typeof Input> | null>(null),
  filtered = computed(() => {
    const kw = keyword.value.trim().toLowerCase();
    if (!kw) {
      return props.tags;
    }
    return props.tags.filter((t) => t.name.toLowerCase().includes(kw));
  });

// 阻止字符键冒泡触发菜单的 type-ahead,Escape 保留给菜单关闭
function onSearchKeydown(e: KeyboardEvent) {
  if (e.key !== "Escape") {
    e.stopPropagation();
  }
}

onMounted(() => {
  // Input 未 defineExpose,经 $el 取实际 input 元素
  nextTick(() => (searchInput.value?.$el as HTMLInputElement | undefined)?.focus());
});
</script>

<template>
  <div class="px-1 pb-1">
    <div class="relative">
      <Search class="absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
      <Input
        ref="searchInput"
        v-model="keyword"
        :placeholder="t('tags.checkList.searchPlaceholder')"
        class="h-7 rounded-md pl-7 pr-2 text-xs md:text-xs"
        @keydown="onSearchKeydown"
      />
    </div>
  </div>
  <ScrollArea class="max-h-56">
    <DropdownMenuCheckboxItem
      v-for="tag in filtered"
      :key="tag.id"
      :model-value="checkedIds.includes(tag.id)"
      class="py-1.5 pr-9 text-xs"
      :title="tag.name"
      @update:model-value="emit('toggle', tag.id)"
      @select.prevent
    >
      <span class="h-2.5 w-2.5 shrink-0 rounded-full" :style="{ backgroundColor: tag.color }" />
      <span class="min-w-0 flex-1 break-words leading-5">{{ tag.name }}</span>
    </DropdownMenuCheckboxItem>
    <p v-if="!tags.length" class="px-2 py-1.5 text-xs text-muted-foreground">
      {{ t("tags.checkList.empty") }}
    </p>
    <p v-else-if="!filtered.length" class="px-2 py-1.5 text-xs text-muted-foreground">
      {{ t("tags.checkList.noMatch") }}
    </p>
  </ScrollArea>
</template>
