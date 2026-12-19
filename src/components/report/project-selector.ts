import type { Project } from "@/types";
import type { Workspace } from "@/stores/workbench";

export type TagFilterMode = "all" | "any";

export const reportProjectAttributes = [
  "favorite",
  "dirty",
  "ahead",
  "behind",
  "missing",
  "autoPull",
  "wikiAutoUpdate",
] as const;
export type ReportProjectAttribute = (typeof reportProjectAttributes)[number];

interface ReportProjectFilterOptions {
  tagIds: number[];
  tagFilterMode?: TagFilterMode;
  /** 属性条件之间取并集,再与关键词、标签条件取交集。 */
  attributes?: ReportProjectAttribute[];
  /** 工作空间条件之间取并集;ungrouped 匹配不属于任何工作空间的项目。 */
  workspaces?: Workspace[];
  workspaceIds?: string[];
}

/** 项目属性筛选与首页智能筛选保持一致;自动化属性直接读取项目当前配置。 */
export function matchesReportProjectAttribute(
  project: Project,
  attribute: ReportProjectAttribute,
): boolean {
  const git = project.git?.is_repo ? project.git : null;
  switch (attribute) {
    case "favorite":
      return project.favorited_at != null;
    case "dirty":
      return !!(git?.staged || git?.modified || git?.untracked);
    case "ahead":
      return !!git?.ahead;
    case "behind":
      return !!git?.remote_ahead;
    case "missing":
      return !project.path_exists;
    case "autoPull":
      return project.auto_pull;
    case "wikiAutoUpdate":
      return project.wiki_auto_update;
  }
}

/** 报告项目选择器:关键词、标签、工作空间与属性条件组合。 */

export function filterReportProjects(
  projects: Project[],
  keyword: string,
  {
    tagIds,
    tagFilterMode = "all",
    attributes = [],
    workspaces = [],
    workspaceIds = [],
  }: ReportProjectFilterOptions,
): Project[] {
  const query = keyword.trim().toLowerCase();
  return projects.filter((project) => {
    const matchesQuery =
      !query ||
      project.name.toLowerCase().includes(query) ||
      project.path.toLowerCase().includes(query);
    const matchesTags =
      !tagIds.length ||
      (tagFilterMode === "any"
        ? tagIds.some((id) => project.tags.some((tag) => tag.id === id))
        : tagIds.every((id) => project.tags.some((tag) => tag.id === id)));
    const matchesWorkspace =
      !workspaceIds.length ||
      workspaces.some(
        (workspace) => workspaceIds.includes(workspace.id) && workspace.ids.includes(project.id),
      );
    const matchesAttributes =
      !attributes.length ||
      attributes.some((attribute) => matchesReportProjectAttribute(project, attribute));
    return matchesQuery && matchesTags && matchesWorkspace && matchesAttributes;
  });
}

/** 全选当前可见项目,同时保留已选但被筛选隐藏的项目;项目 id 不重复。 */
export function selectVisibleProjectIds(
  selectedIds: number[],
  visibleProjects: Project[],
): number[] {
  return [...new Set([...selectedIds, ...visibleProjects.map((project) => project.id)])];
}

/** 取消勾选当前筛选结果,不影响被其他条件隐藏的项目。 */
export function deselectVisibleProjectIds(
  selectedIds: number[],
  visibleProjects: Project[],
): number[] {
  const visibleIds = new Set(visibleProjects.map((project) => project.id));
  return selectedIds.filter((id) => !visibleIds.has(id));
}
