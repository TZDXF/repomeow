import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { needsAttention, useBackgroundTasksStore } from "@/stores/background-tasks";

const KEY = "repomeow.background-task-history.v1";

describe("background tasks store", () => {
  const values = new Map<string, string>();

  beforeEach(() => {
    values.clear();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => values.set(key, value),
      removeItem: (key: string) => values.delete(key),
      clear: () => values.clear(),
      key: (index: number) => [...values.keys()][index] ?? null,
      get length() {
        return values.size;
      },
    } satisfies Storage);
    setActivePinia(createPinia());
  });

  it("后端任务保留真实结果，不把失败进度补满", () => {
    const store = useBackgroundTasksStore();
    store.applyProgress({
      task_id: "report-1",
      kind: "report",
      label: "日报",
      completed: 2,
      total: 4,
      status: "running",
    });
    expect(store.tasks[0]).toEqual(expect.objectContaining({ completed: 2, total: 4 }));

    store.applyProgress({
      task_id: "report-1",
      kind: "report",
      label: "日报",
      completed: 2,
      total: 4,
      status: "finished",
      outcome: "failed",
      error_code: "ai_timeout",
    });
    expect(store.tasks).toEqual([]);
    expect(store.history[0]).toEqual(
      expect.objectContaining({
        id: "backend:report-1",
        status: "finished",
        completed: 2,
        total: 4,
        outcome: "failed",
        errorCode: "ai_timeout",
      }),
    );
    expect(needsAttention(store.history[0]!)).toBe(true);

    setActivePinia(createPinia());
    expect(useBackgroundTasksStore().history[0]?.outcome).toBe("failed");
  });

  it("报告保存成功与通知投递失败分别记录", () => {
    const store = useBackgroundTasksStore();
    store.applyProgress({
      task_id: "report-2",
      kind: "report",
      label: "周报",
      completed: 4,
      total: 4,
      status: "finished",
      outcome: "succeeded",
      delivery: "failed",
    });
    expect(store.history[0]).toEqual(
      expect.objectContaining({
        outcome: "succeeded",
        delivery: "failed",
        completed: 4,
        total: 4,
      }),
    );
    expect(needsAttention(store.history[0]!)).toBe(true);
  });

  it("前端任务由执行者提交终态，并保留跳转目标", () => {
    const store = useBackgroundTasksStore(),
      task = store.start({
        kind: "wiki",
        label: "RepoMeow · 整本生成",
        completed: 0,
        total: 4,
        target: { kind: "wiki", projectId: 7 },
      });
    task.progress(1, 4);
    expect(store.tasks[0]).toEqual(
      expect.objectContaining({
        completed: 1,
        total: 4,
        target: { kind: "wiki", projectId: 7 },
      }),
    );

    task.finish("cancelled");
    expect(store.tasks).toHaveLength(0);
    expect(store.history[0]).toEqual(
      expect.objectContaining({
        target: { kind: "wiki", projectId: 7 },
        completed: 1,
        total: 4,
        outcome: "cancelled",
      }),
    );
    task.finish("failed");
    expect(store.history).toHaveLength(1);
  });

  it("取消入口只中止拥有控制器的任务，并保持取消中状态", () => {
    const store = useBackgroundTasksStore(),
      controller = new AbortController();
    const abort = vi.spyOn(controller, "abort"),
      task = store.start(
        { kind: "agents-md", label: "RepoMeow", completed: 0, total: 0 },
        controller,
      );
    store.cancel(store.tasks[0]!.id);
    expect(abort).toHaveBeenCalledOnce();
    expect(store.tasks[0]?.cancellation).toBe("requested");
    task.finish("cancelled");
    expect(store.history[0]?.cancellation).toBeUndefined();

    store.start({ kind: "wiki", label: "backend controlled", completed: 0, total: 0 });
    store.cancel(store.tasks[0]!.id);
    expect(store.tasks[0]?.cancellation).toBeUndefined();
  });

  it("接收 Agent 冲突任务并保留项目跳转目标", () => {
    const store = useBackgroundTasksStore();
    store.applyProgress({
      task_id: "conflict-1",
      kind: "conflict",
      label: "RepoMeow · Agent",
      completed: 1,
      total: 2,
      status: "running",
      project_id: 9,
    });
    store.applyProgress({
      task_id: "conflict-1",
      kind: "conflict",
      label: "RepoMeow · Agent",
      completed: 1,
      total: 2,
      status: "finished",
      outcome: "failed",
      project_id: 9,
    });
    expect(store.history[0]).toEqual(
      expect.objectContaining({
        target: { kind: "project", projectId: 9 },
        outcome: "failed",
        completed: 1,
        total: 2,
      }),
    );
  });

  it("接收 Hook 后台任务进度并关联项目跳转与历史", () => {
    const store = useBackgroundTasksStore();
    store.applyProgress({
      task_id: "hook-1",
      kind: "hook",
      label: "RepoMeow · 代码更新",
      completed: 0,
      total: 2,
      status: "running",
      project_id: 12,
    });
    expect(store.tasks[0]).toEqual(
      expect.objectContaining({
        kind: "hook",
        completed: 0,
        total: 2,
        target: { kind: "project", projectId: 12 },
      }),
    );

    store.applyProgress({
      task_id: "hook-1",
      kind: "hook",
      label: "RepoMeow · 代码更新",
      completed: 2,
      total: 2,
      status: "finished",
      outcome: "succeeded",
      project_id: 12,
    });
    expect(store.tasks).toEqual([]);
    expect(store.history[0]).toEqual(
      expect.objectContaining({
        kind: "hook",
        outcome: "succeeded",
        completed: 2,
        total: 2,
        target: { kind: "project", projectId: 12 },
      }),
    );

    setActivePinia(createPinia());
    const restored = useBackgroundTasksStore().history[0];
    expect(restored?.kind).toBe("hook");
    expect(restored?.target).toEqual({ kind: "project", projectId: 12 });
  });

  it("重复终态不会覆盖较新的记录", () => {
    const store = useBackgroundTasksStore();
    store.applyProgress({
      task_id: "wiki-1",
      kind: "wiki",
      label: "Wiki",
      completed: 0,
      total: 1,
      status: "running",
    });
    store.applyProgress({
      task_id: "wiki-1",
      kind: "wiki",
      label: "Wiki",
      completed: 0,
      total: 1,
      status: "finished",
      outcome: "failed",
    });
    store.applyProgress({
      task_id: "wiki-1",
      kind: "wiki",
      label: "Wiki",
      completed: 0,
      total: 1,
      status: "running",
    });
    store.applyProgress({
      task_id: "wiki-1",
      kind: "wiki",
      label: "Wiki",
      completed: 1,
      total: 1,
      status: "finished",
      outcome: "succeeded",
    });
    store.applyProgress({
      task_id: "wiki-1",
      kind: "wiki",
      label: "Wiki",
      completed: 0,
      total: 1,
      status: "finished",
      outcome: "failed",
    });
    expect(store.history).toHaveLength(2);
    expect(store.history[0]?.outcome).toBe("succeeded");
  });

  it("每类历史最多保留十条", () => {
    const store = useBackgroundTasksStore();
    for (let index = 0; index < 12; index += 1) {
      store.applyProgress({
        task_id: `report-${index}`,
        kind: "report",
        label: "日报",
        completed: 0,
        total: 1,
        status: "running",
      });
      store.applyProgress({
        task_id: `report-${index}`,
        kind: "report",
        label: "日报",
        completed: 1,
        total: 1,
        status: "finished",
        outcome: "succeeded",
      });
    }
    expect(store.history).toHaveLength(10);
  });

  it("兼容旧历史并标记结果未知，忽略 Git 进度", () => {
    values.set(
      KEY,
      JSON.stringify([
        {
          id: "backend:wiki-1",
          source: "backend",
          kind: "wiki",
          label: "Wiki",
          completed: 1,
          total: 3,
          status: "finished",
          startedAt: Date.now() - 1000,
          updatedAt: Date.now(),
          finishedAt: Date.now(),
        },
        {
          id: "backend:git-1",
          source: "backend",
          kind: "git",
          label: "periodic",
          completed: 3,
          total: 3,
          status: "finished",
          startedAt: Date.now() - 1000,
          updatedAt: Date.now(),
          finishedAt: Date.now(),
        },
      ]),
    );
    const store = useBackgroundTasksStore();
    expect(store.history).toHaveLength(1);
    expect(store.history[0]?.outcome).toBe("unknown");
    expect(JSON.parse(values.get(KEY)!)[0].outcome).toBe("unknown");

    store.applyProgress({
      task_id: "git-2",
      kind: "git",
      label: "manual",
      completed: 0,
      total: 3,
      status: "running",
    });
    expect(store.tasks).toEqual([]);
  });
});
