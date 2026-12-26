import { cmd } from "@/lib/tauri";
import { uiZoomFactor } from "@/lib/zoom";
import { createApp } from "vue";
import { createPinia } from "pinia";
import App from "./App.vue";
import { router } from "./router";
import { i18n } from "./i18n";
import { enableDeveloperMode } from "@/lib/developer-mode";
import { installTouchInput, type TouchWindow } from "@/lib/touch-input";
import { isMacOS } from "@/lib/platform";
import { useSettingsStore } from "@/stores/settings";
import { getCurrentWindow, LogicalPosition } from "@tauri-apps/api/window";
import "@fontsource/nunito/400.css";
import "@fontsource/nunito/600.css";
import "@fontsource/nunito/700.css";
import "@fontsource/nunito/800.css";
import "@fontsource/zen-maru-gothic/400.css";
import "@fontsource/zen-maru-gothic/500.css";
import "@fontsource/zen-maru-gothic/700.css";
import "./style.css";
import "./styles/markdown/index.css";
import "vue-sonner/style.css";

// 代码心跳浮窗(macOS 为 Overlay 原生装饰，Windows/Linux 为无边框)首帧即应用圆角与透明背景，避免挂载前闪出方形底色。
if (window.location.hash.startsWith("#/code-pulse/")) {
  let surfaceClass = "code-pulse-linux";
  if (isMacOS()) {
    surfaceClass = "code-pulse-macos";
  } else if (/Windows/i.test(navigator.userAgent)) {
    surfaceClass = "code-pulse-windows";
  }
  document.documentElement.classList.add("code-pulse-window", surfaceClass);
  document.body.classList.add("code-pulse-window", surfaceClass);
}

const app = createApp(App);
app.use(createPinia());
app.use(router);
app.use(i18n);
app.mount("#app");

// 触屏适配:跟踪当前指针输入方式(<html data-pointer="touch">),拦下触摸补发的 mousedown 对
// Tauri 窗口拖动脚本的触发,并把拖拽区域上的触摸滑动变成拖动窗口;鼠标路径不受影响。
// 拖窗只接 macOS:那边触摸滑动被模拟成一串 wheel 事件,没有别的入口;Windows 走 WebView2 的
// 原生可拖拽区域(style.css 的 app-drag-region),再接一份会双重移动。
installTouchInput(window, document.documentElement, {
  window: isMacOS() ? touchWindow() : undefined,
});

function touchWindow(): TouchWindow {
  const current = getCurrentWindow();
  const zoom = (restoreOnly: boolean) => cmd<number | null>("macos_titlebar_zoom", { restoreOnly });
  const settings = useSettingsStore();
  const readFrame = () =>
    Promise.all([
      current.outerPosition(),
      current.scaleFactor(),
      current.isFullscreen(),
      current.isMaximized(),
    ]);
  let pending: ReturnType<typeof readFrame> | undefined;
  return {
    // 只预读，不在落指时移动或还原窗口；轻点也可能不会发展为拖动。
    prepare() {
      const request = readFrame();
      pending = request;
      void request.catch(() => {
        if (pending === request) {
          pending = undefined;
        }
      });
    },
    async origin(press) {
      const request = pending ?? readFrame();
      pending = undefined;
      const [position, scale, fullscreen, maximized] = await request;
      if (fullscreen) {
        return null;
      }
      const pointsPerCssPixel = uiZoomFactor(settings.uiZoomPercent);
      let x = position.x / scale;
      if (press && maximized) {
        // 还原后保持原来的横向抓取比例，纵向仍抓住标题栏的同一点。
        const fraction = press.x / window.innerWidth;
        let width = await zoom(true).catch(() => null);
        if (width === null) {
          await current.unmaximize();
          width = (await current.outerSize()).width / scale;
        }
        x += press.x * pointsPerCssPixel - fraction * width;
      }
      return { x, y: position.y / scale, pointsPerCssPixel };
    },
    toggleMaximize: async () => {
      await zoom(false);
    },
    setPosition: (x, y) => current.setPosition(new LogicalPosition(x, y)),
  };
}

// 开发者模式:dev 构建恒启用;release 构建按 settings.json 的 developerMode 开关启用
// (F12 切换 DevTools + Ctrl+Shift+E 元素源码选取)。element-source-dev 经动态 import
// 加载,未开启时仅为异步 chunk,不进首屏 bundle。store init 幂等,与 App.vue 共用实例。
if (import.meta.env.DEV) {
  void enableDeveloperMode();
} else {
  const settingsStore = useSettingsStore();
  void settingsStore.init().then(() => {
    if (settingsStore.developerMode) {
      void enableDeveloperMode();
    }
  });
}

// 仅在打包版本禁用 WebView 默认右键菜单;dev 保留以便右键检查元素调试。
// import.meta.env.DEV 由 Vite 静态替换,生产构建中此分支整体被消除,无运行时代价。
if (!import.meta.env.DEV) {
  window.addEventListener("contextmenu", (e) => e.preventDefault());
}

if (import.meta.env.MODE === "desktop-bench" && getCurrentWindow().label === "main") {
  void import("./desktop-bench").then(({ run }) => run(router));
}
