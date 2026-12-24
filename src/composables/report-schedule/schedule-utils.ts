import { uniqueAuthors } from "@/components/report/author-spec";
import type { GitAuthor, Project, ReportAuthorMode, ReportSchedule, Tag } from "@/types";

export type WeekdayMode = "everyday" | "weekdays" | "chineseWorkday";
export type ScheduleReportType = "daily" | "weekly";
export type ScheduleAuthorMode = ReportAuthorMode;

/** 定时报告编辑表单的完整状态(与持久化的 ReportSchedule 字段一一对应) */
export interface ScheduleFormState {
  name: string;
  time: string;
  reportType: ScheduleReportType;
  /** 日报:true = 前一天(次日生成);false = 当天 */
  previousDay: boolean;
  weekdayMode: WeekdayMode;
  /** 周报:true = 工作周模式;false = 自定义周几~周几 */
  weeklyWorkweek: boolean;
  /** 周报自定义:范围起始周几(1=周一 .. 7=周日) */
  weeklyStart: number;
  /** 周报自定义:范围结束/触发周几(1=周一 .. 7=周日) */
  weeklyEnd: number;
  authorMode: ScheduleAuthorMode;
  /** 「指定作者」模式的作者集合 */
  authors: GitAuthor[];
  /** 按作者分别生成:N 位作者 → N 份报告 / N 条历史 / N 次通知 */
  splitByAuthor: boolean;
  projectIds: number[];
  /** 按标签动态包含(持久化进任务,执行时反查项目);区别于仅过滤显示的筛选标签 */
  tagIds: number[];
  /** 按工作空间动态包含:"ungrouped" 表示未分组项目;与 tagIds 相互独立 */
  workspaceIds: string[];
}

/** 新建任务的表单默认值(与原 openCreate 的重置值一致) */
export function createEmptyScheduleForm(): ScheduleFormState {
  return {
    name: "",
    time: "09:00",
    reportType: "daily",
    previousDay: true,
    weekdayMode: "everyday",
    weeklyWorkweek: true,
    weeklyStart: 1,
    weeklyEnd: 5,
    authorMode: "me",
    authors: [],
    splitByAuthor: false,
    projectIds: [],
    tagIds: [],
    workspaceIds: [],
  };
}

/** 由持久化任务推导星期过滤模式(优先级:中国工作日 > 周一至周五 > 每天) */
export function weekdayModeOf(
  s: Pick<ReportSchedule, "chineseWorkdayOnly" | "weekdaysOnly">,
): WeekdayMode {
  if (s.chineseWorkdayOnly) {
    return "chineseWorkday";
  }
  if (s.weekdaysOnly) {
    return "weekdays";
  }
  return "everyday";
}

/** 编辑既有任务时的表单初值(数组拷贝,避免直接改到列表数据) */
export function scheduleToForm(s: ReportSchedule): ScheduleFormState {
  return {
    name: s.name,
    time: s.timeOfDay,
    reportType: s.reportType,
    previousDay: s.previousDay,
    weekdayMode: weekdayModeOf(s),
    weeklyWorkweek: s.weeklyWorkweek,
    weeklyStart: s.weeklyStartWeekday || 1,
    weeklyEnd: s.weeklyEndWeekday || 5,
    authorMode: s.authorMode,
    // 老配置没有这两个字段(迁移 014 之前写库的行)→ 读成空作者 + 不分作者
    authors: [...(s.authors ?? [])],
    splitByAuthor: s.splitByAuthor ?? false,
    projectIds: [...s.projectIds],
    tagIds: [...(s.tagIds ?? [])],
    workspaceIds: [...(s.workspaceIds ?? [])],
  };
}

/** 表单是否可提交:固定项目、动态标签、动态工作空间至少一项;
 *  指定作者模式还要求至少一位作者(否则执行时会拿空名单生成,只能报错跳过) */
export function isScheduleFormValid(
  form: Pick<
    ScheduleFormState,
    "projectIds" | "tagIds" | "workspaceIds" | "authorMode" | "authors"
  >,
): boolean {
  const hasScope =
    form.projectIds.length > 0 || form.tagIds.length > 0 || form.workspaceIds.length > 0;
  if (!hasScope) {
    return false;
  }
  return form.authorMode !== "custom" || form.authors.length > 0;
}

/** 任务列表展示:作者范围描述(me/all 用固定文案,custom 列出姓名,分作者时带标记)。
 *  custom 且名单为空时**不回落成「所有人」**:后端会把空名单当 `invalid_author_mode`
 *  拒绝执行,列表若显示「所有人」会让人误以为配置正常。 */
export function scheduleAuthorLabel(
  s: Pick<ReportSchedule, "authorMode" | "authors" | "splitByAuthor">,
  labels: { me: string; all: string; split: string; unset: string },
): string {
  if (s.authorMode !== "custom") {
    return s.authorMode === "me" ? labels.me : labels.all;
  }
  const names = (s.authors ?? []).map((author) => author.name || author.email).filter(Boolean);
  if (!names.length) {
    return labels.unset;
  }
  const base = names.join("、");
  return s.splitByAuthor ? `${base}(${labels.split})` : base;
}

/**
 * 由表单构造持久化的定时任务。
 * editing 为 null 时新建:生成 id、默认启用、lastRunAt 为 null;
 * 编辑时保留 id / enabled / lastRunAt;周报时星期过滤标志强制归零。
 */
export function buildScheduleFromForm(
  form: ScheduleFormState,
  editing: ReportSchedule | null,
): ReportSchedule {
  const isDaily = form.reportType === "daily";
  return {
    id: editing?.id ?? crypto.randomUUID(),
    name: form.name.trim(),
    enabled: editing?.enabled ?? true,
    reportType: form.reportType,
    projectIds: [...form.projectIds],
    tagIds: [...form.tagIds],
    workspaceIds: [...form.workspaceIds],
    authorMode: form.authorMode,
    // 非「指定作者」模式不携带作者集合,避免切换回 me/all 后仍残留名单
    authors: form.authorMode === "custom" ? uniqueAuthors(form.authors) : [],
    splitByAuthor: form.authorMode === "custom" && form.splitByAuthor,
    timeOfDay: form.time,
    weekdaysOnly: isDaily && form.weekdayMode === "weekdays",
    chineseWorkdayOnly: isDaily && form.weekdayMode === "chineseWorkday",
    previousDay: form.previousDay,
    weeklyWorkweek: form.weeklyWorkweek,
    weeklyStartWeekday: form.weeklyStart,
    weeklyEndWeekday: form.weeklyEnd,
    lastRunAt: editing?.lastRunAt ?? null,
  };
}

/** 周一~周日的本地化短标签(Intl,避免 i18n 数组不可靠);2024-01-01 是周一 */
export function weekdayShortNames(locale: string): string[] {
  const fmt = new Intl.DateTimeFormat(locale, { weekday: "short" }),
    mon = new Date(2024, 0, 1);
  return Array.from({ length: 7 }, (_, i) => {
    const d = new Date(mon);
    d.setDate(1 + i);
    return fmt.format(d);
  });
}

/** 周报自定义周期描述:"周一 ~ 周五";工作周模式由调用方显示固定文案 */
export function weeklyRangeLabel(
  s: Pick<ReportSchedule, "weeklyStartWeekday" | "weeklyEndWeekday">,
  names: string[],
): string {
  const start = names[(s.weeklyStartWeekday - 1 + 7) % 7] ?? "",
    end = names[(s.weeklyEndWeekday - 1 + 7) % 7] ?? "";
  return `${start} ~ ${end}`;
}

/** 系统内置任务执行间隔钳制到 1..1440 分钟(非法输入回退到 fallback) */
export function clampIntervalMinutes(value: number, fallback = 10): number {
  return Math.min(24 * 60, Math.max(1, Math.round(value || fallback)));
}

/** 任务列表展示:按 id 反查项目名称,忽略已删除/未登记的 id */
export function projectNames(ids: number[], projects: Pick<Project, "id" | "name">[]): string[] {
  return ids.map((id) => projects.find((p) => p.id === id)?.name ?? "").filter(Boolean);
}

/** 任务列表展示:按 id 反查标签名称 */
export function tagNames(ids: number[], tags: Pick<Tag, "id" | "name">[]): string[] {
  return ids.map((id) => tags.find((t) => t.id === id)?.name ?? "").filter(Boolean);
}
