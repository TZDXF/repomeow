## 基准与关键设计

基线：`dev` / `a2ea6edba167d9a4c6a25b39672c0c368f5cdab7`。

Windows GUI 子系统无法让 shell 可靠等待。新增 `repomeow-cli` console 二进制，直接调用现有 `cli::run_cli_blocking()`，与 GUI 共用命令实现但不启动 Tauri。Cargo `default-run=repomeow` 保持桌面开发入口；Tauri 自动构建、安装两个 Cargo binary。GUI 名称、快捷方式和更新入口保留。

同步采用数据根目录内的 `cli-write.lock` 与 `cli-revisions.json`。普通 JSON/DB 快写（`Exclusive`）在 stdin/文件参数预读与业务校验通过、业务写入前取得 OS 排他文件锁并持有到命令结束；进程崩溃也由 OS 释放锁，无需清理“陈旧锁文件”。长任务命令（`wiki generate`、`wiki update`、`wiki regenerate-page`、`report generate`、`report schedule-run`）采用 `ShortTransactionOnly`：只在 `cli-write.lock` 短临界区内调用 `publish_write_intent` 原子发布各数据域的单调递增意图版本，随后立即释放全局文件锁，再执行 AI/网络/Hook 与落盘；落库与落盘由 SQLite `BEGIN IMMEDIATE` 短事务和 Wiki 目录 `operation_guard` 保护，避免长推理阻塞无关的 `tag`/`pin` 快写。`chat send` 与 `resource skill import` 在 `lock_policy` 中也映射为 `ShortTransactionOnly`：其中 `resource skill import` 声明 `resource` 写域（短锁发布写意图，URL 导入的 git clone 在锁外与全局写锁外执行）；`chat send` 则声明 `write_domains=[]`（不获取 `cli-write.lock`，会话历史直接靠 SQLite 事务读写，不发全局刷新事件）。读命令和参数错误不发布版本。`cli-revisions.json` 一律经同目录唯一临时文件写入、`sync_all` 后原子 rename 替换；GUI 后端每 500ms **无锁读取**该文件，不再对 `cli-write.lock` 做 `try_lock_shared` 跳过，读取/解析失败保留上次成功值并记 debug 日志（返回 `None` 不清空 revision）。检测变化后先失效扫描/Git 缓存、唤醒调度，再广播 `data://cli-changed`。各窗口按域失效前端 LRU 并回读，保留原页面实例；前端另以 750ms 检查持久化快照兜底启动和漏收事件。事件没有内容、路径、凭据或业务数据。

正常刷新时限：后端在 CLI 完成后 500ms 内发现，正常约 1 秒加查询耗时；多次刷新顺序执行、合并中间变化，读取失败重试。系统休眠、WebView 暂停、长查询和持续写入时不能承诺可见刷新的硬实时上限。调度唤醒由后端负责，不依赖隐藏窗口的 JS 计时器。GUI 停止时无需通知，重开时正常从持久层加载。

## 写入与缓存清单

> 下表按当前合并后的 `src-tauri/src/cli/mod.rs::write_domains` 逐臂完整整理（代码为准）。除注明 `ShortTransactionOnly` 或 `[]`（不取锁）外，声明非空写域的命令锁模式均为 `Exclusive`。写域非空时底座在命令结束（或短意图发布）后写 `cli-revisions.json`，GUI 后端检测变化失效扫描/Git 缓存、唤醒调度与 Git monitor，并广播 `data://cli-changed` 驱动前端按域回读。

| CLI 路径 | `write_domains` | 锁模式 | 持久化 / 事件与 GUI 刷新说明 |
| --- | --- | --- | --- |
| `project read-file` / `reports` / `assets` / `commands` / `list` / `visits` / `get` | `[]` | 无写锁 | 只读业务/扫描数据，不发布版本 |
| `project set-notify-git-update` / `set-notify-wiki-update` | `["project"]` | Exclusive | `projects.notify_*`；项目详情与通知设置刷新（注意在通用 project 七域臂之前单独匹配） |
| `project add` / `update` / `archive` / `unarchive` / `delete` / `set-favorite` / `set-auto-pull` / `set-wiki-auto-update`（其余非只读 project） | `["project","tag","script","pin","hidden","report","wiki"]` | Exclusive | `projects.db`；筛选列表、归档、标签、详情命令/卡片、报告与 Wiki 关联视图、托盘 |
| `notify kinds` / `events` / `list` / `get` / `log` | `[]` | 无写锁 | 只读渠道配置与 `notify_log` |
| `notify add` / `update` / `set-enabled` / `set-events` / `delete` / `test`（所有其它 `notify`） | `["notify"]` | Exclusive | `notify_channels`（`test` 另写 `notify_log`）；通知设置页刷新。**GUI 渠道编辑/启停/删除已改用单行事务 Tauri 命令 `upsert_notify_channel`/`patch_notify_channel`/`delete_notify_channel_by_id`（不再整表 `save_notify_channels` 覆盖，GUI 与 CLI 并发不互相删行），二者共用 `notify` 域** |
| `wiki generate` / `update` / `regenerate-page` | `["wiki","ai"]` | ShortTransactionOnly | `wiki/<项目>/meta.json`、`pages`、Wiki git、`ai_usage`；阅读 store 与打开的 Wiki 页刷新。`wiki update` 默认在锁外本地无头跑 `wiki_update` Hook，`--no-hooks` 跳过 |
| `wiki config-set` / `delete`（以及只读 `dir`/`pages`/`read`/`config-get` 为 `[]`） | `["wiki"]`（只读为 `[]`） | Exclusive | `config.json` 或删除 Wiki 目录；Wiki 阅读 store、干净配置对话框刷新 |
| `report generate` | `["report","ai"]` | ShortTransactionOnly | 报告与提交明细、AI 用量；默认本地无头跑 `before_report`/`report_after`（`--no-hooks` 跳过）；历史、日历与用量刷新 |
| `report history-create` / `history-update` | `["report"]` | ShortTransactionOnly | `report_history` 正文等；两者均在本地短事务提交并释放锁后补发 `report` revision 与**非拉起桌面桥接** `report://generated`（桌面不在不拉起、结果写入 `desktopNotified`），再在锁外投递 `report` 通知（`history-create` 默认投递、`--no-notify` 关闭；`history-update` 默认不投、`--notify` 重推，返回 `notify` 计数）；同时靠 `report` 写域刷新历史列表/日历 |
| `report history-delete` / `schedules-save` / `schedule-set` / `schedule-delete` / `system-schedule-save` | `["report","ai"]` | Exclusive | 报告历史级联删除或 `report_schedules` / `system_schedules`；历史列表、调度设置刷新并唤醒 scheduler / git monitor（`system-schedule-save` 写后立即唤醒 Git 检查循环，桌面无需重启） |
| `report schedule-run` | `["report","ai"]` | ShortTransactionOnly | `fire_schedule_headless` 本地无头完整执行调度：报告/提交/用量事务落库、`last_run_at` 更新（失败清理孤儿历史）、通知渠道 `report` 投递与无头 `report_after` Hook，落库后经非拉起桥接发 `report://generated`；驱动报告历史与调度设置回读 |
| `report schedules` / `system-schedules` / `history-list` / `history-get` / `authors`（以及 `history-export` 只写外部文件） | `[]` | 无写锁 | 只读查询或导出 Markdown 文件到指定外部路径，不改业务库 |
| `workspace list` | `[]` | 无写锁 | 只读工作空间与成员 |
| `workspace set` / `delete`（`workspace` 除 `list` 外） | `["workbench"]` | Exclusive | `workbench_workspaces` / 成员表；刷新首页工作台分组与成员关系 |
| `tag list` | `[]` | 无写锁 | 只读标签 |
| `tag create` / `update` / `delete` / `set-project`（`tag` 非 `list`） | `["tag","project"]` | Exclusive | `tags` / `project_tags`；标签 store 与项目索引/筛选 |
| `script list` | `[]` | 无写锁 | 只读自定义命令 |
| `script create` / `update` / `delete`（`script` 非 `list`） | `["script","pin"]` | Exclusive | `custom_commands`（删除级联 pin）；详情命令卡片、聚合 LRU 与常用标记卡片 |
| `hook save` / `update` / `reorder` / `clear-runs` / `delete` / `set-enabled` | `["script"]` | Exclusive | `project_hooks` 或 `project_hook_runs`（`clear-runs`）；桌面 `ProjectHooks.vue` 订阅 `script` 域回读 Hook 配置与运行历史（`update` 走共享 `store::update_hook`；Tauri `update_project_hook` 已注册并 emit hooks 变更事件） |
| `hook stages` / `list` / `runs` / `run`（含 `hook run --headless`） | `[]` | 无写锁 | `hook run --headless` 在 CLI 进程内执行并直接写共享 SQLite 的 `project_hook_runs`，不拉起桌面、不发布写域版本（GUI 打开运行记录时下次查询/事件可见）；不带 `--headless` 的 `run` 经桌面 IPC 执行，同样不发布写域版本 |
| `pin list` | `[]` | 无写锁 | 只读常用标记 |
| `pin set` / `update` / `reorder` / `reset`（`pin` 非 `list`） | `["pin"]` | Exclusive | `pinned_commands`；pin store、托盘与卡片标记 |
| `hidden set`（`hidden list` 走默认 `[]`） | `["hidden"]`（`hidden list` 为 `[]`） | Exclusive | `hidden_items`；刷新脚本/Compose/Java 卡片隐藏状态 |
| `resource skill list`/`groups`/`get`/`read`/`files`/`read-file`、`mcp list`/`get`、`project`（不带写子命令，含 `--kind`）、`global`（不带写子命令，含 `--kind`） | `[]` | 无写锁 | 只读资源库与部署快照（MCP 默认脱敏） |
| `resource project add`/`assign`/`remove`/`claim`/`import-local`/`repair` 与 `resource global assign`/`remove`/`import` | `["project-ai","resource"]` | Exclusive（内部另持 `resource-op.lock` 做 revision 原子校验） | 项目 shortlist/manifest/部署目录或全局 Agent 部署与认领状态；项目资源页与全局资源页经订阅 `project-ai`/`resource` 域在约 1 秒内自动回读 |
| `resource skill import` | `["resource"]` | ShortTransactionOnly | `skills.json`、技能目录与本地 git auto-commit（URL 在 `resource-op.lock` 与全局写锁外 clone）；资源库技能列表/分组自动重读 |
| `resource mcp create` / `update` / `delete` | `["resource"]` | Exclusive（内部持 `resource-op.lock`） | `mcp.json` 与本地 git auto-commit；MCP 设置列表订阅 `resource` 域自动重读 |
| `cli install-skill` | `["resource"]` | Exclusive（内部持 `resource-op.lock`） | 幂等 upsert 内置技能到资源库（首次 `installed`、重复 `updated`）；资源库列表自动重读 |
| `cli path-status` / `cli set-path` | `[]` | 无写锁 | 只读 PATH 状态或仅改系统用户 PATH（Unix 不改 shell rc），不改 RepoMeow 数据域 |
| `ai config-get` / `models` / `test` / `usage-summary` / `usage-log` / `builtin-providers` | `[]` | 无写锁 | 只读查询/远端模型与连通性探测（`models`/`test` 不写 `ai-config.json`；`config-get` 按当前代码声明 `[]`） |
| `ai config-save` / `provider-set` / `provider-delete` / `import-cc-switch` / `usage-clear` | `["ai"]` | Exclusive（业务内另持 `ai-config.lock`） | `ai-config.json` 原子写或 `ai_usage_log` 清空；`config-save` 支持 `--expected-hash` CAS（冲突 `ai_config_conflict` 退出 1 不写），`provider-set`/`provider-delete` 在短锁内单厂商合并不动其它 provider；GUI AI store/设置草稿按 `ai` 域失效回读（带 `configHash` CAS 与冲突回读提示） |
| `prompt set` | `["prompt"]` | Exclusive | `prompts/*.md`（读写同文件锁）；未编辑字段自动更新，编辑中字段保留提示 |
| `account add` / `update` / `remove` | `["account"]` | Exclusive（token stdin/文件在锁前预读） | `git_accounts`；账号设置列表刷新 |
| `account list` / `repos` / `cli-status` | `[]` | 无写锁 | 只读账号预览、远端仓库或本机 gh/glab 探测 |
| `file save` | `["file","script","wiki"]` | Exclusive（内容/expected 在锁前预读） | 项目内文本（支持 `--stdin` 与 `--expected-*` 乐观锁）；后端 walk/Git 缓存、资产 LRU、文件树与预览刷新 |
| `file list` / `search` / `search-text` | `[]` | 无写锁 | 只读文件浏览/搜索 |
| `settings set` | `["settings"]` | Exclusive（patch 在锁前预读，写时另持 `settings.json.lock`） | `<数据根>/settings.json` 白名单浅合并后 `atomic_write` 原子替换（**全有或全无**，非白名单键保留；自然 JSON 输入落盘为前端兼容格式）；前端 `settings` store 订阅 `settings` 域 `fileStore.reload()` 回填所有持久化 ref（含 `jdkSettings`、`aiConcurrency`）与托盘/菜单 |
| `settings get` / `toolchain *` / `jdk *` | `[]` | 无写锁 | 只读白名单设置、本地/远端工具链与 JDK 探测（`jdk list` 读 `jdkSettings`） |
| `chat send` / `session-list` / `session-get` / `session-delete` | `[]` | 无全局写锁（SQLite 事务；`chat send` 在 `lock_policy` 标记 `ShortTransactionOnly` 但因写域空不取 `cli-write.lock`） | 直接事务读写 `projects.db` 的 `chat_history` / `chat_active_sessions`（与桌面 ChatDock 同表，桌面打开会话列表可读到最新持久化数据），不发布全局写域版本、不触发无关缓存刷新 |

每个数据域的版本均保留，连续两个 CLI 进程修改不同域不会覆盖失效信息。前端聚合缓存、项目列表与 AI 配置读取带请求代次保护，避免较早请求覆盖新值；Wiki 原有 loadVersions 与报告请求 token 继续生效。缓存项目页仍存在于原页面作用域中。

## 一致性与失败语义

- 同数据目录的普通 CLI 快写命令通过 `cli-write.lock` 串行执行；长 AI 命令只在发布 revision 意图时短暂持有该锁，彼此及与快写之间不再全局串行，而是依赖 SQLite WAL/`BEGIN IMMEDIATE` 事务、10 秒 busy timeout 与 Wiki `operation_guard` 保证一致性。不同数据目录互不阻塞。
- JSON/项目文本以唯一临时文件原子替换，其他读者只看到完整旧版或新版。AI 配置的首次播种与保存共用进程间锁（`ai-config.lock`）；`ai config-save` 可传 `--expected-hash` 做 CAS（冲突 `ai_config_conflict` 退出 1），单厂商修改优先用 `ai provider-set`/`provider-delete` 在锁内合并而非全量覆盖。`settings set` 在独立 `settings.json.lock` 短锁内重读合并并全有或全无校验。资源库部署写用 `<数据根>/resource-op.lock` 跨进程锁保证 `--revision` 检查与写入同临界区（冲突 `project_ai_conflict` 退出 1），URL 导入 git clone 在锁外完成。
- 提示词的 CLI 读改写和 GUI 保存使用同一个文件锁，避免 CLI 只改一项时丢失其他并发修改。提示词集合仍是多个文件，进程异常时可能只完成部分文件；GUI 会回读实际结果。
- 同项目 Wiki 的 GUI/CLI 生成、增量更新、单页重生成、配置保存和删除共用操作锁；冲突操作返回错误，已有任务继续。锁放在 Wiki 目录旁，删除不会使锁失效。不同项目可独立生成。
- `code == "invalid_arguments"` 的参数错误一律返回 **2**（包括 Clap 解析阶段、报告正文空白/超限/非 UTF-8、通知 stdin 非法 JSON/空凭据或超限等运行时参数校验），且参数校验在获取写锁/发布版本前完成、不发布版本。其他业务/运行时错误返回 1；若已进入写命令，则发布保守失效，即使没有实际改变。已有实现中的多文件/数据库与文件组合操作不升级为跨资源事务，失败或崩溃后 GUI 回读已提交的实际状态，不显示虚构的成功结果。
- 未保存的 GUI 配置草稿一般继续保留；例外是 AI 设置已接入 `configHash` 乐观并发：GUI 自动保存若遇外部 CLI 修改导致 `ai_config_conflict`，会回读最新配置与 hash、重建草稿基线并 toast 提示外部冲突（不拿旧草稿覆盖外部修改）。通知渠道 GUI 写操作改为按 id 单行事务（upsert/patch/delete by id），不再用本地旧快照整表 DELETE 替换，避免与并发 CLI `notify` 写互相丢行。Wiki `config-set` 默认保留未传字段与未知扩展键（仅 `--reset-unspecified` 重置）。
- GUI/CLI 的 SQLite、settings store、AI、提示词、Wiki、资源库及工作日业务路径统一使用 `REPOMEOW_DATA_DIR`。必须在各进程启动前设为同一个绝对路径。终端请求遇到已运行 GUI 的数据目录不同会拒绝执行，防止写入另一目录。

## 可复现验证入口

```powershell
pnpm install --frozen-lockfile
pnpm lint
pnpm test:unit
pnpm build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo build --release --locked --bins --manifest-path src-tauri/Cargo.toml
pnpm test:cli --exe src-tauri/target/release/repomeow-cli.exe
pnpm test:cli:shells --exe src-tauri/target/release/repomeow-cli.exe
powershell -NoProfile -File scripts/test-cli.ps1 -Exe src-tauri/target/release/repomeow-cli.exe
pwsh -NoProfile -File scripts/test-cli.ps1 -Exe src-tauri/target/release/repomeow-cli.exe
pnpm tauri build --bundles nsis
```

Node.js 回归（`scripts/test-cli.mjs`，零第三方 npm 依赖，仅 import 同目录 `cli-test-util.mjs` 与 Node 内置模块）校验 PE console 标志（仅 Windows 检查 PE 头）、无 TTY 下 UTF-8/流分离/0/1/2、增删改/归档、报告分页/导出防覆盖/单项调度原子维护、`file save --stdin` 与乐观锁、Hook 无头本地执行与 update/reorder/clear-runs、通知 provider 归一/server 回显/脱敏、账号 token-stdin 与 AI provider/CAS、`resource` MCP 写与项目 revision 冲突/内置技能幂等自举、`settings` 全有或全无、`toolchain`/`jdk`/`chat` 参数与只读契约、失败写入、隔离目录与并发写。PowerShell 回归检查直接重定向、管道、变量接收和退出码（`test-cli.ps1` 自身固定 4 次业务调用，无独立 `calls` 计数断言）。`quality.yml` 对 `main`/`dev` PR 与 push 运行这些检查：Windows rust job 跑 release `test-cli.mjs`、`test-cli-shells.mjs` 与两版 PowerShell；**macOS `macOS tests` job 在 Rust 测试之后跑 `cargo build --locked --bin repomeow-cli` 与 `node scripts/test-cli.mjs --exe src-tauri/target/debug/repomeow-cli`**（全部使用临时 `REPOMEOW_DATA_DIR`、假 HOME 与 `127.0.0.1` fixture，不触碰 self-hosted 本机业务数据或启动 GUI）。

Windows 的退出码回归必须运行 `pnpm test:cli:shells --exe <程序>`（需要同时安装 Windows PowerShell 5.1 和 PowerShell 7）。它按 Actions 的方式为脚本添加 `$ErrorActionPreference = 'stop'` 前缀及 `exit $LASTEXITCODE` 尾部判断，分别检查两种 shell 的正常完成退出 0、故意断言失败及清理失败退出 1，并检查断言失败时仍清理隔离数据目录。测试宿主先设置 UTF-8 输出，保证本地化 PS 5.1 的诊断文本也可严格解码；不改退出码包装。清理失败由包装脚本临时替换 `Remove-Item` 注入，遗留的测试目录由 Node 外层临时目录统一回收。仅运行 `-File test-cli.ps1` 不能覆盖这层宿主包装。脚本保留 CLI 业务退出码 1/2 的断言，只有全部断言和清理成功后才输出 `passed:true` 并显式 `exit 0`。

### Node.js 驱动迁移与覆盖对应

迁移基准为 PR #9 的 `febbe26fc9688dd503d588964f3b4afbe62cce1b`（开发基线 `dev` SHA 仍见本文开头）。两个旧测试驱动已移除，改用 `scripts/test-cli.mjs` 和 `scripts/test-cli-shells.mjs`，共用内置模块辅助文件 `cli-test-util.mjs`；无新增依赖或测试解释器要求。使用项目现有 Node engines `^20.19.0 || >=22.12.0`、pnpm 11.10.0，Quality 继续使用 Node 22。已编译 CLI 的日常使用无需 Node/pnpm。

| 迁移前覆盖 | Node.js 对应及保留的检查 |
| --- | --- |
| console 目标、help/version、参数/业务失败 | PE subsystem=3；帮助不建数据目录；0/1/2 及错误 JSON 三字段；成功 stderr/失败 stdout 为空 |
| UTF-8、文件原始字节、JSON | 子进程 stdout/stderr 为 Buffer；TextDecoder fatal 严格解码（额外验证拒绝非法字节）；文件字节一致；JSON.parse |
| 增改删/归档、失败写入 | 同顺序的项目、标签、命令、pin/hidden、文件、AI、调度、用量、账号本地 HTTP fixture、Wiki 调用；保留越界拒绝、无效配置不覆盖等断言 |
| 并发及隔离 | 8 个标签、2 类提示词、4 次文件写入并行；验证不丢更新/不撕裂；不同数据目录隔离；域版本存在 |
| Windows PATH、cmd 原始重定向 | 实际 cmd 中从 PATH 查找 console；0/1/2 三次调用、磁盘原始 UTF-8、流分离与 JSON（历史迁移基准数字：当时 Windows 59 次 / 其它平台 56 次；**现行 `scripts/test-cli.mjs` 总计为非 Windows 224 次、Windows 227 次**） |
| Actions/PowerShell 六组 | 实际 PS 5.1/7 各执行正常、故意断言失败、清理失败；退出 0/1/1；失败不输出成功；断言失败清理；模拟清理失败遗留数据由外层回收 |
| 临时资源/异常路径 | try/finally 回收临时目录及 HTTP fixture；并发组用 Promise.allSettled 收齐子进程后传播失败，避免清理时仍有写入；每个子进程 60 秒超时 |

## 验证记录

2026-11-12 Node.js 驱动迁移验证：

- Node 24.21.0 经上述两个 pnpm 入口通过：`{"passed":true,"calls":59,...}`；六组 shell 场景正常/断言失败/清理失败分别为 0/1/1。另用 `pnpm dlx node@22.23.4 scripts/test-cli.mjs --exe <程序>` 及相应 `test-cli-shells.mjs` 验证 Node 22，结果相同；项目 engines、packageManager 和锁文件未改。
- 直接提取 `CLI.md` 的 Node 示例实测 PATH 调用，成功返回 JSON，参数错误通过错误 JSON 抛出异常。lint、三个新模块语法及差异检查通过。
- 迁移前提交 `febbe26fc9688dd503d588964f3b4afbe62cce1b` 的 Quality 运行 `43129550566` 已成功，包括 CLI 与两个实际 PowerShell 步骤；这是迁移基准的结果，迁移提交的 CI 需单独核对。本轮未改产品业务代码，复用同一 release 程序，未重跑 Rust/前端全量测试或 GUI 实测。

2026-11-12 CI 退出码修复验证：

- 新增 Actions 包装回归在旧脚本上复现 `passed:true` 后进程退出 1；旧验证仅运行 `-File`，未覆盖 runner 的退出码处理。
- 迁移前驱动六组通过：Windows PowerShell 5.1.26100.9836 / PowerShell 7.7.0 各自正常退出 0、故意断言失败退出 1、清理失败退出 1；失败不输出成功，断言失败后仍清理测试目录。59 次 release CLI 回归通过。该轮仅修改测试脚本、CI 和说明，使用已有 release 程序，未重跑 Rust/前端全量测试。

2026-11-11 Windows 本机验证：

- `pnpm lint`、`pnpm format:check`、`pnpm build` 通过；前端 76 个文件、601 项测试通过，首屏入口 148.1 KiB。
- Rust：批量运行与定向复测分批覆盖 1124 项通过、7 项原有 ignored。新写锁、并发域版本、Wiki 冲突、失败失效及技能入口契约测试均通过。
- 两项既有 `agent::harness::env::tests::exec_timeout_kills_command` / `exec_abort_cancels_command` 在沙箱内未能终止循环子进程，首轮全量检查中止；在系统上下文单独复测两项均通过，遗留循环也已清理。首轮 Git/Wiki 测试失败在沙箱外均通过。现有 `cargo fmt --check` 在未改动的上游文件中也有差异，改动的 Rust 文件已单独格式化。
- 优化 release console PE subsystem=3；迁移前驱动 59 次调用通过，含 cmd 原始 UTF-8 重定向、PATH 命中、账号本机 API 样本、增删改、并发写入和隔离目录。Windows PowerShell 5.1.26100.9836 与 PowerShell 7.6.9 的 `test-cli.ps1` 均通过。
- 使用独立 `com.repomeow.tzd85.test` identifier/productName、数据目录和 WebView profile 构建优化 release GUI，经 CDP 连接实际 WebView 验证：项目增改/归档/恢复/删除、标签、自定义命令增改删、pin 级联、脚本扫描与隐藏/恢复、README 当前预览、提示词外部更新与未保存草稿、AI 配置、账号增改删、系统调度、Wiki 删除、报告删除均自动刷新。三次测量分别为 845ms、119ms、331ms，未手动刷新或重启页面。
- Wiki/报告使用本地固定数据，未调用付费 AI。未实测托盘弹窗、交互式 ConPTY、macOS/Linux 包。本机已有用户 GUI 在运行，未执行会关闭同名进程的 NSIS 静默安装；安装包生成成功，脚本包含 console 的安装/卸载项，隔离 PATH 调用通过。正式升级安装、更新签名及托盘窗口由质量工程师补验。
- 仅重新 bundle 已打过类型标记的同一测试二进制时，Tauri 提示找不到原始 `__TAURI_BUNDLE_TYPE` 标记；最终 NSIS 生成退出码为 0。本次未发布或执行 updater 签名。

分批库测试命令（在系统上下文执行）：

```powershell
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- --skip agent::harness::env::tests::exec_timeout_kills_command --skip agent::harness::env::tests::exec_abort_cancels_command
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cli::skills::tests::builtin_skills_use_path_command
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib agent::harness::env::tests::exec_ -- --test-threads=1
```

本次测试 GUI、重复握手实例、HTTP 桥接器及遗留测试循环均已关闭，未终止用户已安装的 RepoMeow。
