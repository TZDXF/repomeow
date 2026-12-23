<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  CircleCheck,
  CircleDashed,
  Copy,
  FolderGit2,
  Info,
  LoaderCircle,
  RefreshCw,
  TriangleAlert,
} from "@lucide/vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { copyToClipboard } from "@/lib/utils";
import { displayRelativeTo } from "@/lib/path";
import type { NativeGitHookEntry, NativeGitHooksInfo } from "@/types";

const props = withDefaults(
    defineProps<{
      info: NativeGitHooksInfo | null;
      loading?: boolean;
      error?: string;
    }>(),
    { loading: false, error: "" },
  ),
  emit = defineEmits<{ refresh: [] }>(),
  { t } = useI18n();

const existingCount = computed(() => props.info?.hooks.filter((item) => item.exists).length ?? 0);

async function copyPath(value: string) {
  try {
    await copyToClipboard(value);
    toast.success(t("hooks.native.copiedPath"));
  } catch {
    toast.error(t("hooks.copyFailed"));
  }
}

function relativePath(item: NativeGitHookEntry): string {
  if (!props.info?.hooks_dir) {
    return item.path;
  }
  return displayRelativeTo(props.info.hooks_dir, item.path) || item.path;
}
</script>

<template>
  <Card class="h-full min-h-0 gap-0 overflow-hidden py-0">
    <CardHeader class="shrink-0 px-4 py-3">
      <div class="flex items-center gap-3">
        <div
          class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary"
        >
          <FolderGit2 class="size-4.5" />
        </div>
        <div class="min-w-0 flex-1 space-y-0.5">
          <div class="flex flex-wrap items-center gap-2">
            <CardTitle class="text-base font-semibold">{{ t("hooks.gitHookEntry") }}</CardTitle>
            <Badge variant="secondary" class="text-[10px] font-normal">
              {{ t("hooks.native.readOnly") }}
            </Badge>
          </div>
          <p class="truncate text-xs text-muted-foreground" :title="t('hooks.native.description')">
            {{ t("hooks.native.description") }}
          </p>
        </div>
        <Button
          variant="outline"
          size="sm"
          :disabled="loading"
          :title="t('hooks.refresh')"
          :aria-label="t('hooks.refresh')"
          @click="emit('refresh')"
        >
          <LoaderCircle v-if="loading" class="size-3.5 animate-spin" />
          <RefreshCw v-else class="size-3.5" />
          {{ t("hooks.refresh") }}
        </Button>
      </div>
    </CardHeader>

    <CardContent class="flex min-h-0 flex-1 flex-col px-4 pb-4 pt-0">
      <ScrollArea class="min-h-0 flex-1">
        <div class="space-y-4 pr-2">
          <p
            v-if="error"
            class="rounded-md border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs text-destructive"
          >
            {{ error }}
          </p>

          <p v-if="!info && loading" class="py-8 text-center text-xs text-muted-foreground">
            {{ t("hooks.loading") }}
          </p>

          <template v-if="info">
            <p
              v-if="!info.hooks_dir"
              class="rounded-md border border-dashed px-3 py-2.5 text-xs text-muted-foreground"
            >
              {{ t("hooks.native.notGitRepo") }}
            </p>

            <!-- 概览指标卡 -->
            <div class="grid gap-2.5 sm:grid-cols-3">
              <div class="rounded-lg border bg-muted/20 px-3 py-2.5">
                <div class="text-[11px] text-muted-foreground">
                  {{ t("hooks.native.configured") }}
                </div>
                <div class="mt-1 text-lg font-semibold">
                  {{ existingCount
                  }}<span class="ml-1 text-xs font-normal text-muted-foreground"
                    >/ {{ info.hooks.length }}</span
                  >
                </div>
              </div>
              <div class="min-w-0 rounded-lg border bg-muted/20 px-3 py-2.5">
                <div class="text-[11px] text-muted-foreground">
                  {{ t("hooks.native.hooksDir") }}
                </div>
                <div class="mt-1 flex items-center gap-1.5">
                  <code class="min-w-0 flex-1 truncate font-mono text-xs" :title="info.hooks_dir">
                    {{ info.hooks_dir || "—" }}
                  </code>
                  <Button
                    v-if="info.hooks_dir"
                    variant="ghost"
                    size="icon-xs"
                    :title="t('hooks.native.copyPath')"
                    :aria-label="t('hooks.native.copyPath')"
                    @click="copyPath(info.hooks_dir)"
                  >
                    <Copy class="size-3" />
                  </Button>
                </div>
              </div>
              <div class="min-w-0 rounded-lg border bg-muted/20 px-3 py-2.5">
                <div class="font-mono text-[11px] text-muted-foreground">core.hooksPath</div>
                <div
                  class="mt-1 truncate font-mono text-xs"
                  :title="info.core_hooks_path || undefined"
                >
                  {{ info.core_hooks_path || t("hooks.native.defaultHooksPath") }}
                </div>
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

            <!-- 14 个常见 Git Hook 状态网格：存在的与未配置的都能直接分辨 -->
            <section class="space-y-2">
              <div class="flex items-center gap-2">
                <h3 class="text-xs font-semibold">{{ t("hooks.native.overviewTitle") }}</h3>
                <span class="text-[11px] text-muted-foreground">{{ info.hooks.length }}</span>
              </div>
              <div class="grid grid-cols-[repeat(auto-fill,minmax(min(100%,12rem),1fr))] gap-2.5">
                <div
                  v-for="item in info.hooks"
                  :key="item.name"
                  class="flex min-w-0 flex-col gap-1.5 rounded-lg border p-2.5 transition-colors"
                  :class="
                    item.exists
                      ? 'border-emerald-500/25 bg-emerald-500/[0.04]'
                      : 'border-dashed bg-muted/10'
                  "
                >
                  <div class="flex items-center gap-1.5">
                    <CircleCheck v-if="item.exists" class="size-3.5 shrink-0 text-emerald-600" />
                    <CircleDashed v-else class="size-3.5 shrink-0 text-muted-foreground/60" />
                    <code class="min-w-0 flex-1 truncate text-xs font-semibold" :title="item.name">
                      {{ item.name }}
                    </code>
                  </div>
                  <div class="flex flex-wrap items-center gap-1">
                    <Badge
                      v-if="item.exists"
                      variant="outline"
                      class="border-emerald-500/30 text-[10px] font-normal text-emerald-700 dark:text-emerald-400"
                    >
                      {{ t("hooks.native.configured") }}
                    </Badge>
                    <Badge
                      v-else
                      variant="secondary"
                      class="text-[10px] font-normal text-muted-foreground"
                    >
                      {{ t("hooks.native.notConfigured") }}
                    </Badge>
                    <Badge
                      v-if="item.exists"
                      variant="outline"
                      class="text-[10px] font-normal"
                      :class="
                        item.executable
                          ? 'text-muted-foreground'
                          : 'border-amber-500/40 text-amber-700 dark:text-amber-400'
                      "
                    >
                      {{
                        item.executable
                          ? t("hooks.native.executable")
                          : t("hooks.native.notExecutable")
                      }}
                    </Badge>
                  </div>
                  <div
                    class="truncate font-mono text-[10px] text-muted-foreground"
                    :title="item.path"
                  >
                    {{ relativePath(item) }}
                  </div>
                </div>
              </div>
            </section>

            <div
              class="flex items-start gap-2 rounded-md bg-muted/30 px-3 py-2 text-[11px] leading-relaxed text-muted-foreground"
            >
              <Info class="mt-0.5 size-3.5 shrink-0" />
              <p>{{ t("hooks.native.distinctHint") }}</p>
            </div>
          </template>
        </div>
      </ScrollArea>
    </CardContent>
  </Card>
</template>
