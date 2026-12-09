/** 工具链所属生态(detect_toolchains 输出的分组) */
export type ToolchainKind =
  | "rust"
  | "python"
  | "node"
  | "dotnet"
  | "go"
  | "git"
  | "powershell"
  /** Apple 工具链(Xcode / 命令行工具),仅 macOS 产出 */
  | "apple";

/**
 * xcode / git 共用的状态提示:区分「仅 CLT / 完整 Xcode / 都没装」三种情况。
 * git 复用它是为了回答「文件在、为什么跑不起来」:Apple 自带的 `/usr/bin/git`
 * 在 CLT / Xcode 不可用时只是个桩(执行才弹安装对话框),文案只有这一份。
 */
export type ToolchainHint =
  | "xcode_full"
  | "command_line_tools_only"
  | "xcode_missing"
  | "xcode_developer_dir_stale";

/** 版本管理器登记的一个版本(rustup 工具链 / nvm·fnm·vp 的 Node 版本 / uv 的 Python 版本 / dotnet SDK) */
export interface ToolchainVersion {
  name: string;
  /** 是否为当前生效的全局默认 */
  current: boolean;
}

/** 「添加版本」的远端可装版本(list_toolchain_versions) */
export interface ToolchainRemoteVersion {
  name: string;
  /** 版本线标记文字,直接取自数据源(nvm 表格列头 / vp 的 LTS·Current);无从判定为 null */
  tag: string | null;
}

/** 该工具在当前平台/安装来源下支持的操作(设置页按钮可见性) */
export interface ToolchainCaps {
  can_install: boolean;
  can_update: boolean;
  can_uninstall: boolean;
  /** 是否有版本管理能力(切换全局版本/装卸指定版本) */
  can_switch: boolean;
  /** 「添加版本」能否拉取远端可安装列表;否时前端退化为自由输入 */
  can_list_remote: boolean;
}

/** 单个工具链工具的检测结果(detect_toolchains) */
export interface ToolchainStatus {
  /** CLI 名(rustup / rustc / cargo / uv / node / nvm / fnm / vp / dotnet / go / git / gh) */
  id: string;
  kind: ToolchainKind;
  found: boolean;
  version: string | null;
  path: string | null;
  /** 安装来源:"winget" / "rustup" / "brew" / "nvm" / "fnm" / "volta" / "standalone" */
  source: string | null;
  versions: ToolchainVersion[];
  /** gh:当前登录用户名(gh auth status 解析;未登录为 null) */
  account: string | null;
  /**
   * 一次性状态提示(xcode / git 的「仅 CLT / 完整 Xcode / 都没装 / 路径陈旧」);
   * 其余工具无
   */
  hint?: ToolchainHint | null;
  caps: ToolchainCaps;
}

/**
 * 「更新」按钮的自动检测状态(check_toolchain_update)。
 *
 * `unknown` 与 `check_failed` 必须分开:前者是「这个工具/安装来源没有可用的
 * 查询通道」(xcode 只能走 App Store、git 由命令行工具或发行版管理),后者是
 * 「有通道但这次没查成」(网络/超时/输出解析不出)。两者都不能渲染成「已是最新」;
 * 前者无可重试,后者点「重试」会真的重查。
 */
export type ToolchainUpdateState = "unknown" | "check_failed" | "up_to_date" | "update_available";

/** 单个工具的更新检测结果 */
export interface ToolchainUpdateInfo {
  tool: string;
  state: ToolchainUpdateState;
  /** 可更新时的目标版本(远端查到的那个);包管理器只报「有/没有」时为 null */
  latest: string | null;
}
/** 工具链管理操作(toolchain_op 的 op 参数) */
export type ToolchainOp =
  | "install"
  | "update"
  | "uninstall"
  | "use"
  | "install_version"
  | "uninstall_version"
  | "login";

/** 只读系统信息(get_system_info);非 macOS 各字段全为 null。
 *  TZD-225 后关于页不再展示这些字段,消费方只剩 JDK 安装的 Rosetta 判定。 */
export interface SystemInfo {
  /** `sw_vers -productVersion`(如 "27.3") */
  productVersion: string | null;
  /** `sw_vers -buildVersion`(如 "26C5056a") */
  buildVersion: string | null;
  /** `uname -m`:内核给本进程报告的架构(原生 arm64,Rosetta 下 x86_64) */
  machine: string | null;
  /** `sysctl -n sysctl.proc_translated`:true = 正被 Rosetta 翻译;null = 未知 */
  procTranslated: boolean | null;
  /** `arch`:BSD 系 `arch` 命令的原始输出;Rosetta 下会报 `i386`,与 `machine` 不同 */
  arch: string | null;
  /** `arch` 与 `machine` 是否给出了不同的字符串(Rosetta 下为 true) */
  archDisagreesWithMachine: boolean;
}
