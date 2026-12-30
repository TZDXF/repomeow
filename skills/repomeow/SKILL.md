---
name: repomeow
description: 用 RepoMeow CLI 管理 RepoMeow 的本地开发项目:项目登记/归档与工作空间(workspace)、Wiki 生成/更新/单页重生成/查询与配置、标签/自定义命令/常用标记/隐藏项、日报周报与调度、通知(notify 渠道/事件订阅/测试投递)、项目阶段 Hook 查询/配置/触发(含 --headless 无头执行)、Skill 与 MCP 资源库查询及部署/导入写闭环(resource)、无头项目 AI 问答(chat)、全局设置白名单与 JDK/工具链只读查询(settings/jdk/toolchain)、CLI 自举与 PATH 状态(cli)、AI 配置/提示词/用量、Git 平台账号、项目文件搜索与写入、桌面终端 Tab 与跨会话共享项目服务(service)。当任务涉及 RepoMeow 登记项目的管理或自动化操作时使用。
---

# RepoMeow CLI

通过 PATH 直接调用 `repomeow-cli`,无需指定可执行文件路径。首参数传入子命令即进入 CLI 模式,执行完退出。

**桌面进程与窗口规则**:
- 普通命令不打开窗口。只有 **`terminal` 组** 与 **不带 `--headless` 的 `hook run`** 会通过 IPC 启动或唤醒桌面应用(`hook run --no-wait` 不带 `--headless` 也会拉起 GUI)。
- **`hook run --headless`、`report generate`(默认本地无头执行报告 Hook)、`wiki update`(默认在页面更新时本地无头执行 `wiki_update` Hook,`--no-hooks` 跳过)以及 `report schedule-run` 都不会为执行 Hook 或生成拉起桌面 GUI**。Hook 无头执行在 CLI 进程内跑完并落库;若桌面已在运行,部分写命令(如 `report history-update`、`report schedule-run`)会通过非拉起桥接补发桌面刷新事件,桌面不在则跳过。
`report history-create` 写入报告后默认会向启用且订阅 `report` 事件的通知渠道推送一次报告通知(可用 `--no-notify` 静默导入),`report history-update` 默认不推送、需显式 `--notify` 才重推;通知投递失败不影响报告落库与退出码(返回 JSON 的 `notify.sent/failed` 计数如实反映结果),批量写入前请确认是否需要加 `--no-notify`。
- `service` 由独立隐藏 runner 以 PTY 无头运行,不依赖桌面窗口,可在桌面终端面板直接交互与查看。

约定:命令成功结果以 JSON 写 stdout(`--help` / `--version` 为纯文本);失败以含 `code`/`message`/`detail` 字段的 JSON 写 stderr 且 stdout 为空。`repomeow-cli --help` 与 `repomeow-cli <分组> --help` 可查看最终真实命令树与参数。

## 环境准备

使用前需将包含 `repomeow-cli` 可执行文件的目录加入 PATH。Windows 可在「设置 → CLI」点击「添加到用户 PATH」,然后重启终端和 AI 工具;macOS / Linux 按实际安装位置手动配置 PATH。若提示找不到 `repomeow-cli`,请先完成上述配置,不要将本机绝对路径写入技能。也可用 `repomeow-cli cli path-status` 查看 PATH 状态、`cli install-skill` 把内置技能导入资源库。

## 命令分组(共 22 个顶层组)

| 分组 | 用途 | 参考 |
| --- | --- | --- |
| `wiki` | Wiki 目录/大纲/分页正文查询、整本生成/增量更新/单页重生成(`regenerate-page`)、局部配置修改(`config-set`)与删除 | [references/project.md](references/project.md#wiki-查询与管理) |
| `project` | 项目登记管理(增删改查/归档/收藏/自动更新开关、**项目级通知开关 `set-notify-git-update` / `set-notify-wiki-update`**)、按行读文件、报告历史(`reports`)、命令速查、访问统计(`visits`)、项目资产扫描(`assets`) | [references/project.md](references/project.md) |
| `workspace` | 首页工作空间列表、整组覆盖创建/更新名称与成员、删除(不删项目;访问统计 `visits` 见 `project` 组) | [references/project.md](references/project.md#工作空间与访问统计) |
| `report` | 生成日报/周报(默认完整正文+无头 Hook,可 `--preview`/`--dry-run`/`--no-hooks`)、报告历史导入/修改/分页检索/作者/导出、单项调度增删与立即执行(`schedule-set/delete/run`)及 Git 后台检查系统调度 | [references/report.md](references/report.md) |
| `tag` / `script` / `pin` / `hidden` | 标签、自定义命令、常用卡片标记/编辑/排序/重置、条目隐藏 | [references/manage.md](references/manage.md) |
| `notify` | 通知渠道 CRUD、事件订阅、测试投递与投递日志(**项目级通知开关在 `project set-notify-*` 组,不在 `notify`**) | [references/settings.md](references/settings.md#通知渠道) |
| `hook` | 项目阶段 Hook 阶段/配置/运行记录查询、新增(`save`)、局部修改(`update`)、排序(`reorder`)、启停、删除、清理记录(`clear-runs`)与触发(`run`,支持 `--headless`) | [references/manage.md](references/manage.md#项目阶段-hook) |
| `resource` | Skill/分组/附件与 MCP 查询(默认脱敏)、技能导入(`skill import`)、MCP 增改删、项目与全局部署/认领/入库/修复写闭环(带跨进程锁与 `revision` 校验) | [references/settings.md](references/settings.md#资源库与部署) |
| `ai` | AI 配置查询(`configHash`)/CAS 保存/单厂商增删(`provider-set/delete`)/CC Switch 导入(`import-cc-switch`)、模型与连通性只读探测、用量 | [references/settings.md](references/settings.md#ai-接入配置与诊断) |
| `prompt` | AI 提示词读取与设置 | [references/settings.md](references/settings.md#ai-提示词) |
| `account` | Git 平台账号管理(支持 `--token-stdin`/`--token-file`)、远端仓库列表(`repos`)与 gh/glab CLI 登录状态(`cli-status`) | [references/settings.md](references/settings.md#git-平台账号) |
| `file` | 项目文件浏览/搜索/写入(`save` 支持 `--stdin` 与 `--expected-*` 乐观锁) | [references/settings.md](references/settings.md#项目文件) |
| `chat` | 无头项目 AI 问答:`send` 多轮/指定模型/思考档位/`--jsonl`/工具审批门禁,会话列表/详情/删除(与桌面 ChatDock 同库互通) | [references/project.md](references/project.md#项目-ai-问答chat) |
| `terminal` | 桌面终端 Tab 列表、输出、输入、创建(`npm`/`custom`/`shell`)、启动、停止与重启;**走桌面视图/IPC,会启动或唤醒桌面**,与 `service` 操作同一批共享会话 | [references/manage.md](references/manage.md#桌面终端-tab) |
| `service` | 共享 PTY 会话的长驻服务管理:`up`、状态、增量日志(`logs`)、输入、重命名/调尺寸(`rename/resize`)、重启/停止/删除;**本地无头直连共享 Runner,不启动桌面**,与 `terminal` 同一批会话、kind 限制已统一 | [references/manage.md](references/manage.md#项目服务跨会话共享的长驻命令) |
| `settings` | 全局应用设置白名单读取(`get`)与全有或全无原子合并更新(`set`,不含凭据) | [references/settings.md](references/settings.md#全局设置toolchain-与-jdk只读查询) |
| `toolchain` | 开发工具链只读本地探测(`list`)与远端版本更新检查(`check-update`),不安装不修改 | [references/settings.md](references/settings.md#全局设置toolchain-与-jdk只读查询) |
| `jdk` | 后端 `settings.json` 的 `jdkSettings` 与本机探测 JDK 查询(`list`)及远端发行版本只读查询(`remote`),不下载安装 | [references/settings.md](references/settings.md#全局设置toolchain-与-jdk只读查询) |
| `cli` | CLI 自举:内置技能导入资源库(`install-skill`)、PATH 状态查询(`path-status`)与设置用户 PATH(`set-path`) | [references/settings.md](references/settings.md#cli-自举组) |

## 通用注意(安全与契约)

- **退出码与流**:成功退出 0;`code == "invalid_arguments"`(clap 参数缺失/互斥/非法枚举、运行时参数与 stdin 校验失败)恒退出 **2**;其余业务/运行时错误退出 **1**。失败时 stdout 为空、stderr 为 `{"code","message","detail"}` JSON(例外:部分 scheduler 错误会在 stderr 前部带 `[scheduler]` 日志行,最后一行是错误 JSON;`hook run` 失败时汇总 JSON 在 `detail` 字符串中;`chat send --jsonl` 中途失败时 stdout 只保留已发出的合法 NDJSON 事件行,不输出伪造的 `done`)。
- **stdout 形态**:`report generate` 默认返回**完整正文**(`resultTruncated:false`),只有 `--preview` / `--preview-max-bytes` 才截断;`chat send` 默认输出单个最终 JSON,加 `--jsonl` 才是逐行 NDJSON 事件流(首行 `session_start`、末行 `done`)。
- **stdin 契约**:默认不读 stdin(可放心关闭或置空);只有显式 `--stdin` 才读到 EOF 并设字节上限(notify 凭据与 `schedule-set` 64 KiB、`ai provider-set` 64 KiB、`settings set` 64 KiB、`account --token-stdin` 16 KiB、`file save --stdin` 512 KiB、`chat send --stdin` 1 MiB、`resource mcp` 1 MiB、`report` 正文与导出源 8 MiB)。所有锁前预读的 stdin/文件输入超限或非 UTF-8 均报 `invalid_arguments` 退出 2,不拿写锁。
- **凭据保护**:账号 token 优先 `--token-stdin` 或 `--token-file`(16 KiB),避免 `--token` 进 shell 历史/进程 argv。`ai config-get` 含明文 `apiKey` 勿外发;`notify` 的 `--stdin` 只接受 `webhookUrl`/`secret` 两键(多余键拒绝),上限 64 KiB,`list`/`get` 不回 `webhookUrl`/`secret` 明文,`options.server`(ntfy/Gotify 普通服务器 URL)正常回显,`notify test` 失败输出已脱敏。
- **脱敏清单**:`resource mcp list` 与 `mcp get`(未加 `--show-secrets`)把 **`command`、所有 `args` 元素、`url` 以及 `env` 和 `headers` 的全部值** 都替换为 `"***"`(名称/transport/enabled/description 保留明文),不能靠默认 list 看启动命令或端点;`--show-secrets` 以及 `mcp create`/`mcp update` 的返回会输出明文连接参数与凭据,严禁外发或写入日志/对话。
- **AI 工具审批与数据安全**:`chat send` 默认只放行项目根内沙箱只读工具(`read`/`read_project_file`/`grep`/`find`/`ls`),副作用工具 `bash`/`write`/`edit` 默认拦截、不执行且返回 `status="approval_required"`、`finishReason="tool_approval_required"` 与 `pendingToolCalls`(退出码 0);确需执行须用户明确同意后加 `--auto-approve` 或 `--allow-tools`。
- **整组覆盖与危险操作**:`workspace set` 是**整组成员覆盖**(漏传 `-p` 会清空成员),改成员前先 `workspace list` 合并;`report schedules-save` 是**全量覆盖**调度(改一条用 `report schedule-set`);`resource project add` 后端语义只是**加入 shortlist 候选列表,不自动部署到 Agent**(部署用 `resource project assign`);`resource skill import --url` 接收的是 **http/https Git 仓库地址**(不是 zip 直链)。删除、清空、全量覆盖配置/调度、整本 Wiki 重生成、文件覆盖及终端/服务写操作仅在用户明确要求的范围内执行。
- **设置与 PATH**:`settings set` 只接受白名单 key(见 settings.md 表),任一 key 或值非法则**全有或全无、文件不变**;`aiConcurrency` 范围 1–5,存在 `settings.json` 而非 `ai-config.json`。Unix 下 `cli set-path` 与 GUI 一致**不修改任何 shell rc**(返回 `supported:false` 与 `manualHint` 提示手动加 PATH),Windows 才写用户注册表 `Path` 并广播。
- **Wiki 语言与回退防烧额度**:`wiki generate` 默认语言 `zh-CN`,而 `wiki update` / `wiki regenerate-page` 未传 `--language` 时跟随应用 `settings.json` 的 `language`(再回退 `zh-CN`)。`wiki update` **CLI 默认增量失败直接报错退出 1,不会自动整本重生成**(GUI 手动 update 失败默认自动整本 `generate`);只有显式加 `--fallback-regenerate` 才会在失败后整本重生成并覆盖页面、额外消耗额度。原生 `git pull`/`commit`/`push` 等外部命令不会触发 RepoMeow 阶段 Hook。
- **无头长任务推荐入口**:长驻 dev server/watch 优先 `service up`;流式观察 AI 问答优先 `chat send --jsonl`;触发 Hook 优先 `hook run --headless`(不要为 CI/无头加 `--no-wait`,它与 `--headless` 互斥);Wiki 增量更新与报告生成默认即本地无头跑 Hook 且走 `ShortTransactionOnly` 短事务锁(不占全程全局 `cli-write.lock`)。`report`/`wiki` 的 AI 生成仍消耗用户 AI 额度,先确认日期、作者与项目范围。
- **登记状态要求**:需要登记状态的 `project`/`tag`/`script`/`hook`/`pin`/`hidden`/`report` 项目级操作要求项目已登记且未归档,否则返回 `project_not_found`(`project get/archive/unarchive/delete` 可操作已归档项目)。`project read-file`、`project assets`、Wiki 与 `file` 直接按路径操作,不要求登记;`chat send` 也不要求登记;`terminal create`、终端/服务的 `-p` 过滤与 `service up` 要求已登记且未归档。数据目录默认 `~/.repomeow`,可用 `REPOMEOW_DATA_DIR` 覆盖;两端同数据目录时 GUI 订阅写域通常在约 1 秒内自动刷新。
- **共享会话规则**:桌面、CLI 和 Agent 共用同一套 Runner、会话 ID 与注册表。`terminal input/start/restart` 与 `service input/restart` 已统一放开 kind 限制(不再是 npm/custom 专属,也不是安全边界),对未运行/非 PTY 会话输入两者都报 `service_not_interactive` 退出 1。先 `service list -p <项目目录>` 按工作目录、命令和状态确认目标再输入,优先复用而非重启。每代只保留最近 2 MiB 内存输出,需完整日志用 [Shell 原生重定向](references/manage.md#保存命令输出)。
