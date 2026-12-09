/**
 * 「开发环境」工具链面板的分组展示逻辑(纯函数,便于单测)。
 *
 * 后端 `detect_toolchains` 已按平台剔除 macOS 上未安装的 .NET / PowerShell 7,
 * 前端只按 kind 归组并丢掉空组:不适用的工具被后端剔除后,对应分组标题与空行
 * 不会留在设置页。分组顺序固定,未知 kind 不会被展示(避免后端新增生态时前端
 * 出现没图标的裸分组)。
 */
import type { ToolchainKind, ToolchainStatus, ToolchainUpdateInfo } from "@/types";

/** 分组展示顺序(与后端 ToolchainKind 列举顺序对齐;java 由 JavaSection 单独渲染) */
export const TOOLCHAIN_KIND_ORDER: readonly ToolchainKind[] = [
  "rust",
  "python",
  "node",
  "dotnet",
  "go",
  "git",
  "powershell",
  "apple",
];

export interface ToolchainGroup {
  kind: ToolchainKind;
  tools: ToolchainStatus[];
}

/** 工具行 badge 的三种态(第四种「有版本号」直接展示 version,不在此枚举) */
export type ToolchainBadge = "version" | "installed" | "unusable" | "notFound";

/**
 * 工具行的 badge 判定(TZD-188)。
 *
 * 「不可用」是独立第三态:文件在、也可执行,但一跑就失败。目前只有 macOS 上的 git
 * 会落到这里 —— Apple 自带的 `/usr/bin/git` 在 CLT / Xcode 都没装时是个桩(执行
 * 才弹「安装命令行开发者工具」),后端 `git_stub_hint` 因此把 `found` 置 false 并
 * 挂上 xcode 的 hint。它既不能说「已安装」(git 写操作全失败),也不能只说
 * 「未检测到」(会把「文件就在 /usr/bin」这个事实藏掉,用户反而更迷惑)。
 *
 * 判定不靠 `id === "git"` 硬编码,而靠「未找到 + 带 hint」这一组合:后端只有
 * 「不可用」这一种情形会给未找到的工具挂 hint(xcode 行自身 found=false 时也带
 * hint,但那是「该做什么」的指引而非「文件在却不能跑」,故仍用「未检测到」)。
 */
export function toolchainBadge(tool: ToolchainStatus): ToolchainBadge {
  if (tool.found) {
    return tool.version ? "version" : "installed";
  }
  if (tool.hint != null && tool.id !== "xcode") {
    return "unusable";
  }
  return "notFound";
}

/** 按 kind 归组并过滤空组;工具行顺序保持后端 TOOLS 注册表的返回顺序 */
export function groupToolchains(
  items: readonly ToolchainStatus[],
  order: readonly ToolchainKind[] = TOOLCHAIN_KIND_ORDER,
): ToolchainGroup[] {
  return order
    .map((kind) => ({ kind, tools: items.filter((tool) => tool.kind === kind) }))
    .filter((group) => group.tools.length > 0);
}

/**
 * 更新检测结果的四种呈现(TZD-226)。
 *
 * `available` / `upToDate` / `failed` 三态必须彼此可分 —— 这正是「检测失败」
 * 不许被渲染成「已是最新」的那条边界。`pending` 是「还没结论」(未触发、检测中、
 * 或该来源没有查询通道),此时不显示更新徽标,只保留手动更新入口。
 *
 * 与 `caps.can_update` 解耦:node、用安装脚本装的 fnm/go/gh、pkg 装的 .NET
 * 都没有「由本应用代跑更新」的入口,但「上游有没有新版本」照样要如实展示。
 */
export type ToolchainUpdateBadge = "available" | "upToDate" | "failed" | "pending";

export function toolchainUpdateBadge(
  info: ToolchainUpdateInfo | null | undefined,
): ToolchainUpdateBadge {
  switch (info?.state) {
    case "update_available":
      return "available";
    case "up_to_date":
      return "upToDate";
    case "check_failed":
      return "failed";
    default:
      // unknown(无查询通道)与尚未检测都落在「没有结论」,不显示徽标
      return "pending";
  }
}

/**
 * 「有更新」的展示两端:当前版本(页面上显示的那个)→ 目标版本。
 *
 * 目标版本拿不到时 `latest` 为 null(包管理器只报「有/没有」),前端退化为
 * 只说「有更新」,不编造版本号。
 */
export function updateVersions(
  info: ToolchainUpdateInfo | null | undefined,
  current: string | null,
): { current: string | null; latest: string | null } | null {
  if (toolchainUpdateBadge(info) !== "available") {
    return null;
  }
  return { current, latest: info?.latest ?? null };
}
