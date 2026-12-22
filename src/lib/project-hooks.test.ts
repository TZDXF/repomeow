import { describe, expect, it } from "vitest";
import {
  HOOK_STAGES,
  buildHookCommandOptions,
  decodeHookChoice,
  encodeHookChoice,
  hookOptionKey,
  isHookTargetAvailable,
  packageScriptTargetKey,
} from "./project-hooks";
import type { CustomCommand, PackageScriptsGroup, ProjectHook } from "@/types";

const customCommands: CustomCommand[] = [
  {
    id: 7,
    project_id: 1,
    name: "格式化",
    command: "pnpm format",
    description: "",
    icon: "",
    sort_order: 0,
  },
];

const groups: PackageScriptsGroup[] = [
  {
    dir: ".",
    package_name: "demo",
    package_manager: "pnpm",
    scripts: [{ name: "build", command: "vite build" }],
  },
  {
    dir: "packages/api",
    package_name: "api",
    scripts: [{ name: "start", command: "node index.js" }],
  },
];

describe("project hooks helpers", () => {
  it("exposes the supported stages in display order", () => {
    expect(HOOK_STAGES).toEqual(["code_update", "wiki_update"]);
  });

  it("round-trips choice values including newline-bearing package script keys", () => {
    const key = packageScriptTargetKey("packages/api", "start");
    expect(key).toBe("packages/api\nstart");

    const encoded = encodeHookChoice("packageScript", key);
    expect(decodeHookChoice(encoded)).toEqual({
      kind: "packageScript",
      targetKey: key,
    });
    expect(decodeHookChoice(encodeHookChoice("customCommand", "7"))).toEqual({
      kind: "customCommand",
      targetKey: "7",
    });
  });

  it("rejects malformed or unknown choice values", () => {
    expect(decodeHookChoice("")).toBeNull();
    expect(decodeHookChoice("no-separator")).toBeNull();
    expect(decodeHookChoice("unknown\n7")).toBeNull();
    expect(decodeHookChoice("customCommand\n")).toBeNull();
  });

  it("builds options from existing custom commands and package scripts only", () => {
    const options = buildHookCommandOptions(customCommands, groups);
    expect(options).toEqual([
      {
        kind: "customCommand",
        targetKey: "7",
        label: "格式化",
        command: "pnpm format",
      },
      {
        kind: "packageScript",
        targetKey: ".\nbuild",
        label: "build",
        command: "pnpm run build",
        groupDir: ".",
      },
      {
        kind: "packageScript",
        targetKey: "packages/api\nstart",
        label: "start",
        command: "npm run start",
        groupDir: "packages/api",
      },
    ]);
    expect(hookOptionKey("customCommand", "7")).toBe("customCommand\n7");
    expect(new Set(options.map((o) => hookOptionKey(o.kind, o.targetKey))).size).toBe(3);
  });

  it("detects hooks whose target command disappeared", () => {
    const options = buildHookCommandOptions(customCommands, groups);
    const hook = {
      id: 1,
      project_id: 1,
      stage: "code_update",
      kind: "packageScript",
      target_key: ".\nbuild",
      label: "build",
      sort_order: 0,
      created_at: 0,
    } satisfies ProjectHook;
    expect(isHookTargetAvailable(hook, options)).toBe(true);
    expect(isHookTargetAvailable({ ...hook, target_key: ".\nremoved" }, options)).toBe(false);
    expect(
      isHookTargetAvailable({ ...hook, kind: "customCommand", target_key: "99" }, options),
    ).toBe(false);
  });
});
