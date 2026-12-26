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
  failures: { agentId: string; code: string; message: string }[];
}
export const listGlobalResources = (kind: ProjectResourceKind) =>
  cmd<GlobalResourceSnapshot>("global_ai_resources", { kind });
export const assignGlobalResource = (input: {
  kind: ProjectResourceKind;
  resourceId: string;
  agentIds: string[];
  expectedRevision: string;
  forceAgentId?: string;
  /** 仅新增未部署的 Agent，跳过并保留所有已有部署（不更新也不移除）。 */
  preserveExisting?: boolean;
}) => cmd<GlobalAssignResult>("global_ai_assign", input);
