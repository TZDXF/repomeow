# RepoMeow CLI

`repomeow-cli` 是随桌面安装包提供的独立 console 程序，复用现有命令逻辑，无需初始化 Tauri 或 WebView。普通命令不打开窗口；`terminal` 命令与 `hook run`（以及实际更新了页面的 `wiki update` 触发 Hook）会通过 IPC 启动或唤醒同目录的桌面程序；`service` 由独立隐藏 runner 无头运行，不依赖桌面窗口，id、注册表与命令历史元数据持久化，PTY 输出仅存每代 2 MiB 内存环形缓冲（重启/停止清空，自然退出后保留约 30 秒尾部，不落盘），可在桌面终端面板查看。原 `repomeow.exe` 保留 GUI 启动及旧 CLI 兼容入口，脚本和 AI 应使用 `repomeow-cli`。Git 与 Docker 请直接调用其 CLI。

## 输出约定

- 命令成功结果以 **JSON 写 stdout**,退出码 0;`--help` / `--version` 例外,输出纯文本;
- 失败以 `{"code","message","detail"}` **JSON 写 stderr**：业务/运行时错误为 1，参数错误为 2，失败 stdout 为空；
- `REPOMEOW_DATA_DIR` 环境变量可覆盖数据目录(默认 `~/.repomeow`);
- CLI 不读取 stdin，可关闭或置空；原生输出始终为 UTF-8，不需要 TTY 或 PTY；
- GUI 与 CLI 使用同一个 `REPOMEOW_DATA_DIR`（均须在启动前设置）时，CLI 写入完成后 GUI 自动重新读取相关数据，后端每 500ms 检查并广播，正常约 1 秒加查询耗时；调度器同时被唤醒。写入仍在进行时延后刷新，休眠或 WebView 暂停会延长可见刷新的时限；
- 未保存的 GUI 表单草稿予以保留并提示外部变化；保存全量配置时以当前编辑为准。

## 配合 Skills 使用

打开「设置 → CLI」:

1. Windows 点击「添加到用户 PATH」并重启终端和 AI 工具;macOS / Linux 手动将包含 `repomeow-cli` 可执行文件的目录加入 PATH;
2. 点击「导入到资源库」将内置技能 `repomeow` 导入资源库(SKILL.md 为入口,references/ 下按 project / report / manage / settings 细分);
3. 在「项目 → AI 资源」将技能部署到各 agent 的 skills 目录(如 `.claude/skills`、`.agents/skills`)。

技能入口 SKILL.md 含输出约定与分组路由,细分用法在 references/ 下,agent 按需加载。技能通过 PATH 调用,不保存本机可执行文件路径;重复导入只刷新资源库中的技能文本,已部署副本需在「项目 → AI 资源」重新应用后同步。

## 安装与 AI 调用

桌面安装包同时提供 `repomeow.exe`（GUI）和 `repomeow-cli.exe`（console）。开发构建用 `cargo build --release --bins --manifest-path src-tauri/Cargo.toml`，打包用 `pnpm build:desktop`。`pnpm cli:dev -- project list` 运行 console 目标。Windows 在「设置 → CLI」添加用户 PATH，重启终端/AI 工具后执行 `Get-Command repomeow-cli` 与 `repomeow-cli --version` 核对路径和版本；旧技能需要重新导入并部署。macOS 的 console 位于 `RepoMeow.app/Contents/MacOS`；Linux 按实际包安装位置使用绝对路径或添加其所在目录到 PATH。

```powershell
$env:REPOMEOW_DATA_DIR = 'C:\RepoMeowTest\data'
repomeow-cli project list > projects.json 2> errors.json
$exitCode = $LASTEXITCODE
$data = repomeow-cli project list | ConvertFrom-Json
$raw = repomeow-cli project list
```

PowerShell 5.1 按 `[Console]::OutputEncoding` 解码原生输出，`>` 默认写 UTF-16；接收中文前设置 `[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)`。它还可能将原生 stderr 包装为 `NativeCommandError`。这是 shell 的转换行为；精确的 UTF-8 字节及错误 JSON 可用 Node.js 捕获，或使用 PowerShell 7.4+ 的原生重定向。`cmd /d /c "repomeow-cli project list >projects.json 2>errors.json"` 同样保留原始 UTF-8 字节。各 shell 均可正确等待并取得 0/1/2 退出码。

以下示例保存为 `.mjs` 后用 `node` 执行；Node/pnpm 也是项目现有的开发和回归环境。已安装的独立 CLI 运行无需 Node.js 或其他解释器。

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

基础同步机制、一致性规则和回归入口见 [同步设计记录](docs/TZD-85-console-sync.md)；现行精确的「命令 → 写域」映射以 `src-tauri/src/cli/mod.rs::write_domains` 为准（例如 `workspace` 非 `list` 写命令声明 `workbench` 写域，`hook save/delete/set-enabled` 声明 `script` 写域，`pin` 除 `list` 外的 `set`/`update`/`reorder`/`reset` 均声明 `pin` 写域，`tag` 非 `list` 声明 `["tag","project"]`，`script` 非 `list` 声明 `["script","pin"]`）。

## 命令

`-p` / `--project-directory` 接受绝对路径或相对于命令执行目录的路径，登记和查询时统一解析为绝对路径，空白参数会被拒绝。旧版登记的相对路径无法推断原工作目录，请在桌面端重新定位。移动或重新定位前请停止项目服务；应用会迁移 Wiki 和服务工作目录，遇到目标冲突会中止。有关联 Git worktree 时请使用 Git 管理工作区，不要直接移动仓库目录。

`<项目目录>` 指项目目录;需要登记状态的命令在项目未登记或已归档时返回 `project_not_found`(`project get/archive/unarchive/delete` 可操作已归档项目)。`project read-file`、Wiki 与 `file` 命令直接按文件系统路径操作,不要求项目已登记;`terminal create`、终端/服务的 `-p` 过滤与 `service up` 要求项目已登记且未归档。

删除、清空、全量覆盖配置/调度、整本 Wiki 重生成、文件覆盖与终端输入/启停只应在用户明确要求的范围内执行;报告生成前确认日期与作者口径,避免错误消耗 AI 额度。AI 配置和账号 token 属于敏感信息,不要写入日志或提交到仓库。

### `wiki`

```powershell
repomeow-cli wiki dir -p <项目目录>
repomeow-cli wiki pages -p <项目目录>
repomeow-cli wiki read -p <项目目录> --page-id <页面id>
repomeow-cli wiki generate -p <项目目录> [--language zh-CN|en-US] [--concurrency 2]
repomeow-cli wiki update -p <项目目录> [--language zh-CN|en-US]
repomeow-cli wiki config-get -p <项目目录>
repomeow-cli wiki config-set -p <项目目录> [--model providerId/modelId] [--thinking high] [--concurrency 4]
repomeow-cli wiki delete -p <项目目录>
```

未生成 Wiki 时查询命令返回 `wiki_not_generated`;页面不存在返回 `wiki_page_not_found`。`stale=true` 表示 Wiki 落后于最新代码。`generate` 整本生成或重生成并覆盖现有页面,`update` 仅重生成受代码变更影响的页面;两者都会调用 AI、消耗额度并同步等待完成。`config-set` 覆盖式写入,字段不传即跟随应用默认。`wiki update` 在成功且实际更新了页面(`updatedPageIds` 非空)时,会经桌面 IPC 触发项目 `wiki_update` 阶段的启用 Hook(`trigger_source` 按 `manual` 处理);触发失败或超过 20 秒无响应只在 stderr 输出 `[hook]` 诊断日志,不会让 Wiki 更新失败,但 `repomeow-cli` 若拉起了桌面 GUI,桌面进程会在后台继续驻留。

### `project`

```powershell
# 登记管理
repomeow-cli project list [--archived]
repomeow-cli project get -p <项目目录>
repomeow-cli project add -p <项目目录> [--name 名称] [--description 描述]
repomeow-cli project update -p <项目目录> [--name 名称] [--description 描述]
repomeow-cli project archive -p <项目目录>
repomeow-cli project unarchive -p <项目目录>
repomeow-cli project delete -p <项目目录>
repomeow-cli project set-favorite -p <项目目录> --enabled true|false
repomeow-cli project set-auto-pull -p <项目目录> --enabled true|false
repomeow-cli project set-wiki-auto-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-git-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-wiki-update -p <项目目录> --enabled true|false

# 数据查询
repomeow-cli project read-file -p <项目目录> --path src/lib/ai.ts [--offset-line 1] [--max-lines 400]
repomeow-cli project reports [-p <项目目录>] [--limit 10]
repomeow-cli project commands -p <项目目录>
repomeow-cli project visits
```

### `notify`

```bash
repomeow-cli notify kinds
repomeow-cli notify events
repomeow-cli notify list
repomeow-cli notify get --id <渠道ID>
repomeow-cli notify add --kind <类型> --events <事件列表> [--name <名称>] [--enabled true|false] [--option key=value]... [--stdin | --webhook-url <地址>]
repomeow-cli notify update --id <渠道ID> [--name <名称>] [--enabled true|false] [--events <事件列表>] [--option key=value]... [--stdin | --webhook-url <地址>] [--clear-secret]
repomeow-cli notify set-enabled --id <渠道ID> --enabled true|false
repomeow-cli notify set-events --id <渠道ID> --events git_update,wiki_update
repomeow-cli notify test --id <渠道ID>
repomeow-cli notify log [--limit 20]
repomeow-cli notify delete --id <渠道ID>
```

- `events` 返回可订阅事件。用逗号分隔，至少选一个。更新事件列表会替换原订阅，未知事件会导致整次修改失败。支持 `git_update`（跟踪更新拉取新提交）、`wiki_update`（自动增量更新有页面变化）、`app_update`（检测到应用新版本）、`report`（定时报告）。
- 项目通知默认关闭。代码和 Wiki 分别需要项目开启对应自动更新、对应通知开关以及至少一个启用的订阅渠道。`project get` 可检查 `notify_git_update` 和 `notify_wiki_update`。设置通知不改变自动更新。
- `kinds` 返回类型、是否始终需要 Webhook 和选项名。飞书 `feishu`、企业微信 `wecom`、钉钉 `dingtalk`、`slack`、`discord`、`generic` 需要 Webhook。微信用 `wechat` 和 `--option provider=serverchan|pushplus|wxpusher`（三选一，WxPusher 另传 `uids`）。QQ 用 `qq` 和 `provider=qmsg` 或 `provider=onebot`，OneBot 还需 Webhook、`targetType=group|private`、数字 `targetId`。Telegram 用 `telegram` 和 `chatId`，Bark 用 `bark`，Gotify 用 `gotify` 和 `server`，ntfy 用 `ntfy` 和 `topic`，可选 `server`。
- 新建默认启用，返回含 `id` 的渠道对象。修改只覆盖指定字段和选项，保留原密钥。切换类型或中继服务请新建渠道。`--clear-secret` 仅适用于凭据可选的渠道。`list` 返回 `channels` 数组，渠道输出用 `webhookUrlSet` 和 `secretSet` 表示配置状态，隐藏 server 地址。
- `--stdin` 接收 UTF-8 JSON 对象，可含 `secret`、`webhookUrl`，避免将密钥或含令牌的地址写入命令行。PowerShell 示例从已有环境变量读取飞书地址并创建停用的渠道。

```powershell
@{ webhookUrl = $env:FEISHU_WEBHOOK } | ConvertTo-Json -Compress | repomeow-cli notify add --kind feishu --events git_update,wiki_update --enabled false --stdin
```

- `test` 会实际发出一条测试消息，包括停用的渠道。失败退出码为 1。`log` 返回最近的 `logs`，默认 20 条，范围 1–200。删除渠道不会清理历史记录。

### `workspace`

```powershell
repomeow-cli workspace list
repomeow-cli workspace set [--id <工作空间id>] --name <名称> [-p <项目目录>]...
repomeow-cli workspace delete --id <工作空间id>
```

工作空间与成员关系保存在 RepoMeow 数据库，GUI 与 CLI 共用。`set` 不传 `--id` 时创建；传入 `-p` 的项目会从其它工作空间移出，不传 `-p` 时成员列表为空。`delete` 仅删除工作空间及成员关系，不删除项目。`project visits` 返回各项目最近主动打开时间 `at`（Unix 毫秒）与累计次数 `count`，供首页“最近使用 / 频率”排序使用。

`add` 的 `--name` 缺省取目录 basename;`update` 缺省项保持原值;`delete` 仅移除登记与关联数据,不动磁盘目录。`read-file` 返回带 1-based 行号前缀的内容,`hasMore=true` 时用 `--offset-line <endLine+1>` 续读;拒绝越界与符号链接逃逸,二进制文件返回 `binary_file`。读取基于前 512KB 预览,`previewTruncated=true` 时不能继续读取预览范围之外的行,`totalLines` 也仅统计预览内容。`project commands` 是 `script list` 的兼容速查入口,新脚本优先使用后者。

### `report`

```powershell
repomeow-cli report generate -p <项目目录1>,<项目目录2> --period-type daily|weekly [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD] [--author-mode all|me|custom [--author "姓名 <邮箱>"]... [--split-by-author]] [--language zh-CN|en-US]
repomeow-cli report history-create -p <项目目录1>,<项目目录2> --period-type daily|weekly [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD] [--language zh-CN|en-US] (--content <正文> | --file <文件> | --stdin)
repomeow-cli report history-update --id <报告id> (--content <正文> | --file <文件> | --stdin)
repomeow-cli report history-get --id <报告id>
repomeow-cli report history-delete --id <报告id>
repomeow-cli report schedules
repomeow-cli report schedules-save --file <调度.json>
repomeow-cli report system-schedules
repomeow-cli report system-schedule-save --enabled true|false --interval-minutes 10
```

`history-create` 将外部 Markdown 写入报告历史，返回 `historyId` 和 `rangeLabel`。项目须已登记且未归档，日报默认今天，周报默认截至今天的最近 7 天。每次新增一条，不调用 AI，不采集 Git 提交。`history-update` 按 ID 整体替换正文，保留原有项目、日期、作者和提交记录，返回 `historyId` 和 `updated`。

正文必须非空，`--content`、`--file`、`--stdin` 三选一。文件和标准输入使用 UTF-8。长文本或敏感内容建议用管道，避免出现在命令行参数中。Windows PowerShell 5.1 通过管道传中文前可设置 `$OutputEncoding = [System.Text.UTF8Encoding]::new($false)`。

其中 `system-schedules` / `system-schedule-save` 管理的是 Git 后台检查,不是报告调度。

`generate` 同步等待(通常十几秒到一分钟),调用 AI 生成正文并写入报告历史,消耗用户在 RepoMeow 配置的 AI 额度;范围内无提交时不生成(`generated=false`)。`--author-mode custom` 需要至少一个 `--author`(格式 `姓名 <邮箱>` / `邮箱` / `姓名`,email 非空时按 email 精确匹配同名作者);加 `--split-by-author` 后每位作者各生成一份报告,输出里额外带 `reports` 数组(每份有自己的 `historyId` 与 `author`)。`schedules-save` 全量覆盖(结构同 `schedules` 输出数组);其中 `projectIds` 为固定项目,`tagIds` 与 `workspaceIds` 为每次执行时实时反查的动态范围(`workspaceIds` 中的 `"ungrouped"` 表示未分组项目),三者取并集且动态查询排除已归档项目;同目录 GUI 的调度循环自动感知变更。

### `tag`

```powershell
repomeow-cli tag list
repomeow-cli tag create --name 后端 [--color "#ff0000"]
repomeow-cli tag update --id 1 --name 前端 [--color "#00ff00"]
repomeow-cli tag delete --id 1
repomeow-cli tag set-project -p <项目目录> --tag-ids 1,2
repomeow-cli tag set-project -p <项目目录> # 省略 --tag-ids 即清空绑定
```

`tag update` 会同时覆盖名称与颜色：`--color` 省略（或留空）时后端回退为默认色 `#3b82f6`，**不会保留原颜色**（`update_tag_impl` 传 `color.unwrap_or("")`，`validate_color("")` 返回 `DEFAULT_COLOR`）。只想改标签名时，请先 `tag list` 查出当前颜色并显式传入 `--color`。颜色格式支持 `#RGB`/`#RRGGBB`/`#RRGGBBAA`。

### `script`

```powershell
repomeow-cli script list -p <项目目录>
repomeow-cli script create -p <项目目录> --name dev --command "pnpm dev" [--description 描述] [--icon rocket]
repomeow-cli script update --id 1 --name dev --command "pnpm dev" [--description 描述] [--icon rocket]
repomeow-cli script delete --id 1
```

### `hook`

项目阶段 Hook 查询、配置与手动触发。`stages`/`list`/`runs` 为纯数据库读取,不需要桌面运行;`save`/`delete`/`set-enabled` 直接写 SQLite 配置并声明 `script` 写域,桌面在线时 Hook 页面会自动刷新;`run` 通过 `TerminalIpcRequest::RunHooks` 交给桌面应用内的 Hook Runner 执行(桌面未运行时会自动拉起桌面 GUI,由桌面后台执行 Hook)。

```powershell
repomeow-cli hook stages
repomeow-cli hook list (-p <项目目录> | --project-id <id>) [--stage <阶段>]
repomeow-cli hook runs (-p <项目目录> | --project-id <id>) [--stage <阶段>] [--limit 50] [--batch-id <批次id>]
repomeow-cli hook save --project-id <id> --stage commit --kind inlineCommand --target-key "pnpm lint" [--label 标签] [--args 参数] [--action-config '{"k":"v"}'] [--working-dir 子目录] [--enabled true|false]   # 仅创建,不支持更新
repomeow-cli hook delete --id <hookId>
repomeow-cli hook set-enabled --id <hookId> --enabled true|false
repomeow-cli hook run (-p <项目目录> | --project-id <id>) --stage <阶段> [--work-dir <worktree目录>] [--no-wait] [--timeout-secs 900]
repomeow-cli hook run --hook-id <hookId> [--stage <阶段>] [--work-dir <worktree目录>] [--no-wait] [--timeout-secs 900]
```

通用规则:
- 项目标识:`-p/--project-directory` 与 `--project-id` 二选一(同时传返回 `invalid_arguments`)。`save`、`list`、`runs` 与不带 `--hook-id` 的 `run` 必须提供其中之一(都不传报 `invalid_arguments`;路径未登记、项目不存在或已归档报 `project_not_found`;`runs --batch-id <id>` 同样要求项目参数,在项目内按批次过滤)。`-p` 支持主工作区或 worktree 路径,会解析到所属主项目。`delete` 与 `set-enabled` 只需 `--id`(没有项目参数选项);只有 `run --hook-id <id>` 可省略项目参数(从 Hook 记录反查项目;若同时传了项目参数则必须与 Hook 所属项目一致,否则报 `invalid_arguments`)。
- `stages` 返回 `{"stages":[{"name","blocking"},...],"kinds":[...]}`。阶段顺序固定:`code_update`(代码更新)、`branch_switch`(分支切换)、`commit`(提交)、`push`(推送)、`worktree_create`(Worktree 创建)、`wiki_update`(Wiki 更新)、`report_after`(报告生成后)为事后旁路型(`blocking=false`);`before_pull`、`before_push`、`before_report` 为前置拦截型(`blocking=true`,仅 RepoMeow 内对应主流程触发,失败会中止主流程)。
- `kind` 支持 6 种(`target_key` 与 `--action-config` JSON 对应关系):

| `kind` | `target_key` | `action_config` 示例与说明 |
| --- | --- | --- |
| `packageScript` | `"<package目录>\n<script名>"`(根包为 `".\nbuild"`,monorepo 子包如 `"packages/api\nstart"`) | 一般用空字符串,附加参数放 `--args` |
| `customCommand` | 自定义命令 id 字符串,如 `"12"` | 一般用空字符串 |
| `inlineCommand` | 命令文本,如 `"pnpm lint"` | 一般用空字符串 |
| `dockerCompose` | compose 文件相对路径 | `{"action":"up","services":["web"],"build":true}`(action 如 `up`/`down`/`restart` 等,以桌面端校验为准) |
| `webhook` | 请求 URL | `{"method":"POST","headers":{"Content-Type":"application/json"}}` |
| `aiPrompt` | 提示词文本 | `{"systemPrompt":"...","maxOutputTokens":2000}` |

- `save` 仅创建 Hook（命令名保留兼容，不接受 `--id`，固定调用 `create_hook` 不支持更新或编辑已有配置；需要改参数时先 `delete` 再重新 `save`，启停用 `set-enabled`）。`--enabled` 使用显式布尔值（`true/false`，兼容 `1/0`、`yes/no`），默认 `true`。不提供超时、等待模式、失败策略、过滤、工作目录模式或外部推送开关参数：执行固定串行等待（保护超时 600 秒），任一失败立即停止后续项并发送操作系统桌面通知。配置合法性由 `validate_input` 校验，错误码如 `hook_stage_unknown` / `hook_kind_unknown` / `hook_invalid_config` / `hook_duplicate`。输出新建 `ProjectHook` JSON（snake_case 字段，不再包含策略/过滤/通知字段）。
- `set-enabled` 返回 `{"id":...,"enabled":true|false}`;`delete` 返回 `{"deleted":true,"id":...}`。
- `runs` 的 `--limit` 范围 `1..=500`(默认 50),返回 `{"runs":[...]}`(按 id 倒序;`status` 可能为 `queued`/`running`/`succeeded`/`failed`/`timeout`/`skipped`)。`--batch-id` 只返回该批次记录。
- `run` 的 `--stage` 与 `--hook-id` 至少给一个;只给 `--hook-id` 时自动取该 Hook 的 `stage` 与所属项目,指定 `--hook-id` 运行时忽略 `enabled`（运行后若失败仍会停止本批后续项）。`--work-dir` 指定执行所在的 worktree 目录。执行结果状态与退出码:
  - `--no-wait`:桌面预插 `queued` 记录后立即返回退出码 `0` 与 `{"batchId","projectId","total","waiting":false}`,不等待执行完成。
  - 默认等待:每 500ms 查询数据库直到预创建行全部到达终态(`succeeded`/`failed`/`timeout`/`skipped`)。若全部成功(含 `skipped`),stdout 输出 `{"batchId","projectId","total","succeeded","failed","skipped","runs":[...]}` 并以退出码 `0` 结束(`timeout` 计入 `failed`)。
  - 任一 Hook `failed` 或 `timeout`:以退出码 `1` 在 stderr 输出 `{"code":"hook_run_failed","message":"X/Y 个 Hook 执行失败","detail":"<结果汇总 JSON 字符串>"}`,stdout 为空。
  - 超过 `--timeout-secs`(默认 900,必须 >0)仍未全部终态:退出码 `1`,stderr `code="hook_wait_timeout"`,`detail` 为当时的汇总 JSON。`--no-wait` 或参数错误(退出码 `2` 或 `1` 见输出约定)时不会触发等待。
- 外部终端裸执行 `git pull` / `git push` / `git commit` 不经过 RepoMeow,不会触发 RepoMeow 阶段 Hook;只有在 RepoMeow GUI/服务内触发的对应操作才会触发前置拦截型 Hook。`hook run` 的桌面执行依赖桌面进程:若桌面未运行会自动启动 GUI,请只在允许启动桌面程序的环境(CI/无头环境慎用不带 `--no-wait` 的 `hook run`)使用。

### `pin` / `hidden`

```powershell
repomeow-cli pin list [-p <项目目录>]
repomeow-cli pin set -p <项目目录> --kind <类型> --target-key <标识> --pinned true|false [--label 名] [--command 内容] [--cwd 目录]
repomeow-cli pin update -p <项目目录> --id <卡片ID> [--name 名称] [--description 简介] [--icon rocket]
repomeow-cli pin reorder -p <项目目录> --ids 3,1,2
repomeow-cli pin reset -p <项目目录> --id <卡片ID>
repomeow-cli hidden list -p <项目目录>
repomeow-cli hidden set -p <项目目录> --kind <类型> --target-key <标识> --hidden true|false
```

先用 `pin list -p <项目目录>` 读取按展示顺序排列的 `pins`。`--id` 指卡片 `id`，不是 `project_id` 或自定义命令的 `target_key`。`card_name`、`card_description`、`card_icon` 为 SQLite 中的展示覆盖，`null` 表示沿用原始命令或界面默认值；`sort_order` 为空的卡片按标记顺序排在末尾。

- `update` 至少传一个字段，省略保留原值，空字符串清除对应覆盖。图标使用小写标识，如 `rocket`、`package`、`server`、`terminal`、`hammer`。`reset` 清除全部展示覆盖，保留顺序。两者都不修改执行命令或工作目录。
- `reorder` 传入该项目全部卡片 ID（用英文逗号连接，不含空格），不能漏项、重复或跨项目。若列表已变化，重新查询后再排序。

pin 的 kind:`packageScript`/`composeFile`/`composeService`/`composeAction`/`customCommand`/`javaBuild`;hidden 的 kind:`packageFile`/`packageScript`/`composeFile`/`javaBuild`。

### `resource`

从当前数据目录只读查询资源库。即使 Skill 尚未部署，也可以读取正文和附件。先用 `list` 获取字符串 ID。

```text
repomeow-cli resource skill list
repomeow-cli resource skill groups
repomeow-cli resource skill get --id <技能ID>
repomeow-cli resource skill read --id <技能ID>
repomeow-cli resource skill files --id <技能ID>
repomeow-cli resource skill read-file --id <技能ID> --path references/guide.md
repomeow-cli resource mcp list
repomeow-cli resource mcp get --id <服务器ID> [--show-secrets]
repomeow-cli resource project -d . [--kind skills|mcp]
repomeow-cli resource global [--kind skills|mcp]
```

- `list` 和 `groups` 返回数组，按技能的 `groupIds` 关联分组。`get` 返回单条元数据。`read` 返回 `{id, content}`，包含完整 SKILL.md。
- `files` 返回 `{id, files: [{path, bytes}]}`，沿用部署目录的 64 MiB、10000 个文件和 32 层深度限制。`read-file` 返回 `{id, path, content}`，支持 1 MiB 以内的 UTF-8 文本。路径相对技能目录，使用 `/` 分隔，拒绝路径穿越与链接。
- MCP 列表与详情默认以 `***` 隐藏 command、args、env 值、headers 值和 URL。仅单条详情支持 `--show-secrets`，会明文输出凭据，请勿写入日志或聊天记录。
- `project` 支持 `-d`、`--directory` 或 `-p`，目录须存在，无需登记。`resources` 为候选资源，`shortlist` 为已加入项目的 ID，`deployments` 才是部署记录。`global` 扫描当前用户主目录，返回目标和部署状态，不保存新发现的条目。两者默认返回 `{skills, mcp}`，指定 `--kind` 时只保留对应键。

### `ai`

```powershell
repomeow-cli ai config-get
repomeow-cli ai config-save --file <配置.json>
repomeow-cli ai builtin-providers
repomeow-cli ai models
repomeow-cli ai test
repomeow-cli ai usage-summary
repomeow-cli ai usage-log [--offset 0] [--limit 50] [--task-type report]
repomeow-cli ai usage-clear
```

`config-get` 输出含 apiKey 明文,注意保密;`config-save` 全量覆盖(原子写 + 引用归一化)。如需导出配置编辑,不要将临时 JSON 提交到仓库或粘贴到日志,使用后安全删除。

### `prompt`

```powershell
repomeow-cli prompt get
repomeow-cli prompt default
repomeow-cli prompt set [--commit-file f.md] [--report-file f.md] [--report-weekly-file f.md] [--clear]
```

`set` 从文件读入内容;未指定项保持现状,`--clear` 将未指定项恢复内置默认。

### `account`

```powershell
repomeow-cli account list
repomeow-cli account add --provider github|gitee|gitlab --label 备注 --token <令牌> [--base-url <gitlab实例地址>]
repomeow-cli account update --id 1 --label 备注 [--token <新令牌>] [--base-url <地址>]
repomeow-cli account remove --id 1
```

`add`/`update` 先调平台 API 验证 token,失败不落库;token 输出只回显预览。命令行 `--token` 可能进入 shell 历史或进程参数,执行时应注意终端与日志环境。

### `file`

```powershell
repomeow-cli file list -p <项目目录> [--dir src/components]
repomeow-cli file search -p <项目目录> -q "mod.rs" [--limit 20]
repomeow-cli file search-text -p <项目目录> -q "TODO" [--include "src/**"] [--exclude "*.lock"] [--case-sensitive] [--whole-word] [--regex]
repomeow-cli file save -p <项目目录> --path docs/note.md (--content "内容" | --content-file ./draft.md)
```

`save` 创建或覆盖项目内文本文件(上限 512KB,父目录必须已存在;拒绝绝对路径、`..`、符号链接/junction 逃逸及已有符号链接目标)。

### `terminal`

```powershell
repomeow-cli terminal list [-p <项目目录>]
repomeow-cli terminal output --id 1 [-p <项目目录>]
repomeow-cli terminal input --id 1 --text "y" [--enter] [-p <项目目录>]
repomeow-cli terminal create npm -p <项目目录> --name dev [--package .]
repomeow-cli terminal create custom -p <项目目录> --id 1
repomeow-cli terminal start --id 1 [-p <项目目录>]
repomeow-cli terminal stop --id 1 [-p <项目目录>]
repomeow-cli terminal restart --id 1 [-p <项目目录>]
```

终端命令通过桌面应用内的真实 TerminalManager 执行;桌面未运行时会自动启动,已运行时会唤醒并显示主窗口。`output` 读取当前输出缓冲;`input` 向运行中 Tab 写入 PTY 输入,`--enter` 追加回车,已结束 Tab 返回 `written=false`;`create` 只能引用已发现的 npm script 或已登记自定义命令,由桌面端校验并生成命令,不接受任意命令文本;重复创建同一 npm/custom 命令会复用运行中的 Tab，已结束时沿用 ID 重新启动;`start` 仅恢复已停止/退出的 Tab,运行中不会重复启动;`restart` 总是重启;`input/start/restart` 仅允许 npm/custom 类型 Tab,不能操作 Shell/Agent/Docker Tab 绕过限制;`stop` 停止整棵进程树。Tab ID、原命令和工作目录在启停后保留。与 `service` 共用 Runner、ID 和运行状态；桌面退出时可选择停止全部或保留运行，收起到托盘不会询问。

### `service`

项目服务:跨会话共享、无头运行的项目命令(dev server / watch / 本地后端),由独立隐藏 runner 持有,不需要打开桌面窗口。

```powershell
repomeow-cli service up -p <项目目录> --name dev --npm dev
repomeow-cli service up -p <项目目录> --name dev --custom <自定义命令id>
repomeow-cli service up -p <项目目录> --name api --command "uvicorn app:app --reload" [--cwd sub] [--label 展示名] [--shell cmd|powershell|gitbash|sh] [--replace]
repomeow-cli service list [-p <项目目录>]
repomeow-cli service status --id 1
repomeow-cli service logs --id 1 [--tail 200 | --offset <字节偏移>] [--max-bytes 262144]
repomeow-cli service input --id 1 --text "y" [--enter]
repomeow-cli service history --id 1 [--limit 50]
repomeow-cli service restart --id 1
repomeow-cli service stop --id 1
repomeow-cli service remove --id 1
```

服务 key 为「项目路径 + name」:同项目同 name 只运行一份,多个会话(CLI / AI / 桌面)共享同一进程。运行中若命令或目录不同返回 `service_conflict`,需要替换时加 `--replace`;未运行则允许直接更新命令。`up` 是幂等 ensure:已运行直接复用(不会重复启动);已退出/停止会沿用原 id 重启;不存在才分配新 id。`--npm` / `--custom` / `--command` 三选一,`--command` 必须同时提供 `--name`。

ID 稳定，每次重启 `generation` 加一。`history` 保存命令、来源、工作目录和退出码，不存控制台输出。每轮保留最近 2 MiB 原始 PTY 输出，运行时可从桌面重新附加；自然退出后 Runner 额外保留约 30 秒供读取尾部，停止或重启后不保证可读。`logs --offset` 使用本轮绝对字节偏移，返回的 `offset` 比请求值大表示已有输出被淘汰。切换代数时从头读取。旧版磁盘日志仅读取兼容。需要保存完整输出时使用 [Shell 重定向](skills/repomeow/references/manage.md#保存命令输出)，不提供日志模式参数。

`terminal` 保留桌面握手与已登记命令限制；`service` 不唤醒桌面。桌面终端面板直接展示同一组命令，支持输入、调整窗口大小、停止及重启。`--npm` 指定 `--package` 时默认在该子包执行，未指定服务名时使用相对目录区分同名脚本。

## 开发

```powershell
pnpm cli:dev -- project list
```

运行独立 console 目标(cargo run --bin repomeow-cli,不开窗口),`--` 后为 CLI 参数。
