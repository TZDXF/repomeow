import { describe, it, expect } from "vitest";
import type { TerminalSessionInfo } from "@/types";
import { orderCards, cardIcon, cardSessionId } from "./command-cards";

describe("command cards", () => {
  it("keeps new pins in insertion order and ignores removed pins without reordering the tray", () => {
    const pins = [1, 2, 3, 4].map((id) => ({ id }));
    expect(orderCards(pins, [3, 9, 1]).map((p) => p.id)).toEqual([3, 1, 2, 4]);
    expect(pins.map((p) => p.id)).toEqual([1, 2, 3, 4]);
  });
  it("uses custom icons before defaults and only infers script icons for package scripts", () => {
    expect(cardIcon({ kind: "customCommand", label: "build", icon: "cloud" })).toBe("cloud");
    expect(cardIcon({ kind: "customCommand", label: "build", icon: null })).toBe("terminal");
    expect(cardIcon({ kind: "packageScript", label: "build", icon: null })).toBe("package");
    expect(cardIcon({ kind: "packageScript", label: "dev", icon: null })).toBe("rocket");
  });
});

describe("card terminal selection", () => {
  const project = { id: 7, path: "C:\\repo" },
    pin = {
      kind: "packageScript",
      command: "pnpm dev",
      target_key: "web\ndev",
      cwd: "web",
    } as const,
    session: TerminalSessionInfo = {
      id: 1,
      project_id: 7,
      project_name: "demo",
      label: "dev",
      kind: "npm",
      command: "pnpm dev",
      interactive: false,
      cwd: "c:/repo/web/",
      status: "exited",
      started_at: 1,
      finished_at: 2,
      exit_code: 0,
    };
  it("matches finished sessions and excludes other worktrees, sources and projects", () => {
    expect(cardSessionId(project, pin, [session])).toBe(1);
    expect(
      cardSessionId(project, pin, [
        { ...session, cwd: "C:/other/web" },
        { ...session, kind: "custom" },
        { ...session, project_id: 2 },
        { ...session, interactive: true },
        { ...session, command: "pnpm build" },
      ]),
    ).toBeUndefined();
  });
  it("prefers the latest running tab even if another tab finished later", () => {
    expect(
      cardSessionId(project, pin, [
        { ...session, started_at: 10 },
        { ...session, id: 2, status: "running" },
        { ...session, id: 3, status: "running", started_at: 3 },
      ]),
    ).toBe(3);
  });
  it("keeps compose actions scoped to the exact service", () => {
    const service = {
        kind: "composeService",
        target_key: "compose.yml\nweb",
        command: "docker compose",
        cwd: null,
      } as const,
      docker = {
        ...session,
        cwd: project.path,
        kind: "docker",
        command: "docker compose restart web",
      };
    expect(
      cardSessionId(project, service, [
        docker,
        { ...docker, id: 2, command: "docker compose up -d web2" },
      ]),
    ).toBe(1);
  });
});
