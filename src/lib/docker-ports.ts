import { openUrl } from "@tauri-apps/plugin-opener";
import { toast } from "vue-sonner";
import type { ComposeFile, ComposePort, PinnedCommand } from "@/types";

/** 可访问端口的浏览器地址:沿用 Docker 卡片既有的 http://localhost:<宿主机发布端口> 约定 */
export function composePortUrl(port: ComposePort | number): string {
  const published = typeof port === "number" ? port : port.published;
  return `http://localhost:${published}`;
}

/** 点击后才在系统默认浏览器打开对应宿主机发布端口(失败时 toast 提示,不抛出) */
export async function openComposePort(port: ComposePort | number): Promise<void> {
  try {
    await openUrl(composePortUrl(port));
  } catch (e) {
    toast.error(String(e));
  }
}

/**
 * 简化视图 Docker 卡片要展示的端口:
 * - composeService(target_key 为 `<file>\n<service>`):仅该服务的可访问端口
 * - composeFile(target_key 为文件相对路径):文件内全部服务的端口,按宿主机发布端口去重
 * 结果按发布端口升序排列;非 compose 卡片或未匹配到 compose 定义时返回空数组。
 */
export function composePortsForPin(
  pin: Pick<PinnedCommand, "kind" | "target_key">,
  files: readonly ComposeFile[],
): ComposePort[] {
  if (pin.kind !== "composeFile" && pin.kind !== "composeService") {
    return [];
  }
  const separator = pin.target_key.indexOf("\n"),
    filePath = separator >= 0 ? pin.target_key.slice(0, separator) : pin.target_key,
    serviceName = separator >= 0 ? pin.target_key.slice(separator + 1) : undefined,
    file = files.find((f) => f.path === filePath);
  if (!file || (pin.kind === "composeService" && serviceName === undefined)) {
    return [];
  }
  const services =
      pin.kind === "composeService"
        ? file.services.filter((s) => s.name === serviceName)
        : file.services,
    byPublished = new Map<number, ComposePort>();
  for (const service of services) {
    for (const port of service.ports) {
      // 宿主机发布端口必须有效且唯一(URL 只取决于 published,不能打开容器内部端口 target)
      if (
        Number.isInteger(port.published) &&
        port.published > 0 &&
        !byPublished.has(port.published)
      ) {
        byPublished.set(port.published, port);
      }
    }
  }
  return [...byPublished.values()].sort((a, b) => a.published - b.published);
}
