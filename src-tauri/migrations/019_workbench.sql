-- App version: 0.2.34
-- Status: in development
-- 首页工作空间与主动访问统计跨 GUI / CLI 共享；纯展示筛选仍留在 WebView 本地。
CREATE TABLE IF NOT EXISTS workbench_workspaces (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0
);

-- project_id 同时是主键，保证一个项目最多属于一个工作空间。
CREATE TABLE IF NOT EXISTS workbench_workspace_projects (
    project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    workspace_id TEXT NOT NULL REFERENCES workbench_workspaces(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_workbench_workspace_projects_workspace
    ON workbench_workspace_projects(workspace_id);

CREATE TABLE IF NOT EXISTS workbench_project_visits (
    project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    last_visited_at INTEGER NOT NULL,
    visit_count INTEGER NOT NULL CHECK (visit_count >= 0)
);
