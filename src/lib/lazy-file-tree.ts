import type { FileTreeRow } from "@/lib/file-tree";
import type { ProjectFileEntry } from "@/types";

/**
 * 懒加载文件树的纯逻辑:后端按层返回目录子项(ProjectFiles 缓存于 childrenMap,
 * key 为目录相对路径、根为 ""),此处负责层内排序、可见行展开与预取目标挑选,
 * 与 Vue 状态解耦便于单测;行形状与静态树的 flattenVisibleTree 同构(FileTreeRow)
 */

/** 单层预取的目录数上限:防止超宽目录(如未排除的依赖目录)一次排入过多后台请求 */
export const PREFETCH_MAX_PER_LEVEL = 100;

/** 条目显示名(相对路径最后一段) */
export function entryName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** 层内排序:目录在前、文件在后,同层按名称排序(与 buildFileTree 同比较器) */
export function sortDirEntries(entries: ProjectFileEntry[]): ProjectFileEntry[] {
  return [...entries].sort((a, b) => {
    const dirDiff = Number(b.isDir) - Number(a.isDir);
    return dirDiff || entryName(a.path).localeCompare(entryName(b.path));
  });
}

/**
 * 预取目标:子项中未被 git 排除的目录(排除目录如 node_modules 展开时按需拉取,
 * 不提前扫),按当前顺序至多取 PREFETCH_MAX_PER_LEVEL 个
 */
export function prefetchTargets(children: readonly ProjectFileEntry[]): string[] {
  const out: string[] = [];
  for (const e of children) {
    if (!e.isDir || e.ignored) {
      continue;
    }
    out.push(e.path);
    if (out.length >= PREFETCH_MAX_PER_LEVEL) {
      break;
    }
  }
  return out;
}

/**
 * 两次同层列表结果的结构是否相同:只比条目名/类型/排除标记。
 * 文件内容变化不会改动这些字段,是「内容变化不该重建文件树」的判据;
 * 任一目录增删改名都必然改动其中一项,故不会漏掉真实的结构变更。
 * 调用双方须是同一排序口径(compare 前先 sortDirEntries)。
 */
export function sameDirStructure(
  a: readonly ProjectFileEntry[],
  b: readonly ProjectFileEntry[],
): boolean {
  if (a.length !== b.length) {
    return false;
  }
  return a.every((entry, i) => {
    const other = b[i];
    return (
      !!other &&
      entry.path === other.path &&
      entry.isDir === other.isDir &&
      entry.ignored === other.ignored
    );
  });
}

/**
 * 重列 dir 之后已失效的下级缓存键:dir 层里已不存在的子目录及其子树。
 * 只看「直接子目录是否还在 entries 中」,因此 dir 层结构没变时不会误删任何缓存,
 * 也就不会出现子树先消失再出现的刷新闪烁。
 */
export function orphanedSubdirKeys(
  keys: readonly string[],
  dir: string,
  entries: readonly ProjectFileEntry[],
): string[] {
  const prefix = dir ? `${dir}/` : "",
    liveDirs = new Set(entries.filter((e) => e.isDir).map((e) => e.path)),
    out: string[] = [];
  for (const key of keys) {
    if (key === dir || key === "" || !key.startsWith(prefix)) {
      continue;
    }
    const seg = key.slice(prefix.length).split("/")[0]!;
    if (!liveDirs.has(prefix + seg)) {
      out.push(key);
    }
  }
  return out;
}

/**
 * 由 childrenMap + 展开集合生成可见行:DFS 根层,仅下钻「已展开且子层已加载」的目录;
 * 已展开但子层未就位的目录追加一行加载占位
 */
export function buildVisibleRows(
  childrenMap: ReadonlyMap<string, readonly ProjectFileEntry[]>,
  expanded: ReadonlySet<string>,
): FileTreeRow<ProjectFileEntry>[] {
  const out: FileTreeRow<ProjectFileEntry>[] = [],
    walk = (dir: string, depth: number) => {
      const children = childrenMap.get(dir);
      if (!children) {
        return;
      }
      for (const entry of children) {
        const knownEmpty = entry.isDir && childrenMap.get(entry.path)?.length === 0,
          isExpanded = expanded.has(entry.path);
        out.push({
          key: entry.path,
          name: entryName(entry.path),
          fullPath: entry.path,
          isDir: entry.isDir,
          depth,
          expanded: isExpanded,
          expandable: entry.isDir && !knownEmpty,
          dimmed: entry.ignored,
          loading: false,
          data: entry,
        });
        if (!entry.isDir || !isExpanded) {
          continue;
        }
        if (childrenMap.has(entry.path)) {
          walk(entry.path, depth + 1);
        } else {
          out.push({
            key: `${entry.path}::__loading`,
            name: "",
            fullPath: entry.path,
            isDir: false,
            depth: depth + 1,
            expanded: false,
            expandable: false,
            dimmed: false,
            loading: true,
            data: null,
          });
        }
      }
    };
  walk("", 0);
  return out;
}
