import { emit } from "@tauri-apps/api/event";
import type { Router } from "vue-router";
import { calls } from "./lib/bench-ipc";

const frame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
async function painted(check: () => boolean) {
  const deadline = performance.now() + 15000;
  while (performance.now() < deadline) {
    await frame();
    if (check()) {
      await frame();
      if (check()) {
        return;
      }
    }
  }
  throw new Error("timeout");
}
const cards = () => document.querySelectorAll<HTMLElement>(".project-card");
function card(name: string) {
  return Array.from(cards()).find(
    (item) => item.querySelector("span.truncate")?.textContent === name,
  );
}
function search(value: string) {
  const input = document.querySelector<HTMLInputElement>('header input[data-slot="input"]');
  if (!input) {
    throw new Error("missing input");
  }
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}
export async function run(router: Router) {
  const a = "bench-0001",
    b = "bench-0002",
    timings: Record<string, number> = {};
  let step = "cards";
  try {
    await painted(() => !!card(a) && !!card(b));
    const count = cards().length;
    const list = calls
      .filter((call) => call.name === "list_projects" && call.durationMs !== undefined)
      .pop();
    if (list?.durationMs !== undefined) {
      timings.listToCards = performance.now() - list.startMs - list.durationMs;
    }
    await emit("bench:stage", { stage: "cards" });
    step = "search";
    const start = performance.now();
    search(a);
    await painted(() => cards().length === 1 && !!card(a));
    timings.search = performance.now() - start;
    await emit("bench:stage", { stage: "ready" });
    step = "clear";
    const clear = performance.now();
    search("");
    await painted(() => cards().length === count && !!card(b));
    timings.clear = performance.now() - clear;
    for (const [key, name] of [
      ["first", a],
      ["hot1", a],
      ["hot2", a],
      ["hot3", a],
      ["second", b],
      ["return", a],
    ] as const) {
      step = key;
      const target = card(name);
      if (!target) {
        throw new Error("missing card");
      }
      const click = performance.now();
      target.click();
      await painted(
        () =>
          Array.from(document.querySelectorAll("header h1 span")).some(
            (el) => el.textContent === name && el.getClientRects().length > 0,
          ) &&
          Array.from(document.querySelectorAll('span[title="probe-fixture"]')).some(
            (el) => el.getClientRects().length > 0,
          ),
      );
      timings[key] = performance.now() - click;
      step = "home";
      await router.push("/");
      await painted(() => cards().length === count && !!card(a));
    }
    step = "git";
    await painted(() =>
      calls.some(
        (call) => call.name === "check_git_status" && !call.failed && call.durationMs !== undefined,
      ),
    );
    step = "soak";
    const { soak } = await import("./desktop-soak");
    const stability = await soak(router, () =>
      painted(() => cards().length === count && !!card(a)),
    );
    await emit("bench:stage", {
      stage: "done",
      stability,
      count,
      timings,
      calls,
      viewport: [innerWidth, innerHeight, devicePixelRatio],
    });
  } catch {
    await emit("bench:stage", { stage: "failed", step, timings, calls });
  }
}
