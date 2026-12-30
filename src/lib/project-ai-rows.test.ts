import { describe, expect, it } from "vitest";
import type {
  ProjectAiTarget,
  ResourceChoice,
  ResourceDeployment,
  UnmanagedItem,
} from "./project-ai-resources";
import {
  agentRecordsOf,
  isRowAgentActive,
  mergeResourceRows,
  planAgentToggle,
  planRowRemoval,
  previewTargetOf,
  rowAgentSelectable,
} from "./project-ai-rows";

const targets: ProjectAiTarget[] = [
  { id: "claude", name: "Claude Code", skillPath: ".claude/skills", mcpPath: ".mcp.json" },
  { id: "codex", name: "Codex", skillPath: ".agents/skills", mcpPath: ".codex/config.toml" },
  { id: "cursor", name: "Cursor", skillPath: ".cursor/skills", mcpPath: ".cursor/mcp.json" },
  { id: "zcode", name: "ZCode", skillPath: ".zcode/skills", mcpPath: ".zcode/config.json" },
  { id: "dsh", name: "DSH", skillPath: ".dsh/skills", mcpPath: "" },
];

function lib(id: string, name: string, extra: Partial<ResourceChoice> = {}): ResourceChoice {
  return {
    id,
    name,
    description: "",
    groupIds: [],
    supportedAgents: ["claude", "codex", "cursor", "zcode", "dsh"],
    ...extra,
  };
}

function local(
  sourcePath: string,
  name: string,
  kind: "skills" | "mcp" = "skills",
  extra: Partial<ResourceChoice> = {},
): ResourceChoice {
  return {
    id: kind === "skills" ? `local:skills:${sourcePath}` : `local:mcp:${sourcePath}#${name}`,
    name,
    description: "",
    groupIds: [],
    supportedAgents: ["claude", "codex", "cursor", "zcode"],
    localSource: {
      sourcePath,
      sourceDirs: kind === "skills" ? [sourcePath] : [sourcePath],
      originAgent: "zcode",
      name,
    },
    ...extra,
  };
}

function rec(
  resourceId: string,
  agentId: string,
  kind: "skills" | "mcp" = "skills",
  extra: Partial<ResourceDeployment> = {},
): ResourceDeployment {
  return {
    kind,
    agentId,
    resourceId,
    name: resourceId,
    path: kind === "skills" ? `.claude/skills/${agentId}` : `.mcp.json`,
    fingerprint: "fp",
    status: "configured",
    ...extra,
  };
}

function unmanagedSkill(source: string, name: string, description = ""): UnmanagedItem {
  return {
    key: `skill:${name}`,
    name,
    description,
    path: `${source}/SKILL.md`,
    source,
    sources: [source],
  };
}

describe("mergeResourceRows 合并规则", () => {
  it("本地来源与库来源同名 → 合并为 1 行,描述取非空且优先生效来源,无 localManaged 字段", () => {
    const localRes = local(".zcode/skills/i18n-translator", "i18n-translator", "skills", {
      description: "",
    });
    const libRes = lib("lib-i18n", "i18n-translator", {
      description: "库里的翻译技能描述",
      groupIds: ["g1"],
    });
    const rows = mergeResourceRows(
      "skills",
      [localRes, libRes],
      [],
      [rec(localRes.id, "zcode"), rec(localRes.id, "claude")],
    );
    expect(rows).toHaveLength(1);
    const row = rows[0];
    expect(row.key).toBe("skills:i18n-translator");
    expect(row.description).toBe("库里的翻译技能描述");
    expect(row.localResources).toHaveLength(1);
    expect(row.libraryResources).toHaveLength(1);
    expect(row.groupIds).toEqual(["g1"]);
    expect("localManaged" in row).toBe(false);
  });

  it("优先采用已部署本地来源的非空描述,且空描述不覆盖其它来源描述", () => {
    const localRes = local(".zcode/skills/foo", "foo", "skills", { description: "本地生效描述" });
    const libRes = lib("lib-foo", "foo", { description: "库描述" });
    const rows = mergeResourceRows("skills", [libRes, localRes], [], [rec(localRes.id, "zcode")]);
    expect(rows[0].description).toBe("本地生效描述");
  });

  it("同时合并同名未托管扫描项(截图两行场景),来源目录与 tooltip 路径汇总且不重复", () => {
    const libRes = lib("lib-release", "release-tagge", { description: "发布标签" });
    const unmanaged = {
      ...unmanagedSkill(".claude/skills/release-tagge", "release-tagge", "本地副本描述"),
      sources: [".claude/skills/release-tagge", ".agents/skills/release-tagge"],
    };
    const rows = mergeResourceRows("skills", [libRes], [unmanaged], []);
    expect(rows).toHaveLength(1);
    expect(rows[0].description).toBe("发布标签");
    expect(rows[0].unmanagedItems).toHaveLength(1);
    expect(rows[0].sourcePaths).toEqual([
      ".claude/skills/release-tagge",
      ".agents/skills/release-tagge",
    ]);
  });

  it("不同名不合并;同名不同大小写不合并;首尾空白规范化合并;空名不崩溃", () => {
    const rows = mergeResourceRows(
      "skills",
      [lib("1", "foo"), lib("2", "foo "), lib("3", "Foo"), lib("4", "bar"), lib("5", "   ")],
      [],
      [],
    );
    expect(rows.map((r) => r.name)).toEqual(["foo", "Foo", "bar", "   "]);
    expect(rows[0].resources.map((r) => r.id)).toEqual(["1", "2"]);
  });

  it("同名不同 kind(skills vs mcp)各自独立调用不串;过滤不同 kind 的部署记录", () => {
    const skillRows = mergeResourceRows(
      "skills",
      [lib("s1", "shared")],
      [],
      [rec("s1", "claude", "skills"), rec("s1", "codex", "mcp")],
    );
    const mcpRows = mergeResourceRows(
      "mcp",
      [lib("m1", "shared")],
      [],
      [rec("m1", "codex", "mcp")],
    );
    expect(skillRows).toHaveLength(1);
    expect(skillRows[0].records.map((r) => r.agentId)).toEqual(["claude"]);
    expect(mcpRows[0].key).toBe("mcp:shared");
    expect(mcpRows[0].records.map((r) => r.agentId)).toEqual(["codex"]);
  });

  it("同名 MCP 来自不同配置文件 local ID 也合并为一行", () => {
    const a = local(".mcp.json", "ctx7", "mcp"),
      b = local(".zcode/config.json", "ctx7", "mcp"),
      rows = mergeResourceRows(
        "mcp",
        [a, b],
        [],
        [
          rec(a.id, "claude", "mcp", { path: ".mcp.json" }),
          rec(b.id, "zcode", "mcp", { path: ".zcode/config.json" }),
        ],
      );
    expect(rows).toHaveLength(1);
    expect(isRowAgentActive(rows[0], "claude", targets)).toBe(true);
    expect(isRowAgentActive(rows[0], "zcode", targets)).toBe(true);
    expect(isRowAgentActive(rows[0], "codex", targets)).toBe(false);
  });
});

describe("Agent 激活状态合并", () => {
  it("仅库部署点亮对应 Agent;仅本地来源部署点亮对应 Agent", () => {
    const l = lib("L", "demo"),
      s = local(".zcode/skills/demo", "demo"),
      rows = mergeResourceRows("skills", [l, s], [], [rec(l.id, "claude"), rec(s.id, "zcode")]),
      row = rows[0];
    expect(isRowAgentActive(row, "claude", targets)).toBe(true);
    expect(isRowAgentActive(row, "zcode", targets)).toBe(true);
    expect(isRowAgentActive(row, "codex", targets)).toBe(false);
  });

  it("库部署在 claude、本地来源部署在 codex → 两个 Agent 都点亮且在同一行", () => {
    const row = mergeResourceRows(
      "skills",
      [lib("L", "demo"), local(".zcode/skills/demo", "demo")],
      [],
      [rec("L", "claude"), rec("local:skills:.zcode/skills/demo", "codex")],
    )[0];
    expect(isRowAgentActive(row, "claude", targets)).toBe(true);
    expect(isRowAgentActive(row, "codex", targets)).toBe(true);
    expect(row.records).toHaveLength(2);
  });

  it("未托管目录落在某 Agent 技能目录下也算点亮(与实际磁盘生效一致)", () => {
    const row = mergeResourceRows(
      "skills",
      [],
      [unmanagedSkill(".claude/skills/foo", "foo")],
      [],
    )[0];
    expect(isRowAgentActive(row, "claude", targets)).toBe(true);
    expect(isRowAgentActive(row, "codex", targets)).toBe(false);
  });

  it("MCP 无 mcpPath 的目标在未部署时不可选;已部署仍允许解除", () => {
    const row = mergeResourceRows("mcp", [lib("M", "ctx")], [], [])[0];
    expect(rowAgentSelectable(row, targets[4], targets)).toBe(false); // dsh mcpPath=""
    expect(rowAgentSelectable(row, targets[0], targets)).toBe(true);
  });
});

describe("planAgentToggle 点击路由", () => {
  it("未部署 Agent:有库资源时走库部署并保留库资源既有 Agent 集合", () => {
    const row = mergeResourceRows(
      "skills",
      [lib("L", "demo"), local(".zcode/skills/demo", "demo")],
      [],
      [rec("L", "claude"), rec("local:skills:.zcode/skills/demo", "zcode")],
    )[0];
    expect(planAgentToggle(row, targets[1], targets)).toEqual([
      { type: "library", resourceId: "L", agentIds: ["claude", "codex"] },
    ]);
  });

  it("未部署 Agent:仅本地来源 → 走本地来源部署接口并保留既有本地 Agent", () => {
    const s = local(".zcode/skills/demo", "demo"),
      row = mergeResourceRows("skills", [s], [], [rec(s.id, "zcode")])[0];
    expect(planAgentToggle(row, targets[0], targets)).toEqual([
      {
        type: "local",
        source: ".zcode/skills/demo",
        name: undefined,
        agentIds: ["zcode", "claude"],
      },
    ]);
  });

  it("纯未托管行点击新 Agent → 本地来源部署,Agent 集合为归属并集加目标", () => {
    const item = {
      ...unmanagedSkill(".zcode/skills/demo", "demo"),
      sources: [".zcode/skills/demo", ".claude/skills/demo"],
    };
    const row = mergeResourceRows("skills", [], [item], [])[0];
    expect(planAgentToggle(row, targets[1], targets)).toEqual([
      {
        type: "local",
        source: ".zcode/skills/demo",
        name: undefined,
        agentIds: ["zcode", "claude", "codex"],
      },
    ]);
  });

  it("点击已部署 Agent(库来源):仅从库资源集合剔除该 Agent,不影响本地来源", () => {
    const row = mergeResourceRows(
      "skills",
      [lib("L", "demo"), local(".zcode/skills/demo", "demo")],
      [],
      [rec("L", "claude"), rec("L", "cursor"), rec("local:skills:.zcode/skills/demo", "codex")],
    )[0];
    expect(planAgentToggle(row, targets[0], targets)).toEqual([
      { type: "library", resourceId: "L", agentIds: ["cursor"] },
    ]);
  });

  it("点击已部署 Agent(本地来源):走本地来源解除并保留其它本地 Agent", () => {
    const s = local(".zcode/skills/demo", "demo"),
      row = mergeResourceRows("skills", [s], [], [rec(s.id, "zcode"), rec(s.id, "codex")])[0];
    expect(planAgentToggle(row, targets[3], targets)).toEqual([
      {
        type: "local",
        source: ".zcode/skills/demo",
        name: undefined,
        agentIds: ["codex"],
      },
    ]);
  });

  it("两个来源同时部署到同一 Agent 时,点击移除同时清理两条来源在该 Agent 的配置且不动其它 Agent", () => {
    const s = local(".zcode/skills/demo", "demo"),
      row = mergeResourceRows(
        "skills",
        [lib("L", "demo"), s],
        [],
        [rec("L", "claude"), rec("L", "cursor"), rec(s.id, "claude"), rec(s.id, "zcode")],
      )[0];
    expect(planAgentToggle(row, targets[0], targets)).toEqual([
      { type: "library", resourceId: "L", agentIds: ["cursor"] },
      { type: "local", source: ".zcode/skills/demo", name: undefined, agentIds: ["zcode"] },
    ]);
    // 清理 claude 后 codex/cursor/zcode 状态保持不变
    expect(rowAgentSelectable(row, targets[0], targets)).toBe(true);
    expect(agentRecordsOf(row, "claude")).toHaveLength(2);
  });

  it("MCP 隔离:给未配置 Agent 开启只下发库资源目标集合,不重写另一来源在其它 Agent 的配置", () => {
    const localMcp = local(".zcode/config.json", "ctx", "mcp"),
      libMcp = lib("ML", "ctx", { supportedAgents: ["claude", "codex", "cursor"] }),
      row = mergeResourceRows(
        "mcp",
        [libMcp, localMcp],
        [],
        [rec("ML", "cursor", "mcp"), rec(localMcp.id, "zcode", "mcp")],
      )[0];
    const steps = planAgentToggle(row, targets[1], targets); // codex
    expect(steps).toEqual([{ type: "library", resourceId: "ML", agentIds: ["cursor", "codex"] }]);
    // 不包含本地来源 id / zcode 来源步骤
    expect(steps.some((s) => s.type === "local")).toBe(false);
    // 移除 cursor 时也不触碰 zcode 的本地来源
    const removeCursor = planAgentToggle(row, targets[2], targets);
    expect(removeCursor).toEqual([{ type: "library", resourceId: "ML", agentIds: [] }]);
  });

  it("MCP 纯本地来源给新 Agent 开启:携带服务器名且保留既有 Agent", () => {
    const localMcp = local(".zcode/config.json", "ctx", "mcp"),
      row = mergeResourceRows("mcp", [localMcp], [], [rec(localMcp.id, "zcode", "mcp")])[0];
    expect(planAgentToggle(row, targets[0], targets)).toEqual([
      { type: "local", source: ".zcode/config.json", name: "ctx", agentIds: ["zcode", "claude"] },
    ]);
  });

  it("纯未托管 MCP 在非来源 Agent 上开启只以主配置文件为源;无 mcpPath 目标返回空计划", () => {
    const item: UnmanagedItem = {
      key: "mcp:.zcode/config.json:ctx",
      name: "ctx",
      description: "",
      path: ".zcode/config.json",
      source: ".zcode/config.json",
      sources: [".zcode/config.json"],
    };
    const row = mergeResourceRows("mcp", [], [item], [])[0];
    expect(planAgentToggle(row, targets[1], targets)).toEqual([
      { type: "local", source: ".zcode/config.json", name: "ctx", agentIds: ["zcode", "codex"] },
    ]);
    expect(planAgentToggle(row, targets[4], targets)).toEqual([]); // dsh 无 mcpPath
  });
});

describe("planRowRemoval 安全边界与 previewTargetOf", () => {
  it("含库资源的合并行只走项目 detach,绝不产出删除本地/库文件的调用", () => {
    const row = mergeResourceRows(
      "skills",
      [lib("L", "demo"), local(".zcode/skills/demo", "demo")],
      [],
      [rec("L", "claude")],
    )[0];
    expect(planRowRemoval(row)).toEqual({
      type: "detach",
      resourceIds: expect.arrayContaining(["L", row.localResources[0].id]),
    });
    const mcpRow = mergeResourceRows(
      "mcp",
      [local(".mcp.json", "ctx", "mcp"), local(".zcode/config.json", "ctx", "mcp")],
      [],
      [],
    )[0];
    expect(planRowRemoval(mcpRow).type).toBe("detach");
  });

  it("纯未托管行使用本地删除计划(仅该技能目录或该 MCP 单项,不跨文件删整份配置)", () => {
    const mcpItem: UnmanagedItem = {
      key: "mcp:.mcp.json:ctx",
      name: "ctx",
      description: "",
      path: ".mcp.json",
      source: ".mcp.json",
      sources: [".mcp.json"],
    };
    const row = mergeResourceRows("mcp", [], [mcpItem], [])[0];
    expect(planRowRemoval(row)).toEqual({
      type: "deleteUnmanaged",
      items: [{ sources: [".mcp.json"], name: "ctx" }],
    });
  });

  it("预览目标:本地生效优先本地目录,否则库技能,再回退未托管目录;MCP 回退首个部署/检测路径", () => {
    const s = local(".zcode/skills/demo", "demo"),
      l = lib("L", "demo");
    const row = mergeResourceRows("skills", [l, s], [], [rec(s.id, "zcode")])[0];
    expect(previewTargetOf(row)).toEqual({ type: "localSkill", dir: ".zcode/skills/demo" });
    const libOnly = mergeResourceRows("skills", [l], [], [])[0];
    expect(previewTargetOf(libOnly)).toEqual({ type: "library", id: "L" });
    const un = mergeResourceRows(
      "skills",
      [],
      [unmanagedSkill(".claude/skills/foo", "foo")],
      [],
    )[0];
    expect(previewTargetOf(un)).toEqual({ type: "localSkill", dir: ".claude/skills/foo" });
    const mcpLocalOnly = mergeResourceRows(
      "mcp",
      [local(".zcode/config.json", "ctx", "mcp")],
      [],
      [],
    )[0];
    expect(previewTargetOf(mcpLocalOnly)).toEqual({ type: "file", path: ".zcode/config.json" });
  });
});
