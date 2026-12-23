import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import type { RunCommandOptions } from "@/lib/terminal";
import type { Project, TerminalSessionInfo } from "@/types";
import { useTerminalStore } from "./terminal";

const mocks = vi.hoisted(() => ({
  listCommandSessions: vi.fn(),
  runCommandSession: vi.fn(),
  createShellSession: vi.fn(),
  renameCommandSession: vi.fn(),
  restartCommandSession: vi.fn(),
  runInTerminal: vi.fn(),
  cmd: vi.fn(async () => ({ at: Date.now(), count: 1 })),
  useSettingsStore: vi.fn(() => ({ embeddedTerminal: false })),
}));

vi.mock("@/lib/tauri", () => ({
  cmd: mocks.cmd,
  runInTerminal: mocks.runInTerminal,
}));

vi.mock("@/stores/settings", () => ({ useSettingsStore: mocks.useSettingsStore }));

vi.mock("@/lib/terminal", () => ({
  appendCapped: (prev: string, chunk: string) => prev + chunk,
  createShellSession: mocks.createShellSession,
  listCommandSessions: mocks.listCommandSessions,
  renameCommandSession: mocks.renameCommandSession,
  removeCommandSession: vi.fn(),
  restartCommandSession: mocks.restartCommandSession,
  runCommandSession: mocks.runCommandSession,
  stopCommandSession: vi.fn(),
}));

const project: Project = {
    id: 1,
    name: "demo",
    path: "D:/projects/demo",
    description: "",
    tags: [],
    git: null,
    path_exists: true,
    archived_at: null,
    favorited_at: null,
    auto_pull: false,
    wiki_auto_update: false,
    notify_git_update: true,
    notify_wiki_update: true,
    created_at: 0,
    updated_at: 0,
  },
  session: TerminalSessionInfo = {
    id: 42,
    project_id: project.id,
    project_name: project.name,
    label: "dev",
    kind: "npm",
    command: "npm run dev",
    interactive: false,
    cwd: project.path,
    status: "running",
    exit_code: null,
    started_at: 1,
    finished_at: null,
  };

beforeEach(() => {
  vi.clearAllMocks();
  setActivePinia(createPinia());
  mocks.listCommandSessions.mockResolvedValue([]);
  mocks.runCommandSession.mockResolvedValue(session);
  mocks.createShellSession.mockResolvedValue({ ...session, id: 43, interactive: true });
});

describe("内置终端统一执行", () => {
  const commands: { command: string; opts: RunCommandOptions }[] = [
    { command: "npm run dev", opts: { kind: "npm", cwd: "D:/projects/demo/packages/ui" } },
    { command: "echo hello", opts: { kind: "custom", label: "自定义命令" } },
    { command: "docker compose up -d", opts: { kind: "docker" } },
    { command: "mvn spring-boot:run", opts: { kind: "java", javaHome: "D:/jdk" } },
  ];

  it.each(commands)("$command 在内置终端执行，不读取旧的关闭设置", async ({ command, opts }) => {
    const store = useTerminalStore();

    await store.run(project, command, opts);

    expect(mocks.runCommandSession).toHaveBeenCalledExactlyOnceWith(project, command, opts);
    expect(mocks.runInTerminal).not.toHaveBeenCalled();
    expect(mocks.useSettingsStore).not.toHaveBeenCalled();
    expect(store.activeId).toBe(session.id);
    expect(store.open).toBe(true);
  });

  it("未传选项时使用默认参数，连续运行只初始化一次注册表", async () => {
    const store = useTerminalStore();

    await store.run(project, "echo first");
    await store.run(project, "echo second");

    expect(mocks.runCommandSession).toHaveBeenNthCalledWith(1, project, "echo first", {});
    expect(mocks.runCommandSession).toHaveBeenNthCalledWith(2, project, "echo second", {});
    expect(mocks.listCommandSessions).toHaveBeenCalledTimes(1);
  });

  it("再次运行已有 npm 命令时复用 Tab 并立即同步运行状态", async () => {
    const stopped = { ...session, status: "stopped" as const, finished_at: 2 };
    mocks.listCommandSessions.mockResolvedValueOnce([stopped]);
    const store = useTerminalStore();

    await store.run(project, session.command, { kind: "npm" });

    expect(store.sessions).toEqual([session]);
    expect(store.activeId).toBe(session.id);
    expect(store.open).toBe(true);
  });

  it.each(["run", "restart", "create"] as const)(
    "%s 响应返回前已刷新到退出状态时保留退出状态",
    async (action) => {
      mocks.listCommandSessions.mockResolvedValueOnce([{ ...session, status: "stopped" }]);
      const store = useTerminalStore();
      await store.init();
      const finished = { ...session, status: "exited" as const, exit_code: 0, finished_at: 2 },
        respondAfterExit = async () => {
          mocks.listCommandSessions.mockResolvedValueOnce([finished]);
          await store.refresh();
          return session;
        },
        commandMock = {
          run: mocks.runCommandSession,
          restart: mocks.restartCommandSession,
          create: mocks.createShellSession,
        }[action];
      commandMock.mockImplementationOnce(respondAfterExit);

      if (action === "run") {
        await store.run(project, session.command);
      } else if (action === "restart") {
        await store.restart(session.id);
      } else {
        await store.create(project);
      }

      expect(store.sessions).toEqual([finished]);
    },
  );

  it("内置会话启动失败时传播错误，不回退系统终端或打开空面板", async () => {
    const store = useTerminalStore(),
      error = new Error("启动终端失败");
    mocks.runCommandSession.mockRejectedValueOnce(error);

    await expect(store.run(project, "npm run dev")).rejects.toBe(error);

    expect(mocks.runInTerminal).not.toHaveBeenCalled();
    expect(store.activeId).toBeNull();
    expect(store.open).toBe(false);
  });

  it("仍可手动创建指定 Shell 的内置交互式终端", async () => {
    const store = useTerminalStore();

    await store.create(project, "powershell");

    expect(mocks.createShellSession).toHaveBeenCalledExactlyOnceWith(project, "powershell");
    expect(store.activeId).toBe(43);
    expect(store.open).toBe(true);
  });
});

describe("终端会话顺序", () => {
  it("重启和后续注册表刷新不会改变已有会话顺序", async () => {
    const first = { ...session, id: 1, started_at: 3 },
      second = { ...session, id: 2, status: "exited" as const, started_at: 2 },
      third = { ...session, id: 3, status: "exited" as const, started_at: 1 };
    mocks.listCommandSessions.mockResolvedValueOnce([first, second, third]);
    const restarted = { ...second, status: "running" as const, started_at: 4 };
    mocks.restartCommandSession.mockResolvedValueOnce(restarted);
    const store = useTerminalStore();
    await store.init();

    await store.restart(second.id);
    mocks.listCommandSessions.mockResolvedValueOnce([
      { ...restarted, status: "exited" },
      first,
      third,
    ]);
    await store.refresh();

    expect(store.sessions.map((s) => s.id)).toEqual([1, 2, 3]);
    expect(store.sessions[1]?.status).toBe("exited");
  });

  it("新建会话追加到末尾,重命名原位更新展示名", async () => {
    const first = { ...session, id: 1 },
      second = { ...session, id: 2 };
    mocks.listCommandSessions.mockResolvedValueOnce([first, second]);
    const created = { ...session, id: 3, interactive: true, label: "PowerShell" };
    mocks.createShellSession.mockResolvedValueOnce(created);
    const store = useTerminalStore();
    await store.init();

    await store.create(project);

    expect(store.sessions.map((s) => s.id)).toEqual([1, 2, 3]);
    expect(store.activeId).toBe(3);

    const renamed = { ...created, label: "构建终端" };
    mocks.renameCommandSession.mockResolvedValueOnce(renamed);
    await store.rename(3, "构建终端");

    expect(mocks.renameCommandSession).toHaveBeenCalledExactlyOnceWith(3, "构建终端");
    expect(store.sessions.map((s) => s.id)).toEqual([1, 2, 3]);
    expect(store.sessions[2]?.label).toBe("构建终端");
  });
});

it("同秒重启清空旧输出，跨端删除同步移除页签", async () => {
  mocks.listCommandSessions.mockResolvedValueOnce([{ ...session, generation: 1 }]);
  const store = useTerminalStore();
  await store.init();
  store.appendOutput(session.id, "first");
  expect(store.outputOf(session.id)).toBe("first");
  mocks.listCommandSessions.mockResolvedValueOnce([{ ...session, generation: 2 }]);
  await store.refresh();
  expect(store.outputOf(session.id)).toBe("");
  await store.refresh();
  expect(store.sessions).toEqual([]);
});
