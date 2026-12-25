# 通知渠道

RepoMeow 可以把「跟踪更新拉取到的项目代码更新」「Wiki 自动更新完成」「应用新版本日志」「定时日报/周报」推送到 12 种通知渠道。阶段 Hook 失败不推送到这些外部渠道，而是直接发送本机操作系统桌面通知（Hook 配置与执行边界见 [CLI.md 的 hook 章节](../CLI.md#hook)）。本文说明每种渠道需要准备什么、数据会经过谁、有哪些已知限制，以及排障时的常见错误码。

配置入口：`设置 → 通知渠道`（侧边栏「通知渠道」分类是唯一挂载渠道列表与编辑对话框的页面；`设置 → 项目管理` 只提供项目级开关列，不再内嵌渠道管理）。每个渠道可以单独选择订阅上述四类推送内容（`git_update` / `wiki_update` / `app_update` / `report`），并支持「测试发送」。

> 凭据只存本机 SQLite，也不会写进投递记录或日志（投递失败记录的 detail 已脱敏）。但**回显方式按字段区分**：`secret`（签名密钥、token 等）脱敏返回——后端只给 `secretSet` 与 `secretPreview`（`****` 加末 4 位），编辑对话框用密码框（`type="password"`）展示、留空表示保留原凭据；`options` 不是凭据会完整回显。**`webhook_url`（机器人 Webhook 地址）则在 `NotifyChannelView` 与前后端 IPC 中原样完整返回**，渠道列表摘要虽然经 `maskWebhookUrl` 脱敏显示，但点开「编辑」后会以普通文本输入框（`<Input v-model="form.webhookUrl">`，非密码框）明文回填完整地址。企业微信、飞书、Slack、Discord、OneBot 等 webhook URL 本身常内嵌 key/token，共享屏幕、演示或截图排障时请注意遮挡。

项目级开关：`设置 → 项目管理` 表格的「代码通知 / Wiki 通知」两列（侧边栏分类 `id` 为 `tracking`，中文显示名是「项目管理」），以及项目详情页右上角的铃铛入口（「更新通知」面板，项目路径失效时仍可用）。关掉后该项目的变化不再推送，但照常自动拉取 / 自动更新 Wiki（通知开关与 `auto_pull` / `wiki_auto_update` 相互独立），关闭期间拉到的更新不会被攒到重开时一次性推送。新建项目的两个开关默认关闭；升级保留已有偏好，未登记项目按关闭处理。

## 1. 渠道总表

| kind | 名称 | 需要你准备 | 依赖第三方 | 已知限制 |
| --- | --- | --- | --- | --- |
| `feishu` | 飞书自定义机器人 | 群设置 → 群机器人 → 添加机器人 → 自定义机器人，复制 webhook；开启「签名校验」时再复制密钥 | 飞书 | 正文按 3500 **字符**截断（提示语不占该额度，与其余渠道不同）；签名时间戳为**秒** |
| `wecom` | 企业微信群机器人 | 企业微信群 → 群设置 → 群机器人 → 添加，复制 webhook（`qyapi.weixin.qq.com/cgi-bin/webhook/send?key=…`） | 腾讯 / 企业微信 | 只支持**企业微信**群，个人微信收不到；markdown `content` 上限 **4096 字节**，按 4096 字节截断（中文约 1300 字，超出会带截断提示） |
| `dingtalk` | 钉钉自定义机器人 | 钉钉群 → 群设置 → 智能群助手 → 添加机器人 → 自定义，复制 webhook；开启「加签」时复制 `SEC` 开头的密钥 | 钉钉 | 若机器人安全设置选了「自定义关键词」，消息正文必须含该关键词；markdown `text` 按**字节**计，按 18000 字节截断（官方上限数值待核实）；加签时间戳为**毫秒** |
| `wechat` | 微信（第三方中继） | `provider` 三选一 + 对应凭据：Server酱 SendKey / PushPlus token / WxPusher appToken（WxPusher 还要 UID） | **第三方中继**（见第 2 节） | 个人微信无官方接口；正文会经过中继服务商；按 8000 字符截断 |
| `qq` | QQ（OneBot / 中继） | `provider` 二选一：自建 OneBot v11 的 HTTP 根地址 + 目标群号/QQ 号，或 Qmsg酱 key（+ 可选 QQ 号） | **自建 OneBot** 或 **Qmsg酱中继** | QQ 无适合桌面端直推的官方接口；按 2000 字符截断 |
| `telegram` | Telegram Bot | @BotFather 创建机器人拿 token；`chatId` 填 `@channelusername` 或数字 ID | Telegram | 纯文本发送（不带 `parse_mode`），不渲染 Markdown；机器人需在群内或被私聊过一次；`text` 上限 4096 字符，按 4000 字符截断（含标题） |
| `slack` | Slack Incoming Webhook | Slack 应用里创建 Incoming Webhook，复制地址 | Slack | 用顶层 `text` 字段，Slack 的 markdown 方言与报告正文不完全一致；按 39000 字符截断 |
| `discord` | Discord Webhook | 频道设置 → 整合 → Webhook，复制地址 | Discord | 单条 `content` 上限 2000 字符，按 2000 字符截断（含截断提示语） |
| `bark` | Bark（iOS） | iPhone 安装 Bark，首页复制设备 key | Bark 官方服务器 | 固定 `https://api.day.app/{deviceKey}`，不支持自建 Bark 地址；按 3000 字符截断 |
| `ntfy` | ntfy | topic（必填）+ 可选自建 server（留空用 `https://ntfy.sh`） | ntfy.sh 或你的自建服务 | `Title` 头只允许 ASCII，非 ASCII 字符会被过滤；message 上限默认 **4096 字节**（含标题），按 4096 字节截断 |
| `gotify` | Gotify | Gotify 应用 token + 服务根地址 | 你的自建 Gotify | 需要消息服务能访问你的 Gotify 地址；按 8000 字符截断 |
| `generic` | 自定义 Webhook | 你自己的 HTTP 端点（可选 Bearer token） | 你的自建服务 | 只按 HTTP 2xx 判定成功，不解析业务码；按 8000 字符截断 |

超长正文会按各渠道上限截断，并追加中英双语提示。两条口径必须注意：

- **计量方式按渠道**：飞书/微信中继/QQ/Telegram/Slack/Discord/Bark/Gotify/自定义 Webhook 按**字符**，企业微信/钉钉/ntfy 按 **UTF-8 字节**（中文 1 字 = 3 字节，按字符当字节会让长中文日报必被服务端拒绝）。
- **截断提示语计入上限**：提示语本身占约 119 字节 / 81 字符，仍算在上表的上限内；拼接了标题的渠道（Telegram `text`、ntfy body）也会把标题的额度预留出来，所以截断后整条消息一定不超过官方上限。

超出上限时正文末尾会追加

```
…(内容过长已截断，完整内容请在 RepoMeow 内查看)
…(truncated, open RepoMeow for the full content)
```

截断永远落在 UTF-8 字符边界上，不会切碎多字节字符。

两个已知边界：

- **飞书是特例**：真实投递仍走飞书自己的 3500 字符截断 + 短提示语（提示语不占 3500 额度），未接入上面的统一口径；3500 远低于飞书真实上限，因此只是保守，不影响送达。
- **标题不截断**：只有正文会被压缩但标题会计入额度。极端情况下（把项目名/定时报告名写成上千汉字）标题本身就能撑破上限，此时正文只剩截断提示语、整条消息仍可能超限；正常项目名长度不会触发。

## 2. 微信与 QQ 的现实约束

**不承诺官方支持**：微信与 QQ 都没有面向个人用户、可由桌面客户端直接调用的官方推送接口。本应用提供的是「第三方中继」与「自建 OneBot」两条替代路径。

### 微信

- 个人微信号**没有**官方推送 API。任何宣称「个人微信推送」的方案，实际都是通过服务号模板消息/中继绕行。
- `wechat` 渠道的三种 `provider`：

| provider | 数据流向 | 你需要准备 |
| --- | --- | --- |
| `serverchan` | RepoMeow → `sctapi.ftqq.com` → Server酱 → 你的微信（服务号） | SendKey |
| `pushplus` | RepoMeow → `www.pushplus.plus` → PushPlus → 你的微信 | token |
| `wxpusher` | RepoMeow → `wxpusher.zjiecode.com` → WxPusher → 你的微信 | appToken + 至少一个 UID |

- 三条路径都意味着**消息正文会离开本机**，经过第三方服务商。UI 的渠道说明里已写明这一点，请自行判断是否可接受。
- 想要企业微信 → 微信互通群收消息，请用 `wecom` 渠道：企业微信群机器人可以把消息发到企业微信群，微信侧可在「微信群」里看到（前提是群主已开启互通）。

### QQ

- QQ 官方机器人开放平台需要开发者审核（企业或个人资质）并配置**事件回调网关**（公网 HTTPS 端点），与本应用「本地桌面端直推」的形态冲突，因此本轮不实现。
- `qq` 渠道的两种 `provider`：

| provider | 数据流向 | 你需要准备 |
| --- | --- | --- |
| `onebot` | RepoMeow → 你本机的 OneBot v11 HTTP 接口（NapCat / Lagrange / go-cqhttp 等）→ 群或私聊 | OneBot 根地址（如 `http://127.0.0.1:3000`）、目标类型（群/私聊）、群号或 QQ 号；开启了 access token 时填 token |
| `qmsg` | RepoMeow → `qmsg.zendee.cn` → Qmsg酱 → 你的 QQ | Qmsg key；可选指定 QQ 号，留空 = key 绑定的默认接收者 |

- 自建 OneBot 的最低要求：OneBot v11 实现的 **HTTP 服务**可访问，且开启了 `send_group_msg` / `send_private_msg` 接口；本机自建时地址写成 `http://127.0.0.1:<端口>`（本应用允许 `http://`，方便本地自建）。
- OneBot 侧未开启鉴权时 access token 留空即可；开启后请求会带 `Authorization: Bearer <token>`。
- 群号/QQ 号必须是数字；Qmsg酱的 QQ 号可留空。

## 3. 更多候选渠道的评估

### 本轮额外实现（P1）

Telegram、Slack、Discord、Bark、ntfy、Gotify、自定义 Webhook——都是「固定端点 + 凭据」或「单个 webhook 地址」，无需 OAuth、无需自建服务端，一个 PR 内可完成并有官方文档可依。

### 评估后本轮不做

| 候选 | 结论 | 理由 |
| --- | --- | --- |
| 邮件 SMTP | 不做 | 需要用户手工填 SMTP 主机/端口/加密方式/账号/授权码，多数邮箱还要「应用专用密码」；投递成功率与垃圾箱投递都不可控，排障成本高，体验远差于 webhook |
| PushDeer | 不做 | 生态已明显收缩（官方公共服务器时好时坏），自建又要求用户部署服务端；同类能力已由 Bark（iOS）、ntfy、Gotify 覆盖 |
| 飞书「应用消息」 | 不做 | 需要企业自建应用的 `app_id` / `app_secret` 与权限审批，还要维护 `tenant_access_token` 缓存与刷新，属于企业集成而非个人桌面通知 |
| 企业微信「应用消息」 | 不做 | 同上：需要 corp id / corp secret，且只能在企业内部通讯录内投递，与「个人开发者 / 小团队」的主要场景不匹配 |
| QQ 官方机器人 | 不做 | 需开发者资质审核 + 事件回调网关（公网 HTTPS 服务端），本应用是本地桌面端，不承诺提供任何公网服务 |
| n8n / Zapier 等自动化平台 | 不做为独立渠道 | 它们本身就是 webhook 消费者：用 `generic` 渠道把统一 JSON 发给 n8n/Zapier，再在对方侧分发即可，单独实现一遍没有增量价值 |

### 自定义 Webhook（`generic`）作为长尾兜底

`generic` 会把统一格式的 JSON `POST` 到你填的地址（`secret` 非空时额外带 `Authorization: Bearer <secret>`）：

```json
{
  "event": "git_update",
  "title": "📦 RepoMeow 代码更新",
  "markdown": "**分支** `dev` · **HEAD** `abcdef12`\n\n**新增提交**\n- `abcdef12` 修复登录 — Alice (2026-12-03 09:00)",
  "at": ""
}
```

- `event`：可订阅的自动事件固定只有四种——`git_update`（跟踪更新拉取到的代码更新）/ `wiki_update`（Wiki 自动增量更新完成）/ `app_update`（应用自身新版本，附更新日志）/ `report`（日报周报）。另有 `test`，只在设置页手动点击「测试发送」时投递，不属于可订阅保存的事件（`normalize_events` 白名单只保留上述四项，`hook_failure` 等其它值会被过滤；阶段 Hook 失败只发操作系统桌面通知，不走外部 webhook）。除这四类自动事件与手动 `test` 外，本应用不会发送其它取值。
- `title`：渠道无关的标题
- `markdown`：正文（已按 8000 字符截断）
- `at`：@ 提醒目标的预留字段，当前固定为空串，自建服务忽略即可

成功判据是 HTTP 2xx；如果你希望非 2xx 之外还要按业务码判定，请在自己的服务里把失败转成非 2xx 状态码（应用只记录状态码与响应体摘要）。

## 4. 排障表

投递失败会写进「最近发送记录」（`ok=false`、HTTP 状态码、已脱敏的 detail），失败详情不会包含 webhook 地址、密钥或 body 内的 token。

| kind | 常见错误 | 含义 / 处理 |
| --- | --- | --- |
| `feishu` | `code=19021 sign match fail…` | 签名校验失败或时间戳超时：检查密钥是否与机器人「签名校验」一致 |
| `feishu` | `code=19024 Key Words Not Found` | 机器人安全设置选了「自定义关键词」，正文需包含该关键词 |
| `feishu` | `code=11246 update_multi is false` | 卡片 2.0 的 `update_multi` 必须为 true（本应用已固定为 true，出现说明请求体被改写） |
| `feishu` | `code=9499` | 机器人未启用或 webhook 已失效（**待核实**具体码含义） |
| `wecom` | `errcode=93000` | webhook 地址无效：确认复制的是群机器人地址且 `key` 完整 |
| `wecom` | `errcode=45009` | 接口调用超过限制（每个机器人 20 条/分钟） |
| `wecom` | `errcode=40058` | 参数无效（多为内容为空或超过 4096 字节）（**待核实**细分码） |
| `dingtalk` | `errcode=310000` + `sign not match` | 加签失败：检查密钥是否为「加签」的 `SEC…` 密钥（不是飞书的） |
| `dingtalk` | `errcode=310000` + `keywords not in content` | 机器人安全设置要求关键词，正文需包含 |
| `dingtalk` | `errcode=300001` | `access_token` 无效：webhook 复制不完整或机器人已删除 |
| `dingtalk` | `errcode=130101` | 发送过于频繁（每分钟 20 条上限） |
| `wechat` | `code=40001` / `code=903` 等 | 中继凭据无效或过期（Server酱/PushPlus 各自的错误码，**待核实**具体含义） |
| `wechat` | `code=1001` 等 WxPusher 业务码 | appToken 无效或 UID 未关注该应用（**待核实**具体含义） |
| `qq` | `retcode=100` | OneBot 参数错误：群号/QQ 号不对，或机器人不在该群 |
| `qq` | `retcode=1400` | OneBot 请求格式不符合 v11 规范（**待核实**，视具体实现而定） |
| `qq` | Qmsg `success=false` | Qmsg key 无效或额度用尽，detail 里的 `reason` 会带原因 |
| `telegram` | `401 Unauthorized` | bot token 错误或已被吊销 |
| `telegram` | `400 Bad Request: chat not found` | `chatId` 错误，或机器人从未被拉进该群/被私聊 |
| `telegram` | `403 Forbidden: bot was blocked by the user` | 用户屏蔽了机器人 |
| `telegram` | `429 Too Many Requests` | 触发频率限制，稍后重试 |
| `slack` | 响应体不是 `ok`（如 `invalid_payload`） | webhook 已撤销，或负载被中间代理改写 |
| `discord` | `HTTP 401/404` | webhook 已删除或 token 错误 |
| `discord` | `HTTP 400` | 内容为空或超过 2000 字符（本应用已截断，出现说明服务端限制更严） |
| `bark` | `code=400` | 设备 key 无效 |
| `bark` | `code=500` | Bark 服务端异常，稍后重试 |
| `ntfy` | `HTTP 401/403`（`code=40001`） | 自建 ntfy 需要鉴权；本应用未实现 ntfy 账号鉴权，请用无鉴权 topic 或访问令牌放开的实例 |
| `ntfy` | `HTTP 404` | topic 不存在或路径错误（多为 server 已带路径） |
| `gotify` | `401` + `errorCode=401` | 应用 token 无效 |
| `generic` | `HTTP 4xx/5xx` | 你的服务拒收，detail 里带响应体摘要（已脱敏） |

标注「待核实」的条目未能找到可引用的官方文档原文，排障时请以服务商控制台/官方文档为准；本应用只如实转发服务端返回的业务码与文案。

## 5. 前后端校验对照

前端 `src/lib/notify.ts::validateChannel` 与后端 `commands::notify::validate_channel` 规则同源可核对（前端只省一次往返，服务端仍独立校验）：

| 规则 | 前端 | 后端 |
| --- | --- | --- |
| kind 必须在 12 种白名单内 | `error.kindUnknown` | `unsupported kind: …`（`notify_channel_invalid`） |
| `feishu`/`wecom`/`dingtalk`/`slack`/`discord`/`generic` 必须填 http(s) webhook | `webhookInvalid` | `validate_webhook_url` 报错 |
| 固定端点 kind（`wechat`/`telegram`/`bark`/`ntfy`/`gotify`）忽略用户填的地址 | 不校验 | 归一为空串存库 |
| `qq` + `onebot` 必须填 webhook | `webhookInvalid` | 同上 |
| `wechat.provider` ∈ serverchan/pushplus/wxpusher | `error.providerRequired` | 报错 |
| `wechat` + `wxpusher` 至少一个 UID | `error.uidsRequired` | 报错 |
| `qq.provider` ∈ onebot/qmsg | `error.providerRequired` | 报错 |
| `qq` + `onebot` 的 `targetType` ∈ group/private | `error.targetTypeRequired` | 报错 |
| `qq` + `onebot` 的 `targetId` 必须是数字 | `error.targetIdRequired` | 报错 |
| `qq` + `qmsg` 的 `targetId` 可空，非空必须是数字 | `error.targetIdDigits` | 报错 |
| `telegram.chatId` 必填 | `error.chatIdRequired` | 报错 |
| `ntfy.topic` 必填；`ntfy.server` 非空时必须是 http(s) | `error.topicRequired` / `error.serverInvalid` | 报错 |
| `gotify.server` 必填且必须是 http(s) | `error.serverRequired` / `error.serverInvalid` | 报错 |
| 必填凭据（`wechat`/`telegram`/`bark`/`gotify`/`qq`+`qmsg`） | `error.credentialRequired`（编辑时留空 = 保留已存凭据） | 报错 |
| 至少订阅一项推送内容 | `eventsRequired` | `write_channels` 不过滤空订阅（前端拦下；空订阅等于渠道静默） |

凭据语义里还有一条服务端不变量：**kind 变化时不继承旧凭据**。`secret` 留空 = 保留原凭据只适用于同一 kind；把飞书渠道改成 Telegram 且不填新 token 会被拒绝保存，而不是把飞书签名密钥当成 bot token 使用。

`options` 只落白名单 key：`wechat` → `provider`/`uids`，`qq` → `provider`/`targetType`/`targetId`，`telegram` → `chatId`，`ntfy` → `topic`/`server`，`gotify` → `server`；未知 key 丢弃，`uids` 去重，`provider`/`targetType` 大小写归一。

## 6. 项目级更新通知开关（`notify_git_update` / `notify_wiki_update`）

「项目详情页 → 更新通知」和「设置 → 项目管理」两处开关读写同一对列，语义只有一条：**这个项目的变化要不要推到通知渠道**。它与自动拉取（跟踪更新，`auto_pull`，要不要自动快进拉取）、「Wiki 自动增量更新」（`wiki_auto_update`，要不要自动生成）互相独立——关掉通知不会停掉拉取或更新，反过来也一样。

- **默认关闭**（TZD-236）。两条路径必须分开看：
  - 还没跑过 016 的库：`ADD COLUMN ... DEFAULT 0` 补列，初始值就是关闭。
  - 运行时的新库 DDL 以 `db/migrations.rs::migrate_project_notify` 为准；`migrations/016_project_notify.sql` 已随 v0.2.29 发布，按仓库规则保持原样（里面仍是发布时的 `DEFAULT 1`，属发布记录，不再参与执行）。
  - 已经跑过 016 的库保留每个项目的两个开关值，017 只推进版本号。
  - 已升级库里的**新建项目**由 `project::repository::add` 显式写 0，不依赖列默认值，所以两条路径的初始值一致。
- **查不到项目行时按关闭处理**：`project_wiki_notify_enabled` 对未登记路径 / 已归档 / 查询失败返回 `false`，与 git 侧 `GitCheckTarget::notify_git_update` 对未登记路径的 `false` 默认对齐（没有可显示的开关，就不替用户打开）。
- 对已存在的项目重复设置同一个开关值会成功；项目不存在时返回 `project_not_found`。
- 前端 store 的开关 setter 走 `patchProject`：列表（会被首页搜索/标签筛选裁剪）与按 id 的全量索引（详情页/标题栏读的）**两处都写**。只写列表时，筛选态下的详情页拿不到更新，界面就会表现为「开关关不掉」。
- 详情页的两个开关**不绑定 `disabled`**（连点由 `pending` 标志直接 return 挡住）：`Switch` 的 `disabled:cursor-not-allowed` / `opacity-50` 会让「关一下」看起来像被禁用。全关是常态，入口按钮不再渲染任何标记点。
