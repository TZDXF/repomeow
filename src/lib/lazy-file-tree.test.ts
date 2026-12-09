import { describe, expect, it } from "vitest";
import type { ProjectFileEntry } from "@/types";
import {
  buildVisibleRows,
  entryName,
  orphanedSubdirKeys,
  PREFETCH_MAX_PER_LEVEL,
  prefetchTargets,
  sameDirStructure,
  sortDirEntries,
} from "@/lib/lazy-file-tree";

// ── 任务描述 ─────────────────────────────────────────────────────────────────
// 覆盖懒加载文件树纯逻辑:层内排序(目录在前/名称序)、预取目标(跳过排除目录与
// 上限截断)、可见行生成(折叠/展开下钻/加载占位/已知空目录不展开/灰显透传/
// 展开态与条目数据透传)。

function entry(path: string, isDir = false, ignored = false): ProjectFileEntry {
  return { path, isDir, ignored };
}

describe("entryName", () => {
  it("取相对路径最后一段", () => {
    expect(entryName("src")).toBe("src");
    expect(entryName("src/lib/a.ts")).toBe("a.ts");
  });
});

describe("sortDirEntries", () => {
  it("目录在前、文件在后,同层按名称排序", () => {
    const sorted = sortDirEntries([
      entry("b.txt"),
      entry("src", true),
      entry("a.txt"),
      entry("docs", true),
    ]);
    expect(sorted.map((e) => e.path)).toEqual(["docs", "src", "a.txt", "b.txt"]);
  });

  it("不修改原数组", () => {
    const input = [entry("b.txt"), entry("a.txt")];
    sortDirEntries(input);
    expect(input.map((e) => e.path)).toEqual(["b.txt", "a.txt"]);
  });
});

describe("prefetchTargets", () => {
  it("只挑未排除的目录,文件与 ignored 目录跳过", () => {
    const targets = prefetchTargets([
      entry("src", true),
      entry("node_modules", true, true),
      entry("README.md"),
      entry("docs", true),
    ]);
    expect(targets).toEqual(["src", "docs"]);
  });

  it("超过上限截断", () => {
    const children = Array.from({ length: PREFETCH_MAX_PER_LEVEL + 20 }, (_, i) =>
      entry(`d${i}`, true),
    );
    expect(prefetchTargets(children)).toHaveLength(PREFETCH_MAX_PER_LEVEL);
  });
});

describe("buildVisibleRows", () => {
  // 树形:src/(已加载:a.ts、lib/未加载) docs/(未加载) README.md empty/(已加载,空)
  const childrenMap = new Map<string, ProjectFileEntry[]>([
    ["", [entry("src", true), entry("docs", true), entry("empty", true), entry("README.md")]],
    ["src", [entry("src/lib", true), entry("src/a.ts")]],
    ["empty", []],
  ]);

  it("全部折叠时只出根层", () => {
    const rows = buildVisibleRows(childrenMap, new Set());
    expect(rows.map((r) => r.fullPath)).toEqual(["src", "docs", "empty", "README.md"]);
    expect(rows.every((r) => r.depth === 0)).toBe(true);
    expect(rows.every((r) => !r.expanded)).toBe(true);
  });

  it("展开已加载目录下钻,未加载目录追加加载占位行", () => {
    const rows = buildVisibleRows(childrenMap, new Set(["src", "docs"]));
    expect(rows.map((r) => [r.fullPath, r.depth, r.loading])).toEqual([
      ["src", 0, false],
      ["src/lib", 1, false],
      ["src/a.ts", 1, false],
      ["docs", 0, false],
      ["docs", 1, true], // 加载占位
      ["empty", 0, false],
      ["README.md", 0, false],
    ]);
    expect(rows.find((r) => r.loading)?.key).toBe("docs::__loading");
    expect(rows.find((r) => r.fullPath === "src")?.expanded).toBe(true);
  });

  it("已知空目录不 expandable,展开也不产生子行", () => {
    const rows = buildVisibleRows(childrenMap, new Set(["empty"])),
      empty = rows.find((r) => r.fullPath === "empty")!;
    expect(empty.expandable).toBe(false);
    expect(rows.filter((r) => r.depth > 0)).toHaveLength(0);
  });

  it("目录行 expandable,文件行不可展开", () => {
    const rows = buildVisibleRows(childrenMap, new Set());
    expect(rows.find((r) => r.fullPath === "src")?.expandable).toBe(true);
    expect(rows.find((r) => r.fullPath === "README.md")?.expandable).toBe(false);
  });

  it("行携带原始条目 data(目录行也有)", () => {
    const rows = buildVisibleRows(childrenMap, new Set());
    expect(rows.find((r) => r.fullPath === "src")?.data).toEqual(entry("src", true));
    expect(rows.find((r) => r.fullPath === "README.md")?.data).toEqual(entry("README.md"));
  });

  it("ignored 标记透传为 dimmed", () => {
    const map = new Map<string, ProjectFileEntry[]>([
        ["", [entry("logs", true, true), entry("src", true)]],
      ]),
      rows = buildVisibleRows(map, new Set());
    expect(rows.find((r) => r.fullPath === "logs")?.dimmed).toBe(true);
    expect(rows.find((r) => r.fullPath === "src")?.dimmed).toBe(false);
  });

  it("根层未加载时无行", () => {
    expect(buildVisibleRows(new Map(), new Set())).toEqual([]);
  });
});

// ── 结构签名与失效子树:文件内容变化不得让文件树重建 ───────────────────────
describe("sameDirStructure", () => {
  it("同一批条目视为结构未变(内容变化不改变条目本身)", () => {
    const before = sortDirEntries([entry("src", true), entry("a.md")]),
      after = sortDirEntries([entry("a.md"), entry("src", true)]);
    expect(sameDirStructure(before, after)).toBe(true);
  });

  it("新增/删除/改名/类型变化都算结构变化", () => {
    expect(sameDirStructure([entry("a.md")], [entry("a.md"), entry("b.md")])).toBe(false);
    expect(sameDirStructure([entry("a.md"), entry("b.md")], [entry("a.md")])).toBe(false);
    expect(sameDirStructure([entry("a.md")], [entry("b.md")])).toBe(false);
    expect(sameDirStructure([entry("a")], [entry("a", true)])).toBe(false);
  });

  it("ignored 标记变化也算结构变化(灰显需要更新)", () => {
    expect(sameDirStructure([entry("logs", true, false)], [entry("logs", true, true)])).toBe(false);
  });

  it("空层相等", () => {
    expect(sameDirStructure([], [])).toBe(true);
  });
});

describe("orphanedSubdirKeys", () => {
  const keys = ["", "src", "src/lib", "src/lib/deep", "docs", "docs/img"];

  it("root 层结构不变时不动任何缓存", () => {
    expect(orphanedSubdirKeys(keys, "", [entry("src", true), entry("docs", true)])).toEqual([]);
  });

  it("被删掉的子目录连同其子树一并失效", () => {
    expect(orphanedSubdirKeys(keys, "", [entry("src", true)])).toEqual(["docs", "docs/img"]);
    expect(orphanedSubdirKeys(keys, "src", [entry("src/lib", true), entry("src/a.md")])).toEqual(
      [],
    );
    expect(orphanedSubdirKeys(keys, "src", [entry("src/a.md")])).toEqual([
      "src/lib",
      "src/lib/deep",
    ]);
  });

  it("只影响本层的下级键,本层键与无关键保留", () => {
    expect(orphanedSubdirKeys(["src", "docs/img"], "src", [])).toEqual([]);
  });

  it("rename 同一批键时按新名字保留", () => {
    expect(orphanedSubdirKeys(keys, "", [entry("src2", true)])).toEqual([
      "src",
      "src/lib",
      "src/lib/deep",
      "docs",
      "docs/img",
    ]);
  });
});
