import { describe, expect, it } from "vitest";
import {
  groupToolchains,
  toolchainBadge,
  toolchainUpdateBadge,
  updateVersions,
  TOOLCHAIN_KIND_ORDER,
} from "./toolchain";
import type { ToolchainHint, ToolchainKind, ToolchainStatus } from "@/types";

function tool(
  id: string,
  kind: ToolchainKind,
  found = true,
  version: string | null = found ? "1.0.0" : null,
  hint: ToolchainHint | null = null,
): ToolchainStatus {
  return {
    id,
    kind,
    found,
    version,
    hint,
    path: null,
    source: null,
    versions: [],
    account: null,
    caps: {
      can_install: false,
      can_update: false,
      can_uninstall: false,
      can_switch: false,
      can_list_remote: false,
    },
  };
}

// TZD-157:后端在 macOS 上剔除未安装的 .NET / PowerShell 7 后,前端不得残留空分组标题。
describe("groupToolchains", () => {
  it("按固定顺序分组并保留组内顺序", () => {
    const groups = groupToolchains([
      tool("gh", "git"),
      tool("node", "node"),
      tool("git", "git"),
      tool("cargo", "rust"),
      tool("go", "go"),
    ]);
    expect(groups.map((group) => group.kind)).toEqual(["rust", "node", "go", "git"]);
    // 组内顺序沿用后端 TOOLS 注册表返回顺序(这里 gh 在 git 之前)
    expect(groups[3].tools.map((item) => item.id)).toEqual(["gh", "git"]);
  });

  it("macOS 上缺少 .NET / PowerShell 项时不出现对应分组", () => {
    const macos = [tool("rustup", "rust"), tool("node", "node", false), tool("git", "git")];
    expect(groupToolchains(macos).map((group) => group.kind)).toEqual(["rust", "node", "git"]);
    // 已安装的 .NET 照常分出 dotnet 组
    const withDotnet = [...macos, tool("dotnet", "dotnet")];
    expect(groupToolchains(withDotnet).map((group) => group.kind)).toContain("dotnet");
  });

  it("空列表、只有一条工具、未知 kind 均不产生空组或裸分组", () => {
    expect(groupToolchains([])).toEqual([]);
    expect(groupToolchains([tool("pwsh", "powershell")]).map((group) => group.kind)).toEqual([
      "powershell",
    ]);
    // 后端若新增未登记的 kind,前端宁可暂不展示,也不产生没图标的裸分组
    const unknown = tool("unknown", "kotlin" as ToolchainKind);
    expect(groupToolchains([unknown])).toEqual([]);
  });

  it("apple 分组的工具能被分组并排在末尾", () => {
    // TZD-186 A 组:xcode 检测项属新 kind「apple」,与既有 7 个 kind 同一套分组规则
    const xcode = tool("xcode", "apple", false);
    expect(groupToolchains([tool("node", "node"), xcode]).map((g) => g.kind)).toEqual([
      "node",
      "apple",
    ]);
    expect(TOOLCHAIN_KIND_ORDER.indexOf("apple")).toBe(TOOLCHAIN_KIND_ORDER.length - 1);
  });

  it("分组顺序常量与后端 ToolchainKind 取值一一对应", () => {
    expect(new Set(TOOLCHAIN_KIND_ORDER).size).toBe(TOOLCHAIN_KIND_ORDER.length);
    const groups = groupToolchains(TOOLCHAIN_KIND_ORDER.map((kind) => tool(kind, kind)));
    expect(groups.map((group) => group.kind)).toEqual([...TOOLCHAIN_KIND_ORDER]);
  });
});

// TZD-188:macOS 未装命令行工具时,Apple 自带的 /usr/bin/git 是个桩(执行才弹安装
// 对话框)。它既不能说「已安装」(git 写操作全失败),也不能只说「未检测到」
// (文件确实在 /usr/bin)。badge 因此有独立的「不可用」第三态。
describe("toolchainBadge", () => {
  it("已找到时按版本号区分「已安装」", () => {
    expect(toolchainBadge(tool("git", "git", true))).toBe("version");
    expect(toolchainBadge(tool("git", "git", true, null))).toBe("installed");
  });

  it("未找到且带 hint 的非 xcode 工具标为「不可用」", () => {
    // 后端 git_stub_hint 把 found 置 false 后挂上的就是这份 hint
    expect(toolchainBadge(tool("git", "git", false, null, "xcode_missing"))).toBe("unusable");
    expect(toolchainBadge(tool("git", "git", false, null, "xcode_developer_dir_stale"))).toBe(
      "unusable",
    );
  });

  it("xcode 行自身的「都没装」仍是「未检测到」而非「不可用」", () => {
    // 那行没有「文件在」这层含义,hint 只是动作指引;改名会动到已验收的排版
    expect(toolchainBadge(tool("xcode", "apple", false, null, "xcode_missing"))).toBe("notFound");
  });

  it("未找到且无 hint 时是「未检测到」", () => {
    expect(toolchainBadge(tool("go", "go", false))).toBe("notFound");
    // 已安装但版本解析不出来的工具不该被误判成不可用
    expect(toolchainBadge(tool("rustup", "rust", true, null))).toBe("installed");
  });
});

// TZD-195:#7 brew 复用 apple kind(不新增 kind),因此必须确认它与 xcode 同组共存,
// 而不是被当作未知 kind 丢弃 —— 这正是「复用 Apple 省掉四处同步」的前提假设。
describe("groupToolchains: brew 复用 apple kind", () => {
  it("brew 与 xcode 落在同一个 apple 分组,按后端顺序排列", () => {
    // 后端 TOOLS 注册表的顺序是 ... xcode, brew(brew 排在 xcode 之后)
    const groups = groupToolchains([
      tool("node", "node"),
      tool("xcode", "apple", false),
      tool("brew", "apple"),
    ]);
    expect(groups.map((group) => group.kind)).toEqual(["node", "apple"]);
    expect(groups[1].tools.map((item) => item.id)).toEqual(["xcode", "brew"]);
  });

  it("brew 未检出时仍保留在 apple 分组里(展示「未检测到」)", () => {
    // 与 macOS 上 dotnet/pwsh 的裁剪规则不同:brew 未安装也要显示一行,
    // 否则用户看不出「这台机器到底装没装 brew」
    const groups = groupToolchains([tool("brew", "apple", false)]);
    expect(groups.map((group) => group.kind)).toEqual(["apple"]);
    expect(groups[0].tools[0].found).toBe(false);
  });
});

// TZD-226:更新检测的三态必须彼此可分。「检测失败」既不能显示成「已是最新」,
// 也不能显示成「有更新」;「无查询通道」(unknown)则不显示徽标。
describe("toolchainUpdateBadge", () => {
  it("有更新 / 已是最新 / 检测失败三态各自独立", () => {
    expect(toolchainUpdateBadge({ tool: "go", state: "update_available", latest: "1.27.5" })).toBe(
      "available",
    );
    expect(toolchainUpdateBadge({ tool: "go", state: "up_to_date", latest: null })).toBe(
      "upToDate",
    );
    // 检测失败不得落到 upToDate —— 这是「假装最新」的入口
    expect(toolchainUpdateBadge({ tool: "go", state: "check_failed", latest: null })).toBe(
      "failed",
    );
  });

  it("无查询通道与尚未检测都不显示徽标", () => {
    expect(toolchainUpdateBadge({ tool: "xcode", state: "unknown", latest: null })).toBe("pending");
    expect(toolchainUpdateBadge(undefined)).toBe("pending");
    expect(toolchainUpdateBadge(null)).toBe("pending");
  });
});

describe("updateVersions", () => {
  it("有更新时给出「当前 → 最新」两端", () => {
    expect(
      updateVersions({ tool: "go", state: "update_available", latest: "1.27.5" }, "1.27.4"),
    ).toEqual({ current: "1.27.4", latest: "1.27.5" });
  });

  it("拿不到目标版本时 latest 为 null(不编造版本号)", () => {
    expect(
      updateVersions({ tool: "go", state: "update_available", latest: null }, "1.27.4"),
    ).toEqual({ current: "1.27.4", latest: null });
  });

  it("非「有更新」不产出版本对比(检测失败不得显示成有更新)", () => {
    expect(
      updateVersions({ tool: "go", state: "check_failed", latest: null }, "1.27.4"),
    ).toBeNull();
    expect(updateVersions({ tool: "go", state: "up_to_date", latest: null }, "1.27.4")).toBeNull();
    expect(updateVersions(undefined, "1.27.4")).toBeNull();
  });
});
