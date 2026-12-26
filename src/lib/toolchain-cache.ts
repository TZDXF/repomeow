/**
 * 「开发环境 → 工具链」检测结果缓存与首扫占位目录。
 *
 * 后端 `detect_toolchains` 要探测进程 PATH、`--version`、版本列表与登录状态，
 * 切回设置分类时不能等它跑完才渲染。这里把上次成功的结果写入 localStorage
 *（内存副本兜底 localStorage 不可用的情况），进入面板立即展示缓存并后台重扫；
 * 从未扫描过时先按目录展示支持的工具，操作入口在检测结束前保持禁用。
 */
import type { ToolchainKind, ToolchainStatus } from "@/types";

export const TOOLCHAIN_STATUS_CACHE_KEY = "repomeow:toolchain-status-cache";

const CACHE_VERSION = 1,
  TOOLCHAIN_KINDS: readonly ToolchainKind[] = [
    "rust",
    "python",
    "node",
    "dotnet",
    "go",
    "git",
    "powershell",
    "apple",
  ],
  TOOLCHAIN_HINTS = new Set([
    "xcode_full",
    "command_line_tools_only",
    "xcode_missing",
    "xcode_developer_dir_stale",
  ]);

/** 与后端 `commands/toolchain/detect.rs` 的 `TOOLS` 顺序保持一致。 */
const TOOLCHAIN_CATALOG: readonly { id: string; kind: ToolchainKind }[] = [
  { id: "pwsh", kind: "powershell" },
  { id: "rustup", kind: "rust" },
  { id: "rustc", kind: "rust" },
  { id: "cargo", kind: "rust" },
  { id: "uv", kind: "python" },
  { id: "node", kind: "node" },
  { id: "nvm", kind: "node" },
  { id: "fnm", kind: "node" },
  { id: "vp", kind: "node" },
  { id: "go", kind: "go" },
  { id: "dotnet", kind: "dotnet" },
  { id: "git", kind: "git" },
  { id: "gh", kind: "git" },
  { id: "glab", kind: "git" },
  { id: "xcode", kind: "apple" },
  { id: "brew", kind: "apple" },
];

interface CachedToolchainPayload {
  version: number;
  macOS: boolean;
  items: ToolchainStatus[];
}

export interface StorageLike {
  getItem: (key: string) => string | null;
  setItem: (key: string, value: string) => void;
}

export interface InitialToolchainItems {
  items: ToolchainStatus[];
  /** 尚未拿到真实检测结果的占位行 id；用于显示「检测中 / 待检测」而非误报「未检测到」。 */
  placeholderIds: Set<string>;
}

/** 后端只在 macOS 保留 Xcode / Homebrew；macOS 未装的 dotnet / pwsh 在扫描完成后由后端剔除。 */
export function toolchainCatalog(macOS: boolean): readonly { id: string; kind: ToolchainKind }[] {
  return macOS ? TOOLCHAIN_CATALOG : TOOLCHAIN_CATALOG.filter((entry) => entry.kind !== "apple");
}

function placeholderStatus(entry: { id: string; kind: ToolchainKind }): ToolchainStatus {
  return {
    id: entry.id,
    kind: entry.kind,
    found: false,
    version: null,
    path: null,
    source: null,
    versions: [],
    account: null,
    hint: null,
    caps: {
      can_install: false,
      can_update: false,
      can_uninstall: false,
      can_switch: false,
      can_list_remote: false,
    },
  };
}

/**
 * 用缓存即时还原行列表，并用目录补齐缓存后新增的工具。
 * 返回的 `placeholderIds` 标出仍无真实检测结果的行，其余行展示缓存状态。
 */
export function initialToolchainItems(
  cached: readonly ToolchainStatus[] | null,
  macOS: boolean,
): InitialToolchainItems {
  const catalog = toolchainCatalog(macOS),
    byId = new Map((cached ?? []).map((tool) => [tool.id, tool])),
    items: ToolchainStatus[] = [],
    placeholderIds = new Set<string>();

  for (const entry of catalog) {
    const hit = byId.get(entry.id);
    if (hit) {
      items.push(hit);
      byId.delete(entry.id);
    } else {
      items.push(placeholderStatus(entry));
      placeholderIds.add(entry.id);
    }
  }
  // 兼容将来后端新增的 id：即使前端目录尚未补齐，也不丢缓存行。
  for (const tool of byId.values()) {
    if (macOS || tool.kind !== "apple") {
      items.push(tool);
    }
  }
  return { items, placeholderIds };
}

function isNullableString(value: unknown): value is string | null {
  return value === null || typeof value === "string";
}

function isToolchainStatus(value: unknown): value is ToolchainStatus {
  if (!value || typeof value !== "object") {
    return false;
  }
  const item = value as Partial<ToolchainStatus>,
    caps = item.caps as Partial<ToolchainStatus["caps"]> | undefined;
  return (
    typeof item.id === "string" &&
    typeof item.kind === "string" &&
    TOOLCHAIN_KINDS.includes(item.kind as ToolchainKind) &&
    typeof item.found === "boolean" &&
    isNullableString(item.version) &&
    isNullableString(item.path) &&
    isNullableString(item.source) &&
    Array.isArray(item.versions) &&
    item.versions.every(
      (version) =>
        !!version &&
        typeof version === "object" &&
        typeof version.name === "string" &&
        typeof version.current === "boolean",
    ) &&
    isNullableString(item.account) &&
    (item.hint == null || (typeof item.hint === "string" && TOOLCHAIN_HINTS.has(item.hint))) &&
    !!caps &&
    typeof caps.can_install === "boolean" &&
    typeof caps.can_update === "boolean" &&
    typeof caps.can_uninstall === "boolean" &&
    typeof caps.can_switch === "boolean" &&
    typeof caps.can_list_remote === "boolean"
  );
}

function resolveStorage(storage?: StorageLike | null): StorageLike | null {
  if (storage !== undefined) {
    return storage;
  }
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

/** 每次实例化都有独立内存兜底，便于测试隔离。 */
export function createToolchainStatusCache(storage?: StorageLike | null) {
  let memory: CachedToolchainPayload | null = null;

  function parsePayload(raw: string | null): CachedToolchainPayload | null {
    if (!raw) {
      return null;
    }
    try {
      const parsed: unknown = JSON.parse(raw);
      if (!parsed || typeof parsed !== "object") {
        return null;
      }
      const payload = parsed as Partial<CachedToolchainPayload>;
      return payload.version === CACHE_VERSION &&
        typeof payload.macOS === "boolean" &&
        Array.isArray(payload.items) &&
        payload.items.every(isToolchainStatus)
        ? (payload as CachedToolchainPayload)
        : null;
    } catch {
      return null;
    }
  }

  return {
    load(macOS: boolean): ToolchainStatus[] | null {
      let stored: CachedToolchainPayload | null = null;
      try {
        stored = parsePayload(resolveStorage(storage)?.getItem(TOOLCHAIN_STATUS_CACHE_KEY) ?? null);
      } catch {
        stored = null;
      }
      const payload = memory ?? stored;
      if (!payload || payload.macOS !== macOS) {
        return null;
      }
      return payload.items
        .filter((tool) => macOS || tool.kind !== "apple")
        .map((tool) => ({ ...tool, caps: { ...tool.caps }, versions: [...tool.versions] }));
    },

    save(macOS: boolean, items: readonly ToolchainStatus[]): void {
      const payload: CachedToolchainPayload = {
        version: CACHE_VERSION,
        macOS,
        items: items.map((tool) => ({
          ...tool,
          caps: { ...tool.caps },
          versions: tool.versions.map((version) => ({ ...version })),
        })),
      };
      memory = payload;
      try {
        resolveStorage(storage)?.setItem(TOOLCHAIN_STATUS_CACHE_KEY, JSON.stringify(payload));
      } catch {
        // localStorage 不可用时保留模块内存缓存，本次会话内仍即时展示。
      }
    },
  };
}
