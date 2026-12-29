# 项目管理、工作空间、Wiki 与项目 AI 问答

通过 PATH 直接调用 `repomeow-cli`。`<项目目录>` 指 RepoMeow 登记项目时使用的目录。

## 项目登记管理

```powershell
# 列出项目(默认未归档;--archived 列出已归档)
repomeow-cli project list [--archived]

# 按目录查询单个项目(含已归档)
repomeow-cli project get -p <项目目录>

# 登记项目(目录必须已存在;--name 缺省取目录名)
repomeow-cli project add -p <项目目录> [--name 名称] [--description 描述]

# 更新名称/描述(缺省项保持原值)
repomeow-cli project update -p <项目目录> [--name 名称] [--description 描述]

# 归档 / 恢复 / 删除(删除仅移除登记与关联数据,不动磁盘目录)
repomeow-cli project archive -p <项目目录>
repomeow-cli project unarchive -p <项目目录>
repomeow-cli project delete -p <项目目录>

# 项目开关:收藏 / 跟踪更新(远端有更新自动快进) / Wiki 自动增量更新
repomeow-cli project set-favorite -p <项目目录> --enabled true|false
repomeow-cli project set-auto-pull -p <项目目录> --enabled true|false
repomeow-cli project set-wiki-auto-update -p <项目目录> --enabled true|false

# 项目级通知开关(不在 notify 组;--help 中 --enabled 显式 true/false)
repomeow-cli project set-notify-git-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-wiki-update -p <项目目录> --enabled true|false
```

## 工作空间与访问统计

```powershell
# 工作空间列表 / 创建或整组覆盖成员 / 删除（不影响项目登记）
repomeow-cli workspace list
repomeow-cli workspace set [--id <工作空间id>] --name <名称> [-p <项目目录>]...
repomeow-cli workspace delete --id <工作空间id>

# 项目访问统计(归 project 组):最近主动打开时间 at(Unix 毫秒)与累计次数 count
repomeow-cli project visits
```

`workspace set` 不传 `--id` 时创建；**成员是整组覆盖**：项目最多属于一个工作空间，传入 `-p` 的项目会从其它工作空间移出，**不传 `-p` 会把该工作空间成员清空**。改成员前务必先 `workspace list` 读取现有成员并合并。写操作声明 `workbench` 域，GUI 与 CLI 共用数据库，修改后首页自动刷新。`workspace list` 只读无写域。

## 项目资产与数据查询

```powershell
# 只读扫描项目资产(npm scripts / compose / java 构建),不要求项目已登记,也不执行任何命令
repomeow-cli project assets -p <目录> [--kind npm,compose,java]

# 报告历史摘要(-p 可省略;--limit 默认 10,超界收敛到 1..=200;--offset 默认 0,均只返回不含正文的摘要)
repomeow-cli project reports [-p <项目目录>] [--limit 10] [--offset 0]

# 项目登记的自定义命令(script list 的兼容速查入口,新脚本优先用 script list)
repomeow-cli project commands -p <项目目录>
```

- `project assets`：`--kind` 支持逗号分隔，取值 `npm|compose|java`（大小写不敏感、去重，默认全部三类），非法值报 `invalid_arguments` 退出 2；目录不存在或不是目录报 `invalid_path` 退出 1。返回 `{projectPath, kinds, npm?, compose?, java?}`，只包含所选类别的同名键（`npm` 为 `PackageScriptsGroup[]` 含 `dir/package_name/package_manager/scripts`）。写域 `[]`。
- `project reports`：返回 `{"reports":[ReportHistoryItem 摘要]}`（按生成时间倒序，无 `result` 正文），正文用 `report history-get --id <id>`。写域 `[]`。
- 需要登记状态的项目命令在未登记或已归档时返回 `project_not_found`（`project get`/`archive`/`unarchive`/`delete` 对已归档项目仍可操作）。除 `project set-notify-*`（写域 `["project"]`）外，`project` 写操作声明 `["project","tag","script","pin","hidden","report","wiki"]` 七域并触发对应 GUI 缓存刷新。

## Wiki 查询与管理

```powershell
# Wiki 目录与 meta.json 元数据
repomeow-cli wiki dir -p <项目目录>

# Wiki 大纲:每页 id/标题/简介/分区/来源文件;顶层 stale 表示整本落后于当前 HEAD
repomeow-cli wiki pages -p <项目目录>

# 读某页正文:按 UTF-8 字符边界字节分页(返回的 stale 也是整本级标记,不是单页独立标记)
repomeow-cli wiki read -p <项目目录> --page-id <页面id> [--offset-bytes 0] [--max-bytes 24576]

# 整本生成(默认 zh-CN)/增量更新(默认跟随 settings.json 语言,默认本地无头跑 wiki_update Hook)
repomeow-cli wiki generate -p <项目目录> [--language zh-CN|en-US] [--concurrency 2]
repomeow-cli wiki update -p <项目目录> [--language zh-CN|en-US] [--fallback-regenerate] [--no-hooks]

# 只重生成指定单页(复用 config.json 模型/思考,不触发 wiki_update Hook,不影响其它页)
repomeow-cli wiki regenerate-page -p <项目目录> --page-id <页面id> [--language zh-CN|en-US]

# 生成配置查询 / 局部 patch 更新(默认保留未传字段与未知扩展字段)
repomeow-cli wiki config-get -p <项目目录>
repomeow-cli wiki config-set -p <项目目录> [--model providerId/modelId] [--thinking high] [--concurrency 4] [--reset-unspecified]

# 删除已生成的 Wiki(整个目录;不影响项目登记)
repomeow-cli wiki delete -p <项目目录>
```

### Wiki 关键契约（防误覆盖、防误烧额度）

- **`stale` 层级**：`wiki pages` 顶层 `stale` 与 `wiki read` 返回对象的 `stale` 都是**整本落后于当前 HEAD** 的标记；`pages[]` 每个元素只有 `{id,title,description,section,relevantFiles}`，**没有单页 `stale` 字段**。未生成 Wiki 时查询类命令返回 `wiki_not_generated` 退出 1。
- **`wiki read` 字节分页**：`--offset-bytes` 默认 0（落在多字节字符中间向后对齐到下一 UTF-8 边界，返回的 `offsetBytes` 为实际起始偏移）；`--max-bytes` 默认 24576（24 KiB），合法范围 `1..=262144`（超出报 `invalid_arguments` 退出 2）。返回 `{id,title,file,stale,content,truncated,offsetBytes,nextOffsetBytes}`；`offset` 超出正文总长返回 `content=""`、`truncated=false`、`nextOffsetBytes=null`（不报错）。当 `truncated=true` 时用 `nextOffsetBytes` 作为下一次 `--offset-bytes` 续读直到 `false` 拼接即得全文；若 `max-bytes` 小于起始单字符宽度会至少前进一个完整字符（保证循环前进）。
- **`wiki config-set` 默认安全 patch**：默认只覆盖本次显式传入的字段，未传字段与 `config.json` 中未建模的额外字段（如手工扩展键）都保留。`--model ""` 或 `--thinking ""` 可将该项清空为默认；`--reset-unspecified` 才恢复旧版「以默认配置重置并清掉未传字段与扩展字段」的整份覆盖行为。校验在落盘前完成，失败报 `invalid_arguments` **退出 2** 且不写文件：
  - `--concurrency`：`1..=8`（`0` 或 `>8` 拒绝，不静默 clamp，也不表示清除）；
  - `--thinking`：`off|minimal|low|medium|high|xhigh|max`；
  - `--model`：必须为 `providerId/modelId`（modelId 内可再含 `/`），且 `providerId` 与 `modelId` 必须在 `<数据根>/ai-config.json` 的 `providers` 中真实存在（与 GUI 同源，不只查静态内置目录）。写域 `["wiki"]`。
- **`wiki update` 语言、回退与 Hook（CLI 与 GUI 的重要差异）**：
  - 语言优先级：显式 `--language`（仅 `zh-CN`/`en-US`，非法报 `invalid_language` 退出 1）> `<数据根>/settings.json` 的 `language` > `zh-CN`。`wiki generate` 未传语言时仍固定缺省 `zh-CN`，`wiki regenerate-page` 与 `wiki update` 一样跟随 `settings.json`。
  - **增量失败默认直接报错退出 1，不会自动整本覆盖**：GUI 手动点更新在失败（旧 generator、历史改写等）时会自动整本 `generate`，而 CLI 默认不做这一步以防意外烧额度；只有显式加 `--fallback-regenerate` 才会在增量失败时回退整本 `generate`（回退成功返回 `{"generated":true,"fellBackToGenerate":true,"pageIds":[...],"pageCount":N,"updateError":"...","projectDirectory","wikiDirectory"}`，回退整本不触发 Hook）。正常增量成功返回 `{"updated":bool,"fellBackToGenerate":false,"projectDirectory","updatedPageCount","updatedPageIds"}`。
  - **Hook 本地无头执行**：默认只要增量更新实际更新了页面（`updatedPageIds` 非空），就在 CLI 进程内、Wiki 目录 `operation_guard` 释放之后按 `wiki_update` 阶段本地无头执行启用的 Hook（上下文与桌面 `trigger_source="manual"` 一致，不调用桌面 IPC、不拉起桌面 GUI）；Hook 失败只写 stderr `[hook]` 诊断日志，不影响已完成的 Wiki 结果。加 `--no-hooks` 完全跳过；无页面更新时不触发。`wiki generate` 与 `wiki regenerate-page` 均不触发 Hook。
- **`wiki regenerate-page`**：要求 Wiki 已生成完成（`meta.json` status=completed）且 `--page-id` 在 `wiki pages` 大纲中，否则报 `wiki_not_generated` 或 `wiki_page_not_found`（退出 1，`--page-id` 空串报 `invalid_arguments` 退出 2）。复用目录 `operation_guard` 与 `config.json` 的 `model`/`thinking`，暂存写入并校验（首行 `# <title>`、3–10 条合法 sources）后原子替换目标页并提交内部 Wiki git 快照；校验失败原页与其它页不动。返回 `{pageId,title,updated:true,model,generator,language,projectDirectory,wikiDirectory}`。不触发 `wiki_update` Hook、不发 Wiki 通知。
- **锁与写域**：`wiki generate` / `wiki update` / `wiki regenerate-page` 写域均为 `["wiki","ai"]` 且锁模式为 `ShortTransactionOnly`（只在发布 revision 时短持 `cli-write.lock`，不全程占用全局写锁；同项目并发写仍由 Wiki 目录锁互斥）。`wiki delete` 写域 `["wiki"]`（Exclusive）。

## 项目文件与自定义命令只读速查

`project read-file` 返回带 1-based 行号前缀的内容；`hasMore=true` 时用 `--offset-line <endLine+1>` 续读。`--path` 必须是项目内相对路径（`/` 分隔），拒绝越界与符号链接逃逸；二进制文件返回 `binary_file` 错误。读取基于前 512KB 预览，`previewTruncated=true` 时不能继续读取预览范围之外的行，`totalLines` 也仅统计预览内容。普通文件读取优先使用 agent 原生工具。

## 项目 AI 问答(chat)

`chat` 组无头运行内置问答 agent，会话历史保存在 `<数据根>/projects.db` 的 `chat_history` 与 `chat_active_sessions` 表中，与桌面 ChatDock **同表互通**（桌面打开会话列表即可看到并恢复完整上下文）。所有 `chat` 子命令 `write_domains` 均为 `[]`（靠 SQLite 事务保证原子性，不拿全局写锁、不发全局刷新事件），全程无头、绝不拉起桌面。

```powershell
# 发送消息并跑完工具循环:消息三选一必填互斥(--message / --content / --stdin,stdin 上限 1 MiB 去 BOM)
repomeow-cli chat send -p <项目目录> --message "这个项目怎么启动？" [--session-id <id>] [--model providerId/modelId] [--thinking low|medium|high] [--timeout-secs 300]
repomeow-cli chat send -p <项目目录> --stdin --jsonl
# 副作用工具需显式授权(仅在用户明确同意时)
repomeow-cli chat send -p <项目目录> --message "修复并验证" --auto-approve
repomeow-cli chat send -p <项目目录> --message "只运行测试" --allow-tools bash

# 会话管理
repomeow-cli chat session-list -p <项目目录> [--limit 50]
repomeow-cli chat session-get --session-id <id> [-p <项目目录>]
repomeow-cli chat session-delete --session-id <id> [-p <项目目录>]
```

- **`chat send` 参数与校验**：
  - `-p/--project-directory`（别名 `--project`）必填；目录必须存在，**不要求在 RepoMeow 登记**（未登记时 `projectName` 取目录名）。
  - 消息源 `--message`/`--content`/`--stdin` 三选一 clap 强制；缺一个或多传报 `invalid_arguments` 退出 2。`--stdin` 在拿锁前读取（≤1 MiB、去一个 UTF-8 BOM、非 UTF-8 拒绝）；空或纯空白消息在调模型前报 `invalid_arguments` 退出 2。
  - `--session-id`：不传生成 `chat-<uuid>` 新会话；传了若存在则加载历史续聊（**可跨子进程多轮续聊**），不存在则以该 id 新建。仅允许 `1..=128` 位 ASCII 字母/数字/`-`/`_`（`/`、`\`、`..`、`.` 均拒绝，`invalid_arguments` 退出 2）。
  - `--model`：支持 `providerId/modelId` 或 `providerId:modelId`；不传读 `ai-config.json` 的 `chat` 偏好回退 `defaultModel`（只读配置，不改默认模型）。模型不存在报 `ai_not_configured`（退出 1），引用格式非法报 `invalid_arguments`（退出 2）。
  - `--thinking`：`off|minimal|low|medium|high|xhigh|max`（非法退出 2）。不传时默认模型跟随 `chat` 偏好，显式 `--model` 时按模型推理能力取 `medium` 或 `off`。
  - `--timeout-secs`：默认 `300`（`0` 非法退出 2）；超时取消流与工具并以 `chat_timeout` 退出 **1**。
- **工具审批默认安全策略**：默认挂载并放行只读工具 `read`/`grep`/`find`/`ls`（绑定 `RestrictedEnv` 沙箱，限项目根内、拒绝符号链接逃逸）与 `read_project_file`。副作用工具 `bash`/`write`/`edit` 挂载但默认在 `before_tool_call` 门禁拦截：**工具不执行、无副作用**，结果返回：
  - 退出码 **0**，`status: "approval_required"`、`finishReason: "tool_approval_required"`，`pendingToolCalls: [{id,name,args}]`，时间线中对应 `toolRuns` 标记未执行（不会假装修改成功）。
  - 显式 `--auto-approve` 放行全部三个副作用工具；`--allow-tools bash,write`（逗号分隔、可重复传）按白名单放行（未挂载的工具名报 `invalid_arguments` 退出 2）。不要把 `--auto-approve` 当默认参数使用。
- **`chat send` 输出 schema**：
  - 默认 stdout 单个 JSON：`{"sessionId","status":"ok"|"approval_required","finishReason","message","messageId","usage":{"inputTokens","outputTokens","totalTokens","cachedTokens","costTotal","contextTokens"},"toolCallCount","pendingToolCalls":[]}`。
  - `--jsonl`：stdout 逐行 NDJSON（无额外非 JSON 行），每行带 `type`：`session_start`（首行，含 `sessionId/projectPath/model`）、`textDelta`/`thinkingDelta`/`toolCall`/`toolResult`/`turnEnd`/`retryScheduled`/`retryStarted`，最后一行恒为 `type:"done"`（内容与上面的最终 JSON 相同，含完整 `message` 和 `usage`）。中途致命错误时 stdout 只保留已发出的合法事件行、不写 `done`，错误 JSON 写 stderr 并退出 1 或 2。
- **会话管理子命令**：
  - `session-list`：`--limit` 默认 50、范围 `1..=500`（越界退出 2），按 `updated_at DESC` 返回 `{"projectPath","sessions":[{"sessionId","title","createdAt","updatedAt"(Unix秒),"messageCount","active"}]}`。
  - `session-get`：`-p` 可选；不传 `-p` 时全局按 `session_id` 定位，不存在报 `chat_session_not_found`（退出 1）、多项目同 id 报 `chat_session_ambiguous`（退出 1，需加 `-p`）。返回 `{sessionId,projectPath,title,updatedAt,messageCount,messages,toolRuns,state,agentMessages}`（`state`/`agentMessages` 与 GUI 存储结构一致）。
  - `session-delete`：先校验 `session-id` 安全字符（路径穿越退出 2），再在单个 SQLite 事务内删除会话并清理指向它的活动会话指针，不影响其它会话；不存在报 `chat_session_not_found` 退出 1。成功返回 `{"deleted":true,"sessionId","projectPath"}`。
- **退出码汇总**：`0` = 回合完成（含 `approval_required`）或会话管理成功；`2` = `invalid_arguments`（参数/消息源/stdin/session-id/thinking/timeout/limit 非法）；`1` = 业务/运行错误（`ai_not_configured`、AI 网络/鉴权错误、`chat_timeout`、`chat_session_not_found`、`chat_session_ambiguous` 等）。
