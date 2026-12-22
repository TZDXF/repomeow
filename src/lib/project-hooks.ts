import type { CustomCommand, PackageScriptsGroup, ProjectHook, ProjectHookKind } from "@/types";
import { packageScriptCommand } from "./package-manager";

/** 支持的 Hook 阶段(顺序即界面展示顺序) */
export const HOOK_STAGES: readonly ProjectHook["stage"][] = ["code_update", "wiki_update"];

/** 一条可被 Hook 选择的项目已有命令 */
export interface HookCommandOption {
  kind: ProjectHookKind;
  /** packageScript = "<dir>\n<name>";customCommand = 命令 id */
  targetKey: string;
  label: string;
  command: string;
  /** package script 所在 package.json 的相对目录(仅 packageScript 有) */
  groupDir?: string;
}

const CHOICE_SEPARATOR = "\n";

/** NativeSelect 的 option value(第一段是 kind,其余为 target_key;target_key 自身可能含换行) */
export function encodeHookChoice(kind: ProjectHookKind, targetKey: string): string {
  return `${kind}${CHOICE_SEPARATOR}${targetKey}`;
}

export function decodeHookChoice(
  value: string,
): { kind: ProjectHookKind; targetKey: string } | null {
  const index = value.indexOf(CHOICE_SEPARATOR);
  if (index <= 0) {
    return null;
  }
  const kind = value.slice(0, index),
    targetKey = value.slice(index + CHOICE_SEPARATOR.length);
  if ((kind !== "packageScript" && kind !== "customCommand") || !targetKey) {
    return null;
  }
  return { kind, targetKey };
}

/** 与既有 pinned_commands / hidden_items 保持一致的 packageScript 标识 */
export function packageScriptTargetKey(dir: string, name: string): string {
  return `${dir}${CHOICE_SEPARATOR}${name}`;
}

export function hookOptionKey(kind: ProjectHookKind, targetKey: string): string {
  return encodeHookChoice(kind, targetKey);
}

/** 从项目已有命令(自定义命令 + package.json scripts)构建 Hook 可选项 */
export function buildHookCommandOptions(
  customCommands: CustomCommand[],
  groups: PackageScriptsGroup[],
): HookCommandOption[] {
  return [
    ...customCommands.map<HookCommandOption>((command) => ({
      kind: "customCommand",
      targetKey: String(command.id),
      label: command.name,
      command: command.command,
    })),
    ...groups.flatMap<HookCommandOption>((group) =>
      group.scripts.map((script) => ({
        kind: "packageScript",
        targetKey: packageScriptTargetKey(group.dir, script.name),
        label: script.name,
        command: packageScriptCommand(group, script),
        groupDir: group.dir,
      })),
    ),
  ];
}

/** Hook 引用的目标命令当前是否仍存在(用于提示已删除的 package script) */
export function isHookTargetAvailable(hook: ProjectHook, options: HookCommandOption[]): boolean {
  return options.some(
    (option) => option.kind === hook.kind && option.targetKey === hook.target_key,
  );
}
