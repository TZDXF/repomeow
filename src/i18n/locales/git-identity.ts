/** 仓库 Git 身份管理独立词条;由主 locale 展开到 git.identity。 */
export const gitIdentityZhCN = {
  action: "仓库 Git 身份",
  title: "仓库 Git 身份",
  description: "查看提交实际使用的 name/email 及其配置来源。",
  localOnly:
    "保存和删除仅作用于当前仓库的 .git/config，不会修改全局或系统配置。只保存实际修改的字段。",
  fields: {
    name: "用户名（user.name）",
    email: "邮箱（user.email）",
  },
  placeholders: {
    name: "提交作者名称",
    email: "name{'@'}example.com",
  },
  localOverride: "本地覆盖",
  inherited: "继承配置",
  effectiveSource: "有效值来源",
  notConfigured: "未配置",
  restoreHint: "删除本地覆盖后恢复为：{value}",
  restoreUnset: "删除本地覆盖后，该字段将没有继承值。",
  removeOverride: "删除覆盖",
  saveLocal: "保存到当前仓库",
  saved: "仓库 Git 身份已保存",
  removed: {
    name: "已删除本地用户名覆盖，恢复继承配置",
    email: "已删除本地邮箱覆盖，恢复继承配置",
  },
  loadFailed: "读取仓库 Git 身份失败",
  scopes: {
    system: "系统配置",
    global: "全局配置",
    local: "仓库本地配置",
    worktree: "工作区配置",
    command: "命令行配置",
  },
};

export const gitIdentityEnUS = {
  action: "Repository Git identity",
  title: "Repository Git identity",
  description: "Inspect the name/email used for commits and where each value comes from.",
  localOnly:
    "Saving and removal only affect this repository's .git/config, never global or system configuration. Only changed fields are saved.",
  fields: {
    name: "Name (user.name)",
    email: "Email (user.email)",
  },
  placeholders: {
    name: "Commit author name",
    email: "name{'@'}example.com",
  },
  localOverride: "Local override",
  inherited: "Inherited",
  effectiveSource: "Effective value source",
  notConfigured: "Not configured",
  restoreHint: "Removing the local override restores: {value}",
  restoreUnset: "No inherited value will remain after removing this local override.",
  removeOverride: "Remove override",
  saveLocal: "Save to this repository",
  saved: "Repository Git identity saved",
  removed: {
    name: "Local name override removed; inherited configuration restored",
    email: "Local email override removed; inherited configuration restored",
  },
  loadFailed: "Failed to load repository Git identity",
  scopes: {
    system: "System configuration",
    global: "Global configuration",
    local: "Repository-local configuration",
    worktree: "Worktree configuration",
    command: "Command-line configuration",
  },
};
