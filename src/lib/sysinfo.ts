/**
 * 只读系统信息(「关于」页)与 Rosetta 运行期判定(前端)。
 *
 * 后端 `get_system_info` 在三个平台上都注册,非 macOS 返回全空值;这里把
 * 「要不要渲染」与「怎么措辞」都做成**参数化纯函数**(`macOS` 显式传入),
 * 使非 macOS 分支在 macOS 本机也能被断言——`isMacOS()` 的判断留在调用点,
 * 不写进函数体里(项目判据 3:不许 `cfg!` 式单边分叉)。
 */

import type { SystemInfo } from "@/types";

export type { SystemInfo };

/** 系统信息里一行可展示的键值(i18n key + 值) */
export interface SystemInfoRow {
  /** i18n 键(settings.about.*) */
  key: string;
  labelKey: string;
  value: string;
}

/**
 * 「关于」页要展示的几行,顺序固定(版本 → 构建号 → 架构 → arch)。
 *
 * 缺值的行整行丢掉,不显示 "-":探测失败时宁可少一行,也不给一个看起来
 * 像真值的占位。非 macOS 一律返回空数组(整块不渲染)。
 */
export function systemInfoRows(info: SystemInfo | null, macOS: boolean): SystemInfoRow[] {
  if (!macOS || !info) {
    return [];
  }
  const rows: SystemInfoRow[] = [];
  const push = (key: string, labelKey: string, value: string | null) => {
    if (value !== null && value.trim() !== "") {
      rows.push({ key, labelKey, value });
    }
  };
  push("productVersion", "settings.about.productVersion", info.productVersion);
  push("buildVersion", "settings.about.buildVersion", info.buildVersion);
  push("machine", "settings.about.machine", info.machine);
  push("arch", "settings.about.arch", info.arch);
  return rows;
}

/**
 * `arch` 与内核架构不一致时的一句解释。
 *
 * **`arch` 报 `i386` 不是 Rosetta 独有**:实测任何 x86_64 进程(含真实 Intel
 * Mac,`proc_translated` 为 null 甚至没有这个 sysctl 键)都会拿到 `i386`。所以
 * 不能只看「两值分叉」就说是「你在 Rosetta 下」——那会在 Intel 机器上说出错误
 * 的归因。
 *
 * 分两种措辞,由 `procTranslated` 联合门控:
 * - 确证被翻译(`true`)→ `archRosettaNote`(说明 `i386` 是该命令自身行为);
 * - 否则(Intel 原生 / 未知)→ `archLegacyNote`(说明 `arch` 是 BSD 遗留取值)。
 *
 * 后端已把「两个值是否分叉」算好(`archDisagreesWithMachine`)——前端不重新比较
 * 字符串,避免两处判据漂移。返回 null 表示不需要提示(一致、或任一侧缺失)。
 */
export function archExplainKey(info: SystemInfo | null, macOS: boolean): string | null {
  if (!macOS || !info?.archDisagreesWithMachine) {
    return null;
  }
  // 归因必须带 Rosetta 的确证,不能只靠「两值分叉」
  return info.procTranslated === true
    ? "settings.about.archRosettaNote"
    : "settings.about.archLegacyNote";
}

/** Rosetta 运行状态的三种取值 + 「不适用」(非 macOS) */
export type RosettaState = "translated" | "native" | "unknown" | "not_applicable";

/**
 * Rosetta 运行状态。
 *
 * `procTranslated` 为 null 时只能是 `unknown`——Intel 机器没有这个 sysctl 键,
 * 命令失败也会是 null,两种情况都**不能声称「原生运行」**:说成原生等于在
 * 用户明明被翻译的情况下告诉他没有性能损失。
 */
export function rosettaState(info: SystemInfo | null, macOS: boolean): RosettaState {
  if (!macOS) {
    return "not_applicable";
  }
  if (info?.procTranslated === true) {
    return "translated";
  }
  if (info?.procTranslated === false) {
    return "native";
  }
  return "unknown";
}

/**
 * 「关于」页是否要显示 Rosetta 警告条:只有确证「被翻译」时才提示。
 * 未知与原生都不提示(未知不该制造噪音,原生没有性能损失)。
 */
export function shouldWarnRosetta(info: SystemInfo | null, macOS: boolean): boolean {
  return rosettaState(info, macOS) === "translated";
}

/**
 * JDK 在线安装是否需要提示「当前在 Rosetta 下,装的是 x64 版,性能会下降」。
 *
 * 与 `shouldWarnRosetta` 同一判据但语义不同,刻意保留两个名字:关于页说的是
 * 「运行状态」,安装框说的是「你要装的包有什么后果」。合并成一个函数会让两处
 * 将来各自的文案需求互相牵制。
 */
export function shouldWarnRosettaJdk(info: SystemInfo | null, macOS: boolean): boolean {
  return rosettaState(info, macOS) === "translated";
}
