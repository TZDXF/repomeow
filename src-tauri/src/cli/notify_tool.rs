use super::util::{
    open_db, read_stdin_limited, repomeow_data_root, ToolFailure, NOTIFY_STDIN_MAX_BYTES,
};
use crate::commands::notify::{self, ChannelKind, NotifyChannel, NotifyChannelInput};
use crate::error::{AppError, AppResult, ErrorCode};
use clap::{Args, Subcommand};
use rusqlite::{Connection, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Subcommand)]
pub(super) enum NotifyCommands {
    /// 支持的渠道类型和选项
    Kinds,
    /// 可订阅的事件
    Events,
    /// 列出渠道（不返回凭据）
    List,
    /// 查看渠道（不返回凭据）
    Get {
        #[arg(long)]
        id: String,
    },
    /// 创建渠道，至少订阅一个事件
    Add {
        #[arg(long)]
        kind: String,
        #[arg(long, value_delimiter = ',', required = true)]
        events: Vec<String>,
        #[command(flatten)]
        config: Config,
    },
    /// 修改指定字段，保留渠道类型
    Update {
        #[arg(long)]
        id: String,
        #[arg(long, value_delimiter = ',')]
        events: Vec<String>,
        #[arg(long)]
        clear_secret: bool,
        #[command(flatten)]
        config: Config,
    },
    /// 启用或禁用渠道
    SetEnabled {
        #[arg(long)]
        id: String,
        #[arg(long, action=clap::ArgAction::Set)]
        enabled: bool,
    },
    /// 替换订阅事件，以逗号分隔
    SetEvents {
        #[arg(long)]
        id: String,
        #[arg(long, value_delimiter = ',', required = true)]
        events: Vec<String>,
    },
    /// 删除指定渠道
    Delete {
        #[arg(long)]
        id: String,
    },
    /// 向已保存渠道实际发送测试消息（含停用渠道）
    Test {
        #[arg(long)]
        id: String,
    },
    /// 最近的投递记录
    Log {
        #[arg(long, default_value_t=20, value_parser=clap::value_parser!(u16).range(1..=200))]
        limit: u16,
    },
}

#[derive(Debug, Args, Default)]
pub(super) struct Config {
    #[arg(long)]
    name: Option<String>,
    #[arg(long)]
    enabled: Option<bool>,
    /// 可重复，格式为 key=value
    #[arg(long = "option")]
    options: Vec<String>,
    /// 推荐用 --stdin 传入含凭据的地址
    #[arg(long)]
    webhook_url: Option<String>,
    /// 从标准输入读取 JSON，支持 webhookUrl、secret
    #[arg(long, conflicts_with = "webhook_url")]
    stdin: bool,
    #[arg(skip)]
    secret: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Credentials {
    webhook_url: Option<String>,
    secret: Option<String>,
}

impl NotifyCommands {
    pub(super) fn load_input(&mut self) -> Result<(), ToolFailure> {
        let config = match self {
            Self::Add { config, .. } | Self::Update { config, .. } if config.stdin => config,
            _ => return Ok(()),
        };
        let raw = read_stdin_limited(NOTIFY_STDIN_MAX_BYTES)?;
        let input: Credentials = serde_json::from_str(&raw).map_err(|_| {
            ToolFailure::new(
                "invalid_arguments",
                "标准输入需要包含 webhookUrl 或 secret 的 JSON 对象",
            )
        })?;
        if input
            .webhook_url
            .as_ref()
            .is_some_and(|value| value.trim().is_empty())
            || input.secret.as_ref().is_some_and(|v| v.trim().is_empty())
            || (input.webhook_url.is_none() && input.secret.is_none())
        {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "凭据不可为空，清除密钥请使用 --clear-secret",
            ));
        }
        config.webhook_url = input.webhook_url;
        config.secret = input.secret;
        Ok(())
    }
}

fn invalid(message: &str) -> AppError {
    AppError::coded(ErrorCode::NotifyChannelInvalid, message.to_owned())
}

fn channel(conn: &Connection, id: &str) -> AppResult<NotifyChannel> {
    notify::get_channel(conn, id)?
        .ok_or_else(|| AppError::coded(ErrorCode::NotifyChannelNotFound, id.to_owned()))
}

fn view(c: NotifyChannel) -> Value {
    let mut options = c.options;
    if let Some(server) = options.get_mut("server") {
        *server = "***".into();
    }
    json!({"id":c.id,"name":c.name,"kind":c.kind,"enabled":c.enabled,"events":c.events,
        "options":options,"webhookUrlSet":!c.webhook_url.is_empty(),"secretSet":!c.secret.is_empty()})
}

fn apply(input: &mut NotifyChannelInput, config: Config, events: Vec<String>) -> AppResult<()> {
    let kind = ChannelKind::parse(&input.kind).ok_or_else(|| invalid("未知渠道类型"))?;
    if input.clear_secret && config.secret.is_some() {
        return Err(invalid("不能同时设置和清除密钥"));
    }
    if let Some(name) = config.name {
        input.name = name;
    }
    if let Some(enabled) = config.enabled {
        input.enabled = enabled;
    }
    for option in config.options {
        let (key, value) = option
            .split_once('=')
            .ok_or_else(|| invalid("选项格式为 key=value"))?;
        if !kind.option_keys().contains(&key) {
            return Err(invalid("渠道不支持该选项，请查看 notify kinds"));
        }
        input.options.insert(key.to_owned(), value.to_owned());
    }
    if let Some(url) = config.webhook_url {
        if !kind.webhook_required()
            && !(kind == ChannelKind::Qq
                && input.options.get("provider").is_some_and(|v| v == "onebot"))
        {
            return Err(invalid("该渠道不使用 Webhook 地址"));
        }
        input.webhook_url = url;
    }
    input.secret = config.secret.unwrap_or_default();
    if !events.is_empty() {
        if events.iter().any(|e| !notify::EVENTS.contains(&e.as_str())) {
            return Err(invalid("未知事件，请查看 notify events"));
        }
        input.events = events;
    }
    if input.events.is_empty() {
        return Err(invalid("至少订阅一个事件"));
    }
    // 后端 URL 校验错误可包含地址片段，CLI 不回显。
    for url in std::iter::once(&input.webhook_url).chain(input.options.get("server")) {
        if !url.is_empty() && notify::validate_webhook_url(url).is_err() {
            return Err(invalid("无效的 HTTP(S) 地址"));
        }
    }
    Ok(())
}

fn run(conn: &mut Connection, command: NotifyCommands) -> AppResult<Value> {
    use NotifyCommands::*;
    match command {
        List => {
            return Ok(
                json!({"channels":notify::list_channels(conn)?.into_iter().map(|(c,_,_)|view(c)).collect::<Vec<_>>()}),
            )
        }
        Get { id } => return Ok(view(channel(conn, &id)?)),
        Log { limit } => return Ok(json!({"logs":notify::list_log(conn,limit.into())?})),
        _ => {}
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let input = match command {
        Add {
            kind,
            events,
            config,
        } => {
            let id = format!("cli-{}", crate::time_util::now_ts_nanos());
            if notify::get_channel(&tx, &id)?.is_some() {
                return Err(invalid("渠道 ID 冲突"));
            }
            let mut input = NotifyChannelInput {
                id,
                kind,
                name: String::new(),
                webhook_url: String::new(),
                secret: String::new(),
                clear_secret: false,
                options: HashMap::new(),
                enabled: true,
                events: vec![],
            };
            apply(&mut input, config, events)?;
            input
        }
        Delete { id } => {
            if tx.execute("DELETE FROM notify_channels WHERE id = ?1", [&id])? == 0 {
                return Err(AppError::coded(ErrorCode::NotifyChannelNotFound, id));
            }
            tx.commit()?;
            return Ok(json!({"id":id,"deleted":true}));
        }
        _ => {
            let (id, config, events, clear_secret) = match command {
                Update {
                    id,
                    config,
                    events,
                    clear_secret,
                } => (id, config, events, clear_secret),
                SetEvents { id, events } => (id, Config::default(), events, false),
                SetEnabled { id, enabled } => (
                    id,
                    Config {
                        enabled: Some(enabled),
                        ..Default::default()
                    },
                    vec![],
                    false,
                ),
                _ => unreachable!(),
            };
            let c = channel(&tx, &id)?;
            let mut input = NotifyChannelInput {
                id,
                kind: c.kind,
                name: c.name,
                webhook_url: c.webhook_url,
                secret: String::new(),
                clear_secret,
                options: c.options,
                enabled: c.enabled,
                events: c.events,
            };
            let provider = input.options.get("provider").cloned();
            apply(&mut input, config, events)?;
            if input.options.get("provider") != provider.as_ref() {
                return Err(invalid("切换中继服务请新建渠道，避免复用旧凭据"));
            }
            input
        }
    };
    notify::persist_channels(&tx, std::slice::from_ref(&input), false)?;
    let result = view(channel(&tx, &input.id)?);
    tx.commit()?;
    Ok(result)
}

pub(super) async fn execute(command: NotifyCommands) -> Result<Value, ToolFailure> {
    match command {
        NotifyCommands::Kinds => {
            return Ok(
                json!({"kinds":ChannelKind::ALL.map(|k|json!({"kind":k.as_str(),"webhookRequired":k.webhook_required(),"optionKeys":k.option_keys()}))}),
            )
        }
        NotifyCommands::Events => return Ok(json!({"events":notify::EVENTS})),
        _ => {}
    }
    let root = repomeow_data_root()?;
    let db = open_db(&root)?;
    let result = if let NotifyCommands::Test { id } = command {
        notify::test_channel(&db, id, &crate::scheduler::load_language(&root))
            .await
            .map(|r| json!(r))
    } else {
        run(&mut db.0.lock().unwrap(), command)
    };
    result.map_err(|e| ToolFailure::from_app("通知操作失败", e))
}
