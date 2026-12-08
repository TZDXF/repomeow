import { describe, expect, it } from "vitest";
import { packageScriptCommand, resolveManager } from "./package-manager";

describe("resolveManager", () => {
  it("用后端判定的包管理器", () => {
    expect(resolveManager({ package_manager: "pnpm" })).toBe("pnpm");
    expect(resolveManager({ package_manager: "yarn" })).toBe("yarn");
    expect(resolveManager({ package_manager: "bun" })).toBe("bun");
    expect(resolveManager({ package_manager: "npm" })).toBe("npm");
  });

  it("缺失或旧版后端未返回时退回 npm(与修复前行为一致)", () => {
    expect(resolveManager({})).toBe("npm");
    expect(resolveManager({ package_manager: null })).toBe("npm");
    expect(resolveManager({ package_manager: "" })).toBe("npm");
    expect(resolveManager({ package_manager: "   " })).toBe("npm");
  });

  it("白名单外的值不被拼成可执行命令", () => {
    // 后端将来加到新管理器而前端还没跟上时,宁可退回 npm
    expect(resolveManager({ package_manager: "npmmm" })).toBe("npm");
    expect(resolveManager({ package_manager: "volta" })).toBe("npm");
  });

  it("大小写不敏感,归一为小写", () => {
    expect(resolveManager({ package_manager: "PNPM" })).toBe("pnpm");
    expect(resolveManager({ package_manager: " Pnpm " })).toBe("pnpm");
  });
});

describe("packageScriptCommand", () => {
  it("按包管理器拼 run 命令", () => {
    expect(packageScriptCommand({ package_manager: "pnpm" }, { name: "dev" })).toBe("pnpm run dev");
    expect(packageScriptCommand({ package_manager: "yarn" }, { name: "build" })).toBe(
      "yarn run build",
    );
    expect(packageScriptCommand({ package_manager: "bun" }, { name: "test" })).toBe("bun run test");
  });

  it("无判定信息时保持 npm run(旧命令形态不变,便于对照)", () => {
    expect(packageScriptCommand({}, { name: "dev" })).toBe("npm run dev");
  });
});
