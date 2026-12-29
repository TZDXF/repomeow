# AI 配置、提示词、Git 账号、文件、资源库、通知与全局设置

通过 PATH 直接调用 `repomeow-cli`。除特别说明外，参数或 JSON/stdin 非法报 `invalid_arguments` 退出码 **2**（stdout 为空，stderr 为 `{"code","message","detail"}`），业务/网络/冲突错误退出码 **1**。

## AI 接入配置与诊断

```powershell
# 读取完整配置(含 apiKey 明文 + 顶层 configHash;文件缺失时播种基础配置;只读不写域)
repomeow-cli ai config-get

# 全量覆盖配置(可加 --expected-hash 做乐观并发 CAS)
repomeow-cli ai config-save --file <配置.json> [--expected-hash <config-get 的 configHash>]

# 单厂商原子 upsert / 删除(不影响其它 provider)
repomeow-cli ai provider-set (--file <provider.json> | --content '<JSON>' | --stdin) [--id <providerId>]
repomeow-cli ai provider-delete --id <providerId>

# 从 CC Switch 导入(同名默认 skip,--overwrite 才覆盖;--dry-run 只预览)
repomeow-cli ai import-cc-switch [--path <目录或config.json/cc-switch.db路径>] [--dry-run] [--overwrite]

# 内置厂商目录、模型列表与连通性测试(后三者均为只读探测,不改 ai-config.json、不拿写锁)
repomeow-cli ai builtin-providers
repomeow-cli ai models [--provider <providerId>]
repomeow-cli ai test [--provider <providerId>] [--model <modelId>]

# AI 用量(usage-summary/log 只读;usage-clear 写域 ["ai"])
repomeow-cli ai usage-summary
repomeow-cli ai usage-log [--offset 0] [--limit 50] [--task-type report]
repomeow-cli ai usage-clear
```

- **明文保密**：`ai config-get` 输出含 `apiKey` 明文（供导出 round-trip），**切勿粘贴到对话、日志或提交仓库**；导出的临时 JSON 用后即删。
- **`configHash` 与 `--expected-hash` CAS**：`config-get` 在配置字段平铺之外额外返回 `"configHash": "sha256:<64hex>"`（对规范化后的配置递归按 key 字典序排序计算 SHA-256，跨进程稳定）。`ai config-save` 把 `config-get` 的输出直接存回也能正常解析；传 `--expected-hash` 时在 `ai-config.lock` 同一排他锁临界区内比对当前文件规范化 hash（兼容省略 `sha256:` 前缀），不一致报 **`code="ai_config_conflict"`、退出 1**（message 带当前最新 hash），**绝不覆盖**；不传 `--expected-hash` 保持旧版全量覆盖语义。成功返回 `{"saved":true,"configHash":"<新hash>"}`。写域 `["ai"]`（`Exclusive` 快写）。GUI 的 AI 设置也带 `configHash` 保存并在冲突时回读最新配置、提示「配置已被外部修改」。
- **`ai provider-set`**（写域 `["ai"]`，推荐替代全量覆盖改单家厂商）：
  - `--file`/`--content`/`--stdin` 三选一必填互斥；stdin 与 `--file` 均 ≤**64 KiB**，在拿 `cli-write.lock` 前预读并解析 JSON。
  - `id` 取 `--id` 优先，其次 JSON 顶层 `id` 字段（解析后剥离）；缺 id、id 含空白、JSON 非法或 `baseUrl` 为空报 `invalid_arguments` 退出 2；`baseUrl` 缺少版本路径段（如 `/v1`）报 `ai_base_url_version_required`（**退出 1**，不写入）。
  - 在短文件锁内「读最新配置 → 插入/替换该 id → 规范化并原子写」，其余 provider 原样保留。成功返回 `{"saved":true,"id":"...","configHash":"<新hash>"}`。
- **`ai provider-delete`**（写域 `["ai"]`）：在短文件锁内删除；id 不存在报 **`ai_provider_not_found`（退出 1）**、不改文件。引用该厂商的 `defaultModel`/`chat`/`taskModels` 自动归一清理（不留悬空引用）。成功返回 `{"deleted":true,"id","configHash"}`。
- **`ai import-cc-switch`**（写域 `["ai"]`）：
  - `--path` 可指 CC Switch 目录、`config.json` 或 `cc-switch.db` 文件。**只有显式不传 `--path` 时才会读真实 `~/.cc-switch`**（测试/自动化请显式传 `--path`）。找不到源文件返回 `{"found":false,"imported":[],"skipped":[],"overwritten":[],"invalid":[],"dryRun":...}`（退出 0）。
  - 规则：同名已存在 id 默认进 `skipped` 不动；加 `--overwrite` 时同名更新进 `overwritten`；新 id 进 `imported`；`baseUrl` 缺版本段的条目跳过并进 `invalid`（不让单条坏配置毁掉整批）。正式导入在单次 `ai-config.lock` 锁内原子合并非空候选，不动其它 provider；`--dry-run` 只预览分类、配置文件字节完全不变。返回 `{"found":bool,"dryRun":bool,"imported":[...],"skipped":[...],"overwritten":[...],"invalid":[...],"configHash"?}`（仅正式写入且有候选时带 `configHash`）。
- **`ai models` / `ai test` 只读契约**：`write_domains` 均为 `[]`（旧版会声明 `ai` 写域，现已改为纯读），不改 `ai-config.json` 内容与 mtime、不触发 GUI `ai` 域重载。
  - `models --provider <id>`：直接按该 provider 的 `baseUrl`/`apiKey` 调模型列表接口，成功 `{"models":[...]}`；provider 不存在报 `ai_provider_not_found` 退出 1。
  - `test [--provider <id>] [--model <m>]`：`--model` 必须与 `--provider` 同用（单独传 `--model` 报 `invalid_arguments` **退出 2**）。只传 `--provider` 用该厂商默认模型（全局 default 属于它则用它，否则首个模型）；`--model` 指定时直测该厂商下该 model id（未在目录声明也可测）。成功返回 `{"ok":true,"model":"...","provider":"..."}`；连接失败沿用 `ai_auth_failed`/`ai_request_failed` 等退出 1。均需访问对应厂商网络。

## AI 提示词

```powershell
repomeow-cli prompt get
repomeow-cli prompt default
repomeow-cli prompt set [--commit-file commit.md] [--report-file report.md] [--report-weekly-file weekly.md] [--clear]
```

`set` 从文件读入；未指定项保持现状，`--clear` 将未指定项恢复内置默认。写域 `["prompt"]`；GUI 未编辑字段自动更新，编辑中字段保留并提示。

## Git 平台账号

```powershell
repomeow-cli account list
repomeow-cli account add --provider github|gitee|gitlab --label 备注 (--token <令牌> | --token-stdin | --token-file <路径>) [--base-url https://gitlab.example.com]
repomeow-cli account update --id 1 --label 新备注 [--token <新令牌> | --token-stdin | --token-file <路径>] [--base-url ...]
repomeow-cli account remove --id 1

# 远端仓库列表(只读)与 gh/glab CLI 安装/登录状态探测(只读)
repomeow-cli account repos --account <账号id或0> [--owner <owner>] [--limit 100] [--page 1]
repomeow-cli account cli-status [--provider gh|glab]
```

- **token 来源与安全**：
  - 推荐 **`--token-stdin`（≤16 KiB）** 或 **`--token-file`（≤16 KiB UTF-8 普通文件）** 代替 `--token`——`--token` 会留在 shell history 与进程 argv 中。
  - 三种来源两两互斥（clap 强制，冲突退出 **2**）。stdin 与文件均在拿写锁前读取，去一个 BOM 并 trim 首尾空白（含 `\r\n`），结果为空报 `invalid_arguments` 退出 2。
  - `add` 三种来源全不给报 `invalid_arguments` 退出 2；`update` 三种都不传则 `token` 保留原值不变，传了 `--token-stdin` 但输入空则报错而非静默保留。
  - `add`/`update` 会先调平台 API 验证 token（`--base-url` 仅 gitlab 自建实例需要），验证失败不落库；`account list` 只回 token 预览，不回明文。写域 `["account"]`。
- **`account repos`**（写域 `[]`）：`--account` 为 `account list` 的账号 id（`0` 表示 gh CLI 虚拟账号）；`--limit` 默认 100、范围 `1..=1000`，`--page` 默认 1（`>=1`）。复用 GUI 核心后先按 `owner` **大小写不敏感精确过滤**再分页。输出 `{"account":1,"total":N,"page":P,"limit":L,"repos":[{repoId,owner,name,fullName,description,htmlUrl,httpCloneUrl,sshCloneUrl,defaultBranch,isPrivate,updatedAt}]}`（不含 token）。账号不存在报 `account_not_found` 退出 1。
- **`account cli-status`**（写域 `[]`）：绕过且不污染 GUI 状态缓存探测 `gh`/`glab`（各自 10 秒超时保护，状态含 `available`/`not_found`/`logged_out`/`failed`/`timeout`），未选中的 provider 键省略；同时从 `settings.json` 读 `enableGhCli`/`enableGlabCli`（兼容字符串 `"true"` 与布尔）返回 `virtualAccounts:{enableGhCli,enableGlabCli}`。

## 项目文件

```powershell
repomeow-cli file list -p <项目目录> [--dir src/components]
repomeow-cli file search -p <项目目录> -q "mod.rs" [--limit 20]
repomeow-cli file search-text -p <项目目录> -q "TODO" [--include "src/**"] [--exclude "*.lock"] [--case-sensitive] [--whole-word] [--regex]

# 内容源三选一必填互斥;可选乐观锁二选一
repomeow-cli file save -p <项目目录> --path docs/note.md (--content "内容" | --content-file ./draft.md | --stdin) [--expected-content "<原文>" | --expected-file <原文文件>]
```

- **`file save` 内容源**（clap group 必填且互斥，缺/多传报 `invalid_arguments` 退出 **2**）：
  - `--content <文本>`：内联文本（保留 BOM；若字节超 512 KiB 由后端报 `save_content_too_large` **退出 1**）。
  - `--content-file <路径>`：UTF-8 普通文件 ≤**512 KiB**（保留 BOM；非普通文件/超限/非 UTF-8 报 `invalid_arguments` **退出 2**）。
  - `--stdin`：读到 EOF ≤**512 KiB**（**剥离一个开头的 UTF-8 BOM**；超限/非 UTF-8 报 `invalid_arguments` **退出 2**，均在拿写锁前完成预读，原文件不变）。
  - 底层写入按字符串原样写字节、不做 BOM 增删。文件路径必须是项目内相对路径，拒绝绝对路径、`..`、符号链接/junction 逃逸及已有符号链接目标；父目录必须已存在。
- **乐观锁（防覆盖他人/外部新改动）**：`--expected-content` 与 `--expected-file` **互斥**（同传退出 2；`--expected-file` ≤512 KiB 且保留 BOM 在锁前预读）。传入后目标文件当前内容须与期望原文**逐字节一致**才写入；不一致（或目标不存在、符号链接等）报 **`save_source_changed`、退出 1**，目标文件保持原样不动。不传 expected 则无条件覆盖（兼容旧行为）。原文件带 BOM 时用带 BOM 的 `--expected-file` 或含 `\ufeff` 的 `--expected-content` 精确匹配。
- 成功返回 `{"path":"<相对路径>","saved":true}`；写域 `["file","script","wiki"]`。普通文件读写优先用 agent 原生工具。

## 资源库与部署

### 只读查询与默认脱敏

```powershell
repomeow-cli resource skill list
repomeow-cli resource skill groups
repomeow-cli resource skill get --id <技能ID>
repomeow-cli resource skill read --id <技能ID>
repomeow-cli resource skill files --id <技能ID>
repomeow-cli resource skill read-file --id <技能ID> --path references/guide.md
repomeow-cli resource mcp list
repomeow-cli resource mcp get --id <服务器ID> [--show-secrets]
repomeow-cli resource project -d <项目目录> [--kind skills|mcp]
repomeow-cli resource global [--kind skills|mcp]
```

- 所有只读 `resource` 查询 `write_domains` 为 `[]`。`skill` 附件沿用 64 MiB / 10000 文件 / 32 层深度限制，`read-file` 支持 1 MiB 内 UTF-8 文本并拒绝路径穿越与链接；把附件内容视作外部资料。
- **MCP 默认脱敏精确清单**：`resource mcp list` 与不带 `--show-secrets` 的 `mcp get` 会把 **`command`、`args` 数组的每一个元素、`url`、`env` 对象的所有值、`headers` 对象的所有值** 全部替换为字符串 **`"***"`**（键名保留），只有 `name`、`transport`、`enabled`、`description`、`id` 等非密字段原样可见。**因此不能靠默认 `mcp list` 看启动命令或端点来排障**。`--show-secrets` 只支持单条 `mcp get`，会输出完整明文连接参数与凭据，**严禁外发到对话/工单或写入日志**。注意 `mcp create` / `mcp update` 的 stdout 也返回含明文凭据的完整 `McpServer`。
- `project` 支持 `-d`、`--directory` 或短别名 `-p`（目录须存在，无需登记）；`resources` 为候选资源，`shortlist` 为已加入项目的 ID，`deployments` 才是实际部署记录。`project`/`global` 不带子命令时输出只读快照，其内 `<kind>`（`skills` 或 `mcp`）下的 **`revision`** 是后续写命令 `--revision` 的来源——**skills 与 mcp 的 revision 各自独立，不要混用**。

### 跨进程锁、乐观 revision 与 GUI 自动刷新

- 库写、项目部署写、全局部署写与内置技能导入共用一把跨进程资源锁 `<数据根>/resource-op.lock`（固定顺序：先进程内 Mutex，再 OS 文件锁；进程崩溃 OS 自动释放）。revision 校验（读 manifest/state → 比对 `--revision` → 改文件与状态）在**同一个锁内临界区**完成，消除了多进程同时校验通过后互相覆盖的 TOCTOU；本地库写同时写 `skills.json`/`mcp.json`/技能目录原子替换与 git `auto_commit`，锁释放后再做 best-effort 远端同步（网络失败不影响本地已提交结果，写入 `lastSync`）。
- **`resource skill import`（含 `--url` 时）锁外克隆**：Git clone（`--depth 1`、120s 超时、工作区 ≤256 MiB）在跨进程资源锁之外完成，且锁模式为 `ShortTransactionOnly`（不全程持 `cli-write.lock`）；其余 MCP/project/global 快写为 `Exclusive`。
- **revision 冲突错误码与退出码**：revision 过期时按后端业务码报错并**退出 1**（**不是** `invalid_arguments` 退出 2）：项目/全局 assign 冲突为 **`project_ai_conflict`**（detail：`configuration changed in another view; refresh before applying`），全局本地导入过期为 `resource_library_global_import_stale`。遇到冲突先重新读快照取新 `revision` 并检查变更，不要盲目重试。
- **写域与前端同步**（`resource`/`project-ai` 域变更经底座发布 revision，前端组件已订阅 `onCliDataChanged`）：
  - `resource project` 和 `resource global` 的写子命令：`["project-ai","resource"]`；前端项目资源页先重扫 assets 再静默刷新，全局资源页在无进行中操作/覆盖确认弹窗时重读。
  - `resource skill import`、`resource mcp create/update/delete` 及 `cli install-skill`：`["resource"]`；设置页资源库 Skill 列表/分组与 MCP 列表自动重读（弹窗草稿不被覆盖）。GUI 正常约 1 秒加查询耗时完成刷新。
  - 写子命令统一返回 `{applied,failures}` 或各核心结构（见下），注意 `failures` 非空但 `applied > 0` 时是部分成功、进程退出码可能仍为 0，脚本应检查 `failures` 数组。

### 资源库 Skill / MCP 写命令

```powershell
# 技能导入:三种来源三选一必填互斥;--url 是 http/https Git 仓库地址(不是 zip 直链)
repomeow-cli resource skill import (--folder <本地目录> | --archive <本地zip> | --url <git仓库URL>) [--group <分组id或精确名称>]

# MCP 库定义增改删(update 是完整替换而非 patch)
repomeow-cli resource mcp create (--file <McpServerInput.json> | --stdin)
repomeow-cli resource mcp update --id <id> (--file <McpServerInput.json> | --stdin)
repomeow-cli resource mcp delete --id <id>
```

- `skill import`：`--archive` zip ≤100 MiB、解压总量 ≤256 MiB（防 zip-slip/符号链接/解压炸弹）；`--url` 须为 http/https **Git 仓库 URL**。`--group` 接受已有分组 `id` 或精确 `name`，在导入前先校验存在（不存在报 `resource_library_group_not_found` 退出 1，不留下半导入技能）。同名冲突不整体报错，而是放进 `skipped`（`reason:"conflict"` 或 `"invalid"`），返回 `{imported:[...],skipped:[...]}`（部分成功语义）。写域 `["resource"]`。
- `mcp create`：`McpServerInput` camelCase JSON：必填 `name`、`transport`（`stdio|http|sse`），`stdio` 必填非空 `command`，`http`/`sse` 必填非空 `url`；可选 `description,args,env,headers,enabled`。`--file`/`--stdin` ≤1 MiB（锁前预读去 BOM），非法 JSON/字段/空 env/header 键报 `invalid_arguments` 退出 2。id 与时间戳由后端生成；重名报 `resource_library_mcp_name_conflict`（退出 1）。
- `mcp update`：**完整替换**输入（缺省字段按 serde 默认补齐，如 `enabled` 默认 true），不是 patch；不存在报 `resource_library_mcp_not_found`（退出 1）。`mcp delete` 只删资源库定义并写 git 快照（**不卸载已部署到项目的同名配置**），返回 `{"deleted":"<id>"}`。

### 项目部署写(`resource project ...`,写域 `["project-ai","resource"]`)

项目参数 `-d <dir>`（`--directory`，可见别名 `-p`）为父级参数，放在 `project` 后或写子命令后均可；目录须存在但不要求已登记。除不带子命令的快照查询外，以下写子命令都必填 `--revision`（取自 `resource project -d <dir>` 对应 `kind` 快照的 `revision`）与 `--kind skills|mcp`：

| 子命令 | 参数与后端真实语义 | 返回 |
| --- | --- | --- |
| `add` | `--ids <id1,id2>`（逗号分隔、去重、非空）、`--revision`。**只把库资源 ID 加入项目 shortlist 候选列表，不自动部署到任何 Agent**；部署到 Agent 必须用 `assign` | `{"applied":1,"failures":[{"resourceId","code","message"}]}` |
| `assign` | `--id <资源id>`、`--agents claude,codex`（逗号分隔）、`--revision`。**`--agents` 是该资源的完整期望目标 Agent 集合**：未列出的既有部署会被解除（只解除部分用 `remove --agents`）。项目目标如 `claude,cursor,copilot,gemini,codex,opencode,zcode,kimi,dsh,minimax,pi`（MCP 受 target 的 `mcpPath` 支持约束） | `{"applied":N,"failures":[{agentId,code,message}]}` |
| `remove` | `--id`、`--revision`、可选 `--agents`；不传 `--agents` 解除全部部署并移出 shortlist，传了只解除指定 Agent 部署并保留 shortlist | 同 `assign` |
| `claim` | `--source <path>`、可选 `--name`；认领项目内非托管资源为**本地来源**（不进资源库），MCP 必须给 `--name` | `{"resourceId":"local:..."}` |
| `import-local`（别名 `import`） | `--source <path>`、可选 `--name`（kind=mcp 必填）；把项目内非托管资源收入资源库（同名复用库条目）并认领为托管配置 | `{"resourceId":"sk_...","existed":false}` |
| `repair` | `--id`、`--agent <agentId>`、`--action reapply\|detach`、`--revision`；`reapply` 以库来源覆盖本地修改（**丢弃本地改动**），`detach` 仅删托管记录保留项目文件 | `{"ok":true,"resourceId","agentId","action"}` |

示例（导入内置技能 → 读 revision → 加 shortlist → 部署到 claude/codex）：

```bash
repomeow-cli cli install-skill --name repomeow
SKILL_ID=$(repomeow-cli resource skill list | jq -r '.[] | select(.name=="repomeow") | .id')
REV=$(repomeow-cli resource project -d . --kind skills | jq -r '.skills.revision')
repomeow-cli resource project add -d . --kind skills --ids "$SKILL_ID" --revision "$REV"
REV=$(repomeow-cli resource project -d . --kind skills | jq -r '.skills.revision')
repomeow-cli resource project assign -d . --kind skills --id "$SKILL_ID" --agents claude,codex --revision "$REV"
```

### 全局 Agent 部署写(`resource global ...`,写域 `["project-ai","resource"]`)

`--revision` 取自 `resource global --kind <skills|mcp>` 快照中对应 kind 的 `revision`（注意全局 revision 与项目 revision 不同）。全局目标 Agent 与项目 TARGETS 有各自支持范围。

- `resource global assign --agent <agentId> --kind skills|mcp --resource <库资源id> --revision <rev> [--force]`：把单个库资源分配到指定全局 Agent；`--force` 强制以库来源覆盖该 Agent 的本地修改。返回 `GlobalAssignResult` `{applied,failures:[{resourceId,name,path,agentId,code,message}]}`——单项部署失败按后端语义放 `failures`（进程退出码可为 0），但 **revision 过期整次报错退出 1**。
- `resource global remove --agent <agentId> --kind skills|mcp --resource <id> --revision <rev> [--force]`（可见别名 `unassign`）：解除该 Agent 部署/管理（已认领链接仅解除管理并保留原文件）。
- `resource global import --agent <agentId> --kind skills|mcp --resource <localResourceId> --revision <rev>`：对应 GUI 的「把某 Agent 已有的本地非托管资源收入库并认领」，**不是备份恢复**；`--resource` 取 `resource global` 快照中 `local:` 开头的 id。返回 `{"resourceId":"sk_...","existed":false}`。
- **CLI 尚未单独暴露的相邻 GUI 能力**：本地来源直管分配（`project_assign_local`）与删除非托管文件（`project_delete_unmanaged`）已走后端共享锁核心但未单列 clap 子命令；技能正文/元数据/分组 CRUD、市场安装更新、安全扫描、Git 远端配置与备份分叉解决仍保留在 GUI。`cli install-skill`（见下节）可直接导入内置技能。

## 通知渠道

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

- `events` 支持 `git_update`（跟踪更新拉取新提交）、`wiki_update`（Wiki 自动增量更新有页面变化）、`app_update`（应用新版本）、`report`（报告生成/定时报告）。更新事件列表会整体替换原订阅，未知事件导致整次修改失败。`list` 为 `{channels:[...]}`，只读命令写域 `[]`；写命令写域 `["notify"]`。
- **GUI 与 CLI 均不原地改 kind/provider**：`notify update` 没有 `--kind` 参数且写死保留原 kind，同时拒绝改变中继 `provider`；真切换（例如 `serverchan` → 其它 provider，注意 `qq` 下的 `qmsg` ↔ `onebot` 等同理）报 **`notify_channel_invalid`（退出 1）**，message/detail 明确提示「切换中继服务请新建渠道，避免复用旧凭据」。GUI 编辑弹窗中 kind 下拉与 provider 下拉也已禁用，规则一致——**要换类型或换中继服务请新建渠道**。新建时 `kind` 本身选定后不可原地改。
- **provider / targetType 大小写不敏感与归一**：`--option provider=...` 与 `targetType` 在 CLI 比较和落库前统一 `trim().to_ascii_lowercase()`（与后端 `normalize_options` 一致）：`provider=OneBot` 落库为 `onebot`、`targetType=Group` 落库为 `group`。`update` 回写 `provider=ServerChan`（与库中 `serverchan` 仅大小写/空白不同）**不会**被误判为切换而拒绝。
- **options.server 正常回显与凭据脱敏**：`view` 不再把 `options.server` 打码——ntfy、Gotify 的普通服务器地址 `options.server` 在 `get`/`list` 中原样可见（ntfy/Gotify server 会归一去尾部 `/`）。仍**绝不回显** `webhookUrl` 与 `secret` 明文，只给 `webhookUrlSet` / `secretSet` 布尔状态。
- **`--stdin` 凭据输入契约**：只接受含 `webhookUrl` 和/或 `secret` 的 JSON 对象（出现其它未知字段会整次拒绝 `invalid_arguments`），**上限 64 KiB**（超限/非 UTF-8/非法 JSON/空 `secret`/空 `webhookUrl` 均报 `invalid_arguments` **退出 2**，错误输出不夹带凭据原文）。凭据值经 trim 非空校验；不将密钥写进 `--webhook-url`/`--option` 命令行参数以避免进程列表泄露。`--clear-secret` 仅适用于凭据可选的渠道。
- **`notify test` 失败输出已脱敏**：`test` 会向停用渠道实际发送测试消息（只在用户明确要求时运行），成功退出 0。失败退出 1，stderr JSON 形如 `{"code":"notify_send_failed","message":"<干净脱敏 detail>","detail":"<同一脱敏 detail>"}`——不再有旧的 `code=NotifySendFailed message=` 嵌套包裹；`message`、`detail` 以及 `notify log` 的 `detail` 都经 `scrub` 处理，secret、webhook URL 及其末段 ≥4 字符的 token 片段都会被替换为 `***`（甚至服务端把 token 回显在 400 body 里也会被二次 scrub）。

### 项目级通知开关（在 `project` 组，不在 `notify` 组）

项目通知开关默认关闭，用 `project set-notify-git-update` / `project set-notify-wiki-update`（写域 `["project"]`）管理，并用 `project get` 核对 `notify_git_update` / `notify_wiki_update`：

```bash
repomeow-cli project set-notify-git-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-wiki-update -p <项目目录> --enabled true|false
```

- 代码更新通知需项目开启跟踪自动更新（`auto_pull`）、项目 `notify_git_update` 开启且有订阅 `git_update` 的启用渠道。
- Wiki 更新通知需项目 `notify_wiki_update` 开启且有订阅 `wiki_update` 的启用渠道，并且项目参与自动更新——满足以下任一即可：**项目勾选 `wiki_auto_update`** **或全局 `wikiAutoUpdate` 已开启（全局开启时所有项目参与自动更新，项目的 `wiki_auto_update` 勾选会被忽略/置灰）**。仅看项目 `wiki_auto_update=false` 不能断定不会发 Wiki 通知。手动更新与 CLI 更新不推 Wiki 通知，只有后台自动更新改页面才推。

## 全局设置(toolchain 与 jdk 只读查询)

### `settings` 组(白名单全有或全无原子合并)

```powershell
# 读取白名单逻辑值 map(未给 --keys 返回全部 13 项;未知 key 报 invalid_arguments 退出 2)
repomeow-cli settings get [--keys language,aiConcurrency,jdkSettings]

# 原子合并 patch:--patch / --patch-file / --stdin 三选一必填互斥(stdin 与文件 ≤64 KiB 去 BOM,锁前预读)
repomeow-cli settings set --patch '{"language":"en-US","aiConcurrency":3,"wikiAutoUpdate":true}'
repomeow-cli settings set --patch-file <patch.json>
repomeow-cli settings set --stdin
```

- **全有或全无**：先对 patch 里**全部** key 与值做白名单和 schema 校验，任何一个未知 key、凭据/updater 相关 key 或非法值立刻报 `invalid_arguments`（**退出 2**），`settings.json` 字节完全不变（合法字段也不会被部分写入）。校验通过后在独立短锁 `settings.json.lock` 内重读最新文件、浅合并 patch、原子替换写盘，非白名单已有键（如 `customOpenWith`）原样保留。
- **输入/输出逻辑类型与落盘格式差异**：`settings get`/`set` 用自然 JSON 类型（布尔 `true`/`false`、整数 `3`）；因前端历史格式，部分键在 `settings.json` 里落盘为字符串（见下表「落盘格式」列），GUI 读取已兼容两种格式。`settings set` 成功返回更新后的**全部 13 个白名单逻辑值** map。写域 `["settings"]`（`Exclusive`），GUI `settings` store 订阅 `settings` 域 `fileStore.reload()` 自动更新全部设置 ref（约 1 秒内生效，托盘与菜单同样读取该文件）。
- **刻意不放行**：`apiKey`/token 等凭据、`customOpenWith`（防命令模板注入）、`autoCheckUpdate`（updater 开关）及资源排序偏好均不在白名单。

白名单完整 13 个 key：

| key | CLI 逻辑类型 | 校验规则 | settings.json 落盘格式 | 未落盘默认(get 值) |
| --- | --- | --- | --- | --- |
| `language` | string | `zh-CN` \| `en-US` | 同字符串 | `"zh-CN"` |
| `wikiAutoUpdate` | boolean | 原生 JSON bool | `"true"` / `"false"` 字符串 | `false` |
| `aiConcurrency` | integer | `1..=5` 整数（**存在 `settings.json` 而非 `ai-config.json`**） | 字符串 `"1"`..`"5"` | `2` |
| `terminal` | string | `cmd` \| `powershell` \| `gitbash` | 同字符串 | `"cmd"` |
| `macTerminal` | string | `terminal` \| `iterm` \| `warp` \| `ghostty` | 同字符串 | `"terminal"` |
| `worktreeDirTemplate` | string | trim 非空、含 `{branch}`、≤512 字符无 NUL；拒绝 `/`、`\` 或盘符开头及 `..` 路径段 | 字符串 | `".worktrees/{branch}"` |
| `closeAction` | string | `tray` \| `exit` | 同字符串 | `"tray"` |
| `theme` | string | `system` \| `light` \| `dark` | 同字符串 | `"system"` |
| `themeSkin` | string | `default` \| `island` \| `pixel` \| `glassmorphism` | 同字符串 | `"default"` |
| `mdTheme` | string | `default` \| `github` \| `notion` \| `serif` | 同字符串 | `"default"` |
| `uiZoomPercent` | integer | `50..=200` 且步长 10 | 字符串如 `"120"` | `100` |
| `developerMode` | boolean | 原生 JSON bool | `"true"` / `"false"` | `false` |
| `jdkSettings` | object | 见下方 JDK 严格 schema | 原生 JSON 对象 | `{"jdkList":[],"defaultJdkId":"","projectJdkMap":{}}` |

### `toolchain` 组(只读探测,不安装不修改;写域恒 `[]`)

- `repomeow-cli toolchain list [--check-update]`：默认本地快速探测（不联网），返回 `{"tools":[{"id","kind","found","version","path","source","versions","caps",...}],"checkedUpdate":false}`；加 `--check-update` 额外对已安装工具做在线更新检查，附 `updates` 数组与 `checkedUpdate:true`。
- `repomeow-cli toolchain check-update [--tool <id>] [--current <version>] [--refresh]`：不传 `--tool` 检查本机已安装工具；传了先校验是否在支持列表内（未知工具如 `not-a-tool` 报 `invalid_arguments` **退出 2**）。每个工具 25s 超时保护，单个检查失败/超时**不导致整批失败**，对应项写 `state:"check_failed"` 与 `error` 字段。会访问远端发布源（网络相关）。

### `jdk` 组(只读查询/探测,不下载安装;写域恒 `[]`)

- `repomeow-cli jdk list [--detected]`：从 `settings.json` 的 `jdkSettings` 读已配置 JDK 并调本机探测（30s 超时保护，不写系统配置），返回 `{defaultJdkId,projectJdkMap,configured,detected,items}`（每项含 `path`/`version`/`configured`/`source`）。默认 `items` 为配置项与系统探测项的合并去重列表；`--detected` 让 `items` 只列系统探测候选（`configured` 与 `detected` 分组始终完整返回）。
- `repomeow-cli jdk remote [--vendor adoptium|zulu|openjdk]`：`--vendor` 默认 `adoptium`（非法值 clap 拒绝退出 2），60s 超时查询远端发行版本（不下载），成功返回 `{"vendor":"adoptium","releases":[{"major":25,"version":"..."}]}`；网络失败退出 1（`jdk_install_failed` 或超时 `jdk_remote_timeout`）；`openjdk` 官方 RI 仅发布 Win/Linux x64，macOS 上明确报业务错误退出 1。
- **JDK 存储迁移兼容说明**：JDK 列表/默认 JDK/项目映射的权威存储已从 WebView `localStorage` 迁到 `settings.json` 顶层对象键 **`jdkSettings`**（结构 `{jdkList:[{id,name,path}], defaultJdkId:"", projectJdkMap:{"<项目id字符串>":"jdkId"}}`，`projectJdkMap` 的 key 是数据库项目 `id` 的字符串形式而非路径）。GUI `settings` store 首次加载时：若后端已有合法 `jdkSettings` 则**以后端为权威**；否则检测到旧 localStorage 三键（`repomeow:jdk-list`、`repomeow:default-jdk-id`、`repomeow:project-jdk-map`）就规范化后保存到后端 `jdkSettings`，**保存成功才删除旧 localStorage 键**（失败则保留并回退 localStorage 兜底）。所以 CLI `settings set` 写 `jdkSettings` 后，GUI 重读 `settings` 域即可看到最新 JDK 配置。

## `cli` 自举组

```bash
# 把编译进二进制的内置技能(默认全部,当前为 repomeow)幂等导入资源库
repomeow-cli cli install-skill [--name repomeow]

# 只读查询 PATH 状态
repomeow-cli cli path-status

# 添加/移除用户 PATH(Windows 写注册表;Unix 不改 shell rc)
repomeow-cli cli set-path --enabled true|false
```

- **`cli install-skill`**（写域 `["resource"]`）：不传 `--name` 导入全部内置技能（当前编译进二进制的为 `repomeow`）；传未知技能名报 `invalid_arguments` **退出 2**。复用与 GUI「导入到资源库」同一 `upsert_builtin_skills_inner` 核心，**按名称幂等**：首次创建返回 `{"installed":["repomeow"],"updated":[]}`；再次执行重建刷新技能目录与内置附件、保留分组等元数据，返回 `{"installed":[],"updated":["repomeow"]}`，不会产生重复条目（本地 git auto-commit + 锁外 best-effort 同步）。技能文本本身通过 PATH 调用 `repomeow-cli`，不嵌入本机绝对路径。
- **`cli path-status`**（写域 `[]` 纯只读）：返回 `{supported,directory,added,inPath,platform,manualHint}`——前三个与 GUI `cli_get_path_status` 完全一致（`directory` 为 `repomeow-cli` 所在目录，`added` 为系统持久化 PATH 是否包含它），`inPath` 是当前进程环境变量 `PATH` 是否含该目录，`platform` 为操作系统标识，`manualHint` 给手动配置提示。
- **`cli set-path --enabled true|false`**（`--enabled` 必须显式给值，`write_domains` 为 `[]` 因为只改系统 PATH 不改 RepoMeow 数据）：
  - **Windows**：校验启用时同目录 `repomeow-cli.exe` 存在，读写 HKCU `Environment` 的 `Path`（去重、保留 `REG_EXPAND_SZ` 类型）并广播 `WM_SETTINGCHANGE`。
  - **macOS / Linux（Unix）**：与 GUI 完全一致**不修改任何 shell rc 文件**，返回 `supported:false, added:false` 并在 `manualHint` 说明需用户手动把 `directory` 加入 shell PATH；`--enabled false` 在 Unix 同样只返回该手动提示而不删 rc。改完持久化 PATH 后仍需重启终端和 AI 工具才能在新会话生效。
