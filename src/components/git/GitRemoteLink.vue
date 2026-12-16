<script setup lang="ts">
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import { computed, onBeforeUnmount, onMounted, ref, watch, type Component } from "vue";
import { useI18n } from "vue-i18n";
import { openUrl } from "@tauri-apps/plugin-opener";
import { toast } from "vue-sonner";
import { ChevronDown, Copy, Globe } from "@lucide/vue";
import GithubIcon from "@/components/icons/GithubIcon.vue";
import GiteeIcon from "@/components/icons/GiteeIcon.vue";
import GitlabIcon from "@/components/icons/GitlabIcon.vue";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { cmd, onListen } from "@/lib/tauri";
import { safeLinkHref } from "@/lib/markdown";
import { parseGitRemote, type GitProvider, type GitRemoteInfo } from "@/lib/git-remote";
import { toForwardSlash } from "@/lib/path";
import { copyToClipboard } from "@/lib/utils";
import type { GitProjectChangedPayload, GitRemote, Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{ project: Project }>();

interface RemoteEntry {
  name: string;
  /** .git/config 中的原始地址,复制时不得改成浏览器主页地址。 */
  url: string;
  info: GitRemoteInfo;
}

const remotes = ref<RemoteEntry[]>([]);
let requestGeneration = 0;

async function loadRemotes(path: string) {
  const generation = ++requestGeneration;
  remotes.value = [];
  let list: GitRemote[];
  try {
    list = await cmd<GitRemote[]>("list_git_remotes", { path });
  } catch {
    return;
  }
  if (generation !== requestGeneration || path !== props.project.path) {
    return;
  }
  remotes.value = list.flatMap((remote) => {
    const info = parseGitRemote(remote.url);
    return info ? [{ name: remote.name, url: remote.url, info }] : [];
  });
}

// 进入详情页/切换项目时读取一次 remote 列表(无远端或解析失败则不显示按钮)
watch(
  () => props.project.path,
  (path) => void loadRemotes(path),
  { immediate: true },
);

// remote_admin 写操作仍走统一的 Git 状态事件;只重查同一路径的远端配置,
// 不新增轮询,也不让提交/切换分支等无关事件重复读取 .git/config。
let unlistenGit: (() => void) | undefined,
  disposed = false;
onMounted(async () => {
  const unlisten = await onListen<GitProjectChangedPayload>("git://project-changed", (payload) => {
    if (
      payload.source?.startsWith("remote_") &&
      toForwardSlash(payload.path) === toForwardSlash(props.project.path)
    ) {
      void loadRemotes(props.project.path);
    }
  });
  if (disposed) {
    unlisten();
  } else {
    unlistenGit = unlisten;
  }
});
onBeforeUnmount(() => {
  disposed = true;
  requestGeneration += 1;
  unlistenGit?.();
});

const PROVIDER_ICONS: Record<GitProvider, Component> = {
  github: GithubIcon,
  gitee: GiteeIcon,
  gitlab: GitlabIcon,
  generic: Globe,
};

function providerIcon(provider: GitProvider) {
  return PROVIDER_ICONS[provider];
}

const PROVIDER_NAMES: Record<GitProvider, string> = {
  github: "GitHub",
  gitee: "Gitee",
  gitlab: "GitLab",
  generic: "",
};

function providerName(entry: RemoteEntry): string {
  return PROVIDER_NAMES[entry.info.provider] || entry.name;
}

/** 多个远端时以 origin 优先决定按钮图标,否则取第一个 */
const primary = computed(
  () => remotes.value.find((r) => r.name === "origin") ?? remotes.value[0] ?? null,
);

async function openRemote(entry: RemoteEntry) {
  // remote URL 来自 .git/config(恶意/被篡改的仓库可写任意内容)。parseGitRemote
  // 的输出本应恒为 http(s),这里按与 Markdown 链接一致的白名单兜底,防止解析层
  // 回归时把 javascript:/file: 等协议交给 opener。
  const url = safeLinkHref(entry.info.url);
  if (!url || !/^https?:\/\//i.test(url)) {
    return;
  }
  try {
    await openUrl(url);
  } catch (e) {
    toast.error(String(e));
  }
}
</script>

<template>
  <!-- 单个远端:图标按钮直接打开 -->
  <button
    v-if="remotes.length === 1 && primary"
    type="button"
    class="flex items-center rounded p-0.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
    :title="t('git.openRemote', { name: providerName(primary) })"
    @click="openRemote(primary)"
  >
    <component :is="providerIcon(primary.info.provider)" class="h-3.5 w-3.5" />
  </button>

  <!-- 多个远端:下拉列出每个远端供打开或复制原始 Git 地址 -->
  <DropdownMenu v-else-if="remotes.length > 1 && primary">
    <DropdownMenuTrigger as-child>
      <button
        type="button"
        class="flex items-center gap-0.5 rounded p-0.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
        :title="t('git.openRemote', { name: remotes.map((r) => r.name).join(', ') })"
      >
        <component :is="providerIcon(primary.info.provider)" class="h-3.5 w-3.5" />
        <ChevronDown class="h-3 w-3 opacity-60" />
      </button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="start" class="w-80">
      <DropdownMenuItem
        v-for="r in remotes"
        :key="r.name"
        class="gap-1 p-1 text-xs"
        :title="r.info.url"
        @click="openRemote(r)"
      >
        <component
          :is="providerIcon(r.info.provider)"
          class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
        />
        <span class="shrink-0 font-medium">{{ r.name }}</span>
        <span class="min-w-0 flex-1 truncate text-muted-foreground">{{ r.info.url }}</span>
        <Button
          variant="ghost"
          size="icon-xs"
          :title="t('git.remoteAdmin.copy')"
          :aria-label="t('git.remoteAdmin.copyRemote', { name: r.name })"
          @click.stop="copyToClipboard(r.url)"
        >
          <Copy class="h-3.5 w-3.5" />
        </Button>
      </DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>
</template>
