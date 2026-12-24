-- App version: 0.2.41
-- Status: in development

-- 定时报告支持按工作空间动态包含项目；"ungrouped" 表示不属于任何工作空间的项目。
ALTER TABLE report_schedules ADD COLUMN workspace_ids TEXT NOT NULL DEFAULT '[]';
