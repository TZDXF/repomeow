import type { UnlistenFn } from "@tauri-apps/api/event";
import { cmd, onListen } from "@/lib/tauri";

/** macOS 系统菜单「设置…」事件名,与 src-tauri/src/menu.rs 的 OPEN_SETTINGS_EVENT 保持一致 */
export const OPEN_SETTINGS_MENU_EVENT = "main://open-settings";

/**
 * 订阅后端原生菜单「设置…」请求,返回取消监听函数供组件卸载时清理。
 */
export function listenOpenSettingsMenu(
  openSettings: () => void | Promise<unknown>,
): Promise<UnlistenFn> {
  return onListen(OPEN_SETTINGS_MENU_EVENT, () => {
    void openSettings();
  });
}

/**
 * 语言持久化后通知后端重建 macOS 原生菜单。
 * 非 macOS 平台后端为安全 no-op;命令失败不影响前端语言与持久化结果。
 */
export async function syncAppMenuLanguage(language: string): Promise<void> {
  try {
    await cmd("set_app_menu_language", { language });
  } catch {
    /* 菜单语言同步失败不影响语言切换 */
  }
}
