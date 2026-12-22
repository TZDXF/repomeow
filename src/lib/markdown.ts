/** Markdown 内容中 URL/路径的处理工具(README 图片解析、链接拦截共用) */

import { cleanPath, isInsidePath, toForwardSlash } from "@/lib/path";

/** Windows 盘符绝对路径(C:\ 或 C:/) */
const WINDOWS_ABS = /^[a-zA-Z]:[\\/]/;

/**
 * 带协议头的 URL(http:, data:, asset: 等)。
 * 注意排除 Windows 盘符路径(C:\...):其首段形如协议,但实为本地路径。
 */
export function hasScheme(url: string): boolean {
  return /^[a-z][a-z0-9+.-]*:/i.test(url) && !WINDOWS_ABS.test(url);
}

/** 统一分隔符并归一化 ./ ../ 段(Tauri asset 协议拒绝含 .. 的请求路径) */
function normalizeSegments(path: string): string {
  const isUnc = path.startsWith("\\\\") || path.startsWith("//"),
    out: string[] = [];
  // 根部长度:盘符("D:")为 1,UNC 头(server/share)为 2;.. 不得弹出根之外
  let rootLen = 1;
  if (isUnc) {
    rootLen = 2;
  } else if (path.startsWith("/")) {
    rootLen = 0;
  }
  for (const part of path.split(/[\\/]+/)) {
    if (!part || part === ".") {
      continue;
    }
    if (part === "..") {
      if (out.length > rootLen) {
        out.pop();
      }
      continue;
    }
    out.push(part);
  }
  let prefix = "";
  if (isUnc) {
    prefix = "//";
  } else if (path.startsWith("/")) {
    prefix = "/";
  }
  return prefix + out.join("/");
}

/**
 * 把 Markdown 里的相对路径解析成项目内的绝对路径。
 * - 前导 / 或 \ 按 GitHub 语义视为相对项目根目录(root-relative),而非系统根目录
 * - 返回归一化后的路径(统一为 / 分隔,不含 ./ ../ 段)
 */
export function resolvePath(base: string, rel: string): string {
  let clean: string;
  try {
    clean = decodeURIComponent(rel);
  } catch {
    // 含非法 % 序列(如 100%.png)时按原样处理
    clean = rel;
  }
  clean = clean.split("#")[0].split("?")[0];
  // 已是绝对路径(Windows 盘符 / UNC)原样返回
  if (WINDOWS_ABS.test(clean) || clean.startsWith("\\\\")) {
    return clean;
  }
  // root-relative(/xxx)与普通相对路径统一拼到项目根上;base 为根(C:\、/)时不再补分隔符
  const root = cleanPath(base),
    joined = `${root}${/[\\/]$/.test(root) ? "" : "/"}${clean.replace(/^[\\/]+/, "")}`;
  return normalizeSegments(joined);
}

/** 允许作为外链直接打开的协议白名单 */
const SAFE_LINK_SCHEMES = new Set(["http:", "https:", "mailto:"]);

/**
 * 链接 href 白名单校验(自定义 MdLink 渲染器会绕过库内置 harden,需自行把关):
 * - 允许 http/https/mailto、页内锚点(#)、相对路径与本地绝对路径
 * - 其余协议(javascript:、data:、file:、vbscript: 等)返回 null,调用方应降级为纯文本
 * 判定前剔除 ASCII 空白/控制符,防 "java\tscript:" 之类绕过(浏览器解析 URL 时会忽略这些字符)
 */
export function safeLinkHref(url: string | null | undefined): string | null {
  if (!url) {
    return null;
  }
  const trimmed = url.trim();
  if (!trimmed) {
    return null;
  }
  if (trimmed.startsWith("#")) {
    return trimmed;
  }
  // 剔除控制符用于阻止协议混淆，属于安全校验而非误匹配。
  // oxlint-disable-next-line no-control-regex
  const compact = trimmed.replace(/[\u0000-\u0020]/g, "");
  if (!hasScheme(compact)) {
    return trimmed;
  }
  const scheme = compact.slice(0, compact.indexOf(":") + 1).toLowerCase();
  return SAFE_LINK_SCHEMES.has(scheme) ? trimmed : null;
}

/** 仅允许 http(s) 图片和可信根目录内的本地图片;没有根目录时禁用本地图片。 */
export function safeMarkdownImage(url: string, base: string, root: string): string | null {
  const value = url.trim();
  // oxlint-disable-next-line no-control-regex -- 图片 URL 明确拒绝控制符。
  if (!value || /[\u0000-\u001f\u007f]/.test(value)) {
    return null;
  }
  if (/^https?:\/\//i.test(value)) {
    try {
      const parsed = new URL(value);
      return parsed.protocol === "http:" || parsed.protocol === "https:" ? value : null;
    } catch {
      return null;
    }
  }
  let decoded: string;
  try {
    decoded = decodeURIComponent(value).split(/[?#]/, 1)[0];
  } catch {
    return null;
  }
  // 不允许网络路径、asset/file 等协议或没有可信根目录的本地路径。
  if (
    !root ||
    !base ||
    // oxlint-disable-next-line no-control-regex -- 解码后再次拒绝控制符。
    /[\u0000-\u001f\u007f]/.test(decoded) ||
    /^[\\/]{2}/.test(decoded) ||
    hasScheme(decoded)
  ) {
    return null;
  }
  const normalize = (path: string): string => {
      const forward = toForwardSlash(path),
        prefix = forward.startsWith("/") ? "/" : "",
        parts: string[] = [];
      for (const part of forward.split("/")) {
        if (!part || part === ".") {
          continue;
        }
        if (part === "..") {
          parts.pop();
        } else {
          parts.push(part);
        }
      }
      return prefix + parts.join("/");
    },
    cleanRoot = normalize(root),
    cleanBase = normalize(base);
  if (!cleanRoot || !isInsidePath(cleanRoot, cleanBase)) {
    return null;
  }
  const path = WINDOWS_ABS.test(decoded)
    ? normalize(decoded)
    : normalize(`${cleanBase}/${decoded.replace(/^[\\/]+/, "")}`);
  return isInsidePath(cleanRoot, path) ? path : null;
}

export const README_PREVIEW_MAX_LINES = 25;

/** README 卡片预览最多展示指定行数；末尾换行不额外计为一个空行。 */
export function truncateMarkdownLines(
  content: string,
  maxLines = README_PREVIEW_MAX_LINES,
): { content: string; omittedLines: number } {
  const lines = content.split(/\r?\n/);
  if (lines[lines.length - 1] === "") {
    lines.pop();
  }
  const kept = lines.slice(0, Math.max(0, maxLines));
  return {
    content: kept.join("\n"),
    omittedLines: Math.max(0, lines.length - kept.length),
  };
}
