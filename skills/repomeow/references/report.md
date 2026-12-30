# 报告生成、历史与调度

通过 PATH 直接调用 `repomeow-cli`。报告域的 AI 生成与立即执行调度都会同步等待完成并消耗用户在 RepoMeow 配置的 AI 额度；调用前确认日期范围、项目与作者口径。

## 生成报告(`report generate`)

```powershell
# 生成今日日报(单个项目;默认返回完整正文并在本地无头执行 before_report/report_after Hook)
repomeow-cli report generate -p <项目目录> --period-type daily

# 生成最近 7 天周报(多个项目,逗号分隔)
repomeow-cli report generate -p <项目目录1>,<项目目录2> --period-type weekly

# 指定时间范围/作者/语言/拆分作者
repomeow-cli report generate -p <项目目录> --period-type daily --date-from 2026-09-01 --date-to 2026-09-15 --author-mode me --language zh-CN
repomeow-cli report generate -p <项目目录> --period-type daily --author-mode custom --author "Alice <alice@corp.com>" --author "Bob <bob@example.com>" --split-by-author

# 显式跳过报告阶段 Hook
repomeow-cli report generate -p <项目目录> --period-type daily --no-hooks

# 4 KiB 预览 / 自定义预览字节上限(隐含开启截断) / 只采集提交不调 AI 的 dry-run
repomeow-cli report generate -p <项目目录> --period-type daily --preview
repomeow-cli report generate -p <项目目录> --period-type daily --preview-max-bytes 8192
repomeow-cli report generate -p <项目目录> --period-type daily --dry-run
```

### 参数与默认值

- `--period-type`（必填）：`daily`（日报，缺省 `date-from`=今天）/ `weekly`（周报，缺省 `date-from`=6 天前即最近 7 天）；`--date-to` 缺省今天；`--language` 默认 `zh-CN`（可选 `en-US`）。
- `--author-mode`：`all` 全部提交（默认）/ `me` 仅当前 git 用户 / `custom` 指定作者（配合 `--author`，至少一位）。`--author` 可重复，支持 `姓名 <邮箱>` / `邮箱` / `姓名`：email 非空按 email 精确匹配，只有姓名按姓名匹配。`--split-by-author` 按作者各生成一份（仅 `custom` 生效），输出含 `reports` 数组（每份有独立 `historyId`/`result`/`resultTruncated`/`projects`/`author`）。
- **正文输出与预览 flags（重要默认值变化）**：
  - **默认 stdout 返回完整 Markdown 正文**（`result` 不截断，`resultTruncated: false`；分作者时 `reports[i].result` 也都是完整正文）。无提交时不生成，返回 `generated:false, resultTruncated:false`。
  - `--preview`：把 `result` 截断为最多 **4 KiB** 预览并标记 `resultTruncated`（避免上下文膨胀时用）。
  - `--preview-max-bytes <N>`：自定义预览最大字节数，范围 `1..=8388608`（8 MiB），**隐含开启预览截断**（无需再传 `--preview`）。`0` 或超出 8 MiB 报 `invalid_arguments` **退出 2**。
- **默认执行报告阶段 Hook（与 GUI 对齐）**：
  - 默认对每个目标项目本地无头执行前置拦截 Hook `before_report`：**任一失败即中止生成、不写报告、不调后续 AI**（错误 `hook_stage_blocked`，**退出 1**，stderr 为干净 JSON）。
  - 报告成功落库后对所有目标项目同步执行并等待 `report_after`（事后旁路）Hook 完成（避免 CLI 进程退出杀掉子进程）；`report_after` 失败只写 stderr 日志，**不撤销已落库的报告**。
  - `--no-hooks`：显式跳过 `before_report` 与 `report_after`。
  - `--dry-run`：只采集 Git 提交并按 `author-mode`/`author`/`split-by-author` 分组预览，**不调 AI、不执行任何 Hook、不写数据库**。返回 `{dryRun:true, generated:false, dateFrom, dateTo, rangeLabel, periodType, authorMode, splitByAuthor, expectedReportCount, groups:[{author, commitCount, projects, commits}]}`。
- 正常生成返回示例（首份平铺兼容）：`{"generated":true,"historyId":123,"rangeLabel":"...","result":"<完整 Markdown>","resultTruncated":false,"projects":[{"name":"demo","commits":1}]}`（分作者另含 `reports`）。
- 写域与锁：写域 `["report","ai"]`，锁模式 `ShortTransactionOnly`（不全程持全局 `cli-write.lock`）。项目必须已登记且未归档，否则 `project_not_found`（退出 1）。

## 报告历史(history-* 与 project reports)

```powershell
# 导入外部 Markdown 到历史(不调用 AI、不采集 Git 提交;默认向订阅 report 的启用渠道发报告通知,--no-notify 关闭)
repomeow-cli report history-create -p <项目目录1>[,<项目目录2>] --period-type daily|weekly [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD] [--language zh-CN|en-US] [--no-notify] (--content <正文> | --file <文件> | --stdin)

# 按 ID 整体替换正文(保留项目/日期/作者/提交记录;默认不重发推送,--notify 显式重推一次)
repomeow-cli report history-update --id <报告id> [--notify] (--content <正文> | --file <文件> | --stdin)

# 单条详情(含完整 result 正文与提交记录) / 删除(级联删除关联提交)
repomeow-cli report history-get --id <报告id>
repomeow-cli report history-delete --id <报告id>

# 轻量分页检索(不含 result 正文)与旧入口 project reports
repomeow-cli report history-list [--project-id <ID> | -p <项目目录>] [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD] [--period-type daily|weekly] [--tag-id <ID>] [--limit 50] [--offset 0]
repomeow-cli project reports [-p <项目目录>] [--limit 10] [--offset 0]

# 候选提交作者与导出 Markdown 文件
repomeow-cli report authors -p <项目目录> [--date-from YYYY-MM-DD] [--date-to YYYY-MM-DD]
repomeow-cli report history-export --id <报告id> [--id <id2> | --id <id1,id2>] [--file <文件路径或目录>] [--overwrite] [--language zh-CN|en-US]
```

- **正文输入与校验**：`--content`/`--file`/`--stdin` 三选一必填且互斥（缺失或多传 `invalid_arguments` 退出 2）。上限 **8 MiB**（`--stdin` 超限或非 UTF-8 退出 2；`--file` 先查 metadata 再限长读取防稀疏大文件撑爆内存，去一个 BOM）。去 BOM/空白后必须非空，空白或纯 BOM 报 `invalid_arguments` 退出 2。长文本建议 `--stdin` 或 `--file`；PowerShell 5.1 管道传中文前设 `$OutputEncoding = [System.Text.UTF8Encoding]::new($false)`。
- **`history-create`**：写库返回原 `{historyId, rangeLabel}` 并新增 `desktopNotified` 与 `notify:{attempted,sent,failed}`，写域 `["report"]`，锁模式 `ShortTransactionOnly`。
  - **默认发送报告通知**：每次调用写入 1 条报告、投递 1 次 `report` 事件通知；消息复用定时报告的 `report_message` 格式（标题 `📝 手动录入日报` / `📝 手动录入周报`（英文界面 `Manual report · daily/weekly report`），正文含区间、项目名与完整 Markdown 正文）。仅发往 **`enabled=true` 且 `events` 含 `"report"`** 的渠道（不受项目 `notify_git_update` / `notify_wiki_update` 开关影响），投递结果写入 `notify_log`。
  - `--no-notify`：只写库不发通知（批量导入历史报告时防刷屏），此时 `notify` 三项计数均为 `0`。
  - **桌面刷新与锁安全**：报告先用短事务提交落库并释放 SQLite 连接锁，随后补发一次 `report` 域 revision 和非拉起桌面桥接 `report://generated`（桌面未运行则跳过，绝不拉起 GUI），最后才发 HTTP webhook；全程不持有 `cli-write.lock` 等待 HTTP，CLI 进程退出前会等待投递完成。
  - **通知失败语义**：通知是旁路，0 个渠道订阅、渠道禁用、单渠道超时（15s）或返回 4xx/5xx 均不影响报告落库，**只要报告已写入退出码恒为 `0`**。部分/全部渠道失败时 `notify.failed` 如实计数，并在返回 JSON 附带 `message` 提示「报告已保存…请勿重复创建报告」，失败详情（已 `scrub` 脱敏）见 `notify log`；调用方不应因 `notify.failed > 0` 重试 `history-create`，以免产生重复报告。
- **`history-update`**：改调共享核心 `update_report_history_impl`；id 不存在报 `report_not_found` 退出 1。**默认只改正文不重发渠道通知**（避免纠错几个字就重复刷群），`notify` 计数为 `0`；显式传 **`--notify`** 才按与 `history-create` 相同的渠道筛选与超时/失败规则投递一次更新后的报告（标题 `📝 手动更新日报/周报`）。落库成功后同样补发 `report` revision 与 `report://generated` 桌面刷新事件。返回 `{"historyId":7,"rangeLabel":"2026-03-02","updated":true,"desktopNotified":false,"notify":{"attempted":0,"sent":0,"failed":0}}`（`desktopNotified` 仅表示桌面桥接是否送达），写域 `["report"]`，锁模式 `ShortTransactionOnly`。
- **`history-list`**（写域 `[]`）：
  - `--project-id` 与 `-p/--project-directory` **互斥**（同时传退出 2）；`-p` 解析已登记未归档项目。
  - `--date-from`/`--date-to` 严格 `YYYY-MM-DD` 且 `date-from <= date-to`（区间重叠口径：报告 `date_to >= 查询 date_from` 且报告 `date_from <= 查询 date_to`）；`--period-type` 仅 `daily|weekly`；`project-id`/`tag-id` 须为正整数；`--limit` 默认 50、范围 `1..=500`，`--offset` 默认 0（`>=0`）。任一违规报 `invalid_arguments` **退出 2**。
  - 返回 `{"reports":[{id,projectIds,dateFrom,dateTo,rangeLabel,authorMode,authors,splitByAuthor,language,periodType,createdAt,projectNames,totalCommits}],"total":62,"limit":5,"offset":5}`（按 `created_at DESC, id DESC`；`total` 为同过滤条件总条数，**列表元素不含 `result`**，全文用 `history-get`）。
- **`project reports`**（写域 `[]`）：`--limit` 默认 10、超界**收敛**到 `1..=200`（注意这里是 clamp 而非报错），新增 `--offset` 默认 `0`；返回 `{"reports":[摘要]}`。配合 `--limit 200 --offset 50` 可翻取第 51 条及更早历史。
- **`report authors`**（写域 `[]`）：`-p` 必填已登记未归档项目（否则 `project_not_found` 退出 1）；日期缺省近 30 天至今天，传入时严格 `YYYY-MM-DD` 且 `from<=to`（否则 `invalid_arguments` 退出 2）。返回 `{projectId,dateFrom,dateTo,authors:[{name,email,commit_count}]}`——注意 **`commit_count` 是下划线字段名**（未做 camelCase rename）。
- **`report history-export`**（写域 `[]`，只写外部文件）：
  - `--id` 必填，可重复或逗号分隔（`--id 1,2`）；`--language` 默认 `zh-CN`（可选 `en-US`），模板结构与 GUI 报告导出一致。
  - `--file` 规则：**单 id** 时为输出文件路径（若指向已存在目录则在该目录下用默认文件名；省略 `--file` 写到当前目录默认文件名 `日报-YYYY-MM-DD-<id>.md` / `周报-...`）；**多 id** 时 `--file` 必须是目录（省略用当前目录；目录不存在自动创建，若指向普通文件报 `invalid_arguments` 退出 2），每个 id 各写一份默认文件名。
  - 原子写（同目录临时文件 + `sync_all` + rename）。**默认不覆盖已有文件**：目标已存在报 `file_exists` **退出 1**（多文件导出先检查全部目标再开始写，避免半途覆盖），加 `--overwrite` 才覆盖。id 不存在报 `report_not_found` 退出 1。
  - 单 id 输出 `{exported:true,count:1,files:[{id,path,bytes}],path,bytes}`；多 id 只有 `{exported:true,count,files}`（无顶层 `path`/`bytes`）。

## 报告调度(增量安全与全量危险操作区分)

```powershell
# 列出全部定时报告调度(只读)
repomeow-cli report schedules

# 推荐:按 id 原子 upsert 单条(不动其它调度,保留库内 last_run_at)
repomeow-cli report schedule-set (--file <单条调度.json> | --content '<单条 JSON>' | --stdin)

# 按 id 删除单条(--if-exists 时不存在也幂等成功)
repomeow-cli report schedule-delete --id <ID> [--if-exists]

# 无头立即执行一次调度(不读 enabled 开关,与 GUI 手动立即运行一致;绝不拉起 GUI)
repomeow-cli report schedule-run --id <ID> [--wait]

# 【危险:全量覆盖】会删除未包含在 JSON 数组中的其它调度;只改一条绝不要用 schedules-save
repomeow-cli report schedules-save --file <完整调度数组.json>
```

- **`schedules-save` 仍是全量覆盖危险操作**（`--file` 传完整 JSON 数组，缺一个就删一个）。只改一条或新增一条请用 `schedule-set`。
- **`schedule-set`**：
  - `--file`/`--content`/`--stdin` 三选一必填互斥（缺/多传退出 2）；stdin 在拿写锁前读取，**上限 64 KiB**（`--file` 同样 ≤64 KiB），自动去 BOM；非法 JSON、超限或非 UTF-8 报 `invalid_arguments` 退出 2（文件读 IO 失败报 `schedule_file_read_failed` 退出 1）。
  - 字段为 camelCase `ReportSchedule`：核心要求 `id` 非空、`timeOfDay` 严格 24 小时制 `HH:MM`；`reportType` 默认 `daily`（`daily|weekly`），`authorMode` 默认 `me`（`me|all|custom`，`custom` 时 `authors` 非空），`weeklyStartWeekday`/`weeklyEndWeekday` 1..=7，`projectIds`/`tagIds` 为正整数，`workspaceIds` 元素非空白。字段不合法报 `invalid_arguments` **退出 2**。
  - `projectIds` 中每个项目必须在库内存在且未归档，否则 `project_not_found` 退出 1（`BEGIN IMMEDIATE` 事务整体回滚）。事务内 `INSERT ... ON CONFLICT(id) DO UPDATE` 只 upsert 这一条，**库内已有 `last_run_at` 优先保留**。
  - 成功直接返回更新后的单条 `ReportSchedule` JSON（camelCase，含 `id/name/enabled/reportType/projectIds/tagIds/workspaceIds/authorMode/authors/splitByAuthor/timeOfDay/weekdaysOnly/chineseWorkdayOnly/previousDay/weeklyWorkweek/weeklyStartWeekday/weeklyEndWeekday/lastRunAt`）。写域 `["report","ai"]`，锁模式 `Exclusive`（毫秒级本地 SQL）。
- **`schedule-delete`**：`--id` 空白报 `invalid_arguments` 退出 2。不存在默认报 `schedule_not_found` **退出 1**；加 `--if-exists` 幂等返回 `{"id":"...","deleted":false}` 退出 0；正常删除返回 `{"id":"...","deleted":true}`。只删这一条，写域 `["report","ai"]`。
- **`schedule-run`**：
  - `--id` 必填，调度不存在报 `schedule_not_found` 退出 1；**不检查 `enabled` 开关**（手动立即运行语义）。
  - 全程无头：动态 `projectIds ∪ tagIds ∪ workspaceIds`（含 `ungrouped`）实时展开，沿用调度自身的日期口径（日报 `previousDay`、周报 workweek/自定义星期），无头执行 `before_report` 门禁 Hook（失败中止）→ 收集提交与分作者 AI 生成 → `report_history`/`report_commits`/`ai_usage` 事务落库 → 更新 `last_run_at`（若更新失败自动清理刚写入的孤儿历史行）→ 投递通知渠道 `report` 事件并写 `notify_log` → 同步等待无头 `report_after` Hook 完成。每条报告落库后经非拉起桥接尝试向已运行桌面发 `report://generated`（不 spawn GUI）。
  - **默认即同步等待到全部完成**才退出（`--wait` 只是显式表达意图的兼容 flag，传不传结果一样）。退出码 `0` 返回 `{"started":true,"completed":true,"scheduleId","historyId","historyIds":[...],"dateFrom","dateTo","rangeLabel","partial","notificationSent","notificationFailed"}`。
  - 无提交报 `scheduler_no_commits`（退出 1），AI/落库失败报 `report_task_failed`（退出 1）。锁模式为 **`ShortTransactionOnly`**（写域仍为 `["report","ai"]`），长 AI 生成与通知投递期间不持有全局 `cli-write.lock`。

## 系统调度(Git 后台检查,非报告调度)

```powershell
repomeow-cli report system-schedules
repomeow-cli report system-schedule-save --enabled true --interval-minutes 10
```

这两个命令管理 `git_update` 后台检查，不影响报告生成。`--interval-minutes` 范围 1–1440。保存后写域为 `["report","ai"]`；使用同一数据目录的桌面应用监听版本变化会自动刷新配置并唤醒 Git 检查循环（`GitMonitorNotify`），**无需重启桌面应用立即生效**。

## 外部 git 命令与阶段 Hook 边界

- 系统原生 `git pull` / `git push` / `git commit` / `git checkout` 在外部终端直接执行时**不会触发 RepoMeow 的阶段 Hook**（如 `before_pull`、`before_push`、`commit`、`push`），也不会触发 `code_update` Hook；只有从 RepoMeow GUI、受管流程或 CLI 相应入口内执行的对应操作才会走阶段 Hook。
- 而 `report generate`（默认无 `--no-hooks`）与 `report schedule-run` 现在都会执行报告阶段的 `before_report` / `report_after` Hook——脚本若依赖「跑报告绝不动环境」，请显式加 `--no-hooks`。
