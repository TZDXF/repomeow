/** 图片扩展名集合(文件预览与提交图片 diff 预览共用的口径) */
export const IMAGE_EXTS = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "svg",
  "ico",
  "bmp",
  "avif",
]);

/** 视频扩展名集合(文件预览走 asset 协议直显;WebView2 对 mkv/avi 等容器支持有限,
 *  不可播格式由 VideoViewer 的 error 事件兜底提示;
 *  注意:不含 "ts"——本项目上下文中 .ts 几乎总是 TypeScript 源码,应走文本预览) */
export const VIDEO_EXTS = new Set([
  "mp4",
  "m4v",
  "webm",
  "ogg",
  "ogv",
  "mov",
  "mkv",
  "avi",
  "wmv",
  "flv",
  "mpg",
  "mpeg",
  "3gp",
]);

/** 取路径扩展名(小写、不含点;只看最后一个路径段内的最后一个点) */
export function extOf(path: string): string {
  const name = path.slice(path.lastIndexOf("/") + 1),
    dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/** 路径是否按图片处理(按扩展名判定) */
export function isImagePath(path: string): boolean {
  return IMAGE_EXTS.has(extOf(path));
}

/** README 文件名识别(.md/.markdown/.txt/无扩展名,大小写不敏感,覆盖常见大小写变体) */
export function isReadmeName(name: string): boolean {
  return /^readme(?:\.(?:md|markdown|txt))?$/i.test(name);
}

/** 扩展名 → data URL 的 mime 类型;未知扩展回退八进制流 */
export function imageMimeOf(path: string): string {
  switch (extOf(path)) {
    case "png":
      return "image/png";
    case "jpg":
    case "jpeg":
      return "image/jpeg";
    case "gif":
      return "image/gif";
    case "webp":
      return "image/webp";
    case "svg":
      return "image/svg+xml";
    case "ico":
      return "image/x-icon";
    case "bmp":
      return "image/bmp";
    case "avif":
      return "image/avif";
    default:
      return "application/octet-stream";
  }
}

/** ignore 规则文件名:`.gitignore` / `.ignore`(任意层级同名文件都决定后代的 ignored 口径) */
const IGNORE_RULE_NAMES: readonly string[] = [".gitignore", ".ignore"];

/** 相对路径是否是 ignore 规则文件(只看最后一段文件名) */
export function isIgnoreRulePath(path: string): boolean {
  const name = path.slice(path.lastIndexOf("/") + 1);
  return IGNORE_RULE_NAMES.includes(name);
}
