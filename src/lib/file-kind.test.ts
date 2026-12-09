import { describe, expect, it } from "vitest";
import { isIgnoreRulePath, isReadmeName } from "./file-kind";

describe("isReadmeName", () => {
  it("识别常见大小写与扩展名变体", () => {
    expect(isReadmeName("README.md")).toBe(true);
    expect(isReadmeName("readme.md")).toBe(true);
    expect(isReadmeName("Readme.MD")).toBe(true);
    expect(isReadmeName("README.markdown")).toBe(true);
    expect(isReadmeName("README.txt")).toBe(true);
    expect(isReadmeName("README")).toBe(true);
  });

  it("不把非 README 文件误判", () => {
    expect(isReadmeName("README.rst")).toBe(false);
    expect(isReadmeName("README.md.bak")).toBe(false);
    expect(isReadmeName("readme-legacy.md")).toBe(false);
    expect(isReadmeName("myreadme.md")).toBe(false);
    expect(isReadmeName("CONTRIBUTING.md")).toBe(false);
  });
});

describe("isIgnoreRulePath", () => {
  it("识别任意层级的 .gitignore / .ignore", () => {
    expect(isIgnoreRulePath(".gitignore")).toBe(true);
    expect(isIgnoreRulePath(".ignore")).toBe(true);
    expect(isIgnoreRulePath("pkg/sub/.gitignore")).toBe(true);
    expect(isIgnoreRulePath("pkg/.ignore")).toBe(true);
  });

  it("同名变体与目录内普通文件不算规则文件", () => {
    expect(isIgnoreRulePath(".gitignore.bak")).toBe(false);
    expect(isIgnoreRulePath("gitignore")).toBe(false);
    expect(isIgnoreRulePath("src/.gitignore/child")).toBe(false);
    expect(isIgnoreRulePath("README.md")).toBe(false);
  });
});
