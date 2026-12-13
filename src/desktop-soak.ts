import { emit, listen } from "@tauri-apps/api/event";
import type { Router } from "vue-router";
import { useTabsStore } from "@/stores/tabs";
import { calls } from "./lib/bench-ipc";

interface Plan {
  seconds: number;
  mode: "run" | "warmup" | "soak" | "idle" | "residency";
}
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
async function request<T>(event: string, stage: string, ms = 0) {
  let receive!: (value: T) => void;
  const result = new Promise<T>((resolve) => {
    receive = resolve;
  });
  const off = await listen<T>(event, ({ payload }) => receive(payload));
  try {
    await emit("bench:stage", { stage, ms });
    return await result;
  } finally {
    off();
  }
}

export async function soak(router: Router, checkHome: () => Promise<void>) {
  const { seconds, mode } = await request<Plan>("bench:plan", "plan");
  // 探测已改为异步。预热轮若随最后一帧立即退出，会反复打断缓存写入，使每次重启都变成冷探测。
  if (mode === "warmup") {
    const probes = calls.filter(
      ({ name }) => name === "detect_editors" || name === "get_editor_icons",
    );
    const limit = performance.now() + 15000;
    while (probes.some((call) => call.durationMs === undefined)) {
      if (performance.now() >= limit) {
        throw new Error("editor warmup timeout");
      }
      await wait(50);
    }
    if (probes.some((call) => call.failed)) {
      throw new Error("editor warmup failed");
    }
  }
  if (!seconds) {
    return undefined;
  }
  const start = performance.now(),
    deadline = start + seconds * 1000,
    tabs = useTabsStore();
  let cycles = 0,
    rests = 0;
  async function checkpoint(phase: string) {
    const completed = calls.filter((call) => call.durationMs !== undefined),
      pending = calls.filter((call) => call.durationMs === undefined);
    await emit("bench:stage", {
      stage: "checkpoint",
      phase,
      cycles,
      rests,
      elapsedMs: performance.now() - start,
      openTabs: tabs.openProjectIds.length,
      nodes: document.getElementsByTagName("*").length,
      completed: completed.length,
      errors: completed.filter((c) => c.failed).length,
      pending: pending.length,
    });
    // Keep only requests still outstanding at the snapshot; don't let diagnostics mimic a leak.
    calls.splice(0, completed.length + pending.length, ...pending);
  }
  tabs.closeAllTabs();
  await wait(300);
  await checkpoint("start");
  while (performance.now() < deadline) {
    const elapsed = performance.now() - start,
      period = mode === "idle" ? seconds * 1000 : Math.min(3600000, seconds * 1000),
      offset = elapsed % period;
    if (mode === "idle" || (mode === "residency" && offset >= period / 6)) {
      await checkpoint("hide");
      await request(
        "bench:awake",
        "rest",
        Math.max(0, Math.ceil(Math.min(period - offset, deadline - performance.now()))),
      );
      rests++;
      await checkHome();
      await checkpoint("restored");
      continue;
    }
    const item = document.querySelectorAll<HTMLElement>(".project-card")[cycles % 2];
    if (!item) {
      throw new Error("missing project");
    }
    item.click();
    await wait(300);
    const detail = router.currentRoute.value;
    if (detail.name !== "project") {
      throw new Error("detail navigation");
    }
    for (const suffix of ["files", "graph", "wiki"]) {
      if (await router.push(`${detail.path}/${suffix}`)) {
        throw new Error("navigation cancelled");
      }
      await wait(250);
    }
    await router.push("/");
    tabs.closeAllTabs();
    await checkHome();
    await wait(500);
    cycles++;
    await checkpoint("home");
    const untilRest =
      mode === "residency" ? period / 6 - offset - (performance.now() - start - elapsed) : 3000;
    await wait(Math.max(0, Math.min(3000, untilRest, deadline - performance.now())));
  }
  await checkpoint("finish");
  return { cycles, rests, elapsedMs: performance.now() - start, mode };
}
