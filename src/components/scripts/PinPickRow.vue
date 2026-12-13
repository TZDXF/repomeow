<script setup lang="ts">
import PinStar from "@/components/scripts/PinStar.vue";

/** 完整命令列表里的一行:名称 + 实际执行命令 + 补充说明,行尾星标加入/移出简化视图 */
defineProps<{ label: string; command: string; hint?: string; pinned: boolean }>();
defineEmits<{ toggle: [] }>();
</script>

<template>
  <div class="flex min-h-9 items-center gap-2 rounded-md px-2 py-1 hover:bg-accent">
    <span class="min-w-0 flex-1">
      <span class="block truncate text-sm">{{ label }}</span>
      <span class="block truncate font-mono text-xs text-muted-foreground" :title="command">{{
        command
      }}</span>
    </span>
    <span
      v-if="hint"
      class="max-w-32 shrink-0 truncate text-xs text-muted-foreground"
      :title="hint"
      >{{ hint }}</span
    >
    <PinStar :pinned="pinned" @toggle="$emit('toggle')" />
  </div>
</template>
