<script setup lang="ts">
import { onCliDataChanged } from "@/lib/cli-sync";
import { DropdownMenuContent, PopoverContent } from "@/components/common/project-floating-content";
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, nextTick, ref, watch, type Component } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { open } from "@tauri-apps/plugin-dialog";
import { toast } from "vue-sonner";
import {
  Check,
  ChevronDown,
  FolderOpen,
  FolderGit2,
  KeyRound,
  Loader2,
  RefreshCw,
} from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { Popover, PopoverTrigger } from "@/components/ui/popover";
import ScrollArea from "@/components/common/ScrollArea.vue";
import {
  listAccountRepos,
  listGitAccounts,
  listProjectRemoteUrls,
  normalizeRemoteUrl,
  type GitAccount,
  type RemoteRepo,
} from "@/lib/accounts";
import {
  GH_CLI_ACCOUNT_ID,
  ghCliAccountFromStatus,
  ghStatusDetail,
  ghStatusHint,
  ghStatusStaleInfo,
} from "@/lib/gh-cli";
import { formatIsoDate, formatLocalDateTime } from "@/lib/format";
import GlabStatus from "@/components/common/GlabStatus.vue";
import { useGlabCliStore } from "@/stores/glab-cli";
import { useGhCliStore } from "@/stores/gh-cli";
import { useProjectsStore } from "@/stores/projects";
import { useSettingsStore } from "@/stores/settings";
import { baseName, cleanPath, joinPath, splitDirName } from "@/lib/path";

type AddMode = "local" | "clone" | "account";

/** 顶部三个添加方式的页签数据:顺序即方向键的遍历顺序,id 同时用作页签/面板的 DOM id 后缀 */
const MODES: readonly { id: AddMode; icon: Component; labelKey: string }[] = [
  { id: "local", icon: FolderOpen, labelKey: "projects.add.modeLocal" },
  { id: "clone", icon: FolderGit2, labelKey: "projects.add.modeClone" },
  { id: "account", icon: KeyRound, labelKey: "projects.add.modeAccount" },
];

const { t } = useI18n(),
  store = useProjectsStore(),
  settingsStore = useSettingsStore(),
  // gh 状态与「设置 → 账号绑定」共用同一份 store:重新打开弹窗不重复探测,
  // 超时/失败时沿用上次成功结果,加载期不渲染「尚未探测」这类误导态
  ghStore = useGhCliStore(),
  glabStore = useGlabCliStore(),
  router = useRouter(),
  // 上一次添加项目用的存放位置,存 localStorage,作为下次的默认值
  LAST_LOCATION_KEY = "repomeow:last-add-location";

function loadLastLocation(): string {
  return localStorage.getItem(LAST_LOCATION_KEY) ?? "";
}

function saveLastLocation(dir: string) {
  if (dir) {
    localStorage.setItem(LAST_LOCATION_KEY, dir);
  }
}

/** 取路径的父目录(本地目录模式下项目路径本身即选中文件夹,记录其父目录作为存放位置) */
function parentPathOf(p: string): string {
  const { parent } = splitDirName(cleanPath(p));
  // splitDirName 对无父目录的输入返回根分隔符本身,这里按「无父目录」处理
  return parent === "\\" || parent === "/" ? "" : parent;
}

function probedAtLabel(ms: number): string {
  return ms > 0 ? formatLocalDateTime(Math.floor(ms / 1000)) : "";
}

const visible = ref(false),
  mode = ref<AddMode>("local"),
  // 本地目录模式
  path = ref(""),
  name = ref(""),
  submitting = ref(false),
  // 克隆仓库模式
  url = ref(""),
  parentDir = ref(""),
  dirName = ref(""),
  cloneName = ref(""),
  dirNameTouched = ref(false),
  cloneNameTouched = ref(false),
  cloning = ref(false),
  shallowClone = ref(false),
  cancelling = ref(false);
let cloneJobId = "",
  // 从「账号仓库」入口克隆时记录账号,后端用其 token 克隆;手动切模式时清空
  cloneAccountId: number | undefined;
// 从「账号仓库」入口克隆时带入的远程仓库简介,作为项目描述;手动切模式时清空
const cloneDescription = ref(""),
  // 账号仓库模式
  savedAccounts = ref<GitAccount[]>([]),
  accounts = computed(() => {
    const list = [...savedAccounts.value];
    const ghAccount = settingsStore.enableGhCli
      ? ghCliAccountFromStatus(ghStore.status, GH_CLI_ACCOUNT_ID)
      : null;
    if (ghAccount) {
      list.push(ghAccount);
    }
    if (settingsStore.enableGlabCli) {
      list.push(...glabStore.accounts);
    }
    return list;
  }),
  accountsLoading = ref(false),
  accountsLoaded = ref(false),
  selectedAccountId = ref<number | null>(null),
  repos = ref<RemoteRepo[]>([]),
  reposLoading = ref(false),
  reposError = ref(""),
  // gh 探测状态:未安装 / 未登录 / 调用失败 / 探测超时各有独立提示,不再只显示空列表
  ghHint = computed(() => ghStatusHint(ghStore.status)),
  ghDetail = computed(() => ghStatusDetail(ghStore.status)),
  ghStale = computed(() => ghStatusStaleInfo(ghStore.status)),
  repoSearch = ref(""),
  selectedOwner = ref(""),
  ownerPickerOpen = ref(false),
  ownerSearch = ref(""),
  ownerSearchInput = ref<{ $el: HTMLInputElement } | null>(null),
  addedRemotes = ref<Set<string>>(new Set()),
  /** 当前账号下仓库涉及的组织/用户(去重,按名称排序) */
  ownerOptions = computed(() => {
    const owners = new Set(repos.value.map((r) => r.owner).filter(Boolean));
    return [...owners].sort((a, b) => a.localeCompare(b));
  }),
  /** 组织超过该数量时,组织下拉内显示搜索框 */
  OWNER_SEARCH_THRESHOLD = 3,
  showOwnerSearch = computed(() => ownerOptions.value.length > OWNER_SEARCH_THRESHOLD),
  /** 按搜索词过滤后的组织选项 */
  filteredOwnerOptions = computed(() => {
    const q = ownerSearch.value.trim().toLowerCase();
    if (!q) {
      return ownerOptions.value;
    }
    return ownerOptions.value.filter((o) => o.toLowerCase().includes(q));
  }),
  filteredRepos = computed(() => {
    let list = repos.value;
    if (selectedOwner.value) {
      list = list.filter((r) => r.owner === selectedOwner.value);
    }
    // 空格切分为多个查询词,词间 AND:每个词至少命中组织名/全名/仓库名/描述之一
    const terms = repoSearch.value.toLowerCase().split(/\s+/).filter(Boolean);
    if (terms.length === 0) {
      return list;
    }
    return list.filter((r) => {
      const fields = [r.owner, r.fullName, r.name, r.description].map((s) => s.toLowerCase());
      return terms.every((q) => fields.some((f) => f.includes(q)));
    });
  });

/** 首次进入账号模式时加载账号列表与本地项目 remote 地址(「已添加」匹配用) */
async function ensureAccountsLoaded() {
  if (accountsLoaded.value || accountsLoading.value) {
    return;
  }
  accountsLoading.value = true;
  try {
    const [accs, remoteUrls] = await Promise.all([
      listGitAccounts(),
      listProjectRemoteUrls(),
      settingsStore.enableGhCli && ghStore.ensure(),
      settingsStore.enableGlabCli && glabStore.ensure(),
    ]);
    savedAccounts.value = accs;
    addedRemotes.value = new Set(remoteUrls.map(normalizeRemoteUrl));
    if (accounts.value.length > 0 && selectedAccountId.value == null) {
      selectedAccountId.value = accounts.value[0].id;
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    accountsLoading.value = false;
    accountsLoaded.value = true;
  }
}

onCliDataChanged(["account", "project"], async () => {
  if (!accountsLoaded.value) {
    return;
  }
  accountsLoaded.value = false;
  // 账号数据被外部 CLI 改过:gh 状态本身不受影响,仍走共用缓存(不强制重探)
  await ensureAccountsLoaded();
});

// 手动重新探测后同步虚拟账号和选中项。
watch(accounts, (list) => {
  if (accountsLoading.value || !accountsLoaded.value) {
    return;
  }
  if (!list.some((account) => account.id === selectedAccountId.value)) {
    selectedAccountId.value = list[0]?.id ?? null;
  }
});

// 仓库加载代际计数:切换账号时递增,过期请求的结果直接丢弃(相当于取消)
let reposLoadSeq = 0;

/** 一次加载账号下全部仓库(后端循环分页拉全,前端只做客户端搜索过滤) */
async function loadRepos() {
  const id = selectedAccountId.value;
  if (id == null) {
    return;
  }
  const seq = ++reposLoadSeq;
  reposLoading.value = true;
  reposError.value = "";
  try {
    const list = await listAccountRepos(id);
    // 期间已切换到其他账号:结果过期,丢弃
    if (seq === reposLoadSeq) {
      repos.value = list;
    }
  } catch (e) {
    if (seq === reposLoadSeq) {
      reposError.value = String(e);
      toast.error(reposError.value);
    }
  } finally {
    if (seq === reposLoadSeq) {
      reposLoading.value = false;
    }
  }
}

watch(selectedAccountId, (id) => {
  reposError.value = "";
  repos.value = [];
  repoSearch.value = "";
  selectedOwner.value = "";
  ownerPickerOpen.value = false;
  if (id == null) {
    reposLoadSeq++;
    reposLoading.value = false;
  } else {
    loadRepos();
  }
});

/** 选中组织(空串为「全部组织」)后收起下拉 */
function pickOwner(owner: string) {
  selectedOwner.value = owner;
  ownerPickerOpen.value = false;
}

/** 组织下拉打开时清空上次搜索,并把焦点交给搜索框(超过阈值才有搜索框) */
function focusOwnerSearch(e: Event) {
  ownerSearch.value = "";
  if (!showOwnerSearch.value) {
    return;
  }
  e.preventDefault();
  ownerSearchInput.value?.$el?.focus();
}

/** 仓库是否已添加为本地项目(remote URL 归一化后匹配) */
function isAdded(repo: RemoteRepo): boolean {
  return addedRemotes.value.has(normalizeRemoteUrl(repo.httpCloneUrl));
}

/** 选中仓库:回填克隆表单并切到克隆模式,克隆时带上账号凭据 */
function pickRepo(repo: RemoteRepo) {
  if (isAdded(repo) || !repo.httpCloneUrl) {
    return;
  }
  cloneAccountId = selectedAccountId.value ?? undefined;
  cloneDescription.value = repo.description;
  dirNameTouched.value = false;
  cloneNameTouched.value = false;
  url.value = repo.httpCloneUrl;
  mode.value = "clone";
}

/** 从仓库 URL 推导目录名:取末段并去掉 .git 后缀 */
function dirNameFromUrl(raw: string): string {
  return baseName(cleanPath(raw)).replace(/\.git$/i, "");
}

watch(url, (value) => {
  const derived = dirNameFromUrl(value);
  if (!dirNameTouched.value) {
    dirName.value = derived;
  }
});

watch(dirName, (value) => {
  if (!cloneNameTouched.value) {
    cloneName.value = value;
  }
});

/** 存放位置与目录名拼出的完整目标路径(分隔符跟随存放位置的写法) */
const targetPath = computed(() => {
    const dirNameTrimmed = dirName.value.trim();
    if (!parentDir.value || !dirNameTrimmed) {
      return "";
    }
    return joinPath(parentDir.value, dirNameTrimmed);
  }),
  cloneReady = computed(
    () => url.value.trim() && parentDir.value && dirName.value.trim() && cloneName.value.trim(),
  );

async function pickFolder() {
  const selected = await open({
    directory: true,
    multiple: false,
    title: t("projects.add.dialogTitle"),
    defaultPath: loadLastLocation() || undefined,
  });
  if (typeof selected === "string") {
    path.value = selected;
    if (!name.value) {
      name.value = baseName(selected);
    }
  }
}

async function pickParentDir() {
  const selected = await open({
    directory: true,
    multiple: false,
    title: t("projects.add.locationDialogTitle"),
    defaultPath: parentDir.value || loadLastLocation() || undefined,
  });
  if (typeof selected === "string") {
    parentDir.value = selected;
  }
}

async function submit() {
  if (!path.value || !name.value.trim() || submitting.value) {
    return;
  }
  submitting.value = true;
  try {
    const project = await store.addProject(path.value, name.value.trim());
    saveLastLocation(parentPathOf(path.value));
    toast.success(t("projects.add.added", { name: project.name }));
    visible.value = false;
    path.value = "";
    name.value = "";
    router.push(`/projects/${project.id}`);
  } catch (e) {
    toast.error(String(e));
  } finally {
    submitting.value = false;
  }
}

async function submitClone() {
  if (!cloneReady.value || cloning.value) {
    return;
  }
  cloning.value = true;
  cancelling.value = false;
  cloneJobId = crypto.randomUUID();
  try {
    const clonedPath = await store.cloneProject(
        url.value.trim(),
        targetPath.value,
        cloneJobId,
        cloneAccountId,
        shallowClone.value,
      ),
      project = await store.addProject(clonedPath, cloneName.value.trim(), cloneDescription.value);
    toast.success(t("projects.add.cloned", { name: project.name }));
    saveLastLocation(parentDir.value);
    visible.value = false;
    url.value = "";
    parentDir.value = "";
    dirName.value = "";
    cloneName.value = "";
    shallowClone.value = false;
    dirNameTouched.value = false;
    cloneNameTouched.value = false;
    cloneAccountId = undefined;
    cloneDescription.value = "";
    router.push(`/projects/${project.id}`);
  } catch (e) {
    // 用户主动取消:静默复位,不弹错误
    if (!cancelling.value) {
      toast.error(String(e));
    }
  } finally {
    cloning.value = false;
    cloneJobId = "";
  }
}

function cancelClone() {
  if (!cloning.value || cancelling.value) {
    return;
  }
  cancelling.value = true;
  store.cancelClone(cloneJobId).catch(() => {});
}

// 克隆过程中关闭弹窗(ESC/点 X/点遮罩)视为取消克隆;打开时回填上次的存放位置
watch(visible, (open_) => {
  if (!open_ && cloning.value) {
    cancelClone();
  }
  if (open_ && !parentDir.value) {
    parentDir.value = loadLastLocation();
  }
});

/** 顶部模式切换;手动切出克隆模式时丢弃「账号仓库」带入的凭据与简介 */
function switchMode(m: AddMode) {
  mode.value = m;
  if (m !== "clone") {
    cloneAccountId = undefined;
    cloneDescription.value = "";
  }
  if (m === "account") {
    ensureAccountsLoaded();
  }
}

/**
 * 页签键盘导航:方向键左右循环,Home/End 直达首尾;选中即切换(自动激活),
 * 切换后把焦点交给新页签,roving tabindex 只在选中项上留 0。
 */
function onModeTablistKeydown(event: KeyboardEvent) {
  const last = MODES.length - 1,
    current = MODES.findIndex((m) => m.id === mode.value);
  let next: number;
  if (event.key === "ArrowRight") {
    next = (current + 1) % MODES.length;
  } else if (event.key === "ArrowLeft") {
    next = (current + last) % MODES.length;
  } else if (event.key === "Home") {
    next = 0;
  } else if (event.key === "End") {
    next = last;
  } else {
    return;
  }
  event.preventDefault();
  switchMode(MODES[next].id);
  void nextTick(() => document.getElementById(`add-project-tab-${MODES[next].id}`)?.focus());
}
</script>

<template>
  <Dialog v-model:open="visible">
    <DialogTrigger as-child>
      <slot />
    </DialogTrigger>
    <DialogContent>
      <DialogHeader>
        <DialogTitle>{{ t("projects.add.title") }}</DialogTitle>
        <DialogDescription>
          {{
            mode === "local"
              ? t("projects.add.description")
              : mode === "clone"
                ? t("projects.add.cloneDescription")
                : t("projects.add.accountDescription")
          }}
        </DialogDescription>
      </DialogHeader>

      <div
        role="tablist"
        :aria-label="t('projects.add.modeTabsLabel')"
        class="segmented-control flex items-center gap-0.5 rounded-md border p-0.5"
        @keydown="onModeTablistKeydown"
      >
        <!-- 只有选中的面板会渲染(v-if/v-else-if),未选中页签不给 aria-controls,避免指向不存在的 id -->
        <Button
          v-for="m in MODES"
          :id="`add-project-tab-${m.id}`"
          :key="m.id"
          type="button"
          role="tab"
          variant="ghost"
          size="sm"
          class="h-7 min-w-0 flex-1 gap-1.5"
          :class="
            mode === m.id
              ? 'bg-accent font-medium text-accent-foreground hover:bg-accent hover:text-accent-foreground dark:hover:bg-accent dark:hover:text-accent-foreground'
              : 'text-muted-foreground hover:text-foreground'
          "
          :aria-selected="mode === m.id"
          :aria-controls="mode === m.id ? `add-project-panel-${m.id}` : undefined"
          :tabindex="mode === m.id ? 0 : -1"
          :disabled="cloning"
          @click="switchMode(m.id)"
        >
          <component :is="m.icon" class="h-3.5 w-3.5" />
          {{ t(m.labelKey) }}
        </Button>
      </div>

      <form
        v-if="mode === 'local'"
        id="add-project-panel-local"
        role="tabpanel"
        aria-labelledby="add-project-tab-local"
        class="flex flex-col gap-4"
        @submit.prevent="submit"
      >
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("projects.add.pathLabel") }}</label>
          <div class="flex gap-2">
            <Input
              v-model="path"
              :placeholder="t('projects.add.pathPlaceholder')"
              readonly
              class="flex-1"
            />
            <Button type="button" variant="outline" @click="pickFolder">
              <FolderOpen class="h-4 w-4" />
              {{ t("projects.add.browse") }}
            </Button>
          </div>
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("projects.add.nameLabel") }}</label>
          <Input v-model="name" :placeholder="t('projects.add.namePlaceholder')" autofocus />
        </div>
        <DialogFooter>
          <Button type="submit" :disabled="!path || !name.trim() || submitting">
            {{ submitting ? t("common.adding") : t("common.add") }}
          </Button>
        </DialogFooter>
      </form>

      <div
        v-else-if="mode === 'account'"
        id="add-project-panel-account"
        role="tabpanel"
        aria-labelledby="add-project-tab-account"
        class="flex min-w-0 flex-col gap-3"
      >
        <GlabStatus v-if="settingsStore.enableGlabCli && glabStore.error" />
        <!-- gh 已启用且已知状态:不可用(未安装/未登录/调用失败/探测超时)或沿用上次成功结果时,
             给出可读提示 + 就地「重新探测」入口(两类情况共用同一块;不可用时也不再显示成空仓库列表) -->
        <div
          v-if="settingsStore.enableGhCli && ghStore.status && (ghHint || ghStale)"
          class="flex flex-col gap-1 rounded-md border border-dashed px-3 py-2.5"
        >
          <p
            v-if="ghHint"
            role="alert"
            class="text-sm font-medium"
            :class="ghHint.tone === 'error' ? 'text-destructive' : 'text-amber-600'"
          >
            {{ t(ghHint.titleKey) }}
          </p>
          <p v-if="ghHint" class="text-xs text-muted-foreground">{{ t(ghHint.hintKey) }}</p>
          <p v-if="ghDetail" class="text-xs break-all text-muted-foreground">{{ ghDetail }}</p>
          <p v-if="ghStale" class="text-xs break-all text-muted-foreground">
            {{
              t("settings.accounts.ghStaleNote", {
                time: probedAtLabel(ghStale.probedAtMs),
                reason: ghStale.reason || t("settings.accounts.ghTimeout"),
              })
            }}
          </p>
          <Button
            variant="ghost"
            size="sm"
            class="mt-0.5 h-7 w-fit gap-1.5"
            :disabled="ghStore.loading"
            @click="ghStore.refresh()"
          >
            <RefreshCw class="h-3 w-3" :class="ghStore.loading && 'animate-spin'" />
            {{ t("settings.accounts.ghRefresh") }}
          </Button>
        </div>
        <!-- 探测命令本身失败(后端异常):给出原因,不把失败伪装成「没有账号」 -->
        <p
          v-if="settingsStore.enableGhCli && ghStore.error"
          role="alert"
          class="rounded-md border border-destructive/40 px-3 py-2.5 text-xs break-all text-destructive"
        >
          {{ ghStore.error }}
        </p>
        <div
          v-if="accountsLoading"
          class="flex items-center justify-center gap-2 rounded-md border border-dashed px-3 py-6 text-sm text-muted-foreground"
        >
          <Loader2 class="h-4 w-4 animate-spin" />
          {{ t("projects.add.accountLoading") }}
        </div>
        <p
          v-else-if="accountsLoaded && accounts.length === 0"
          class="rounded-md border border-dashed px-3 py-6 text-center text-sm text-muted-foreground"
        >
          {{ t("projects.add.accountEmpty") }}
        </p>
        <template v-else>
          <div class="flex items-center gap-2">
            <label class="shrink-0 text-sm font-medium">{{ t("projects.add.accountLabel") }}</label>
            <DropdownMenu>
              <DropdownMenuTrigger as-child>
                <Button
                  variant="outline"
                  class="h-8 flex-1 min-w-0 justify-between gap-2 font-normal"
                  :disabled="accounts.length === 0"
                >
                  <span class="truncate">
                    {{
                      accounts.find((a) => a.id === selectedAccountId)?.label ||
                      accounts.find((a) => a.id === selectedAccountId)?.username ||
                      accounts.find((a) => a.id === selectedAccountId)?.provider ||
                      t("projects.add.accountLabel")
                    }}
                  </span>
                  <ChevronDown class="h-4 w-4 shrink-0 opacity-60" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent
                align="start"
                class="w-[var(--reka-dropdown-menu-trigger-width)]"
              >
                <DropdownMenuRadioGroup v-model="selectedAccountId">
                  <DropdownMenuRadioItem v-for="a in accounts" :key="a.id" :value="a.id">
                    {{ a.label || a.username || a.provider }}
                    <template v-if="a.username">(@{{ a.username }})</template>
                  </DropdownMenuRadioItem>
                </DropdownMenuRadioGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
          <div class="flex gap-2">
            <Input
              v-model="repoSearch"
              :placeholder="t('projects.add.repoSearchPlaceholder')"
              spellcheck="false"
              class="min-w-0 flex-1"
            />
            <Popover v-if="ownerOptions.length > 1" v-model:open="ownerPickerOpen">
              <PopoverTrigger as-child>
                <Button
                  variant="outline"
                  class="h-8 w-32 shrink-0 justify-between gap-2 font-normal"
                >
                  <span class="truncate">
                    {{ selectedOwner || t("projects.add.repoOwnerAll") }}
                  </span>
                  <ChevronDown class="h-4 w-4 shrink-0 opacity-60" />
                </Button>
              </PopoverTrigger>
              <PopoverContent
                align="end"
                class="w-56 min-w-[var(--reka-popover-trigger-width)] gap-1 p-1"
                @open-auto-focus="focusOwnerSearch"
              >
                <Input
                  v-if="showOwnerSearch"
                  ref="ownerSearchInput"
                  v-model="ownerSearch"
                  :placeholder="t('projects.add.ownerSearchPlaceholder')"
                  spellcheck="false"
                  class="mb-1"
                />
                <ScrollArea class="max-h-56">
                  <button
                    type="button"
                    class="flex w-full items-center gap-2 rounded-sm px-1.5 py-1.5 text-left text-sm hover:bg-accent"
                    @click="pickOwner('')"
                  >
                    <Check class="h-3.5 w-3.5 shrink-0" :class="selectedOwner && 'opacity-0'" />
                    <span class="truncate">{{ t("projects.add.repoOwnerAll") }}</span>
                  </button>
                  <button
                    v-for="owner in filteredOwnerOptions"
                    :key="owner"
                    type="button"
                    class="flex w-full items-center gap-2 rounded-sm px-1.5 py-1.5 text-left text-sm hover:bg-accent"
                    @click="pickOwner(owner)"
                  >
                    <Check
                      class="h-3.5 w-3.5 shrink-0"
                      :class="selectedOwner !== owner && 'opacity-0'"
                    />
                    <span class="truncate">{{ owner }}</span>
                  </button>
                  <p
                    v-if="filteredOwnerOptions.length === 0"
                    class="px-2 py-4 text-center text-sm text-muted-foreground"
                  >
                    {{ t("projects.add.ownerSearchEmpty") }}
                  </p>
                </ScrollArea>
              </PopoverContent>
            </Popover>
          </div>
          <ScrollArea class="max-h-64 rounded-md border">
            <div
              v-if="reposLoading && repos.length === 0"
              class="flex items-center justify-center gap-2 py-8 text-sm text-muted-foreground"
            >
              <Loader2 class="h-4 w-4 animate-spin" />
              {{ t("projects.add.repoLoading") }}
            </div>
            <div v-else-if="reposError" class="flex flex-col items-center gap-3 px-3 py-6">
              <p role="alert" class="text-center text-sm text-destructive break-all">
                {{ reposError }}
              </p>
              <Button type="button" variant="outline" :disabled="reposLoading" @click="loadRepos">
                {{ t("common.retry") }}
              </Button>
            </div>
            <p
              v-else-if="filteredRepos.length === 0"
              class="py-6 text-center text-sm text-muted-foreground"
            >
              {{ t("projects.add.repoEmpty") }}
            </p>
            <button
              v-for="repo in filteredRepos"
              :key="repo.repoId"
              type="button"
              class="flex w-full flex-col gap-0.5 border-b px-3 py-2 text-left transition-colors last:border-b-0"
              :class="isAdded(repo) ? 'cursor-not-allowed opacity-60' : 'hover:bg-accent'"
              :disabled="isAdded(repo)"
              @click="pickRepo(repo)"
            >
              <div class="flex min-w-0 items-center gap-2">
                <span class="min-w-0 truncate text-sm">
                  <span v-if="repo.owner" class="text-muted-foreground">{{ repo.owner }} / </span>
                  <span class="font-medium">{{ repo.name }}</span>
                </span>
                <Badge v-if="repo.isPrivate" variant="outline" class="shrink-0 text-xs">
                  {{ t("projects.add.repoPrivate") }}
                </Badge>
                <Badge v-if="isAdded(repo)" variant="secondary" class="shrink-0 text-xs">
                  {{ t("projects.add.repoAdded") }}
                </Badge>
                <span class="ml-auto shrink-0 text-xs text-muted-foreground">
                  {{ formatIsoDate(repo.updatedAt) }}
                </span>
              </div>
              <p v-if="repo.description" class="truncate text-xs text-muted-foreground">
                {{ repo.description }}
              </p>
            </button>
          </ScrollArea>
        </template>
      </div>

      <form
        v-else-if="mode === 'clone'"
        id="add-project-panel-clone"
        role="tabpanel"
        aria-labelledby="add-project-tab-clone"
        class="flex flex-col gap-4"
        @submit.prevent="submitClone"
      >
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("projects.add.urlLabel") }}</label>
          <Input
            v-model="url"
            :placeholder="t('projects.add.urlPlaceholder')"
            :disabled="cloning"
            autofocus
          />
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("projects.add.locationLabel") }}</label>
          <div class="flex gap-2">
            <Input
              v-model="parentDir"
              :placeholder="t('projects.add.locationPlaceholder')"
              readonly
              class="flex-1"
            />
            <Button type="button" variant="outline" :disabled="cloning" @click="pickParentDir">
              <FolderOpen class="h-4 w-4" />
              {{ t("projects.add.browse") }}
            </Button>
          </div>
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("projects.add.dirNameLabel") }}</label>
          <Input
            v-model="dirName"
            :placeholder="t('projects.add.dirNamePlaceholder')"
            :disabled="cloning"
            @input="dirNameTouched = true"
          />
          <p v-if="targetPath" class="text-xs text-muted-foreground break-all">{{ targetPath }}</p>
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("projects.add.nameLabel") }}</label>
          <Input
            v-model="cloneName"
            :placeholder="t('projects.add.namePlaceholder')"
            :disabled="cloning"
            @input="cloneNameTouched = true"
          />
        </div>
        <DialogFooter class="flex-row items-center">
          <div class="mr-auto flex items-center gap-2">
            <Switch id="project-shallow-clone" v-model="shallowClone" :disabled="cloning" />
            <label for="project-shallow-clone" class="text-sm font-medium">
              {{ t("projects.add.shallowClone") }}
            </label>
          </div>
          <Button v-if="cloning" type="button" variant="outline" @click="cancelClone">
            {{ t("common.cancel") }}
          </Button>
          <Button type="submit" :disabled="!cloneReady || cloning">
            <Loader2 v-if="cloning" class="h-4 w-4 animate-spin" />
            {{ cloning ? t("projects.add.cloning") : t("projects.add.cloneAndAdd") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
