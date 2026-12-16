import { describe, expect, it } from "vitest";
import { matchesTrackingProject, favoritesFirst, trackingChanges } from "@/lib/tracking";
import type { Project } from "@/types";

const project = {
  name: "RepoMeow",
  description: "桌面项目管理中心",
  path: "D:\\code\\project-dev",
  tags: [
    { id: 1, name: "Vue", color: "#42b883" },
    { id: 2, name: "Tauri", color: "#ffc131" },
  ],
} as Project;

describe("matchesTrackingProject", () => {
  it("匹配名称、简介、路径和标签", () => {
    expect(matchesTrackingProject(project, "meow")).toBe(true);
    expect(matchesTrackingProject(project, "管理中心")).toBe(true);
    expect(matchesTrackingProject(project, "project-dev")).toBe(true);
    expect(matchesTrackingProject(project, "tauri")).toBe(true);
  });

  it("多个搜索词按 AND 组合且不改变项目数据", () => {
    expect(matchesTrackingProject(project, "vue meow")).toBe(true);
    expect(matchesTrackingProject(project, "vue rust-only")).toBe(false);
    expect(project.tags.map((tag) => tag.name)).toEqual(["Vue", "Tauri"]);
  });
});

describe("项目收藏与批量设置", () => {
  const first = {
      ...project,
      id: 1,
      favorited_at: null,
      auto_pull: false,
      wiki_auto_update: false,
      notify_git_update: false,
      notify_wiki_update: false,
    },
    second = {
      ...first,
      id: 2,
      auto_pull: true,
      notify_git_update: true,
      notify_wiki_update: true,
    };
  it("默认展示全部项目，星标按收藏时间置顶，未收藏项目保持原序", () => {
    const favorite = { ...first, id: 3, favorited_at: 10 },
      recent = { ...second, id: 4, favorited_at: 20 };
    const projects = [first, favorite, second, recent];
    expect(favoritesFirst(projects)).toEqual([recent, favorite, first, second]);
    expect(projects).toEqual([first, favorite, second, recent]);
    expect(favoritesFirst([first, second])).toEqual([first, second]);
  });
  it("管理收藏只提交星标差异，不改变更新设置", () => {
    const starred = { ...first, favorited_at: 10 };
    expect(trackingChanges([starred, second], new Set([2]), { favorite: true })).toEqual([
      { project: second, field: "favorite", enabled: true },
    ]);
    expect(trackingChanges([starred, second], new Set([1]), {})).toEqual([]);
    expect(
      trackingChanges([starred, second], new Set([2]), { favorite: true, auto_pull: false }),
    ).toEqual([
      { project: second, field: "favorite", enabled: true },
      { project: second, field: "auto_pull", enabled: false },
    ]);
  });
  it("批量设置只修改选中项目的指定功能，跳过已生效的设置", () => {
    const partial = { ...first, auto_pull: true, favorited_at: 10 };
    expect(
      trackingChanges([partial, second], new Set([1]), {
        auto_pull: true,
        notify_git_update: true,
      }),
    ).toEqual([{ project: partial, field: "notify_git_update", enabled: true }]);
    expect(trackingChanges([partial, second], new Set([2]), { auto_pull: false })).toEqual([
      { project: second, field: "auto_pull", enabled: false },
    ]);
  });
});
