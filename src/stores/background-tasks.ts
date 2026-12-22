import { computed, reactive, ref } from "vue";
import { defineStore } from "pinia";
import type { BackgroundTaskOutcome, BackgroundTaskProgressPayload, TaskDelivery } from "@/types";

export type BackgroundTaskKind = "report" | "wiki" | "conflict" | "agents-md" | "hook";

export type BackgroundTaskTarget =
  | { kind: "wiki"; projectId: number }
  | { kind: "project"; projectId: number };

export interface BackgroundTaskItem {
  id: string;
  source: string;
  kind: BackgroundTaskKind;
  label: string;
  completed: number;
  total: number;
  status: "running" | "finished";
  outcome?: BackgroundTaskOutcome;
  errorCode?: string;
  delivery?: TaskDelivery;
  cancellation?: "available" | "requested";
  startedAt: number;
  updatedAt: number;
  finishedAt: number | null;
  target?: BackgroundTaskTarget;
}

type FrontendTask = Pick<BackgroundTaskItem, "kind" | "label" | "completed" | "total" | "target">;

function isDelivery(value: unknown): value is TaskDelivery {
  return value === "succeeded" || value === "partial" || value === "failed";
}

function isOutcome(value: unknown): value is BackgroundTaskOutcome {
  return isDelivery(value) || value === "cancelled" || value === "skipped" || value === "unknown";
}

export function needsAttention(task: BackgroundTaskItem): boolean {
  return (
    task.outcome === "failed" ||
    task.outcome === "partial" ||
    task.delivery === "failed" ||
    task.delivery === "partial"
  );
}

const HISTORY_STORAGE_KEY = "repomeow.background-task-history.v1";
export const BACKGROUND_TASK_HISTORY_RETENTION_MS = 24 * 60 * 60 * 1000;
export const BACKGROUND_TASK_HISTORY_LIMIT_PER_KIND = 10;

function storage(): Storage | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

function isTaskKind(value: unknown): value is BackgroundTaskKind {
  return (
    value === "report" ||
    value === "wiki" ||
    value === "conflict" ||
    value === "agents-md" ||
    value === "hook"
  );
}

function isTaskTarget(value: unknown): value is BackgroundTaskTarget {
  if (!value || typeof value !== "object") {
    return false;
  }
  const target = value as Partial<BackgroundTaskTarget>;
  return (
    (target.kind === "wiki" || target.kind === "project") && typeof target.projectId === "number"
  );
}

function isStoredTask(value: unknown): value is BackgroundTaskItem {
  if (!value || typeof value !== "object") {
    return false;
  }
  const task = value as Partial<BackgroundTaskItem>;
  return (
    typeof task.id === "string" &&
    typeof task.source === "string" &&
    isTaskKind(task.kind) &&
    typeof task.label === "string" &&
    typeof task.completed === "number" &&
    typeof task.total === "number" &&
    task.status === "finished" &&
    typeof task.startedAt === "number" &&
    typeof task.updatedAt === "number" &&
    typeof task.finishedAt === "number" &&
    (task.target === undefined || isTaskTarget(task.target))
  );
}

function pruneHistory(items: BackgroundTaskItem[], now = Date.now()): BackgroundTaskItem[] {
  const counts: Partial<Record<BackgroundTaskKind, number>> = {};
  return items
    .filter(
      (task) =>
        task.status === "finished" &&
        task.finishedAt !== null &&
        task.finishedAt >= now - BACKGROUND_TASK_HISTORY_RETENTION_MS,
    )
    .sort((a, b) => (b.finishedAt ?? 0) - (a.finishedAt ?? 0))
    .filter((task) => {
      const count = counts[task.kind] ?? 0;
      if (count >= BACKGROUND_TASK_HISTORY_LIMIT_PER_KIND) {
        return false;
      }
      counts[task.kind] = count + 1;
      return true;
    });
}

function loadHistory(): BackgroundTaskItem[] {
  try {
    const target = storage(),
      value = target?.getItem(HISTORY_STORAGE_KEY);
    if (!value) {
      return [];
    }
    const parsed: unknown = JSON.parse(value),
      records = Array.isArray(parsed) ? parsed.filter(isStoredTask) : [],
      history = pruneHistory(
        records.map((task) => ({
          ...task,
          outcome: isOutcome(task.outcome) ? task.outcome : "unknown",
          delivery: isDelivery(task.delivery) ? task.delivery : undefined,
          errorCode: typeof task.errorCode === "string" ? task.errorCode : undefined,
        })),
      );
    // 兼容旧版本：Git 检查不再属于可记录的后台任务，读取时同步清掉历史记录。
    try {
      target?.setItem(HISTORY_STORAGE_KEY, JSON.stringify(history));
    } catch {
      // 清理持久化数据失败不影响内存中的有效历史。
    }
    return history;
  } catch {
    return [];
  }
}

/**
 * 标题栏任务中心：活动任务只保存在内存中，完成记录短期写入 localStorage。
 * Rust 任务走 applyProgress；前端任务由执行者显式开始和结束，不从组件卸载推断结果。
 */
export const useBackgroundTasksStore = defineStore("backgroundTasks", () => {
  const tasksById = reactive<Record<string, BackgroundTaskItem>>({}),
    history = ref<BackgroundTaskItem[]>(loadHistory()),
    tasks = computed(() => Object.values(tasksById).sort((a, b) => a.startedAt - b.startedAt));

  function persistHistory() {
    const target = storage();
    if (!target) {
      return;
    }
    try {
      target.setItem(HISTORY_STORAGE_KEY, JSON.stringify(history.value));
    } catch {
      // localStorage 被禁用或空间不足时仅丢失历史，不影响任务执行。
    }
  }

  const finishedTaskIds = new Set<string>(),
    controllers = new Map<string, AbortController>();
  let sequence = 0;

  function begin(id: string, source: string, task: FrontendTask) {
    const now = Date.now();
    tasksById[id] = {
      ...task,
      id,
      source,
      status: "running",
      startedAt: now,
      updatedAt: now,
      finishedAt: null,
    };
  }

  function progress(id: string, completed: number, total: number) {
    const task = tasksById[id];
    if (task) {
      task.completed = completed;
      task.total = total;
      task.updatedAt = Date.now();
    }
  }

  function finish(
    id: string,
    outcome: BackgroundTaskOutcome,
    errorCode?: string,
    delivery?: TaskDelivery,
  ) {
    const task = tasksById[id];
    if (!task) {
      return;
    }
    controllers.delete(id);
    if (task.source === "backend") {
      finishedTaskIds.add(id);
    }
    delete tasksById[id];
    const now = Date.now();
    // 只保留已处理的进度和错误码；不能把失败/取消补满，也不落盘原始 AI 响应。
    history.value = pruneHistory([
      {
        ...task,
        cancellation: undefined,
        outcome,
        errorCode,
        delivery,
        status: "finished",
        updatedAt: now,
        finishedAt: now,
      },
      ...history.value,
    ]);
    persistHistory();
  }

  function applyProgress(payload: BackgroundTaskProgressPayload) {
    if (!isTaskKind(payload.kind)) {
      return;
    }
    const id = `backend:${payload.task_id}`;
    if (!tasksById[id]) {
      if (payload.status === "finished" && finishedTaskIds.has(id)) {
        return;
      }
      begin(id, "backend", {
        kind: payload.kind,
        label: payload.label,
        completed: payload.completed,
        total: payload.total,
        target:
          (payload.kind === "conflict" || payload.kind === "hook") &&
          typeof payload.project_id === "number"
            ? { kind: "project", projectId: payload.project_id }
            : undefined,
      });
    } else {
      progress(id, payload.completed, payload.total);
    }
    if (payload.status === "finished") {
      finish(
        id,
        isOutcome(payload.outcome) ? payload.outcome : "unknown",
        payload.error_code ?? undefined,
        payload.delivery ?? undefined,
      );
    }
  }

  function start(task: FrontendTask, controller?: AbortController) {
    const id = `frontend:${Date.now()}:${++sequence}`;
    begin(id, "frontend", task);
    if (controller) {
      controllers.set(id, controller);
      tasksById[id].cancellation = "available";
      controller.signal.addEventListener(
        "abort",
        () => {
          if (tasksById[id]) {
            tasksById[id].cancellation = "requested";
          }
        },
        { once: true },
      );
    }
    return {
      progress: (completed: number, total: number) => progress(id, completed, total),
      finish(outcome: BackgroundTaskOutcome, error?: unknown) {
        const code = error && typeof error === "object" && "code" in error ? error.code : undefined;
        finish(
          id,
          outcome,
          typeof code === "string" && /^[a-z0-9_]+$/.test(code) ? code : undefined,
        );
      },
    };
  }

  function cancel(id: string) {
    controllers.get(id)?.abort();
  }

  function clearHistory() {
    history.value = [];
    persistHistory();
  }

  function refreshHistory() {
    const next = pruneHistory(history.value);
    if (next.length !== history.value.length) {
      history.value = next;
      persistHistory();
    }
  }

  return { tasks, history, applyProgress, start, cancel, clearHistory, refreshHistory };
});
