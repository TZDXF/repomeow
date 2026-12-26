import { ref, watch, type Ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  assignLocalProjectResource,
  assignProjectResource,
  deleteUnmanagedProjectResource,
  importProjectResource,
  loadProjectResources,
  removeProjectResource,
  type ProjectAiTarget,
  type ProjectResourceKind,
  type ProjectResourceSnapshot,
  type ResourceAssignResult,
  type ResourceChoice,
  type ResourceDeployment,
} from "@/lib/project-ai-resources";
import {
  localImportTargetOf,
  localResourceForItem,
  resourceSelectable,
  type UnmanagedItem,
} from "./use-project-resource-data";

export interface ResourceActionsOptions {
  projectPath: () => string;
  kind: () => ProjectResourceKind;
  targets: () => ProjectAiTarget[];
  data: Ref<ProjectResourceSnapshot | null>;
  records: (id: string) => ResourceDeployment[];
  /** 变更后不自行刷新:通知父组件先重扫 assets,再由 revision 驱动数据层静默刷新,避免托管/非托管数据错位导致的闪烁。 */
  changed: () => void;
}

/**
 * 项目资源动作层:Agent 分配切换、本地/非托管导入、托管移除与非托管删除。
 * 所有写操作携带 expectedRevision 做乐观并发控制;批量操作逐项重取快照拿最新
 * revision(上一步写入会使其失效);toggling/importing/removing 为防重入锁。
 */
export function useResourceActions(options: ResourceActionsOptions) {
  const { t } = useI18n(),
    removeTargets = ref<ResourceChoice[]>([]),
    removing = ref(false),
    unmanagedRemoveTarget = ref<UnmanagedItem | null>(null),
    removingUnmanaged = ref(false),
    importing = ref<string | null>(null),
    toggling = ref("");
  // 项目/类别切换:重置动作层瞬态(数据层自行重置快照与筛选)
  watch(
    () => [options.projectPath(), options.kind()],
    () => {
      removeTargets.value = [];
      unmanagedRemoveTarget.value = null;
      toggling.value = "";
    },
  );

  /** 汇总单资源分配结果:部分/全部失败时给出 Agent 级原因与冲突处理提示,不笼统误报成功。 */
  function reportAssignResult(result: ResourceAssignResult): boolean {
    if (!result.failures.length) {
      return true;
    }
    const details = result.failures
      .map((f) => {
        const name = options.targets().find((t) => t.id === f.agentId)?.name ?? f.agentId;
        return `${name}: ${f.message || f.code}`;
      })
      .join("\n");
    toast.error(
      result.applied > 0
        ? t("projectAi.partial", { count: result.applied, failed: result.failures.length })
        : t("projectAi.actionFailed"),
      { description: `${details}\n${t("projectAi.conflictHint")}` },
    );
    return false;
  }

  /** local: 资源对应的本地来源参数(优先取后端 localSource,兼容旧快照按 id/记录解析)。 */
  function localAssignSourceOf(
    resource: ResourceChoice,
    records: ResourceDeployment[],
  ): { source: string; name?: string } | null {
    return localImportTargetOf(resource, records, options.kind());
  }

  /** 点击 Agent 标签即切换部署:新增勾选或解除该 Agent 的托管配置;本地直管条目走本地来源部署。 */
  async function toggleAgent(resource: ResourceChoice, agent: ProjectAiTarget) {
    if (
      !options.data.value ||
      toggling.value ||
      !resourceSelectable(resource, agent, options.records(resource.id))
    ) {
      return;
    }
    const current = new Set(options.records(resource.id).map((d) => d.agentId));
    if (current.has(agent.id)) {
      current.delete(agent.id);
    } else {
      current.add(agent.id);
    }
    const localSource =
      resource.id.startsWith("local:") || resource.localSource
        ? localAssignSourceOf(resource, options.records(resource.id))
        : null;
    toggling.value = `${resource.id}:${agent.id}`;
    try {
      const input = {
          path: options.projectPath(),
          kind: options.kind(),
          agentIds: [...current],
          expectedRevision: options.data.value.revision,
        },
        result =
          localSource !== null
            ? await assignLocalProjectResource({
                ...input,
                source: localSource.source,
                name: localSource.name,
              })
            : await assignProjectResource({
                ...input,
                resourceId: resource.id,
              });
      if (reportAssignResult(result)) {
        toast.success(t("projectAi.applied", { count: result.applied }));
      }
      options.changed();
    } catch (e) {
      toast.error(String(e));
    } finally {
      toggling.value = "";
    }
  }

  /**
   * 非托管资源直接配置 Agent(无需导入资源库):直接把点击后的目标 Agent 集合交给
   * 本地来源部署接口,一次调用完成来源记录与目标部署;来源原始文件/配置不会被删除或覆盖。
   */
  async function configureUnmanaged(item: UnmanagedItem, agent: ProjectAiTarget) {
    if (!options.data.value || toggling.value) {
      return;
    }
    const existingLocal = localResourceForItem(options.data.value.resources, options.kind(), item),
      current = new Set(
        existingLocal ? options.records(existingLocal.id).map((d) => d.agentId) : [],
      );
    if (current.has(agent.id)) {
      current.delete(agent.id);
    } else {
      current.add(agent.id);
    }
    toggling.value = `${item.key}:${agent.id}`;
    try {
      const result = await assignLocalProjectResource({
        path: options.projectPath(),
        kind: options.kind(),
        source: item.source,
        name: options.kind() === "mcp" ? item.name : undefined,
        agentIds: [...current],
        expectedRevision: options.data.value.revision,
      });
      if (reportAssignResult(result)) {
        toast.success(t("projectAi.applied", { count: result.applied }));
      }
      options.changed();
    } catch (e) {
      toast.error(String(e));
    } finally {
      toggling.value = "";
    }
  }

  /** 已认领的本地来源收入资源库(migrate_local 改挂库资源 ID)。 */
  async function importLocal(resource: ResourceChoice) {
    const target = localImportTargetOf(resource, options.records(resource.id), options.kind());
    if (!options.data.value || importing.value || !target) {
      return;
    }
    importing.value = resource.id;
    try {
      await importProjectResource({
        path: options.projectPath(),
        kind: options.kind(),
        source: target.source,
        name: target.name,
        expectedRevision: options.data.value.revision,
      });
      toast.success(t("projectAi.imported", { name: resource.name }));
      options.changed();
    } catch (e) {
      toast.error(String(e));
    } finally {
      importing.value = null;
    }
  }

  async function importUnmanaged(item: UnmanagedItem) {
    if (!options.data.value || importing.value) {
      return;
    }
    importing.value = item.key;
    try {
      // skills 同名合并行:逐目录导入(同名复用同一库条目,各目录归属 Agent 按现状认领);
      // 每次导入会使 revision 失效,逐项重取快照。
      for (const source of item.sources) {
        const snapshot = await loadProjectResources(options.projectPath(), options.kind());
        await importProjectResource({
          path: options.projectPath(),
          kind: options.kind(),
          source,
          name: options.kind() === "mcp" ? item.name : undefined,
          expectedRevision: snapshot.revision,
        });
      }
      toast.success(t("projectAi.imported", { name: item.name }));
      options.changed();
    } catch (e) {
      toast.error(String(e));
    } finally {
      importing.value = null;
    }
  }

  /** 删除非托管资源:经后端校验未托管后直接清理磁盘文件/配置条目,成功后走父组件统一刷新。 */
  async function confirmRemoveUnmanaged() {
    const target = unmanagedRemoveTarget.value;
    if (!target || !options.data.value || removingUnmanaged.value) {
      return;
    }
    removingUnmanaged.value = true;
    try {
      // skills 同名合并行:逐目录删除;每次删除会使 revision 失效,逐项重取快照。
      for (const source of target.sources) {
        const snapshot = await loadProjectResources(options.projectPath(), options.kind());
        await deleteUnmanagedProjectResource({
          path: options.projectPath(),
          kind: options.kind(),
          source,
          name: options.kind() === "mcp" ? target.name : undefined,
          expectedRevision: snapshot.revision,
        });
      }
      toast.success(t("projectAi.removed", { name: target.name }));
      unmanagedRemoveTarget.value = null;
      options.changed();
    } catch (e) {
      toast.error(String(e));
    } finally {
      removingUnmanaged.value = false;
    }
  }

  /** 批量移除:逐项执行,每项执行前重取快照拿到最新 revision(上一次移除会使其失效)。 */
  async function confirmRemove() {
    const targets = removeTargets.value;
    if (!targets.length || removing.value) {
      return;
    }
    removing.value = true;
    let removed = 0,
      failed = 0;
    const failureDetails: string[] = [];
    try {
      for (const target of targets) {
        try {
          const snapshot = await loadProjectResources(options.projectPath(), options.kind()),
            localSource =
              target.id.startsWith("local:") || target.localSource
                ? localImportTargetOf(target, options.records(target.id), options.kind())
                : null,
            result = localSource
              ? await assignLocalProjectResource({
                  path: options.projectPath(),
                  kind: options.kind(),
                  source: localSource.source,
                  name: localSource.name,
                  agentIds: [],
                  expectedRevision: snapshot.revision,
                })
              : await removeProjectResource({
                  path: options.projectPath(),
                  kind: options.kind(),
                  resourceId: target.id,
                  expectedRevision: snapshot.revision,
                });
          if (result.failures.length) {
            failed += result.failures.length;
            for (const f of result.failures) {
              failureDetails.push(
                `${options.targets().find((t) => t.id === f.agentId)?.name ?? f.agentId}: ${f.message || f.code}`,
              );
            }
          } else {
            removed++;
          }
        } catch (e) {
          failed++;
          failureDetails.push(String(e));
        }
      }
      if (failed) {
        toast.error(t("projectAi.partial", { count: removed, failed }), {
          description: failureDetails.length
            ? `${failureDetails.join("\n")}\n${t("projectAi.conflictHint")}`
            : undefined,
        });
      } else if (targets.length === 1) {
        toast.success(t("projectAi.removed", { name: targets[0].name }));
      } else {
        toast.success(t("projectAi.removedCount", { count: removed }));
      }
      removeTargets.value = [];
      options.changed();
    } finally {
      removing.value = false;
    }
  }

  return {
    removeTargets,
    removing,
    unmanagedRemoveTarget,
    removingUnmanaged,
    importing,
    toggling,
    toggleAgent,
    configureUnmanaged,
    importLocal,
    importUnmanaged,
    confirmRemove,
    confirmRemoveUnmanaged,
  };
}
