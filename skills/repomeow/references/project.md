# 项目管理与 Wiki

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
repomeow-cli project set-notify-git-update -p <项目目录> --enabled true|false
repomeow-cli project set-notify-wiki-update -p <项目目录> --enabled true|false
```

## 工作空间与访问统计

```powershell
# 工作空间列表 / 创建或覆盖成员 / 删除（不影响项目登记）
repomeow-cli workspace list
repomeow-cli workspace set [--id <工作空间id>] --name <名称> [-p <项目目录>]...
repomeow-cli workspace delete --id <工作空间id>

# 最近主动打开时间 at（Unix 毫秒）与累计次数 count
repomeow-cli project visits
```

`workspace set` 不传 `--id` 时创建；项目最多属于一个工作空间，重复 `-p` 会去重，不传 `-p` 表示空成员。GUI 与 CLI 共用数据库，修改后首页自动刷新。

## Wiki 查询与管理

```powershell
# Wiki 目录与 meta.json 元数据
repomeow-cli wiki dir -p <项目目录>

# Wiki 大纲:每页 id/标题/简介/分区/来源文件,stale=true 表示落后于最新代码
repomeow-cli wiki pages -p <项目目录>

# 读某页正文(id 来自 pages;超长截断,truncated 标记)
repomeow-cli wiki read -p <项目目录> --page-id <页面id>

# 整本生成/重生成(覆盖现有页面)与增量更新;均同步等待完成并消耗 AI 额度
repomeow-cli wiki generate -p <项目目录> [--language zh-CN|en-US] [--concurrency 2]
repomeow-cli wiki update -p <项目目录> [--language zh-CN|en-US]

# 生成配置查询/覆盖式写入(字段不传即跟随应用默认)
repomeow-cli wiki config-get -p <项目目录>
repomeow-cli wiki config-set -p <项目目录> [--model providerId/modelId] [--thinking high] [--concurrency 4]

# 删除已生成的 Wiki(整个目录;不影响项目登记)
repomeow-cli wiki delete -p <项目目录>
```

未生成 Wiki 时查询类命令返回 `wiki_not_generated` 错误。建议流程:先 `pages` 拿大纲,再按需 `read` 具体页面。`generate` 会覆盖现有 Wiki 页面;只需同步代码变更时优先用 `update`。两者均同步等待完成,输出新增/更新页面 id 清单。`wiki update` 成功且实际更新了页面时会经桌面 IPC 触发 `wiki_update` 阶段 Hook(触发失败只写 stderr `[hook]` 日志,不影响更新结果;`trigger_source` 按 `manual` 处理)。

## 项目文件

```powershell
repomeow-cli project read-file -p <项目目录> --path src/lib/ai.ts [--offset-line 1] [--max-lines 400]
```

返回带 1-based 行号前缀的内容;`hasMore=true` 时用 `--offset-line <endLine+1>` 续读。`--path` 必须是项目内相对路径(`/` 分隔),拒绝越界与符号链接逃逸;二进制文件返回 `binary_file` 错误。读取基于前 512KB 预览,`previewTruncated=true` 时不能继续读取预览范围之外的行,`totalLines` 也仅统计预览内容。普通文件读取优先使用 agent 原生工具,需要带行号预览或 RepoMeow 路径约束时再使用此命令。

## 报告历史与自定义命令(只读速查)

```powershell
# 报告历史(-p 可省略,省略时列出全部项目)
repomeow-cli project reports [-p <项目目录>] [--limit 10]

# 项目登记的自定义命令(script list 的兼容速查入口,新脚本优先用 script list)
repomeow-cli project commands -p <项目目录>
```

需要登记状态的项目命令在未登记或已归档时返回 `project_not_found` 错误(`project get`/`archive`/`unarchive`/`delete` 对已归档项目仍可操作)。`project read-file` 与 Wiki 命令直接按路径操作,不要求项目已登记。`project delete` 仅删除登记及关联数据;`wiki delete` 和整本 `wiki generate` 会删除或覆盖已有内容,仅在用户明确要求时执行。
