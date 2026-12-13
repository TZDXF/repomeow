<script setup lang="ts">
import { Star } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";

/** 命令行尾的「常用」星标:点一下即加入/移出简化视图 */
defineProps<{ pinned: boolean }>();
defineEmits<{ toggle: [] }>();

const { t } = useI18n();
</script>

<template>
  <Button
    variant="ghost"
    size="icon"
    class="size-7 shrink-0"
    :class="pinned ? 'text-yellow-500' : 'text-muted-foreground'"
    :title="t(pinned ? 'pins.unmark' : 'pins.mark')"
    @click="$emit('toggle')"
  >
    <Star class="size-3.5" :class="{ 'fill-yellow-400': pinned }" />
  </Button>
</template>
