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
}) => cmd<GlobalAssignResult>("global_ai_assign", input);
