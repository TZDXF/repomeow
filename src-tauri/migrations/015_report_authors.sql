-- App version: 0.2.27
-- Status: in development

-- 报告作者维度。authors 存 JSON 数组 [{name, email}]:
--   report_history   = 本次报告覆盖的作者(「指定作者」模式下的选择;me/all 留空,按 author_mode 展示)
--   report_schedules = 定时任务选择的作者集合(author_mode=custom 时生效)
-- split_by_author = 1 表示按作者分别生成(N 位作者 → N 份报告 / N 条历史)。
-- 老数据默认值即现状:author_mode 不变、authors 为空、不按作者拆分。
ALTER TABLE report_history ADD COLUMN authors TEXT NOT NULL DEFAULT '';
ALTER TABLE report_history ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;

ALTER TABLE report_schedules ADD COLUMN authors TEXT NOT NULL DEFAULT '';
ALTER TABLE report_schedules ADD COLUMN split_by_author INTEGER NOT NULL DEFAULT 0;
