-- App version: 0.2.39
-- Status: in development

-- 阶段 Hook 扩展:新增开关、超时、长驻启动模式、失败策略、参数与动作配置、触发过滤、工作目录作用域与失败通知;
-- 去除旧的 (project_id, stage, kind, target_key) 唯一约束(改由 store 按参数/标签判重,允许同一脚本带不同参数多次引用);
-- 新增 project_hook_runs 运行历史表(hook_id 不设外键,删除单条 Hook 时由 store 同步清理其记录,删除项目按 FK 级联清理)。
CREATE TABLE project_hooks_new (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id         INTEGER NOT NULL,
    stage              TEXT NOT NULL,
    kind               TEXT NOT NULL,
    target_key         TEXT NOT NULL,
    label              TEXT NOT NULL,
    args               TEXT NOT NULL DEFAULT '',
    action_config      TEXT NOT NULL DEFAULT '',
    working_dir        TEXT NOT NULL DEFAULT '',
    enabled            INTEGER NOT NULL DEFAULT 1,
    timeout_secs       INTEGER NOT NULL DEFAULT 600,
    wait_mode          TEXT NOT NULL DEFAULT 'exit',
    on_failure         TEXT NOT NULL DEFAULT 'continue',
    branch_filter      TEXT NOT NULL DEFAULT '',
    path_filter        TEXT NOT NULL DEFAULT '',
    source_filter      TEXT NOT NULL DEFAULT 'all',
    cwd_mode           TEXT NOT NULL DEFAULT 'project',
    notify_on_failure  INTEGER NOT NULL DEFAULT 1,
    sort_order         INTEGER NOT NULL DEFAULT 0,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

INSERT INTO project_hooks_new (
    id, project_id, stage, kind, target_key, label, sort_order, created_at
)
SELECT id, project_id, stage, kind, target_key, label, sort_order, created_at
FROM project_hooks;

DROP TABLE project_hooks;
ALTER TABLE project_hooks_new RENAME TO project_hooks;

CREATE INDEX IF NOT EXISTS idx_project_hooks_project
    ON project_hooks(project_id, stage, sort_order);

CREATE TABLE IF NOT EXISTS project_hook_runs (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id        TEXT NOT NULL,
    hook_id         INTEGER,
    project_id      INTEGER NOT NULL,
    stage           TEXT NOT NULL,
    label           TEXT NOT NULL,
    kind            TEXT NOT NULL,
    status          TEXT NOT NULL,
    trigger_source  TEXT NOT NULL DEFAULT 'manual',
    exit_code       INTEGER,
    session_id      INTEGER,
    error_message   TEXT NOT NULL DEFAULT '',
    output_summary  TEXT NOT NULL DEFAULT '',
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER,
    duration_ms     INTEGER,
    FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_project_hook_runs_project
    ON project_hook_runs(project_id, started_at DESC);
CREATE INDEX IF NOT EXISTS idx_project_hook_runs_batch
    ON project_hook_runs(batch_id);
