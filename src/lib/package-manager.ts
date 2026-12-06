/**
 * 包脚本命令的拼装(纯函数,便于单测)。
 *
 * 包管理器由后端 `scan_project_assets` 判定(`packageManager` 字段 → lockfile → npm),
 * 前端只负责拼命令:此前写死 `npm run <script>`,与本项目「禁用 npm、用 pnpm」的约定
 * 冲突,也让 pnpm-only 用户在 macOS 上点一下就失败。
 *
 * 未知值一律退回 npm:后端未来新增管理器时,前端宁可给旧行为也不要拼出一条
 * 不存在的可执行命令(与后端 `resolve_package_manager` 的白名单口径一致)。
 */
const KNOWN_MANAGERS = new Set(["pnpm", "yarn", "bun", "npm"]);

export interface ScriptGroupLike {
  package_manager?: string | null;
}

export interface ScriptLike {
  name: string;
}

/** 实际使用的包管理器名(白名单外一律 npm) */
export function resolveManager(group: ScriptGroupLike): string {
  const manager = (group.package_manager ?? "").trim().toLowerCase();
  return KNOWN_MANAGERS.has(manager) ? manager : "npm";
}

/** 在某包内跑某脚本的完整命令 */
export function packageScriptCommand(group: ScriptGroupLike, script: ScriptLike): string {
  return `${resolveManager(group)} run ${script.name}`;
}
