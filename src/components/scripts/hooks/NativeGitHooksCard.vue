<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { ChevronDown, Copy, FolderGit2, LoaderCircle, RefreshCw, TriangleAlert } from "@lucide/vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { copyToClipboard } from "@/lib/utils";
import { displayRelativeTo } from "@/lib/path";
import { cmd } from "@/lib/tauri";
import type { NativeGitHooksInfo } from "@/types";

const props = withDefaults(defineProps<{ path: string; defaultOpen?: boolean }>(), {
  defaultOpen: false,
});
const { t } = useI18n();

const open = ref(props.defaultOpen),
  loading = ref(false),
  info = ref<NativeGitHooksInfo | null>(null),
  loadError = ref("");

const existingHooks = computed(() => (info.value?.hooks ?? []).filter((item) => item.exists));

async function load() {
  if (!props.path) {
    return;
  }
  loading.value = true;
  loadError.value = "";
  try {
    info.value = await cmd<NativeGitHooksInfo>("get_native_git_hooks", { path: props.path });
  } catch (e) {
    loadError.value = String(e);
  } finally {
    loading.value = false;
  }
}

watch(
  () => props.path,
  () => void load(),
);
onMounted(() => void load());

async function copyPath(value: string) {
  try {
    await copyToClipboard(value);
    toast.success(t("hooks.native.copiedPath"));
  } catch {
    toast.error(t("hooks.copyFailed"));
  }
}
</script>

<template>
  <Card class="gap-0 py-0">
    <CardHeader class="px-4 py-3">
      <div class="flex items-center gap-2">
        <button
          type="button"
          class="flex min-w-0 flex-1 items-center gap-2 text-left"
          :aria-expanded="open"
          @click="open = !open"
        >
          <FolderGit2 class="size-4 shrink-0 text-muted-foreground" />
          <CardTitle class="text-sm font-medium">{{ t("hooks.native.title") }}</CardTitle>
          <Badge variant="secondary" class="text-[10px] font-normal">
            {{ t("hooks.native.count", { count: existingHooks.length }) }}
          </Badge>
          <ChevronDown
            class="ml-auto size-4 text-muted-foreground transition-transform"
            :class="open ? 'rotate-180' : ''"
          />
        </button>
        <Button
          variant="ghost"
          size="icon-sm"
          :disabled="loading"
          :title="t('hooks.refresh')"
          :aria-label="t('hooks.refresh')"
          @click.stop="load"
        >
          <LoaderCircle v-if="loading" class="size-3.5 animate-spin" />
          <RefreshCw v-else class="size-3.5" />
        </Button>
      </div>
    </CardHeader>

    <CardContent v-if="open" class="space-y-3 px-4 pb-4 pt-0">
      <p class="text-xs text-muted-foreground">{{ t("hooks.native.description") }}</p>
      <p
        v-if="loadError"
        class="rounded-md border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs text-destructive"
      >
        {{ loadError }}
      </p>
      <template v-if="info">
        <div class="space-y-1 text-xs">
          <div class="text-muted-foreground">{{ t("hooks.native.hooksDir") }}</div>
          <div class="flex items-center gap-1.5 rounded-md bg-muted/50 px-2.5 py-1.5">
            <code class="min-w-0 flex-1 truncate font-mono text-[11px]" :title="info.hooks_dir">{{
              info.hooks_dir
            }}</code>
            <Button variant="ghost" size="icon-sm" @click="copyPath(info.hooks_dir)">
              <Copy class="size-3" />
            </Button>
          </div>
        </div>

        <div
          v-if="info.core_hooks_path"
          class="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-800 dark:text-amber-300"
        >
          <TriangleAlert class="mt-0.5 size-3.5 shrink-0" />
          <div class="min-w-0 space-y-1">
            <div class="font-medium">core.hooksPath: {{ info.core_hooks_path }}</div>
            <p class="text-[11px]">{{ t("hooks.native.coreHooksPathHint") }}</p>
          </div>
        </div>

        <div v-if="existingHooks.length" class="space-y-1.5">
          <div
            v-for="item in existingHooks"
            :key="item.name"
            class="flex flex-wrap items-center gap-2 rounded-md border px-3 py-2 text-xs"
          >
            <code class="font-mono font-medium">{{ item.name }}</code>
            <Badge variant="outline" class="text-[10px] font-normal">
              {{ item.executable ? t("hooks.native.executable") : t("hooks.native.notExecutable") }}
            </Badge>
            <span
              class="ml-auto max-w-full truncate font-mono text-[11px] text-muted-foreground"
              :title="item.path"
            >
              {{ displayRelativeTo(info.hooks_dir, item.path) || item.path }}
            </span>
          </div>
        </div>
        <p
          v-else
          class="rounded-md border border-dashed px-3 py-4 text-center text-xs text-muted-foreground"
        >
          {{ t("hooks.native.empty") }}
        </p>
        <ScrollArea class="max-h-24">
          <p class="text-[11px] leading-relaxed text-muted-foreground">
            {{ t("hooks.native.distinctHint") }}
          </p>
        </ScrollArea>
      </template>
    </CardContent>
  </Card>
</template>
