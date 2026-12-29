## 基准与关键设计

基线：`dev` / `a2ea6edba167d9a4c6a25b39672c0c368f5cdab7`。

Windows GUI 子系统无法让 shell 可靠等待。新增 `repomeow-cli` console 二进制，直接调用现有 `cli::run_cli_blocking()`，与 GUI 共用命令实现但不启动 Tauri。Cargo `default-run=repomeow` 保持桌面开发入口；Tauri 自动构建、安装两个 Cargo binary。GUI 名称、快捷方式和更新入口保留。

同步采用数据根目录内的 `cli-write.lock` 与 `cli-revisions.json`。普通 JSON/DB 快写在解析成功、业务写入前取得 OS 排他文件锁并持有到命令结束；进程崩溃也由 OS 释放锁，无需清理“陈旧锁文件”。长 AI 生成命令（`wiki generate`、`wiki update`、`report generate`，以及按命令路径纳入的 `wiki regenerate-page`、`chat send`）采用 `ShortTransactionOnly`：只在 `cli-write.lock` 短临界区内读取并原子发布各数据域的单调递增意图版本，随后立即释放全局文件锁，再执行 AI/网络/落盘；落库与落盘由 SQLite `BEGIN IMMEDIATE` 短事务和 Wiki 目录 `operation_guard` 保护，避免长推理阻塞无关的 `tag`/`pin` 快写。读命令和参数错误不发布版本（AI 配置读取可能播种文件，按写入处理）。`cli-revisions.json` 一律经同目录唯一临时文件写入、`sync_all` 后原子 rename 替换；GUI 后端每 500ms **无锁读取**该文件，不再对 `cli-write.lock` 做 `try_lock_shared` 跳过，读取/解析失败保留上次成功值并记 debug 日志（返回 `None` 不清空 revision）。检测变化后先失效扫描/Git 缓存、唤醒调度，再广播 `data://cli-changed`。各窗口按域失效前端 LRU 并回读，保留原页面实例；前端另以 750ms 检查持久化快照兜底启动和漏收事件。事件没有内容、路径、凭据或业务数据。

正常刷新时限：后端在 CLI 完成后 500ms 内发现，正常约 1 秒加查询耗时；多次刷新顺序执行、合并中间变化，读取失败重试。系统休眠、WebView 暂停、长查询和持续写入时不能承诺可见刷新的硬实时上限。调度唤醒由后端负责，不依赖隐藏窗口的 JS 计时器。GUI 停止时无需通知，重开时正常从持久层加载。

## 写入与缓存清单

> 注：本节源自基线 `a2ea6ed` 的设计记录，后续写命令与写域演进已在下方表内补充（如 `workspace`、`hook`、扩展后的 `pin` 等），GUI 刷新列保留主要失效面描述。**当前精确的「命令 → 写域」映射以 `src-tauri/src/cli/mod.rs::write_domains` 为准**：例如 `project` 写操作声明 `project/tag/script/pin/hidden/report/wiki` 七域，`tag` 非 `list` 声明 `tag,project`，`script` 非 `list` 声明 `script,pin`，`file save` 声明 `file,script,wiki`，`ai` 写操作声明 `ai`，`report` 生成与调度保存声明 `report,ai`。

| CLI 路径 | 持久化 | GUI 刷新 |
| --- | --- | --- |
| project add/update/archive/unarchive/delete/set-* | projects.db；删除级联相关表 | 筛选列表、全量 ID 索引、归档列表、标签、详情、托盘、相关报告/Wiki |
| tag create/update/delete/set-project | tags/project_tags | 标签 store、项目索引及筛选结果 |
| script create/update/delete | custom_commands | 详情命令卡片、聚合 LRU、常用项 |
| pin set/update/reorder/reset（`pin` 除 `list` 外全部写域）/ hidden set | pinned_commands/hidden_items | `pin` 写声明 `pin` 域刷新 pin store 与卡片标记/排序/展示覆盖；`hidden set` 声明 `hidden` 域刷新脚本和 Compose 卡片隐藏状态 |
| workspace set/delete（`workspace` 除 `list` 外写操作） | workbench_workspaces / workbench_workspace_projects | 声明 `workbench` 写域；刷新工作台分组与成员关系（GUI 侧回读对应缓存） |
| hook save/delete/set-enabled | project_hooks（SQLite） | 声明 `script` 写域；桌面 Hook 配置页随之刷新（`hook run` 走桌面 IPC 执行，不发布持久化写版本） |
| report generate/history-delete/schedules-save/system-schedule-save | 报告/提交明细、报告调度及 system_schedules | 历史列表、展开报告、日历标注、调度设置；唤醒 scheduler/git monitor |
| ai config-save / 首次 config-get、models / test / usage-clear | ai-config.json、ai_usage_log | AI store、干净的设置草稿、模型选择器、用量统计 |
| prompt set | prompts/*.md | 提示词设置；未编辑字段自动更新，编辑中字段保留并提示 |
| account add/update/remove | git_accounts | 账号设置列表 |
| wiki generate/update/config-set/delete | wiki/<项目>/config.json、meta.json、pages、Wiki git、AI 用量 | 阅读 store、已打开的 Wiki 页、干净的配置对话框、用量统计 |
| file save | 项目内文本 | 后端 walk/Git 状态缓存、前端资产/聚合 LRU、文件树/当前预览、项目 AI 资产 |
| terminal input/create/start/stop/restart | GUI 内存会话与一次性 ipc 文件 | 原有桌面 IPC/terminal 事件；不走持久化版本 |
| project read-file/reports/commands、各 list/get（除播种） | 只读业务数据；可能有可再生工具缓存 | 不发布版本 |

每个数据域的版本均保留，连续两个 CLI 进程修改不同域不会覆盖失效信息。前端聚合缓存、项目列表与 AI 配置读取带请求代次保护，避免较早请求覆盖新值；Wiki 原有 loadVersions 与报告请求 token 继续生效。缓存项目页仍存在于原页面作用域中，未保存的命令、AI、提示词及 Wiki 配置草稿不因同步销毁。

## 一致性与失败语义

- 同数据目录的普通 CLI 快写命令通过 `cli-write.lock` 串行执行；长 AI 命令只在发布 revision 意图时短暂持有该锁，彼此及与快写之间不再全局串行，而是依赖 SQLite WAL/`BEGIN IMMEDIATE` 事务、10 秒 busy timeout 与 Wiki `operation_guard` 保证一致性。不同数据目录互不阻塞。
- JSON/项目文本以唯一临时文件原子替换，其他读者只看到完整旧版或新版。AI 配置的首次播种与保存共用进程间锁；全量配置保存按最后完成写入为准，不承诺合并两个全量草稿。
- 提示词的 CLI 读改写和 GUI 保存使用同一个文件锁，避免 CLI 只改一项时丢失其他并发修改。提示词集合仍是多个文件，进程异常时可能只完成部分文件；GUI 会回读实际结果。
- 同项目 Wiki 的 GUI/CLI 生成、增量更新、单页重生成、配置保存和删除共用操作锁；冲突操作返回错误，已有任务继续。锁放在 Wiki 目录旁，删除不会使锁失效。不同项目可独立生成。
- `code == "invalid_arguments"` 的参数错误一律返回 **2**（包括 Clap 解析阶段、报告正文空白/超限/非 UTF-8、通知 stdin 非法 JSON/空凭据或超限等运行时参数校验），且参数校验在获取写锁/发布版本前完成、不发布版本。其他业务/运行时错误返回 1；若已进入写命令，则发布保守失效，即使没有实际改变。已有实现中的多文件/数据库与文件组合操作不升级为跨资源事务，失败或崩溃后 GUI 回读已提交的实际状态，不显示虚构的成功结果。
- 未保存的 GUI 配置继续保留，用户选择保存时可能覆盖 CLI 更新；干净草稿自动采用外部版本。此规则在界面提示，不静默丢弃用户编辑。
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

Node.js 回归校验 release PE console 标志、无 TTY 下 UTF-8/流分离/0/1/2、增删改/归档、失败写入、隔离目录、并发标签/提示词/文本写入。PowerShell 回归检查直接重定向、管道、变量接收和退出码。Rust 回归验证写锁、失败失效、并发域版本；前端回归验证重叠请求、重试、作用域销毁及旧响应不能复活缓存。`quality.yml` 对 `dev` PR 运行这些检查。

Windows 的退出码回归必须运行 `pnpm test:cli:shells --exe <程序>`（需要同时安装 Windows PowerShell 5.1 和 PowerShell 7）。它按 Actions 的方式为脚本添加 `$ErrorActionPreference = 'stop'` 前缀及 `exit $LASTEXITCODE` 尾部判断，分别检查两种 shell 的正常完成退出 0、故意断言失败及清理失败退出 1，并检查断言失败时仍清理隔离数据目录。测试宿主先设置 UTF-8 输出，保证本地化 PS 5.1 的诊断文本也可严格解码；不改退出码包装。清理失败由包装脚本临时替换 `Remove-Item` 注入，遗留的测试目录由 Node 外层临时目录统一回收。仅运行 `-File test-cli.ps1` 不能覆盖这层宿主包装。脚本保留 CLI 业务退出码 1/2 的断言，只有全部断言和清理成功后才输出 `passed:true` 并显式 `exit 0`。

### Node.js 驱动迁移与覆盖对应

迁移基准为 PR #9 的 `febbe26fc9688dd503d588964f3b4afbe62cce1b`（开发基线 `dev` SHA 仍见本文开头）。两个旧测试驱动已移除，改用 `scripts/test-cli.mjs` 和 `scripts/test-cli-shells.mjs`，共用内置模块辅助文件 `cli-test-util.mjs`；无新增依赖或测试解释器要求。使用项目现有 Node engines `^20.19.0 || >=22.12.0`、pnpm 11.10.0，Quality 继续使用 Node 22。已编译 CLI 的日常使用无需 Node/pnpm。

| 迁移前覆盖 | Node.js 对应及保留的检查 |
| --- | --- |
| console 目标、help/version、参数/业务失败 | PE subsystem=3；帮助不建数据目录；0/1/2 及错误 JSON 三字段；成功 stderr/失败 stdout 为空 |
| UTF-8、文件原始字节、JSON | 子进程 stdout/stderr 为 Buffer；TextDecoder fatal 严格解码（额外验证拒绝非法字节）；文件字节一致；JSON.parse |
| 增改删/归档、失败写入 | 同顺序的项目、标签、命令、pin/hidden、文件、AI、调度、用量、账号本地 HTTP fixture、Wiki 调用；保留越界拒绝、无效配置不覆盖等断言 |
| 并发及隔离 | 8 个标签、2 类提示词、4 次文件写入并行；验证不丢更新/不撕裂；不同数据目录隔离；域版本存在 |
| Windows PATH、cmd 原始重定向 | 实际 cmd 中从 PATH 查找 console；0/1/2 三次调用、磁盘原始 UTF-8、流分离与 JSON；Windows 总计仍为 59 次（其他平台 56 次，不含 cmd） |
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
