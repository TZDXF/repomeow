import { onBeforeUnmount, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { onCliDataChanged } from "@/lib/cli-sync";
import type { ProjectResourceKind } from "@/lib/project-ai-resources";
import {
  assignGlobalResource,
  importGlobalResource,
  listGlobalResources,
  type GlobalResourceDeployment,
  type GlobalResourceSnapshot,
  type GlobalResourceTarget,
} from "@/lib/global-ai-resources";

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** 全局部署的并发 revision 与逐 Agent 失败结果统一处理；页面切换后重新读取本机状态。 */
export function useGlobalResources(kind: ProjectResourceKind) {
  const { t } = useI18n(),
    snapshot = ref<GlobalResourceSnapshot | null>(null),
    pendingOverwrite = shallowRef<{
      resourceName: string;
      agentName: string;
      peers: { id: string; name: string; path: string }[];
      decide: (overwrite: boolean | null) => void;
    } | null>(null),
    loading = ref(false),
    busy = ref<string | null>(null);
  let sequence = 0;
  let disposed = false;
  onBeforeUnmount(() => {
    disposed = true;
    sequence++;
    pendingOverwrite.value?.decide(null);
  });
  onCliDataChanged(["resource", "project-ai"], async () => {
    if (!disposed && !busy.value && !pendingOverwrite.value) {
      await load();
    }
  });
  function agentName(id: string) {
    return snapshot.value?.targets.find((target) => target.id === id)?.name ?? id;
  }
  function removalSummary(resourceId?: string) {
    const deployments =
      snapshot.value?.deployments.filter((d) => d.resourceId === resourceId) ?? [];
    return deployments.map((d) => {
      const label = d.linked
        ? t("settings.resources.agents.detach")
        : t("settings.resources.agents.remove");
      return `${agentName(d.agentId)} · ${label}`;
    });
  }
  async function load() {
    const seq = ++sequence;
    loading.value = true;
    try {
      const next = await listGlobalResources(kind);
      if (seq === sequence) {
        snapshot.value = next;
      }
    } catch (error) {
      if (seq === sequence) {
        toast.error(errorText(error));
      }
    } finally {
      if (seq === sequence) {
        loading.value = false;
      }
    }
  }
  async function toggle(
    resourceId: string,
    resourceName: string,
    agent: GlobalResourceTarget,
    force = false,
  ) {
    if (!snapshot.value || busy.value) {
      return;
    }
    const key = `${resourceId}:${agent.id}`;
    busy.value = key;
    try {
      const existing = snapshot.value.deployments.find(
        (item) => item.resourceId === resourceId && item.agentId === agent.id,
      );
      const repair = force && !existing?.local && !existing?.linked;
      const request = {
        kind,
        resourceId,
        targetAgentId: agent.id,
        agentIds: !existing || repair ? [agent.id] : [],
        expectedRevision: snapshot.value.revision,
        ...(force && !existing?.linked ? { forceAgentId: agent.id } : {}),
      };
      let result = await assignGlobalResource(request);
      if (disposed) {
        return;
      }
      const peers = result.failures
        .filter(
          (failure) =>
            failure.code === "resource_library_global_overwrite_required" &&
            failure.resourceId === resourceId &&
            failure.agentId !== agent.id,
        )
        .map((failure) => ({
          id: failure.agentId,
          name: agentName(failure.agentId),
          path: failure.path,
        }));
      if (peers.length && peers.length === result.failures.length && !result.applied) {
        const choice = await new Promise<boolean | null>((decide) => {
          pendingOverwrite.value = { resourceName, agentName: agent.name, peers, decide };
        });
        pendingOverwrite.value = null;
        if (choice === null || disposed) {
          return;
        }
        result = await assignGlobalResource({
          ...request,
          overwriteAgentIds: choice ? peers.map((item) => item.id) : [],
        });
      }
      if (result.failures.length) {
        toast.error(
          t("settings.resources.global.failed", {
            name: resourceName,
            agent: agentName(result.failures[0].agentId),
            error:
              result.failures[0].code === "resource_library_global_link_read_only"
                ? t("errors.resource_library_global_link_read_only")
                : result.failures[0].message,
          }),
        );
      } else {
        let messageKey = "settings.resources.global.enabled";
        if (existing?.linked) {
          messageKey = "settings.resources.agents.detached";
        } else if (repair && existing) {
          messageKey = "settings.resources.global.synchronized";
        } else if (existing) {
          messageKey = "settings.resources.global.disabled";
        }
        toast.success(t(messageKey, { name: resourceName, agent: agent.name }));
      }
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      busy.value = null;
      if (!disposed) {
        await load();
      }
    }
  }
  /** 将 Agent 本地已存在的资源导入资源库并认领为托管配置;原文件/配置由后端保留。 */
  async function importLocal(resource: GlobalResourceDeployment): Promise<boolean> {
    if (!snapshot.value || busy.value || !resource.local || resource.kind !== kind) {
      return false;
    }
    busy.value = `${resource.resourceId}:${resource.agentId}`;
    try {
      await importGlobalResource({
        kind,
        resourceId: resource.resourceId,
        agentId: resource.agentId,
        expectedRevision: snapshot.value.revision,
      });
      toast.success(t("settings.resources.agents.addedToManagement", { name: resource.name }));
      return true;
    } catch (error) {
      toast.error(errorText(error));
      return false;
    } finally {
      busy.value = null;
      await load();
    }
  }
  /** 将单个库资源添加到多个 Agent；已有部署保持不变。 */
  async function add(resourceId: string, resourceName: string, agents: GlobalResourceTarget[]) {
    if (!snapshot.value || busy.value || !agents.length) {
      return false;
    }
    busy.value = resourceId;
    try {
      const deployedAgents = new Set(
        snapshot.value.deployments
          .filter((item) => item.resourceId === resourceId)
          .map((item) => item.agentId),
      );
      const additions = agents.filter((agent) => !deployedAgents.has(agent.id));
      const result = await assignGlobalResource({
        kind,
        resourceId,
        agentIds: [...new Set(additions.map((agent) => agent.id))],
        expectedRevision: snapshot.value.revision,
        preserveExisting: true,
      });
      if (result.failures.length) {
        const failure = result.failures[0];
        const agent = agents.find((item) => item.id === failure.agentId);
        toast.error(
          t("settings.resources.global.failed", {
            name: resourceName,
            agent: agent?.name ?? failure.agentId,
            error: failure.message,
          }),
        );
        return false;
      }
      toast.success(
        t("settings.resources.global.added", {
          name: resourceName,
          count: result.applied,
        }),
      );
      return true;
    } catch (error) {
      toast.error(errorText(error));
      return false;
    } finally {
      busy.value = null;
      await load();
    }
  }
  /** 在工具资源页把多个库资源加入同一个 Agent,逐项应用并汇总结果。 */
  async function addToAgent(
    agent: GlobalResourceTarget,
    resources: { id: string; name: string }[],
  ): Promise<number> {
    if (!snapshot.value || busy.value || !resources.length) {
      return 0;
    }
    busy.value = agent.id;
    let applied = 0,
      failedResource = "",
      firstError = "";
    try {
      for (const resource of resources) {
        if (!snapshot.value) {
          break;
        }
        if (
          snapshot.value.deployments.some(
            (item) => item.resourceId === resource.id && item.agentId === agent.id,
          )
        ) {
          continue;
        }
        try {
          const result = await assignGlobalResource({
            kind,
            resourceId: resource.id,
            agentIds: [agent.id],
            expectedRevision: snapshot.value.revision,
            preserveExisting: true,
          });
          if (result.failures.length) {
            failedResource ||= resource.name;
            firstError ||= result.failures[0].message;
          } else {
            applied += result.applied;
          }
        } catch (error) {
          failedResource ||= resource.name;
          firstError ||= String(error);
        }
        // 每次写入都会推进该类资源的部署清单 revision,下一项必须使用最新快照。
        await load();
      }
      if (applied) {
        toast.success(
          t("settings.resources.global.addedToAgent", { count: applied, agent: agent.name }),
        );
      }
      if (firstError) {
        toast.error(
          t("settings.resources.global.failed", {
            name: failedResource,
            agent: agent.name,
            error: firstError,
          }),
        );
      }
      return applied;
    } finally {
      busy.value = null;
      await load();
    }
  }
  /** 删除库条目前先撤销全部全局部署；任何 Agent 有手工修改都保留库条目供用户处理。 */
  async function remove(resourceId: string, resourceName: string): Promise<boolean> {
    if (!snapshot.value || busy.value) {
      return false;
    }
    busy.value = resourceId;
    try {
      const result = await assignGlobalResource({
        kind,
        resourceId,
        agentIds: [],
        removeAgentIds: snapshot.value.deployments
          .filter((item) => item.resourceId === resourceId)
          .map((item) => item.agentId),
        expectedRevision: snapshot.value.revision,
      });
      if (result.failures.length) {
        toast.error(
          t("settings.resources.global.removeFailed", {
            name: resourceName,
            error: result.failures[0].message,
          }),
        );
        return false;
      }
      return true;
    } catch (error) {
      toast.error(errorText(error));
      return false;
    } finally {
      busy.value = null;
      await load();
    }
  }
  return {
    snapshot,
    loading,
    busy,
    pendingOverwrite,
    removalSummary,
    load,
    importLocal,
    add,
    addToAgent,
    toggle,
    remove,
  };
}
