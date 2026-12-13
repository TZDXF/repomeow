import { reactive } from "vue";
import { defineStore } from "pinia";
import { toast } from "vue-sonner";
import { i18n, type SupportedLocale } from "@/i18n";
import { generateAgentsMd } from "@/lib/ai";
import { useBackgroundTasksStore } from "@/stores/background-tasks";
import { cleanPath } from "@/lib/path";
import type { Project } from "@/types";

export interface AgentsMdGenerationState {
  projectId: number;
  projectName: string;
  projectPath: string;
  status: "running" | "done" | "failed" | "cancelled";
  startedAt: number;
  finishedAt: number | null;
}

/**
 * AGENTS.md 生成的全局任务状态(对齐 wiki/batch-report 模式):
 * 任务挂在 Pinia 而非组件上,离开项目页后生成继续、完成/失败照样 toast,
 * 标题栏任务中心与页面共用取消控制器;回到页面时可按状态恢复展示。
 */
export const useAgentsMdStore = defineStore("agentsMd", () => {
  /** 按项目路径(归一化)记录最近一次生成;同项目同时只允许一个任务 */
  const generations = reactive<Record<string, AgentsMdGenerationState>>({}),
    controllers = new Map<string, AbortController>();

  /** 获取指定项目的生成状态;返回值由 Vue reactive 托管,可直接用于 computed/watch */
  function generationFor(projectPath: string): AgentsMdGenerationState | undefined {
    return generations[cleanPath(projectPath)];
  }

  function isGenerating(projectPath: string): boolean {
    return generationFor(projectPath)?.status === "running";
  }

  /** 生成/重新生成;成功/失败在此 toast(页面可能已离开),取消静默收场。 */
  async function generate(
    project: Project,
    language: SupportedLocale,
    options: { model?: string; thinking?: string },
  ): Promise<void> {
    const key = cleanPath(project.path);
    if (generations[key]?.status === "running") {
      return;
    }
    const controller = new AbortController(),
      task = useBackgroundTasksStore().start(
        {
          kind: "agents-md",
          label: project.name,
          completed: 0,
          total: 0,
          target: { kind: "project", projectId: project.id },
        },
        controller,
      );
    controllers.set(key, controller);
    const state = reactive<AgentsMdGenerationState>({
      projectId: project.id,
      projectName: project.name,
      projectPath: project.path,
      status: "running",
      startedAt: Date.now(),
      finishedAt: null,
    });
    generations[key] = state;
    try {
      const result = await generateAgentsMd(project, language, {
        ...options,
        signal: controller.signal,
      });
      if (!result) {
        task.finish("cancelled");
        state.status = "cancelled";
        return;
      }
      state.status = "done";
      task.finish("succeeded");
      toast.success(i18n.global.t("aiAssets.agentsMdDone"));
    } catch (e) {
      if (controller.signal.aborted) {
        state.status = "cancelled";
        task.finish("cancelled");
        return;
      }
      state.status = "failed";
      task.finish("failed", e);
      toast.error(String(e));
    } finally {
      controllers.delete(key);
      state.finishedAt = Date.now();
    }
  }

  /** 用户主动取消:中止 AI 请求,已写出的内容保留 */
  function cancel(projectPath: string) {
    controllers.get(cleanPath(projectPath))?.abort();
  }

  return { generations, generationFor, isGenerating, generate, cancel };
});
