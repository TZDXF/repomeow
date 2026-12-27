import { describe, expect, it } from "vitest";
import type { ResourceMcpServer } from "./resource-library";
import {
  formatResourceMcpCodex,
  formatResourceMcpForCopy,
  formatResourceMcpJson,
  ResourceMcpFormatError,
} from "./resource-mcp-format";

function server(
  partial: Partial<ResourceMcpServer> & Pick<ResourceMcpServer, "name" | "transport">,
) {
  return {
    id: "mcp-1",
    ...partial,
  } satisfies ResourceMcpServer;
}

describe("formatResourceMcpCodex", () => {
  it("序列化 stdio 的 command、args 与 env 为 mcp_servers TOML 片段", () => {
    const text = formatResourceMcpCodex(
      server({
        name: "context7",
        transport: "stdio",
        command: "npx",
        args: ["-y", "@upstash/context7-mcp"],
        env: { API_KEY: "secret-token", REGION: "cn" },
      }),
    );

    expect(text).toBe(
      [
        "[mcp_servers.context7]",
        'command = "npx"',
        'args = ["-y", "@upstash/context7-mcp"]',
        'env = { API_KEY = "secret-token", REGION = "cn" }',
      ].join("\n"),
    );
  });

  it("stdio 缺省参数与空环境变量使用默认值且不输出空 env 表", () => {
    expect(
      formatResourceMcpCodex(
        server({ name: "bare", transport: "stdio", command: "node", args: [], env: {} }),
      ),
    ).toBe('[mcp_servers.bare]\ncommand = "node"\nargs = []');

    expect(
      formatResourceMcpCodex(server({ name: "defaults", transport: "stdio", command: "uvx" })),
    ).toBe('[mcp_servers.defaults]\ncommand = "uvx"\nargs = []');
  });

  it("远程 HTTP 使用 url 与 Codex 的 http_headers 字段而非通用 headers", () => {
    const text = formatResourceMcpCodex(
      server({
        name: "docs",
        transport: "http",
        url: "https://example.com/mcp?token=a&b=c",
        headers: { Authorization: "Bearer abc", "X-Scope": "read" },
      }),
    );

    expect(text).toBe(
      [
        "[mcp_servers.docs]",
        'url = "https://example.com/mcp?token=a&b=c"',
        'http_headers = { Authorization = "Bearer abc", X-Scope = "read" }',
      ].join("\n"),
    );
    expect(text).not.toContain("type =");
  });

  it("转义 TOML 特殊字符,并为含点号、空格、引号或换行的名称使用带引号键名", () => {
    const text = formatResourceMcpCodex(
      server({
        name: 'my.server "quoted"\nnext',
        transport: "stdio",
        command: "C:\\Tools\\srv.exe",
        args: ['say "hi"', "C:\\path\\file", "line1\nline2\tend\r", "\u0001\u007f中文😀"],
        env: { "MY.KEY": 'a"b\\c\nd' },
      }),
    );

    expect(text).toBe(
      [
        '[mcp_servers."my.server \\"quoted\\"\\nnext"]',
        'command = "C:\\\\Tools\\\\srv.exe"',
        'args = ["say \\"hi\\"", "C:\\\\path\\\\file", "line1\\nline2\\tend\\r", "\\u0001\\u007F中文😀"]',
        'env = { "MY.KEY" = "a\\"b\\\\c\\nd" }',
      ].join("\n"),
    );
  });

  it("Codex 与后端部署规则一致拒绝 SSE,空名称/缺 command/缺 url 报配置错误", () => {
    for (const fn of [
      () =>
        formatResourceMcpCodex(
          server({ name: "events", transport: "sse", url: "https://example.com/sse" }),
        ),
      () => formatResourceMcpCodex(server({ name: " ", transport: "stdio", command: "node" })),
      () => formatResourceMcpCodex(server({ name: "no-cmd", transport: "stdio" })),
      () => formatResourceMcpCodex(server({ name: "no-url", transport: "http" })),
    ]) {
      expect(fn).toThrow(ResourceMcpFormatError);
    }
    try {
      formatResourceMcpCodex(
        server({ name: "events", transport: "sse", url: "https://example.com/sse" }),
      );
    } catch (e) {
      expect(e).toMatchObject({ code: "codexSseUnsupported" });
    }
  });
});

describe("formatResourceMcpJson", () => {
  it("生成 mcpServers 包装的 stdio JSON 并保留全部参数与环境变量", () => {
    const text = formatResourceMcpJson(
      server({
        name: "fs",
        transport: "stdio",
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-filesystem", "/tmp/a b"],
        env: { ROOT: "/tmp" },
      }),
    );

    expect(JSON.parse(text)).toEqual({
      mcpServers: {
        fs: {
          type: "stdio",
          command: "npx",
          args: ["-y", "@modelcontextprotocol/server-filesystem", "/tmp/a b"],
          env: { ROOT: "/tmp" },
        },
      },
    });
  });

  it("stdio 缺省字段补空 args、省略空 env,且不修改原对象", () => {
    const input = server({ name: "minimal", transport: "stdio", command: "deno", env: {} });
    const parsed = JSON.parse(formatResourceMcpForCopy(input, "json"));

    expect(parsed).toEqual({
      mcpServers: {
        minimal: { type: "stdio", command: "deno", args: [] },
      },
    });
    expect(input).toEqual(
      server({ name: "minimal", transport: "stdio", command: "deno", env: {} }),
    );
  });

  it("远程 HTTP / SSE 使用 type、url、headers 并正确转义 JSON 特殊字符", () => {
    const http = JSON.parse(
      formatResourceMcpJson(
        server({
          name: 'remote "one"',
          transport: "http",
          url: "https://example.com/mcp",
          headers: { Authorization: 'Bearer "token"\\path\nline' },
        }),
      ),
    );
    expect(http).toEqual({
      mcpServers: {
        'remote "one"': {
          type: "http",
          url: "https://example.com/mcp",
          headers: { Authorization: 'Bearer "token"\\path\nline' },
        },
      },
    });

    const sse = JSON.parse(
      formatResourceMcpForCopy(
        server({ name: "events", transport: "sse", url: "https://example.com/sse", headers: {} }),
        "json",
      ),
    );
    expect(sse).toEqual({
      mcpServers: { events: { type: "sse", url: "https://example.com/sse" } },
    });
  });

  it("JSON 对缺 command / url 或空名称抛出 invalidConfig", () => {
    for (const input of [
      server({ name: "", transport: "stdio", command: "node" }),
      server({ name: "x", transport: "stdio", command: "  " }),
      server({ name: "y", transport: "http", url: "" }),
    ]) {
      expect(() => formatResourceMcpJson(input)).toThrowError(
        expect.objectContaining({ code: "invalidConfig" }),
      );
    }
  });
});
