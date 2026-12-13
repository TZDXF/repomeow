<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { MoreHorizontal } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import ProjectActionsDropdown from "./ProjectActionsDropdown.vue";
import type { Project } from "@/types";

defineProps<{ project: Project }>();
const { t } = useI18n(),
  activated = ref(false);
</script>

<template>
  <!-- 首次操作才创建菜单和三个对话框。关闭菜单后保留实例，供弹窗继续使用及恢复焦点。 -->
  <ProjectActionsDropdown v-if="activated" :project="project" />
  <Button
    v-else
    type="button"
    variant="ghost"
    size="icon"
    class="h-7 w-7"
    aria-haspopup="menu"
    aria-expanded="false"
    :title="t('projects.actions.more')"
    @click.stop="!$event.ctrlKey && (activated = true)"
    @keydown.enter.space.arrow-down.prevent="activated = true"
  >
    <MoreHorizontal class="h-3.5 w-3.5" />
  </Button>
</template>
