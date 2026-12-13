import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { runBatchItems } from "@/lib/batch-report";
import { useBackgroundTasksStore } from "@/stores/background-tasks";
import { useBatchReportStore } from "@/stores/batch-report";
import type { BatchRunOptions } from "@/lib/batch-report";

vi.mock("@/lib/batch-report", async (importOriginal) => {
  const original = await importOriginal<Record<string, unknown>>();
  return { ...original, runBatchItems: vi.fn() };
});
vi.mock("vue-sonner", () => ({ toast: { success: vi.fn(), warning: vi.fn() } }));

const options = {} as BatchRunOptions;

describe("batch report task outcomes", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubGlobal("localStorage", { getItem: () => null, setItem: vi.fn() });
    setActivePinia(createPinia());
  });

  it("部分失败不等于整个报告批次失败", async () => {
    vi.mocked(runBatchItems).mockImplementation(async (items, _options, _signal, onStatus) => {
      onStatus(items[0]!, "done");
      onStatus(items[1]!, "failed");
    });
    const store = useBatchReportStore(),
      tasks = useBackgroundTasksStore();
    await store.start(
      [
        { dateFrom: "2026-12-01", dateTo: "2026-12-01", label: "1", status: "pending" },
        { dateFrom: "2026-12-02", dateTo: "2026-12-02", label: "2", status: "pending" },
      ],
      options,
    );
    expect(tasks.history[0]).toEqual(
      expect.objectContaining({ outcome: "partial", completed: 2, total: 2 }),
    );
  });

  it("取消批次不会误报成功", async () => {
    vi.mocked(runBatchItems).mockImplementation(async (items, _options, signal, onStatus) => {
      onStatus(items[0]!, "done");
      signal.addEventListener("abort", () => onStatus(items[1]!, "cancelled"), { once: true });
      await Promise.resolve();
    });
    const store = useBatchReportStore(),
      tasks = useBackgroundTasksStore();
    const run = store.start(
      [
        { dateFrom: "2026-12-01", dateTo: "2026-12-01", label: "1", status: "pending" },
        { dateFrom: "2026-12-02", dateTo: "2026-12-02", label: "2", status: "pending" },
      ],
      options,
    );
    store.cancel();
    await run;
    expect(tasks.history[0]).toEqual(
      expect.objectContaining({ outcome: "cancelled", completed: 2, total: 2 }),
    );
  });
});
