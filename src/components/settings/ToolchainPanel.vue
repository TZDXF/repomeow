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
import { isMacOS } from "@/lib/platform";
import { createToolchainStatusCache, initialToolchainItems } from "@/lib/toolchain-cache";
import {
  groupToolchains,
  toolchainBadge,
  toolchainUpdateBadge,
  updateVersions,
} from "@/lib/toolchain";
import type {
  ToolchainKind,
  ToolchainOp,
  ToolchainRemoteVersion,
  ToolchainStatus,
  ToolchainUpdateInfo,
} from "@/types";
import JavaSection from "@/components/settings/JavaSection.vue";

const { t } = useI18n(),
  macOS = isMacOS(),
  statusCache = createToolchainStatusCache(),
  initialItems = initialToolchainItems(statusCache.load(macOS), macOS),
  items = ref<ToolchainStatus[]>(initialItems.items),
  /** 上次成功检测结果的行(或目录补齐的占位行)始终保留,重扫只刷新不置空 */
  placeholderIds = ref<Set<string>>(initialItems.placeholderIds),
  scanning = ref(false),
  scanFailed = ref(false),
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
  if (tool.id === "glab") {
    return "GitLab CLI (glab)";
  }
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

async function scan(refresh = false) {
  if (scanning.value) {
    return;
  }
  scanning.value = true;
  scanFailed.value = false;
  try {
    const detected = await cmd<ToolchainStatus[]>("detect_toolchains");
    items.value = detected;
    placeholderIds.value = new Set();
    statusCache.save(macOS, detected);
    checkAllUpdates(refresh);
  } catch (e) {
    // 检测失败时保留上次结果(或占位目录),不清空列表
    scanFailed.value = true;
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    scanning.value = false;
  }
}

function actionDisabled(tool?: ToolchainStatus): boolean {
  return scanning.value || (tool ? placeholderIds.value.has(tool.id) : false);
}

/** 执行工具链操作:后端解析出命令串并在系统终端新窗口执行 */
async function run(tool: string, op: ToolchainOp, version?: string) {
  if (actionDisabled()) {
    return;
  }
  try {
    await cmd("toolchain_op", { tool, op, ...(version ? { version } : {}) });
    toast.success(t("settings.devEnv.tools.opLaunched"));
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  }
}

// ---- 「更新」自动检测:扫描完成后并行查询远端版本,点击更新按结果拦截 ──────────
//
// 检测分两层(后端):第一层是包管理器通道(winget / brew / rustup / uv 自查),
// 第二层是公开的远端版本元数据(发行 tag / nodejs.org / go.dev / .NET 元数据)。
// 任何一层失败都只降级成「检测失败」,绝不降级成「已是最新」。
//
// 首屏约束:检测在首扫(detect_toolchains)返回**之后**才触发,不参与首屏渲染;
// 每工具同一时刻只允许一个在途请求(重新检测连点、更新前补检都不会叠加);
// 远端结果本身由后端缓存(成功 30 分钟 / 失败 30 秒)。

/** 各工具的更新检测结果(check_toolchain_update 走网络,扫描完成后自动触发) */
const updateInfo = ref<Record<string, ToolchainUpdateInfo>>({}),
  /** 在途标记(每工具一个):面板反复点「重新检测」不叠加请求 */
  updateInFlight = ref<Record<string, boolean>>({});

/**
 * 检测单个工具的更新;命令本身失败按「检测失败」处理,不伪装成「未知/无通道」。
 *
 * `refresh = true` 表示这是**用户显式**触发的重查(点「重试」「重新检测」,
 * 或点「更新」前的补检):后端据此绕过失败缓存,让这次真的发出远端请求 ——
 * 否则网络恢复后点「重试」只会命中 30 秒的失败缓存,徽标闪一下又回「检测失败」。
 */
async function checkUpdate(
  tool: ToolchainStatus,
  refresh = false,
): Promise<ToolchainUpdateInfo | null> {
  if (updateInFlight.value[tool.id]) {
    return updateInfo.value[tool.id] ?? null;
  }
  updateInFlight.value[tool.id] = true;
  try {
    const info = await cmd<ToolchainUpdateInfo>("check_toolchain_update", {
      tool: tool.id,
      // 远端兜底通道按「远端 > 本地」判定,基准必须是页面上显示的那个版本
      current: tool.version,
      refresh,
    });
    updateInfo.value[tool.id] = info;
    return info;
  } catch {
    updateInfo.value[tool.id] = { tool: tool.id, state: "check_failed", latest: null };
    return null;
  } finally {
    updateInFlight.value[tool.id] = false;
  }
}

/**
 * 扫描完成后对**每条已检出**的行触发:能不能由本应用代跑更新(caps)另说。
 * 首屏那次传 `refresh = false`(可以吃缓存),点「重新检测」传 true(强制重查)。
 */
function checkAllUpdates(refresh = false) {
  for (const tool of items.value) {
    if (tool.found) {
      void checkUpdate(tool, refresh);
    }
  }
}

/** 「重试」:清掉旧结论并强制重查(绕过后端的失败缓存,必须真的发出请求) */
async function retryCheck(tool: ToolchainStatus) {
  if (actionDisabled(tool)) {
    return;
  }
  delete updateInfo.value[tool.id];
  await checkUpdate(tool, true);
}

/** 点击「更新」:已最新仅提示;无结论(检测失败/vp 等)时先补检一次,再决定是否执行 */
async function update(tool: ToolchainStatus) {
  if (actionDisabled(tool)) {
    return;
  }
  let info = updateInfo.value[tool.id];
  if (!info || info.state === "unknown" || info.state === "check_failed") {
    // 用户主动点「更新」时的补检也算显式重查:不能吃上一次的失败缓存
    info = (await checkUpdate(tool, true)) ?? updateInfo.value[tool.id];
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

/** 页面上的更新徽标态(有更新 / 已是最新 / 检测失败 / 无结论) */
function updateBadge(tool: ToolchainStatus) {
  return toolchainUpdateBadge(updateInfo.value[tool.id]);
}

/** 有更新的「当前 → 最新」文案;拿不到目标版本时只说「有更新」 */
function updateAvailableText(tool: ToolchainStatus): string {
  const versions = updateVersions(updateInfo.value[tool.id], tool.version);
  return versions?.latest
    ? t("settings.devEnv.tools.updateAvailableRange", {
        current: versions.current ?? "?",
        latest: versions.latest,
      })
    : t("settings.devEnv.tools.updateAvailable");
}

function install(tool: ToolchainStatus) {
  if (actionDisabled(tool)) {
    return;
  }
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
  if (actionDisabled(tool)) {
    return;
  }
  let message = t("settings.devEnv.tools.uninstallConfirm", { name: displayName(tool) });
  if (["git", "gh", "glab"].includes(tool.id)) {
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
  if (actionDisabled(tool) || !tool.caps.can_switch) {
    return;
  }
  void run(tool.id, "use", name);
}

function removeVersion(tool: ToolchainStatus, name: string) {
  if (actionDisabled(tool) || !tool.caps.can_switch) {
    return;
  }
  pendingOp.value = {
    description: t("settings.devEnv.tools.uninstallVersionConfirm", { name }),
    action: () => void run(tool.id, "uninstall_version", name),
  };
}

function confirmOp() {
  if (!actionDisabled()) {
    pendingOp.value?.action();
  }
}

function addVersion(tool: ToolchainStatus) {
  if (actionDisabled(tool)) {
    return;
  }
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
  if (actionDisabled(tool)) {
    return;
  }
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
  if (actionDisabled()) {
    return;
  }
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
      <!-- 点「重新检测」是用户显式刷新:更新检测也强制重查(绕过后端失败缓存) -->
      <Button size="sm" variant="outline" :disabled="scanning" @click="scan(true)">
        <RotateCw class="h-4 w-4" :class="scanning && 'animate-spin'" />
        {{ scanning ? t("settings.devEnv.tools.rescanning") : t("settings.devEnv.tools.rescan") }}
      </Button>
    </div>

    <p v-if="scanFailed" class="mt-4 text-sm text-muted-foreground">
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
            <Badge
              v-if="placeholderIds.has(tool.id)"
              variant="outline"
              class="text-muted-foreground"
            >
              {{
                scanning
                  ? t("settings.devEnv.tools.rescanning")
                  : t("settings.devEnv.tools.pendingScan")
              }}
            </Badge>
            <Badge
              v-else-if="toolchainBadge(tool) === 'version'"
              variant="secondary"
              class="font-mono"
            >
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
            <template v-if="(tool.id === 'gh' || tool.id === 'glab') && tool.found">
              <Badge
                v-if="tool.account"
                variant="secondary"
                class="font-mono"
                :title="t('settings.devEnv.tools.ghAccountTitle', { cli: tool.id })"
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
                  :title="t('settings.devEnv.tools.ghLoginHint', { cli: tool.id })"
                  @click="run(tool.id, 'login')"
                  :disabled="actionDisabled(tool)"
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
                :disabled="actionDisabled(tool)"
              >
                {{ t("settings.devEnv.tools.install") }}
              </Button>
              <!--
                更新状态:四态彼此可分,且与 `caps.can_update`(本应用能否代跑更新
                命令)解耦 —— node、用安装脚本装的 fnm/go/gh、pkg 装的 .NET 没有
                更新入口,但「上游有没有新版本」照样如实展示。
                - 有更新:能代跑 -> 「更新到 X」按钮;不能代跑 -> 「有更新 当前 → 最新」徽标
                - 已是最新 / 检测失败:一律只给徽标(检测失败另给一次重试/更新入口)
                - 无结论(未触发/无查询通道):不显示徽标,能代跑时保留手动「更新」
              -->
              <Badge
                v-if="updateBadge(tool) === 'upToDate'"
                variant="outline"
                class="text-muted-foreground"
              >
                {{ t("settings.devEnv.tools.upToDate") }}
              </Badge>
              <Badge
                v-else-if="updateBadge(tool) === 'available' && !tool.caps.can_update"
                variant="secondary"
                :title="t('settings.devEnv.tools.updateAvailableHint')"
              >
                {{ updateAvailableText(tool) }}
              </Badge>
              <template v-else-if="updateBadge(tool) === 'failed'">
                <Badge
                  variant="outline"
                  class="text-amber-600 dark:text-amber-400"
                  :title="t('settings.devEnv.tools.updateCheckFailedHint')"
                >
                  {{ t("settings.devEnv.tools.updateCheckFailed") }}
                </Badge>
                <Button
                  size="sm"
                  variant="outline"
                  @click="tool.caps.can_update ? update(tool) : retryCheck(tool)"
                  :disabled="actionDisabled(tool)"
                >
                  {{
                    tool.caps.can_update
                      ? t("settings.devEnv.tools.update")
                      : t("settings.devEnv.tools.retryCheck")
                  }}
                </Button>
              </template>
              <Button
                v-else-if="updateBadge(tool) === 'available'"
                size="sm"
                variant="default"
                @click="update(tool)"
                :disabled="actionDisabled(tool)"
              >
                {{ updateLabel(tool) }}
              </Button>
              <!-- 无结论:保留手动更新入口(点击先补检一次再决定是否执行) -->
              <Button
                v-else-if="tool.caps.can_update"
                size="sm"
                variant="outline"
                @click="update(tool)"
                :disabled="actionDisabled(tool)"
              >
                {{ t("settings.devEnv.tools.update") }}
              </Button>
              <Button
                v-if="tool.caps.can_uninstall"
                size="sm"
                variant="outline"
                @click="uninstall(tool)"
                :disabled="actionDisabled(tool)"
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
                    :disabled="actionDisabled(tool)"
                  >
                    {{ t("settings.devEnv.tools.setDefault") }}
                  </Button>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    :title="t('settings.devEnv.tools.uninstall')"
                    @click="removeVersion(tool, v.name)"
                    :disabled="actionDisabled(tool)"
                  >
                    <Trash2 class="h-3.5 w-3.5" />
                  </Button>
                </template>
              </div>
            </div>
            <!-- 添加版本:能拉远端列表的展开选择器,其余(rustup 工具链名、unix nvm)自由输入 -->
            <div v-if="tool.caps.can_switch" class="mt-1.5 flex flex-wrap items-center gap-1.5">
              <template v-if="tool.caps.can_list_remote">
                <Button
                  size="sm"
                  variant="outline"
                  @click="toggleRemote(tool)"
                  :disabled="actionDisabled(tool)"
                >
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
                  :disabled="actionDisabled(tool)"
                  @keyup.enter="addVersion(tool)"
                />
                <Button
                  size="icon-sm"
                  variant="ghost"
                  :title="t('settings.devEnv.tools.installVersionBtn')"
                  @click="addVersion(tool)"
                  :disabled="actionDisabled(tool)"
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
                      :disabled="actionDisabled(tool)"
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
          <Button type="button" :disabled="scanning" @click="confirmDotnetInstall">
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
      :confirm-disabled="scanning"
      destructive
      @confirm="confirmOp"
    />
  </section>
</template>
