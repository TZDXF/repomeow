-- App version: 0.2.26
-- Status: in development

-- 通知渠道扩展为多种 kind 后,除 webhook 地址与密钥外还需要少量非敏感配置
-- (provider 选择、目标群号/QQ 号、ntfy topic、telegram chat_id 等)。
-- 统一存成 JSON 对象字符串,只落白名单 key(见 commands::notify::normalize_options),
-- 视图直接回显;真正的凭据仍在 secret 列,不会进这里。
ALTER TABLE notify_channels ADD COLUMN options TEXT NOT NULL DEFAULT '{}';
