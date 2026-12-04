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
