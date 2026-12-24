import { describe, expect, it } from "vitest";
import type { ComposeFile, CustomCommand, PackageScriptsGroup } from "@/types";
import { buildCommandSourceSections, filterCommandSourceSections } from "./command-source-tree";

const labels = {
  custom: "自定义命令",
  package: "NPM Scripts",
  compose: "Docker",
  java: "Java",
  rootDir: "根目录",
};

function custom(id: number, name: string): CustomCommand {
  return {
    id,
    project_id: 1,
    name,
    command: `run ${name}`,
    description: "",
    icon: "",
    sort_order: id,
  };
}

describe("command-source-tree", () => {
  it("builds the shared section/group tree and honors Hook section selection", () => {
    const customCommands = [custom(1, "dev")],
      packageGroups: PackageScriptsGroup[] = [
        { dir: ".", package_name: "root", scripts: [{ name: "build", command: "vite build" }] },
        {
          dir: "packages/web",
          package_name: "web",
          scripts: [{ name: "test", command: "vitest" }],
        },
      ],
      composeFiles: ComposeFile[] = [
        { path: "compose.yml", file_name: "compose.yml", services: [{ name: "api", ports: [] }] },
      ],
      javaBuilds = [
        {
          dir: ".",
          tool: "maven" as const,
          run_dir: ".",
          run_command: "./mvnw spring-boot:run",
          more_actions: [],
        },
      ];

    const all = buildCommandSourceSections({
      customCommands,
      packageGroups,
      composeFiles,
      javaBuilds,
      hiddenItems: [{ kind: "packageScript", targetKey: "packages/web\nother" }],
      labels,
    });
    const hiddenOne = buildCommandSourceSections({
      customCommands,
      packageGroups,
      labels,
      hiddenItems: [{ kind: "packageScript", targetKey: "packages/web\ntest" }],
    });
    expect(hiddenOne[1]).toMatchObject({ count: 1 });
    expect(hiddenOne[1]?.groups[0]).toMatchObject({ title: undefined, collapsible: false });
    expect(all.map((section) => section.key)).toEqual(["custom", "package", "compose", "java"]);
    expect(all[1]).toMatchObject({ count: 2 });
    expect(all[1]?.groups[0]).toMatchObject({ title: "根目录", collapsible: true });
    // compose 文件 7 个动作 + 1 个服务 6 个动作(服务级不含 down)
    expect(all[2]).toMatchObject({ count: 13 });
    // 文件级一组(7 个动作)+ 服务 api 一组(6 个动作,不含 down)
    expect(all[2]?.groups).toHaveLength(2);
    const composeRows = all[2]?.groups.flatMap((group) => group.rows) ?? [];
    expect(composeRows).toHaveLength(13);
    expect(composeRows[0]).toMatchObject({
      kind: "composeAction",
      label: "up",
      command: 'docker compose -f "compose.yml" up -d',
      targetKey: "compose.yml\nup",
    });
    expect(composeRows[1]?.command).toBe('docker compose -f "compose.yml" up -d --build');
    expect(composeRows.some((row) => row.command.includes("down"))).toBe(true);
    expect(composeRows.some((row) => row.command.endsWith("api"))).toBe(true);

    const hookOnly = buildCommandSourceSections({
      customCommands,
      packageGroups,
      labels,
      includeSections: ["custom", "package"],
    });
    expect(hookOnly.map((section) => section.key)).toEqual(["custom", "package"]);
    // Hook 页现在也能拿到 Compose / Java 的动作级条目
    const hookAll = buildCommandSourceSections({
      customCommands: [],
      packageGroups: [],
      composeFiles,
      javaBuilds: [
        {
          dir: ".",
          tool: "maven",
          run_dir: ".",
          run_command: "mvn spring-boot:run",
          more_actions: [{ key: "java.package", command: "mvn package -DskipTests" }],
        },
      ],
      labels,
      includeSections: ["custom", "package", "compose", "java"],
    });
    expect(hookAll.map((section) => section.key)).toEqual(["compose", "java"]);
    expect(hookAll[1]?.groups[0]?.rows.map((row) => row.command)).toEqual([
      "mvn spring-boot:run",
      "mvn package -DskipTests",
    ]);
  });

  it("filters rows and groups by keyword and recomputes visible counts", () => {
    const sections = buildCommandSourceSections({
      customCommands: [custom(1, "dev"), custom(2, "lint")],
      packageGroups: [
        { dir: ".", package_name: "root", scripts: [{ name: "build", command: "vite build" }] },
      ],
      labels,
    });
    const filtered = filterCommandSourceSections(sections, "npm run build");
    expect(filtered).toHaveLength(1);
    expect(filtered[0]?.key).toBe("package");
    expect(filtered[0]?.count).toBe(1);
  });
});
