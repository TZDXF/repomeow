<script setup lang="ts">
import type { Project } from "@/types";

defineProps<{ tags: Project["tags"]; limit: number }>();
</script>

<template>
  <div
    class="flex min-w-0 items-center gap-1 text-[11px]"
    :title="tags.map((tag) => tag.name).join(', ')"
  >
    <span
      v-for="tag in tags.slice(0, limit)"
      :key="tag.id"
      class="inline-flex min-w-0 max-w-28 items-center gap-1 rounded-md bg-muted px-1.5 py-0.5"
    >
      <span class="size-1.5 shrink-0 rounded-full" :style="{ backgroundColor: tag.color }" />
      <span class="truncate">{{ tag.name }}</span>
    </span>
    <span v-if="tags.length > limit" class="shrink-0 text-muted-foreground"
      >+{{ tags.length - limit }}</span
    >
  </div>
</template>
