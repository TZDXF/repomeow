-- App version: 0.2.28
-- Status: in development

-- 项目级「更新通知」开关:与 auto_pull(是否自动拉取)/ wiki_auto_update(是否自动更新)
-- 相互独立,只决定该项目的变化要不要推送通知渠道。
-- 默认 1 = 通知:存量项目保持升级前的行为(有渠道订阅即推送)。
ALTER TABLE projects ADD COLUMN notify_git_update INTEGER NOT NULL DEFAULT 1;
ALTER TABLE projects ADD COLUMN notify_wiki_update INTEGER NOT NULL DEFAULT 1;
