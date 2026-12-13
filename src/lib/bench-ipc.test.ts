import { afterEach, expect, it } from "vitest";
import { calls, measure } from "./bench-ipc";

afterEach(() => {
  calls.length = 0;
});

it("keeps concurrent IPC samples separate and does not record results or errors", async () => {
  const failure = new Error("private error");
  const results = await Promise.allSettled([
    measure("list_projects", async () => "private result"),
    measure("list_projects", () => Promise.reject(failure)),
  ]);
  expect(results).toEqual([
    { status: "fulfilled", value: "private result" },
    { status: "rejected", reason: failure },
  ]);
  expect(calls).toHaveLength(2);
  expect(calls[0]?.failed).toBeUndefined();
  expect(calls[1]?.failed).toBe(true);
  expect(calls.every((call) => (call.durationMs ?? -1) >= 0)).toBe(true);
  expect(JSON.stringify(calls)).not.toContain("private");
});
