import type { CustomCommand } from "./project";
import type { HiddenItem } from "./open";

/** 详情页首屏聚合数据(get_project_overview 一次 IPC 返回) */
export interface ProjectOverview {
  hidden_items: HiddenItem[];
  custom_commands: CustomCommand[];
}

/** 可标记为「常用」的命令类型 */
export type PinKind =
  | "packageScript"
  | "composeFile"
  | "composeService"
  | "customCommand"
  | "javaBuild";

/**
 * 一条被标记为「常用」的命令,在托盘弹窗项目列表中可直接执行
 * target_key: packageScript = "<dir>\n<name>";composeFile = 文件相对路径;
 *             composeService = "<file>\n<service>";customCommand = 命令 id;
 *             javaBuild = "<dir>\n<tool>"
 * command: npm/自定义/javaBuild 为完整命令(javaBuild 执行时按项目解析 JAVA_HOME 注入);
 *          compose 类为基础前缀 `docker compose -f "..."`,动作在执行时拼接
 */
export interface PinnedCommand {
  id: number;
  project_id: number;
  kind: PinKind;
  target_key: string;
  label: string;
  command: string;
  /** 可选工作目录:相对项目根(monorepo 子包),执行时拼接 project.path,迁移目录后仍可用 */
  cwd: string | null;
  /** SQLite 持久化的卡片覆盖；null 表示跟随命令和当前语言。 */
  card_name: string | null;
  card_description: string | null;
  card_icon: string | null;
  sort_order: number | null;
  description: string | null;
  /** 自定义命令的图标名(后端 list 时实时 JOIN custom_commands,其他 kind 为 null) */
  icon: string | null;
  created_at: number;
}
