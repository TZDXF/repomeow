import { describe, expect, it } from "vitest";
import {
  visibleDirectories,
  directoryGroups,
  indexProjects,
  projectStatuses,
  searchProjects,
} from "./project-search";
import type { Project } from "@/types";

function project(id: number, name: string, path = `D:\\work\\front\\${name}`): Project {
  return {
    id,
    name,
    path,
    description: "",
    tags: [],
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
  };
}
const admin = { ...project(1, "后台管理"), tags: [{ id: 1, name: "Vue", color: "#fff" }] },
  repo = project(2, "RepoMeow", "/home/open/repo"),
  web = project(3, "admin-web"),
  index = indexProjects([admin, repo, web], [{ id: "a", name: "公司项目", ids: [1, 3] }]);

describe("本地项目搜索", () => {
  it.each([
    ["rmw", 2],
    ["htgl", 1],
    ["houtai", 1],
    ["admweb", 3],
    ["web ADMIN", 3],
    ["#vue @公司 后台", 1],
    ["@open rmw", 2],
    ["WORK\\front #Vue", 1],
    ["home/open", 2],
  ] as const)("%s 按名称、拼音、工作空间、标签和路径组合定位", (q, id) => {
    expect(searchProjects(index, q, {}).map((p) => p.id)).toEqual([id]);
  });
  it("不把不同项目上的词拼成一个命中", () => {
    expect(searchProjects(index, "#vue rmw", {})).toEqual([]);
    expect(searchProjects(index, "@公司 repo", {})).toEqual([]);
  });
  it("相关度优先于收藏和频率；英文精确、前缀、子串、模糊、路径、描述依次降低", () => {
    const entries = indexProjects(
      [
        { ...project(6, "foo"), description: "abc", favorited_at: 1 },
        project(5, "other", "/abc/other"),
        project(4, "a-b-c"),
        project(3, "Zabc"),
        project(2, "ABCclient"),
        project(1, "abc"),
      ],
      [],
    );
    expect(searchProjects(entries, "abc", { 6: { at: 100, count: 200 } }).map((p) => p.id)).toEqual(
      [1, 2, 3, 4, 5, 6],
    );
  });
  it("空查询默认最近使用优先，首页可覆盖排序且不改变原始索引", () => {
    const visits = { 2: { at: 1, count: 5 }, 3: { at: 2, count: 1 } };
    expect(searchProjects(index, " ", visits).map((p) => p.id)).toEqual([3, 2, 1]);
    expect(searchProjects(index, "", visits, (a, b) => a.id - b.id).map((p) => p.id)).toEqual([
      1, 2, 3,
    ]);
    expect(index.map((e) => e.project.id)).toEqual([1, 2, 3]);
  });
  it("压缩单链但保留公共分叉和直接包含项目的父目录", () => {
    const groups = directoryGroups(
      [
        project(1, "a", "/Users/me/code/apps/a"),
        project(2, "b", "/Users/me/code/apps/team/web/b"),
        project(3, "c", "/Users/me/code/libs/c"),
      ],
      "/Users/me/",
    );
    expect(groups.map(({ name, depth, ids }) => [name, depth, ids])).toEqual([
      ["~/code", 0, [1, 2, 3]],
      ["apps", 1, [1, 2]],
      ["team/web", 2, [2]],
      ["libs", 1, [3]],
    ]);
    const closed = ["dir:/Users/me/code/apps"];
    expect(visibleDirectories(groups, closed, "web").map((s) => s.name)).toEqual([
      "~/code",
      "apps",
      "team/web",
    ]);
    expect(visibleDirectories(groups, closed, "").map((s) => s.name)).toEqual([
      "~/code",
      "apps",
      "libs",
    ]);
    expect(visibleDirectories(groups, closed, "missing")).toEqual([]);
  });
  it("折叠和搜索不跨盘符、根目录和网络共享", () => {
    const groups = directoryGroups([
      admin,
      project(4, "api", "D:/work/back/api"),
      project(5, "lib", "//server/share/lib"),
      project(6, "app", "/app"),
      repo,
    ]);
    expect(
      visibleDirectories(groups, ["dir:D:/work", "dir:/"], "")
        .map((s) => s.path)
        .sort(),
    ).toEqual(["/", "//server/share", "D:/work"]);
    expect(visibleDirectories(groups, ["dir:D:/work"], "WORK\\front").map((s) => s.name)).toEqual([
      "D:/work",
      "front",
    ]);
    expect(groups.find((s) => s.path === "/home/open")?.name).toBe("home/open");
  });
  it("目录合并中间节点并区分同名父目录、盘符和路径边界", () => {
    const groups = directoryGroups([
      admin,
      web,
      project(4, "api", "D:/work/back/api"),
      project(5, "extra", "D:/work-more/front/extra"),
      repo,
    ]);
    expect(groups.find((g) => g.path === "D:/work")?.ids).toEqual([1, 3, 4]);
    expect(groups.find((g) => g.path === "D:/work/front")?.ids).toEqual([1, 3]);
    expect(groups.find((g) => g.path === "/home/open")?.ids).toEqual([2]);
  });
  it("未检查 Git 不视为有修改，长期未使用以登记时间兜底，访问后立即更新", () => {
    const now = 91 * 86400000;
    expect(projectStatuses(repo, new Set([2]), undefined, now)).toMatchObject({
      dirty: false,
      ahead: false,
      behind: false,
      stale: true,
      running: true,
    });
    expect(
      projectStatuses(
        {
          ...repo,
          path_exists: false,
          git: {
            is_repo: true,
            branch: "main",
            staged: 1,
            modified: 0,
            conflicted: 0,
            untracked: 0,
            ahead: 2,
            behind: 0,
            remote_ahead: 1,
            last_commit_at: null,
            last_fetch_at: null,
          },
        },
        new Set(),
        { at: now, count: 1 },
        now,
      ),
    ).toMatchObject({
      missing: true,
      dirty: true,
      ahead: true,
      behind: true,
      stale: false,
      running: false,
    });
  });
});
