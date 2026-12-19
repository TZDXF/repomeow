import { describe, expect, it } from "vitest";
import type { Project, Tag } from "@/types";
import {
  deselectVisibleProjectIds,
  filterReportProjects,
  matchesReportProjectAttribute,
  selectVisibleProjectIds,
} from "./project-selector";

const tagA: Tag = { id: 1, name: "A", color: "#f00" };
const tagB: Tag = { id: 2, name: "B", color: "#0f0" };

function makeProject(
  id: number,
  tags: Tag[],
  name = `P${id}`,
  overrides: Partial<Project> = {},
): Project {
  return {
    id,
    name,
    path: `/repos/${name}`,
    description: "",
    tags,
    git: null,
    path_exists: true,
    archived_at: null,
    favorited_at: null,
    auto_pull: false,
    wiki_auto_update: false,
    notify_git_update: false,
    notify_wiki_update: false,
    created_at: 1,
    updated_at: 1,
    ...overrides,
  };
}

const p1 = makeProject(1, [tagA]);
const p2 = makeProject(2, [tagB]);
const p3 = makeProject(3, [tagA, tagB]);
const p4 = makeProject(4, []);
const projects = [p1, p2, p3, p4];

describe("filterReportProjects", () => {
  it("any 模式多标签取并集,排除不匹配项目且同时命中多标签的项目不重复", () => {
    expect(
      filterReportProjects(projects, "", { tagIds: [tagA.id, tagB.id], tagFilterMode: "any" }),
    ).toEqual([p1, p2, p3]);
  });

  it("any 模式单标签保留既有匹配行为", () => {
    expect(filterReportProjects(projects, "", { tagIds: [tagA.id], tagFilterMode: "any" })).toEqual(
      [p1, p3],
    );
  });

  it("未选择标签时保留全部项目", () => {
    expect(filterReportProjects(projects, "", { tagIds: [], tagFilterMode: "any" })).toEqual(
      projects,
    );
  });

  it("标签并集与关键词筛选继续同时生效", () => {
    expect(
      filterReportProjects(projects, "p2", { tagIds: [tagA.id, tagB.id], tagFilterMode: "any" }),
    ).toEqual([p2]);
    expect(
      filterReportProjects(projects, "missing", {
        tagIds: [tagA.id, tagB.id],
        tagFilterMode: "any",
      }),
    ).toEqual([]);
  });

  it("默认 all 模式保持其他入口的多标签交集行为", () => {
    expect(filterReportProjects(projects, "", { tagIds: [tagA.id, tagB.id] })).toEqual([p3]);
  });

  it("工作空间多选取并集,支持未分组并与其他条件叠加", () => {
    const workspaces = [
      { id: "frontend", name: "前端", ids: [1, 2] },
      { id: "backend", name: "后端", ids: [3] },
      { id: "ungrouped", name: "未分组", ids: [4] },
    ];
    expect(
      filterReportProjects(projects, "", {
        tagIds: [],
        workspaces,
        workspaceIds: ["frontend", "ungrouped"],
      }),
    ).toEqual([p1, p2, p4]);
    expect(
      filterReportProjects(projects, "", {
        tagIds: [tagA.id],
        workspaces,
        workspaceIds: ["frontend", "backend"],
      }),
    ).toEqual([p1, p3]);
  });

  it("属性多选取并集,并与关键词和标签条件叠加", () => {
    const favorite = makeProject(10, [tagA], "Favorite API", { favorited_at: 1 });
    const behind = makeProject(11, [tagA], "Backend", {
      git: { is_repo: true, remote_ahead: 2 } as Project["git"],
    });
    const automatic = makeProject(12, [tagB], "Automation", { auto_pull: true });
    expect(
      filterReportProjects([favorite, behind, automatic], "", {
        tagIds: [],
        attributes: ["favorite", "behind"],
      }),
    ).toEqual([favorite, behind]);
    expect(
      filterReportProjects([favorite, behind, automatic], "back", {
        tagIds: [tagA.id],
        attributes: ["favorite", "behind", "autoPull"],
      }),
    ).toEqual([behind]);
  });

  it("属性筛选读取当前 Git、目录和自动化配置", () => {
    const project = makeProject(20, [], "Attributes", {
      path_exists: false,
      wiki_auto_update: true,
      git: {
        is_repo: true,
        staged: 1,
        modified: 0,
        untracked: 0,
        ahead: 3,
        remote_ahead: 2,
      } as Project["git"],
    });
    for (const attribute of ["dirty", "ahead", "behind", "missing", "wikiAutoUpdate"] as const) {
      expect(matchesReportProjectAttribute(project, attribute)).toBe(true);
    }
    expect(matchesReportProjectAttribute(project, "favorite")).toBe(false);
    expect(matchesReportProjectAttribute(project, "autoPull")).toBe(false);
  });
});

describe("selectVisibleProjectIds", () => {
  it("全选并集结果得到实际生成使用的去重项目 id 集合", () => {
    const visible = filterReportProjects(projects, "", {
      tagIds: [tagA.id, tagB.id],
      tagFilterMode: "any",
    });
    expect(selectVisibleProjectIds([], visible)).toEqual([1, 2, 3]);
  });

  it("保留已被其他条件选中的隐藏项目且不重复添加", () => {
    expect(selectVisibleProjectIds([4, 3], [p1, p2, p3])).toEqual([4, 3, 1, 2]);
  });

  it("取消当前结果时保留筛选条件之外的选中项目", () => {
    expect(deselectVisibleProjectIds([4, 3, 1, 2], [p1, p2, p3])).toEqual([4]);
  });
});
