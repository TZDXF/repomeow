import { workbenchRoot } from "./workbench";
import { ref } from "vue";
import { defineStore } from "pinia";
import { emit } from "@tauri-apps/api/event";
import { load, type Store } from "@tauri-apps/plugin-store";
import { join } from "@tauri-apps/api/path";
import { cmd } from "@/lib/tauri";
import { syncAppMenuLanguage } from "@/lib/app-menu";
import { setI18nLocale, type SupportedLocale } from "@/i18n";
import { isOpenWithId, normalizeOpenWithOrder } from "@/lib/open-with";
import { DEFAULT_UI_ZOOM_PERCENT, clampUiZoomPercent, parseUiZoomPercent } from "@/lib/zoom";
import type { CustomOpenWith, JdkConfig, OpenWithId } from "@/types";

/** 主题相关设置变更的跨窗口广播:通知托盘弹窗等其它窗口同步重渲自身 DOM */
const THEME_CHANGED_EVENT = "settings://theme-changed",
  /** 打开方式(排序 + 默认项)变更的跨窗口广播:各 webview 的 Pinia store 与 localStorage 读写互不可见 */
  OPEN_WITH_CHANGED_EVENT = "settings://open-with-changed";

export type ThemeMode = "system" | "light" | "dark";
export type ThemeSkin = "default" | "island" | "pixel" | "glassmorphism";
export type MdTheme = "default" | "github" | "notion" | "serif";
export type Language = SupportedLocale;
export type ProjectsViewMode = "compact" | "grid";
export type ProjectsSortKey = "name" | "updated" | "created" | "recent" | "frequency";
/** 关闭主窗口行为:tray = 最小化到系统托盘,exit = 直接退出 */
export type CloseAction = "tray" | "exit";
/** 执行命令的终端(仅 Windows 生效;该键同时被 Rust 侧 spawn_terminal 经 read_setting_string 读取) */
export type TerminalKind = "cmd" | "powershell" | "gitbash";
/** macOS 终端应用(与 Windows 的 shell 选择是两个维度,不共用 TerminalKind) */
export type MacTerminalApp = "terminal" | "iterm" | "warp" | "ghostty";
const MAC_TERMINAL_APPS: readonly MacTerminalApp[] = ["terminal", "iterm", "warp", "ghostty"];
// Resolve through Rust so REPOMEOW_DATA_DIR also isolates plugin-store.
const STORE_FILE = "settings.json",
  /** 打开方式列表顺序的 localStorage 键(纯 UI 偏好,不进 settings.json) */
  OPEN_WITH_ORDER_CACHE_KEY = "repomeow:open-with-order",
  /** JDK 配置三键的 localStorage 键(开发环境偏好,不进 settings.json;settings.json 里的历史数据不迁移) */
  JDK_LIST_CACHE_KEY = "repomeow:jdk-list",
  DEFAULT_JDK_CACHE_KEY = "repomeow:default-jdk-id",
  PROJECT_JDK_MAP_CACHE_KEY = "repomeow:project-jdk-map";

/** 从 localStorage 读 JSON;缺失/不可用/非法时返回 undefined,由调用方回退默认值 */
function readLocalJson(key: string): unknown {
  try {
    const raw = window.localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as unknown) : undefined;
  } catch {
    return undefined;
  }
}

/** 把值序列化写入 localStorage;不可用时静默降级(本次会话内仍生效,重启后回退默认) */
function persistLocalJson(key: string, value: unknown) {
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* localStorage 不可用时静默降级 */
  }
}

// AI 接入配置(多厂商/模型/问答偏好)已迁移到独立文件 ai-config.json,
// 经 stores/ai-config.ts 读写;此处仅保留与厂商无关的并发上限。

export const useSettingsStore = defineStore("settings", () => {
  const theme = ref<ThemeMode>("system"),
    themeSkin = ref<ThemeSkin>("default"),
    mdTheme = ref<MdTheme>("default"),
    language = ref<Language>("zh-CN"),
    /** 用户配置的外部打开方式。 */
    customOpenWith = ref<CustomOpenWith[]>([]),
    defaultOpenWith = ref<OpenWithId>("explorer"),
    /** 打开方式列表顺序(设置页可拖拽调整,下拉菜单同步遵循) */
    openWithOrder = ref<OpenWithId[]>(normalizeOpenWithOrder([], customOpenWith.value)),
    /** AI 调用并发上限(1-5),适用于批量生成报告等所有 AI 请求场景 */
    aiConcurrency = ref(2),
    /** 项目列表视图模式(compact / grid / table) */
    projectsViewMode = ref<ProjectsViewMode>("compact"),
    /** 项目列表排序方式 */
    projectsSortKey = ref<ProjectsSortKey>("name"),
    /** 启动时自动检查更新 */
    autoCheckUpdate = ref(true),
    /** 开发者模式(默认关闭):F12 切换 DevTools + Ctrl+Shift+E 元素源码选取 */
    developerMode = ref(false),
    /**
     * Wiki 自动增量更新全局开关(默认关闭):打开 = 所有项目都参与自动增量更新
     * (项目勾选被忽略并在 UI 禁用);关闭 = 仅项目勾选了的参与
     * (projects 表 wiki_auto_update)
     */
    wikiAutoUpdate = ref(false),
    // 仅控制资源列表/标签中 Agent 的显隐与排序,不限制在 Agent 页查看和管理其资源,不影响 ACP 或已落盘配置。
    hiddenResourceAgents = ref<string[]>([]),
    resourceAgentOrder = ref<string[]>([]),
    /** 关闭主窗口行为(默认最小化到托盘) */
    closeAction = ref<CloseAction>("tray"),
    /** 执行命令的终端(默认 cmd,仅 Windows 生效;内嵌终端共用同一 shell 选择) */
    terminal = ref<TerminalKind>("cmd"),
    /** macOS 在系统终端打开项目时用的终端应用(仅 macOS 生效;该键被 Rust 读取) */
    macTerminal = ref<MacTerminalApp>("terminal"),
    /** 启用 GitHub CLI(gh)作为「账号仓库」的虚拟账号来源(默认关闭,opt-in) */
    enableGhCli = ref(false),
    enableGlabCli = ref(false),
    /** 新建 worktree 的默认目录模板:支持 {branch} 占位符与相对路径(相对主工作区根解析) */
    worktreeDirTemplate = ref(".worktrees/{branch}"),
    /** 用户登记的 JDK 列表(开发环境配置,Spring Boot 运行按项目选用) */
    jdkList = ref<JdkConfig[]>([]),
    /** 默认 JDK 的 id(项目未单独选择时使用;空 = 不注入,走系统 PATH) */
    defaultJdkId = ref(""),
    /** 按项目选择的 JDK(projectId -> jdk id;缺省 = 跟随默认 JDK) */
    projectJdkMap = ref<Record<string, string>>({}),
    /** 整页界面缩放百分比(50–200,步长 10,默认 100);权威来源是 settings.json */
    uiZoomPercent = ref<number>(DEFAULT_UI_ZOOM_PERCENT);

  let fileStore: Store | null = null,
    initPromise: Promise<void> | null = null;

  const systemDark = window.matchMedia("(prefers-color-scheme: dark)");

  // 将主题相关键镜像到 localStorage,供 index.html 内联脚本在首帧绘制前同步读取,
  // 避免异步加载 settings.json 期间的主题闪烁。权威来源仍是 tauri-plugin-store。
  function syncThemeCache() {
    try {
      window.localStorage.setItem(
        "repomeow:theme-cache",
        JSON.stringify({
          theme: theme.value,
          themeSkin: themeSkin.value,
          mdTheme: mdTheme.value,
        }),
      );
    } catch {
      /* localStorage 不可用时静默降级:首屏可能仍闪烁一次,不影响功能 */
    }
  }

  function applyTheme() {
    const dark = theme.value === "dark" || (theme.value === "system" && systemDark.matches),
      root = document.documentElement;
    root.classList.toggle("dark", dark);
    if (themeSkin.value === "default") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", themeSkin.value);
    }
    syncThemeCache();
  }

  function applyMdTheme() {
    const root = document.documentElement;
    if (mdTheme.value === "default") {
      root.removeAttribute("data-md-theme");
    } else {
      root.setAttribute("data-md-theme", mdTheme.value);
    }
    syncThemeCache();
  }

  function onSystemThemeChange() {
    if (theme.value === "system") {
      applyTheme();
    }
  }

  /**
   * 同步其他窗口广播过来的最新主题值,覆盖本地 ref 后重新 apply 到 DOM。
   * 用于托盘弹窗跟随主窗口的主题切换(各 webview 的 Pinia store 互相独立,
   * 仅靠 init 时从 settings.json 读一次,后续主窗口改了不会自动同步)。
   */
  function syncThemeFromExternal(snapshot: { theme: string; themeSkin: string; mdTheme: string }) {
    if (snapshot.theme === "light" || snapshot.theme === "dark" || snapshot.theme === "system") {
      theme.value = snapshot.theme;
    }
    if (
      snapshot.themeSkin === "default" ||
      snapshot.themeSkin === "island" ||
      snapshot.themeSkin === "pixel" ||
      snapshot.themeSkin === "glassmorphism"
    ) {
      themeSkin.value = snapshot.themeSkin;
    }
    if (
      snapshot.mdTheme === "default" ||
      snapshot.mdTheme === "github" ||
      snapshot.mdTheme === "notion" ||
      snapshot.mdTheme === "serif"
    ) {
      mdTheme.value = snapshot.mdTheme;
    }
    applyTheme();
    applyMdTheme();
  }

  function normalizeCustomOpenWith(saved: unknown): CustomOpenWith[] {
    if (typeof saved === "string") {
      try {
        return normalizeCustomOpenWith(JSON.parse(saved));
      } catch {
        return [];
      }
    }
    if (!Array.isArray(saved)) {
      return [];
    }
    const ids = new Set<string>();
    return saved.flatMap((item) => {
      if (
        !item ||
        typeof item !== "object" ||
        !("id" in item) ||
        !("name" in item) ||
        !("command" in item) ||
        !("icon" in item) ||
        typeof item.id !== "string" ||
        typeof item.name !== "string" ||
        typeof item.command !== "string" ||
        typeof item.icon !== "string" ||
        !item.id.trim() ||
        !item.name.trim() ||
        !item.command.trim() ||
        ids.has(item.id)
      ) {
        return [];
      }
      ids.add(item.id);
      return [
        {
          id: item.id,
          name: item.name.trim(),
          command: item.command.trim(),
          icon: item.icon,
        },
      ];
    });
  }

  /** 解析持久化的 JDK 列表:逐字段校验,按 id 与路径去重 */
  function normalizeJdkList(saved: unknown): JdkConfig[] {
    if (typeof saved === "string") {
      try {
        return normalizeJdkList(JSON.parse(saved));
      } catch {
        return [];
      }
    }
    if (!Array.isArray(saved)) {
      return [];
    }
    const ids = new Set<string>(),
      paths = new Set<string>();
    return saved.flatMap((item) => {
      if (
        !item ||
        typeof item !== "object" ||
        !("id" in item) ||
        !("name" in item) ||
        !("path" in item) ||
        typeof item.id !== "string" ||
        typeof item.name !== "string" ||
        typeof item.path !== "string" ||
        !item.id.trim() ||
        !item.name.trim() ||
        !item.path.trim() ||
        ids.has(item.id) ||
        paths.has(item.path)
      ) {
        return [];
      }
      ids.add(item.id);
      paths.add(item.path);
      return [{ id: item.id, name: item.name.trim(), path: item.path.trim() }];
    });
  }

  /** 解析持久化的按项目 JDK 选择:仅保留 projectId -> jdkId 的字符串映射 */
  function normalizeProjectJdkMap(saved: unknown): Record<string, string> {
    if (typeof saved === "string") {
      try {
        return normalizeProjectJdkMap(JSON.parse(saved));
      } catch {
        return {};
      }
    }
    if (!saved || typeof saved !== "object" || Array.isArray(saved)) {
      return {};
    }
    return Object.fromEntries(
      Object.entries(saved as Record<string, unknown>).flatMap(([k, v]) =>
        typeof v === "string" && v.trim() ? [[k, v] as const] : [],
      ),
    );
  }

  /** 把当前打开方式顺序写入 localStorage(设置页拖拽排序与外部同步共用) */
  function persistOpenWithOrderCache() {
    try {
      window.localStorage.setItem(OPEN_WITH_ORDER_CACHE_KEY, JSON.stringify(openWithOrder.value));
    } catch {
      /* localStorage 不可用时静默降级:本次会话内顺序仍生效 */
    }
  }

  /** 从 localStorage 重读打开方式顺序(init 与托盘弹窗刷新兜底共用) */
  function reloadOpenWithOrderCache() {
    try {
      const raw = window.localStorage.getItem(OPEN_WITH_ORDER_CACHE_KEY);
      if (raw) {
        const parsed: unknown = JSON.parse(raw);
        openWithOrder.value = normalizeOpenWithOrder(
          Array.isArray(parsed) ? parsed : [],
          customOpenWith.value,
        );
      }
    } catch {
      /* localStorage 不可用或 JSON 非法时保持当前顺序 */
    }
  }

  /**
   * 同步其他窗口广播过来的打开方式快照(自定义项 + 排序 + 默认项),覆盖本地 ref 并镜像到 localStorage。
   * 各 webview 的 Pinia store 互相独立,浏览器 storage 事件也不跨 Tauri 窗口派发,
   * 主窗口在设置页调整后,托盘弹窗只能靠这条广播保持一致。
   */
  function syncOpenWithFromExternal(snapshot: {
    customOpenWith: unknown;
    order: unknown;
    defaultOpenWith: unknown;
  }) {
    customOpenWith.value = normalizeCustomOpenWith(snapshot.customOpenWith);
    if (Array.isArray(snapshot.order)) {
      openWithOrder.value = normalizeOpenWithOrder(snapshot.order, customOpenWith.value);
      persistOpenWithOrderCache();
    }
    if (isOpenWithId(snapshot.defaultOpenWith, customOpenWith.value)) {
      defaultOpenWith.value = snapshot.defaultOpenWith;
    } else {
      defaultOpenWith.value = "explorer";
    }
  }

  /**
   * 从持久层重读打开方式设置(localStorage 顺序 + settings.json 默认项)。
   * 托盘弹窗每次显示时调用,兜底广播注册前错过的变更。
   */
  async function reloadOpenWith() {
    const savedCustom = await fileStore?.get<unknown>("customOpenWith");
    customOpenWith.value = normalizeCustomOpenWith(savedCustom);
    reloadOpenWithOrderCache();
    const saved = await fileStore?.get<string>("defaultOpenWith");
    if (isOpenWithId(saved, customOpenWith.value)) {
      defaultOpenWith.value = saved;
    } else {
      defaultOpenWith.value = "explorer";
    }
  }

  /**
   * 从 localStorage 重读 JDK 配置三键,托盘弹窗每次显示时的兜底:
   * localStorage 数据跨 webview 共享但 storage 事件不跨 Tauri 窗口派发,
   * 主窗口改过 JDK 后,托盘 webview 内的 store 实例需在此补读才能解析到最新 JAVA_HOME。
   */
  function reloadJdkConfig() {
    jdkList.value = normalizeJdkList(readLocalJson(JDK_LIST_CACHE_KEY));
    const savedDefault = readLocalJson(DEFAULT_JDK_CACHE_KEY);
    defaultJdkId.value =
      typeof savedDefault === "string" && jdkList.value.some((j) => j.id === savedDefault)
        ? savedDefault
        : "";
    projectJdkMap.value = normalizeProjectJdkMap(readLocalJson(PROJECT_JDK_MAP_CACHE_KEY));
  }

  // ── lifecycle ─────────────────────────────────────────────

  function init(): Promise<void> {
    // main.ts(开发者模式读取)与 App.vue 可能并发触发:共享同一 Promise,
    // 保证等待方拿到的是加载完成后的结果,而非「已初始化」的空跑
    initPromise ??= doInit();
    return initPromise;
  }

  async function doInit() {
    workbenchRoot.value = await cmd<string>("get_app_data_dir");
    fileStore = await load(await join(workbenchRoot.value, STORE_FILE), {
      defaults: {
        theme: "system",
        themeSkin: "default",
        mdTheme: "default",
        language: "zh-CN",
        defaultOpenWith: "explorer",
        customOpenWith: "[]",
        aiConcurrency: "2",
        projectsViewMode: "compact",
        projectsSortKey: "name",
        autoCheckUpdate: "true",
        wikiAutoUpdate: "false",
        closeAction: "tray",
        terminal: "cmd",
        enableGhCli: "false",
        enableGlabCli: "false",
        worktreeDirTemplate: ".worktrees/{branch}",
        developerMode: "false",
        uiZoomPercent: String(DEFAULT_UI_ZOOM_PERCENT),
      },
    });
    const savedTheme = await fileStore.get<ThemeMode>("theme");
    if (savedTheme === "light" || savedTheme === "dark" || savedTheme === "system") {
      theme.value = savedTheme;
    }
    const savedSkin = await fileStore.get<ThemeSkin>("themeSkin");
    if (
      savedSkin === "default" ||
      savedSkin === "island" ||
      savedSkin === "pixel" ||
      savedSkin === "glassmorphism"
    ) {
      themeSkin.value = savedSkin;
    }
    const savedMdTheme = await fileStore.get<MdTheme>("mdTheme");
    if (
      savedMdTheme === "default" ||
      savedMdTheme === "github" ||
      savedMdTheme === "notion" ||
      savedMdTheme === "serif"
    ) {
      mdTheme.value = savedMdTheme;
    }
    const savedLanguage = await fileStore.get<Language>("language");
    if (savedLanguage === "zh-CN" || savedLanguage === "en-US") {
      language.value = savedLanguage;
      setI18nLocale(savedLanguage);
    }
    const savedCustomOpenWith = await fileStore.get<unknown>("customOpenWith");
    customOpenWith.value = normalizeCustomOpenWith(savedCustomOpenWith);
    const savedOpenWith = await fileStore.get<string>("defaultOpenWith");
    if (isOpenWithId(savedOpenWith, customOpenWith.value)) {
      defaultOpenWith.value = savedOpenWith;
    }
    // 打开方式排序:localStorage 里的 JSON 数组,过滤已删除项并补齐新增项,非法值回退默认顺序
    reloadOpenWithOrderCache();
    // 并发上限存为字符串,解析后限制在 1-5,非法值回退默认 2
    const savedConcurrency = await fileStore.get<string>("aiConcurrency");
    if (typeof savedConcurrency === "string") {
      const n = Number.parseInt(savedConcurrency, 10);
      if (Number.isFinite(n)) {
        aiConcurrency.value = Math.min(5, Math.max(1, n));
      }
    }
    // 视图模式:白名单校验,非法值回退 compact
    const savedViewMode = await fileStore.get<string>("projectsViewMode");
    projectsViewMode.value = savedViewMode === "grid" ? "grid" : "compact";
    // 排序键:白名单校验,非法值回退 name
    const savedSortKey = await fileStore.get<ProjectsSortKey>("projectsSortKey");
    if (
      savedSortKey === "recent" ||
      savedSortKey === "frequency" ||
      savedSortKey === "name" ||
      savedSortKey === "updated" ||
      savedSortKey === "created"
    ) {
      projectsSortKey.value = savedSortKey;
    }
    // 自动检查更新:存为字符串 "true"/"false",非法值回退 true
    const savedAutoCheckUpdate = await fileStore.get<string>("autoCheckUpdate");
    if (savedAutoCheckUpdate === "true" || savedAutoCheckUpdate === "false") {
      autoCheckUpdate.value = savedAutoCheckUpdate === "true";
    }
    // 开发者模式开关:存为字符串 "true"/"false",非法值回退 false
    const savedDeveloperMode = await fileStore.get<string>("developerMode");
    if (savedDeveloperMode === "true" || savedDeveloperMode === "false") {
      developerMode.value = savedDeveloperMode === "true";
    }
    // 界面缩放百分比:非法/越界值由 parseUiZoomPercent 回退 100 并夹取到 50–200
    uiZoomPercent.value = parseUiZoomPercent(await fileStore.get<unknown>("uiZoomPercent"));
    // Wiki 自动增量更新开关:存为字符串 "true"/"false",非法值回退 false
    const hiddenAgents = await fileStore.get<unknown>("hiddenResourceAgents");
    if (Array.isArray(hiddenAgents)) {
      hiddenResourceAgents.value = [
        ...new Set(hiddenAgents.filter((id): id is string => typeof id === "string")),
      ];
    }
    const agentOrder = await fileStore.get<unknown>("resourceAgentOrder");
    if (Array.isArray(agentOrder)) {
      resourceAgentOrder.value = [
        ...new Set(agentOrder.filter((id): id is string => typeof id === "string")),
      ];
    }
    const savedWikiAutoUpdate = await fileStore.get<string>("wikiAutoUpdate");
    if (savedWikiAutoUpdate === "true" || savedWikiAutoUpdate === "false") {
      wikiAutoUpdate.value = savedWikiAutoUpdate === "true";
    }
    // 关闭行为:白名单校验,非法值回退 tray(该键同时被 Rust 侧 on_window_event 读取)
    const savedCloseAction = await fileStore.get<CloseAction>("closeAction");
    if (savedCloseAction === "tray" || savedCloseAction === "exit") {
      closeAction.value = savedCloseAction;
    }
    // 执行命令的终端:白名单校验,非法值回退 cmd(该键同时被 Rust 侧 spawn_terminal 读取)
    const savedMacTerminal = await fileStore.get<MacTerminalApp>("macTerminal");
    if (savedMacTerminal && MAC_TERMINAL_APPS.includes(savedMacTerminal)) {
      macTerminal.value = savedMacTerminal;
    }
    const savedTerminal = await fileStore.get<TerminalKind>("terminal");
    if (savedTerminal === "cmd" || savedTerminal === "powershell" || savedTerminal === "gitbash") {
      terminal.value = savedTerminal;
    }
    // GitHub CLI 集成开关:存为字符串 "true"/"false",非法值回退 false
    enableGlabCli.value = (await fileStore.get<string>("enableGlabCli")) === "true";
    const savedEnableGhCli = await fileStore.get<string>("enableGhCli");
    if (savedEnableGhCli === "true" || savedEnableGhCli === "false") {
      enableGhCli.value = savedEnableGhCli === "true";
    }
    // worktree 默认目录模板:自由文本,trim 后非空才采用
    const savedWorktreeDir = await fileStore.get<string>("worktreeDirTemplate");
    if (typeof savedWorktreeDir === "string" && savedWorktreeDir.trim()) {
      worktreeDirTemplate.value = savedWorktreeDir.trim();
    }
    // JDK 配置存 localStorage,不进 settings.json(历史 settings.json 数据不迁移);
    // 默认项引用了不存在的 id 时回退空
    jdkList.value = normalizeJdkList(readLocalJson(JDK_LIST_CACHE_KEY));
    const savedDefaultJdk = readLocalJson(DEFAULT_JDK_CACHE_KEY);
    if (
      typeof savedDefaultJdk === "string" &&
      jdkList.value.some((j) => j.id === savedDefaultJdk)
    ) {
      defaultJdkId.value = savedDefaultJdk;
    }
    projectJdkMap.value = normalizeProjectJdkMap(readLocalJson(PROJECT_JDK_MAP_CACHE_KEY));
    applyTheme();
    applyMdTheme();
    systemDark.addEventListener("change", onSystemThemeChange);
  }

  async function persist(key: string, value: unknown) {
    if (!fileStore) {
      return;
    }
    await fileStore.set(key, value);
    await fileStore.save();
  }

  async function setTheme(value: ThemeMode) {
    theme.value = value;
    applyTheme();
    await persist("theme", value);
    // 带全量主题快照:接收方(托盘弹窗等独立 webview 窗口)的 store 是另一实例,
    // 不会自动同步这边的 ref,必须把最新三项一起发过去,接收方覆盖本地 ref 后再 apply
    await emit(THEME_CHANGED_EVENT, {
      theme: theme.value,
      themeSkin: themeSkin.value,
      mdTheme: mdTheme.value,
    });
  }

  async function setThemeSkin(value: ThemeSkin) {
    themeSkin.value = value;
    applyTheme();
    await persist("themeSkin", value);
    await emit(THEME_CHANGED_EVENT, {
      theme: theme.value,
      themeSkin: themeSkin.value,
      mdTheme: mdTheme.value,
    });
  }

  async function setMdTheme(value: MdTheme) {
    mdTheme.value = value;
    applyMdTheme();
    await persist("mdTheme", value);
    await emit(THEME_CHANGED_EVENT, {
      theme: theme.value,
      themeSkin: themeSkin.value,
      mdTheme: mdTheme.value,
    });
  }

  async function setLanguage(value: Language) {
    language.value = value;
    setI18nLocale(value);
    await persist("language", value);
    await syncAppMenuLanguage(value);
  }

  /** 打开方式变更广播:带全量快照(自定义项 + 排序 + 默认项),接收方无需再读持久层 */
  async function emitOpenWithChanged() {
    await emit(OPEN_WITH_CHANGED_EVENT, {
      customOpenWith: customOpenWith.value,
      order: openWithOrder.value,
      defaultOpenWith: defaultOpenWith.value,
    });
  }

  async function setDefaultOpenWith(value: OpenWithId) {
    if (!isOpenWithId(value, customOpenWith.value)) {
      return;
    }
    defaultOpenWith.value = value;
    await persist("defaultOpenWith", value);
    await emitOpenWithChanged();
  }

  async function setOpenWithOrder(value: OpenWithId[]) {
    openWithOrder.value = normalizeOpenWithOrder(value, customOpenWith.value);
    persistOpenWithOrderCache();
    await emitOpenWithChanged();
  }

  async function saveCustomOpenWith(value: CustomOpenWith) {
    const next = {
      id: value.id,
      name: value.name.trim(),
      command: value.command.trim(),
      icon: value.icon,
    };
    if (!next.id || !next.name || !next.command) {
      return;
    }
    const existing = customOpenWith.value.findIndex((option) => option.id === next.id);
    if (existing === -1) {
      customOpenWith.value = [...customOpenWith.value, next];
    } else {
      customOpenWith.value = customOpenWith.value.map((option, index) =>
        index === existing ? next : option,
      );
    }
    openWithOrder.value = normalizeOpenWithOrder(openWithOrder.value, customOpenWith.value);
    persistOpenWithOrderCache();
    await persist("customOpenWith", JSON.stringify(customOpenWith.value));
    await emitOpenWithChanged();
  }

  async function removeCustomOpenWith(id: string) {
    if (!customOpenWith.value.some((option) => option.id === id)) {
      return;
    }
    const customId = `custom:${id}` as const;
    customOpenWith.value = customOpenWith.value.filter((option) => option.id !== id);
    openWithOrder.value = normalizeOpenWithOrder(openWithOrder.value, customOpenWith.value);
    if (defaultOpenWith.value === customId) {
      defaultOpenWith.value = "explorer";
      await persist("defaultOpenWith", defaultOpenWith.value);
    }
    persistOpenWithOrderCache();
    await persist("customOpenWith", JSON.stringify(customOpenWith.value));
    await emitOpenWithChanged();
  }

  async function setAiConcurrency(value: number) {
    const n = Math.min(5, Math.max(1, Math.round(value)));
    aiConcurrency.value = n;
    await persist("aiConcurrency", String(n));
  }

  async function setProjectsViewMode(value: ProjectsViewMode) {
    if (value !== "compact" && value !== "grid") {
      return;
    }
    projectsViewMode.value = value;
    await persist("projectsViewMode", value);
  }

  async function setProjectsSortKey(value: ProjectsSortKey) {
    if (
      value !== "recent" &&
      value !== "frequency" &&
      value !== "name" &&
      value !== "updated" &&
      value !== "created"
    ) {
      return;
    }
    projectsSortKey.value = value;
    await persist("projectsSortKey", value);
  }

  async function setAutoCheckUpdate(value: boolean) {
    autoCheckUpdate.value = value;
    await persist("autoCheckUpdate", String(value));
  }

  async function setDeveloperMode(value: boolean) {
    developerMode.value = value;
    await persist("developerMode", String(value));
  }

  /** 设置整页缩放百分比(夹取到 50–200 并吸附步长);供快捷键与设置页共用 */
  async function setUiZoomPercent(value: number) {
    const next = clampUiZoomPercent(value);
    if (next === uiZoomPercent.value) {
      return;
    }
    uiZoomPercent.value = next;
    await persist("uiZoomPercent", String(next));
  }

  async function setWikiAutoUpdate(value: boolean) {
    wikiAutoUpdate.value = value;
    await persist("wikiAutoUpdate", String(value));
  }

  async function setHiddenResourceAgents(ids: string[]) {
    const next = [...new Set(ids)];
    await persist("hiddenResourceAgents", next);
    hiddenResourceAgents.value = next;
  }

  async function setResourceAgentOrder(ids: string[]) {
    const next = [...new Set(ids)];
    await persist("resourceAgentOrder", next);
    resourceAgentOrder.value = next;
  }

  async function setCloseAction(value: CloseAction) {
    if (value !== "tray" && value !== "exit") {
      return;
    }
    closeAction.value = value;
    await persist("closeAction", value);
  }

  async function setMacTerminal(value: MacTerminalApp) {
    if (!MAC_TERMINAL_APPS.includes(value)) {
      return;
    }
    macTerminal.value = value;
    await persist("macTerminal", value);
  }

  async function setTerminal(value: TerminalKind) {
    if (value !== "cmd" && value !== "powershell" && value !== "gitbash") {
      return;
    }
    terminal.value = value;
    await persist("terminal", value);
  }

  async function setEnableGlabCli(value: boolean) {
    enableGlabCli.value = value;
    await persist("enableGlabCli", String(value));
  }

  async function setEnableGhCli(value: boolean) {
    enableGhCli.value = value;
    await persist("enableGhCli", String(value));
  }

  async function setWorktreeDirTemplate(value: string) {
    const v = value.trim();
    if (!v) {
      return;
    }
    worktreeDirTemplate.value = v;
    await persist("worktreeDirTemplate", v);
  }

  // ── 开发环境(JDK) ────────────────────────────────────────────

  /** 把 JDK 配置三键统一写入 localStorage(任一键变更后调用) */
  function persistJdkCache() {
    persistLocalJson(JDK_LIST_CACHE_KEY, jdkList.value);
    persistLocalJson(DEFAULT_JDK_CACHE_KEY, defaultJdkId.value);
    persistLocalJson(PROJECT_JDK_MAP_CACHE_KEY, projectJdkMap.value);
  }

  /** 新增或更新一个 JDK(按 id upsert,路径去重);首个条目自动成为默认 */
  async function saveJdk(value: JdkConfig) {
    const next = { id: value.id, name: value.name.trim(), path: value.path.trim() };
    if (!next.id || !next.name || !next.path) {
      return;
    }
    if (jdkList.value.some((j) => j.path === next.path && j.id !== next.id)) {
      return;
    }
    const existing = jdkList.value.findIndex((j) => j.id === next.id);
    if (existing === -1) {
      jdkList.value = [...jdkList.value, next];
      if (!defaultJdkId.value) {
        defaultJdkId.value = next.id;
      }
    } else {
      jdkList.value = jdkList.value.map((j, i) => (i === existing ? next : j));
    }
    persistJdkCache();
  }

  /** 批量追加 JDK(自动探测用):过滤已存在路径后追加,单次落库;返回实际新增数 */
  async function addJdks(jdks: JdkConfig[]) {
    const known = new Set(jdkList.value.map((j) => j.path.toLowerCase())),
      additions: JdkConfig[] = [];
    for (const jdk of jdks) {
      const next = { id: jdk.id, name: jdk.name.trim(), path: jdk.path.trim() },
        key = next.path.toLowerCase();
      if (!next.id || !next.name || !next.path || known.has(key)) {
        continue;
      }
      known.add(key);
      additions.push(next);
    }
    if (!additions.length) {
      return 0;
    }
    jdkList.value = [...jdkList.value, ...additions];
    if (!defaultJdkId.value) {
      defaultJdkId.value = additions[0].id;
    }
    persistJdkCache();
    return additions.length;
  }

  /** 删除 JDK:若为默认项则回退到首个剩余项;同时清理引用它的项目选择 */
  async function removeJdk(id: string) {
    if (!jdkList.value.some((j) => j.id === id)) {
      return;
    }
    jdkList.value = jdkList.value.filter((j) => j.id !== id);
    if (defaultJdkId.value === id) {
      defaultJdkId.value = jdkList.value[0]?.id ?? "";
    }
    if (Object.values(projectJdkMap.value).includes(id)) {
      projectJdkMap.value = Object.fromEntries(
        Object.entries(projectJdkMap.value).filter(([, v]) => v !== id),
      );
    }
    persistJdkCache();
  }

  async function setDefaultJdk(id: string) {
    if (!jdkList.value.some((j) => j.id === id)) {
      return;
    }
    defaultJdkId.value = id;
    persistJdkCache();
  }

  /** 设置/清除按项目选择的 JDK(jdkId 为空 = 跟随默认 JDK);projectId 接受项目 id(number) */
  async function setProjectJdk(projectId: string | number, jdkId: string) {
    const key = String(projectId);
    if (!key) {
      return;
    }
    if (jdkId) {
      if (!jdkList.value.some((j) => j.id === jdkId)) {
        return;
      }
      projectJdkMap.value = { ...projectJdkMap.value, [key]: jdkId };
    } else {
      const rest = { ...projectJdkMap.value };
      delete rest[key];
      projectJdkMap.value = rest;
    }
    persistJdkCache();
  }

  return {
    theme,
    themeSkin,
    mdTheme,
    language,
    customOpenWith,
    defaultOpenWith,
    openWithOrder,
    aiConcurrency,
    projectsViewMode,
    projectsSortKey,
    autoCheckUpdate,
    developerMode,
    uiZoomPercent,
    wikiAutoUpdate,
    hiddenResourceAgents,
    resourceAgentOrder,
    setHiddenResourceAgents,
    setResourceAgentOrder,
    closeAction,
    terminal,
    macTerminal,
    enableGhCli,
    enableGlabCli,
    worktreeDirTemplate,
    jdkList,
    defaultJdkId,
    projectJdkMap,
    init,
    applyTheme,
    applyMdTheme,
    syncThemeFromExternal,
    syncOpenWithFromExternal,
    reloadOpenWith,
    reloadJdkConfig,
    setTheme,
    setThemeSkin,
    setMdTheme,
    setLanguage,
    setDefaultOpenWith,
    setOpenWithOrder,
    saveCustomOpenWith,
    removeCustomOpenWith,
    setAiConcurrency,
    setProjectsViewMode,
    setProjectsSortKey,
    setAutoCheckUpdate,
    setDeveloperMode,
    setUiZoomPercent,
    setWikiAutoUpdate,
    setCloseAction,
    setTerminal,
    setMacTerminal,
    setEnableGhCli,
    setEnableGlabCli,
    setWorktreeDirTemplate,
    saveJdk,
    addJdks,
    removeJdk,
    setDefaultJdk,
    setProjectJdk,
  };
});
