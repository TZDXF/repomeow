<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { RefreshCw } from "@lucide/vue";
import GitFileActions from "@/components/git/GitFileActions.vue";
import { Button } from "@/components/ui/button";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { groupGitChanges, type GitFileState, type GitLayer } from "@/lib/git-file-state";
import { statusClass } from "@/lib/git-status";
import { baseName } from "@/lib/path";

const props = defineProps<{
    root: string;
    files: GitFileState[];
    selected: string | null;
    layer: GitLayer | null;
    loading: boolean;
    error: string;
  }>(),
  emit = defineEmits<{
    select: [path: string, layer: GitLayer | null];
    refresh: [];
    changed: [];
  }>(),
  { t } = useI18n(),
  groups = computed(() => groupGitChanges(props.files));
</script>
<template>
  <div class="flex items-center justify-between border-b px-3 py-1 text-xs">
    <span>{{ t("gitFiles.count", { count: files.length }) }}</span>
    <Button
      variant="ghost"
      size="icon"
      class="size-6"
      :disabled="loading"
      :title="t('git.graph.refresh')"
      @click="emit('refresh')"
      ><RefreshCw class="size-3.5" :class="{ 'animate-spin': loading }"
    /></Button>
  </div>
  <ScrollArea class="min-h-0 flex-1">
    <p v-if="error" class="p-3 text-xs break-all text-destructive">{{ error }}</p>
    <p v-else-if="!files.length" class="p-4 text-xs text-muted-foreground">
      {{ t(loading ? "common.loading" : "gitFiles.clean") }}
    </p>
    <template v-for="(items, group) in groups" :key="group">
      <section v-if="items.length" class="pb-1">
        <h4 class="flex items-center justify-between bg-muted/50 px-3 py-1 text-xs font-medium">
          {{ t(`gitFiles.${group}`) }} · {{ items.length
          }}<GitFileActions
            v-if="items[0] && group !== 'conflicted'"
            :root="root"
            :file="items[0]"
            :batch="items"
            :group="group"
            @changed="emit('changed')"
          />
        </h4>
        <button
          v-for="file in items"
          :key="file.path"
          class="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs hover:bg-accent"
          :class="{
            'bg-accent': selected === file.path && (layer === 'index') === (group === 'index'),
          }"
          :title="file.path"
          @click="
            emit(
              'select',
              file.path,
              file.conflicted ? null : group === 'index' ? 'index' : 'worktree',
            )
          "
        >
          <span
            class="w-3 shrink-0 font-mono font-semibold"
            :class="
              statusClass(
                file.conflicted ? 'D' : ((group === 'index' ? file.index : file.worktree) ?? ''),
              )
            "
            >{{ file.conflicted ? "!" : group === "index" ? file.index : file.worktree }}</span
          >
          <span class="truncate">{{ baseName(file.path) }}</span>
          <span class="min-w-0 flex-1 truncate text-muted-foreground" dir="rtl">{{
            file.path.slice(0, file.path.lastIndexOf("/") + 1)
          }}</span>
        </button>
      </section>
    </template>
  </ScrollArea>
</template>
