-- App version: 0.2.30
-- Status: in development
-- 展示覆盖与命令快照分离。未排序的卡片按原标记顺序追加，取消标记即清理覆盖。
CREATE TABLE IF NOT EXISTS command_cards (
    pin_id INTEGER PRIMARY KEY REFERENCES pinned_commands(id) ON DELETE CASCADE,
    name TEXT,
    description TEXT,
    icon TEXT,
    sort_order INTEGER
);
