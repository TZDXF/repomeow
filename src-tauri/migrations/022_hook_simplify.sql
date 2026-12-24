-- App version: 0.2.41
-- Status: in development

-- 精简阶段 Hook：只保留命令库目标、基础启停与排序；
-- 移除超时/长驻等待/失败策略、触发过滤、工作目录模式与外部通知开关。
-- 运行时固定失败即停止剩余项，并发送操作系统桌面通知。
CREATE TABLE project_hooks_new (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id      INTEGER NOT NULL,
    stage           TEXT NOT NULL,
    kind            TEXT NOT NULL,
    target_key      TEXT NOT NULL,
    label           TEXT NOT NULL,
    args            TEXT NOT NULL DEFAULT '',
    action_config   TEXT NOT NULL DEFAULT '',
    working_dir     TEXT NOT NULL DEFAULT '',
    enabled         INTEGER NOT NULL DEFAULT 1,
    sort_order      INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

INSERT INTO project_hooks_new (
    id, project_id, stage, kind, target_key, label,
    args, action_config, working_dir, enabled, sort_order, created_at, updated_at
)
SELECT
    id, project_id, stage, kind, target_key, label,
    args, action_config, working_dir, enabled, sort_order, created_at, updated_at
FROM project_hooks;

DROP TABLE project_hooks;
ALTER TABLE project_hooks_new RENAME TO project_hooks;

CREATE INDEX IF NOT EXISTS idx_project_hooks_project
    ON project_hooks(project_id, stage, sort_order);

