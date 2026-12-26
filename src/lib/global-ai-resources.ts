import { cmd } from "@/lib/tauri";
import type { DeploymentState, ProjectResourceKind } from "@/lib/project-ai-resources";

export interface GlobalResourceTarget {
  id: string;
  name: string;
  skillPath: string;
  mcpPath: string;
}
export interface GlobalResourceDeployment {
  kind: ProjectResourceKind;
  agentId: string;
  resourceId: string;
  name: string;
  path: string;
  fingerprint: string;
  status: DeploymentState;
  local: boolean;
  linked: boolean;
}
export interface GlobalResourceSnapshot {
  revision: string;
  targets: GlobalResourceTarget[];
  deployments: GlobalResourceDeployment[];
}
export interface GlobalAssignResult {
  applied: number;
  failures: {
    agentId: string;
    resourceId: string;
    name: string;
    path: string;
    code: string;
    message: string;
  }[];
}
export interface GlobalImportOutcome {
  resourceId: string;
  /** 资源库已存在同名条目(直接认领,未新建)。 */
  existed: boolean;
}
export const listGlobalResources = (kind: ProjectResourceKind) =>
  cmd<GlobalResourceSnapshot>("global_ai_resources", { kind });
export const assignGlobalResource = (input: {
  kind: ProjectResourceKind;
  resourceId: string;
  agentIds: string[];
  expectedRevision: string;
  /** 单项操作只允许 agentIds 为 [targetAgentId]（写入）或 []（移除）。 */
  targetAgentId?: string;
  forceAgentId?: string;
  /** 省略时先检查跨 Agent 冲突，[] 明确保留其他部署。 */
  overwriteAgentIds?: string[];
  /** 删除库条目时用户明确确认撤销的全部 Agent。 */
  removeAgentIds?: string[];
  /** 仅新增未部署的 Agent，跳过并保留所有已有部署（不更新也不移除）。 */
  preserveExisting?: boolean;
}) => cmd<GlobalAssignResult>("global_ai_assign", input);
/** 将 Agent 本地资源收入资源库并认领为托管配置,不覆盖原文件/配置。 */
export const importGlobalResource = (input: {
  kind: ProjectResourceKind;
  resourceId: string;
  agentId: string;
  expectedRevision: string;
}) => cmd<GlobalImportOutcome>("global_ai_import", input);
