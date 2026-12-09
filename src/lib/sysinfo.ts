/**
 * 只读系统信息(JDK 安装的 Rosetta 判定,前端)。
 *
 * 后端 `get_system_info` 在三个平台上都注册,非 macOS 返回全空值;这里把
 * 「要不要提示」做成**参数化纯函数**(`macOS` 显式传入),使非 macOS 分支在
 * macOS 本机也能被断言——`isMacOS()` 的判断留在调用点,不写进函数体里
 * (项目判据 3:不许 `cfg!` 式单边分叉)。
 *
 * 「关于」页曾用本模块展开系统版本 / 构建号 / 内核架构 / arch,以及 Rosetta
 * 警告条;TZD-225 起关于页只保留应用自身标识,那些展示项与其判据一并删除,
 * 这里只留下 JDK 安装框仍需要的运行期架构判定。
 */

import type { SystemInfo } from "@/types";

export type { SystemInfo };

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
 * JDK 在线安装是否需要提示「当前在 Rosetta 下,装的是 x64 版,性能会下降」。
 *
 * 关于页的 Rosetta 警告条已随 TZD-225 移除,这条判定只剩安装框一个消费方;
 * 保留具名函数是为了让调用点表达「你要装的包有什么后果」,而不是复用
 * `rosettaState` 后由调用方自己再比一次字符串。
 */
export function shouldWarnRosettaJdk(info: SystemInfo | null, macOS: boolean): boolean {
  return rosettaState(info, macOS) === "translated";
}
