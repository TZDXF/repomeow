# 标签、自定义命令、常用标记、隐藏项、项目阶段 Hook 与共享终端/服务

通过 PATH 直接调用 `repomeow-cli`。`<项目目录>` 指 RepoMeow 登记项目时使用的目录(需未归档)。

## 标签

```powershell
repomeow-cli tag list
repomeow-cli tag create --name 后端 [--color "#ff0000"]
repomeow-cli tag update --id 1 --name 前端 [--color "#00ff00"]
repomeow-cli tag delete --id 1

# 全量覆盖项目的标签绑定;省略 --tag-ids 即清空
repomeow-cli tag set-project -p <项目目录> --tag-ids 1,2
repomeow-cli tag set-project -p <项目目录>
```

颜色格式 `#RGB`/`#RRGGBB`/`#RRGGBBAA`,`tag create` 缺省颜色为 `#3b82f6`。注意 **`tag update` 会同时覆盖名称与颜色：省略 `--color`（或传空）会把颜色重置为默认 `#3b82f6`，不会保留原色**；只想改标签名时，先用 `tag list` 查出当前颜色并显式传入 `--color`。删除标签会同时解除各项目绑定。`tag list` 只读无写域；其它 `tag` 写命令写域 `["tag","project"]`。

## 自定义命令

```powershell
repomeow-cli script list -p <项目目录>
repomeow-cli script create -p <项目目录> --name dev --command "pnpm dev" [--description 描述] [--icon rocket]
repomeow-cli script update --id 1 --name dev --command "pnpm dev" [--description 描述] [--icon rocket]
repomeow-cli script delete --id 1
```

`update` 全量提交 name/command,description/icon 缺省会清空(与设置页编辑一致);命令名项目内唯一,重名报 `command_name_conflict`。删除命令会连带移除其常用标记,仅在用户明确要求时执行。`script list` 只读无写域；其它 `script` 写命令写域 `["script","pin"]`。

## 常用命令标记(pin)

```powershell
# 列出标记(缺省全部项目;-p 限定单个)
repomeow-cli pin list [-p <项目目录>]

# 标记/取消(--pinned true 时 --label 与 --command 条件必填且非空白!)
repomeow-cli pin set -p <项目目录> --kind <类型> --target-key <标识> --pinned true --label <名称> --command <执行内容> [--cwd 目录]
repomeow-cli pin set -p <项目目录> --kind <类型> --target-key <标识> --pinned false
repomeow-cli pin update -p <项目目录> --id <卡片ID> [--name 名称] [--description 简介] [--icon rocket]
repomeow-cli pin reorder -p <项目目录> --ids 3,1,2
repomeow-cli pin reset -p <项目目录> --id <卡片ID>
```

- **`pin set --pinned true` 条件必填校验**：clap 层 `--label`/`--command` 仍是可选参数，但业务前置校验在打开数据库前检查：当 `--pinned true` 时若 `--label` 或 `--command` 缺失或为纯空白，报 **`code="invalid_arguments"`、退出码 2**（提示先 `pin list` 查看并补全两个 flag）。`--pinned false` 取消标记无需提供这两个字段。
- 先用 `pin list -p <项目目录>` 读取按展示顺序排列的 `pins`。`--id` 指卡片 `id`，不是 `project_id` 或自定义命令的 `target_key`。`card_name`、`card_description`、`card_icon` 为 SQLite 中的展示覆盖，`null` 表示沿用原始命令或界面默认值；`sort_order` 为空的卡片按标记顺序排在末尾。
- `update` 至少传一个字段，省略保留原值，空字符串清除对应覆盖。`reset` 清除全部展示覆盖，保留顺序。`reorder` 传入该项目全部卡片 ID（用英文逗号连接），不能漏项、重复或跨项目。
- kind 取值:`packageScript`(`target-key` 为 `<package目录>\n<脚本名>`，根目录为 `.`)、`composeFile`、`composeService`、`composeAction`、`customCommand`(`target-key` 为命令 id)、`javaBuild`。写域：`pin list` 为 `[]`，其余 pin 命令为 `["pin"]`；`hidden set` 为 `["hidden"]`（`hidden` kind：`packageFile`/`packageScript`/`composeFile`/`javaBuild`）。

## 项目服务(跨会话共享的长驻命令)

`service` 本地无头直连独立隐藏 Runner（不启动或唤醒桌面），`service` 全部子命令 `write_domains` 均为 `[]`（GUI 终端面板靠约 1s 轮询 `list_command_sessions` 同步 label/状态等变化）。

```powershell
# 幂等启动/复用:--npm / --custom / --command 三选一
repomeow-cli service up -p <项目目录> --name dev --npm dev
repomeow-cli service up -p <项目目录> --name dev --custom <自定义命令id>
repomeow-cli service up -p <项目目录> --name api --command "uvicorn app:app --reload" [--cwd sub] [--label 展示名] [--shell cmd|powershell|gitbash|sh] [--replace]

repomeow-cli service list [-p <项目目录>]
repomeow-cli service status --id 1
repomeow-cli service logs --id 1 [--tail 200 | --offset <字节偏移>] [--max-bytes 262144]
repomeow-cli service input --id 1 --text "y" [--enter]
repomeow-cli service resize --id 1 --cols 120 --rows 40
repomeow-cli service rename --id 1 --name <新展示名>
repomeow-cli service history --id 1 [--limit 50]
repomeow-cli service restart --id 1
repomeow-cli service stop --id 1
repomeow-cli service remove --id 1
```

- **共享会话与统一 kind 规则**：GUI 桌面终端面板、`terminal` 组（桌面 IPC）与 `service` 组（本地直连）后端共用同一 `crate::service` Runner、注册表和会话 ID。会话生命周期与输入**不再按 kind 区分权限**（npm/custom/shell/docker/java/ai/hook/command 等所有 kind 一致处理）。区别只在于入口与输出形态：`service` 无头不拉桌面、`logs` 支持 `--offset` 绝对字节偏移增量读取；`terminal` 走桌面视图（会启动/唤醒桌面）、`output` 返回清洗 ANSI 控制字符后的文本快照。
- **`service input` 返回 JSON**：`{"id":1,"written":4,"bytesWritten":4,"enter":true}`——`written` 与新增字段 **`bytesWritten`** 都是写入的字节数（`--enter` 追加的字节为 `\r`，已计入字节数）。空 `--text` 且不带 `--enter` 可只发送回车。
- **`service resize`**：`--cols` 与 `--rows` 均为 `1..=1000`（超界 `invalid_arguments` **退出 2**）。成功返回 `{"id":1,"cols":120,"rows":40,"resized":true}`。会话不存在报 `service_not_found`（退出 1）；非 PTY 会话或未在运行（已退出/停止/启动失败）报 `service_not_interactive`（退出 1，不会静默成功）。无头纯本地 PTY 操作。
- **`service rename`**：`--name`（可见别名 `--label`）trim 后必须非空且不超过 120 字符，否则 `invalid_arguments` **退出 2**；会话不存在报 `service_not_found` 退出 1。修改的是展示字段 `label`，**不改服务身份 `name`、不影响运行状态、重启保留**。成功返回 `{"id":1,"name":"<trim后名称>","label":"<同name>"}`。
- **错误码**：`input`/`resize` 对会话不存在报 `service_not_found`（退出 1），对未运行或非 PTY 会话报 `service_not_interactive`（退出 1）。

### 保存命令输出

默认每代仅保留最近 2 MiB 内存环形输出，重启/停止清空，结束后不可依赖长期回放。使用 Shell 原生重定向把重定向写在 `service up --command` 的命令字符串内部，而不是加在 CLI 外层（外层 `>` 只会保存 CLI 返回的 JSON）。确认路径可写且不覆盖用户文件，不记录密钥，勿提交日志：

```sh
# macOS / Linux：只保存到文件，保留构建退出码
repomeow-cli service up -p . --name build --command 'pnpm build > build.log 2>&1'
# 需同时显示时，显式使用 Bash 的 pipefail，避免 tee 成功掩盖构建失败
repomeow-cli service up -p . --name build --command "bash -o pipefail -c 'pnpm build 2>&1 | tee build.log'"
```

```powershell
# Windows：外层 PowerShell 使用单引号，让子 Shell 获取退出码
repomeow-cli service up -p . --name build --shell powershell --command 'pnpm build 2>&1 | Tee-Object -FilePath build.log; exit $LASTEXITCODE'
```

## 项目阶段 Hook

除 `run` 外，`hook` 子命令直接读写本地数据库；配置类写操作（`save`/`update`/`reorder`/`clear-runs`/`delete`/`set-enabled`）写域均为 `["script"]`（Exclusive 短事务锁），桌面 `ProjectHooks` 页订阅 `script` 域会自动回读刷新，不要求桌面在线。

```powershell
repomeow-cli hook stages
repomeow-cli hook list (-p <项目目录> | --project-id <id>) [--stage commit]
repomeow-cli hook runs (-p <项目目录> | --project-id <id>) [--stage commit] [--limit 50] [--batch-id <id>]

# 配置增改(局部 patch) / 启停 / 删除 / 整阶段重排 / 清理运行记录
repomeow-cli hook save -p <项目目录> --stage <STAGE> --kind <KIND> --target-key <KEY> [--label 标签] [--args 参数] [--action-config '<JSON>'] [--working-dir 子目录] [--enabled true|false]
repomeow-cli hook update --id <hookId> [--stage <STAGE>] [--kind <KIND>] [--target-key <KEY>] [--label <标签>] [--args <参数>] [--action-config '<JSON>'] [--working-dir <目录>] [--enabled true|false]
repomeow-cli hook reorder (-p <项目目录> | --project-id <id>) --stage <STAGE> --ids <id1,id2,...>
repomeow-cli hook clear-runs (-p <项目目录> | --project-id <id>) [--stage <STAGE>]
repomeow-cli hook set-enabled --id <hookId> --enabled true|false
repomeow-cli hook delete --id <hookId>

# 触发执行:默认走桌面 Runner(拉起 GUI);加 --headless 才纯本地无头执行
repomeow-cli hook run (-p <项目目录> | --project-id <id>) --stage <STAGE> [--work-dir <目录>] [--headless] [--timeout-secs 900]
repomeow-cli hook run (-p <项目目录> | --project-id <id>) --stage <STAGE> --headless [--work-dir <目录>]
```

- **阶段与类型**：10 个阶段：`code_update`、`branch_switch`、`commit`、`push`、`worktree_create`、`wiki_update`、`report_after`（`blocking=false` 事后旁路），`before_pull`、`before_push`、`before_report`（`blocking=true` 前置拦截）。**外部终端裸跑系统 `git` 命令不会触发这些 Hook**（只有 RepoMeow GUI/受管主流程或显式 `hook run` 触发）。6 种 `kind`：`packageScript`（`target_key` 为 `<dir>\n<script>`）、`customCommand`（命令 id 字符串）、`inlineCommand`（命令文本）、`dockerCompose`（compose 相对路径，`action_config` 如 `{"action":"up","services":["web"]}`）、`webhook`（URL，`action_config` 如 `{"method":"POST","headers":{}}`）、`aiPrompt`（提示词文本，`action_config` 如 `{"systemPrompt":"...","maxOutputTokens":2000}`）。
- **`hook save` 只创建**（不接受 `--id`）；要改配置用 **`hook update`**（Tauri `update_project_hook` 也已注册供 GUI 调用，写后 emit hook 变更并声明 `script` 域）。
- **`hook update`（局部 patch）**：`--id` 必填。未传字段全部保留原值；`--args ""` / `--working-dir ""` 清空对应字段，`--label ""` 按目标重新推导默认 label，`--action-config "{}"` 或空串清空。至少传一个字段，否则 `invalid_arguments` **退出 2**。底层复用 `store::update_hook` 与创建相同的 `validate_input` 校验并做排除自身 id 的重复检查（冲突报 `hook_duplicate` 退出 1）；CLI `hook update` 对不存在的 id 报 `hook_not_found`（退出 1）；配置非法按 `validate_input` 返回 `hook_invalid_config`/`hook_stage_unknown` 等业务码（退出 1）。成功直接输出更新后的 `ProjectHook` JSON（**snake_case 字段**：`id/project_id/stage/kind/target_key/label/args/action_config/working_dir/enabled/sort_order/created_at/updated_at`）。
- **`hook reorder`**：`--stage` 与 `--ids`（逗号分隔或重复传）必填。CLI 层严格要求 `--ids` **无重复、无遗漏地恰好等于该项目该 stage 的全部 Hook id**（漏 id、重复、混入其它阶段/项目 id、空列表或非正整数都报 `invalid_arguments` **退出 2**）；非法 stage 报 `hook_stage_unknown` 退出 1。成功返回 `{"reordered":true,"projectId":1,"stage":"commit","ids":[3,1,2]}`。
- **`hook clear-runs`**：可选 `--stage` 限定阶段（省略清理该项目全部阶段）；非法 stage 报 `hook_stage_unknown` 退出 1。单事务删除并返回 `{"projectId":1,"stage":"before_push","deleted":3}`（未传 stage 时 `"stage":null`）。
- **`hook run` 两种模式严格区分**：
  - **默认桌面模式（不带 `--headless`）**：经 `execute_via_desktop`（IPC `RunHooks`）交给桌面 Runner 执行，**桌面未运行会自动拉起桌面 GUI**；`--no-wait` 只是预插 `queued` 后立即返回 `batchId`，**不能阻止拉起桌面**。此模式支持 `--no-wait`（立即返回 `{batchId,projectId,total,waiting:false}`）与 `--timeout-secs`（默认 900，>0）。
  - **无头模式（`--headless`）**：全程不调用 `execute_via_desktop`、不走桌面 IPC、**绝不拉起桌面 GUI**，在 CLI 进程内直接运行并落 `project_hook_runs` 表。全部 6 种 `kind` 均支持无头执行：
    - 命令类（`packageScript`/`customCommand`/`inlineCommand`/`dockerCompose`）：在本地 **非 PTY shell**（Unix `sh -c`、Windows `cmd /C`）运行，stdin 置空、直接捕获 stdout/stderr 与退出码（单命令固定 600s 保护超时）；**不关联桌面终端 Tab，`session_id` 为 `null`**，也无法聚焦桌面终端会话或发桌面系统通知；通过子进程环境变量注入相同的 `REPOMEOW_*` 环境变量。`dockerCompose` 依赖本机 `docker` CLI 可用。
    - `webhook`：本地 HTTP 请求（非 2xx 判失败）；`aiPrompt`：读数据目录 AI 配置调模型并记录 `ai_usage`（`task_type=hook_ai`）。
  - **无头限制与组合参数**：`--headless --no-wait` **被拒绝**，报 `invalid_arguments` **退出 2**——无头进程必须在退出前等子进程全部收尾，否则进程退出会终止正在跑的 Hook。`--headless` 模式下同步执行并忽略桌面轮询超时参数语义，结果落库后返回。
  - **`--hook-id` 语义**：指定单条时忽略 `enabled` 并以 Hook 自身 `stage` 为准；否则执行该 stage 的 `enabled` Hook。`--hook-id` 模式下项目参数可省略（同时传了则必须与 Hook 所属项目一致）。
  - **结果与退出码**：`runs` 数组元素是 DB 读出的完整 `ProjectHookRun`（**snake_case 字段**，含 `session_id: null`、`exit_code`、`duration_ms`、`output_summary` 等），外层汇总为 camelCase：`{"batchId","projectId","total","succeeded","failed","skipped","runs":[...],"stage","headless":true}`。全部成功（含 `skipped`）退出 **0**；任一失败或超时退出 **1**，stderr 为 `code="hook_run_failed"` 且 `detail` 为上述汇总 JSON 的字符串形式，stdout 为空；串行批次失败后停止后续未执行项并标记 `skipped`。

## 桌面终端 Tab

`terminal` 组全部通过桌面 IPC 执行，**会启动或唤醒桌面应用**（`write_domains` 均为 `[]`）：

```powershell
repomeow-cli terminal list [-p <项目目录>]
repomeow-cli terminal output --id 1 [-p <项目目录>]
repomeow-cli terminal input --id 1 --text "y" [--enter] [-p <项目目录>]

# 创建 npm / custom / 交互式 Shell 会话
repomeow-cli terminal create npm -p <项目目录> --name dev [--package .]
repomeow-cli terminal create custom -p <项目目录> --id 1
repomeow-cli terminal create shell [-p <项目目录>] [--shell cmd|powershell|gitbash] [--name <展示名>]

repomeow-cli terminal start --id 1 [-p <项目目录>]
repomeow-cli terminal stop --id 1 [-p <项目目录>]
repomeow-cli terminal restart --id 1 [-p <项目目录>]
```

- **与 `service` 已统一 kind 规则（删除旧防绕过说法）**：`terminal` 与 `service` 操作同一批共享 Runner 会话，原 `input`/`start`/`restart` 仅限 `npm/custom` 的 IPC 白名单已删除——**Shell/Docker/Agent 等任意 kind 现在都可输入、启动和重启**，不再报 `command_not_found`（旧文档所谓「防止绕过限制」不成立，那从来不是安全边界）。
- **`terminal input` 返回与错误**：
  - 成功：`{"id":1,"written":true,"bytesWritten":4,"enter":true}`——注意与 `service input` 的兼容差异：`terminal input.written` 保持**布尔 `true`**，新增数值 **`bytesWritten`** 表示写入字节数（`--enter` 的 `\r` 计入）；`service input.written` 则是数字字节数。两者都有数值 `bytesWritten`，脚本应统一读 `bytesWritten`。
  - 未运行或非 PTY 会话：**不再返回 `written:false` 对象，而是报错** `service_not_interactive`（退出 1）；会话不存在或 `-p` 与会话不匹配报 `service_not_found`（退出 1，`output`/`stop` 对不存在会话仍用 `terminal_session_not_found`）。空 `--text` 未带 `--enter` 报 `command_content_required`（退出 1）。
  - `start`/`restart`/`stop` 对不存在会话仍返回 `terminal_session_not_found`（退出 1）。
- **`terminal create shell`**：新建交互式 Shell 会话（与 GUI「+」共用 `create_shell_session_impl`）。`-p` 可省略（缺省取进程当前工作目录），但目录**必须是 RepoMeow 已登记未归档项目**（否则 `project_not_found` 退出 1）；`--shell` 在 Windows 支持 `cmd|powershell|gitbash`（不传用应用默认 shell）；`--name` 缺省按 `Shell 1`、`Shell 2` 自动编号。成功返回 `{"started":true,"id":<会话id>,"kind":"shell","name":"<label>","session":{...}}`。
- 其余行为：`output` 为桌面展示清洗后的文本快照；`create npm`/`create custom` 只引用已发现 npm script 或已登记自定义命令，不接受任意命令文本；`start` 不重复启动已运行 Tab；`stop` 停止进程树；桌面退出时可选择保留运行。
