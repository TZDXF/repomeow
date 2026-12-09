import { computed, nextTick, ref, watch, type ComputedRef, type Ref } from "vue";
import { isReadmeName } from "@/lib/file-kind";
import {
  buildVisibleRows,
  entryName,
  orphanedSubdirKeys,
  prefetchTargets,
  sameDirStructure,
  sortDirEntries,
} from "@/lib/lazy-file-tree";
import { cmd } from "@/lib/tauri";
import type { ProjectFileEntry } from "@/types";

const PREFETCH_CONCURRENCY = 4;

interface UseLazyProjectFilesOptions {
  rootPath: ComputedRef<string>;
  selected: Ref<string | null>;
}

/**
 * 项目文件树的逐层加载状态机。
 *
 * childrenMap 只缓存当前工作区已经读取的目录层级；可见目录的下一层会以固定并发数
 * 在后台预取。根路径变化时，旧请求通过序号失效，不会回填到新工作区。
 */
export function useLazyProjectFiles({ rootPath, selected }: UseLazyProjectFilesOptions) {
  const childrenMap = ref(new Map<string, ProjectFileEntry[]>()),
    expandedFolders = ref(new Set<string>()),
    listLoading = ref(false),
    listError = ref(false);
  let listSeq = 0;
  const inflight = new Map<string, Promise<void>>(),
    prefetchQueue: string[] = [],
    prefetchQueued = new Set<string>();
  let prefetchActive = 0;

  function prefetchNext(children: ProjectFileEntry[]) {
    for (const dir of prefetchTargets(children)) {
      if (childrenMap.value.has(dir) || inflight.has(dir) || prefetchQueued.has(dir)) {
        continue;
      }
      prefetchQueued.add(dir);
      prefetchQueue.push(dir);
    }
    pumpPrefetch();
  }

  function pumpPrefetch() {
    while (prefetchActive < PREFETCH_CONCURRENCY && prefetchQueue.length) {
      const dir = prefetchQueue.shift()!;
      prefetchQueued.delete(dir);
      prefetchActive++;
      void ensureChildren(dir).finally(() => {
        prefetchActive--;
        pumpPrefetch();
      });
    }
  }

  async function ensureChildren(dir: string): Promise<void> {
    if (childrenMap.value.has(dir)) {
      return;
    }
    const existing = inflight.get(dir);
    if (existing) {
      return existing;
    }
    const path = rootPath.value;
    if (!path) {
      return;
    }
    const seq = listSeq,
      request = (async () => {
        try {
          const entries = await cmd<ProjectFileEntry[]>("list_project_files", {
            path,
            dir: dir || null,
          });
          if (seq !== listSeq) {
            return;
          }
          applyListing(dir, sortDirEntries(entries));
        } catch {
          if (seq !== listSeq) {
            return;
          }
          if (dir === "") {
            listError.value = true;
          } else {
            const next = new Map(childrenMap.value);
            next.set(dir, []);
            childrenMap.value = next;
          }
        }
      })();
    inflight.set(dir, request);
    void request.finally(() => {
      if (inflight.get(dir) === request) {
        inflight.delete(dir);
      }
    });
    return request;
  }

  /**
   * 应用一次目录列表结果:先与现有缓存做结构签名比对,结构相同就不动任何状态。
   * 文件内容变化仍会让 list_project_files 返回同一批条目,此时保持原数组/原 Map
   * 引用,visibleRows 不重算、列表不重建——这正是「内容变化不刷新文件树」的落点。
   * 结构真的变了才替换该层,并只丢弃「已不存在的子目录」的子树缓存。
   */
  function applyListing(dir: string, entries: ProjectFileEntry[]) {
    const cached = childrenMap.value.get(dir);
    if (cached && sameDirStructure(cached, entries)) {
      return;
    }
    const next = new Map(childrenMap.value);
    for (const key of orphanedSubdirKeys([...next.keys()], dir, entries)) {
      next.delete(key);
    }
    next.set(dir, entries);
    childrenMap.value = next;
    if (dir === "" || expandedFolders.value.has(dir)) {
      prefetchNext(entries);
    }
  }

  /**
   * 强制重列一个已缓存目录(files://tree-changed 的结构级变更)。
   * 有意保留旧缓存重列期间不动:先删后取会让子树消失再出现(=闪烁),结构未变时
   * 也不应产生任何 setState。重列失败保留现有缓存,不因一次失败清空树。
   */
  async function relistDir(dir: string) {
    const path = rootPath.value;
    if (!path) {
      return;
    }
    const seq = listSeq;
    try {
      const entries = await cmd<ProjectFileEntry[]>("list_project_files", {
        path,
        dir: dir || null,
      });
      if (seq !== listSeq) {
        return;
      }
      applyListing(dir, sortDirEntries(entries));
    } catch {
      // 重列失败:保留缓存,树不闪也不空
    }
  }

  function toggleFolder(fullPath: string) {
    const children = childrenMap.value.get(fullPath);
    if (children && children.length === 0) {
      return;
    }
    const next = new Set(expandedFolders.value);
    if (next.has(fullPath)) {
      next.delete(fullPath);
    } else {
      next.add(fullPath);
      if (children) {
        prefetchNext(children);
      } else {
        void ensureChildren(fullPath);
      }
    }
    expandedFolders.value = next;
  }

  /** 加载并展开文件的全部祖先目录，使外部搜索选中的文件在树中可见。 */
  async function revealPath(path: string) {
    const segments = path.split("/"),
      prefixes: string[] = [];
    let prefix = "";
    for (let i = 0; i < segments.length - 1; i++) {
      prefix = prefix ? `${prefix}/${segments[i]}` : segments[i];
      prefixes.push(prefix);
    }
    await Promise.all(prefixes.map((dir) => ensureChildren(dir)));
    const next = new Set(expandedFolders.value);
    for (const dir of prefixes) {
      next.add(dir);
    }
    expandedFolders.value = next;
    await nextTick();
    document.querySelector(".file-row-selected")?.scrollIntoView({ block: "center" });
  }

  /**
   * 文件系统变更后的增量刷新(files://tree-changed)。
   * dirs = null:大规模变更/事件丢失,清空全部层级缓存后按展开状态重列;
   * 否则只重列受影响且已缓存过的目录——重列结果与缓存结构相同就不动状态,
   * 结构变了才替换该层并丢弃已不存在的子目录缓存。
   * 未缓存的目录无需处理,留给下次展开时按需加载。
   */
  function refreshDirs(dirs: Set<string> | null) {
    if (!rootPath.value) {
      return;
    }
    if (dirs === null) {
      childrenMap.value = new Map();
      void ensureChildren("");
      for (const dir of expandedFolders.value) {
        void ensureChildren(dir);
      }
      return;
    }
    const affected = [...dirs];
    for (const key of childrenMap.value.keys()) {
      const hit = affected.some((d) => key === d || (d !== "" && key.startsWith(`${d}/`)));
      if (hit) {
        void relistDir(key);
      }
    }
  }

  /**
   * 重列 dir 下已缓存的下级目录(不含 dir 自身)。
   * 用于根层 ignore 规则文件(.gitignore/.ignore)变化:祖先规则对全部后代的「是否被
   * 排除」口径生效(dir_entries 的 ignore crate 默认开 parents),而 refreshDirs 对根层
   * 只命中根层自身,深层灰显会停留在旧口径。调用方需已通过 refreshDirs 重列 dir 自身。
   */
  function refreshDescendants(dir: string) {
    if (!rootPath.value) {
      return;
    }
    for (const key of childrenMap.value.keys()) {
      const hit = dir === "" ? key !== "" : key.startsWith(`${dir}/`);
      if (hit) {
        void relistDir(key);
      }
    }
  }
  const visibleRows = computed(() => buildVisibleRows(childrenMap.value, expandedFolders.value)),
    rootEmpty = computed(
      () => childrenMap.value.has("") && childrenMap.value.get("")!.length === 0,
    );

  async function loadFiles() {
    if (!rootPath.value) {
      return;
    }
    listSeq++;
    inflight.clear();
    prefetchQueue.length = 0;
    prefetchQueued.clear();
    childrenMap.value = new Map();
    expandedFolders.value = new Set();
    listLoading.value = true;
    listError.value = false;
    try {
      await ensureChildren("");
      const readme = childrenMap.value
        .get("")
        ?.find((entry) => !entry.isDir && isReadmeName(entryName(entry.path)));
      if (readme && selected.value === null) {
        selected.value = readme.path;
      }
    } finally {
      listLoading.value = false;
    }
  }

  watch(rootPath, () => void loadFiles(), { immediate: true });

  return {
    expandedFolders,
    listError,
    listLoading,
    rootEmpty,
    refreshDirs,
    refreshDescendants,
    revealPath,
    toggleFolder,
    visibleRows,
  };
}
