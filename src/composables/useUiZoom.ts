import { onMounted, onUnmounted, watch } from "vue";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isMacOS } from "@/lib/platform";
import { nextUiZoomPercent, resolveUiZoomAction, uiZoomFactor } from "@/lib/zoom";
import { useSettingsStore } from "@/stores/settings";

/**
 * 整页界面缩放:快捷键(`Ctrl`/`Cmd` + `-` / `=` / `+` / `0`)→ 百分比 → 套用 WebView 缩放级别,
 * 并在启动时把 settings.json 里的倍率恢复出来。
 *
 * 原生 `zoomHotkeysEnabled` 保持关闭(src-tauri/tauri.conf.json)。它不仅会在 macOS 上注入
 * 每次启动都回到 100% 的 polyfill,在 Windows 上还打开 WebView2 自己的 `Ctrl +/-` 与
 * `Ctrl + 滚轮` 缩放——两边同时生效就是一次按键走两格,所以缩放入口只留前端这一条。
 * 副作用是「Ctrl + 滚轮 = 整页缩放」并不存在,Markdown 全屏弹窗
 * (useStreamMarkdownWheelZoom)合成 ctrlKey 滚轮做内容缩放的行为不受影响。
 *
 * 托盘迷你弹窗(tray-popup 是另一个 webview)不参与:它是固定 360×480 的速览窗口,
 * 跟随主窗口倍率会把项目列表裁掉;缩放服务的是主工作区的阅读倍率。
 *
 * 判定逻辑(修饰键分支、终端豁免、区间夹取)全在 lib/zoom.ts,便于在 node 环境单测。
 */
export function useUiZoom() {
  const settings = useSettingsStore(),
    isTrayPopup = getCurrentWindow().label === "tray-popup";

  async function apply(percent: number) {
    if (isTrayPopup) {
      return;
    }
    try {
      await getCurrentWebview().setZoom(uiZoomFactor(percent));
    } catch {
      // 权限缺失或 webview 已销毁时静默降级:本次会话内快捷键不生效,不影响其它功能
    }
  }

  function onKeydown(event: KeyboardEvent) {
    const target = event.target;
    const action = resolveUiZoomAction(event, {
      isMac: isMacOS(),
      trayPopup: isTrayPopup,
      // 已被其它处理器消费(如对话框自己的快捷键)或正在输入法组合中,不抢按键
      consumed: event.defaultPrevented || event.isComposing,
      // 终端里 Ctrl + 按键 有 PTY 语义(^A / ^C / ^_ 等),xterm 的键盘事件挂在
      // 内部 textarea 上,统一排除整个 .xterm 子树
      inTerminal: target instanceof Element && target.closest(".xterm") !== null,
    });
    if (!action) {
      return;
    }
    // 命中后吃掉按键:同一次按键不再被编辑器/页面其它 keydown 处理器当成别的动作
    event.preventDefault();
    event.stopPropagation();
    void settings.setUiZoomPercent(nextUiZoomPercent(settings.uiZoomPercent, action));
  }

  watch(
    () => settings.uiZoomPercent,
    (percent) => void apply(percent),
  );

  onMounted(() => {
    // 冒泡阶段监听(不用 capture):元素级处理器(对话框、编辑器、终端)先有机会
    // preventDefault,所以 consumed 判定才有意义;早注册的 capture 会抢在所有下游之前
    window.addEventListener("keydown", onKeydown);
    // 与 App.vue / main.ts 共用同一 init Promise:拿到磁盘值后立刻套用。
    // 磁盘值正好是默认 100 时 watch 不触发,所以这里无条件套一次。
    void settings.init().then(() => apply(settings.uiZoomPercent));
  });

  onUnmounted(() => {
    window.removeEventListener("keydown", onKeydown);
  });
}
