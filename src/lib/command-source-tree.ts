import { FileCode, Folder } from "@lucide/vue";
import type { Component } from "vue";
import {
  COMPOSE_FILE_ACTIONS,
  COMPOSE_SERVICE_ACTIONS,
  type ComposeActionKey,
} from "./compose-actions";
import { packageScriptCommand } from "./package-manager";
import type {
  ComposeFile,
  CustomCommand,
  HiddenItem,
  HiddenKind,
  JavaBuildGroup,
  PackageScriptsGroup,
  PinKind,
} from "@/types";

export type CommandSourceSectionKey = "custom" | "package" | "compose" | "java";

/** 与常用命令标记一致的命令树节点数据。 */
export interface CommandSourceRow {
  id: string;
  kind: PinKind;
  targetKey: string;
  label: string;
  command: string;
  cwd?: string;
  hint?: string;
}

export interface CommandSourceGroup {
  key: string;
  title?: string;
  collapsible?: boolean;
  icon?: Component;
  rows: CommandSourceRow[];
}

export interface CommandSourceSection {
  key: CommandSourceSectionKey;
  title: string;
  groups: CommandSourceGroup[];
  count: number;
}

export interface CommandSourceLabels {
  custom: string;
  package: string;
  compose: string;
  java: string;
  rootDir: string;
  /** Compose 动作显示名(up/buildUp/build/restart/pull/stop/down),缺省回退动作 key。 */
  composeActions?: Partial<Record<ComposeActionKey, string>>;
  /** Java 生命周期动作显示名(i18n key 如 java.clean)。 */
  javaActions?: Record<string, string>;
}

export interface BuildCommandSourceOptions {
  customCommands: CustomCommand[];
  packageGroups: PackageScriptsGroup[];
  composeFiles?: ComposeFile[];
  javaBuilds?: JavaBuildGroup[];
  hiddenItems?: HiddenItem[];
  labels: CommandSourceLabels;
  /** 默认包含全部来源；Hook 右栏只传 custom / package。 */
  includeSections?: readonly CommandSourceSectionKey[];
}

/**
 * 构建「执行 → 增加命令」与 Hook 命令库共用的来源分组树。
 * 包脚本按 package.json 目录分层、Compose 按文件分层，并沿用执行页的隐藏项规则。
 */
export function buildCommandSourceSections(
  options: BuildCommandSourceOptions,
): CommandSourceSection[] {
  const {
      customCommands,
      packageGroups,
      composeFiles: allComposeFiles = [],
      javaBuilds = [],
      hiddenItems = [],
      labels,
      includeSections = ["custom", "package", "compose", "java"],
    } = options,
    included = new Set<CommandSourceSectionKey>(includeSections),
    hiddenKeys = new Set(hiddenItems.map((item) => `${item.kind}\n${item.targetKey}`)),
    hidden = (kind: HiddenKind, key: string) => hiddenKeys.has(`${kind}\n${key}`),
    sections: CommandSourceSection[] = [];

  if (included.has("custom")) {
    const custom: CommandSourceRow[] = customCommands.map((command) => ({
      id: `customCommand:${command.id}`,
      kind: "customCommand",
      targetKey: String(command.id),
      label: command.name,
      command: command.command,
    }));
    if (custom.length) {
      sections.push({
        key: "custom",
        title: labels.custom,
        groups: [{ key: "custom", rows: custom }],
        count: custom.length,
      });
    }
  }

  if (included.has("package")) {
    const scriptGroups = packageGroups
      .flatMap((group) =>
        hidden("packageFile", group.dir)
          ? []
          : [
              {
                dir: group.dir,
                rows: group.scripts
                  .filter((script) => !hidden("packageScript", `${group.dir}\n${script.name}`))
                  .map((script): CommandSourceRow => ({
                    id: `packageScript:${group.dir}\n${script.name}`,
                    kind: "packageScript",
                    targetKey: `${group.dir}\n${script.name}`,
                    label: script.name,
                    command: packageScriptCommand(group, script),
                    cwd: group.dir === "." ? undefined : group.dir,
                  })),
              },
            ],
      )
      .filter((group) => group.rows.length > 0);
    if (scriptGroups.length) {
      const multi = scriptGroups.length > 1;
      sections.push({
        key: "package",
        title: labels.package,
        groups: scriptGroups.map(({ dir, rows }) => {
          let title: string | undefined;
          if (multi) {
            title = dir === "." ? labels.rootDir : dir;
          }
          return { key: `package:${dir}`, title, collapsible: multi, icon: Folder, rows };
        }),
        count: scriptGroups.reduce((sum, group) => sum + group.rows.length, 0),
      });
    }
  }

  if (included.has("compose")) {
    // 每个 compose 文件一组:直接列出文件级与服务级的常用动作(构建并启动/构建/重启/拉取/
    // 停止/移除等),每条都是完整可执行命令,命令库无需再进卡片菜单。
    // 文件级与服务级用分组区分:发现多个 compose 文件时分组可折叠,单独一个文件直接平铺。
    const composeFiles = allComposeFiles.filter((file) => !hidden("composeFile", file.path)),
      composeGroups: CommandSourceGroup[] = composeFiles.flatMap((file) => {
        const base = `docker compose -f "${file.path}"`,
          multi = composeFiles.length > 1,
          groups: CommandSourceGroup[] = [
            {
              key: `compose:${file.path}:file`,
              title: multi ? `${file.path} · ${labels.compose}` : undefined,
              collapsible: multi,
              icon: FileCode,
              rows: COMPOSE_FILE_ACTIONS.map((action) => ({
                id: `composeFile:${file.path}\n${action.key}`,
                kind: "composeAction" as const,
                targetKey: `${file.path}\n${action.key}`,
                label: labels.composeActions?.[action.key] ?? action.key,
                command: `${base} ${action.suffix}`,
              })),
            },
          ];
        for (const service of file.services) {
          groups.push({
            key: `compose:${file.path}:${service.name}`,
            title: multi ? `${file.path} · ${service.name}` : service.name,
            collapsible: multi,
            icon: FileCode,
            rows: COMPOSE_SERVICE_ACTIONS.map((action) => ({
              id: `composeService:${file.path}\n${service.name}\n${action.key}`,
              kind: "composeAction" as const,
              targetKey: `${file.path}\n${service.name}\n${action.key}`,
              label: labels.composeActions?.[action.key] ?? action.key,
              command: `${base} ${action.suffix} ${service.name}`,
            })),
          });
        }
        return groups;
      });
    if (composeGroups.length) {
      sections.push({
        key: "compose",
        title: labels.compose,
        groups: composeGroups,
        count: composeGroups.reduce((sum, group) => sum + group.rows.length, 0),
      });
    }
  }

  if (included.has("java")) {
    // 每个 Spring Boot 构建分组列出运行命令 + more_actions(clean/package/install/test 等),
    // 不再把这些常用操作藏在卡片下拉菜单里。
    const java: CommandSourceRow[] = javaBuilds
      .filter((group) => !hidden("javaBuild", `${group.dir}\n${group.tool}`))
      .flatMap((group) => {
        const key = `${group.dir}\n${group.tool}`,
          baseLabel = group.dir === "." ? "Spring Boot" : `Spring Boot (${group.dir})`,
          cwd = group.run_dir === "." ? undefined : group.run_dir,
          rows: CommandSourceRow[] = [
            {
              id: `javaBuild:${key}`,
              kind: "javaBuild",
              targetKey: key,
              label: baseLabel,
              command: group.run_command,
              cwd,
              hint: group.tool,
            },
          ];
        for (const action of group.more_actions) {
          rows.push({
            // 同一构建分组用不同 targetKey 区分动作:附加 "@<key>",避免与运行命令冲突。
            id: `javaBuild:${key}\n${action.key}`,
            kind: "javaBuild",
            targetKey: `${key}\n${action.key}`,
            label: `${baseLabel} · ${labels.javaActions?.[action.key] ?? action.key}`,
            command: action.command,
            cwd,
            hint: group.tool,
          });
        }
        return rows;
      });
    if (java.length) {
      sections.push({
        key: "java",
        title: labels.java,
        groups: [{ key: "java", rows: java }],
        count: java.length,
      });
    }
  }

  return sections;
}

/** 搜索过滤命令树；搜索时保留命中的分组层级并重新计算可见条数。 */
export function filterCommandSourceSections(
  sections: CommandSourceSection[],
  query: string,
): CommandSourceSection[] {
  const keyword = query.trim().toLowerCase();
  if (!keyword) {
    return sections;
  }
  return sections
    .map((section) => {
      const groups = section.groups
        .map((group) => {
          const groupMatches = group.title?.toLowerCase().includes(keyword) ?? false;
          const rows = groupMatches
            ? group.rows
            : group.rows.filter(
                (row) =>
                  row.label.toLowerCase().includes(keyword) ||
                  row.command.toLowerCase().includes(keyword),
              );
          return { ...group, rows };
        })
        .filter((group) => group.rows.length > 0);
      return {
        ...section,
        groups,
        count: groups.reduce((sum, group) => sum + group.rows.length, 0),
      };
    })
    .filter((section) => section.groups.length > 0);
}
