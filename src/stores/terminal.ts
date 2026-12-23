import { useWorkbenchStore } from "@/stores/workbench";
import { defineStore } from "pinia";
import { ref, onScopeDispose } from "vue";

import {
  appendCapped,
  createShellSession,
  listCommandSessions,
  removeCommandSession,
  renameCommandSession,
  restartCommandSession,
  runCommandSession,
  stopCommandSession,
  type RunCommandOptions,
} from "@/lib/terminal";
import type { TerminalKind } from "@/stores/settings";
import type { Project, TerminalSessionInfo } from "@/types";

/**
 * 内嵌终端会话状态:统一同步 Runner 注册表。
 * 服务元数据跨进程共享，输出仅在内存中保留;
 * open / activeId 是每个 webview 窗口自己的 UI 状态,不跨窗口同步。
 */
export const useTerminalStore = defineStore("terminal", () => {
  /** 全部会话(初始使用后端排序,已有会话更新时保持位置) */
  const sessions = ref<TerminalSessionInfo[]>([]),
    /** 终端面板是否展开 */
    open = ref(false),
    /** 当前选中的会话 id */
    activeId = ref<number | null>(null),
    /** 展开态面板高度(px,顶部边缘拖拽调整;窗口级 UI 状态,不持久化) */
    panelHeight = ref(288),
    /** 每个项目的页签手工排序(会话 id 列表);未列入的会话按默认排序附后 */
    tabOrders = ref(new Map<number, number[]>()),
    /** 保存用户查看过的最近一屏；不落盘 */
    buffers = new Map<number, string>(),
    /** 同秒内重启也要按代数清空前端缓存 */
    generations = new Map<number, number>();

  let initPromise: Promise<void> | null = null;

  /** 回填存量会话;与 settings.init 同模式,并发触发共享同一 Promise */
  function init(): Promise<void> {
    initPromise ??= doInit();
    return initPromise;
  }

  async function doInit() {
    const existing = await listCommandSessions();
    sessions.value = existing;
    for (const session of existing) {
      generations.set(session.id, session.generation ?? session.started_at);
    }
    if (typeof window !== "undefined") {
      timer = window.setInterval(() => void refresh(), 1000);
    }
  }
  let timer: number | undefined,
    refreshing = false,
    revision = 0;
  onScopeDispose(() => {
    if (timer !== undefined) {
      window.clearInterval(timer);
    }
  });
  // One registry refresh per webview, not per project or per tab.
  async function refresh() {
    if (refreshing) {
      return;
    }
    refreshing = true;
    const before = revision;
    try {
      const next = await listCommandSessions();
      if (before !== revision) {
        return;
      }
      const ids = new Set(next.map((s) => s.id));
      for (const s of sessions.value) {
        if (!ids.has(s.id)) {
          buffers.delete(s.id);
          generations.delete(s.id);
        }
      }
      if (sessions.value.some((s) => !ids.has(s.id))) {
        sessions.value = sessions.value.filter((s) => ids.has(s.id));
      }
      for (const info of [...next].reverse()) {
        const old = sessions.value.find((s) => s.id === info.id);
        if (
          !old ||
          old.generation !== info.generation ||
          old.status !== info.status ||
          old.exit_code !== info.exit_code ||
          old.cwd !== info.cwd ||
          old.label !== info.label ||
          old.started_at !== info.started_at
        ) {
          onSessionChanged(info);
        }
      }
    } catch {
      /* retain the last good snapshot on transient IPC failure */
    } finally {
      refreshing = false;
    }
  }

  function onSessionChanged(info: TerminalSessionInfo) {
    revision++;
    const knownStarted = generations.get(info.id),
      generation = info.generation ?? info.started_at;
    // 重启:后端缓冲已清空且 started_at 更新,前端缓存同步清空
    if (knownStarted !== undefined && generation !== knownStarted) {
      buffers.set(info.id, "");
    }
    generations.set(info.id, generation);
    const idx = sessions.value.findIndex((s) => s.id === info.id);
    if (idx >= 0) {
      sessions.value.splice(idx, 1, info);
    } else {
      sessions.value.push(info);
    }
  }

  function appendOutput(id: number, chunk: string) {
    if (!chunk) {
      return;
    }
    buffers.set(id, appendCapped(buffers.get(id) ?? "", chunk));
  }

  /** 用命令结果补齐状态;请求期间已刷新到新状态时保留事件状态,避免快速退出被旧的 running 响应覆盖。 */
  async function syncSessionCommand(command: () => Promise<TerminalSessionInfo>) {
    const previous = new Map(sessions.value.map((s) => [s.id, s])),
      info = await command();
    if (sessions.value.find((s) => s.id === info.id) === previous.get(info.id)) {
      onSessionChanged(info);
    }
    return info;
  }

  /** 统一执行入口:npm/docker/custom 重复执行复用运行中的会话,随后展开面板选中该会话。 */
  async function run(
    project: Project,
    command: string,
    opts: RunCommandOptions = {},
  ): Promise<void> {
    await init();
    const info = await syncSessionCommand(() => runCommandSession(project, command, opts));
    useWorkbenchStore().visit(project.id);
    activeId.value = info.id;
    open.value = true;
  }

  /** 主动创建应用内交互式 Shell;shell 显式指定类型,缺省使用设置中的默认 Shell */
  async function create(project: Project, shell?: TerminalKind) {
    await init();
    const info = await syncSessionCommand(() => createShellSession(project, shell));
    useWorkbenchStore().visit(project.id);
    activeId.value = info.id;
    open.value = true;
  }

  /** 修改会话展示名(原位更新,不改变页签顺序;期间被移除的会话不重新插入) */
  async function rename(id: number, label: string) {
    const info = await renameCommandSession(id, label),
      idx = sessions.value.findIndex((s) => s.id === id);
    if (idx >= 0) {
      revision++;
      sessions.value.splice(idx, 1, info);
    }
    return info;
  }

  /** 停止会话(整棵树);停止后刷新注册表 */
  async function stop(id: number) {
    await stopCommandSession(id);
    await refresh();
  }

  /** 重启会话:同步返回的新代数 */
  async function restart(id: number) {
    await syncSessionCommand(() => restartCommandSession(id));
  }

  /** 移除会话(运行中的后端先停止);选中态顺延到剩余首个 */
  async function remove(id: number) {
    await removeCommandSession(id);
    revision++;
    sessions.value = sessions.value.filter((s) => s.id !== id);
    buffers.delete(id);
    generations.delete(id);
    if (activeId.value === id) {
      activeId.value = sessions.value[0]?.id ?? null;
    }
  }

  /** 清除已结束会话;传 projectId 时仅清该项目的,opts.excludeInteractive 跳过交互式 Shell(全局菜单只展示命令会话) */
  async function clearFinished(projectId?: number, opts?: { excludeInteractive?: boolean }) {
    const finished = sessions.value.filter(
      (s) =>
        s.status !== "running" &&
        (projectId === undefined || s.project_id === projectId) &&
        !(opts?.excludeInteractive && s.interactive),
    );
    for (const s of finished) {
      await remove(s.id).catch(() => {});
    }
  }

  /** 会话输出缓存(面板打开/切换会话时一次性渲染,此后按偏移读取增量) */
  function outputOf(id: number): string {
    return buffers.get(id) ?? "";
  }

  /** 记录项目页签的手工排序(拖拽调整后调用) */
  function setTabOrder(projectId: number, ids: number[]) {
    const next = new Map(tabOrders.value);
    next.set(projectId, ids);
    tabOrders.value = next;
  }

  return {
    sessions,
    open,
    activeId,
    panelHeight,
    tabOrders,
    init,
    run,
    create,
    rename,
    stop,
    restart,
    remove,
    clearFinished,
    outputOf,
    appendOutput,
    resetOutput: (id: number) => buffers.delete(id),
    refresh,
    setTabOrder,
  };
});
