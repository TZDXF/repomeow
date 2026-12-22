# 标签、自定义命令、常用标记、隐藏项、项目服务与终端 Tab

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

颜色格式 `#RGB`/`#RRGGBB`/`#RRGGBBAA`,缺省 `#3b82f6`。删除标签会同时解除各项目绑定。

## 自定义命令

```powershell
repomeow-cli script list -p <项目目录>
repomeow-cli script create -p <项目目录> --name dev --command "pnpm dev" [--description 描述] [--icon rocket]
repomeow-cli script update --id 1 --name dev --command "pnpm dev" [--description 描述] [--icon rocket]
repomeow-cli script delete --id 1
```

`update` 全量提交 name/command,description/icon 缺省会清空(与设置页编辑一致);命令名项目内唯一,重名报 `command_name_conflict`。删除命令会连带移除其常用标记,仅在用户明确要求时执行。

## 常用命令标记(pin)

```powershell
# 列出标记(缺省全部项目;-p 限定单个)
repomeow-cli pin list [-p <项目目录>]

# 标记/取消
repomeow-cli pin set -p <项目目录> --kind <类型> --target-key <标识> --pinned true [--label 名] [--command 内容] [--cwd 目录]
repomeow-cli pin set -p <项目目录> --kind <类型> --target-key <标识> --pinned false
repomeow-cli pin update -p <项目目录> --id <卡片ID> [--name 名称] [--description 简介] [--icon rocket]
repomeow-cli pin reorder -p <项目目录> --ids 3,1,2
repomeow-cli pin reset -p <项目目录> --id <卡片ID>
```

先用 `pin list -p <项目目录>` 读取按展示顺序排列的 `pins`。`--id` 指卡片 `id`，不是 `project_id` 或自定义命令的 `target_key`。`card_name`、`card_description`、`card_icon` 为 SQLite 中的展示覆盖，`null` 表示沿用原始命令或界面默认值；`sort_order` 为空的卡片按标记顺序排在末尾。

- `update` 至少传一个字段，省略保留原值，空字符串清除对应覆盖。图标使用小写标识，如 `rocket`、`package`、`server`、`terminal`、`hammer`。`reset` 清除全部展示覆盖，保留顺序。两者都不修改执行命令或工作目录。
- `reorder` 传入该项目全部卡片 ID（用英文逗号连接，不含空格），不能漏项、重复或跨项目。若列表已变化，重新查询后再排序。

kind 取值:`packageScript`(target-key 为 `<package目录>\n<脚本名>`，中间为实际换行，根目录为 `.`)、`composeFile`、`composeService`、`customCommand`(target-key 为命令 id)、`javaBuild`。标记后出现在系统托盘弹窗的快捷入口。

## 隐藏项

```powershell
repomeow-cli hidden list -p <项目目录>
repomeow-cli hidden set -p <项目目录> --kind <类型> --target-key <标识> --hidden true|false
```

kind 取值:`packageFile` / `packageScript` / `composeFile` / `javaBuild`。隐藏的条目不再在项目详情页展示。

## 项目服务(跨会话共享的长驻命令)

```powershell
# 幂等启动/复用:--npm / --custom / --command 三选一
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

桌面、CLI 和 Agent 共用同一组服务。`up` 复用运行中的同名服务，命令或目录冲突时返回 `service_conflict`，不要自动 `--replace`。停止后重新启动沿用 ID，`generation` 加一。`logs --offset` 仅用于本轮输出；若返回的 `offset` 大于请求值，较早内容已淘汰。`history` 记录运行元数据，不是日志归档。

### 保存命令输出

使用实际 Shell 的语法。以下示例假定目标文件可安全覆盖，路径相对于命令的工作目录。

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

仅重定向 `repomeow-cli service up` 的标准输出保存的是 CLI JSON，不是项目进程输出。管道可能影响颜色和交互。


## 项目阶段 Hook

通过 PATH 直接调用 `repomeow-cli hook`。除 `run` 外的子命令直接读写本地数据库(`hook save/delete/set-enabled/copy/import` 会同步刷新桌面 Hook 视图),不要求桌面在线;`hook run` 通过 IPC 交给桌面 Hook Runner 执行,桌面未运行会自动拉起桌面应用。

```powershell
repomeow-cli hook stages
repomeow-cli hook list (-p <项目目录> | --project-id <id>) [--stage commit]
repomeow-cli hook runs (-p <项目目录> | --project-id <id>) [--stage commit] [--limit 50] [--batch-id <id>]
repomeow-cli hook save --project-id <id> --stage commit --kind inlineCommand --target-key "pnpm lint"
repomeow-cli hook save --id <hookId> --label 新名称 --enabled false   # 更新未传字段保留原值
repomeow-cli hook set-enabled --id <hookId> --enabled true
repomeow-cli hook delete --id <hookId>
repomeow-cli hook copy --source-project-id 1 --target-project-id 2 [--stage commit] [--replace]
repomeow-cli hook export -p <项目目录> > hooks.json
repomeow-cli hook import -p <项目目录> (--json '<JSON>' | --file hooks.json) [--replace]
repomeow-cli hook run -p <项目目录> --stage commit [--work-dir <worktree目录>] [--timeout-secs 900] [--no-wait]
repomeow-cli hook run --hook-id <hookId> [--no-wait]
```

- 阶段共 10 个:`code_update`、`branch_switch`、`commit`、`push`、`worktree_create`、`wiki_update`、`report_after`(`blocking=false`),以及前置拦截型 `before_pull`、`before_push`、`before_report`(`blocking=true`,仅在 RepoMeow 内触发主流程时拦截;外部终端裸跑 `git` 命令不会触发)。
- 类型 `kind`:`packageScript`(`target_key` 为 `<dir>\n<script>`)、`customCommand`(命令 id 字符串)、`inlineCommand`(命令文本)、`dockerCompose`(compose 相对路径,`action_config` 如 `{"action":"up","services":["web"]}`)、`webhook`(URL,`action_config` 如 `{"method":"POST","headers":{}}`)、`aiPrompt`(提示词,`action_config` 如 `{"systemPrompt":"...","maxOutputTokens":2000}`)。
- `--enabled`、`--notify-on-failure` 需显式传布尔值(如 `--enabled false`);`runs` 的 `--limit` 为 1-500。
- `hook run` 默认等待终态并输出 `batchId`/`total`/`succeeded`/`failed`/`skipped`/`runs`;全部成功(含 `skipped`)退出码 0,任一 `failed`/`timeout` 输出 `code="hook_run_failed"` 退出码 1(`detail` 内含结果汇总 JSON),超时为 `hook_wait_timeout`。脚本只要触发结果时用 `--no-wait` 立即拿 `batchId`,再用 `hook runs --batch-id <id>` 轮询。触发 Hook 属于有副作用的执行,仅在用户明确要求时运行。

## 桌面终端 Tab

```powershell
# 列出 Tab(-p 可限定项目),获取后续操作需要的 id
repomeow-cli terminal list [-p <项目目录>]
repomeow-cli terminal output --id 1 [-p <项目目录>]

# 向交互终端输入文本;--enter 追加回车(仅发送回车可用 --text "" --enter)
repomeow-cli terminal input --id 1 --text "y" [--enter] [-p <项目目录>]

# 只能执行项目已有命令,由桌面端验证目标并生成最终命令
repomeow-cli terminal create npm -p <项目目录> --name dev [--package .]
repomeow-cli terminal create custom -p <项目目录> --id 1

# 启动已停止/退出的 Tab;停止;强制重启
repomeow-cli terminal start --id 1 [-p <项目目录>]
repomeow-cli terminal stop --id 1 [-p <项目目录>]
repomeow-cli terminal restart --id 1 [-p <项目目录>]
```

`output` 可读取当前输出缓冲;`input` 写入运行中 Tab,已结束时返回 `written=false`。输入、停止和重启前确认目标 Tab ID 与项目,必要时用 `-p` 限定,避免操作用户正在使用的其他终端。这些命令会启动或唤醒桌面应用,任务显示在应用内终端中,方便用户手动接管,由独立 Runner 托管。`create` 不接受任意命令文本,也不提供 Docker 操作;重复创建同一 npm/custom 命令会复用运行中的 Tab。`input/start/restart` 仅允许 npm/custom 类型 Tab,不能操作 Shell/Agent/Docker Tab 绕过限制。`start` 不会重复启动已运行 Tab;`restart` 总是按原命令和目录重启。退出桌面时可选择保留运行。
