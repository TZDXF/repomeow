# 报告生成、历史与调度

通过 PATH 直接调用 `repomeow-cli`。

## 生成报告

```powershell
# 生成今日日报(单个项目)
repomeow-cli report generate -p <项目目录> --period-type daily

# 生成最近 7 天周报(多个项目,逗号分隔)
repomeow-cli report generate -p <项目目录1>,<项目目录2> --period-type weekly

# 指定时间范围/作者/语言
repomeow-cli report generate -p <项目目录> --period-type daily --date-from 2026-09-01 --date-to 2026-09-15 --author-mode me --language zh-CN

# 指定作者(可多位、可同名不同邮箱),按作者各出一份报告
repomeow-cli report generate -p <项目目录> --period-type daily --author-mode custom \
  --author "Alice <alice@corp.com>" --author "Bob <bob@example.com>" --split-by-author

# 指定作者但合并成一份汇总报告
repomeow-cli report generate -p <项目目录> --period-type daily --author-mode custom \
  --author "Alice <alice@corp.com>" --author "Bob <bob@example.com>"
```

参数:

- `--period-type`:`daily`(日报,缺省范围=今天)/ `weekly`(周报,缺省范围=最近 7 天)。
- `--author-mode`:`all` 全部提交(默认)/ `me` 仅当前 git 用户 / `custom` 指定作者(配合 `--author`,至少一位)。
- `--author`:指定作者,可重复;`姓名 <邮箱>` / `邮箱` / `姓名`。email 非空时按 email 精确匹配(同名不同邮箱是两位作者);只有姓名时按姓名匹配。
- `--split-by-author`:按作者分别生成,每位作者一份报告(仅 `custom` 生效;关掉即一份覆盖所选作者并集的汇总报告)。输出新增 `reports` 数组,每份含自己的 `historyId` 与 `author`。
- `--language`:`zh-CN`(默认)/ `en-US`。

## 报告历史

`history-create` 将外部 Markdown 写入报告历史，返回 `historyId` 和 `rangeLabel`。项目须已登记且未归档，日报默认今天，周报默认截至今天的最近 7 天。每次新增一条，不调用 AI，不采集 Git 提交。`history-update` 按 ID 整体替换正文，保留原有项目、日期、作者和提交记录，返回 `historyId` 和 `updated`。

正文必须非空，`--content`、`--file`、`--stdin` 三选一。文件和标准输入使用 UTF-8。长文本或敏感内容建议用管道，避免出现在命令行参数中。Windows PowerShell 5.1 通过管道传中文前可设置 `$OutputEncoding = [System.Text.UTF8Encoding]::new($false)`。

```powershell
# 直接传正文
repomeow-cli report history-create -p . --period-type daily --content "完成登录测试"

# 将外部工具输出的 Markdown 通过管道传入
$markdown | repomeow-cli report history-create -p . --period-type weekly --stdin

# 按返回的 historyId 更新正文
repomeow-cli report history-update --id 123 --file revised.md

# 列表(-p 可省略;更多用 project reports)
repomeow-cli project reports [-p <项目目录>] [--limit 10]

# 单条详情(含 Markdown 正文与提交记录)
repomeow-cli report history-get --id <报告id>

# 删除(级联删除关联提交记录)
repomeow-cli report history-delete --id <报告id>
```

## 报告调度

```powershell
# 列出全部定时报告调度
repomeow-cli report schedules

# 全量覆盖:先 schedules 导出编辑,再写回(JSON 数组);仅在明确要求覆盖时执行
# 数组元素支持 projectIds(固定项目)、tagIds(动态标签)、workspaceIds(动态工作空间,ungrouped 表示未分组);执行时三者取并集
repomeow-cli report schedules-save --file <调度.json>
```

## 系统调度(Git 后台检查,非报告调度)

```powershell
repomeow-cli report system-schedules
repomeow-cli report system-schedule-save --enabled true --interval-minutes 10
```

这两个命令管理 `git_update` 后台检查,不影响报告生成。`--interval-minutes` 范围 1-1440。使用同一数据目录的桌面应用会自动刷新调度并唤醒调度循环，无需重启。

## 注意

- 项目必须已在 RepoMeow 登记且未归档,否则返回 `project_not_found`。
- 生成是同步等待的(通常十几秒到一分钟),会消耗用户在 RepoMeow 配置的 AI 额度;请确保 RepoMeow 已配置可用的 AI 接入。
- 范围内无提交时不生成(`generated=false`)。成功后报告写入报告历史。
