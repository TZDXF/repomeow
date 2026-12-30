import { ref, watch, type Ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  assignLocalProjectResource,
  assignProjectResource,
  deleteUnmanagedProjectResource,
  loadProjectResources,
  removeProjectResource,
  type ProjectAiTarget,
  type ProjectResourceKind,
  type ProjectResourceSnapshot,
  type ResourceAssignResult,
  type ResourceDeployment,
} from "@/lib/project-ai-resources";
import {
  planAgentToggle,
  planRowRemoval,
  rowAgentSelectable,
  type UnifiedResourceRow,
} from "@/lib/project-ai-rows";

export interface ResourceActionsOptions {
  projectPath: () => string;
  kind: () => ProjectResourceKind;
  targets: () => ProjectAiTarget[];
  data: Ref<ProjectResourceSnapshot | null>;
  records: (id: string) => ResourceDeployment[];
  /** 变更后不自行刷新:通知父组件先重扫 assets,再由 revision 驱动数据层静默刷新,避免数据错位导致的闪烁。 */
  changed: () => void;
}

/**
 * 项目统一资源行动作层:Agent 图标切换部署(库资源走库接口、本地来源走本地来源接口,用户无感路由)
 * 与安全移除。所有写操作携带 expectedRevision 做乐观并发控制;多步写之间重取快照拿最新 revision;
 * toggling/removing 为防重入锁,结束后触发 changed 与后端真实状态对齐。
 */
export function useResourceActions(options: ResourceActionsOptions) {
  const { t } = useI18n(),
    removeTargets = ref<UnifiedResourceRow[]>([]),
    removing = ref(false),
    toggling = ref("");
  // 项目/类别切换:重置动作层瞬态(数据层自行重置快照与筛选)
  watch(
    () => [options.projectPath(), options.kind()],
    () => {
      removeTargets.value = [];
      toggling.value = "";
    },
  );

  /** 汇总单次分配结果:部分/全部失败时给出 Agent 级原因与冲突处理提示,不笼统误报成功。 */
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

  /**
   * 点击统一行的 Agent 图标:
   * - 未激活 → 按 planAgentToggle 路由到库资源部署或本地来源部署;
   * - 已激活 → 仅解除该 Agent 在对应来源下的部署(多来源同 Agent 时逐项清理,其它 Agent 不受影响)。
   */
  async function toggleAgent(row: UnifiedResourceRow, agent: ProjectAiTarget) {
    if (
      !options.data.value ||
      toggling.value ||
      !rowAgentSelectable(row, agent, options.targets())
    ) {
      return;
    }
    const steps = planAgentToggle(row, agent, options.targets());
    if (!steps.length) {
      return;
    }
    toggling.value = `${row.key}:${agent.id}`;
    let appliedTotal = 0,
      failedTotal = 0;
    try {
      for (const step of steps) {
        // 多来源清理时前一步写入会使 revision 失效,每步重取最新快照
        const snapshot = await loadProjectResources(options.projectPath(), options.kind()),
          input = {
            path: options.projectPath(),
            kind: options.kind(),
            agentIds: step.agentIds,
            expectedRevision: snapshot.revision,
          },
          result =
            step.type === "library"
              ? await assignProjectResource({ ...input, resourceId: step.resourceId })
              : await assignLocalProjectResource({
                  ...input,
                  source: step.source,
                  name: step.name,
                });
        appliedTotal += result.applied;
        failedTotal += result.failures.length;
        if (!reportAssignResult(result)) {
          break;
        }
      }
      if (failedTotal === 0) {
        toast.success(t("projectAi.applied", { count: appliedTotal }));
      }
    } catch (e) {
      toast.error(String(e));
    } finally {
      toggling.value = "";
      // 无论成功或部分失败都刷新到后端真实状态,保证图标不残留错误选中态
      options.changed();
    }
  }

  /** 统一移除:合并行只做项目内解除部署/移除关联,纯未托管行删除本地文件或配置项;绝不删全局资源库。 */
  async function confirmRemove() {
    const targets = [...removeTargets.value];
    if (!targets.length || removing.value) {
      return;
    }
    removing.value = true;
    let removed = 0,
      failed = 0;
    const failureDetails: string[] = [];
    try {
      for (const row of targets) {
        const plan = planRowRemoval(row);
        let rowFailed = 0;
        try {
          if (plan.type === "detach") {
            for (const resourceId of plan.resourceIds) {
              const snapshot = await loadProjectResources(options.projectPath(), options.kind()),
                result = await removeProjectResource({
                  path: options.projectPath(),
                  kind: options.kind(),
                  resourceId,
                  expectedRevision: snapshot.revision,
                });
              if (result.failures.length) {
                rowFailed += result.failures.length;
                for (const f of result.failures) {
                  failureDetails.push(
                    `${options.targets().find((t) => t.id === f.agentId)?.name ?? f.agentId}: ${f.message || f.code}`,
                  );
                }
              }
            }
          } else {
            for (const item of plan.items) {
              for (const source of item.sources) {
                const snapshot = await loadProjectResources(options.projectPath(), options.kind());
                await deleteUnmanagedProjectResource({
                  path: options.projectPath(),
                  kind: options.kind(),
                  source,
                  name: options.kind() === "mcp" ? item.name : undefined,
                  expectedRevision: snapshot.revision,
                });
              }
            }
          }
        } catch (e) {
          rowFailed++;
          failureDetails.push(String(e));
        }
        if (rowFailed) {
          failed += rowFailed;
        } else {
          removed++;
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
    toggling,
    toggleAgent,
    confirmRemove,
  };
}
