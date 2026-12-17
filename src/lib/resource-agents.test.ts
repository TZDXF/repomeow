import { describe, expect, it } from "vitest";
import { sortResourceAgents, visibleSortedResourceAgents } from "./resource-agents";

const agents = [{ id: "claude" }, { id: "codex" }, { id: "cursor" }, { id: "kimi" }];

describe("resource agent presentation", () => {
  it("按拖拽顺序排列并保留未记录目标的默认相对顺序", () => {
    expect(sortResourceAgents(agents, ["cursor", "claude", "removed"]).map((a) => a.id)).toEqual([
      "cursor",
      "claude",
      "codex",
      "kimi",
    ]);
  });

  it("关闭的 Agent 即使存在也不进入任何展示列表", () => {
    expect(
      visibleSortedResourceAgents(agents, ["claude", "kimi"], ["kimi", "cursor", "claude"]).map(
        (a) => a.id,
      ),
    ).toEqual(["cursor", "codex"]);
  });
});
