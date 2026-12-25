<script setup lang="ts">
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Check, ChevronDown, FolderGit2, GitBranch, Loader2 } from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { displayRelativeTo } from "@/lib/path";
import type { GitWorktree, Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{ project: Project; worktrees: GitWorktree[]; loading: boolean }>(),
  path = defineModel<string | null>("path", { required: true }),
  emit = defineEmits<{ refresh: [] }>(),
  mainWorktree = computed(() => props.worktrees.find((w) => w.is_main)),
  /** 主工作区之外的 linked worktree */
  linkedWorktrees = computed(() => props.worktrees.filter((w) => !w.is_main)),
  /** 触发按钮显示名:仅选中 linked worktree 时展示其分支名/短 hash,主工作区只显示图标 */
  currentLabel = computed(() => {
    const w = props.worktrees.find((x) => x.path === path.value);
    // 列表尚未加载到时先用通用文案兜底(加载完成会校验并可能回退主工作区)
    if (!w) {
      return t("git.worktree.workspace");
    }
    return w.branch ?? w.head.slice(0, 7);
  });

/** 相对主工作区根的路径展示,与 WorktreePanel 的 displayPath 一致 */
function displayPath(w: GitWorktree) {
  return displayRelativeTo(mainWorktree.value?.path ?? "", w.path);
}

function select(target: string | null) {
  if (target !== path.value) {
    path.value = target;
  }
}
</script>

<template>
  <DropdownMenu
    v-if="path || linkedWorktrees.length"
    @update:open="(open) => open && emit('refresh')"
  >
    <DropdownMenuTrigger as-child>
      <Button variant="outline" size="xs" :title="t('git.worktree.switchWorkspace')">
        <FolderGit2 class="h-3.5 w-3.5" />
        <span v-if="path" class="max-w-48 truncate">{{ currentLabel }}</span>
        <ChevronDown class="h-3 w-3 opacity-60" />
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="start" class="w-64">
      <DropdownMenuLabel class="text-xs">{{ t("git.worktree.workspace") }}</DropdownMenuLabel>
      <DropdownMenuItem v-if="loading" disabled class="gap-2 text-xs">
        <Loader2 class="h-3.5 w-3.5 animate-spin" />
        {{ t("common.loading") }}
      </DropdownMenuItem>
      <template v-else>
        <!-- 主工作区 -->
        <DropdownMenuItem class="gap-2 text-xs" @click="select(null)">
          <Check v-if="!path" class="h-3.5 w-3.5 shrink-0 text-primary" />
          <span v-else class="h-3.5 w-3.5 shrink-0" />
          <GitBranch class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          <span class="truncate">
            {{ mainWorktree?.branch ?? project.git?.branch ?? t("git.worktree.main") }}
          </span>
          <Badge variant="secondary" class="ml-auto shrink-0 text-[10px]">
            {{ t("git.worktree.main") }}
          </Badge>
        </DropdownMenuItem>
        <!-- 各 linked worktree -->
        <DropdownMenuItem
          v-for="w in linkedWorktrees"
          :key="w.path"
          class="gap-2 text-xs"
          @click="select(w.path)"
        >
          <Check v-if="path === w.path" class="h-3.5 w-3.5 shrink-0 text-primary" />
          <span v-else class="h-3.5 w-3.5 shrink-0" />
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-1.5">
              <span class="truncate">{{ w.branch ?? w.head.slice(0, 7) }}</span>
              <Badge v-if="w.detached" variant="outline" class="shrink-0 text-[10px]">
                {{ t("git.worktree.detached") }}
              </Badge>
            </div>
            <p class="truncate font-mono text-[11px] text-muted-foreground" :title="w.path">
              {{ displayPath(w) }}
            </p>
          </div>
        </DropdownMenuItem>
      </template>
    </DropdownMenuContent>
  </DropdownMenu>
</template>
