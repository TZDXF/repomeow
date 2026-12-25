# 开发指南

面向要改 RepoMeow 代码的人。使用说明见 [README](../README.md)，命令速查见 [build-and-test.md](build-and-test.md)，CLI 见 [CLI.md](../CLI.md)。后续开发方向与验收场景见[优化路线图（提案）](roadmap.md)。

## 技术栈

| 层 | 技术 |
| --- | --- |
| 前端 | Vue 3（`<script setup>`）、Vite、TypeScript、Pinia、Vue Router |
| UI | shadcn-vue（reka-ui）、Tailwind CSS v4、lucide 图标、vue-sonner |
| 编辑/图表 | CodeMirror 6（文件预览）、d3（Git 图谱）、ECharts（统计图） |
| 渲染 | vue-stream-markdown（Shiki 高亮） |
| 后端 | Tauri 2（Rust）、rusqlite（bundled SQLite）、tokio、clap（内置 CLI） |
| 国际化 | vue-i18n（zh-CN 默认 / en-US 回退） |
| 工具链 | oxlint（静态检查）、oxfmt（代码格式化）、Vitest（单元测试） |

## 开发环境

- [Node.js](https://nodejs.org/) `^20.19.0 || >=22.12.0`（与 Vite 8 的引擎要求一致）与 [pnpm](https://pnpm.io/) 11.10.0（勿用 npm）
- [Rust](https://rustup.rs/) 工具链 1.90+
- Tauri 2 系统依赖（Windows 需 WebView2，见 [Tauri 官方文档](https://v2.tauri.app/start/prerequisites/)）

## 常用命令

```bash
pnpm install        # 安装依赖
pnpm start          # tauri dev:完整桌面端开发(前端 + Rust 热更新)
pnpm dev            # 仅 Vite 前端(端口 1420)
pnpm build          # 类型检查(vue-tsc)+ 前端构建 + 首屏入口 500 KiB 预算检查
pnpm build:desktop  # 打包桌面安装包
pnpm lint           # oxlint 静态检查
pnpm lint:fix       # 自动修复可修 lint 问题
pnpm format         # oxfmt 格式化 src/
pnpm format:check   # 仅检查格式(CI 用)
pnpm test:unit      # Vitest 单元测试(src/**/*.test.ts)
pnpm cli:dev -- project list     # 以 CLI 模式运行主程序(不开窗口)
pnpm release:local  # 跳过构建，对已有 NSIS 安装包重签并重写 latest.json(另有 release:check/build/sign/latest/all)
```

> 改动后验证：`pnpm lint` + `pnpm test:unit` + `pnpm build`；Rust 侧 `src-tauri/` 下 `cargo check` / `cargo test`。

上表是精简版；逐条对齐 `package.json` scripts 的完整速查（本地启动、构建、静态检查、测试、发布脚本与 `quality.yml` / `release.yml` 的 CI 入口）见 [构建与测试速查](build-and-test.md)。

开发构建的调试信息、缓存取舍及首次/增量编译测量方法见 [scripts/README-dev-build.md](../scripts/README-dev-build.md)。

## 目录结构

```
src/                    Vue 前端
  views/                页面:ProjectsHome / ProjectDetail / ProjectFiles / GitGraph
                        / ProjectWiki / ReportHistory / ResourceSkillPreview
                        / Settings / TrayPopup(托盘迷你弹窗)
  components/           ui/(shadcn-vue 生成,勿手改)+ 按域划分的业务组件
                        (ai-elements / chat / files / git / markdown / report / wiki 等)
  composables/          组合式函数,部分按子域分目录(files/ git/ wiki/)
  stores/               Pinia:projects / settings / tags / wiki / chat / ai-config
                        / background-tasks / batch-report / pins / project-assets 等
  i18n/locales/         zh-CN.ts、en-US.ts(键需对齐,locales.test.ts 校验)
  lib/                  cmd() Tauri 桥、路径/格式化等工具(单测与源码同目录)
src-tauri/
  src/commands/         Tauri 命令域(project / git / script / docker / files / wiki
                        / chat / ai / report / java / open / tag 等)
  src/agent/            内置 Agent(llm 适配、会话、压缩、工具)
  src/ai/               AI 接入(厂商/模型目录、SDK、Wiki 大纲、提示词)
  src/cli/              内置 CLI(首参数子命令进入,JSON 输出;技能文本在仓库根 skills/)
  src/scheduler/        定时任务调度引擎(日历 / 配置 / 执行 / 运行时)
  src/db/               SQLite 连接与迁移执行器(rusqlite)
  migrations/           SQL 迁移 NNN_name.sql(按 user_version 幂等应用,清单以目录为准)
scripts/                release/(发布流程)
skills/repomeow/        内置技能(SKILL.md 入口 + references/ 细分,随二进制打包)
```

## 约定与禁止项

- 不要用 npm（用 pnpm）。
- 路径归一化走 `src-tauri/src/path_util.rs` 与 `src/lib/path.ts`，不要 ad-hoc `replace('\\', '/')`。
- 不要手改 `components/ui/` 下的 shadcn-vue 生成组件。
- 不要修改已发布的 SQLite 迁移。
- 不要提交密钥或个人配置。
- 不要擅自合并、发布、部署或改权限。

## 发布

`.github/workflows/quality.yml` 在 PR 与 push 到 `main` / `dev` 时执行质量门禁；`.github/workflows/release.yml` 由 `v*` tag 触发，也可在 Actions 手动 `workflow_dispatch`（布尔参数 `macos_only` 默认 `false` 跑全部四路；设为 `true` 只重建并上传 macOS 目标到既有 draft Release），Windows（NSIS，`windows-latest`）、macOS（dmg，arm64 + x64，`macos-15`）、Linux（deb / AppImage，`ubuntu-22.04`）四路并行构建并汇总到同一个 draft Release。macOS 包使用 Developer ID 签名并公证 `.app` 与 `.dmg`。

## 推荐 IDE 配置

[VS Code](https://code.visualstudio.com/) + [Vue - Official](https://marketplace.visualstudio.com/items?itemName=Vue.volar) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer) + [Oxc](https://marketplace.visualstudio.com/items?itemName=oxc.oxc-vscode)（oxlint + oxfmt 一体）
