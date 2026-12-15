import { pinyin } from "pinyin-pro";
import { toForwardSlash } from "./path";
import type { Project } from "@/types";
import type { Workspace, Visit } from "@/stores/workbench";

const compareNames = new Intl.Collator("zh-Hans-CN", { numeric: true }).compare;

export function parentDirectory(path: string) {
  const normalized = toForwardSlash(path);
  return normalized.slice(0, Math.max(0, normalized.lastIndexOf("/"))) || "/";
}
export function indexProjects(projects: Project[], groups: Workspace[]) {
  const memberships = new Map<number, string>();
  for (const group of groups) {
    for (const id of group.ids) {
      memberships.set(id, group.name.toLowerCase());
    }
  }
  return projects.map((project) => {
    const name = project.name.toLowerCase(),
      path = toForwardSlash(project.path).toLowerCase(),
      syllables = /\p{Script=Han}/u.test(name)
        ? pinyin(name, { toneType: "none", type: "array", nonZh: "consecutive" })
        : [];
    return {
      project,
      name,
      path,
      description: project.description.toLowerCase(),
      tags: project.tags.map((tag) => tag.name.toLowerCase()),
      group: memberships.get(project.id) ?? "",
      directory: parentDirectory(path),
      roman: syllables.join(""),
      initials: syllables.map((s) => s[0]).join(""),
    };
  });
}
type Entry = ReturnType<typeof indexProjects>[number];
function fuzzy(text: string, term: string) {
  let i = 0;
  for (const c of term) {
    i = text.indexOf(c, i) + 1;
    if (!i) {
      return false;
    }
  }
  return true;
}
function score(e: Entry, term: string) {
  const value = term.slice(1);
  if (term.startsWith("#")) {
    return e.tags.some((tag) => tag.includes(value)) ? 10 : 0;
  }
  if (term.startsWith("@")) {
    return e.group.includes(value) || e.directory.includes(value) ? 10 : 0;
  }
  if (e.name === term) {
    return 100;
  }
  if (e.name.startsWith(term)) {
    return 80;
  }
  if (e.name.includes(term)) {
    return 70;
  }
  if (e.roman.includes(term) || e.initials.includes(term) || fuzzy(e.name, term)) {
    return 60;
  }
  if (e.tags.some((tag) => tag.includes(term))) {
    return 50;
  }
  if (e.path.includes(term)) {
    return 40;
  }
  return e.description.includes(term) ? 20 : 0;
}
export function searchProjects(
  index: Entry[],
  query: string,
  visits: Record<number, Visit>,
  compare?: (a: Project, b: Project) => number,
) {
  const terms = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .map((term) => toForwardSlash(term) || "/");
  if (!terms.length) {
    return index
      .map((entry) => entry.project)
      .sort(
        (a, b) =>
          (compare?.(a, b) ?? (visits[b.id]?.at ?? 0) - (visits[a.id]?.at ?? 0)) ||
          compareNames(a.name, b.name),
      );
  }
  const hits = [];
  for (const entry of index) {
    const scores = terms.map((term) => score(entry, term));
    if (scores.includes(0)) {
      continue;
    }
    const p = entry.project,
      v = visits[p.id],
      rank =
        scores.reduce<number>((sum, s) => sum + s, 0) +
        (p.favorited_at ? 3 : 0) +
        Math.min(4, Math.log2((v?.count ?? 0) + 1));
    hits.push({ p, rank });
  }
  return hits
    .sort(
      (a, b) =>
        b.rank - a.rank ||
        (visits[b.p.id]?.at ?? 0) - (visits[a.p.id]?.at ?? 0) ||
        (compare?.(a.p, b.p) ?? 0) ||
        compareNames(a.p.name, b.p.name),
    )
    .map((hit) => hit.p);
}
export const statuses = ["dirty", "ahead", "behind", "running", "missing", "stale"] as const;
export function projectStatuses(
  p: Project,
  running: Set<number>,
  visit: Visit | undefined,
  now: number,
) {
  const git = p.git?.is_repo ? p.git : null;
  return {
    dirty: !!(git?.staged || git?.modified || git?.untracked),
    ahead: !!git?.ahead,
    behind: !!git?.remote_ahead,
    running: running.has(p.id),
    missing: !p.path_exists,
    stale: now - (visit?.at ?? p.created_at * 1000) > 90 * 86400000,
  };
}

// 压缩只有一个子目录且没有直接项目的中间节点，保留可选的公共父目录。
export function directoryGroups(projects: Project[], home = "") {
  const roots = new Set<string>();
  const dirs = new Map<string, { ids: number[]; direct: boolean; children: Set<string> }>();
  for (const p of projects) {
    let dir = parentDirectory(p.path),
      child = "";
    while (dir) {
      const node = dirs.get(dir) ?? {
        ids: [] as number[],
        direct: false,
        children: new Set<string>(),
      };
      node.ids.push(p.id);
      if (child) {
        node.children.add(child);
      } else {
        node.direct = true;
      }
      dirs.set(dir, node);
      child = dir;
      if (dir === "/" || !dir.includes("/") || /^\/\/[^/]+$/.test(dir)) {
        roots.add(dir);
        break;
      }
      dir = parentDirectory(dir);
    }
  }
  const groups: DirectoryGroup[] = [],
    homePath = toForwardSlash(home);
  function visit(path: string, depth: number, parent = "") {
    const node = dirs.get(path)!;
    if (!node.direct && node.children.size === 1) {
      visit([...node.children][0]!, depth, parent);
      return;
    }
    let label = path;
    if (parent) {
      label = path.slice(parent === "/" ? 1 : parent.length + 1);
    } else if (homePath && (path === homePath || path.startsWith(`${homePath}/`))) {
      label = `~${path.slice(homePath.length)}`;
    }
    groups.push({
      id: `dir:${path}`,
      path,
      name: label,
      depth,
      ids: node.ids,
      branch: node.children.size > 0,
    });
    for (const child of [...node.children].sort(compareNames)) {
      visit(child, depth + 1, path);
    }
  }
  for (const root of [...roots].sort(compareNames)) {
    visit(root, 0);
  }
  return groups;
}

interface DirectoryGroup {
  id: string;
  path: string;
  name: string;
  depth: number;
  ids: number[];
  branch: boolean;
}

export function visibleDirectories(groups: DirectoryGroup[], collapsed: string[], query: string) {
  const term = toForwardSlash(query).toLowerCase() || query.trim();
  if (term) {
    // 从后往前保留命中的节点及其祖先，不改变用户的折叠偏好。
    let parentDepth = -1;
    return [...groups]
      .reverse()
      .filter((group) => {
        if (
          group.depth !== parentDepth &&
          !group.path.toLowerCase().includes(term) &&
          !group.name.toLowerCase().includes(term)
        ) {
          return false;
        }
        parentDepth = group.depth - 1;
        return true;
      })
      .reverse();
  }
  const closed = new Set(collapsed);
  let maxDepth = Infinity;
  return groups.filter((group) => {
    if (group.depth > maxDepth) {
      return false;
    }
    maxDepth = closed.has(group.id) ? group.depth : Infinity;
    return true;
  });
}
