import type { DockerHookAction } from "./project-hooks";

/** 命令库与 Hook 共用的 Compose 常用动作(顺序即列表顺序)。 */
export type ComposeActionKey = "up" | "buildUp" | "build" | "restart" | "pull" | "stop" | "down";

export interface ComposeActionSpec {
  key: ComposeActionKey;
  /** 追加在 `docker compose -f ...` 之后的参数(不含服务名)。 */
  suffix: string;
  hookAction: DockerHookAction;
  build: boolean;
}

/** 整份 compose 文件可执行的动作。 */
export const COMPOSE_FILE_ACTIONS: readonly ComposeActionSpec[] = [
  { key: "up", suffix: "up -d", hookAction: "up", build: false },
  { key: "buildUp", suffix: "up -d --build", hookAction: "up", build: true },
  { key: "build", suffix: "build", hookAction: "build", build: false },
  { key: "restart", suffix: "restart", hookAction: "restart", build: false },
  { key: "pull", suffix: "pull", hookAction: "pull", build: false },
  { key: "stop", suffix: "stop", hookAction: "stop", build: false },
  { key: "down", suffix: "down", hookAction: "down", build: false },
];

/** 单个服务可执行的动作:服务级不支持 down(与 Docker 卡片一致)。 */
export const COMPOSE_SERVICE_ACTIONS: readonly ComposeActionSpec[] = COMPOSE_FILE_ACTIONS.filter(
  (action) => action.key !== "down",
);

/** 按动作 key 取动作规格,用于命令库行 -> Hook action_config 的转换。 */
export function composeActionByKey(key: string): ComposeActionSpec | undefined {
  return COMPOSE_FILE_ACTIONS.find((action) => action.key === key);
}
