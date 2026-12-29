# AGENTS.md

本文件供编码代理快速了解本仓库的工作方式，只记录从代码中不易直接看出的约定。

## 执行权限

- 本项目允许编码代理执行完成任务所需的所有操作，包括文件读取、创建、修改、删除，命令执行、依赖安装、测试构建，以及 Git 提交、推送、合并和发布。
- 执行操作无需额外申请权限或逐项确认，按用户目标直接推进并完成验证。

## 项目概述

**RepoMeow(喵库)**:Tauri 2 + Vue 3 + TypeScript 桌面应用(版本以 `package.json` 与 `src-tauri/Cargo.toml` 为准),本地开发项目管理中心。功能包括:项目登记/归档、npm scripts 与自定义命令执行、Docker compose 服务管理、Git 状态与写操作(提交/拉取/推送/分支切换)、README Markdown 渲染、Wiki 生成、项目 AI 问答(chat)、AI 资源库、定时报告、标签、多编辑器打开、系统托盘。

- 包管理器:**pnpm 11.10.0**(存在 `pnpm-lock.yaml` / `pnpm-workspace.yaml`,勿用 npm);Node 为 `^20.19.0 || >=22.12.0`(`package.json` engines 与 Vite 8 一致,CI 使用 22)。
- 主要平台:Windows 本地开发为主;release.yml 以四 job 矩阵同时发布 Windows(NSIS)/ macOS(dmg,arm64+x64)/ Linux(deb+AppImage)。
- 提交信息:**gitmoji + conventional 前缀 + 中文**,单行详细描述,参考 `git log`(例:`🐛 fix(project-ai): 修复…——原因与方案;验证:oxlint / pnpm build 通过`)。

## 常用命令

| 命令 | 说明 |
| --- | --- |
| `pnpm start` | `tauri dev --config src-tauri/tauri.dev.conf.json`,完整桌面端开发(前端 + Rust);dev 用独立 identifier 以便与安装版同时运行(见关键规则 2) |
| `pnpm dev` | 仅 Vite 前端(端口 1420,见 `tauri.conf.json` devUrl) |
| `pnpm build` | `vue-tsc --noEmit && vite build` + 首屏入口 500 KiB 预算检查,**唯一的类型检查手段** |
| `pnpm build:desktop` | `tauri build` 打包(NSIS) |
| `pnpm lint` / `pnpm lint:fix` | `oxlint . --max-warnings=0` 静态检查 / 自动修复 |
| `pnpm format` / `pnpm format:check` | `oxfmt --write src/` 格式化 / 仅检查 |
| `pnpm test:unit` | `vitest run`(node 环境,仅 `src/**/*.test.ts`,无 setup 文件) |
| `pnpm cli:dev -- <args>` | 运行独立 console 目标 repomeow-cli(不开窗口) |
| `pnpm test:cli --exe <程序>` / `pnpm test:cli:shells --exe <程序>` | 跨平台 CLI 回归（PE console 与 `cmd.exe` 用例仅 Windows，非 Windows 也可传本机二进制跑）/ 固定调用 `powershell.exe` 与 `pwsh.exe` 的六组回归（Windows 专属），无额外解释器依赖 |
| `pnpm release:*` | `scripts/release/release.mjs` 本地发布调试(check/build/sign/latest/all/local) |

改动后建议验证:`pnpm lint` + `pnpm test:unit` + `pnpm build`;Rust 侧 `cargo check` / `cargo test`(在 `src-tauri/` 下)。Rust 侧另有 clippy 严格门禁:提交前在 `src-tauri/` 跑 `cargo clippy --locked --all-targets -- -D warnings`(`quality.yml` 的 Rust job 以同一命令卡 PR,0 warning 才通过;新 lint 需改代码或在单点 `#[allow]` 旁写明理由,不加全局 allow)。`quality.yml` 的 clippy 门禁跑在 `windows-latest`（位于 `cargo test --locked` 之前）;**macOS 本地也可复跑同一严格 clippy 命令**（Windows 专用 import、变量、枚举 variants 与函数已按平台收窄 `cfg`，见 `docs/build-and-test.md`「macOS 本地复跑」）,macOS 的 `quality.yml` job（`macOS tests`：push/同源 PR 跑在 self-hosted `[self-hosted, macOS, ARM64, mac-local]`，fork PR 跑在托管 `macos-15`）以串行 `cargo test --locked`（带 7 个 `--skip`）+ 前端门禁 + debug `repomeow-cli` 构建与 `scripts/test-cli.mjs` CLI 回归为 CI 门禁。引用 clippy 通过时须写明目标平台，不要凭平台臆断既有诊断数。GitHub Actions 有 `release.yml` 负责正式发布;`quality.yml` 的 **macOS tests** job 与 `Frontend quality`(ubuntu-latest)、`Rust tests`(windows-latest) 并行,macOS 本机复跑步骤、暂时跳过的用例与 `#[ignore]` 清单见 `docs/build-and-test.md`。

## 可选：Rust 构建缓存（Mr. Boxington / mbx）

`src-tauri` 的 Cargo 编译（`build` / `test` / `clippy`）可接入 [mbx](https://mr-boxington.jdx.dev) 本地缓存，跨 checkout 复用 rustc 产物；前端 pnpm 流程不受影响。**CI 不接入**：`quality.yml` 的 rust job 继续用 `swatinem/rust-cache`，本机缓存只服务本地开发。

1. 安装：按官方 installation 的 Windows x86-64 归档解压到 `%LOCALAPPDATA%\Programs\mbx` 并加入 `PATH`（校验 `SHA256SUMS`）。
2. `cache_dir` 必须与 target 目录**同处 ReFS 卷**（Dev Drive），否则还原退化为复制；在 `%APPDATA%\mbx\config.toml` 写 `cache_dir = 'D:\mbx-cache'`，或用 `MBX_CACHE_DIR`。同卷且可克隆时 `mbx doctor` 的 `restore` 行报 `cloning is supported`。
3. 显式跑（在 `src-tauri/` 下）：`mbx build --locked` / `mbx test --locked` / `mbx clippy --locked --all-targets`。首次构建可直接运行,无需额外准备二进制。
4. 让裸 `cargo` 也走缓存：`mbx setup` 安装 Cargo shim，再把 `%LOCALAPPDATA%\mbx\bin` 前置到 `PATH`。**是否真的路由到 shim 只能用 `mbx doctor` 判断**（`setup` 行报 `Cargo shim is active and current` 才算激活；报 `is current but not active` 并给出 `PATH` 实际解析到的 cargo 路径时未激活）。`mbx setup --status` 只校验安装物与相关配置是否存在/最新，**不检查 `PATH`**，不能据此判断实际 Cargo 路由。
5. `mbx setup` 除 Cargo shim 外还会写 rust-analyzer 用户级检查配置（`%APPDATA%\rust-analyzer\rust-analyzer.toml` 的 `check.overrideCommand`，该文件已有自己的 check 设置时不覆盖），让 IDE 检查也走缓存。若本机主动撤销了这条 IDE 配置，`mbx setup --status` 会以“rust-analyzer checks do not use mbx”退出 1，这只表示 IDE 检查未接入，**与 Cargo shim 是否在 `PATH` 激活无关**，两者不要混为一谈。
6. 首次构建会把 `src-tauri/target` 换成指向 `cache_dir/targets` 的 symlink，并由 mbx 自动写入 `.git/info/exclude`（`.gitignore` 的 `/target/` 匹配不到 symlink）。回收/清理：`mbx clean`（本 workspace）、`mbx cache stats` / `mbx stats` / `mbx gc`。

不提交 `.mbx.toml`：仓库需要的机器相关路径（`cache_dir`、`target.root`）属于全局配置，`.mbx.toml` 会拒绝；其余工作区策略（`incremental`、`share_workspace_root`、`scheduler.reserve_cpus` 等）在此仓库都用默认值更划算（`share_workspace_root` 会把源码路径写进占位符影响调试信息，`reserve_cpus` 会削减 CI 的编译并行度）。

## 架构与分层

```
src/                    Vue 3 前端(<script setup> SFC)
  views/                ProjectsHome / ProjectDetail / ProjectFiles / GitGraph
                        / ProjectWiki / ReportHistory / ResourceSkillPreview
                        / Settings / TrayPopup(托盘迷你弹窗)
  components/           TitleBar.vue 在顶层;ui/ 为 shadcn-vue(reka-ui)生成组件,勿手改(滚动容器用 common/ScrollArea.vue 包装组件,承载视口高度修复);
                        业务组件按域分目录:ai-elements / chat / common / files / git / icons
                        / java / markdown / open / project / report / scripts
                        / settings / tags / terminal / update / wiki
  composables/          组合式函数,部分按子域分目录(files/ git/ wiki/)
  stores/               Pinia:projects / settings / tags / wiki / chat / ai-config / terminal
                        / background-tasks / batch-report / pins / project-assets
                        / project-overview / jdk-install / update
  i18n/locales/         zh-CN.ts(默认)、en-US.ts(回退),locales.test.ts 校验两文件键对齐
  lib/                  前端工具库,单测与源文件同目录(*.test.ts)。要点:
                        tauri.ts(cmd<T> 前后端桥 + 错误码处理)、path.ts(路径归一化)、
                        format.ts(日期格式化,勿散写 toLocaleString)、
                        utils.ts(cn / copyToClipboard / debounce 带 cancel)、
                        touch-input.ts(触屏输入识别 + macOS 触摸拖窗,不依赖 Tauri API)
  router/               Vue Router
src-tauri/src/
  lib.rs                插件注册、Db 初始化、invoke_handler 命令清单、setup(后台任务)
  main.rs               入口:首参数命中内置子命令进 CLI,否则进 lib.rs 的 run()
  bin/repomeow-cli.rs    console CLI 入口(含 Windows release);与 GUI 共用 cli/ 分发
  data_sync.rs          CLI 写锁/持久化域版本、GUI 监视与调度/缓存失效
  commands/             Tauri 命令域。目录模块:account / agent / ai / chat / files / git
                        / hook(store/runner/actions/native,CLI 契约见 CLI.md 的 hook 节)
                        / java / notify / open / project / report / toolchain / wiki;
                        单文件:docker / editor_icon / hidden / cli / overview / pin
                        / prompt / scan / script / tag / usage / walk / window
  agent/                pi-agent-core 的 Rust 复刻:llm/(adapter + EventStream)、
                        harness/(session/compaction/tools/...)、chat_tools
  ai/                   AI 接入:catalog.rs + builtin_models.json(厂商/模型目录)、
                        sdk.rs、harness_support.rs、wiki_outline.rs、prompts/
  cli/                  内置 CLI(clap 子命令,JSON 输出;按域拆 *_tool.rs,技能文本在仓库根 skills/)
  scheduler/            调度引擎:calendar / config / execution / runtime
  service/              项目服务:跨 CLI/AI/GUI 共享的 PTY 长驻命令,独立隐藏 runner + 持久注册表与命令历史元数据 + 每代 2 MiB 内存环形输出缓冲(PTY 输出不落盘,重启/停止清空,自然退出约 30 秒尾部窗口)
  terminal_ipc.rs       CLI 终端控制与桌面进程的一次性 single-instance 握手
  db/                   rusqlite(全局 Mutex 单连接) + migrations.rs
  models.rs / error.rs  serde 结构;`AppError` 序列化为 `{ code, message }` 对象传前端
  path_util.rs          clean_str / to_forward_slash / repo_relative_str 路径归一化
  time_util.rs          now_ts 等时间戳统一入口(勿散写 chrono::Utc::now())
  background_task.rs    后台任务进度事件守卫(background://task-progress)
  tray.rs / workday.rs  系统托盘 + 迷你弹窗;chinese-days 节假日缓存
src-tauri/migrations/   SQL 迁移 NNN_name.sql(完整清单以该目录与 `db/migrations.rs` 为准)
scripts/                release/(发布流程)
```

## 关键规则

1. **新增 Rust 命令**:在 `commands/` 对应域实现(返回 `AppResult<T>`)后,必须在 `lib.rs` 的 `invoke_handler!` 注册;前端经 `cmd<T>("snake_case 名", { camelCase 参数 })` 调用(Tauri 自动映射参数名)。
2. **插件**(`Cargo.toml` + `lib.rs`):`tauri` 启用 `protocol-asset` / `tray-icon` / `image-png`;插件注册顺序:single-instance(**必须最先**,二次启动聚焦已有窗口)→ opener / dialog / store / notification / updater / process / autostart(自启附 `--autostart` 参数)。single-instance 在 Windows 上按 `tauri.conf.json` 的 `identifier` 派生判重 mutex,WebView2 用户数据目录同样按 identifier 落在 `%LOCALAPPDATA%`;dev 经 `tauri.dev.conf.json`(`pnpm start` 的 `--config` 参数,仅 dev 生效)覆盖为 `com.repomeow.dev`,使 dev 与安装版可同时运行,发布构建不经过该文件、identifier 保持 `com.repomeow.desktop`。
3. **数据库**:SQLite 默认位于 `~/.repomeow/projects.db`（随 `REPOMEOW_DATA_DIR` 覆盖）。迁移由 `src-tauri/src/db/migrations.rs::run` 读取 `PRAGMA user_version` 驱动并保证幂等，**并非每个 `NNN_*.sql` 都按编号一一对应 `execute_batch` 整段执行**：`002`/`004`–`008`/`010`/`023` 等走 `add_column_once` 按列补齐；`014` 的 SQL 文件只供测试构造历史库状态、不参与 `run()`；`013` 通知建表与 `014` 的 `options` 列补齐在版本门之外**每次启动无条件自愈**（`migrate_notify_schema`），失败仅记 stderr 日志、版本号照常推进；`015`/`016` 分别走 Rust `migrate_report_authors`/`migrate_project_notify` 按列补齐（`016_project_notify.sql` 头部注明「启动时不整段执行……改本文件时两处必须同步」）；`017` 只推进版本号；`018`/`019`/`020` 三个 SQL 文件共用同一个 `if version < 20` 块执行。文件头 `-- App version: x.y.z` 与 `-- Status: in development|released` 标注中，**`Status` 字段在发版时并未同步更新，不能作为能否修改的依据**（例如 `013`、`016`（已随 `v0.2.29` 发布）、`020`（`v0.2.39`）、`022`/`023`（`v0.2.42`）在发布 tag 中仍是 `Status: in development`）。**已随任一发布 tag 发布的迁移文件一律不可修改（含 SQL 内容与文件头注释）**，判断标准是发布 tag/提交包含关系（用 `git show <tag>:src-tauri/migrations/NNN_*.sql` 或 `git tag --contains` 核实），而不是 `Status` 或文件里的版本号；结构变更新增 `NNN_xxx.sql` 并同步 `migrations.rs` 的 `LATEST_VERSION` 常量与版本门/加载块。只有在从未进入任何发布 tag、且不存在需要兼容的既有开发库中间态时才可调整未发布迁移，且凡 SQL 与 Rust 迁移函数/`add_column_once` 双写或共用的文件必须同步修改对应 Rust 代码；新增以 notify 表为前置的迁移须按 `migrate_notify_schema` 注释约定先断言 `notify_schema_state(conn).is_ok()`。新增迁移同步核对目录与 `migrations.rs` 加载逻辑，不在代理文档硬编码当前编号范围。
4. **应用数据目录 `.repomeow`**:GUI 经 `lib.rs::app_data_dir`、CLI 经 `cli/util.rs::repomeow_data_root` 解析，均支持 `REPOMEOW_DATA_DIR`；前端 settings 通过 `get_app_data_dir` 获取同一目录。设置走 `tauri-plugin-store` → `<数据根>/settings.json`；AI 提示词在 `prompts/*.md`、AI 配置在 `ai-config.json`、Wiki 在 `wiki/<basename>-<hash>/`。运行期可再生缓存通常在安装目录 `data/` 下，不属于隔离的业务数据；macOS 正式包为保持签名有效，缓存位于 `<数据根>/data/`。**该目录下的图标缓存不能经 asset 协议回给前端**（deny 清单屏蔽了数据目录，请求会 403），`get_editor_icons` 直接回 `data:image/png;base64,…`。`has_wiki`（归档/删除确认的联动清理开关）按「目录里除生成配置 `config.json` 之外还有内容」判定：只在空态打开过生成配置的项目不算已生成，不会凭空多出「同时清理 Wiki 文件夹」。
5. **窗口与生命周期**:主窗口默认 `visible: false`,启动时统一 `show()`;带 `--autostart` 保持隐藏仅驻留托盘。托盘迷你弹窗(`TRAY_POPUP_LABEL`)永不真正关闭(失焦收起);主窗口关闭行为按设置项 `closeAction`(tray=最小化到托盘 / exit=退出进程)。**macOS 的 `RunEvent::Reopen` 必须接线**:点 Dock 图标走 AppKit 的 `applicationShouldHandleReopen`,Tauri 转成 `RunEvent::Reopen`(该变体 macOS 专属,Windows/Linux 无),`lib.rs::handle_run_event` 里调 `tray::handle_macos_reopen` 还原主窗口——它与托盘双击、菜单「显示主窗口」共用 `show_main_window`。判定不得用事件的 `has_visible_windows`(`TRAY_POPUP_LABEL` 是独立顶层窗口,它开着时该值为 true 而主窗口仍可能隐藏)。接线钉: `tray::tests::run_event_loop_wires_reopen_to_restore`。
6. **后台任务**(`lib.rs` setup):`scheduler::run(handle)` 定时报告调度;`commands::git::monitor_loop(handle)` 统一 Git 检查循环并 emit `git://project-changed`;通知渠道(`commands::notify`)订阅报告生成、跟踪更新拉取到的代码更新、Wiki 自动更新完成与应用新版本四个事件(`git_update` / `wiki_update` / `app_update` / `report`,用户手动拉取/提交只推进 HEAD 基线不推送;`head_cache` 是进程内状态,首次观察时若持久化基线落后于当前 HEAD(如关闭期间用户自己 `git pull`)就静默对齐基线(前端启动查询那轮也会对齐,不靠「拉取那轮是否首次观察」抑制),否则关闭期间的手动拉取会被并进下一次跟踪更新通知;应用新版本的版本号去重只在真的投递成功时落库,避免用户后开订阅永远收不到当前版本,投递失败只记 `notify_log`,不影响主流程;项目级「更新通知」开关 `notify_git_update` / `notify_wiki_update`(新项目默认关闭,与 `auto_pull` / `wiki_auto_update` 相互独立)只决定该项目的变化要不要推送:代码更新走 `plan_git_update_notice` 降级为只推进基线,不推则同一区间不会留到重开通知时被一次性推出去,Wiki 走 `notify::project_wiki_notify_enabled`;资源库启动同步检查 `commands::ai::startup_sync_check`。Git 更新后的联动逻辑订阅该事件,勿新增独立轮询。用户切回窗口(失焦→聚焦)时,`App.vue` 的 `useWindowFocusSignal` 递增聚焦版本号(托盘迷你弹窗跳过),项目页的 `useGitFocusRefresh` 据此重查当前工作区:同一路径由 `src/lib/git-check-coordinator.ts` 的 `gitCheckCoordinator` 做 15s 复用与进行中请求复用(与后端 `STATUS_TTL` 对齐,`force` 同样受限,确需重扫的入口用 `refreshGitStatus(..., { recheck: true })`),因此大仓库不会被窗口切换反复扫描。这类"事件驱动的即时补充"与后台循环互补,仍需避免改成定时轮询。
7. **路径别名** `@/` → `src/`(tsconfig + vite + vitest 三处均配置)。
8. **路径风格统一**:禁止 ad-hoc `replace('\\', "/")`。Rust 侧走 `path_util.rs`(`clean_str` 落库/缓存 key、`to_forward_slash` IPC/git pathspec、`repo_relative_str`);前端走 `src/lib/path.ts`(`cleanPath` / `toForwardSlash` / `baseName` / `splitDirName` / `joinPath` / `displayRelativeTo`)。项目路径入库前必须 `clean_str`;IPC 输出的仓库内路径恒为 `/` 分隔;HashMap/缓存 key 先归一化再读写。
9. **CLI + Skills**:独立 console 程序 `repomeow-cli`（含 Windows release）直接复用 `cli::run_cli_blocking()`；GUI `main.rs` 保留旧首参数 CLI 兼容入口。CLI 覆盖项目、Wiki(含单页重生成)、报告与调度(含历史检索/导出与试跑)、Hook(含无头 `hook run --headless`)、无头 AI 问答 `chat`、标签、命令、pin/hidden、AI 配置/用量、资源库写入与 Skill/MCP 部署、通知渠道与订阅、提示词、账号、全局 `settings` 与只读 `toolchain`/`jdk`、项目文件、桌面终端及项目服务(PTY 共享长驻命令,支持 `service input` 及 resize/rename 等)；git/docker 直接调用本机工具。命令逻辑复用 `commands/*` 的纯函数/blocking 变体；成功 JSON 写 stdout，失败错误 JSON 写 stderr，退出码 0/1/2，help/version 为文本。新增写命令需在 `cli/mod.rs::write_domains` 声明受影响域，并在 GUI 回读对应缓存；同步机制见 `data_sync.rs` 和 `docs/TZD-85-console-sync.md`。技能名称仍为 `repomeow`，源码在 `skills/repomeow/`；技能通过 PATH 调用 `repomeow-cli`，不嵌入本机路径。经「设置 → CLI」导入资源库，再在项目 AI 资源中部署。完整用法见 `CLI.md`。
10. **i18n**:词条改动需同步 zh-CN 与 en-US,`src/i18n/locales/locales.test.ts` 校验键对齐。
11. **错误处理**:Rust 错误经 `error.rs` 序列化为 `{ code, message }` 传前端;前端 `lib/tauri.ts` 对部分笼统错误码追加展示 message,新增错误码需在 Rust 错误枚举、前端处理与 i18n 文案三处同步。
12. **oxlint 配置**:correctness / suspicious / perf 为 error,style 为 warn;忽略 `dist/`、`node_modules/`、`src-tauri/`、`scripts/`。`pnpm lint` 以零 warning 为门禁;`one-var` 关闭以保留独立声明及初始化顺序,`max-params` 上限为 6;生成的 `components/ui/` 不手改,其可选 props 与无类型 ref 规则在配置中豁免。
13. **触屏适配**:修改标题栏或输入处理前阅读 [触屏与自定义标题栏](docs/touch-titlebar.md)。
    - **macOS**:主窗口在支持直接触摸的 Mac 上通过 `TitleTabs.vue` 同步空白区，`titlebar_touch.swift` 的 `WindowDragGesture` 负责系统拖窗，双击单独识别。不要用逐帧 `setFrame` 或 JS 定位替代系统会话。`lib/touch-input.ts` 仅在未被原生层接收的区域处理触摸拖窗；定位权限限定在 `capabilities/macos-titlebar.json`。
    - **Windows**:标题栏空白区同时保留 `data-tauri-drag-region` 和 `app-drag-region`，交互容器标 `app-no-drag`。不注册 macOS 手势层，不开启 JS 窗口定位。
    - **首次点击**:`commands/window.rs::prepare_webview`(挂在 `on_page_load`,对每个 WebView 生效)在接了触摸屏的 Mac 上把 WebView 的 `acceptsFirstMouse:` 换成一律接受,没有触摸屏的 Mac 保持系统惯例。`tauri.conf.json` 创建的窗口设不了 `accept_first_mouse`,只能运行期替换;它依赖 wry 重写了该方法,升级 Tauri/wry 后看 `macos_first_mouse` 的单测是否还对得上。
    - **WebView2 启动参数**:统一改 `lib.rs::merge_webview2_browser_args`(经环境变量注入,对主窗口和托盘弹窗一致生效——两者共用数据目录,参数不同会创建失败),不要写进 `tauri.conf.json` 的 `additionalBrowserArgs`。`--enable-features` 在 Chromium 里只有最后一个生效,新特性并入同一个列表。
    - **悬停才出现的操作**:沿用 `group-hover:opacity-100` / `group-hover:inline-flex` / `group-hover:pointer-events-auto` 三种类名。`lib/touch-input.ts` 在触摸期间给 `<html>` 加 `data-pointer="touch"`,`style.css` 据此让它们常驻;换成别的写法(`v-if` 悬停态、其他显示类名)不会自动适配触屏。
    - **指针拖动**:拖拽手柄与可排序项带 `touch-none`(否则触屏上被滚动手势抢走并发 `pointercancel`),拖动期间在 `window` 上同时监听 `pointercancel` 收尾。`lib/touch-input.ts` 的 `isTauriDragStart` / `isDragRegion` / `inDragArea` 逐项对照 Tauri 注入的 `drag.js`,升级 Tauri 后需核对。
