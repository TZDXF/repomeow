本仓库是 Tauri 2 + Vue 3 + TypeScript 前端与 Rust 后端的桌面应用（本地开发项目管理中心）：前端由 Vite / vue-tsc / oxlint / oxfmt / Vitest 驱动，后端在 `src-tauri/` 下用 Cargo 构建。包管理与所有入口一律用 **pnpm 11.10.0**，不用 npm。

开始改动前先记住几条禁止项：不要用 npm（用 pnpm）；不要 ad-hoc 写 `replace('\\', '/')`（路径归一化走 `src-tauri/src/path_util.rs` 与 `src/lib/path.ts`）；不要手改 `components/ui/` 下的 shadcn-vue 生成组件；不要修改已发布的 SQLite 迁移；不要提交密钥或个人配置；不要擅自合并、发布、部署或改权限。

## 环境前提

- Node `^20.19.0 || >=22.12.0`（`package.json` engines，与 Vite 8 一致；CI 使用 22）。
- pnpm 11.10.0（`packageManager` 字段；仓库存在 `pnpm-lock.yaml` / `pnpm-workspace.yaml`）。
- Rust 工具链 **1.90 及以上**（`tauri 2.12.7` 的 `rust-version = "1.90"`；2.11.x 时为 1.77.2，随 2.12 升级抬高）与 Tauri 2 系统依赖（Windows 需 WebView2）。
- 首次安装依赖 `pnpm install --frozen-lockfile`，之后可直接跑前端与 Cargo 构建（无额外二进制需要准备）。

## 本地启动

| 命令 | 实际行为 |
| --- | --- |
| `pnpm start` | `tauri dev --config src-tauri/tauri.dev.conf.json`，完整桌面端开发（前端 + Rust 热更新）。dev 经 `tauri.dev.conf.json` 覆盖 identifier 为 `com.repomeow.dev`，可与安装版同时运行 |
| `pnpm dev` | 仅 Vite 前端，端口 1420（见 `tauri.conf.json` 的 `devUrl`） |
| `pnpm cli:dev -- <args>` | `cargo run --manifest-path src-tauri/Cargo.toml --bin repomeow-cli --`，运行独立 console 目标，不开窗口 |

`package.json` 里还有两个辅助入口：`pnpm preview`（`vite preview`，预览已构建的 `dist`）和 `pnpm tauri`（Tauri CLI 直通，参数原样转发），日常上手不必使用。

## 构建

| 命令 | 实际行为 |
| --- | --- |
| `pnpm build` | `vue-tsc --noEmit && vite build && node scripts/check-entry-bundle.mjs`：类型检查 + 前端产物 + 首屏入口 500 KiB 预算检查。**这是唯一的类型检查手段**；`check-entry-bundle.mjs` 只是构建内部步骤，没有独立入口 |
| `pnpm build:desktop` | `tauri build`，打出桌面安装包（NSIS） |

## 静态检查与格式化

| 命令 | 实际行为 |
| --- | --- |
| `pnpm lint` | `oxlint . --max-warnings=0`，零 warning 门禁（correctness / suspicious / perf 为 error，style 为 warn；忽略 `dist/`、`node_modules/`、`src-tauri/`、`scripts/`） |
| `pnpm lint:fix` | `oxlint . --fix`，自动修复可修问题 |
| `pnpm format` | `oxfmt --write src/` |
| `pnpm format:check` | `oxfmt --check src/`，CI 用 |

`components/ui/` 是 shadcn-vue 生成组件，不手改；相关规则已在 oxlint 配置中豁免。

## 测试

| 命令 | 实际行为 |
| --- | --- |
| `pnpm test:unit` | `vitest run`，node 环境、无 setup 文件，只收 `src/**/*.test.ts`（单测与被测源码同目录） |
| `pnpm test:cli --exe <程序>` | `node scripts/test-cli.mjs`，跨平台 Node 内置模块 CLI 回归，校验 UTF-8、流分离、退出码 0/1/2、增删改/归档、隔离数据目录与并发写入；PE console 子系统校验与 `cmd.exe` PATH/重定向用例仅在 Windows 执行（Windows 断言 148 次调用，非 Windows 断言 145 次） |
| `pnpm test:cli:shells --exe <程序>` | `node scripts/test-cli-shells.mjs`，固定调用 `powershell.exe` 与 `pwsh.exe` 按 Actions 包装方式跑六组场景（正常完成 0、断言失败 1、清理失败 1），Windows 专属 |

两个 CLI 回归都需要先编译出二进制：本地用 `cargo build --release --locked --bins --manifest-path src-tauri/Cargo.toml` 得到 `src-tauri/target/release/repomeow-cli`（Windows 为 `repomeow-cli.exe`），再用 `--exe` 传对应路径。仅执行 `scripts/test-cli.ps1`（`powershell` / `pwsh` 两种宿主）不能覆盖 Actions 的退出码包装。

Rust 侧在 `src-tauri/` 目录下执行 `cargo check` / `cargo test`。

## 飞书通知真实投递测试（`pnpm notify:test`）

通知模块的卡片结构、签名与截断已有单测覆盖；这层之上还要验证「真实凭据能投递」，用 `scripts/notify-live.mjs`：不启动 App、不读数据库，直接把与 `feishu.rs::build_payload` 同构的卡片 POST 到自定义机器人 webhook。

凭据只从环境变量读，绝不入库：

| 变量 | 说明 |
| --- | --- |
| `REPOMEOW_FEISHU_WEBHOOK` | 必填。`https://open.feishu.cn/open-apis/bot/v2/hook/<token>` |
| `REPOMEOW_FEISHU_SECRET` | 机器人开了「签名校验」时填；留空则不带 `timestamp` / `sign` |
| `REPOMEOW_FEISHU_CHAT_ID` | 可选。回读验收用的群 `chat_id`（`oc_` 开头），配了它 `--verify` 直读群消息 |

仓库根放 `.env.test`（已由 `.gitignore` 忽略，模板 `.env.test.example`，`cp .env.test.example .env.test` 后填值），脚本会自动加载；同名环境变量优先于文件。

```bash
pnpm notify:test --dry-run            # 只打印请求体（webhook 末段与 sign 脱敏），不发送
pnpm notify:test                      # 只做第一段：投递
pnpm notify:test --verify             # 两段式：投递 + lark-cli 回读确认落地
pnpm notify:test --verify-only --title "🧪 某次测试"   # 不发消息，只核对已落地的那条
pnpm notify:test --title "标题" --text "正文"
```

**判定标准：HTTP 200 不算成功，`lark-cli` 回读到了才算。** 投递段看 `ok/httpStatus/code`；回读段由 `--verify` 调 `lark-cli im +chat-messages-list`（有 `chat_id`）或 `im +messages-search`（按标题搜），输出 `chatName`/`sender`/`messageId`/`createTime`，并核对 `msgType=interactive`。本机没装 `lark-cli` 时记为 `verified: "skipped"`，只完成投递段。

退出码：0 成功（要求回读时也已确认，或 skipped）；1 投递失败；2 配置错误；3 投递成功但回读未确认（搜不到、群不对、不是卡片）。CI 不跑这个命令（没有密钥），它属于改动通知相关代码后的本地冒烟。

## 发布脚本

`package.json` 提供 `pnpm release:check` / `release:build` / `release:sign` / `release:latest` / `release:all` / `release:local` 六个脚本，调用 `scripts/release/release.mjs` 做本地发布流程调试（前五个分别对应 `check`/`build`/`sign`/`latest`/`all` 子命令，`release:local` 等价于 `all --skip-build`，`local` 本身不是 `release.mjs` 子命令）。注意 `release:sign` 默认也会先执行 `build`（`pnpm install --frozen-lockfile` + `pnpm build:desktop`），只想对已有 NSIS 安装包重签并更新 `latest.json` 用 `pnpm release:local`，只想重签不重写 `latest.json` 用 `node scripts/release/release.mjs sign --skip-build`；签名前交叉校验的是 `.key.pub` 与 `tauri.conf.json` 的 `pubkey`，不解析 `.sig` 内容。这不是发布入口，正式发布由 `v*` tag 触发或手动 `workflow_dispatch` 的 GitHub Actions 完成。

## CI 入口

`.github/workflows/quality.yml`（Quality）：`pull_request` 与 `push` 到 `main`、`dev` 触发，同组任务 `cancel-in-progress`。

- **frontend**（ubuntu-latest，pnpm 11.10.0 + Node 22）：`pnpm install --frozen-lockfile` → `pnpm lint` → `pnpm format:check` → `pnpm test:unit` → `pnpm build`。
- **rust**（windows-latest）：`src-tauri/` 下 `cargo clippy --locked --all-targets -- -D warnings`（在测试前执行）→ `cargo test --locked` → `pnpm install --frozen-lockfile` + `pnpm build` → `cargo build --release --locked --bins` → `pnpm test:cli --exe` → `pnpm test:cli:shells --exe` → `scripts/test-cli.ps1` 分别经 Windows PowerShell 5.1 与 PowerShell 7 直调。
- **macos**（macos-15，pnpm 11.10.0 + Node 22）：与上两个 job 并行且互不影响，不改动它们的门禁，也不影响 `release.yml`。`sw_vers` / `uname -m` 先记录真实系统与架构 → `pnpm install --frozen-lockfile` → `pnpm lint` → `pnpm format:check` → `pnpm test:unit` → `pnpm build` → `src-tauri/` 下 `cargo test --locked -- --test-threads=1`（带一组 `--skip`，见下）。

macOS 侧的 `cargo test` 用 `--test-threads=1` 串行跑：`data_sync` / `wiki` 的文件锁用例以纳秒时间戳建临时目录，并行时偶发抢同一把锁。7 个用例暂时 `--skip`，原因都是断言本身写死 Windows 语义（Windows 路径字面量、`source == "brew"`、依赖 git 全局 `init.defaultBranch`），不是产品缺陷；逐个改成平台无关断言后应删除对应 `--skip`：

| `--skip` 的用例 | 原因 |
| --- | --- |
| `agent::harness::restricted_env::tests::unix_paths_stay_case_sensitive` | 默认 APFS 卷大小写不敏感，`README.MD` 能读到 `readme.md` |
| `commands::editor_icon::tests::exe_refs_expands_env_vars` / `exe_refs_jetbrains_toolbox_style` / `exe_refs_vscode_style_shim` | 用例输入是 `C:\` 路径，Unix 下 `Path::join` 不解析盘符；环境变量用例依赖 `SystemRoot` |
| `commands::toolchain::tests::go_detection_and_operations` | `can_update` / `can_uninstall` 要求 `source == "brew"`，用例传 `winget` |
| `terminal_ipc::tests::project_resolution_uses_registered_active_project` | 用例写死 `D:\projects\demo` |
| `commands::ai::resource_library::tests::sync_pull_push_status_and_remote_gone` | 本地 bare 仓库的默认分支名随 git 全局 `init.defaultBranch` 变化，删除当前分支被拒 |

`--skip` 是「断言写死 Windows 语义」的临时跳过；另有一组 `#[ignore]` 是「需要真实外部条件」的显式忽略，两者口径不同，不要混写。`#[ignore]` 共 8 处，macOS 上实际可见 7 项（`command_pty_vite_shortcut_smoke` 受平台门控未编译进 lib 测试），逐条用 `cargo test --locked --lib -- --list --ignored` 核对：

| `#[ignore]` 的用例 | 生效平台 | 原因 / 需要的外部条件 |
| --- | --- | --- |
| `commands::notify::tests::live_feishu_send` | 全平台 | 需要真实飞书 webhook；等价入口是 `pnpm notify:test`（支持 `--dry-run`），它才是改动通知相关代码后的冒烟门禁 |
| `commands::java::tests::real_world_detect_jdks` | 全平台 | 需要本机真实 JDK 安装（检测路径与版本） |
| `commands::java::tests::real_world_list_remote_jdks` | 全平台 | 需要联网查询远端 JDK 列表 |
| `commands::terminal::tests::pty_pwsh_smoke` | Windows | 需要真实 PowerShell + PTY |
| `commands::terminal::tests::pty_resize_diag` | 全平台 | PTY 尺寸诊断，需要真实终端 |
| `commands::terminal::tests::command_pty_vite_shortcut_smoke` | Windows | 需要 Windows 终端快捷键行为（macOS 上该用例未编译进 lib 测试，因此 `--list --ignored` 只显示 7 项） |
| `commands::ai::resource_library::marketplace_remote::tests::live_find_skills_source_and_audits` | 全平台 | 需要公网访问 GitHub / skills.sh |
| `commands::scan::tests::real_world_ruoyi_scan` | 全平台 | 需要真实若依项目目录 |

`.github/workflows/release.yml`（Release）：`push` tag `v*` 或手动 `workflow_dispatch` 触发（手动触发有布尔输入 `macos_only`，默认 `false` 构建全部四目标；设为 `true` 时通过步骤级 `if` 跳过非 macOS 平台的 Build and publish 步骤，只向既有 draft Release 重建并覆盖 macOS 产物），单个 `release` job 按四目标矩阵并行（`windows-latest` 的 Windows NSIS、`macos-15` runner 上的 macOS arm64/x64 的 dmg + app、`ubuntu-22.04` 的 deb + AppImage），统一由 `tauri-action` 写入同一个 draft Release。更新包签名私钥来自 `update` Environment 的 secrets；签名口令为空，workflow 会显式置为空字符串以避开 Tauri 2.11.4 signer 的静默失败。macOS 发布使用同一 Environment 的 Developer ID 证书与 Apple 凭据：Tauri 签名、公证并装订 `.app`，随后 `scripts/release/notarize-macos.sh` 验证签名与 Gatekeeper，再公证、装订 `.dmg` 并覆盖 draft 资产。Apple secrets 缺失或验证失败时 macOS job 直接失败。配置清单见 `scripts/release/README.md`，用户安装说明见 `README.md`。

## macOS 本地复跑（Mac mini 真机）

CI 的 macos job 只是托管的 arm64 虚拟机；真机验收在同一套命令上复跑，先记录环境再逐条执行。整段可直接粘贴：开头 `set -e` 保证任一步失败即停（vim `env` / `bash` 都一样）。

```bash
set -e   # 任一步非零立即中止；交互执行时请勿只用 `;` 串联
# rustup 装在 ~/.cargo 时，非登录 shell 可能没有 rustc：先确认 `rustc -V` 有输出。
# 0. 环境记录（贴进验收结论）
sw_vers                       # macOS 版本
uname -m                      # 架构：arm64 / x86_64
xcode-select -p               # 命令行工具路径
node --version                # 需满足 ^20.19.0 || >=22.12.0
pnpm --version                # 11.10.0
rustc -vV | sed -n 's/^host: //p'   # host 三元组

# 1. 依赖与前端门禁
pnpm install --frozen-lockfile
pnpm lint
pnpm format:check
pnpm test:unit                # 必须全绿：用例数随新增测试变化，以 vitest 汇总行的实际数字为准
pnpm build                    # 含 vue-tsc 类型检查与首屏 500 KiB 预算

# 2. Rust 单测（与 CI 同一入口，同样串行 + 同一组 --skip）
cd src-tauri
cargo test --locked -- --test-threads=1 \
  --skip agent::harness::restricted_env::tests::unix_paths_stay_case_sensitive \
  --skip commands::editor_icon::tests::exe_refs_expands_env_vars \
  --skip commands::editor_icon::tests::exe_refs_jetbrains_toolbox_style \
  --skip commands::editor_icon::tests::exe_refs_vscode_style_shim \
  --skip commands::toolchain::tests::go_detection_and_operations \
  --skip terminal_ipc::tests::project_resolution_uses_registered_active_project \
  --skip commands::ai::resource_library::tests::sync_pull_push_status_and_remote_gone
```

- clippy 严格门禁（`cargo clippy --locked --all-targets -- -D warnings`）可在 macOS 本地复跑；Windows 专用 import、变量、枚举 variants 与函数已按平台收窄 `cfg`，避免 Unix 目标编译掉调用方后产生未使用警告。
- `pnpm test:cli`（`scripts/test-cli.mjs`）本身支持非 Windows：传 `--exe src-tauri/target/release/repomeow-cli`（本机 Cargo 构建出的 Mach-O 二进制，脚本只做 `realpathSync` 不强制 `.exe` 后缀）即可在 macOS 复跑，仅跳过 Windows PE 子系统检查与 `cmd.exe` 用例（断言总调用数为 145，Windows 为 148）。`quality.yml` macOS job 上方注释把 `scripts/test-cli*.mjs` 一概归为依赖 PowerShell 与 `.exe` 属于注释口径偏宽，以脚本代码为准。
- 只有 `pnpm test:cli:shells`（硬编码 `powershell.exe` 与 `pwsh.exe` 两个带 `.exe` 后缀的宿主名）与 `scripts/test-cli.ps1` 的 Windows PowerShell 5.1 场景，以及 CI 传入的 `.exe` 产物路径，属于 Windows 专属门禁，macOS 上不复跑。

### 已知限制

- 普通本地 `pnpm build:desktop` 仍使用配置中的 ad-hoc 身份，不能据此声称 Developer ID 签名或公证通过。正式流程另需 Apple secrets；验收应检查 `.app` 的 `codesign --verify --deep --strict`、`xcrun stapler validate`、`spctl --assess --type exec`，并对最终 `.dmg` 执行公证后验证。完整命令由 `scripts/release/notarize-macos.sh` 固定。
- 上述 7 个 `--skip` 是尚未改写的用例断言；改成平台无关断言后 CI 与本地复跑命令需同步删掉对应行。

## 提交前建议

改动后至少组合验证 `pnpm lint` + `pnpm test:unit` + `pnpm build`；触及 Rust 则补 `cargo test`；触及 CLI 输出、数据同步或退出码则补 `pnpm test:cli` 与 `pnpm test:cli:shells`。CI 在 `dev` 上也跑同一套质量门禁，本地跑通不等于 PR 通过，以 PR 上的 Quality 结果为准。
