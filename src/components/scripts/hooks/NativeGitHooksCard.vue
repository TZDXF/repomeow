<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { CircleCheck, FolderGit2, LoaderCircle, RefreshCw } from "@lucide/vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import type { NativeGitHooksInfo } from "@/types";

const props = defineProps<{
  info: NativeGitHooksInfo | null;
  loading?: boolean;
  error?: string;
}>();

const emit = defineEmits<{ refresh: [] }>();
const { t } = useI18n();

const configuredHooks = computed(() => props.info?.hooks.filter((item) => item.exists) ?? []);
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
          <p class="text-xs text-muted-foreground">{{ t("hooks.native.description") }}</p>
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

            <template v-else>
              <p
                v-if="info.core_hooks_path"
                class="rounded-md bg-muted/30 px-3 py-2 font-mono text-xs text-muted-foreground"
              >
                core.hooksPath: {{ info.core_hooks_path }}
              </p>

              <section class="space-y-2.5">
                <h3 class="text-xs font-semibold">
                  {{ t("hooks.native.overviewTitle") }}（{{ configuredHooks.length }}）
                </h3>
                <p v-if="!configuredHooks.length" class="text-xs text-muted-foreground">
                  {{ t("hooks.native.empty") }}
                </p>
                <div
                  v-else
                  class="grid grid-cols-[repeat(auto-fill,minmax(min(100%,12rem),1fr))] gap-2.5"
                >
                  <div
                    v-for="item in configuredHooks"
                    :key="item.name"
                    class="flex min-w-0 items-center gap-1.5 rounded-lg border border-emerald-500/25 bg-emerald-500/[0.04] px-3 py-2.5"
                  >
                    <CircleCheck class="size-3.5 shrink-0 text-emerald-600" />
                    <code class="min-w-0 flex-1 truncate text-xs font-semibold" :title="item.path">
                      {{ item.name }}
                    </code>
                    <Badge
                      v-if="!item.executable"
                      variant="outline"
                      class="border-amber-500/40 text-[10px] font-normal text-amber-700 dark:text-amber-400"
                    >
                      {{ t("hooks.native.notExecutable") }}
                    </Badge>
                  </div>
                </div>
              </section>
            </template>
          </template>
        </div>
      </ScrollArea>
    </CardContent>
  </Card>
</template>
