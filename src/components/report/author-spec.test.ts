import { describe, expect, it } from "vitest";
import {
  authorLabel,
  authorLabels,
  isSameAuthor,
  parseAuthorInput,
  uniqueAuthors,
} from "@/components/report/author-spec";

describe("parseAuthorInput", () => {
  it("解析「姓名 <邮箱>」「<邮箱>」「邮箱」「姓名」", () => {
    expect(parseAuthorInput("Alice <alice@corp.com>")).toEqual({
      name: "Alice",
      email: "alice@corp.com",
    });
    expect(parseAuthorInput("  Alice   < alice@corp.com >  ")).toEqual({
      name: "Alice",
      email: "alice@corp.com",
    });
    expect(parseAuthorInput("<alice@corp.com>")).toEqual({ name: "", email: "alice@corp.com" });
    expect(parseAuthorInput("alice@corp.com")).toEqual({ name: "", email: "alice@corp.com" });
    expect(parseAuthorInput("Alice")).toEqual({ name: "Alice", email: "" });
  });

  it("空输入与只有尖括号 → null(不产生空身份)", () => {
    expect(parseAuthorInput("")).toBeNull();
    expect(parseAuthorInput("   ")).toBeNull();
    expect(parseAuthorInput("<>")).toBeNull();
  });
});

describe("isSameAuthor / uniqueAuthors", () => {
  it("大小写与首尾空白不敏感", () => {
    expect(
      isSameAuthor(
        { name: "Alice", email: "Alice@Corp.com" },
        { name: " alice ", email: "alice@corp.com" },
      ),
    ).toBe(true);
    // 同名不同邮箱是两位作者
    expect(
      isSameAuthor({ name: "Alice", email: "a@corp.com" }, { name: "Alice", email: "a@home.com" }),
    ).toBe(false);
  });

  it("同一 email 的两种写法算同一位作者(email 优先,name 仅展示)", () => {
    // 质检 P2 复现输入:候选点选后手动补录「只填邮箱」→ 同一个人两种写法
    expect(
      isSameAuthor(
        { name: "Alice", email: "alice@corp.com" },
        { name: "", email: "alice@corp.com" },
      ),
    ).toBe(true);
    expect(
      isSameAuthor({ name: "Alice", email: "" }, { name: "Alice", email: "alice@corp.com" }),
    ).toBe(false);
    expect(
      uniqueAuthors([
        { name: "Alice", email: "alice@corp.com" },
        { name: "", email: "alice@corp.com" },
        { name: "alice", email: "ALICE@corp.com" },
      ]),
    ).toEqual([{ name: "Alice", email: "alice@corp.com" }]);
  });

  it("去重保留首次出现顺序,丢弃空身份", () => {
    const list = uniqueAuthors([
      { name: "Alice", email: "alice@corp.com" },
      { name: "  ", email: "" },
      { name: "alice", email: "ALICE@corp.com" },
      { name: "", email: "bob@corp.com" },
    ]);
    expect(list).toEqual([
      { name: "Alice", email: "alice@corp.com" },
      { name: "", email: "bob@corp.com" },
    ]);
  });
});

describe("authorLabel / authorLabels", () => {
  it("姓名与邮箱齐备时拼成 git 风格,缺失时省略", () => {
    expect(authorLabel({ name: "Alice", email: "alice@corp.com" })).toBe("Alice <alice@corp.com>");
    expect(authorLabel({ name: "Alice", email: "" })).toBe("Alice");
    expect(authorLabel({ name: "", email: "alice@corp.com" })).toBe("alice@corp.com");
    expect(
      authorLabels([
        { name: "Alice", email: "" },
        { name: "Bob", email: "" },
      ]),
    ).toEqual(["Alice", "Bob"]);
  });
});
