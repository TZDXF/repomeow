---
name: repomeow
description: 用 RepoMeow CLI 管理 RepoMeow 的本地开发项目:项目登记/归档、Wiki 生成/更新/查询与配置、标签/自定义命令/常用标记/隐藏项、日报周报与调度、Skill 与 MCP 资源库检索、部署状态查询、AI 配置/提示词/用量、Git 平台账号、项目文件搜索与写入、桌面终端 Tab 启停、项目阶段 Hook 查询/配置/触发、跨会话共享的项目服务(长驻 dev server / watch / 后端)。当任务涉及 RepoMeow 登记项目的管理或自动化操作时使用。
---

# RepoMeow CLI

通过 PATH 直接调用 `repomeow-cli`,无需指定可执行文件路径。首参数传入子命令即进入 CLI 模式;普通命令不打开窗口,`terminal` 命令与 `hook run` 会启动或唤醒桌面应用,`service` 由独立隐藏 runner 以 PTY 无头运行、可在桌面终端面板直接交互与查看。

约定:命令成功结果以 JSON 写 stdout(`--help` / `--version` 为纯文本);失败以含 code/message/detail 字段的 JSON 写 stderr 且退出码非 0。`repomeow-cli <分组> --help` 可查看各命令参数。

## 环境准备

使用前需将包含 `repomeow-cli` 可执行文件的目录加入 PATH。Windows 可在「设置 → CLI」点击「添加到用户 PATH」,然后重启终端和 AI 工具;macOS / Linux 按实际安装位置手动配置 PATH。若提示找不到 `repomeow-cli`,请先完成上述配置,不要将本机绝对路径写入技能。

## 命令分组

| 分组 | 用途 | 参考 |
| --- | --- | --- |
| `wiki` / `project` | Wiki 生成/更新/查询与配置;项目登记管理(增删改查/归档/收藏/开关)、文件按行读取 | [references/project.md](references/project.md) |
| `workspace` | 工作空间列表、创建/覆盖名称与成员、删除(不删项目)及项目访问统计 | [references/project.md](references/project.md#工作空间与访问统计) |
| `report` | 生成日报/周报、导入与修改报告正文、报告历史与报告调度;另含 Git 后台检查的系统调度 | [references/report.md](references/report.md) |
| `tag` / `script` / `pin` / `hidden` | 标签、自定义命令、常用卡片标记/编辑/排序/重置、条目隐藏 | [references/manage.md](references/manage.md) |
| `notify` | 通知渠道、事件订阅、测试投递、日志与项目通知开关 | [references/settings.md](references/settings.md#通知渠道) |
| `hook` | 项目阶段 Hook 阶段与配置查询、新增（仅创建不支持 `--id` 更新，改配置需删除后重建）、启停、删除、触发执行与运行历史 | [references/manage.md](references/manage.md#项目阶段-hook) |
| `resource` | 查询资源库 Skill、分组和附件、MCP 配置、项目及全局部署 | [references/settings.md](references/settings.md#资源库与部署) |
| `ai` / `prompt` / `account` / `file` | AI 配置/模型/连接测试/用量、提示词、Git 平台账号、项目文件搜索与写入 | [references/settings.md](references/settings.md) |
| `terminal` | 桌面终端 Tab 列表、输出、输入、创建、启动、停止与重启 | [references/manage.md](references/manage.md) |
| `service` | 跨会话共享的长驻服务(dev server/watch/本地后端):幂等启动、日志、历史、重启/停止/删除 | [references/manage.md](references/manage.md) |

## 通用注意

- 需要登记状态的 `project`/`tag`/`script`/`hook`/`pin`/`hidden`/`report` 项目级操作要求项目已登记且未归档,否则返回 `project_not_found`(`project get/archive/unarchive/delete` 可操作已归档项目)。`project read-file`、Wiki 与 `file` 直接按路径操作,不要求登记;`terminal create`、终端/服务的 `-p` 过滤与 `service up` 要求已登记且未归档。
- 数据目录默认 `~/.repomeow`,可用环境变量 `REPOMEOW_DATA_DIR` 覆盖。
- GUI 与 CLI 使用相同数据目录时，写入完成后 GUI 自动刷新相关视图，通常在 1 秒内加查询耗时；调度器同步唤醒，无需重启。两端均支持 `REPOMEOW_DATA_DIR` 隔离数据。
- 桌面、CLI 和 Agent 共用同一套 Runner 和 ID。先 `service list -p <项目目录>`，按工作目录、命令和状态确认目标，再 `service logs --id <id>` 或 `service input`。优先复用，只有确需重新执行时才 `restart`。
- **需要完整日志时使用 Shell 原生重定向**：默认仅保留本轮最近 2 MiB 输出，重启清空，结束后不可依赖长期回放。启动前把 `> build.log 2>&1`（覆盖）或 `>> build.log 2>&1`（追加）写在 `service up --command` 的命令字符串内，而不是加在 CLI 外层。要同时查看终端输出可用 `tee` / `Tee-Object`，注意保持原命令退出码。先确认路径可写且不会覆盖用户文件，不保存密钥，勿提交日志。已淘汰的输出无法恢复，不要擅自重启运行中的命令来补录。详见 [示例](references/manage.md#保存命令输出)。
- 删除、清空、全量覆盖配置/调度、整本 Wiki 重生成、文件覆盖及终端输入/启停、服务重启/停止/删除仅在用户明确要求的范围内执行;`hook run` 默认等待全部结束并在任一 Hook 失败时退出码为 1,桌面未运行会自动拉起桌面 GUI,无头环境可用 `--no-wait` 仅触发。报告生成前确认日期与作者口径,避免错误消耗 AI 额度。
- AI 配置和账号 token 属于敏感信息,不要写入日志、临时技能或仓库;注意 `--token` 可能进入 shell 历史。普通文件读写优先使用 agent 原生工具,只有需要 RepoMeow 的文件过滤或项目目录约束时才使用 `file`。
