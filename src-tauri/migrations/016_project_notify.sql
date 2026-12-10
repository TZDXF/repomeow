-- App version: 0.2.28
-- Status: in development
--
-- 注意:本文件是变更记录,启动时不整段执行。`db/migrations.rs::migrate_project_notify`
-- 按列补齐同样的两条 `ADD COLUMN`(与 015 同口径):若恰好在两条之间中断,
-- 整段 `execute_batch` 重跑会因首列已存在而失败。改本文件时两处必须同步。

-- 项目级「更新通知」开关:与 auto_pull(是否自动拉取)/ wiki_auto_update(是否自动更新)
-- 相互独立,只决定该项目的变化要不要推送通知渠道。
--
-- 默认 0 = 不通知(TZD-236)。本文件里的 DEFAULT 只在新库补列时生效:
-- 1) 本迁移曾以 DEFAULT 1 随 v0.2.29 发布,已跑过它的库列上仍是 DEFAULT 1;
--    `ensure_column` 见到列已存在就直接返回,不会重写、也不会回填存量行。
-- 2) 那批「发布默认值 1」由 017_project_notify_default_off 一次性改回 0,因为它是
--    发布默认值而不是用户的选择。
-- 3) 已升级库里的**新建项目**由 `project::repository::add` 显式写 0,不依赖列默认值,
--    否则那些库会继续按 DEFAULT 1 建项目。
ALTER TABLE projects ADD COLUMN notify_git_update INTEGER NOT NULL DEFAULT 0;
ALTER TABLE projects ADD COLUMN notify_wiki_update INTEGER NOT NULL DEFAULT 0;
