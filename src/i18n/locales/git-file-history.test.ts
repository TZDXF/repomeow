import { describe, expect, it } from "vitest";
import { createI18n } from "vue-i18n";
import { gitFileHistoryEnUS, gitFileHistoryMessages, gitFileHistoryZhCN } from "./git-file-history";

describe("GitFileHistory 局部双语词条", () => {
  it("中英文键集合一致", () => {
    expect(Object.keys(gitFileHistoryEnUS).sort()).toEqual(Object.keys(gitFileHistoryZhCN).sort());
  });

  for (const [locale, messages] of Object.entries(gitFileHistoryMessages)) {
    it(`${locale} 所有词条均可编译`, () => {
      const i18n = createI18n({ legacy: false, locale, messages: { [locale]: messages } });
      for (const key of Object.keys(messages)) {
        expect(() => i18n.global.t(key), key).not.toThrow();
      }
    });
  }
});
