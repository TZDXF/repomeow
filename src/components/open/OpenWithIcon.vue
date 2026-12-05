<script setup lang="ts">
import { onMounted, ref } from "vue";
import type { Component } from "vue";
import { getEditorIcons } from "@/lib/open-with";
import type { EditorKind } from "@/types";

// 内置打开方式优先展示本机真实图标(后端从 exe / .app 提取并缓存);
// 自定义方式没有本机程序绑定,始终展示用户选择的 Lucide 图标。
// 后端直接给 data URL:图标缓存位于应用数据目录,asset 协议按 deny 清单屏蔽该目录,
// 走 convertFileSrc 会 403 并静默回退 lucide(即「VSCode 只有文字没有图标」,TZD-184)。
const props = defineProps<{ kind?: EditorKind; icon: Component; iconClass?: string }>(),
  url = ref<string | null>(null),
  broken = ref(false);

onMounted(async () => {
  if (!props.kind) {
    return;
  }
  const icons = await getEditorIcons();
  url.value = icons[props.kind] ?? null;
});
</script>

<template>
  <img
    v-if="url && !broken"
    :src="url"
    :class="iconClass"
    alt=""
    draggable="false"
    @error="broken = true"
  />
  <component :is="icon" v-else :class="iconClass" />
</template>
