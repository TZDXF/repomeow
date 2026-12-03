-- App version: 0.2.25
-- Status: in development

-- 通知渠道(飞书自定义机器人 webhook 等)。webhook 地址与签名密钥都是凭据,
-- 仅存本机 SQLite,不入日志/错误串(投递记录的 detail 已脱敏)。
CREATE TABLE IF NOT EXISTS notify_channels (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    -- 渠道类型:当前仅 feishu(飞书自定义机器人);预留后续扩展
    kind        TEXT NOT NULL DEFAULT 'feishu',
    webhook_url TEXT NOT NULL,
    -- 飞书「签名校验」密钥,未开启签名校验时为空串
    secret      TEXT NOT NULL DEFAULT '',
    enabled     INTEGER NOT NULL DEFAULT 1,
    -- 订阅事件 JSON 数组:git_update(项目代码更新) / report(日报周报)
    events      TEXT NOT NULL DEFAULT '[]',
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

-- 通知投递记录:设置页展示最近发送结果,排障用;仅保留最近若干条
CREATE TABLE IF NOT EXISTS notify_log (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    channel_id   TEXT NOT NULL,
    channel_name TEXT NOT NULL DEFAULT '',
    -- 投递事件:git_update / report / test
    event        TEXT NOT NULL,
    ok           INTEGER NOT NULL,
    http_status  INTEGER,
    detail       TEXT NOT NULL DEFAULT '',
    created_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_notify_log_created ON notify_log (created_at DESC);

-- 通知侧的项目 HEAD 基线:key = head:<归一化项目路径>,value = 上次已推送(或首次观察)的 HEAD sha。
-- 持久化是为了应用重启后仍能判断「是否真的有新提交」:重启后首次观察只播种基线不推送,
-- 否则重启后先做一次 pull/checkout 会把旧提交误报成代码更新。
CREATE TABLE IF NOT EXISTS notify_state (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
