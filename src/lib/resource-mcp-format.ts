import type { ResourceMcpServer } from "./resource-library";

/** 资源库 MCP 支持导出的两种文本配置格式。 */
export type ResourceMcpCopyFormat = "codex" | "json";

export type ResourceMcpFormatErrorCode = "invalidConfig" | "codexSseUnsupported";

export class ResourceMcpFormatError extends Error {
  readonly code: ResourceMcpFormatErrorCode;

  constructor(code: ResourceMcpFormatErrorCode) {
    super(code);
    this.name = "ResourceMcpFormatError";
    this.code = code;
  }
}

type McpConfigFields = Pick<
  ResourceMcpServer,
  "name" | "transport" | "command" | "args" | "env" | "url" | "headers"
>;

/** TOML basic string:转义引号、反斜杠及全部控制字符,保证生成片段可被 TOML 解析。 */
function tomlBasicString(value: string): string {
  let out = '"';
  for (const ch of value) {
    const code = ch.codePointAt(0) ?? 0;
    switch (ch) {
      case '"':
        out += '\\"';
        break;
      case "\\":
        out += "\\\\";
        break;
      case "\b":
        out += "\\b";
        break;
      case "\t":
        out += "\\t";
        break;
      case "\n":
        out += "\\n";
        break;
      case "\f":
        out += "\\f";
        break;
      case "\r":
        out += "\\r";
        break;
      default:
        if (code < 0x20 || code === 0x7f) {
          out += `\\u${code.toString(16).toUpperCase().padStart(4, "0")}`;
        } else if (code >= 0xd800 && code <= 0xdfff) {
          throw new ResourceMcpFormatError("invalidConfig");
        } else {
          out += ch;
        }
    }
  }
  return `${out}"`;
}

function tomlKey(key: string): string {
  return /^[A-Za-z0-9_-]+$/.test(key) ? key : tomlBasicString(key);
}

function tomlStringArray(values: readonly string[]): string {
  return `[${values.map(tomlBasicString).join(", ")}]`;
}

function tomlInlineStringTable(values: Record<string, string>): string {
  const entries = Object.entries(values);
  if (!entries.length) {
    return "";
  }
  return `{ ${entries.map(([k, v]) => `${tomlKey(k)} = ${tomlBasicString(v)}`).join(", ")} }`;
}

function nonEmptyMap(values?: Record<string, string>): Record<string, string> | undefined {
  return values && Object.keys(values).length ? values : undefined;
}

/**
 * 生成可粘贴到 ~/.codex/config.toml 的 `[mcp_servers.<name>]` 片段。
 * 字段映射与后端 deployment_mcp.rs 的 codex dialect 一致:
 * stdio 使用 command/args/env,HTTP 使用 url/http_headers;Codex 不支持 SSE。
 */
export function formatResourceMcpCodex(server: McpConfigFields): string {
  if (!server.name.trim()) {
    throw new ResourceMcpFormatError("invalidConfig");
  }
  const lines = [`[mcp_servers.${tomlKey(server.name)}]`];
  if (server.transport === "stdio") {
    const command = server.command ?? "";
    if (!command.trim()) {
      throw new ResourceMcpFormatError("invalidConfig");
    }
    lines.push(`command = ${tomlBasicString(command)}`);
    lines.push(`args = ${tomlStringArray(server.args ?? [])}`);
    const env = nonEmptyMap(server.env);
    if (env) {
      lines.push(`env = ${tomlInlineStringTable(env)}`);
    }
  } else if (server.transport === "http") {
    const url = server.url ?? "";
    if (!url.trim()) {
      throw new ResourceMcpFormatError("invalidConfig");
    }
    lines.push(`url = ${tomlBasicString(url)}`);
    const headers = nonEmptyMap(server.headers);
    if (headers) {
      lines.push(`http_headers = ${tomlInlineStringTable(headers)}`);
    }
  } else {
    throw new ResourceMcpFormatError("codexSseUnsupported");
  }
  return lines.join("\n");
}

/**
 * 生成标准 `{ "mcpServers": { "<name>": { ... } } }` JSON 配置,
 * 字段与资源库通用 JSON(Claude/.mcp.json)导出方言一致。
 */
export function formatResourceMcpJson(server: McpConfigFields): string {
  if (!server.name.trim()) {
    throw new ResourceMcpFormatError("invalidConfig");
  }
  let definition: Record<string, unknown>;
  if (server.transport === "stdio") {
    const command = server.command ?? "";
    if (!command.trim()) {
      throw new ResourceMcpFormatError("invalidConfig");
    }
    definition = {
      type: "stdio",
      command,
      args: [...(server.args ?? [])],
    };
    const env = nonEmptyMap(server.env);
    if (env) {
      definition.env = { ...env };
    }
  } else {
    const url = server.url ?? "";
    if (!url.trim()) {
      throw new ResourceMcpFormatError("invalidConfig");
    }
    definition = {
      type: server.transport,
      url,
    };
    const headers = nonEmptyMap(server.headers);
    if (headers) {
      definition.headers = { ...headers };
    }
  }
  return JSON.stringify({ mcpServers: { [server.name]: definition } }, null, 2);
}

export function formatResourceMcpForCopy(
  server: McpConfigFields,
  format: ResourceMcpCopyFormat,
): string {
  return format === "codex" ? formatResourceMcpCodex(server) : formatResourceMcpJson(server);
}
