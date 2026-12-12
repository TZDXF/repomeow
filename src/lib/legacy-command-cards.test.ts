import { describe, expect, it, vi } from "vitest";
import { importLegacyCards } from "./legacy-command-cards";

function fixture() {
  const values = new Map([
    [
      "repomeow.command-cards.7",
      JSON.stringify({ 1: { name: "启动", icon: "rocket" }, 9: { name: "已删除" } }),
    ],
    ["repomeow.command-order.7", "[2,9,1]"],
    ["repomeow.command-views", '{"7":true}'],
  ]);
  return {
    values,
    storage: {
      getItem: (key: string) => values.get(key) ?? null,
      removeItem: (key: string) => {
        values.delete(key);
      },
    },
  };
}
const pins = [1, 2, 3].map((id) => ({ id, project_id: 7 }));
describe("legacy command card import", () => {
  it("only imports live pins, appends new pins and leaves the view preference alone", async () => {
    const { storage, values } = fixture(),
      write = vi.fn(async () => {});
    await importLegacyCards(storage, pins, write);
    await importLegacyCards(storage, pins, write);
    expect(write).toHaveBeenCalledTimes(1);
    expect(write).toHaveBeenCalledWith({
      projectId: 7,
      cards: [{ id: 1, name: "启动", icon: "rocket" }],
      order: [2, 1, 3],
    });
    expect([...values.keys()]).toEqual(["repomeow.command-views"]);
  });
  it("keeps both keys when persistence fails and retries on startup", async () => {
    const { storage, values } = fixture(),
      write = vi.fn(async () => {}).mockRejectedValueOnce(new Error("busy")),
      warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      await importLegacyCards(storage, pins, write);
      expect(values.size).toBe(3);
      await importLegacyCards(storage, pins, write);
      expect(write).toHaveBeenCalledTimes(2);
      expect(values.size).toBe(1);
    } finally {
      warn.mockRestore();
    }
  });
});
