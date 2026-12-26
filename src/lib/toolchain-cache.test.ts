import { describe, expect, it, vi } from "vitest";
import type { ToolchainStatus } from "@/types";
import {
  TOOLCHAIN_STATUS_CACHE_KEY,
  createToolchainStatusCache,
  initialToolchainItems,
  toolchainCatalog,
  type StorageLike,
} from "./toolchain-cache";

function tool(id: string, kind: ToolchainStatus["kind"], found = true): ToolchainStatus {
  return {
    id,
    kind,
    found,
    version: found ? "1.2.3" : null,
    path: found ? `/usr/bin/${id}` : null,
    source: null,
    versions: [],
    account: null,
    hint: null,
    caps: {
      can_install: !found,
      can_update: found,
      can_uninstall: found,
      can_switch: false,
      can_list_remote: false,
    },
  };
}

function memoryStorage(initial?: string): StorageLike & { value: string | null } {
  return {
    value: initial ?? null,
    getItem(key) {
      return key === TOOLCHAIN_STATUS_CACHE_KEY ? this.value : null;
    },
    setItem(key, value) {
      if (key === TOOLCHAIN_STATUS_CACHE_KEY) {
        this.value = value;
      }
    },
  };
}

describe("toolchainCatalog / initialToolchainItems", () => {
  it("无缓存时按平台目录展示全部支持工具并标为待检测占位", () => {
    const nonMac = initialToolchainItems(null, false),
      mac = initialToolchainItems(null, true);

    expect(nonMac.items).toHaveLength(14);
    expect(nonMac.items.some((item) => item.kind === "apple")).toBe(false);
    expect(nonMac.placeholderIds.size).toBe(14);
    expect(nonMac.items.every((item) => !item.found && !item.caps.can_install)).toBe(true);

    expect(mac.items).toHaveLength(16);
    expect(mac.items[mac.items.length - 2]?.id).toBe("xcode");
    expect(mac.items[mac.items.length - 1]?.id).toBe("brew");
    expect(toolchainCatalog(true)).toHaveLength(16);
  });

  it("缓存命中行直接展示原状态，只为缓存后新增的工具补占位", () => {
    const cached = [tool("git", "git"), tool("rustup", "rust")],
      initial = initialToolchainItems(cached, false);

    expect(initial.placeholderIds.has("git")).toBe(false);
    expect(initial.placeholderIds.has("rustup")).toBe(false);
    expect(initial.placeholderIds.has("cargo")).toBe(true);
    expect(initial.items.find((item) => item.id === "git")?.version).toBe("1.2.3");
    // 目录顺序:rust 组在 git 组前
    expect(initial.items.findIndex((item) => item.id === "rustup")).toBeLessThan(
      initial.items.findIndex((item) => item.id === "git"),
    );
  });
});

describe("createToolchainStatusCache", () => {
  it("成功结果持久化到 localStorage，新实例可直接读取", () => {
    const storage = memoryStorage(),
      writer = createToolchainStatusCache(storage);
    writer.save(false, [tool("node", "node"), tool("xcode", "apple")]);

    const reader = createToolchainStatusCache(storage),
      loaded = reader.load(false);
    expect(loaded?.map((item) => item.id)).toEqual(["node"]);
    expect(loaded?.[0]?.caps).toEqual(
      expect.objectContaining({ can_update: true, can_uninstall: true }),
    );
  });

  it("拒绝损坏 JSON、字段缺失或跨平台缓存", () => {
    const corrupt = createToolchainStatusCache(memoryStorage("{broken"));
    expect(corrupt.load(false)).toBeNull();

    const storage = memoryStorage();
    createToolchainStatusCache(storage).save(false, [tool("node", "node")]);
    const macReader = createToolchainStatusCache(storage);
    expect(macReader.load(true)).toBeNull();

    storage.value = JSON.stringify({ version: 1, macOS: false, items: [{ id: "node" }] });
    expect(createToolchainStatusCache(storage).load(false)).toBeNull();
  });

  it("localStorage 读写抛错时回退内存缓存，本次会话内仍可用", () => {
    const storage: StorageLike = {
        getItem: vi.fn(() => {
          throw new Error("denied");
        }),
        setItem: vi.fn(() => {
          throw new Error("denied");
        }),
      },
      cache = createToolchainStatusCache(storage);

    cache.save(false, [tool("go", "go")]);
    expect(cache.load(false)?.map((item) => item.id)).toEqual(["go"]);
  });
});
