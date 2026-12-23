import { FileCode, Folder } from "@lucide/vue";
import type { Component } from "vue";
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
  /** 分组自身可标记的命令（Compose 文件整体）。 */
  row?: CommandSourceRow;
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
    const composeFiles = allComposeFiles.filter((file) => !hidden("composeFile", file.path)),
      composeGroups: CommandSourceGroup[] = composeFiles.map((file) => {
        const base = `docker compose -f "${file.path}"`;
        return {
          key: `compose:${file.path}`,
          title: file.path,
          collapsible: composeFiles.length > 1,
          icon: FileCode,
          row: {
            id: `composeFile:${file.path}`,
            kind: "composeFile",
            targetKey: file.path,
            label: file.path,
            command: base,
          },
          rows: file.services.map((service): CommandSourceRow => ({
            id: `composeService:${file.path}\n${service.name}`,
            kind: "composeService",
            targetKey: `${file.path}\n${service.name}`,
            label: service.name,
            command: base,
          })),
        };
      });
    if (composeGroups.length) {
      sections.push({
        key: "compose",
        title: labels.compose,
        groups: composeGroups,
        count: composeGroups.reduce((sum, group) => sum + group.rows.length + 1, 0),
      });
    }
  }

  if (included.has("java")) {
    const java: CommandSourceRow[] = javaBuilds
      .filter((group) => !hidden("javaBuild", `${group.dir}\n${group.tool}`))
      .map((group) => ({
        id: `javaBuild:${group.dir}\n${group.tool}`,
        kind: "javaBuild",
        targetKey: `${group.dir}\n${group.tool}`,
        label: group.dir === "." ? "Spring Boot" : `Spring Boot (${group.dir})`,
        command: group.run_command,
        cwd: group.run_dir === "." ? undefined : group.run_dir,
        hint: group.tool,
      }));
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
