import { createI18n } from "vue-i18n";
import { describe, expect, it } from "vitest";
import { gitRemoteAdminEnUS, gitRemoteAdminZhCN } from "./git-remote-admin";

function keyPaths(value: Record<string, unknown>, prefix = ""): string[] {
  return Object.entries(value).flatMap(([key, child]) =>
    child !== null && typeof child === "object" && !Array.isArray(child)
      ? keyPaths(child as Record<string, unknown>, `${prefix}${key}.`)
      : [`${prefix}${key}`],
  );
}

describe("远端管理独立词条", () => {
  it("中英文键完全对齐", () => {
    expect(keyPaths(gitRemoteAdminZhCN).sort()).toEqual(keyPaths(gitRemoteAdminEnUS).sort());
  });

  for (const [locale, messages] of [
    ["zh-CN", gitRemoteAdminZhCN],
    ["en-US", gitRemoteAdminEnUS],
  ] as const) {
    it(`${locale} 词条可编译且插值可用`, () => {
      const i18n = createI18n({
        legacy: false,
        locale,
        messages: { [locale]: { git: { remoteAdmin: messages } } },
      });
      for (const key of keyPaths(messages)) {
        expect(() => i18n.global.t(`git.remoteAdmin.${key}`), key).not.toThrow();
      }
      expect(i18n.global.t("git.remoteAdmin.added", { name: "origin" })).toContain("origin");
    });
  }
});
