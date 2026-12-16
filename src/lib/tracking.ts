import { compareFavorited } from "./favorites";
import type { Project } from "@/types";

/** 跟踪设置表格搜索:空格分词 AND,单词可命中名称、简介、路径或标签。 */
export function matchesTrackingProject(project: Project, query: string): boolean {
  const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!terms.length) {
    return true;
  }
  const fields = [
    project.name,
    project.description,
    project.path,
    ...project.tags.map((tag) => tag.name),
  ].map((value) => value.toLowerCase());
  return terms.every((term) => fields.some((field) => field.includes(term)));
}

export const trackingFields = [
  "favorite",
  "auto_pull",
  "wiki_auto_update",
  "notify_git_update",
  "notify_wiki_update",
] as const;
export type TrackingField = (typeof trackingFields)[number];
export interface TrackingChange {
  project: Project;
  field: TrackingField;
  enabled: boolean;
}

export function favoritesFirst(projects: Project[]): Project[] {
  return [...projects].sort(compareFavorited);
}

export function trackingChanges(
  projects: Project[],
  selected: Set<number>,
  fields: Partial<Record<TrackingField, boolean>>,
): TrackingChange[] {
  const changes: TrackingChange[] = [];
  for (const project of projects) {
    if (!selected.has(project.id)) {
      continue;
    }
    for (const field of trackingFields) {
      const enabled = fields[field],
        current = field === "favorite" ? project.favorited_at != null : project[field];
      if (enabled !== undefined && current !== enabled) {
        changes.push({ project, field, enabled });
      }
    }
  }
  return changes;
}
