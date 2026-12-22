-- App version: 0.2.39
-- Status: in development

-- 项目阶段 Hook 配置:在指定阶段(代码更新 / Wiki 更新)执行项目内已有命令。
-- stage: code_update / wiki_update
-- kind:  packageScript(target_key = "<dir>\n<name>") / customCommand(target_key = 自定义命令 id)
-- label 仅为展示快照;实际命令在触发时按 target_key 解析当前命令,避免命令被编辑或删除后仍执行旧文本。
CREATE TABLE IF NOT EXISTS project_hooks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id  INTEGER NOT NULL,
    stage       TEXT NOT NULL,
    kind        TEXT NOT NULL,
    target_key  TEXT NOT NULL,
    label       TEXT NOT NULL,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
    UNIQUE (project_id, stage, kind, target_key)
);
CREATE INDEX IF NOT EXISTS idx_project_hooks_project ON project_hooks(project_id, stage, sort_order);
