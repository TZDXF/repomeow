import type { Component } from "vue";
import {
  Blocks,
  Bot,
  Brain,
  Braces,
  Command,
  Code,
  CodeXml,
  Coffee,
  Cog,
  Cpu,
  FolderOpen,
  Ghost,
  Globe,
  Rocket,
  Sparkles,
  SquareCode,
  Terminal,
  Wind,
  Worm,
  Zap,
} from "@lucide/vue";
import { commandIcon } from "@/lib/command-icons";
import { isMacOS } from "@/lib/platform";
import { cmd } from "@/lib/tauri";
import type { CustomOpenWith, EditorKind, OpenWithId } from "@/types";

/** 打开方式选项元数据 —— 三处共享(OpenWithMenu 下拉 / OpenWithSettings / ProjectActionsMenu) */
export interface BuiltInOpenWithOption {
  id: EditorKind;
  kind: EditorKind;
  icon: Component;
  labelKey: string;
  descKey: string;
  custom: false;
}

export interface CustomOpenWithOption {
  id: `custom:${string}`;
  name: string;
  command: string;
  icon: Component;
  custom: true;
}

export type OpenWithOption = BuiltInOpenWithOption | CustomOpenWithOption;

export const OPEN_WITH_OPTIONS: readonly BuiltInOpenWithOption[] = [
  {
    id: "explorer",
    kind: "explorer",
    icon: FolderOpen,
    labelKey: "openWith.explorer",
    descKey: "openWith.openInExplorer",
    custom: false,
  },
  {
    id: "vscode",
    kind: "vscode",
    icon: Code,
    labelKey: "openWith.vscode",
    descKey: "openWith.openInVscode",
    custom: false,
  },
  {
    id: "cursor",
    kind: "cursor",
    icon: SquareCode,
    labelKey: "openWith.cursor",
    descKey: "openWith.openInCursor",
    custom: false,
  },
  {
    id: "windsurf",
    kind: "windsurf",
    icon: Wind,
    labelKey: "openWith.windsurf",
    descKey: "openWith.openInWindsurf",
    custom: false,
  },
  {
    id: "trae",
    kind: "trae",
    icon: Sparkles,
    labelKey: "openWith.trae",
    descKey: "openWith.openInTrae",
    custom: false,
  },
  {
    id: "chatgpt",
    kind: "chatgpt",
    icon: Bot,
    labelKey: "openWith.chatgpt",
    descKey: "openWith.openInChatgpt",
    custom: false,
  },
  {
    id: "zcode",
    kind: "zcode",
    icon: Blocks,
    labelKey: "openWith.zcode",
    descKey: "openWith.openInZcode",
    custom: false,
  },
  {
    id: "kiro",
    kind: "kiro",
    icon: Ghost,
    labelKey: "openWith.kiro",
    descKey: "openWith.openInKiro",
    custom: false,
  },
  {
    id: "devin",
    kind: "devin",
    icon: Command,
    labelKey: "openWith.devin",
    descKey: "openWith.openInDevin",
    custom: false,
  },
  {
    id: "claude",
    kind: "claude",
    icon: Brain,
    labelKey: "openWith.claude",
    descKey: "openWith.openInClaude",
    custom: false,
  },
  {
    id: "vscodium",
    kind: "vscodium",
    icon: CodeXml,
    labelKey: "openWith.vscodium",
    descKey: "openWith.openInVscodium",
    custom: false,
  },
  {
    id: "zed",
    kind: "zed",
    icon: Zap,
    labelKey: "openWith.zed",
    descKey: "openWith.openInZed",
    custom: false,
  },
  {
    id: "sublime",
    kind: "sublime",
    icon: Braces,
    labelKey: "openWith.sublime",
    descKey: "openWith.openInSublime",
    custom: false,
  },
  {
    id: "idea",
    kind: "idea",
    icon: Coffee,
    labelKey: "openWith.idea",
    descKey: "openWith.openInIdea",
    custom: false,
  },
  {
    id: "webstorm",
    kind: "webstorm",
    icon: Globe,
    labelKey: "openWith.webstorm",
    descKey: "openWith.openInWebstorm",
    custom: false,
  },
  {
    id: "goland",
    kind: "goland",
    icon: Rocket,
    labelKey: "openWith.goland",
    descKey: "openWith.openInGoland",
    custom: false,
  },
  {
    id: "pycharm",
    kind: "pycharm",
    icon: Worm,
    labelKey: "openWith.pycharm",
    descKey: "openWith.openInPycharm",
    custom: false,
  },
  {
    id: "clion",
    kind: "clion",
    icon: Cpu,
    labelKey: "openWith.clion",
    descKey: "openWith.openInClion",
    custom: false,
  },
  {
    id: "rustrover",
    kind: "rustrover",
    icon: Cog,
    labelKey: "openWith.rustrover",
    descKey: "openWith.openInRustrover",
    custom: false,
  },
  {
    id: "xcode",
    kind: "xcode",
    icon: Code,
    labelKey: "openWith.xcode",
    descKey: "openWith.openInXcode",
    custom: false,
  },
  {
    id: "terminal",
    kind: "terminal",
    icon: Terminal,
    labelKey: "openWith.terminal",
    descKey: "openWith.openInTerminal",
    custom: false,
  },
] as const;

/**
 * 内置打开方式的名称键。macOS 上没有「资源管理器」这一概念,同一个入口就是访达(Finder),
 * 名称必须随平台切换(i18n 键列表本身与平台无关,判定放在这里,三个展示点共用)。
 */
export function openWithLabelKey(option: BuiltInOpenWithOption, macOS = isMacOS()): string {
  return option.kind === "explorer" && macOS ? "openWith.finder" : option.labelKey;
}

/** 内置打开方式的描述键,平台规则同 `openWithLabelKey`(项目操作菜单用它做菜单项文案)。 */
export function openWithDescKey(option: BuiltInOpenWithOption, macOS = isMacOS()): string {
  return option.kind === "explorer" && macOS ? "openWith.openInFinder" : option.descKey;
}

export function customOpenWithId(id: string): `custom:${string}` {
  return `custom:${id}`;
}

export function isCustomOpenWithId(id: string): id is `custom:${string}` {
  return id.startsWith("custom:");
}

export function isOpenWithId(
  value: unknown,
  customOpenWith: readonly CustomOpenWith[],
): value is OpenWithId {
  return (
    OPEN_WITH_OPTIONS.some((option) => option.id === value) ||
    (typeof value === "string" &&
      isCustomOpenWithId(value) &&
      customOpenWith.some((option) => customOpenWithId(option.id) === value))
  );
}

export function openWithOptions(customOpenWith: readonly CustomOpenWith[]): OpenWithOption[] {
  return [
    ...OPEN_WITH_OPTIONS,
    ...customOpenWith.map((option) => ({
      id: customOpenWithId(option.id),
      name: option.name,
      command: option.command,
      icon: commandIcon(option.icon) ?? Terminal,
      custom: true as const,
    })),
  ];
}

/**
 * 归一化打开方式顺序:过滤无效项,末尾按默认顺序补齐新增项,保证始终覆盖全部选项。
 * 自定义项被删除后会自动从旧排序中剔除。
 */
export function normalizeOpenWithOrder(
  saved: readonly unknown[],
  customOpenWith: readonly CustomOpenWith[] = [],
): OpenWithId[] {
  const all = openWithOptions(customOpenWith).map((option) => option.id),
    kept = saved.filter((id): id is OpenWithId => all.includes(id as OpenWithId));
  return [...kept, ...all.filter((id) => !kept.includes(id))];
}

/** 按用户自定义顺序排序打开方式选项(设置页拖拽排序的结果,三处共享) */
export function sortOpenWithOptions(
  order: readonly OpenWithId[],
  customOpenWith: readonly CustomOpenWith[] = [],
): OpenWithOption[] {
  const rank = new Map(order.map((id, index) => [id, index]));
  return [...openWithOptions(customOpenWith)].sort(
    (a, b) =>
      (rank.get(a.id) ?? Number.MAX_SAFE_INTEGER) - (rank.get(b.id) ?? Number.MAX_SAFE_INTEGER),
  );
}

/** 编辑器可用性:kind → 是否已安装(CLI 在 PATH 中);不含 explorer / terminal */
export type EditorAvailability = Partial<Record<EditorKind, boolean>>;

let availabilityPromise: Promise<EditorAvailability> | null = null;

/** 探测所有命令类编辑器可用性(后端探测一次并持久缓存,前端模块级只请求一次) */
export function getEditorAvailability(): Promise<EditorAvailability> {
  availabilityPromise ??= cmd<EditorAvailability>("detect_editors").catch(
    () => ({}) satisfies EditorAvailability,
  );
  return availabilityPromise;
}

/** 编辑器真实图标:kind → `data:image/png;base64,…`(提取失败无该键或为 null) */
export type EditorIconMap = Record<string, string | null>;

let iconsPromise: Promise<EditorIconMap> | null = null;

/**
 * 取编辑器真实图标(后端从本机 exe / .app 提取并缓存;失败返回空表,前端回退 lucide 图标)。
 * 返回的是 data URL 而不是文件路径:图标缓存落在数据目录,而 asset 协议的 deny 清单
 * 屏蔽了该目录,convertFileSrc 得到的 asset URL 会一律 403(详见后端 editor_icon.rs)。
 */
export function getEditorIcons(): Promise<EditorIconMap> {
  iconsPromise ??= cmd<EditorIconMap>("get_editor_icons").catch(() => ({}));
  return iconsPromise;
}

/** 以某种方式打开项目目录。 */
export function openProjectWith(option: OpenWithOption, path: string): Promise<void> {
  if (option.custom) {
    return cmd("open_with_custom_command", { path, command: option.command, line: null });
  }
  return cmd("open_with", { path, kind: option.kind });
}

/** 以某种方式打开文件或目录,可选传入行号。 */
export function openPathWith(
  option: OpenWithOption,
  path: string,
  line: number | null = null,
): Promise<void> {
  if (option.custom) {
    return cmd("open_with_custom_command", { path, command: option.command, line });
  }
  return cmd("open_in_editor", { path, kind: option.kind, line });
}

/**
 * 以系统默认程序打开本地文件/目录(Markdown 链接、文件抽屉、技能目录)。
 * 不用 opener 插件的前端 openPath:那是 `opener:allow-open-path` 通配授权,
 * 等价于把任意路径(含 .exe/.bat/.js)交给系统执行;改走后端 open_path 命令,
 * 由 Rust 侧校验扩展名黑名单后再交给默认处理程序。
 */
export function openLocalPath(path: string): Promise<void> {
  return cmd("open_path", { path });
}

/** 平台内置方式,无需探测 */
const ALWAYS_AVAILABLE: ReadonlySet<EditorKind> = new Set(["explorer", "terminal"]);

/**
 * 某内置打开方式是否不可用(未确认已安装)。自定义命令由用户负责可执行性,始终展示;
 * explorer / terminal 为平台固有能力,同样始终展示。
 * 其余内置项只有探测结果明确为 true 才展示:探测中(null)、部分/旧缓存缺键(undefined)、
 * 明确未安装(false)或探测失败(空表)一律不展示,保证列表只出现已安装的应用。
 */
export function isEditorUnavailable(
  option: OpenWithOption | EditorKind,
  availability: EditorAvailability | null,
): boolean {
  if (typeof option !== "string" && option.custom) {
    return false;
  }
  const kind = typeof option === "string" ? option : option.kind;
  if (ALWAYS_AVAILABLE.has(kind)) {
    return false;
  }
  return availability?.[kind] !== true;
}
