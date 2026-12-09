import { describe, expect, it } from "vitest";
import type { GhCliStatus } from "@/lib/accounts";
import {
  GH_CLI_ACCOUNT_ID,
  ghCliAccountFromStatus,
  ghStatusDetail,
  ghStatusHint,
  ghStatusStaleInfo,
} from "@/lib/gh-cli";

function status(patch: Partial<GhCliStatus> = {}): GhCliStatus {
  return {
    state: "available",
    ghPath: "/opt/homebrew/bin/gh",
    version: "gh version 2.105.0 (2026-11-17)",
    login: "TZDXF",
    name: "张迪",
    organizations: ["acme"],
    organizationsError: "",
    tokenPreview: "****3456",
    errorCode: "",
    errorMessage: "",
    cached: false,
    stale: false,
    staleReason: "",
    probedAtMs: 1_700_000_000_000,
    ...patch,
  };
}

describe("ghStatusHint:三种失败状态各自可读,不共用一句话", () => {
  it("可用时不提示", () => {
    expect(ghStatusHint(status())).toBeNull();
  });

  it("未安装 / 未登录 / 调用失败 / 探测超时 分别映射到不同词条与语气", () => {
    const notFound = ghStatusHint(status({ state: "not_found", ghPath: "", version: "" }));
    const loggedOut = ghStatusHint(status({ state: "logged_out" }));
    const failed = ghStatusHint(status({ state: "failed" }));
    const timeout = ghStatusHint(status({ state: "timeout", errorCode: "gh_cli_timeout" }));
    expect(notFound?.titleKey).toBe("settings.accounts.ghNotInstalled");
    expect(loggedOut?.titleKey).toBe("errors.gh_cli_not_logged_in");
    expect(failed?.titleKey).toBe("settings.accounts.ghFailedHint");
    expect(timeout?.titleKey).toBe("settings.accounts.ghTimeout");
    // 四者提示文案不得相同,否则用户无法区分该做什么
    const keys = [notFound?.hintKey, loggedOut?.hintKey, failed?.hintKey, timeout?.hintKey];
    expect(new Set(keys).size).toBe(4);
    expect(failed?.tone).toBe("error");
    // 超时是瞬时故障:走 warning 并引导重试,不是让用户去排障 gh 本身
    expect(timeout?.tone).toBe("warning");
    expect(notFound?.tone).toBe("warning");
    // 超时不得复用「未检测到 gh / 调用失败」的文案
    expect(timeout?.titleKey).not.toBe("settings.accounts.ghNotInstalled");
    expect(timeout?.hintKey).not.toBe("settings.accounts.ghFailedHint");
  });

  it("状态缺失(探测本身失败)给出「尚未探测」而不是当作可用", () => {
    expect(ghStatusHint(null)?.titleKey).toBe("settings.accounts.ghUnknown");
  });
});

describe("ghStatusDetail:失败细节带路径与版本,可用时为空", () => {
  it("可用时无细节", () => {
    expect(ghStatusDetail(status())).toBe("");
  });

  it("已找到 gh 但未登录/调用失败时带上 gh 路径、版本与 stderr 尾部", () => {
    const detail = ghStatusDetail(
      status({
        state: "logged_out",
        errorMessage: "You are not logged into any GitHub hosts.",
        errorCode: "gh_cli_not_logged_in",
      }),
    );
    expect(detail).toContain("/opt/homebrew/bin/gh");
    expect(detail).toContain("gh version 2.105.0");
    expect(detail).toContain("You are not logged into any GitHub hosts.");
  });

  it("未安装时只返回候选路径说明,不重复组织 gh 路径", () => {
    const detail = ghStatusDetail(
      status({
        state: "not_found",
        ghPath: "",
        version: "",
        login: "",
        errorMessage: "未在 /opt/homebrew/bin、/usr/local/bin、/usr/bin 及 PATH 中找到 gh",
      }),
    );
    expect(detail).toContain("/opt/homebrew/bin");
    expect(detail).not.toContain("gh: /opt");
  });
});

describe("ghCliAccountFromStatus:只有可用状态才并入虚拟账号", () => {
  it("可用时用探测结果合成 id=0 的 github 账号", () => {
    const account = ghCliAccountFromStatus(status(), GH_CLI_ACCOUNT_ID);
    expect(account).toMatchObject({
      id: 0,
      provider: "github",
      username: "TZDXF",
      tokenPreview: "****3456",
      tokenInvalid: false,
    });
  });

  it("未登录 / 未安装 / 未登录状态都不返回账号(交给状态提示解释原因)", () => {
    expect(ghCliAccountFromStatus(status({ state: "logged_out" }), GH_CLI_ACCOUNT_ID)).toBeNull();
    expect(ghCliAccountFromStatus(status({ state: "not_found" }), GH_CLI_ACCOUNT_ID)).toBeNull();
    expect(ghCliAccountFromStatus(status({ state: "failed" }), GH_CLI_ACCOUNT_ID)).toBeNull();
    expect(ghCliAccountFromStatus(null, GH_CLI_ACCOUNT_ID)).toBeNull();
    // 可用但 login 为空的异常情况也不并项,避免出现没有用户名的账号条目
    expect(ghCliAccountFromStatus(status({ login: "  " }), GH_CLI_ACCOUNT_ID)).toBeNull();
  });
});

describe("ghStatusStaleInfo:沿用上次成功结果时必须告知本次探测未成功", () => {
  it("非 stale 时没有说明(普通结果不额外提示)", () => {
    expect(ghStatusStaleInfo(status())).toBeNull();
    expect(ghStatusStaleInfo(status({ state: "timeout" }))).toBeNull();
    expect(ghStatusStaleInfo(null)).toBeNull();
  });

  it("stale=true 时带出本次失败原因与上次成功探测时间", () => {
    const info = ghStatusStaleInfo(
      status({
        stale: true,
        cached: true,
        staleReason: "gh auth status 超过 20s 未返回(已重试 1 次)",
        probedAtMs: 1_700_000_000_000,
      }),
    );
    expect(info).toEqual({
      reason: "gh auth status 超过 20s 未返回(已重试 1 次)",
      probedAtMs: 1_700_000_000_000,
    });
    // reason 两侧空白去掉,避免空串在文案里留下多余空格
    expect(ghStatusStaleInfo(status({ stale: true, staleReason: "  boom  " }))?.reason).toBe(
      "boom",
    );
  });
});

describe("ghCliAccountFromStatus:沿用上次成功结果仍可作为虚拟账号使用", () => {
  it("stale available 仍然并入(本机 gh 实际可用,只是一次探测慢返回)", () => {
    const account = ghCliAccountFromStatus(
      status({ stale: true, cached: true, staleReason: "超过 20s 未返回" }),
      GH_CLI_ACCOUNT_ID,
    );
    expect(account).toMatchObject({ id: 0, username: "TZDXF", tokenInvalid: false });
  });

  it("超时且没有上次成功结果时不得合成账号(交给状态提示解释原因)", () => {
    expect(
      ghCliAccountFromStatus(status({ state: "timeout", login: "" }), GH_CLI_ACCOUNT_ID),
    ).toBeNull();
  });
});
