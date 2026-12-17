import { onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import type { ProjectResourceKind } from "@/lib/project-ai-resources";
import {
  assignGlobalResource,
  listGlobalResources,
  type GlobalResourceSnapshot,
  type GlobalResourceTarget,
} from "@/lib/global-ai-resources";

/** 全局部署的并发 revision 与逐 Agent 失败结果统一处理；页面切换后重新读取本机状态。 */
export function useGlobalResources(kind: ProjectResourceKind) {
  const { t } = useI18n(),
    snapshot = ref<GlobalResourceSnapshot | null>(null),
    loading = ref(false),
    busy = ref<string | null>(null);
  let sequence = 0;
  onBeforeUnmount(() => sequence++);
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
        toast.error(String(error));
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
      const current = snapshot.value.deployments.filter(
        (item) => item.resourceId === resourceId && item.agentId !== agent.id,
      );
      const exists = snapshot.value.deployments.some(
        (item) => item.resourceId === resourceId && item.agentId === agent.id,
      );
      const result = await assignGlobalResource({
        kind,
        resourceId,
        agentIds: [...current.map((item) => item.agentId), ...(!exists || force ? [agent.id] : [])],
        expectedRevision: snapshot.value.revision,
        ...(force ? { forceAgentId: agent.id } : {}),
      });
      if (result.failures.length) {
        toast.error(
          t("settings.resources.global.failed", {
            name: resourceName,
            agent: agent.name,
            error: result.failures[0].message,
          }),
        );
      } else {
        let messageKey = "settings.resources.global.enabled";
        if (force && exists) {
          messageKey = "settings.resources.global.synchronized";
        } else if (exists) {
          messageKey = "settings.resources.global.disabled";
        }
        toast.success(t(messageKey, { name: resourceName, agent: agent.name }));
      }
    } catch (error) {
      toast.error(String(error));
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
      toast.error(String(error));
      return false;
    } finally {
      busy.value = null;
      await load();
    }
  }
  return { snapshot, loading, busy, load, toggle, remove };
}
