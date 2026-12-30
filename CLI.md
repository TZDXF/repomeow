# RepoMeow CLI

`repomeow-cli` 是随桌面安装包提供的独立 console 程序，直接调用命令核心逻辑，无需初始化 Tauri 或 WebView。首参数命中内置子命令即进入 CLI 模式，执行完退出；Git 与 Docker 请直接调用其原生命令行工具（**外部终端裸跑系统 `git` 命令不会触发 RepoMeow 的阶段 Hook**）。

**是否启动/唤醒桌面 GUI**：
- 普通命令不打开窗口。会启动或唤醒同数据目录桌面程序的命令只有：**`terminal` 组**、以及**不带 `--headless` 的 `hook run`**（`hook run --no-wait` 不带 `--headless` 同样会拉起 GUI，只是不等待结果）。
- **不会为 Hook 或生成拉起桌面**：`hook run --headless`（本地无头执行全部 6 类 Hook）、`report generate`（默认本地无头执行 `before_report`/`report_after` Hook，`--no-hooks` 跳过）、`wiki update`（默认在确有页面更新时于 Wiki 目录锁释放后本地无头执行 `wiki_update` Hook，`--no-hooks` 跳过）、`report schedule-run`（本地无头跑完整调度与报告 Hook）和 `wiki generate`/`wiki regenerate-page`（不触发 Hook）。部分写操作（`report history-create`、`report history-update`、`report schedule-run`）落库后会通过**非拉起桥接**尝试向已在运行的桌面补发事件——桌面不在则跳过，绝不拉起。
- `service` 由独立隐藏 runner 以 PTY 无头运行，不依赖桌面窗口；与桌面终端面板及 `terminal` 组**共用同一套 Runner、注册表与会话 ID**（id、注册表与命令历史元数据持久化；PTY 输出只存每代 2 MiB 内存环形缓冲，重启/停止清空、自然退出保留约 30 秒尾部、不落盘）。

## 输出、退出码与 stdin 约定

- **stdout 为 JSON**，退出码 `0`；例外：`--help` / `--version` 输出纯文本退出 0；`chat send --jsonl` 输出逐行 NDJSON 事件流（每行带 `type`，末行 `type:"done"`，不夹杂其它文本）。
- **正文不默认截断**：`report generate` 默认在 `result`（以及分作者 `reports[i].result`）返回**完整 Markdown 正文**（`resultTruncated:false`），只有加 `--preview`（4 KiB）或 `--preview-max-bytes <N>` 才截断；`report history-get` 始终返回完整正文；`chat send` 不加 `--jsonl` 时输出单个最终 JSON。
- **失败与退出码**：失败时 stdout 为空（`chat send --jsonl` 中途致命错误时已发出的合法 NDJSON 行保留、不写 `done`），stderr 写 `{"code","message","detail"}` JSON：
  - 退出码 **2**：`code == "invalid_arguments"` 恒为 2——包含 Clap 参数缺失/互斥/未知参数/枚举解析失败，以及运行时参数校验、stdin 或输入文件超限/非 UTF-8/空白等。
  - 退出码 **1**：其它业务或运行时错误（如资源不存在 `project_not_found`/`schedule_not_found`、版本冲突 `ai_config_conflict`/`project_ai_conflict`/`save_source_changed`、Hook 失败 `hook_run_failed`/`hook_stage_blocked`、超时 `chat_timeout` 等）。
  - 细节例外：部分 scheduler 命令 stderr 前部可能有 `[scheduler]` 诊断日志行，最后一行是错误 JSON；`hook run` 失败时完整批次汇总 JSON 放在 `detail` 字符串字段中；`chat send` 被工具审批拦截时**退出码为 0**，以 `status:"approval_required"` 明确标识。
- **stdin 默认关闭不读**：CLI **默认不读取 stdin**（可安全关闭或置空），只有显式传 `--stdin` 才读取到 EOF 并做字节上限校验。所有 stdin 均在获取跨进程写锁前预读：
  - `notify add/update --stdin`：64 KiB（只接受 `webhookUrl`/`secret` 两键，非空）；
  - `account add/update --token-stdin`：16 KiB（自动 trim，非空）；`--token-file` 同限 16 KiB；
  - `report schedule-set --stdin`：64 KiB；`--file` 也限 64 KiB；
  - `settings set --stdin`：64 KiB；`--patch-file` 同限 64 KiB；
  - `ai provider-set --stdin`：64 KiB；`--file` 同限 64 KiB；
  - `resource mcp create/update --stdin`：1 MiB；`--file` 同限 1 MiB；
  - `file save --stdin`：512 KiB（去一个 UTF-8 BOM；`--content-file` 同限 512 KiB 但保留 BOM）；
  - `chat send --stdin`：1 MiB（去一个 UTF-8 BOM）；
  - `report history-create` / `history-update` `--stdin`：8 MiB（`--file` 先查大小再限长读取，上限同为 8 MiB，去 BOM）。
- **数据根与自动同步**：`REPOMEOW_DATA_DIR` 环境变量可覆盖数据目录（默认 `~/.repomeow`，进程启动前设置）。GUI 与 CLI 使用同一个 `REPOMEOW_DATA_DIR` 时，CLI 写命令发布对应 `write_domains` 的单调递增版本，GUI 后端每 500ms 无锁检查并广播 `data://cli-changed`，正常约 1 秒加查询耗时刷新对应视图；系统调度保存与报告/调度写会唤醒相应后台循环，无需重启桌面。原生输出始终为 UTF-8，不需要 TTY 或 PTY。
- **锁模式**：普通 JSON/DB 快写为 `Exclusive`（全程持 `cli-write.lock` 排他锁）；长任务（`wiki generate`、`wiki update`、`wiki regenerate-page`、`report generate`、`report schedule-run`）以及路径映射表中的 `chat send` 采用 `ShortTransactionOnly`——只在短临界区发布写意图版本后释放全局锁，靠 SQLite 事务、Wiki `operation_guard` 或资源库 `resource-op.lock` 保证一致性，不阻塞无关快写。其中 `chat send` 不声明 `write_domains`（`[]`），因此实际直接依赖 SQLite 事务读写会话，不占全局写锁也不发全局刷新。

## 配合 Skills 使用

打开「设置 → CLI」：

1. Windows 点击「添加到用户 PATH」并重启终端和 AI 工具；macOS / Linux 手动将包含 `repomeow-cli` 可执行文件的目录加入 PATH（可用 `repomeow-cli cli path-status` 查询状态；Unix 下 `cli set-path` 与 GUI 一样不改 shell rc）。
2. 点击「导入到资源库」将内置技能 `repomeow` 导入资源库，或在终端直接运行 `repomeow-cli cli install-skill`（幂等导入内置技能并写 `resource` 写域）；references 分为 `project.md` / `report.md` / `manage.md` / `settings.md`。
3. 在「项目 → AI 资源」将技能部署到各 agent 的 skills 目录（也可用 `resource project assign` CLI 完成指定 Agent 部署）。

技能入口 `SKILL.md` 含输出约定、安全契约与 **22 个顶层分组**路由，细分用法、参数默认值、JSON 字段和写域在 `skills/repomeow/references/` 下，agent 按需加载。技能通过 PATH 调用 `repomeow-cli`，不保存本机可执行文件路径；重复导入或 `cli install-skill` 只刷新资源库中的技能文本，已部署到各 Agent 目录的副本需重新 `assign` 或点「重新应用」后才同步。

## 安装与 AI 调用

桌面安装包同时提供 `repomeow`（GUI）和 `repomeow-cli`（console）。开发构建用 `cargo build --release --bins --manifest-path src-tauri/Cargo.toml`，打包用 `pnpm build:desktop`。`pnpm cli:dev -- project list` 运行 debug console 目标。Windows 在「设置 → CLI」添加用户 PATH，重启终端/AI 工具后执行 `Get-Command repomeow-cli` 与 `repomeow-cli --version` 核对；macOS 的 console 位于 `RepoMeow.app/Contents/MacOS`；Linux 按实际包安装位置使用。

```powershell
$env:REPOMEOW_DATA_DIR = 'C:\RepoMeowTest\data'
repomeow-cli project list > projects.json 2> errors.json
$exitCode = $LASTEXITCODE
$data = repomeow-cli project list | ConvertFrom-Json
```

PowerShell 5.1 按 `[Console]::OutputEncoding` 解码原生输出，`>` 默认写 UTF-16；接收中文前设置 `[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)`，管道传中文前设 `$OutputEncoding = [System.Text.UTF8Encoding]::new($false)`。它还可能把原生 stderr 包装为 `NativeCommandError`；精确 UTF-8 字节与错误 JSON 可用 Node.js 捕获，或使用 PowerShell 7.4+ 原生重定向 / `cmd /d /c`。各 shell 均可取得 0/1/2 退出码。

以下示例保存为 `.mjs` 后用 `node` 执行（已安装的独立 CLI 日常运行无需 Node.js）：

```javascript
import { spawnSync } from 'node:child_process';

const p = spawnSync('repomeow-cli', ['project', 'list'], {
  stdio: ['ignore', 'pipe', 'pipe'], timeout: 60_000,
  windowsHide: true, // 默认不开 shell，stdout/stderr 保留原始 Buffer
});
if (p.error) throw p.error; // 包括未安装/未配置 PATH、超时
if (p.signal || p.status === null) throw new Error('CLI 未正常退出');
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
const stdout = decoder.decode(p.stdout);
const stderr = decoder.decode(p.stderr);
if (p.status !== 0) {
  const failure = JSON.parse(stderr);
  throw new Error(`exit=${p.status}: ${failure.code}: ${failure.message}`);
}
const projects = JSON.parse(stdout).projects;
```

同步设计记录与验证入口见 [docs/TZD-85-console-sync.md](docs/TZD-85-console-sync.md)；现行精确的「命令 → 写域」映射以 `src-tauri/src/cli/mod.rs::write_domains` 为准（文档同步表见该文）。跨进程写冲突时 JSON/DB 命令依赖锁与事务，资源库部署写依赖 `--revision` 乐观锁（冲突退出 1），AI 配置全量保存支持 `--expected-hash` CAS（冲突 `ai_config_conflict` 退出 1），文件保存支持 `--expected-*`（冲突 `save_source_changed` 退出 1）。未保存的 GUI 表单草稿一般予以保留或提示外部变化（AI 设置在外部 hash 冲突时会回读最新配置并提示、不覆盖外部修改）。

## 顶层命令组（22 个）

完整参数与示例按域见 `skills/repomeow/references/`（与本文一致）：

### 1. `wiki`（[project.md](skills/repomeow/references/project.md#wiki-查询与管理)）

```powershell
repomeow-cli wiki dir -p <项目目录>
repomeow-cli wiki pages -p <项目目录>
repomeow-cli wiki read -p <项目目录> --page-id <页面id> [--offset-bytes 0] [--max-bytes 24576]
repomeow-cli wiki generate -p <项目目录> [--language zh-CN|en-US] [--concurrency 2]
repomeow-cli wiki update -p <项目目录> [--language zh-CN|en-US] [--fallback-regenerate] [--no-hooks]
repomeow-cli wiki regenerate-page -p <项目目录> --page-id <页面id> [--language zh-CN|en-US]
repomeow-cli wiki config-get -p <项目目录>
repomeow-cli wiki config-set -p <项目目录> [--model providerId/modelId] [--thinking high] [--concurrency 4] [--reset-unspecified]
repomeow-cli wiki delete -p <项目目录>
```

- `stale`（`wiki pages` 顶层与 `wiki read` 内）表示**整本**落后于当前 HEAD，`pages[]` 元素不含 `stale`。未生成报 `wiki_not_generated`、页不存在报 `wiki_page_not_found`（退出 1）。
- `wiki read`：`--max-bytes` 默认 24 KiB、范围 `1..=262144`（越界 `invalid_arguments` 退出 2）；按 UTF-8 字符边界切片，返回 `offsetBytes`/`nextOffsetBytes`/`truncated`，`offset` 超正文长度返回空 `content` 与 `truncated:false`。
- `wiki config-set`：**默认安全局部 patch**（保留未传字段与未知扩展字段；`--model ""`/`--thinking ""` 清空该项），`--reset-unspecified` 才整份重置；`concurrency` 限 1–8，`thinking` 限七档，`model` 必须在 `ai-config.json` 中存在，失败报 `invalid_arguments` 退出 2 不落盘。写域 `["wiki"]`。
- `wiki update` 语言默认跟随 `settings.json`（再回退 `zh-CN`；`generate` 默认仍 `zh-CN`）；**CLI 默认增量失败直接报错退出 1 而不整本重生成**（区别于 GUI 手动 update 失败自动整本 generate），`--fallback-regenerate` 才自动整本回退（返回 `fellBackToGenerate:true` 等，回退路径不触发 Hook）。默认在有页面更新时于 Wiki 锁释放后**本地无头执行 `wiki_update` Hook**（`--no-hooks` 跳过），不拉起桌面。
- `wiki regenerate-page` 只重生成指定单页、复用 `config.json` 模型/思考、暂存校验原子替换，不触发 Hook、不发通知。`generate`/`update`/`regenerate-page` 写域均为 `["wiki","ai"]` 且走 `ShortTransactionOnly`。

### 2. `project`（[project.md](skills/repomeow/references/project.md)）

```powershell
repomeow-cli project list [--archived]
repomeow-cli project get -p <项目目录>
repomeow-cli project add -p <项目目录> [--name 名称] [--description 描述]
repomeow-cli project update -p <项目目录> [--name 名称] [--description 描述]
repomeow-cli project archive -p <项目目录> / unarchive / delete
repomeow-cli project set-favorite -p <项目目录> --enabled true|false
repomeow-cli project set-auto-pull -p <项目目录> --enabled true|false
repomeow-cli project set-wiki-auto-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-git-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-wiki-update -p <项目目录> --enabled true|false
repomeow-cli project read-file -p <项目目录> --path src/lib/ai.ts [--offset-line 1] [--max-lines 400]
repomeow-cli project reports [-p <项目目录>] [--limit 10] [--offset 0]
repomeow-cli project commands -p <项目目录>
repomeow-cli project visits
repomeow-cli project assets -p <项目目录> [--kind npm,compose,java]
```

- 项目通知开关在 `project set-notify-*`（写域 `["project"]`）。`project visits` 归 `project`（不在 `workspace`）。`read-file` 基于前 512KB 预览、带 1-based 行号前缀。
- `project reports` 返回不含正文的摘要，`--limit` 默认 10、收敛到 `1..=200`，`--offset` 默认 0（只读 `[]`）。`project assets` 扫描目录资产（不要求登记，`--kind` 支持 `npm,compose,java` 逗号分隔），返回 `{projectPath,kinds,npm?,compose?,java?}`（只读 `[]`）。其余 `project` 写命令写域 `["project","tag","script","pin","hidden","report","wiki"]`。

### 3. `workspace`（[project.md](skills/repomeow/references/project.md#工作空间与访问统计)）

```powershell
repomeow-cli workspace list
repomeow-cli workspace set [--id <id>] --name <名称> [-p <项目目录>]...
repomeow-cli workspace delete --id <id>
```

`set` 为**整组成员覆盖**（漏传 `-p` 清空成员；改前先 `workspace list` 合并）。写域 `["workbench"]`（`list` 只读 `[]`）。

### 4. `report`（[report.md](skills/repomeow/references/report.md)）

```powershell
repomeow-cli report generate -p <目录1>[,<目录2>] --period-type daily|weekly [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD] [--author-mode all|me|custom] [--author "<AUTHOR>"]... [--split-by-author] [--language zh-CN|en-US] [--no-hooks] [--preview] [--preview-max-bytes N] [--dry-run]
repomeow-cli report history-create -p <目录> --period-type daily|weekly [--date-from ...] [--date-to ...] [--no-notify] (--content ... | --file ... | --stdin)
repomeow-cli report history-update --id <id> [--notify] (--content ... | --file ... | --stdin)
repomeow-cli report history-get --id <id>
repomeow-cli report history-delete --id <id>
repomeow-cli report history-list [--project-id <id> | -p <目录>] [--date-from ...] [--date-to ...] [--period-type daily|weekly] [--tag-id <id>] [--limit 50] [--offset 0]
repomeow-cli report authors -p <目录> [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD]
repomeow-cli report history-export --id <id> [--id <id2>] [--file <路径或目录>] [--overwrite] [--language zh-CN|en-US]
repomeow-cli report schedules
repomeow-cli report schedules-save --file <完整调度数组.json>   # 危险:全量覆盖
repomeow-cli report schedule-set (--file <json> | --content '<json>' | --stdin)
repomeow-cli report schedule-delete --id <id> [--if-exists]
repomeow-cli report schedule-run --id <id> [--wait]
repomeow-cli report system-schedules
repomeow-cli report system-schedule-save --enabled true|false --interval-minutes 10
```

- `generate`：默认返回完整正文、本地无头执行 `before_report`（失败中止报 `hook_stage_blocked` 退出 1）与 `report_after`（落库后同步等待，失败不撤销报告）；`--preview`（4 KiB）/`--preview-max-bytes`（1..=8388608，0 退出 2）才截断；`--dry-run` 不调 AI/不跑 Hook/不写库。写域 `["report","ai"]` + `ShortTransactionOnly`。
- `history-create` / `history-update` 正文上限 8 MiB、三选一必填，写域均为 `["report"]`（`history-delete` 为 `["report","ai"]`），锁模式均为 `ShortTransactionOnly`（落库短事务提交并释放连接锁后才发 HTTP 通知，不持 `cli-write.lock` 跨网络请求）。`history-create` **默认向启用且订阅 `report` 事件的渠道投递一次报告通知**（复用定时报告 `report_message` 格式，写 `notify_log`，0 渠道订阅则不发），`--no-notify` 仅写库不发；`history-update` 默认不重发推送，加 `--notify` 才对更新后正文重发一次。两者返回 JSON 均含 `notify:{attempted,sent,failed}`（不发通知时全 0）与 `desktopNotified`（非拉起桥接 `report://generated` 投递结果），并额外补发一次提交后的 `report` revision 供 GUI 自动刷新。**通知失败不回滚报告、退出码仍为 0**：投递失败如实体现在 `notify.failed` 与 `message` 提示中（详情见 `notify log`，已脱敏），切勿因通知失败重跑 `history-create` 造成重复报告。
- `history-list` 返回 `{reports:[摘要],total,limit,offset}`（`--limit` 1..=500，`--project-id` 与 `-p` 互斥，非法过滤退出 2）；`authors` 返回 `authors[].commit_count`（下划线）；`history-export` 原子写、默认防覆盖（已存在报 `file_exists` 退出 1，`--overwrite` 才覆盖；单 id 的 `--file` 是文件路径，多 id 是目录）。这三者与 `history-get` 写域均为 `[]`。
- 调度维护优先用 `schedule-set`（事务 upsert 单条、≤64 KiB、保留 `last_run_at`）与 `schedule-delete`（`--if-exists` 幂等），不要用 `schedules-save` 改单条（它会全量删改）。`schedule-set`/`schedule-delete` 写域 `["report","ai"]`（`Exclusive`）。`schedule-run` 无头同步执行完整调度（含报告 Hook、落库、通知渠道投递与非拉起桌面事件），写域 `["report","ai"]`、锁模式 **`ShortTransactionOnly`**。`system-schedule-save` 写域 `["report","ai"]`，桌面立即感知唤醒 Git 检查循环，无需重启。

### 5. `tag` / 6. `script` / 7. `pin` / 8. `hidden`（[manage.md](skills/repomeow/references/manage.md)）

```powershell
repomeow-cli tag list / create / update / delete / set-project -p <目录> [--tag-ids 1,2]
repomeow-cli script list / create / update / delete -p <目录> ...
repomeow-cli pin list [-p <目录>]
repomeow-cli pin set -p <目录> --kind <kind> --target-key <key> --pinned true --label <名> --command <命令> [--cwd <目录>]
repomeow-cli pin set -p <目录> --kind <kind> --target-key <key> --pinned false
repomeow-cli pin update / reorder / reset -p <目录> ...
repomeow-cli hidden list -p <目录>
repomeow-cli hidden set -p <目录> --kind <kind> --target-key <key> --hidden true|false
```

- **`pin set --pinned true` 时 `--label` 与 `--command` 必填且非空白**（缺省报 `invalid_arguments` **退出 2**，在打开 DB 前拦截）；`--pinned false` 无需提供。`tag update` 省略 `--color` 会重置为 `#3b82f6`；`script update` 省略 description/icon 会清空。`tag set-project` 省略 `--tag-ids` 清空绑定。
- 写域：`tag` 非 list 为 `["tag","project"]`，`script` 非 list 为 `["script","pin"]`，`pin` 非 list 为 `["pin"]`，`hidden set` 为 `["hidden"]`。

### 9. `hook`（[manage.md](skills/repomeow/references/manage.md#项目阶段-hook)）

```powershell
repomeow-cli hook stages / list / runs
repomeow-cli hook save --project-id <id> --stage <阶段> --kind <6类之一> --target-key <key> ...
repomeow-cli hook update --id <hookId> [--stage ...] [--kind ...] [--target-key ...] [--label ...] [--args ...] [--action-config ...] [--working-dir ...] [--enabled true|false]
repomeow-cli hook reorder (-p <目录> | --project-id <id>) --stage <阶段> --ids <id1,id2,...>
repomeow-cli hook clear-runs (-p <目录> | --project-id <id>) [--stage <阶段>]
repomeow-cli hook set-enabled --id <hookId> --enabled true|false
repomeow-cli hook delete --id <hookId>
repomeow-cli hook run (-p <目录> | --project-id <id>) --stage <阶段> [--work-dir <目录>] [--headless] [--timeout-secs 900] [--no-wait]
```

- 10 个阶段、6 种 `kind`（`packageScript`/`customCommand`/`inlineCommand`/`dockerCompose`/`webhook`/`aiPrompt`）。`save` 仅创建；局部修改用 `update`（未传字段保留，至少传一项否则退出 2；`--args ""` 清空；不存在报 `hook_not_found` 退出 1）。`reorder` 要求 `--ids` **无遗漏无重复地等于该阶段全部 id**（否则退出 2）。`clear-runs` 返回 `deleted` 条数。配置写命令写域均 `["script"]`。
- **`hook run` 默认桌面模式**：走桌面 IPC，桌面未运行**会拉起 GUI**，`--no-wait` 只立即返回 `batchId` 不阻止拉起。加 **`--headless`** 则全程本地无头执行（绝不拉桌面），支持全部 6 类 `kind`；命令类在非 PTY shell（`sh -c` / `cmd /C`）运行，`session_id` 为 `null`、不关联桌面终端 Tab、不发桌面系统通知。`--headless --no-wait` 互斥拒绝（`invalid_arguments` 退出 2，进程退出前须等子进程收尾）。失败退出 1、`code="hook_run_failed"`、汇总 JSON 在 `detail` 中。

### 10. `notify`（[settings.md](skills/repomeow/references/settings.md#通知渠道)）

子命令：`kinds`、`events`、`list`、`get --id`、`add`、`update`、`set-enabled`、`set-events`、`test --id`、`log [--limit]`、`delete --id`（参数同上文帮助，`--stdin` 传凭据 JSON 最安全）。

- `events` 支持 `git_update`/`wiki_update`/`app_update`/`report`。**项目级通知开关不在 `notify`，在 `project set-notify-git-update` / `set-notify-wiki-update`**；Wiki 通知前提还包括项目 `wiki_auto_update` 开启**或全局 `wikiAutoUpdate` 开启（开启时项目勾选被忽略）**。
- **GUI 与 CLI 都不原地改 kind/provider**：`notify update` 保留原 kind 且拒绝改 provider（CLI 真改 provider 报 `notify_channel_invalid` 退出 1 并提示「请新建渠道」；GUI 编辑弹窗 kind/provider 下拉已禁用）——换类型或中继请新建渠道。`provider` 与 `targetType` 大小写不敏感并归一小写（`OneBot` → `onebot`）。
- `options.server` 现在**正常回显**（非凭据，不再打 `***`）；仍只给 `webhookUrlSet`/`secretSet` 不回 `webhookUrl`/`secret` 明文。`--stdin` 只收 `webhookUrl`/`secret` 键、上限 64 KiB、值非空校验。`notify test` 失败输出已脱敏且无 `code=... message=` 二次包裹（webhook 末段 ≥4 字符 token 亦 scrub 为 `***`）。写命令写域 `["notify"]`，读命令 `[]`。GUI 自身增改/启停/删除已改用单行事务命令 `upsert_notify_channel`/`patch_notify_channel`/`delete_notify_channel_by_id`，不再整表替换误删并发新增渠道。

### 11. `resource`（[settings.md](skills/repomeow/references/settings.md#资源库与部署)）

```powershell
# 只读查询与部署快照(默认 mcp 脱敏;快照含各 kind 的 revision)
repomeow-cli resource skill list|groups|get|read|files|read-file ...
repomeow-cli resource mcp list / get --id <id> [--show-secrets]
repomeow-cli resource project -d <目录> [--kind skills|mcp]
repomeow-cli resource global [--kind skills|mcp]

# 资源库写
repomeow-cli resource skill import (--folder <目录> | --archive <zip> | --url <git仓库URL>) [--group <id或名称>]
repomeow-cli resource mcp create (--file <json> | --stdin)
repomeow-cli resource mcp update --id <id> (--file <json> | --stdin)
repomeow-cli resource mcp delete --id <id>

# 项目部署/认领写(均需 --kind 与 --revision)
repomeow-cli resource project add -d <目录> --kind skills --ids <id1,id2> --revision <rev>
repomeow-cli resource project assign -d <目录> --kind skills --id <id> --agents claude,codex --revision <rev>
repomeow-cli resource project remove -d <目录> --kind skills --id <id> [--agents ...] --revision <rev>
repomeow-cli resource project claim -d <目录> --kind skills --source <path> [--name <mcp名>] --revision <rev>
repomeow-cli resource project import-local -d <目录> --kind skills --source <path> [--name <mcp名>] --revision <rev>
repomeow-cli resource project repair -d <目录> --kind skills --id <id> --agent claude --action reapply|detach --revision <rev>

# 全局 Agent 写(均需 --agent/--kind/--resource/--revision)
repomeow-cli resource global assign|remove --agent <agent> --kind skills --resource <id> --revision <rev> [--force]
repomeow-cli resource global import --agent <agent> --kind skills --resource <local:id> --revision <rev>
```

- **脱敏字段**：`mcp list`/`get` 默认把 `command`、所有 `args`、`url`、`env` 和 `headers` 的值全部置 `"***"`；`--show-secrets` 与 `create`/`update` 输出含明文，勿外发。
- **关键语义**：`resource project add` 只加 **shortlist 候选列表**，不自动部署到 Agent（部署用 `assign`，且 `assign --agents` 是完整期望集合，未列出者会解除）；`resource skill import --url` 是 **Git 仓库地址**（锁外克隆）；`mcp update` 是**完整替换**非 patch；`global import` 是把 Agent 本地资源入库认领而非备份恢复。
- **锁与 revision**：跨进程 `resource-op.lock` 内校验并比对 `--revision`，冲突报 `project_ai_conflict` / `resource_library_global_import_stale` **退出 1**。写域：project/global 写为 `["project-ai","resource"]`；skill import / mcp 增改删为 `["resource"]`（`skill import` 为 `ShortTransactionOnly`）。前端 `resource` 与 `project-ai` 订阅自动刷新（约 1 秒）。

### 12. `cli`（[settings.md](skills/repomeow/references/settings.md#cli-自举组)）

`cli install-skill [--name repomeow]`（内置技能幂等导入资源库，写域 `["resource"]`）、`cli path-status`（只读 PATH 状态，含 `supported/directory/added/inPath/platform/manualHint`，写域 `[]`）、`cli set-path --enabled true|false`（Windows 写用户注册表并广播；macOS/Linux **不改任何 shell rc**，返回 `supported:false` 和手动配置提示，写域 `[]`）。

### 13. `ai`（[settings.md](skills/repomeow/references/settings.md#ai-接入配置与诊断)）

`config-get`（含明文 `apiKey` 与 `configHash`，只读 `[]`）、`config-save --file <f> [--expected-hash <h>]`（CAS 冲突 `ai_config_conflict` 退出 1）、`provider-set (--file|--content|--stdin) [--id]` 与 `provider-delete --id`（单厂商原子增删，写域 `["ai"]`，provider 不存在 `ai_provider_not_found` 退出 1）、`import-cc-switch [--path] [--dry-run] [--overwrite]`（默认同名 skip，`--overwrite` 才覆盖，写域 `["ai"]`）、`builtin-providers`、`models [--provider <id>]`、`test [--provider <id>] [--model <m>]`（`--model` 必须与 `--provider` 同用，单传退出 2；只读不写配置、写域 `[]`）、`usage-summary`、`usage-log`、`usage-clear`（后三写域除 `usage-clear` 为 `["ai"]` 外均为 `[]`）。

### 14. `prompt` / 15. `account`（[settings.md](skills/repomeow/references/settings.md)）

- `prompt get` / `prompt default` / `prompt set [--commit-file ...] [--report-file ...] [--report-weekly-file ...] [--clear]`（`set` 写域 `["prompt"]`）。
- `account list` / `account add --provider github|gitee|gitlab --label ...` / `account update --id ...` / `account remove --id`：token 优先 `--token-stdin` 或 `--token-file`（16 KiB、互斥、非空 trim；`update` 三者都不传保留原 token），避免 `--token` 进 shell 历史；写域 `["account"]`。另有 `account repos --account <id或0> [--owner ...] [--limit 100] [--page 1]` 与 `account cli-status [--provider gh|glab]`（均只读写域 `[]`）。

### 16. `file`（[settings.md](skills/repomeow/references/settings.md#项目文件)）

`file list` / `search` / `search-text`（只读 `[]`）；`file save -p <目录> --path <相对路径> (--content | --content-file | --stdin) [--expected-content | --expected-file]`：`--stdin` 512 KiB 去 BOM，三源互斥退出 2；expected 冲突报 `save_source_changed` 退出 1、原文件不变。写域 `["file","script","wiki"]`。

### 17. `chat`（[project.md](skills/repomeow/references/project.md#项目-ai-问答chat)）

```powershell
repomeow-cli chat send -p <目录> (--message <文本> | --content <文本> | --stdin) [--session-id <id>] [--model provider/model] [--thinking <档位>] [--jsonl] [--timeout-secs 300] [--auto-approve | --allow-tools bash,write]
repomeow-cli chat session-list -p <目录> [--limit 50]
repomeow-cli chat session-get --session-id <id> [-p <目录>]
repomeow-cli chat session-delete --session-id <id> [-p <目录>]
```

- 无头运行，会话存 `projects.db` 的 `chat_history`/`chat_active_sessions` 与桌面 ChatDock 互通；所有 `chat` 写域 `[]`（SQLite 事务保护）。`session-id` 严格限字母数字 `-` `_`（路径穿越退出 2）。
- 默认只放行沙箱内只读工具，`bash`/`write`/`edit` 默认拦截返回 `status:"approval_required"`（退出 0），需显式 `--auto-approve` 或 `--allow-tools`。默认 stdout 单 JSON，`--jsonl` 输出 NDJSON 且末行 `type:"done"`。写命令/三源互斥/超 stdin 上限等 `invalid_arguments` 退出 2，AI/超时等业务错误退出 1。

### 18. `terminal` 与 19. `service`（[manage.md](skills/repomeow/references/manage.md)）

- `terminal`（走桌面 IPC，**启动/唤醒桌面**）：`list`、`output`、`input`、`create npm`/`create custom`/`create shell [-p ...] [--shell ...] [--name ...]`、`start`、`stop`、`restart`（写域均 `[]`）。`terminal input` 返回 `{id,written:true,bytesWritten,enter}`（`written` 为布尔兼容字段，字节数读 `bytesWritten`）；未运行报 `service_not_interactive` 退出 1、不存在报 `service_not_found` 退出 1。
- `service`（本地无头直连共享 Runner，**不启动桌面**，写域均 `[]`）：`up`、`list`、`status`、`logs`（`--offset` 字节偏移）、`input`（返回 `{id,written:<字节数>,bytesWritten:<字节数>,enter}`）、`resize --id --cols --rows`（1..=1000）、`rename --id --name`（别名 `--label`，≤120 字符，只改 label 不改身份 name）、`history`、`restart`、`stop`、`remove`。
- **两者操作同一批共享会话、kind 限制已统一**：所有 kind 均可 `input`/`start`/`restart`（不再限 npm/custom），原「kind 限制是防绕过边界」说法作废。

### 20. `settings` / 21. `toolchain` / 22. `jdk`（[settings.md](skills/repomeow/references/settings.md#全局设置toolchain-与-jdk只读查询)）

- `settings get [--keys ...]` / `settings set (--patch <JSON> | --patch-file <f> | --stdin)`：仅 13 个白名单 key（`language`、`wikiAutoUpdate`、`aiConcurrency`、`terminal`、`macTerminal`、`worktreeDirTemplate`、`closeAction`、`theme`、`themeSkin`、`mdTheme`、`uiZoomPercent`、`developerMode`、`jdkSettings`），**任一非法全部不生效**（退出 2）。`set` 写域 `["settings"]`，GUI 自动重读。
- `toolchain list [--check-update]` 与 `toolchain check-update [--tool] [--current] [--refresh]`：只读探测/版本检查（写域 `[]`），不安装不修改工具链。
- `jdk list [--detected]` 与 `jdk remote [--vendor adoptium|zulu|openjdk]`：只读查 `jdkSettings`/本机/远端版本（写域 `[]`）。JDK 配置已迁移到后端 `settings.json` 的 `jdkSettings`（GUI 首次加载自动从旧 localStorage 迁移、后端为权威）。

## 开发

```powershell
pnpm cli:dev -- project list
```

运行独立 debug console 目标（`cargo run --bin repomeow-cli`，不开窗口），`--` 后为 CLI 参数。跨平台 Node 子进程回归用 `pnpm test:cli --exe <repomeow-cli 路径>`（当前共 224 次调用；Windows 含 cmd 原始重定向额外 3 次共 227 次）；PowerShell 回归用 `pnpm test:cli:shells` 与 `scripts/test-cli.ps1`（仅 Windows）。
