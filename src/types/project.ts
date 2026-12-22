import type { GitStatus } from "./git";
import type { JavaBuildGroup } from "./java";

export interface Tag {
  id: number;
  name: string;
  color: string;
}

export interface Project {
  id: number;
  path: string;
  name: string;
  description: string;
  tags: Tag[];
  git: GitStatus | null;
  /** 登记的目录当前是否仍存在(被移动/删除/盘符离线时为 false) */
  path_exists: boolean;
  archived_at: number | null;
  /** 收藏时间(null = 未收藏;列表中收藏项目置顶,组内按收藏时间倒序) */
  favorited_at: number | null;
  /** 跟踪更新:开启后远端有更新时后台自动快进拉取(无法快进即取消,不提醒) */
  auto_pull: boolean;
  /** Wiki 自动增量更新(项目级):本地 HEAD 变化且 relevantFiles 命中时自动增量更新 */
  wiki_auto_update: boolean;
  /** 项目级「代码更新通知」:跟踪更新拉取到的更新是否推送到通知渠道 */
  notify_git_update: boolean;
  /** 项目级「Wiki 更新通知」:Wiki 自动增量更新完成是否推送到通知渠道 */
  notify_wiki_update: boolean;
  created_at: number;
  updated_at: number;
}

export interface PackageScript {
  name: string;
  command: string;
}

/** 一个 package.json 的 scripts 分组(monorepo 下可能有多个) */
export interface PackageScriptsGroup {
  /** package.json 所在目录的相对路径('/' 分隔),根目录为 "." */
  dir: string;
  /** package.json 的 name 字段,可能为空 */
  package_name: string | null;
  /**
   * 该包该用哪个包管理器跑脚本("pnpm" / "yarn" / "bun" / "npm")——
   * 后端按 packageManager 字段 → lockfile → 默认 npm 判定。
   * 后端旧版本无该字段时按 npm 处理(向下兼容)。
   */
  package_manager?: string;
  scripts: PackageScript[];
}

export interface CustomCommand {
  id: number;
  project_id: number;
  name: string;
  command: string;
  description: string;
  icon: string;
  sort_order: number;
}

/** Hook 阶段:前 7 个为事后旁路阶段,后 3 个为前置拦截型阶段(失败会中止触发方主流程) */
export type ProjectHookStage =
  | "code_update"
  | "branch_switch"
  | "commit"
  | "push"
  | "worktree_create"
  | "wiki_update"
  | "report_after"
  | "before_pull"
  | "before_push"
  | "before_report";

/** Hook 种类:前 4 种为命令型,后 2 种为非命令动作 */
export type ProjectHookKind =
  | "packageScript"
  | "customCommand"
  | "inlineCommand"
  | "dockerCompose"
  | "webhook"
  | "aiPrompt";

export type ProjectHookWaitMode = "exit" | "spawn";
export type ProjectHookOnFailure = "continue" | "stop";
export type ProjectHookSourceFilter = "all" | "manual" | "automatic";
export type ProjectHookCwdMode = "project" | "worktree";
export type ProjectHookRunStatus =
  | "queued"
  | "running"
  | "succeeded"
  | "failed"
  | "timeout"
  | "skipped";

/** 项目阶段 Hook 配置 */
export interface ProjectHook {
  id: number;
  project_id: number;
  stage: ProjectHookStage;
  kind: ProjectHookKind;
  /**
   * packageScript = "<dir>\n<name>";customCommand = 命令 id 字符串;
   * inlineCommand / aiPrompt = 命令或提示词文本;dockerCompose / webhook = compose 文件相对路径或 URL
   */
  target_key: string;
  label: string;
  args: string;
  /** 动作附加 JSON 字符串(webhook: method/headers;dockerCompose: action/services/build;aiPrompt: systemPrompt/maxOutputTokens) */
  action_config: string;
  /** 相对基础工作目录的子目录 cwd 覆盖 */
  working_dir: string;
  enabled: boolean;
  /** 0 表示不限时 */
  timeout_secs: number;
  wait_mode: ProjectHookWaitMode;
  on_failure: ProjectHookOnFailure;
  branch_filter: string;
  path_filter: string;
  source_filter: ProjectHookSourceFilter;
  cwd_mode: ProjectHookCwdMode;
  notify_on_failure: boolean;
  sort_order: number;
  created_at: number;
  updated_at: number;
}

export interface ProjectHookInput {
  stage: ProjectHookStage;
  kind: ProjectHookKind;
  targetKey: string;
  label: string;
  args: string;
  actionConfig: string;
  workingDir: string;
  enabled: boolean;
  timeoutSecs: number;
  waitMode: ProjectHookWaitMode;
  onFailure: ProjectHookOnFailure;
  branchFilter: string;
  pathFilter: string;
  sourceFilter: ProjectHookSourceFilter;
  cwdMode: ProjectHookCwdMode;
  notifyOnFailure: boolean;
}

export interface ProjectHookRun {
  id: number;
  batch_id: string;
  hook_id: number | null;
  project_id: number;
  stage: string;
  label: string;
  kind: string;
  status: ProjectHookRunStatus;
  trigger_source: string;
  exit_code: number | null;
  session_id: number | null;
  error_message: string;
  output_summary: string;
  started_at: number;
  finished_at: number | null;
  duration_ms: number | null;
}

export interface CopyHooksResult {
  added: number;
  skipped_labels: string[];
}

export interface NativeGitHookEntry {
  name: string;
  path: string;
  exists: boolean;
  executable: boolean;
}

export interface NativeGitHooksInfo {
  hooks_dir: string;
  core_hooks_path: string | null;
  hooks: NativeGitHookEntry[];
}

/** 一条可浏览器访问的端口映射:宿主机发布端口 -> 容器端口 */
export interface ComposePort {
  /** 宿主机发布端口(浏览器访问入口) */
  published: number;
  /** 容器内目标端口 */
  target: number;
}

/** compose 文件中的一个服务及其对外可访问的宿主机端口 */
export interface ComposeService {
  name: string;
  /** 端口映射(按发布端口去重升序);仅含可浏览器访问的固定发布端口 */
  ports: ComposePort[];
}

export interface ComposeFile {
  /** 相对项目根的路径('/' 分隔),如 "compose.yml" 或 "deploy/app.yml" */
  path: string;
  file_name: string;
  services: ComposeService[];
}

/** `docker compose ps` 查询到的单个服务运行状态 */
export interface ComposeServiceState {
  name: string;
  running: boolean;
  /** 原始状态文案,如 "Up 2 hours" / "Exited (0) 5 minutes ago" */
  status: string;
}

/** scan_project_assets 一次返回的项目资产扫描结果(后端单次目录遍历同时产出) */
export interface ProjectAssets {
  package_scripts: PackageScriptsGroup[];
  compose_files: ComposeFile[];
  java_builds: JavaBuildGroup[];
}
