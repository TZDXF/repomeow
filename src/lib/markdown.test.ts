import { describe, expect, it } from "vitest";
import { resolvePath, safeLinkHref, safeMarkdownImage, truncateMarkdownLines } from "./markdown";

describe("safeLinkHref", () => {
  it("放行 http/https/mailto 外链", () => {
    expect(safeLinkHref("https://example.com/docs")).toBe("https://example.com/docs");
    expect(safeLinkHref("http://example.com")).toBe("http://example.com");
    expect(safeLinkHref("mailto:a@b.com")).toBe("mailto:a@b.com");
    expect(safeLinkHref("HTTPS://EXAMPLE.COM")).toBe("HTTPS://EXAMPLE.COM");
  });

  it("放行页内锚点与相对/本地路径", () => {
    expect(safeLinkHref("#section-1")).toBe("#section-1");
    expect(safeLinkHref("./docs/guide.md")).toBe("./docs/guide.md");
    expect(safeLinkHref("../README.md")).toBe("../README.md");
    expect(safeLinkHref("/docs/guide.md")).toBe("/docs/guide.md");
    expect(safeLinkHref("assets/a.png?x=1#y")).toBe("assets/a.png?x=1#y");
  });

  it("Windows 盘符路径按本地路径放行(不误判为协议)", () => {
    expect(safeLinkHref("C:\\docs\\a.md")).toBe("C:\\docs\\a.md");
    expect(safeLinkHref("D:/code/proj/README.md")).toBe("D:/code/proj/README.md");
  });

  it("危险协议降级为 null", () => {
    // oxlint-disable-next-line no-script-url -- 安全回归用例必须覆盖危险协议。
    expect(safeLinkHref("javascript:alert(1)")).toBeNull();
    // oxlint-disable-next-line no-script-url -- 同时覆盖大写危险协议。
    expect(safeLinkHref("JAVASCRIPT:alert(1)")).toBeNull();
    expect(safeLinkHref("data:text/html,<script>alert(1)</script>")).toBeNull();
    expect(safeLinkHref("file:///etc/passwd")).toBeNull();
    expect(safeLinkHref("vbscript:msgbox(1)")).toBeNull();
  });

  it("协议中插入空白/控制符的绕过尝试同样拦截", () => {
    expect(safeLinkHref("java\tscript:alert(1)")).toBeNull();
    // oxlint-disable-next-line no-script-url -- 验证危险协议两侧空白不会绕过拦截。
    expect(safeLinkHref("  javascript:alert(1)  ")).toBeNull();
  });

  it("空值返回 null", () => {
    expect(safeLinkHref(null)).toBeNull();
    expect(safeLinkHref(undefined)).toBeNull();
    expect(safeLinkHref("")).toBeNull();
    expect(safeLinkHref("   ")).toBeNull();
  });
});

describe("safeMarkdownImage", () => {
  const root = "C:/work/project",
    base = "C:/work/project/docs";
  it("允许项目内图片并规范化路径", () => {
    expect(safeMarkdownImage("../images/a.png?raw=1#x", base, root)).toBe(
      "C:/work/project/images/a.png",
    );
    expect(safeMarkdownImage("C:/work/project/img.png", base, root)).toBe(
      "C:/work/project/img.png",
    );
    expect(safeMarkdownImage("https://example.com/a.png", "", "")).toBe(
      "https://example.com/a.png",
    );
    expect(safeMarkdownImage("../a.png", "/home/u/project/docs", "/home/u/project")).toBe(
      "/home/u/project/a.png",
    );
  });
  it("拒绝越界、协议和缺失根目录", () => {
    for (const url of [
      "../../secret.png",
      "%2e%2e/%2e%2e/secret",
      "C:/work/project/../secret.png",
      "C:/work/project-other/a.png",
      "\\\\server\\share\\a.png",
      "//server/share/a.png",
      "asset://localhost/C:/secret",
      "file:///secret",
      "data:image/png;base64,AA",
      "%5c%5cserver%5cshare",
      "a%00.png",
    ]) {
      expect(safeMarkdownImage(url, base, root), url).toBeNull();
    }
    expect(safeMarkdownImage("a.png", "", "")).toBeNull();
    expect(safeMarkdownImage("a.png", "C:/other", root)).toBeNull();
  });
});

describe("resolvePath", () => {
  it("保留 POSIX 绝对路径的根斜杠", () => {
    expect(resolvePath("/home/user/project", "docs/a.md")).toBe("/home/user/project/docs/a.md");
  });
});

describe("truncateMarkdownLines", () => {
  it("README 预览最多保留 25 行并报告省略行数", () => {
    const source = Array.from({ length: 30 }, (_, i) => `line ${i + 1}`).join("\n"),
      result = truncateMarkdownLines(source);
    expect(result.content.split("\n")).toHaveLength(25);
    expect(result.content).not.toContain("line 26");
    expect(result.omittedLines).toBe(5);
  });

  it("25 行带末尾换行时不误报截断", () => {
    const source = `${Array.from({ length: 25 }, (_, i) => `line ${i + 1}`).join("\r\n")}\r\n`;
    expect(truncateMarkdownLines(source).omittedLines).toBe(0);
  });
});
