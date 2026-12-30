import {
  type ProjectAiTarget,
  type ProjectResourceKind,
  type ResourceChoice,
  type ResourceDeployment,
  type UnmanagedItem,
} from "./project-ai-resources";

/**
 * 项目 AI 资源统一行视图模型:按「规范化名称 + 类别」把库资源、本地来源(local:)与
 * 未托管检测项合并成一行,行内不再区分「本地直管 / 库 / 未导入」来源标签。
 */
export interface UnifiedResourceRow {
  /** 稳定行 key:`${kind}:${规范化名称}`。 */
  key: string;
  kind: ProjectResourceKind;
  name: string;
  description: string;
  /** 合并进本行的已列出资源(库资源与 local: 本地来源资源)。 */
  resources: ResourceChoice[];
  localResources: ResourceChoice[];
  libraryResources: ResourceChoice[];
  /** 合并进本行的未托管扫描项(通常 0 或 1 个,同名 MCP 不同配置文件时可能多个)。 */
  unmanagedItems: UnmanagedItem[];
  /** 全部合并资源 ID 对应的部署记录。 */
  records: ResourceDeployment[];
  /** 分组 ID 并集(仅 skills 分组筛选使用)。 */
  groupIds: string[];
  /** 市场来源(owner/repo),取首个非空。 */
  source?: string;
  /** 代表资源(优先库资源,用于兜底分组/名称展示)。 */
  primary: ResourceChoice;
  /** 全部本地/未托管来源位置(供 tooltip 排查)。 */
  sourcePaths: string[];
}

/** 名称规范化:去掉首尾空白后精确匹配(保留大小写,与既有同名技能合并惯例一致)。 */
export function normalizeResourceRowName(name: string): string {
  return name.trim() || name;
}

function isLocalResource(resource: ResourceChoice): boolean {
  return resource.id.startsWith("local:") || !!resource.localSource;
}

/** 本地来源资源的部署参数解析(source + mcp name)。 */
export function localSourceTargetOf(
  resource: ResourceChoice,
  records: ResourceDeployment[],
  kind: ProjectResourceKind,
): { source: string; name?: string } | null {
  const rest = resource.id.startsWith(`local:${kind}:`)
    ? resource.id.slice(`local:${kind}:`.length)
    : "";
  if (kind === "skills") {
    if (resource.localSource?.sourcePath) {
      return { source: resource.localSource.sourcePath };
    }
    return rest ? { source: rest } : null;
  }
  if (resource.localSource) {
    return { source: resource.localSource.sourcePath, name: resource.localSource.name };
  }
  const record = records.find((r) => r.resourceId === resource.id) ?? records[0];
  if (record) {
    return { source: record.path, name: record.name };
  }
  const hash = rest.lastIndexOf("#");
  return hash > 0 ? { source: rest.slice(0, hash), name: rest.slice(hash + 1) } : null;
}

function uniqueStrings(values: Iterable<string>): string[] {
  return [...new Set(values)];
}

/** 未托管行的归属 Agent 集合:skills 每个目录前缀各算一个;mcp 为配置文件所属目标。 */
export function unmanagedOwners(
  item: UnmanagedItem,
  targets: ProjectAiTarget[],
  kind: ProjectResourceKind,
): string[] {
  if (kind === "skills") {
    return item.sources
      .map((dir) => targets.find((a) => a.skillPath && dir.startsWith(`${a.skillPath}/`))?.id)
      .filter((id): id is string => !!id);
  }
  const owner = targets.find((a) => !!a.mcpPath && a.mcpPath === item.source);
  return owner ? [owner.id] : [];
}

/** 该 Agent 名下的未托管实例来源(skills 为目录,mcp 为配置文件路径);非归属返回空。 */
export function unmanagedOwnerSource(
  item: UnmanagedItem,
  agentId: string,
  targets: ProjectAiTarget[],
  kind: ProjectResourceKind,
): string {
  const target = targets.find((a) => a.id === agentId);
  if (!target) {
    return "";
  }
  if (kind === "skills") {
    return (
      item.sources.find((dir) => target.skillPath && dir.startsWith(`${target.skillPath}/`)) ?? ""
    );
  }
  return target.mcpPath === item.source ? item.source : "";
}

/**
 * 合并同名条目为统一行:同 kind 内按 trim 后精确同名合并(不同大小写、不同 kind 不合并)。
 * 描述优先级:已在项目有部署的本地来源 > 库资源 > 其他本地来源 > 未托管扫描描述,均取首个非空,
 * 避免空描述覆盖有效描述。
 */
export function mergeResourceRows(
  kind: ProjectResourceKind,
  listed: ResourceChoice[],
  unmanaged: UnmanagedItem[],
  deployments: ResourceDeployment[],
): UnifiedResourceRow[] {
  const byName = new Map<
    string,
    { resources: ResourceChoice[]; unmanagedItems: UnmanagedItem[] }
  >();
  const bucket = (name: string) => {
    const key = normalizeResourceRowName(name);
    let entry = byName.get(key);
    if (!entry) {
      entry = { resources: [], unmanagedItems: [] };
      byName.set(key, entry);
    }
    return entry;
  };
  for (const resource of listed) {
    if (normalizeResourceRowName(resource.name)) {
      bucket(resource.name).resources.push(resource);
    }
  }
  for (const item of unmanaged) {
    bucket(item.name).unmanagedItems.push(item);
  }
  return [...byName.entries()].map(([name, entry]) => {
    const { resources, unmanagedItems } = entry,
      localResources = resources.filter(isLocalResource),
      libraryResources = resources.filter((r) => !isLocalResource(r)),
      ids = new Set(resources.map((r) => r.id)),
      records = deployments.filter((d) => d.kind === kind && ids.has(d.resourceId)),
      deployedLocal = localResources.filter((r) => records.some((d) => d.resourceId === r.id)),
      description =
        [
          ...deployedLocal,
          ...libraryResources,
          ...localResources.filter((r) => !deployedLocal.includes(r)),
        ].find((r) => r.description.trim())?.description ||
        unmanagedItems.find((u) => u.description.trim())?.description ||
        "",
      unmanagedSources = uniqueStrings(unmanagedItems.flatMap((u) => u.sources)),
      sourcePaths = uniqueStrings(
        [
          ...localResources.map(
            (r) => r.localSource?.sourcePath ?? localSourceTargetOf(r, records, kind)?.source ?? "",
          ),
          ...unmanagedSources,
        ].filter(Boolean),
      ),
      primary = libraryResources[0] ??
        localResources[0] ??
        resources[0] ?? {
          id: unmanagedItems[0]?.key ?? `${kind}:${name}`,
          name,
          description,
          groupIds: [],
          supportedAgents: [],
        },
      groupIds = uniqueStrings(resources.flatMap((r) => r.groupIds)),
      source = resources.find((r) => r.source)?.source;
    return {
      key: `${kind}:${name}`,
      kind,
      name: resources[0] ? normalizeResourceRowName(resources[0].name) : name,
      description: description || resources.find((r) => r.description)?.description || "",
      resources,
      localResources,
      libraryResources,
      unmanagedItems,
      records,
      groupIds,
      source,
      primary,
      sourcePaths,
    };
  });
}

export function recordsForResource(
  row: UnifiedResourceRow,
  resourceId: string,
): ResourceDeployment[] {
  return row.records.filter((d) => d.resourceId === resourceId);
}

export function agentRecordsOf(row: UnifiedResourceRow, agentId: string): ResourceDeployment[] {
  return row.records.filter((d) => d.agentId === agentId);
}

/** Agent 图标是否点亮:该 Agent 下有部署记录,或本地未托管实例直接位于该 Agent 的技能/配置目录。 */
export function isRowAgentActive(
  row: UnifiedResourceRow,
  agentId: string,
  targets: ProjectAiTarget[],
  kind: ProjectResourceKind = row.kind,
): boolean {
  if (agentRecordsOf(row, agentId).length) {
    return true;
  }
  return row.unmanagedItems.some((item) => unmanagedOwners(item, targets, kind).includes(agentId));
}

/** 行 Agent 芯片是否可点击:已激活的始终允许解除;未激活需目标支持 MCP(有 mcpPath)且至少一个来源支持该 Agent。 */
export function rowAgentSelectable(
  row: UnifiedResourceRow,
  agent: ProjectAiTarget,
  targets: ProjectAiTarget[],
): boolean {
  if (isRowAgentActive(row, agent.id, targets, row.kind)) {
    return true;
  }
  if (row.kind === "mcp" && !agent.mcpPath) {
    return false;
  }
  if (!row.resources.length) {
    return true;
  }
  return row.resources.some((r) => r.supportedAgents.includes(agent.id));
}

export type AgentAssignStep =
  | { type: "library"; resourceId: string; agentIds: string[] }
  | { type: "local"; source: string; name?: string; agentIds: string[] };

/**
 * 点击 Agent 图标的纯路由计划(只产出目标集合差量,执行层按序调用既有 Tauri 命令):
 * - 取消部署:仅把该 Agent 从「在该 Agent 下有部署记录」的来源集合中剔除;两来源同时在该 Agent 下时
 *   两个来源都会剔除它,其它 Agent 的来源与集合原样保留;纯未托管归属则走本地来源部署集合。
 * - 新增部署:优先选支持该 Agent 的库资源(该资源既有 Agent ∪ 目标),否则选本地来源(走本地部署接口),
 *   纯未托管条目以主来源目录/配置文件走本地来源接口。绝不触碰其它来源资源,其它 Agent 的 MCP 配置不被重写。
 */
export function planAgentToggle(
  row: UnifiedResourceRow,
  agent: ProjectAiTarget,
  targets: ProjectAiTarget[],
): AgentAssignStep[] {
  const kind = row.kind,
    active = isRowAgentActive(row, agent.id, targets, kind);
  if (active) {
    const steps: AgentAssignStep[] = [];
    for (const resource of row.resources) {
      const resourceRecords = recordsForResource(row, resource.id);
      if (!resourceRecords.some((d) => d.agentId === agent.id)) {
        continue;
      }
      const remaining = uniqueStrings(
        resourceRecords.filter((d) => d.agentId !== agent.id).map((d) => d.agentId),
      );
      if (isLocalResource(resource)) {
        const target = localSourceTargetOf(resource, resourceRecords, kind);
        steps.push(
          target
            ? {
                type: "local",
                source: target.source,
                name: kind === "mcp" ? target.name : undefined,
                agentIds: remaining,
              }
            : { type: "library", resourceId: resource.id, agentIds: remaining },
        );
      } else {
        steps.push({ type: "library", resourceId: resource.id, agentIds: remaining });
      }
    }
    if (steps.length) {
      return steps;
    }
    // 未托管实例归属 Agent(无部署记录):按未托管归属集合解除该 Agent,本地来源接口保留原文件。
    const owners = new Set<string>();
    for (const item of row.unmanagedItems) {
      for (const id of unmanagedOwners(item, targets, kind)) {
        owners.add(id);
      }
    }
    owners.delete(agent.id);
    const preferred =
      row.unmanagedItems.find((u) => unmanagedOwnerSource(u, agent.id, targets, kind)) ??
      row.unmanagedItems[0];
    if (!preferred) {
      return [];
    }
    const source = unmanagedOwnerSource(preferred, agent.id, targets, kind) || preferred.source;
    return [
      {
        type: "local",
        source,
        name: kind === "mcp" ? preferred.name : undefined,
        agentIds: [...owners],
      },
    ];
  }
  if (!rowAgentSelectable(row, agent, targets)) {
    return [];
  }
  const library = row.libraryResources.find((r) => r.supportedAgents.includes(agent.id));
  if (library) {
    const current = uniqueStrings(recordsForResource(row, library.id).map((d) => d.agentId));
    return [
      { type: "library", resourceId: library.id, agentIds: uniqueStrings([...current, agent.id]) },
    ];
  }
  const local =
    row.localResources.find((r) => r.supportedAgents.includes(agent.id)) ?? row.localResources[0];
  if (local) {
    const resourceRecords = recordsForResource(row, local.id),
      target = localSourceTargetOf(local, resourceRecords, kind);
    if (target) {
      const current = uniqueStrings(resourceRecords.map((d) => d.agentId));
      return [
        {
          type: "local",
          source: target.source,
          name: kind === "mcp" ? target.name : undefined,
          agentIds: uniqueStrings([...current, agent.id]),
        },
      ];
    }
  }
  const item = row.unmanagedItems[0];
  if (!item) {
    return [];
  }
  const owners = uniqueStrings(
    row.unmanagedItems.flatMap((u) => unmanagedOwners(u, targets, kind)),
  );
  return [
    {
      type: "local",
      source: item.source,
      name: kind === "mcp" ? item.name : undefined,
      agentIds: uniqueStrings([...owners, agent.id]),
    },
  ];
}

export type RowRemovalPlan =
  | { type: "detach"; resourceIds: string[] }
  | { type: "deleteUnmanaged"; items: { sources: string[]; name: string }[] };

/**
 * 垃圾桶安全计划:
 * - 只要合并行关联了任何已列出资源(库或 local:),一律只走项目移除接口(removeProjectResource):
 *   解除本项目部署、移出项目列表/本地来源登记并清理项目专属转存副本;绝不调用资源库删除接口,
 *   也不直接删除项目里的原始本地文件/多配置文件 MCP 条目。
 * - 纯未托管行(无资源 ID)才按现有未托管删除接口清理其本地目录/单个 MCP 配置项。
 */
export function planRowRemoval(row: UnifiedResourceRow): RowRemovalPlan {
  if (row.resources.length) {
    return { type: "detach", resourceIds: row.resources.map((r) => r.id) };
  }
  return {
    type: "deleteUnmanaged",
    items: row.unmanagedItems.map((u) => ({ sources: [...u.sources], name: u.name })),
  };
}

export type RowPreviewTarget =
  | { type: "localSkill"; dir: string }
  | { type: "library"; id: string }
  | { type: "file"; path: string }
  | null;

/** 预览目标:本地来源已生效时优先预览项目内实际本地目录,其次库资源,再回退未托管路径。 */
export function previewTargetOf(row: UnifiedResourceRow): RowPreviewTarget {
  if (row.kind === "skills") {
    const deployedLocal = row.localResources.find((r) => recordsForResource(row, r.id).length > 0);
    const local = deployedLocal ?? row.localResources[0];
    if (local) {
      const dir =
        local.localSource?.storedSkillDir ||
        local.localSource?.sourcePath ||
        localSourceTargetOf(local, row.records, "skills")?.source;
      if (dir) {
        return { type: "localSkill", dir };
      }
    }
    if (row.libraryResources[0]) {
      return { type: "library", id: row.libraryResources[0].id };
    }
    const dir = row.unmanagedItems[0]?.source;
    return dir ? { type: "localSkill", dir } : null;
  }
  const recordPath = row.records[0]?.path;
  if (recordPath) {
    return { type: "file", path: recordPath };
  }
  const path = row.unmanagedItems[0]?.path || row.localResources[0]?.localSource?.sourcePath;
  return path ? { type: "file", path } : null;
}
