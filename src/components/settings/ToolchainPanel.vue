<script setup lang="ts">
import { computed, markRaw, onMounted, ref } from "vue";
import type { Component } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import type { AcceptableValue } from "reka-ui";
import {
  Box,
  Check,
  FileTerminal,
  GitBranch,
  Hammer,
  Hexagon,
  Plus,
  RotateCw,
  Squirrel,
  Trash2,
  Wrench,
} from "@lucide/vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { cmd } from "@/lib/tauri";
import { groupToolchains, toolchainBadge } from "@/lib/toolchain";
import type {
  ToolchainKind,
  ToolchainOp,
  ToolchainRemoteVersion,
  ToolchainStatus,
  ToolchainUpdateInfo,
} from "@/types";
import JavaSection from "@/components/settings/JavaSection.vue";

const { t } = useI18n(),
  items = ref<ToolchainStatus[]>([]),
  scanning = ref(false),
  /** 首扫是否已结束(区分「检测中」与「检测失败」两种空列表) */
  scanned = ref(false),
  /** 分组图标;分组顺序与空组过滤在 lib/toolchain.ts(有单测),工具行顺序由后端 TOOLS 注册表决定 */
  GROUP_ICONS: Record<ToolchainKind, Component> = {
    rust: markRaw(Hammer),
    python: markRaw(FileTerminal),
    node: markRaw(Hexagon),
    dotnet: markRaw(Box),
    go: markRaw(Squirrel),
    git: markRaw(GitBranch),
    powershell: markRaw(FileTerminal),
    apple: markRaw(Wrench),
  },
  groups = computed(() =>
    groupToolchains(items.value).map((group) => ({ ...group, icon: GROUP_ICONS[group.kind] })),
  );

/** 版本管理器各自管理的东西不同,版本区标签随之区分(uv 行管的是 python) */
function versionLabel(tool: ToolchainStatus): string {
  if (tool.id === "dotnet") {
    return t("settings.devEnv.tools.sdksLabel");
  }
  if (tool.id === "uv") {
    return t("settings.devEnv.tools.pythonVersionsLabel");
  }
  return t("settings.devEnv.tools.nodeVersionsLabel");
}

function displayName(tool: ToolchainStatus): string {
  if (tool.id === "pwsh") {
    return "PowerShell 7";
  }
  if (tool.id === "xcode") {
    return "Xcode / CLT";
  }
  if (tool.id === "brew") {
    return "Homebrew";
  }
  return tool.id === "vp" ? "vp (Vite+)" : tool.id;
}

/**
 * 工具行的状态提示文案(仅 hint 存在时有值)。
 *
 * xcode 的四种状态必须能区分开:只有 CLT / 完整 Xcode / 都没装(要给
 * `xcode-select --install` 指引),另外「路径写了但目录不在」单独一类。不做成
 * 「未检测到」一句话——那正是用户看不出该做什么的地方。
 *
 * git 复用同一组 hint(后端 `git_stub_hint` 判定:Apple 自带的 `/usr/bin/git` 在
 * CLT / Xcode 不可用时只是个桩),所以在这里补一层主语「git 为什么不可用」。
 * 词条仍是同一份 `xcodeHints`,不新造第二份文案。
 */
function hintText(tool: ToolchainStatus): string | null {
  if (!tool.hint) {
    return null;
  }
  const text = t(`settings.devEnv.tools.xcodeHints.${tool.hint}`);
  return tool.id === "git" ? t("settings.devEnv.tools.gitUnavailable", { hint: text }) : text;
}

async function scan() {
  if (scanning.value) {
    return;
  }
  scanning.value = true;
  try {
    items.value = await cmd<ToolchainStatus[]>("detect_toolchains");
    scanned.value = true;
    checkAllUpdates();
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    scanning.value = false;
  }
}

/** 执行工具链操作:后端解析出命令串并在系统终端新窗口执行 */
async function run(tool: string, op: ToolchainOp, version?: string) {
  try {
    await cmd("toolchain_op", { tool, op, ...(version ? { version } : {}) });
    toast.success(t("settings.devEnv.tools.opLaunched"));
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  }
}

// ---- 「更新」自动检测:扫描完成后并行查询远端版本,点击更新按结果拦截 ──────────

/** 各工具的更新检测结果(check_toolchain_update 走网络,扫描完成后自动触发) */
const updateInfo = ref<Record<string, ToolchainUpdateInfo>>({});

/** 检测单个工具的更新;失败静默按 unknown 处理(保留手动更新入口,不在面板打开时打扰) */
async function checkUpdate(tool: ToolchainStatus): Promise<ToolchainUpdateInfo | null> {
  try {
    const info = await cmd<ToolchainUpdateInfo>("check_toolchain_update", { tool: tool.id });
    updateInfo.value[tool.id] = info;
    return info;
  } catch {
    updateInfo.value[tool.id] = { tool: tool.id, state: "unknown", latest: null };
    return null;
  }
}

function checkAllUpdates() {
  for (const tool of items.value) {
    if (tool.caps.can_update) {
      void checkUpdate(tool);
    }
  }
}

/** 点击「更新」:已最新仅提示;未知(自动检测失败/vp)时先补检一次,再决定是否执行 */
async function update(tool: ToolchainStatus) {
  let info = updateInfo.value[tool.id];
  if (!info || info.state === "unknown") {
    info = (await checkUpdate(tool)) ?? updateInfo.value[tool.id];
  }
  if (info?.state === "up_to_date") {
    toast.info(t("settings.devEnv.tools.alreadyLatest", { name: displayName(tool) }));
    return;
  }
  void run(tool.id, "update");
}

/** 「更新」按钮文案:已检出目标版本时直接展示 */
function updateLabel(tool: ToolchainStatus): string {
  const info = updateInfo.value[tool.id];
  return info?.state === "update_available" && info.latest
    ? t("settings.devEnv.tools.updateTo", { version: info.latest })
    : t("settings.devEnv.tools.update");
}
function install(tool: ToolchainStatus) {
  // dotnet 的 winget id 按大版本区分,先选目标大版本
  if (tool.id === "dotnet") {
    dotnetMajor.value = "10";
    dotnetOpen.value = true;
    return;
  }
  void run(tool.id, "install");
}

/** 待确认的工具链操作(卸载/卸载指定版本),ConfirmDialog 确认后执行 */
const pendingOp = ref<{ description: string; action: () => void } | null>(null),
  opConfirmOpen = computed({
    get: () => pendingOp.value !== null,
    set: (v) => {
      if (!v) {
        pendingOp.value = null;
      }
    },
  });

function uninstall(tool: ToolchainStatus) {
  let message = t("settings.devEnv.tools.uninstallConfirm", { name: displayName(tool) });
  if (tool.id === "git" || tool.id === "gh") {
    message += `\n${t("settings.devEnv.tools.uninstallGitWarn")}`;
  } else if (tool.id === "vp") {
    message += `\n${t("settings.devEnv.tools.uninstallVpWarn")}`;
  }
  pendingOp.value = { description: message, action: () => void run(tool.id, "uninstall") };
}

// ---- 版本管理(nvm/fnm/vp/uv) ───────────────────────────────────────────

/** 各版本管理器行内的「安装指定版本」输入框 */
const versionInputs = ref<Record<string, string>>({});

function useVersion(tool: ToolchainStatus, name: string) {
  if (!tool.caps.can_switch) {
    return;
  }
  void run(tool.id, "use", name);
}

function removeVersion(tool: ToolchainStatus, name: string) {
  if (!tool.caps.can_switch) {
    return;
  }
  pendingOp.value = {
    description: t("settings.devEnv.tools.uninstallVersionConfirm", { name }),
    action: () => void run(tool.id, "uninstall_version", name),
  };
}

function confirmOp() {
  pendingOp.value?.action();
}

function addVersion(tool: ToolchainStatus) {
  const version = (versionInputs.value[tool.id] ?? "").trim();
  if (!version) {
    return;
  }
  versionInputs.value[tool.id] = "";
  void run(tool.id, "install_version", version);
}

// ---- 添加版本:远端可装列表选择器 ──────────────────────────────────────────

/** 各版本管理器的「添加版本」展开态 / 加载态 / 已拉取的远端列表 / 过滤词 */
const remoteOpen = ref<Record<string, boolean>>({}),
  remoteLoading = ref<Record<string, boolean>>({}),
  remoteVersions = ref<Record<string, ToolchainRemoteVersion[]>>({}),
  remoteFilter = ref<Record<string, string>>({});

/** 展开/收起远端列表;首次展开时拉取(list_toolchain_versions 走网络,按需加载) */
async function toggleRemote(tool: ToolchainStatus) {
  const open = !remoteOpen.value[tool.id];
  remoteOpen.value[tool.id] = open;
  if (!open || remoteVersions.value[tool.id]) {
    return;
  }
  remoteLoading.value[tool.id] = true;
  try {
    remoteVersions.value[tool.id] = await cmd<ToolchainRemoteVersion[]>("list_toolchain_versions", {
      tool: tool.id,
    });
  } catch (e) {
    remoteOpen.value[tool.id] = false;
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    remoteLoading.value[tool.id] = false;
  }
}

/** 远端列表过滤:排除已装版本,再按过滤词包含匹配 */
function filteredRemote(tool: ToolchainStatus): ToolchainRemoteVersion[] {
  const installed = new Set(tool.versions.map((v) => v.name)),
    query = (remoteFilter.value[tool.id] ?? "").trim().toLowerCase();
  return (remoteVersions.value[tool.id] ?? []).filter(
    (v) => !installed.has(v.name) && (!query || v.name.toLowerCase().includes(query)),
  );
}

// ---- dotnet 安装大版本选择 ────────────────────────────────────────────────

const dotnetOpen = ref(false),
  dotnetMajor = ref("10"),
  DOTNET_MAJORS = ["8", "9", "10"];

function onDotnetMajorChange(value: AcceptableValue) {
  if (typeof value === "string") {
    dotnetMajor.value = value;
  }
}

function confirmDotnetInstall() {
  dotnetOpen.value = false;
  void run("dotnet", "install", dotnetMajor.value);
}

onMounted(() => {
  void scan();
});
</script>

<template>
  <section>
    <div class="flex items-start justify-between gap-4">
      <div>
        <h2 class="text-base font-semibold">{{ t("settings.devEnv.tools.title") }}</h2>
        <p class="mt-1 text-xs text-muted-foreground">
          {{ t("settings.devEnv.tools.hint") }}
        </p>
      </div>
      <Button size="sm" variant="outline" :disabled="scanning" @click="scan">
        <RotateCw class="h-4 w-4" :class="scanning && 'animate-spin'" />
        {{ scanning ? t("settings.devEnv.tools.rescanning") : t("settings.devEnv.tools.rescan") }}
      </Button>
    </div>

    <p v-if="scanning && !items.length" class="mt-4 text-sm text-muted-foreground">
      {{ t("settings.devEnv.tools.rescanning") }}
    </p>
    <p v-else-if="!items.length" class="mt-4 text-sm text-muted-foreground">
      {{ t("settings.devEnv.tools.scanFailed") }}
    </p>

    <!-- Java 分组:JDK 登记/默认/在线安装,数据在 settings store(非后端探测) -->
    <JavaSection />

    <div v-for="group in groups" :key="group.kind">
      <div class="mb-2 mt-5 flex items-center gap-2 text-sm font-medium text-muted-foreground">
        <component :is="group.icon" class="h-4 w-4" />
        {{ t(`settings.devEnv.tools.groups.${group.kind}`) }}
      </div>
      <div class="flex flex-col gap-2">
        <div
          v-for="tool in group.tools"
          :key="tool.id"
          class="rounded-lg border"
          :class="!tool.found && 'border-dashed'"
        >
          <div class="flex flex-wrap items-center gap-3 px-3 py-2.5">
            <span
              class="w-24 shrink-0 font-mono text-sm font-medium"
              :class="!tool.found && 'text-muted-foreground'"
            >
              {{ displayName(tool) }}
            </span>
            <!--
              badge 四态由 `lib/toolchain.ts` 的 toolchainBadge 判定(有单测):
              「不可用」与「未检测到」必须分开 —— 前者是「文件在但跑不了」
              (macOS 未装 CLT 时的 /usr/bin/git),后者是「真的不在 PATH 上」。
            -->
            <Badge v-if="toolchainBadge(tool) === 'version'" variant="secondary" class="font-mono">
              {{ tool.version }}
            </Badge>
            <Badge v-else-if="toolchainBadge(tool) === 'installed'" variant="outline">
              {{ t("settings.devEnv.tools.installedNoVersion") }}
            </Badge>
            <Badge
              v-else-if="toolchainBadge(tool) === 'unusable'"
              variant="outline"
              class="text-amber-600 dark:text-amber-400"
            >
              {{ t("settings.devEnv.tools.unusable") }}
            </Badge>
            <Badge v-else variant="outline" class="text-muted-foreground">
              {{ t("settings.devEnv.tools.notFound") }}
            </Badge>
            <!-- gh:已登录显示当前账号,未登录给出登录指引 -->
            <template v-if="tool.id === 'gh' && tool.found">
              <Badge
                v-if="tool.account"
                variant="secondary"
                class="font-mono"
                :title="t('settings.devEnv.tools.ghAccountTitle')"
              >
                @{{ tool.account }}
              </Badge>
              <template v-else>
                <Badge variant="outline" class="text-muted-foreground">
                  {{ t("settings.devEnv.tools.ghNotLoggedIn") }}
                </Badge>
                <Button
                  size="sm"
                  variant="outline"
                  :title="t('settings.devEnv.tools.ghLoginHint')"
                  @click="run(tool.id, 'login')"
                >
                  {{ t("settings.devEnv.tools.ghLogin") }}
                </Button>
              </template>
            </template>
            <span
              v-if="tool.found && (tool.id === 'rustc' || tool.id === 'cargo')"
              class="hidden shrink-0 text-xs text-muted-foreground sm:inline"
            >
              {{ t("settings.devEnv.tools.managedByRustup") }}
            </span>
            <!--
              xcode:三种状态要能区分,并给出该做什么(而不是一句「未检测到」)。
              布局约束(真机排版验收的返修点):hint 是本行唯一的「可读文本 + 用户唯一能
              照做的动作」,既不能像版本号那样被省略号截断(`truncate` 会吃掉
              `xcode-select --install` 这条指令),也不能撑破卡片边框(行容器 overflow:
              visible,溢出会画到边框外)。做法:
              - 行容器 `flex-wrap`:空间不足时 hint 折到下一行,而不是挤出边框;
              - `basis-full`:hint **无条件独占一整行**(不走 `sm:` 断点回退成行内)。
                理由不是「某档会溢出」(实测两版都不裁不溢),而是**余量的稳定性**:
                带 `sm:basis-auto` 时,≥640px 视口(hint 100%–150% 那几档)走单行,
                余量随文案长度在 16.7–128.7px 之间波动;窄视口(175%/200%)才被迫
                折行、余量 13px。去掉断点后所有档位统一 basis-full,余量恒为 13px,
                最小余量从「部分档位」变成「每一档」,不再取决于断点落在哪一档,
                也不再受真实字体/DPI 度量差异影响;
              - `min-w-0` 是让 flex item 能缩到小于内容宽度的前提(默认 `min-width:auto`
                会卡在 min-content,长句就永远只能溢出);
              - `break-words` + `leading-snug`:折行时按词断开,长标识符也断得开。
              下面的 `flex-1` 空档仍在 hint 之后,宽裕时把按钮组推到行尾。
            -->
            <span
              v-if="hintText(tool)"
              class="min-w-0 basis-full text-xs leading-snug break-words"
              :class="tool.found ? 'text-muted-foreground' : 'text-amber-600 dark:text-amber-400'"
            >
              {{ hintText(tool) }}
            </span>
            <span class="min-w-0 flex-1"></span>
            <div class="flex shrink-0 items-center gap-1.5">
              <Button
                v-if="tool.caps.can_install"
                size="sm"
                variant="outline"
                @click="install(tool)"
              >
                {{ t("settings.devEnv.tools.install") }}
              </Button>
              <template v-if="tool.caps.can_update">
                <Badge
                  v-if="updateInfo[tool.id]?.state === 'up_to_date'"
                  variant="outline"
                  class="text-muted-foreground"
                >
                  {{ t("settings.devEnv.tools.upToDate") }}
                </Badge>
                <!-- 检测完成前与已最新时均不展示更新按钮;unknown(检测失败/vp)保留手动入口 -->
                <Button
                  v-else-if="updateInfo[tool.id]"
                  size="sm"
                  :variant="
                    updateInfo[tool.id]?.state === 'update_available' ? 'default' : 'outline'
                  "
                  @click="update(tool)"
                >
                  {{ updateLabel(tool) }}
                </Button>
              </template>
              <Button
                v-if="tool.caps.can_uninstall"
                size="sm"
                variant="outline"
                @click="uninstall(tool)"
              >
                {{ t("settings.devEnv.tools.uninstall") }}
              </Button>
            </div>
          </div>
          <!-- 版本区:nvm/fnm/vp/uv 可切换装卸(uv 行管 python 版本),dotnet 只读展示已装 SDK;
               can_switch 且尚未装任何版本时也展示,让用户能装第一个版本 -->
          <div v-if="tool.versions.length > 0 || tool.caps.can_switch" class="border-t px-3 py-2">
            <span class="text-xs text-muted-foreground">{{ versionLabel(tool) }}</span>
            <div v-if="tool.versions.length" class="mt-1.5 flex flex-col gap-1">
              <div
                v-for="v in tool.versions"
                :key="v.name"
                class="flex items-center gap-2 rounded-md border px-2 py-1"
                :class="v.current ? 'border-primary bg-primary/5' : 'border-border'"
              >
                <Check v-if="v.current" class="h-3.5 w-3.5 shrink-0 text-primary" />
                <span class="font-mono text-xs font-medium">{{ v.name }}</span>
                <span v-if="v.current" class="text-[11px] text-muted-foreground">
                  {{ t("settings.devEnv.tools.current") }}
                </span>
                <span class="min-w-0 flex-1"></span>
                <template v-if="tool.caps.can_switch">
                  <Button
                    v-if="!v.current"
                    size="sm"
                    variant="ghost"
                    class="h-6 px-2 text-xs"
                    @click="useVersion(tool, v.name)"
                  >
                    {{ t("settings.devEnv.tools.setDefault") }}
                  </Button>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    :title="t('settings.devEnv.tools.uninstall')"
                    @click="removeVersion(tool, v.name)"
                  >
                    <Trash2 class="h-3.5 w-3.5" />
                  </Button>
                </template>
              </div>
            </div>
            <!-- 添加版本:能拉远端列表的展开选择器,其余(rustup 工具链名、unix nvm)自由输入 -->
            <div v-if="tool.caps.can_switch" class="mt-1.5 flex flex-wrap items-center gap-1.5">
              <template v-if="tool.caps.can_list_remote">
                <Button size="sm" variant="outline" @click="toggleRemote(tool)">
                  <Plus class="h-3.5 w-3.5" />
                  {{
                    remoteOpen[tool.id]
                      ? t("settings.devEnv.tools.collapseVersion")
                      : t("settings.devEnv.tools.addVersion")
                  }}
                </Button>
              </template>
              <template v-else>
                <Input
                  v-model="versionInputs[tool.id]"
                  :placeholder="t('settings.devEnv.tools.installVersionPlaceholder')"
                  class="h-6 w-32 px-2 text-xs"
                  @keyup.enter="addVersion(tool)"
                />
                <Button
                  size="icon-sm"
                  variant="ghost"
                  :title="t('settings.devEnv.tools.installVersionBtn')"
                  @click="addVersion(tool)"
                >
                  <Plus class="h-3.5 w-3.5" />
                </Button>
              </template>
            </div>
            <!-- 远端可装版本列表:过滤框 + 滚动列表,点行即装 -->
            <div
              v-if="tool.caps.can_list_remote && remoteOpen[tool.id]"
              class="mt-1.5 flex flex-col gap-1.5"
            >
              <p v-if="remoteLoading[tool.id]" class="text-xs text-muted-foreground">
                {{ t("settings.devEnv.versionLoading") }}
              </p>
              <template v-else>
                <Input v-model="remoteFilter[tool.id]" class="h-6 px-2 text-xs" />
                <p v-if="!filteredRemote(tool).length" class="text-xs text-muted-foreground">
                  {{ t("settings.devEnv.versionEmpty") }}
                </p>
                <ScrollArea v-else class="max-h-40 rounded-md border">
                  <div class="flex flex-col gap-0.5 p-1">
                    <button
                      v-for="v in filteredRemote(tool).slice(0, 200)"
                      :key="v.name"
                      type="button"
                      class="flex items-center justify-between gap-2 rounded px-2 py-1 text-left font-mono text-xs hover:bg-accent"
                      @click="run(tool.id, 'install_version', v.name)"
                    >
                      <span class="flex items-center gap-1.5">
                        {{ v.name }}
                        <!-- 标记文字直接取自数据源(nvm 表格列头 / vp 的 LTS·Current) -->
                        <Badge
                          v-if="v.tag"
                          :variant="v.tag === 'LTS' ? 'secondary' : 'outline'"
                          class="h-4 px-1 text-[10px]"
                        >
                          {{ v.tag }}
                        </Badge>
                      </span>
                      <Plus class="h-3 w-3 shrink-0 text-muted-foreground" />
                    </button>
                  </div>
                </ScrollArea>
              </template>
            </div>
          </div>
        </div>
      </div>
    </div>

    <Dialog v-model:open="dotnetOpen">
      <DialogContent class="sm:max-w-[min(24rem,calc(100%-2rem))]">
        <DialogHeader>
          <DialogTitle>{{ t("settings.devEnv.tools.dotnetInstallTitle") }}</DialogTitle>
        </DialogHeader>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{
            t("settings.devEnv.tools.dotnetMajorLabel")
          }}</label>
          <Select :model-value="dotnetMajor" @update:model-value="onDotnetMajorChange">
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem v-for="major in DOTNET_MAJORS" :key="major" :value="major">
                  .NET {{ major }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>
        <DialogFooter>
          <Button type="button" @click="confirmDotnetInstall">
            {{ t("settings.devEnv.tools.install") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
    <ConfirmDialog
      v-model:open="opConfirmOpen"
      :title="t('settings.devEnv.tools.uninstall')"
      :description="pendingOp?.description ?? ''"
      :confirm-text="t('settings.devEnv.tools.uninstall')"
      destructive
      @confirm="confirmOp"
    />
  </section>
</template>
