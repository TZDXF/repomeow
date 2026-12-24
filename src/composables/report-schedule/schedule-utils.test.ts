import { describe, expect, it } from "vitest";
import type { ReportSchedule } from "@/types";
import {
  buildScheduleFromForm,
  clampIntervalMinutes,
  createEmptyScheduleForm,
  isScheduleFormValid,
  projectNames,
  scheduleAuthorLabel,
  scheduleToForm,
  tagNames,
  weekdayModeOf,
  weeklyRangeLabel,
} from "./schedule-utils";

function makeSchedule(overrides: Partial<ReportSchedule> = {}): ReportSchedule {
  return {
    id: "s1",
    name: "日报",
    enabled: false,
    reportType: "daily",
    projectIds: [1, 2],
    tagIds: [3],
    workspaceIds: ["ws-1"],
    authorMode: "all",
    authors: [],
    splitByAuthor: false,
    timeOfDay: "18:30",
    weekdaysOnly: true,
    chineseWorkdayOnly: false,
    previousDay: false,
    weeklyWorkweek: false,
    weeklyStartWeekday: 2,
    weeklyEndWeekday: 6,
    lastRunAt: 123456,
    ...overrides,
  };
}

describe("scheduleToForm", () => {
  it("把持久化任务映射为表单,并拷贝数组", () => {
    const s = makeSchedule(),
      form = scheduleToForm(s);
    expect(form).toMatchObject({
      name: "日报",
      time: "18:30",
      reportType: "daily",
      previousDay: false,
      weekdayMode: "weekdays",
      weeklyWorkweek: false,
      weeklyStart: 2,
      weeklyEnd: 6,
      authorMode: "all",
      projectIds: [1, 2],
      tagIds: [3],
      workspaceIds: ["ws-1"],
    });
    expect(form.projectIds).not.toBe(s.projectIds);
    expect(form.tagIds).not.toBe(s.tagIds);
    expect(form.workspaceIds).not.toBe(s.workspaceIds);
  });

  it("缺省 authors/splitByAuthor 的老配置回填为空作者 + 不分作者(等于现状)", () => {
    // 迁移 014 之前落库的行没有这两个字段,后端读出来是默认值;这里模拟前端拿到旧结构
    const legacy = makeSchedule({ authorMode: "me" }) as Partial<ReportSchedule>;
    delete legacy.authors;
    delete legacy.splitByAuthor;
    delete legacy.workspaceIds;
    const form = scheduleToForm(legacy as ReportSchedule);
    expect(form.authors).toEqual([]);
    expect(form.splitByAuthor).toBe(false);
    expect(form.workspaceIds).toEqual([]);
    expect(form.authorMode).toBe("me");
  });

  it("指定作者 + 分作者开关往返一致,且作者数组是拷贝", () => {
    const authors = [
      { name: "Alice", email: "alice@corp.com" },
      { name: "Alice", email: "alice@home.com" },
    ];
    const editing = makeSchedule({
        authorMode: "custom",
        authors,
        splitByAuthor: true,
      }),
      form = scheduleToForm(editing),
      rebuilt = buildScheduleFromForm(form, editing);
    expect(form.authors).toEqual(authors);
    expect(form.authors).not.toBe(authors);
    expect(rebuilt.authorMode).toBe("custom");
    expect(rebuilt.authors).toEqual(authors);
    expect(rebuilt.splitByAuthor).toBe(true);
    // 编辑时保留 id / enabled / lastRunAt,不能因作者维度扩展而丢
    expect(rebuilt.id).toBe(editing.id);
    expect(rebuilt.enabled).toBe(editing.enabled);
    expect(rebuilt.lastRunAt).toBe(editing.lastRunAt);
  });

  it("切回 me/all 时不残留作者名单与分作者开关", () => {
    const form = {
      ...createEmptyScheduleForm(),
      authorMode: "all" as const,
      authors: [{ name: "Alice", email: "alice@corp.com" }],
      splitByAuthor: true,
      projectIds: [1],
    };
    const s = buildScheduleFromForm(form, null);
    expect(s.authors).toEqual([]);
    expect(s.splitByAuthor).toBe(false);
  });

  it("weeklyStartWeekday/weeklyEndWeekday 为 0 时回退到 1/5", () => {
    const form = scheduleToForm(makeSchedule({ weeklyStartWeekday: 0, weeklyEndWeekday: 0 }));
    expect(form.weeklyStart).toBe(1);
    expect(form.weeklyEnd).toBe(5);
  });
});

describe("weekdayModeOf", () => {
  it("中国工作日优先于周一至周五", () => {
    expect(weekdayModeOf({ chineseWorkdayOnly: true, weekdaysOnly: true })).toBe("chineseWorkday");
    expect(weekdayModeOf({ chineseWorkdayOnly: false, weekdaysOnly: true })).toBe("weekdays");
    expect(weekdayModeOf({ chineseWorkdayOnly: false, weekdaysOnly: false })).toBe("everyday");
  });
});

describe("isScheduleFormValid", () => {
  it("固定项目、动态标签或动态工作空间至少一项", () => {
    const base = { authorMode: "me" as const, authors: [] };
    expect(isScheduleFormValid({ ...base, projectIds: [], tagIds: [], workspaceIds: [] })).toBe(
      false,
    );
    expect(isScheduleFormValid({ ...base, projectIds: [1], tagIds: [], workspaceIds: [] })).toBe(
      true,
    );
    expect(isScheduleFormValid({ ...base, projectIds: [], tagIds: [2], workspaceIds: [] })).toBe(
      true,
    );
    expect(
      isScheduleFormValid({
        ...base,
        projectIds: [],
        tagIds: [],
        workspaceIds: ["ws-1"],
      }),
    ).toBe(true);
  });
});

describe("buildScheduleFromForm", () => {
  it("新建:生成 id、默认启用、lastRunAt 为 null,名称去空白", () => {
    const form = { ...createEmptyScheduleForm(), name: "  晨会日报  ", projectIds: [7] },
      s = buildScheduleFromForm(form, null);
    expect(s.id).toBeTruthy();
    expect(s.id).not.toBe("s1");
    expect(s.enabled).toBe(true);
    expect(s.lastRunAt).toBeNull();
    expect(s.name).toBe("晨会日报");
  });

  it("编辑:保留 id / enabled / lastRunAt", () => {
    const editing = makeSchedule(),
      form = { ...scheduleToForm(editing), name: "改名" },
      s = buildScheduleFromForm(form, editing);
    expect(s.id).toBe("s1");
    expect(s.enabled).toBe(false);
    expect(s.lastRunAt).toBe(123456);
    expect(s.name).toBe("改名");
  });

  it("日报按 weekdayMode 置标志;周报强制归零", () => {
    const daily = buildScheduleFromForm(
      { ...createEmptyScheduleForm(), weekdayMode: "chineseWorkday", projectIds: [1] },
      null,
    );
    expect(daily.weekdaysOnly).toBe(false);
    expect(daily.chineseWorkdayOnly).toBe(true);

    const weekly = buildScheduleFromForm(
      {
        ...createEmptyScheduleForm(),
        reportType: "weekly",
        weekdayMode: "weekdays",
        projectIds: [1],
      },
      null,
    );
    expect(weekly.weekdaysOnly).toBe(false);
    expect(weekly.chineseWorkdayOnly).toBe(false);
  });
});

describe("weeklyRangeLabel", () => {
  const names = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

  it("按 1=周一..7=周日 映射范围", () => {
    expect(weeklyRangeLabel({ weeklyStartWeekday: 1, weeklyEndWeekday: 5 }, names)).toBe(
      "周一 ~ 周五",
    );
    expect(weeklyRangeLabel({ weeklyStartWeekday: 7, weeklyEndWeekday: 7 }, names)).toBe(
      "周日 ~ 周日",
    );
  });
});

describe("clampIntervalMinutes", () => {
  it("钳制到 1..1440 并取整,非法输入回退", () => {
    expect(clampIntervalMinutes(0)).toBe(10);
    expect(clampIntervalMinutes(NaN)).toBe(10);
    expect(clampIntervalMinutes(0.6)).toBe(1);
    expect(clampIntervalMinutes(2000)).toBe(1440);
    expect(clampIntervalMinutes(30.4)).toBe(30);
  });
});

describe("projectNames / tagNames", () => {
  it("按 id 反查名称并忽略缺失项", () => {
    const projects = [
      { id: 1, name: "甲" },
      { id: 2, name: "乙" },
    ];
    expect(projectNames([2, 99, 1], projects)).toEqual(["乙", "甲"]);
    expect(tagNames([1], [])).toEqual([]);
  });
});

describe("scheduleAuthorLabel", () => {
  const labels = { me: "仅我自己", all: "所有人", split: "分作者", unset: "未配置作者" };

  it("me/all 用固定文案,custom 列姓名并可带分作者标记", () => {
    expect(
      scheduleAuthorLabel({ authorMode: "me", authors: [], splitByAuthor: false }, labels),
    ).toBe("仅我自己");
    expect(
      scheduleAuthorLabel({ authorMode: "all", authors: [], splitByAuthor: false }, labels),
    ).toBe("所有人");
    expect(
      scheduleAuthorLabel(
        {
          authorMode: "custom",
          authors: [
            { name: "Alice", email: "alice@corp.com" },
            { name: "Bob", email: "bob@example.com" },
          ],
          splitByAuthor: false,
        },
        labels,
      ),
    ).toBe("Alice、Bob");
    expect(
      scheduleAuthorLabel(
        { authorMode: "custom", authors: [{ name: "Alice", email: "" }], splitByAuthor: true },
        labels,
      ),
    ).toBe("Alice(分作者)");
    // 名单为空时显式显示「未配置作者」:后端会以 invalid_author_mode 拒绝执行,
    // 回落成「所有人」会让配置损坏看起来正常
    expect(
      scheduleAuthorLabel({ authorMode: "custom", authors: [], splitByAuthor: false }, labels),
    ).toBe("未配置作者");
    expect(
      scheduleAuthorLabel({ authorMode: "custom", authors: [], splitByAuthor: true }, labels),
    ).toBe("未配置作者");
  });
});
