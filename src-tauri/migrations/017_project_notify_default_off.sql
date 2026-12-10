-- App version: 0.2.30
-- Status: in development
--
-- 016 曾以 `DEFAULT 1` 随 v0.2.29 发布,升级时把所有存量项目都写成了「通知开启」。
-- 那是发布默认值,不是用户的选择;用户要求「代码通知 / Wiki 通知默认全部关闭」(TZD-236),
-- 而只改 DDL 初始值改变不了已经存在这两列的库,因此这里一次性把发布默认值改回关闭。
--
-- 只跑一次(`user_version < 17`):此后用户保存的选择不再被批量改写。
-- 迁移后的新建项目由 `project::repository::add` 显式写 0,不依赖列默认值。
-- 注意:本文件是变更记录,启动时不整段执行,实际语句见 `db/migrations.rs::migrate_project_notify_default_off`。
UPDATE projects SET notify_git_update = 0, notify_wiki_update = 0
WHERE notify_git_update != 0 OR notify_wiki_update != 0;
