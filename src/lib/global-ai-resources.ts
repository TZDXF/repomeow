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
}
export interface GlobalDiscoveredResource {
  kind: ProjectResourceKind;
  agentId: string;
  name: string;
  path: string;
  /** 是否为符号链接/重解析点;只读扫描不会修改链接或其目标。 */
  linked: boolean;
}
export interface GlobalResourceSnapshot {
  revision: string;
  targets: GlobalResourceTarget[];
  deployments: GlobalResourceDeployment[];
  /** Agent 中已存在但尚未登记到喵库部署清单的资源。 */
  discovered: GlobalDiscoveredResource[];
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
