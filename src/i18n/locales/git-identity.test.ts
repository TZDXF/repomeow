import { createI18n } from "vue-i18n";
import { describe, expect, it } from "vitest";
import { gitIdentityEnUS, gitIdentityZhCN } from "./git-identity";

function keyPaths(value: Record<string, unknown>, prefix = ""): string[] {
  return Object.entries(value).flatMap(([key, child]) =>
    child !== null && typeof child === "object" && !Array.isArray(child)
      ? keyPaths(child as Record<string, unknown>, `${prefix}${key}.`)
      : [`${prefix}${key}`],
  );
}

describe("Git 身份独立词条", () => {
  it("中英文键完全对齐", () => {
    expect(keyPaths(gitIdentityZhCN).sort()).toEqual(keyPaths(gitIdentityEnUS).sort());
  });

  for (const [locale, messages] of [
    ["zh-CN", gitIdentityZhCN],
    ["en-US", gitIdentityEnUS],
  ] as const) {
    it(`${locale} 全部词条可编译,邮箱占位符不含裸 @`, () => {
      const i18n = createI18n({
        legacy: false,
        locale,
        messages: { [locale]: { git: { identity: messages } } },
      });
      for (const key of keyPaths(messages)) {
        expect(() => i18n.global.t(`git.identity.${key}`), key).not.toThrow();
      }
      expect(i18n.global.t("git.identity.placeholders.email")).toBe("name@example.com");
    });
  }
});
