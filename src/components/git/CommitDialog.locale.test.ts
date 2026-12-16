import { createI18n } from "vue-i18n";
import { describe, expect, it } from "vitest";
import { commitDialogMessages } from "./CommitDialog.locale";

function paths(value: Record<string, unknown>, prefix = ""): string[] {
  return Object.entries(value).flatMap(([key, child]) => {
    const path = prefix ? `${prefix}.${key}` : key;
    return typeof child === "string" ? [path] : paths(child as Record<string, unknown>, path);
  });
}

describe("CommitDialog 独立 locale", () => {
  it("中英文键完全对齐且均可由 vue-i18n 编译", () => {
    const zh = commitDialogMessages["zh-CN"] as unknown as Record<string, unknown>,
      en = commitDialogMessages["en-US"] as unknown as Record<string, unknown>;
    expect(paths(zh)).toEqual(paths(en));
    for (const locale of ["zh-CN", "en-US"] as const) {
      const i18n = createI18n({ legacy: false, locale, messages: commitDialogMessages });
      for (const path of paths(commitDialogMessages[locale])) {
        expect(i18n.global.t(path)).not.toBe(path);
      }
    }
  });
});
