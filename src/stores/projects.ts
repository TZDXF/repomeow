import { ref } from "vue";
import { defineStore } from "pinia";
import { gitCheckCoordinator, gitCheckKey } from "@/lib/git-check-coordinator";
import { cmd } from "@/lib/tauri";
import type {
  GitCheckScope,
  GitBranches,
  GitMergeResult,
  GitPullResult,
  GitRebaseResult,
  GitStatus,
  GitStatusItem,
  GitProjectChangedPayload,
  GitWorktree,
  Project,
} from "@/types";

export const useProjectsStore = defineStore("projects", () => {
  const projects = ref<Project[]>([]),
    /** 全量项目索引(id → Project):不受搜索/标签筛选裁剪。按 id 查项目(标题栏 tab 名、
     * 详情页/文件/Wiki/提交图路由反查、报告任务名等)统一走 getProjectById,
     * 避免首页搜索期间这些场景误判「项目不存在」而回退 #id 或误报 not-found */
    projectsById = ref(new Map<number, Project>()),
    projectIndexReady = ref(false),
    archivedProjects = ref<Project[]>([]),
    loading = ref(false),
    query = ref(""),
    selectedTagIds = ref<number[]>([]);

  /** 重新定位会保留项目 id，但不能继承旧目录的状态。 */
  function preserveGit(project: Project, previous?: Project) {
    if (previous?.path === project.path) {
      project.git ??= previous.git;
    }
  }

  /** 写入全量索引;替换时保留相同工作目录的 git 状态 */
  function upsertProjects(list: Project[]) {
    for (const p of list) {
      preserveGit(p, projectsById.value.get(p.id));
      projectsById.value.set(p.id, p);
    }
  }

  /** 按 id 查项目(全量索引,不受搜索/标签筛选影响;项目删除/归档后返回 undefined) */
  function getProjectById(id: number): Project | undefined {
    return projectsById.value.get(id);
  }

  /**
   * 拉取项目列表。
   * withGit 为 false 时(搜索/筛选等高频操作)不重新拉取 git 状态,
   * 仅按项目 id 保留已有的 git 信息,避免频繁触发 git 更新。
   */
  let fetchSequence = 0;
  async function fetchProjects(options: { withGit?: boolean } = {}) {
    const sequence = ++fetchSequence;
    const withGit = options.withGit ?? true,
      queryText = query.value.trim() || null,
      tagIds = selectedTagIds.value.length ? selectedTagIds.value : null;
    loading.value = true;
    try {
      const list = await cmd<Project[]>("list_projects", {
          query: queryText,
          tagIds,
        }),
        previous = new Map(projects.value.map((p) => [p.id, p] as const));
      if (sequence !== fetchSequence) {
        return;
      }
      list.forEach((p) => {
        preserveGit(p, previous.get(p.id));
      });
      projects.value = list;
      if (queryText || tagIds) {
        upsertProjects(list);
      } else {
        replaceProjectIndex(list);
      }
      if (withGit) {
        // Git 状态后台补齐,不阻塞列表渲染(一次批量 IPC,后端带缓存)
        refreshAllGitStatus();
      }
    } finally {
      if (sequence === fetchSequence) {
        loading.value = false;
      }
    }
  }

  function replaceProjectIndex(all: Project[]) {
    const previous = projectsById.value;
    for (const project of all) {
      preserveGit(project, previous.get(project.id));
    }
    projectsById.value = new Map(all.map((project) => [project.id, project]));
    projectIndexReady.value = true;
  }

  async function refreshFromExternal() {
    const sequence = ++fetchSequence;
    let all: Project[];
    try {
      all = await cmd<Project[]>("list_projects", { query: null, tagIds: null });
    } finally {
      // 被本次同步取代的列表请求不会再清理 loading。
      if (sequence === fetchSequence) {
        loading.value = false;
      }
    }
    replaceProjectIndex(all);
    // 无筛选时全量索引与首页来自同一查询。期间若有新请求,仍按最新条件回读。
    if (sequence === fetchSequence && !query.value.trim() && !selectedTagIds.value.length) {
      projects.value = all;
      await fetchArchivedProjects();
      return;
    }
    await Promise.all([fetchProjects({ withGit: false }), fetchArchivedProjects()]);
  }

  function setQuery(value: string) {
    query.value = value;
    fetchProjects({ withGit: false });
  }

  function toggleTagFilter(tagId: number) {
    selectedTagIds.value = selectedTagIds.value.includes(tagId)
      ? selectedTagIds.value.filter((id) => id !== tagId)
      : [...selectedTagIds.value, tagId];
    fetchProjects({ withGit: false });
  }

  function clearTagFilters() {
    if (!selectedTagIds.value.length) {
      return;
    }
    selectedTagIds.value = [];
    fetchProjects({ withGit: false });
  }

  /** 重新拉取单个项目(保留已有的 git 状态,后端不返回);无论是否在当前筛选结果内都同步全量索引 */
  async function refreshProject(id: number) {
    const fresh = await cmd<Project>("get_project", { id }),
      idx = projects.value.findIndex((p) => p.id === id);
    if (idx >= 0) {
      preserveGit(fresh, projects.value[idx]);
      projects.value[idx] = fresh;
    }
    upsertProjects([fresh]);
    return fresh;
  }

  /**
   * 兜底注入:托盘弹窗跳详情时,主窗口列表可能因搜索/标签筛选被裁剪,
   * 这里强制按 id 单点拉取写入全量索引,保证详情页/标题栏 tab 能查到;
   * 无筛选时同步进列表,筛选中则只进索引,避免污染搜索结果。
   * 后端真实找不到时向上抛错,调用方决定是否降级跳转到 not-found 页。
   */
  async function ensureProjectLoaded(id: number) {
    const fresh = await cmd<Project>("get_project", { id });
    upsertProjects([fresh]);
    const filtered = query.value.trim().length > 0 || selectedTagIds.value.length > 0;
    if (!filtered) {
      const idx = projects.value.findIndex((p) => p.id === id);
      if (idx >= 0) {
        preserveGit(fresh, projects.value[idx]);
        projects.value[idx] = fresh;
      } else {
        projects.value.push(fresh);
      }
    }
    return fresh;
  }

  /**
   * 刷新单个项目的 git 状态。
   * 默认走后端 15s 缓存:详情页进入等高频场景直接命中,避免每次进大仓库都重跑
   * git status;缓存过期由后端统一检查循环兜底保鲜,结果经统一事件推送。
   * git 写操作本身会返回最新状态并回填缓存,不经过此函数。
   *
   * 所有入口共享 `gitCheckCoordinator`:同一路径 15s 内的检查直接复用(即使调用方
   * 要求 force、即使前一次检查来自详情页/聚焦刷新/写操作回退),避免大仓库被反复
   * 扫描;确需真正重扫时传 `recheck: true` 或先 `forgetGitStatus`。
   */
  async function refreshGitStatus(
    project: Project,
    options: { force?: boolean; recheck?: boolean } = {},
  ) {
    const force = options.force ?? false,
      recheck = options.recheck ?? false,
      key = gitCheckKey(project.path);
    if (recheck) {
      // 显式要求重扫:丢弃该路径的现有记录与进行中请求,不被刚完成的检查挡住
      gitCheckCoordinator.forget(key);
    } else {
      const cached = gitCheckCoordinator.cached<GitStatus>(key);
      if (cached) {
        // 15s 内已被任何入口检查过:直接复用,不再发 IPC(force 也不能绕开这条保护)
        project.git = cached;
        return project.git;
      }
      const pending = gitCheckCoordinator.pending<GitStatus>(key);
      if (pending) {
        // 同一路径已有检查在跑:复用它,不叠加并发扫描
        project.git = await pending.catch(() => project.git ?? null);
        return project.git;
      }
    }
    const registered = projects.value.some((p) => p.id === project.id && p.path === project.path),
      scope: GitCheckScope = registered
        ? { kind: "project", projectId: project.id }
        : { kind: "path", path: project.path },
      run = async () => {
        const items = await cmd<GitStatusItem[]>("check_git_status", {
          scope,
          force,
          fetchRemote: false,
        });
        const item = items.find((i) => i.path === project.path) ?? items[0];
        if (!item) {
          throw new Error("git status unavailable");
        }
        return item.status;
      },
      request = run(),
      finish = gitCheckCoordinator.begin(key, request);
    try {
      const status = await request;
      finish({ ok: true, value: status });
      project.git = status;
    } catch {
      finish({ ok: false });
      // 失败重试一次;仍失败时保留旧值(原本就没有则保持 null),避免卡片 git 信息闪烁丢失
      try {
        project.git = await run();
      } catch {
        /* 保留旧值,等待下一轮后台刷新 */
      }
    }
    return project.git;
  }

  /**
   * 批量刷新所有项目的 git 状态:一次 IPC 返回全部(后端带缓存)。
   * force 为 true 时绕过后端缓存强制重查(启动/用户主动刷新)。
   * 结果会登记到共享协调器,避免单项目入口紧接着再扫一遍。
   */
  async function refreshAllGitStatus(force = false) {
    try {
      const scope: GitCheckScope = { kind: "all" },
        items = await cmd<GitStatusItem[]>("check_git_status", {
          scope,
          force,
          fetchRemote: false,
        });
      applyGitStatusItems(items);
      for (const item of items) {
        gitCheckCoordinator.record(item.path, item.status);
      }
    } catch {
      // 失败静默:由后端事件推送/窗口聚焦兜底补充
    }
  }

  /** 丢弃某路径的 Git 检查记录(路径变更/worktree 合回变基后必须强制重扫) */
  function forgetGitStatus(path: string) {
    gitCheckCoordinator.forget(path);
  }

  /** 按路径批量写入 git 状态(后端事件推送与批量命令共用) */
  function applyGitStatusItems(items: GitStatusItem[]) {
    if (!items.length) {
      return;
    }
    const byPath = new Map(items.map((i) => [i.path, i.status]));
    const apply = (project: Project) => {
      const status = byPath.get(project.path);
      if (status) {
        project.git = status;
      }
    };
    projectsById.value.forEach(apply);
    projects.value.forEach(apply);
  }

  /** 详情页可能不在筛选结果中，且同一项目的 worktree 不能覆盖主工作区。 */
  function applyGitProjectEvent(payload: GitProjectChangedPayload) {
    const matches = (project: Project) =>
      project.path === payload.path &&
      (payload.project_id == null || payload.project_id === project.id);
    const indexed =
      payload.project_id == null
        ? [...projectsById.value.values()].find(matches)
        : projectsById.value.get(payload.project_id);
    if (indexed && matches(indexed)) {
      indexed.git = payload.status;
    }
    const visible = projects.value.find(matches);
    if (visible && visible !== indexed) {
      visible.git = payload.status;
    }
    // 事件携带的就是刚查到的状态:登记到共享记录,紧随其后的聚焦/进页检查直接复用
    gitCheckCoordinator.record(payload.path, payload.status);
  }

  async function addProject(path: string, name: string, description?: string) {
    const project = await cmd<Project>("add_project", {
      path,
      name,
      description: description?.trim() ? description.trim() : null,
    });
    // 新项目可能被当前搜索/标签筛选排除,先写入索引供详情页与标题栏查询。
    upsertProjects([project]);
    await fetchProjects();
    return project;
  }

  /** 克隆仓库到本地,返回克隆后的路径;可被 cancelClone 中断。
   *  accountId 传入时后端用绑定账号 token 克隆(成功后重置 origin 为干净 URL) */
  async function cloneProject(
    url: string,
    targetPath: string,
    jobId: string,
    accountId?: number,
    shallow = false,
  ): Promise<string> {
    return cmd<string>("git_clone", {
      url,
      targetPath,
      jobId,
      accountId: accountId ?? null,
      shallow,
    });
  }

  /** 取消进行中的克隆(后端 kill 子进程并清理半成品目录) */
  async function cancelClone(jobId: string) {
    await cmd("cancel_git_clone", { jobId });
  }

  async function updateProject(id: number, name: string, description: string) {
    const project = await cmd<Project>("update_project", { id, name, description }),
      idx = projects.value.findIndex((p) => p.id === id);
    if (idx >= 0) {
      projects.value[idx] = project;
    }
    upsertProjects([project]);
    return project;
  }

  /** 重新指定项目目录(目录被移动后修复登记路径),成功后重新探测 git 状态 */
  async function updateProjectPath(id: number, path: string) {
    const project = await cmd<Project>("update_project_path", { id, path }),
      idx = projects.value.findIndex((p) => p.id === id);
    if (idx >= 0) {
      projects.value[idx] = project;
    }
    upsertProjects([project]);
    if (project.path_exists) {
      // 路径刚变更:旧路径记录已失效,新路径强制重扫一次
      await refreshGitStatus(project, { force: true, recheck: true });
    }
    return project;
  }

  /** 应用内移动项目目录到新的父目录下(可改名),成功后重新探测 git 状态 */
  async function moveProjectDir(id: number, targetParent: string, dirName: string) {
    const project = await cmd<Project>("move_project_dir", { id, targetParent, dirName }),
      idx = projects.value.findIndex((p) => p.id === id);
    if (idx >= 0) {
      projects.value[idx] = project;
    }
    upsertProjects([project]);
    // 目录刚移动,路径记录不可信:强制重扫
    await refreshGitStatus(project, { force: true, recheck: true });
    return project;
  }

  /** 归档项目:软删除,历史数据保留;归档后不再展示、不再获取 git 状态 */
  async function archiveProject(id: number) {
    await cmd("archive_project", { id });
    projects.value = projects.value.filter((p) => p.id !== id);
    projectsById.value.delete(id);
  }

  /**
   * 就地改写一个项目的字段:列表(会被首页搜索/标签筛选裁剪)与全量索引
   * (详情页/标题栏按 id 取项目)两处都要改。
   *
   * 只改 `projects.value` 是 TZD-236「项目详情页通知开关关不掉」的根因:详情页的
   * `project` 来自 `getProjectById`(全量索引),筛选态下该 id 不在 `projects.value`
   * 里，写入成功后详情页仍会显示旧值。
   */
  function patchProject(id: number, patch: Partial<Project>) {
    const inList = projects.value.find((p) => p.id === id),
      indexed = projectsById.value.get(id);
    if (inList) {
      Object.assign(inList, patch);
    }
    if (indexed && indexed !== inList) {
      Object.assign(indexed, patch);
    }
  }

  /** 设置/取消收藏:成功后就地更新 favorited_at,列表排序由 computed 响应 */
  async function setFavorite(id: number, favorite: boolean) {
    await cmd("set_project_favorite", { id, favorite });
    const favoritedAt = favorite ? Math.floor(Date.now() / 1000) : null;
    patchProject(id, { favorited_at: favoritedAt });
    return favoritedAt;
  }

  /** 设置/取消「跟踪更新」:开启后远端有更新时后台自动快进拉取(无法快进即取消,不提醒) */
  async function setAutoPull(id: number, enabled: boolean) {
    await cmd("set_project_auto_pull", { id, enabled });
    patchProject(id, { auto_pull: enabled });
  }

  /** 设置/取消项目级「Wiki 自动增量更新」:与跟踪更新相互独立 */
  async function setWikiAutoUpdate(id: number, enabled: boolean) {
    await cmd("set_project_wiki_auto_update", { id, enabled });
    patchProject(id, { wiki_auto_update: enabled });
  }

  /** 设置/取消项目级「代码更新通知」:只影响是否推送,不影响跟踪更新是否拉取 */
  async function setNotifyGitUpdate(id: number, enabled: boolean) {
    await cmd("set_project_notify_git_update", { id, enabled });
    patchProject(id, { notify_git_update: enabled });
  }

  /** 设置/取消项目级「Wiki 更新通知」:只影响是否推送,不影响是否自动更新 */
  async function setNotifyWikiUpdate(id: number, enabled: boolean) {
    await cmd("set_project_notify_wiki_update", { id, enabled });
    patchProject(id, { notify_wiki_update: enabled });
  }

  /** 拉取已归档项目列表(设置页归档管理用) */
  async function fetchArchivedProjects() {
    archivedProjects.value = await cmd<Project[]>("list_archived_projects");
  }

  /** 取消归档:恢复到项目列表 */
  async function unarchiveProject(id: number) {
    await cmd("unarchive_project", { id });
    archivedProjects.value = archivedProjects.value.filter((p) => p.id !== id);
    await fetchProjects();
  }

  /** 彻底删除项目(不可恢复,历史数据一并删除;不会删除磁盘文件) */
  async function deleteProject(id: number) {
    await cmd("delete_project", { id });
    archivedProjects.value = archivedProjects.value.filter((p) => p.id !== id);
    projectsById.value.delete(id);
  }

  // --- Git 写操作:错误向上抛出由 UI toast,成功后用返回的最新状态就地更新 ---

  function listBranches(project: Project) {
    return cmd<GitBranches>("list_git_branches", { path: project.path });
  }

  /** 在项目目录初始化 git 仓库;branch 空回退 main,remoteUrl 非空时添加为 origin */
  async function initRepository(project: Project, branch: string, remoteUrl?: string) {
    project.git = await cmd<GitStatus>("git_init", {
      path: project.path,
      branch,
      remoteUrl: remoteUrl || null,
    });
  }

  /**
   * 切换分支。create: 创建并切换;remote: branch 形如 "origin/feature",
   * 本地无同名分支时自动创建跟踪分支;startPoint: create 时的基点(本地分支或 origin/xxx)
   */
  async function checkoutBranch(
    project: Project,
    branch: string,
    options: { create?: boolean; remote?: boolean; startPoint?: string } = {},
  ) {
    project.git = await cmd<GitStatus>("git_checkout", {
      path: project.path,
      branch,
      create: options.create ?? false,
      remote: options.remote ?? false,
      startPoint: options.startPoint ?? null,
    });
  }

  /** 提交更改(未暂存修改始终纳入;includeUntracked 控制是否包含未跟踪文件;
   * paths 为提交对话框勾选的文件子集,空/null 表示全量提交) */
  async function commitChanges(
    project: Project,
    message: string,
    includeUntracked: boolean,
    paths?: string[] | null,
    stagedOnly = false,
  ) {
    project.git = await cmd<GitStatus>("git_commit", {
      stagedOnly,
      path: project.path,
      message,
      includeUntracked,
      paths: paths ?? null,
    });
  }

  /** 拉取远端;返回冲突文件列表(非空表示产生了合并冲突)。branch 指定拉取其他本地分支(快进更新,不切工作区) */
  async function pullRepository(project: Project, branch?: string) {
    const result = await cmd<GitPullResult>("git_pull", {
      path: project.path,
      branch: branch ?? null,
    });
    project.git = result.status;
    return result.conflicts;
  }

  /** 推送分支(无 upstream 时后端自动 -u <远端>,优先 origin);branch 缺省推送当前分支 */
  async function pushRepository(project: Project, branch?: string) {
    project.git = await cmd<GitStatus>("git_push", {
      path: project.path,
      branch: branch ?? null,
    });
  }

  /** 删除本地分支;force=false 仅允许删除已合并分支(未合并报 git_branch_not_merged) */
  async function deleteBranch(project: Project, branch: string, force: boolean) {
    project.git = await cmd<GitStatus>("git_branch_delete", {
      path: project.path,
      branch,
      force,
    });
  }

  /** 删除远程分支(branch 形如 "origin/feature/x",后端 push --delete 移除远端引用) */
  async function deleteRemoteBranch(project: Project, branch: string) {
    project.git = await cmd<GitStatus>("git_remote_branch_delete", {
      path: project.path,
      branch,
    });
  }

  /** 更新单个远程分支的跟踪引用(branch 形如 "origin/feature/x");不切工作区、不合并 */
  async function fetchRemoteBranch(project: Project, branch: string) {
    project.git = await cmd<GitStatus>("git_remote_branch_fetch", {
      path: project.path,
      branch,
    });
  }

  /** 更新全部远程分支(fetch --prune --all);同时清理远端已删除分支的陈旧引用 */
  async function fetchAllRemoteBranches(project: Project) {
    project.git = await cmd<GitStatus>("git_remote_branches_fetch", {
      path: project.path,
    });
  }

  // --- worktree / 合并 / 变基 ---

  /** 列出仓库的全部 worktree(第一条为主工作区) */
  function listWorktrees(project: Project) {
    return cmd<GitWorktree[]>("list_git_worktrees", { path: project.path });
  }

  /**
   * 创建 worktree,返回最新 worktree 列表。
   * worktreePath 支持 `{branch}` 占位符与相对路径(后端基于主工作区根解析);
   * createBranch 为 true 时检出新分支(可选 startPoint 基点),
   * 为 false 时挂载已有分支(本地分支或 origin/xxx 远程分支;远程无本地同名时
   * 创建跟踪分支,同名时本地落后会先快进对齐,分叉报 git_branch_diverged)
   */
  function addWorktree(
    project: Project,
    worktreePath: string,
    branch: string,
    options: { createBranch?: boolean; startPoint?: string; baseBranch?: string } = {},
  ) {
    return cmd<GitWorktree[]>("git_worktree_add", {
      path: project.path,
      worktreePath,
      branch,
      createBranch: options.createBranch ?? true,
      startPoint: options.startPoint ?? null,
      baseBranch: options.baseBranch ?? null,
    });
  }

  /** 删除 worktree;force 强制(含未提交修改时),deleteBranch 同时删除其检出的本地分支;
   *  branch 为 worktree 检出分支名,供上次部分成功(登记已删、分支未删)后的强制重试使用 */
  function removeWorktree(
    project: Project,
    worktreePath: string,
    options: { force?: boolean; deleteBranch?: boolean; branch?: string | null } = {},
  ) {
    return cmd<GitWorktree[]>("git_worktree_remove", {
      path: project.path,
      worktreePath,
      force: options.force ?? false,
      deleteBranch: options.deleteBranch ?? false,
      branch: options.branch ?? null,
    });
  }

  /**
   * 将 branch 合并进目标分支(target 缺省为主工作区当前分支);squash 时只暂存不提交。
   * 目标分支检出在其它 worktree 时在该 worktree 内合并(不回写 project.git);
   * 未被任何 worktree 检出时仅快进。返回冲突文件列表(非空表示有冲突)与实际合并位置
   */
  async function mergeBranch(
    project: Project,
    branch: string,
    options: { squash?: boolean; target?: string } = {},
  ) {
    const result = await cmd<GitMergeResult>("git_merge", {
      path: project.path,
      branch,
      target: options.target ?? null,
      squash: options.squash ?? false,
    });
    // 仅当合并发生在主工作区(target 缺省或即主工作区当前分支)时回写状态
    if (!options.target || options.target === project.git?.branch) {
      project.git = result.status;
    }
    return { conflicts: result.conflicts, mergedIn: result.merged_in };
  }

  /** 中止进行中的合并(git merge --abort) */
  async function abortMerge(project: Project) {
    project.git = await cmd<GitStatus>("git_merge_abort", { path: project.path });
  }

  /**
   * 将 path 所在工作区的当前分支变基到 onto 之上(默认传项目路径;
   * worktree 场景传 worktree 路径,此时不回写 project.git)。返回冲突列表与是否中断
   */
  async function rebaseBranch(project: Project, onto: string, path?: string) {
    const result = await cmd<GitRebaseResult>("git_rebase", {
      path: path ?? project.path,
      onto,
    });
    if (!path) {
      project.git = result.status;
    }
    return { conflicts: result.conflicts, inProgress: result.in_progress };
  }

  /** 中止进行中的变基(git rebase --abort);path 缺省为项目路径 */
  async function abortRebase(project: Project, path?: string) {
    const status = await cmd<GitStatus>("git_rebase_abort", { path: path ?? project.path });
    if (!path) {
      project.git = status;
    }
  }

  return {
    refreshFromExternal,
    projects,
    projectsById,
    projectIndexReady,
    archivedProjects,
    loading,
    query,
    selectedTagIds,
    fetchProjects,
    setQuery,
    toggleTagFilter,
    clearTagFilters,
    refreshProject,
    ensureProjectLoaded,
    getProjectById,
    addProject,
    cloneProject,
    cancelClone,
    updateProject,
    updateProjectPath,
    moveProjectDir,
    archiveProject,
    setFavorite,
    setAutoPull,
    setWikiAutoUpdate,
    setNotifyGitUpdate,
    setNotifyWikiUpdate,
    fetchArchivedProjects,
    unarchiveProject,
    deleteProject,
    refreshGitStatus,
    refreshAllGitStatus,
    forgetGitStatus,
    applyGitStatusItems,
    applyGitProjectEvent,
    listBranches,
    initRepository,
    checkoutBranch,
    commitChanges,
    pullRepository,
    pushRepository,
    deleteBranch,
    deleteRemoteBranch,
    fetchRemoteBranch,
    fetchAllRemoteBranches,
    listWorktrees,
    addWorktree,
    removeWorktree,
    mergeBranch,
    abortMerge,
    rebaseBranch,
    abortRebase,
  };
});
