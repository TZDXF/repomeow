//! RepoMeow CLI:主程序内置的命令行模式,面向 AI agent 与脚本提供
//! 项目管理、Wiki、报告、标签与 AI 配置等应用管理能力(git/docker 等本机工具不包装)。
//!
//! - 首参数命中内置子命令即进入 CLI 模式,执行后退出,不启动桌面窗口;
//! - 成功结果以 JSON 写 stdout(help/version 为纯文本),失败以 {"code","message","detail"} JSON 写 stderr 且退出码非 0;
//! - 数据目录默认 `~/.repomeow`,可用环境变量 REPOMEOW_DATA_DIR 覆盖。

use std::env;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

mod account_tool;
mod ai_tool;
mod chat_tool;
mod cli_tool;
pub(crate) mod desktop_bridge;
mod file_tool;
mod hook_tool;
mod jdk_tool;
pub(crate) mod lock_policy;
mod notify_tool;
use notify_tool::NotifyCommands;
#[cfg(test)]
#[cfg(test)]
mod parser_chat_tests;
#[cfg(test)]
mod parser_file_terminal_tests;
#[cfg(test)]
mod parser_naa_tests;
#[cfg(test)]
mod parser_report_hook_tests;
#[cfg(test)]
mod parser_report_notify_tests;
#[cfg(test)]
mod parser_resource_tests;
#[cfg(test)]
mod parser_settings_tools_tests;
#[cfg(test)]
mod parser_tests;
#[cfg(test)]
mod parser_wiki_tests;
mod pin_tool;
mod project_tool;
mod report_tool;
mod resource_tool;
mod script_tool;
mod service_tool;
mod settings_tool;
pub(crate) mod skills;
mod tag_tool;
mod terminal_tool;
#[cfg(test)]
mod tests;
mod toolchain_tool;
mod types;
pub(crate) mod util;
mod wiki_tool;
mod workbench_tool;

use crate::commands::pin::CardChange;
use account_tool::*;
use ai_tool::*;
use file_tool::*;
use hook_tool::*;
use pin_tool::*;
use project_tool::*;
use report_tool::*;
use script_tool::*;
use tag_tool::*;
use types::*;
use util::*;
use wiki_tool::*;
use workbench_tool::*;

#[derive(Debug, Parser)]
#[command(
    name = "repomeow",
    version,
    about = "RepoMeow CLI:项目管理 / Wiki / 报告 / 标签 / 命令 / AI 配置 / 资源库(命令结果输出 JSON)",
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// 项目 Wiki 查询
    #[command(subcommand)]
    Wiki(WikiCommands),
    /// 项目管理(登记/归档/开关)与数据查询
    #[command(subcommand)]
    Project(ProjectCommands),
    /// 首页工作空间管理
    #[command(subcommand)]
    Workspace(WorkspaceCommands),
    /// 日报/周报与报告调度
    #[command(subcommand)]
    Report(ReportCommands),
    /// 标签管理
    #[command(subcommand)]
    Tag(TagCommands),
    /// 项目自定义命令管理
    #[command(subcommand)]
    Script(ScriptCommands),
    /// 项目阶段 Hook 查询、配置与触发
    #[command(subcommand)]
    Hook(HookCommands),
    /// 通知渠道、事件订阅、测试和投递日志
    #[command(subcommand)]
    Notify(NotifyCommands),
    /// 常用命令标记(托盘快捷入口)
    #[command(subcommand)]
    Pin(PinCommands),
    /// 项目条目隐藏
    #[command(subcommand)]
    Hidden(HiddenCommands),
    /// 资源库 Skill/MCP 与项目/全局部署查询和写入
    #[command(subcommand)]
    Resource(resource_tool::ResourceCommands),
    /// CLI 自举(导入内置技能到资源库)与用户 PATH 状态管理
    #[command(subcommand)]
    Cli(cli_tool::CliToolCommands),
    /// AI 接入配置、模型探测、连接测试与用量
    #[command(subcommand)]
    Ai(AiCommands),
    /// AI 提示词管理
    #[command(subcommand)]
    Prompt(PromptCommands),
    /// Git 平台账号管理(github/gitee/gitlab)
    #[command(subcommand)]
    Account(AccountCommands),
    /// 项目文件浏览/搜索/写入
    #[command(subcommand)]
    File(FileCommands),
    /// 桌面应用内终端 Tab 查询与启停控制(桌面未运行时自动启动)
    #[command(subcommand)]
    Terminal(TerminalCommands),
    /// 项目服务:跨会话共享、无头运行、输出仅保留在内存的项目命令
    #[command(subcommand)]
    Service(ServiceCommands),
    /// 全局应用设置白名单读取与原子合并更新(不含凭据)
    #[command(subcommand)]
    Settings(settings_tool::SettingsCommands),
    /// 开发工具链只读探测与远端更新检查(只读查询/探测,不安装、不修改工具链)
    #[command(subcommand)]
    Toolchain(toolchain_tool::ToolchainCommands),
    /// JDK 配置/本机探测与远端版本只读查询(只读查询/探测,不下载安装 JDK)
    #[command(subcommand)]
    Jdk(jdk_tool::JdkCommands),
    /// 项目 AI 问答(无头运行内置问答 agent,会话历史与桌面端 ChatDock 互通)
    #[command(subcommand)]
    Chat(ChatCommands),
}

#[derive(Debug, Subcommand)]
enum ChatCommands {
    /// 发送一条用户消息并跑完整个 agent 工具循环直到最终回复(或审批拦截/超时)。
    ///
    /// 消息三选一必填互斥:--message / --content / --stdin(stdin 上限 1 MiB,在拿锁前读取,自动去 UTF-8 BOM);
    /// 空消息或纯空白返回 invalid_arguments(退出码 2)。项目目录无需预先在 RepoMeow 登记。
    ///
    /// 会话持久化与桌面 ChatDock 完全同表(chat_history / chat_active_sessions):
    /// 不传 --session-id 时新建会话并在结果中返回 sessionId;传 --session-id 时若已存在则加载该会话
    /// 的完整历史上下文续聊,若不存在则以该 id 新建会话。session-id 仅允许 1..=128 位字母/数字/-/_。
    ///
    /// --model 支持 providerId/modelId(首个 / 拆分,模型 id 可含 /)或 providerId:modelId(: 在 / 前时优先按 : 拆分);
    /// 不传取 ai-config.json 的 chat 偏好并回退 defaultModel。--thinking 取值为
    /// off/minimal/low/medium/high/xhigh/max,不传时默认模型跟随 chat 偏好、显式 --model 时按模型推理能力取 medium 或 off。
    ///
    /// 工具审批策略(GUI 本身无审批步骤,无头默认安全收紧):
    /// 只读工具 read / read_project_file / grep / find / ls 默认执行且路径被限制在项目目录内
    /// (RestrictedEnv 沙箱,拒绝根外与符号链接逃逸);副作用工具 bash / write / edit 默认不执行——
    /// 模型发起未授权调用时会被拦截且不产生副作用,输出 status="approval_required"、
    /// finishReason="tool_approval_required" 及 pendingToolCalls 并以退出码 0 结束。
    /// 显式授权用 --auto-approve(放行全部 bash/write/edit)或 --allow-tools bash,write(逗号分隔精确白名单,
    /// 可重复传入;非法工具名报 invalid_arguments)。不会伪造修改成功。
    ///
    /// 输出契约:
    /// - 默认 stdout 为单个 JSON 对象:{sessionId, status("ok"|"approval_required"), finishReason, message,
    ///   messageId, usage{inputTokens,outputTokens,totalTokens,cachedTokens,costTotal,contextTokens},
    ///   toolCallCount, pendingToolCalls[]}(camelCase)。
    /// - --jsonl:stdout 逐行输出 NDJSON 事件,每行带 type 字段,字段名沿用 GUI ChatEvent(camelCase):
    ///   首行 {"type":"session_start",sessionId,projectPath,model},中间事件 type 为
    ///   textDelta / thinkingDelta / toolCall / toolResult / turnEnd / retryScheduled / retryStarted,
    ///   最后一行 {"type":"done",sessionId,status,finishReason,message,messageId,usage,toolCallCount,pendingToolCalls}。
    ///   --jsonl 致命错误不在 stdout 输出非事件内容:中途事件保留,错误以 {"code","message","detail"}
    ///   写 stderr 并以非 0 退出(业务/AI 错误 1,参数错误 2)。
    ///
    /// 退出码:0 = 回合完成(含 status="approval_required");2 = 参数/stdin/格式错误(invalid_arguments);
    /// 1 = 模型未配置/鉴权或网络失败/超时/存储失败等业务错误。
    #[command(group(
        clap::ArgGroup::new("chat_message_source")
            .required(true)
            .args(["message", "content", "stdin"])
    ))]
    Send {
        /// 项目目录(文件读取与沙箱根边界以该目录为准;不要求预先登记)
        #[arg(short = 'p', long, alias = "project", value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 用户消息文本(与 --content / --stdin 互斥)
        #[arg(long, value_name = "TEXT")]
        message: Option<String>,
        /// 用户消息文本别名(与 --message / --stdin 互斥)
        #[arg(long, value_name = "TEXT")]
        content: Option<String>,
        /// 从标准输入读取消息正文(上限 1 MiB,与 --message / --content 互斥)
        #[arg(long)]
        stdin: bool,
        /// 会话 id(不传则新建会话;已存在则续聊该会话;不存在则以该 id 新建;仅允许字母数字 - _)
        #[arg(long, value_name = "ID")]
        session_id: Option<String>,
        /// 模型引用 providerId/modelId 或 providerId:modelId(不传用 chat 偏好/defaultModel)
        #[arg(long, value_name = "MODEL_REF")]
        model: Option<String>,
        /// 思考档位 off/minimal/low/medium/high/xhigh/max(不传跟随偏好或模型推理默认)
        #[arg(long, value_name = "LEVEL")]
        thinking: Option<String>,
        /// 逐行输出 NDJSON 事件流而非最终单个 JSON 对象
        #[arg(long)]
        jsonl: bool,
        /// 单回合超时秒数(默认 300;超时取消流与工具执行并以 chat_timeout 退出码 1 结束)
        #[arg(long, default_value_t = crate::commands::chat::headless::DEFAULT_TIMEOUT_SECS, value_name = "SECS")]
        timeout_secs: u64,
        /// 显式授权自动执行所有副作用工具(bash / write / edit);默认关闭
        #[arg(long)]
        auto_approve: bool,
        /// 授权指定工具名白名单(逗号分隔,可重复;可选 bash,write,edit,read,read_project_file,grep,find,ls)
        #[arg(long, value_delimiter = ',', value_name = "NAMES")]
        allow_tools: Vec<String>,
    },
    /// 列出项目会话历史(只读,按更新时间倒序,输出 {projectPath, sessions[]},每项含 sessionId/title/createdAt/updatedAt(Unix秒)/messageCount/active;--limit 默认 50,范围 1..=500)
    SessionList {
        /// 项目目录
        #[arg(short = 'p', long, alias = "project", value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 返回条数上限(1..=500,默认 50)
        #[arg(long, value_name = "N")]
        limit: Option<usize>,
    },
    /// 读取会话完整历史(输出 sessionId/projectPath/title/updatedAt(Unix秒)/messageCount/messages(GUI 时间线)/toolRuns/state/agentMessages(完整 Agent 上下文含工具结果));不存在报 chat_session_not_found(退出码 1)
    SessionGet {
        /// 会话 id(仅允许字母数字 - _)
        #[arg(long, value_name = "ID")]
        session_id: String,
        /// 项目目录(可选;不传时按 session-id 全局定位,若多项目同 id 报 chat_session_ambiguous 提示加 -p)
        #[arg(short = 'p', long = "project", alias = "project-directory", value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 删除指定会话(原子事务删除,不触碰其他会话;不存在报 chat_session_not_found 退出码 1;session-id 严格校验拒绝 /、\、.. 等字符)
    SessionDelete {
        /// 会话 id(仅允许字母数字 - _)
        #[arg(long, value_name = "ID")]
        session_id: String,
        /// 项目目录(可选;不传时按 session-id 定位)
        #[arg(short = 'p', long = "project", alias = "project-directory", value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum WikiCommands {
    /// 获取已生成 Wiki 的目录与 meta.json 元数据
    Dir {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 列出 Wiki 大纲(每页 id/标题/简介/分区/来源文件;顶层 stale 表示整本落后于当前 HEAD,pages 数组元素不含 stale 字段)
    Pages {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 读取 Wiki 某一页正文(按 UTF-8 字符边界分页切片;返回的 stale 为整本级标记而非单页独立标记)
    Read {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 页面 id(来自 pages 的大纲清单)
        #[arg(long)]
        page_id: String,
        /// 起始字节偏移(默认 0;落在多字节字符中间时向后对齐到下一字符边界;大于正文总长时返回空串、truncated=false 且不报错)
        #[arg(long, default_value_t = 0)]
        offset_bytes: usize,
        /// 单次返回最大字节数(默认 24576 即 24 KiB;允许 1..=262144 即 256 KiB,超出范围报 invalid_arguments 退出码 2)。截断时 truncated=true 且 nextOffsetBytes 为下次 offset-bytes,未截断时 nextOffsetBytes 为 null
        #[arg(long, default_value_t = wiki_tool::WIKI_PAGE_MAX_BYTES)]
        max_bytes: usize,
    },
    /// 整本生成或重新生成 Wiki(等待全部页面完成,调用 AI 并消耗额度)
    Generate {
        /// 项目目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 生成语言:zh-CN(默认)/ en-US
        #[arg(long)]
        language: Option<String>,
        /// 默认页面并发数(项目 Wiki 配置中的并发数优先,1-8)
        #[arg(long, default_value_t = 2)]
        concurrency: usize,
    },
    /// 按代码变更增量更新受影响的 Wiki 页面(等待完成,调用 AI 并消耗额度)。语言默认取应用 settings.json 的 language(再缺省 zh-CN)。默认在有页面更新时于 CLI 本地无头执行 wiki_update 阶段 Hook,不拉起桌面 GUI(--no-hooks 跳过)。GUI 在增量失败时默认自动整本重生成;CLI 默认直接报错,只有显式传 --fallback-regenerate 才自动整本重生成
    Update {
        /// 项目目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 生成语言:zh-CN / en-US(不传时取应用 settings.json 的 language,再缺省 zh-CN)
        #[arg(long)]
        language: Option<String>,
        /// 增量更新失败时自动回退整本重生成(默认 false 直接报错;开启后回退成功返回 fellBackToGenerate=true 与整本 pageIds)
        #[arg(long)]
        fallback_regenerate: bool,
        /// 跳过 wiki_update 阶段 Hook(默认在有页面更新时于 CLI 本地无头执行 Hook,不拉起桌面 GUI)
        #[arg(long = "no-hooks")]
        no_hooks: bool,
    },
    /// 只重生成指定单页 Wiki,不会整本重建也不覆盖其它页面(调用 AI 并消耗额度)。依赖已存在且已生成完成的 Wiki 大纲,请先确保 wiki 已存在;复用项目 config.json 的模型/思考配置。与 GUI 单页重生成一致,不触发 wiki_update Hook
    RegeneratePage {
        /// 项目目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 要重生成的页面 id(来自 wiki pages 的大纲清单)
        #[arg(long)]
        page_id: String,
        /// 生成语言:zh-CN / en-US(不传时取应用 settings.json 的 language,再缺省 zh-CN)
        #[arg(long)]
        language: Option<String>,
    },
    /// 读取项目 Wiki 生成配置(未配置过时返回默认配置)
    ConfigGet {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 局部 patch 写入项目 Wiki 生成配置(默认仅覆盖本次显式传入的参数,未传字段原样保留;--reset-unspecified 恢复旧的整份重置行为)。校验规则与 GUI 对齐:concurrency 限 1-8,thinking 限合法枚举,model 需在 AI 配置目录中存在,校验失败报 invalid_arguments 退出码 2
    ConfigSet {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 模型引用(复合值 providerId/modelId,校验存在性;传空字符串 "" 清除为跟随默认模型;不传则保留现有值)
        #[arg(long)]
        model: Option<String>,
        /// 思考强度(off/minimal/low/medium/high/xhigh/max;传空字符串 "" 清除为模型默认;不传则保留现有值)
        #[arg(long)]
        thinking: Option<String>,
        /// 页面并发数(1-8,传 0 或 >8 报错;不传则保留现有值)
        #[arg(long)]
        concurrency: Option<usize>,
        /// 先重置为默认配置再应用本次参数(默认 false 为安全局部 patch;true 恢复旧版未传字段清空的整份覆盖)
        #[arg(long)]
        reset_unspecified: bool,
    },
    /// 删除项目已生成的 Wiki(整个 wiki 目录;不影响项目登记)
    Delete {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
}

#[derive(Debug, Subcommand)]
enum WorkspaceCommands {
    /// 列出工作空间及成员项目 id
    List,
    /// 创建或更新工作空间；给定项目会从其它工作空间移出
    Set {
        /// 工作空间 id；缺省创建新工作空间
        #[arg(long)]
        id: Option<String>,
        /// 工作空间名称
        #[arg(long)]
        name: String,
        /// 成员项目登记目录；可重复传入，缺省为空
        #[arg(short = 'p', long = "project-directory", value_parser = crate::path_util::absolute_project_path)]
        project_directories: Vec<String>,
    },
    /// 删除工作空间（不删除项目登记）
    Delete {
        /// 工作空间 id
        #[arg(long)]
        id: String,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectCommands {
    /// 读取项目内单个文本文件的指定行区间(content 带 1-based 行号前缀)
    ReadFile {
        /// 项目目录(读取范围以该目录为根,拒绝越界与符号链接逃逸)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 项目内相对路径(/ 分隔)
        #[arg(long)]
        path: String,
        /// 起始行(1-based),默认 1
        #[arg(long)]
        offset_line: Option<u64>,
        /// 最多返回行数,默认 400,上限 5000
        #[arg(long)]
        max_lines: Option<u64>,
    },
    /// 列出已生成的日报/周报历史(按生成时间倒序)
    Reports {
        /// 限定单个项目(RepoMeow 登记目录);缺省列出全部项目
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 返回条数(1-200,超界收敛到该区间),默认 10
        #[arg(long)]
        limit: Option<u32>,
        /// 分页偏移(从 0 开始,默认 0);配合 --limit 200 可翻取第 51 条及更早的历史
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// 只读扫描项目资产(npm scripts / compose 文件与服务 / java 构建工具),不执行任何命令
    Assets {
        /// 项目目录(不要求已登记)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 资产类别:npm、compose、java,逗号分隔(默认全部三类);返回对应同名键的数组
        #[arg(long, value_delimiter = ',')]
        kind: Option<Vec<String>>,
    },
    /// 列出项目登记的自定义命令(了解项目构建/运行方式的捷径)
    Commands {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 列出项目(默认未归档;--archived 列出已归档)
    List {
        /// 列出已归档项目
        #[arg(long)]
        archived: bool,
    },
    /// 查询项目最近访问时间与累计访问次数
    Visits,
    /// 按登记目录查询单个项目(含已归档)
    Get {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 登记项目(目录必须已存在;--name 缺省取目录名)
    Add {
        /// 项目目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 项目名称
        #[arg(long)]
        name: Option<String>,
        /// 项目描述
        #[arg(long)]
        description: Option<String>,
    },
    /// 更新项目名称/描述(缺省项保持原值)
    Update {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 新名称
        #[arg(long)]
        name: Option<String>,
        /// 新描述
        #[arg(long)]
        description: Option<String>,
    },
    /// 归档项目(数据保留,不参与后台 git 检查)
    Archive {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 恢复已归档项目
    Unarchive {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 删除项目登记(仅移除登记与关联数据,不删除磁盘目录)
    Delete {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 设置/取消收藏
    SetFavorite {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// true 收藏 / false 取消
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
    /// 设置/取消「跟踪更新」(远端有更新时自动快进拉取)
    SetAutoPull {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// true 开启 / false 关闭
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
    /// 设置/取消「Wiki 自动增量更新」
    SetWikiAutoUpdate {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// true 开启 / false 关闭
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
    /// 设置/取消「代码更新通知」
    SetNotifyGitUpdate {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// true 开启 / false 关闭
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
    /// 设置/取消「Wiki 更新通知」
    SetNotifyWikiUpdate {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// true 开启 / false 关闭
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ReportCommands {
    /// 为一个或多个已登记项目生成日报/周报(调用 AI 并写入报告历史,消耗 AI 额度)
    Generate {
        /// 项目目录列表(逗号分隔或重复传入;必须已登记且未归档)
        #[arg(short = 'p', long, value_delimiter = ',', required = true, value_parser = crate::path_util::absolute_project_path)]
        project_directories: Vec<String>,
        /// 报告类型:daily 日报 / weekly 周报
        #[arg(long)]
        period_type: String,
        /// 起始日期 YYYY-MM-DD;缺省 daily=今天、weekly=6 天前
        #[arg(long)]
        date_from: Option<String>,
        /// 结束日期 YYYY-MM-DD;缺省今天
        #[arg(long)]
        date_to: Option<String>,
        /// 提交作者范围:all 全部(默认)/ me 仅当前 git 用户 / custom 指定作者
        #[arg(long)]
        author_mode: Option<String>,
        /// 指定作者(--author-mode custom):"姓名 <邮箱>"、"邮箱" 或 "姓名",可重复传入
        #[arg(long = "author", value_name = "AUTHOR")]
        authors: Vec<String>,
        /// 按作者分别生成:每位作者各一份报告(仅 --author-mode custom 生效)
        #[arg(long)]
        split_by_author: bool,
        /// 报告语言:zh-CN(默认)/ en-US
        #[arg(long)]
        language: Option<String>,
        /// 跳过 before_report / report_after Hook。默认与 GUI 一致执行报告 Hook:before_report 失败中止该项目生成并报错(hook_stage_blocked,退出 1);report_after 在成功落库后无头同步执行
        #[arg(long)]
        no_hooks: bool,
        /// 只把 result 截断为最多 4 KiB 预览(resultTruncated 标记是否截断);默认 stdout 返回完整正文
        #[arg(long)]
        preview: bool,
        /// 自定义预览字节上限 N(1..=8388608,隐含开启预览截断);默认不截断
        #[arg(long)]
        preview_max_bytes: Option<usize>,
        /// 只采集 Git 提交并按作者口径分组预览(dryRun: true + groups + expectedReportCount),不调 AI、不执行 Hook、不写库
        #[arg(long)]
        dry_run: bool,
    },
    /// 按项目/日期/类型/标签过滤并分页检索报告历史轻量摘要(不含 result 正文;正文用 history-get)
    HistoryList {
        /// 项目 id(与 -p 互斥)
        #[arg(long, conflicts_with = "project_directory")]
        project_id: Option<i64>,
        /// 已登记项目目录(与 --project-id 互斥)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 起始日期 YYYY-MM-DD(筛选报告区间 date_to >= 该日的记录)
        #[arg(long)]
        date_from: Option<String>,
        /// 结束日期 YYYY-MM-DD(筛选报告区间 date_from <= 该日的记录;不得早于 --date-from)
        #[arg(long)]
        date_to: Option<String>,
        /// 报告类型:daily 或 weekly
        #[arg(long, value_parser = ["daily", "weekly"])]
        period_type: Option<String>,
        /// 标签 id(匹配报告包含带该标签的项目)
        #[arg(long)]
        tag_id: Option<i64>,
        /// 每页条数 1..=500(默认 50)
        #[arg(long, default_value_t = 50)]
        limit: i64,
        /// 分页偏移 >= 0(默认 0)
        #[arg(long, default_value_t = 0)]
        offset: i64,
    },
    /// 查询单个已登记项目的候选提交作者(只读)
    Authors {
        /// 已登记项目目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 起始日期 YYYY-MM-DD(默认近 30 天,由后端默认窗口决定)
        #[arg(long)]
        date_from: Option<String>,
        /// 结束日期 YYYY-MM-DD(默认今天)
        #[arg(long)]
        date_to: Option<String>,
    },
    /// 将一条或多条报告导出为 Markdown 文件(原子写;默认不覆盖已有文件)
    HistoryExport {
        /// 报告历史 id,可重复传多个 --id 或逗号分隔(如 --id 1,2)
        #[arg(long = "id", value_name = "ID", required = true, value_delimiter = ',')]
        ids: Vec<i64>,
        /// 单个 id 时为输出文件路径(省略时写到当前目录默认文件名);多个 id 时为输出目录(默认当前目录),每个 id 各写一份
        #[arg(long)]
        file: Option<PathBuf>,
        /// 允许覆盖已存在的目标文件(默认拒绝并报 file_exists,退出 1)
        #[arg(long)]
        overwrite: bool,
        /// 导出模板语言与文件名前缀:zh-CN(默认)/ en-US;模板字段与 GUI buildReportExportMarkdown 对齐
        #[arg(long, default_value = "zh-CN")]
        language: String,
    },
    /// 导入外部 Markdown 日报或周报，不调用 AI，不采集提交。每次写入 1 条报告并默认投递 1 次报告通知(与定时报告一致:仅发往启用且订阅 report 事件的渠道,不受项目 git/wiki 通知开关影响,通知失败不影响落库与退出码 0);返回 JSON 在原 historyId/rangeLabel 外新增 notify:{attempted,sent,failed}(--no-notify 时三项均为 0)。报告先提交落库、释放全局写锁后再发 HTTP;若通知全败/部分失败仍退出 0 并在 JSON 的 message 字段提示,避免重复写入
    HistoryCreate {
        /// 已登记项目目录，可重复或逗号分隔
        #[arg(short = 'p', long, value_delimiter = ',', required = true, value_parser = crate::path_util::absolute_project_path)]
        project_directories: Vec<String>,
        #[arg(long, value_parser = ["daily", "weekly"])]
        period_type: String,
        /// 起始日期 YYYY-MM-DD，默认日报今天、周报六天前
        #[arg(long)]
        date_from: Option<String>,
        /// 结束日期 YYYY-MM-DD，默认今天
        #[arg(long)]
        date_to: Option<String>,
        #[arg(long, default_value = "zh-CN", value_parser = ["zh-CN", "en-US"])]
        language: String,
        /// 只写库不发通知(默认发送报告通知,受渠道 report 事件订阅与启用状态控制;批量导入历史报告时用 --no-notify 防刷屏)
        #[arg(long)]
        no_notify: bool,
        #[command(flatten)]
        body: ReportBody,
    },
    /// 仅替换报告正文，保留原有元数据和提交记录。默认不自动重发推送(避免小改正文就重复刷群),显式加 --notify 才按 history-create 相同渠道规则投递一次更新后的报告通知(结果同样在返回 JSON 的 notify:{attempted,sent,failed} 中,投递失败不影响落库与退出码)
    HistoryUpdate {
        #[arg(long)]
        id: i64,
        /// 更新后重发一次报告通知(默认不发)
        #[arg(long)]
        notify: bool,
        #[command(flatten)]
        body: ReportBody,
    },
    /// 读取单条报告详情(含 Markdown 正文与提交记录)
    HistoryGet {
        /// 报告历史 id(来自 project reports)
        #[arg(long)]
        id: i64,
    },
    /// 删除单条报告历史
    HistoryDelete {
        /// 报告历史 id
        #[arg(long)]
        id: i64,
    },
    /// 列出全部报告调度
    Schedules,
    /// 【全量覆盖警告】会删除未包含在文件中的其它调度;只改一条请用 report schedule-set
    SchedulesSave {
        /// 调度 JSON 文件路径(完整数组,结构同 schedules 输出;未列出的调度会被删除)
        #[arg(long)]
        file: String,
    },
    /// 在事务内按 id 原子 upsert 一条报告调度(不影响其它行;保留库内已有 last_run_at)。JSON 三选一
    ScheduleSet {
        /// 单条调度 JSON 文件(≤64 KiB)
        #[arg(long, required_unless_present_any = ["content", "stdin"], conflicts_with_all = ["content", "stdin"])]
        file: Option<String>,
        /// 单条调度 JSON 字符串(字段 camelCase:id/projectIds/timeOfDay 必填语义,reportType 默认 daily)
        #[arg(long, required_unless_present_any = ["file", "stdin"], conflicts_with_all = ["file", "stdin"])]
        content: Option<String>,
        /// 从 stdin 读取单条调度 JSON(≤64 KiB,拿写锁前读取)
        #[arg(long, required_unless_present_any = ["file", "content"], conflicts_with_all = ["file", "content"])]
        stdin: bool,
    },
    /// 在事务内按 id 删除单条报告调度,不动其它行;不存在默认报 schedule_not_found(退出 1)
    ScheduleDelete {
        /// 调度 id
        #[arg(long)]
        id: String,
        /// 不存在时也返回成功(deleted: false)
        #[arg(long)]
        if_exists: bool,
    },
    /// 无头立即执行一次调度(动态 workspace/tag 展开、调度日期口径、报告 Hook 落库与通知渠道投递),绝不拉起 GUI。默认即等待全部完成才返回
    ScheduleRun {
        /// 调度 id(不存在报 schedule_not_found,退出 1)
        #[arg(long)]
        id: String,
        /// 显式等待完成(当前默认即同步等待完成;保留该 flag 便于脚本表达意图)
        #[arg(long)]
        wait: bool,
    },
    /// 列出系统级调度(当前仅 git_update 后台检查)
    SystemSchedules,
    /// 保存系统级调度 git_update(同数据目录桌面端自动感知变更并唤醒 Git 检查循环,无需重启)
    SystemScheduleSave {
        /// true 开启 / false 关闭
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,
        /// 检查间隔(分钟,1-1440)
        #[arg(long)]
        interval_minutes: u64,
    },
}

#[derive(Debug, Subcommand)]
enum TagCommands {
    /// 列出全部标签
    List,
    /// 创建标签
    Create {
        /// 标签名
        #[arg(long)]
        name: String,
        /// 颜色(#RGB/#RRGGBB/#RRGGBBAA,缺省 #3b82f6)
        #[arg(long)]
        color: Option<String>,
    },
    /// 更新标签
    Update {
        /// 标签 id
        #[arg(long)]
        id: i64,
        /// 标签名
        #[arg(long)]
        name: String,
        /// 颜色(缺省 #3b82f6)
        #[arg(long)]
        color: Option<String>,
    },
    /// 删除标签(同时解除各项目绑定)
    Delete {
        /// 标签 id
        #[arg(long)]
        id: i64,
    },
    /// 全量覆盖项目的标签绑定(传空列表即清空)
    SetProject {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 标签 id 列表(逗号分隔或重复传入)
        #[arg(long, value_delimiter = ',')]
        tag_ids: Vec<i64>,
    },
}

#[derive(Debug, Subcommand)]
enum ScriptCommands {
    /// 列出项目登记的自定义命令
    List {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 新建自定义命令
    Create {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 命令名(项目内唯一)
        #[arg(long)]
        name: String,
        /// 命令内容(shell)
        #[arg(long)]
        command: String,
        /// 描述
        #[arg(long)]
        description: Option<String>,
        /// 图标名(可选)
        #[arg(long)]
        icon: Option<String>,
    },
    /// 更新自定义命令(全量提交 name/command)
    Update {
        /// 命令 id
        #[arg(long)]
        id: i64,
        /// 命令名
        #[arg(long)]
        name: String,
        /// 命令内容(shell)
        #[arg(long)]
        command: String,
        /// 描述
        #[arg(long)]
        description: Option<String>,
        /// 图标名
        #[arg(long)]
        icon: Option<String>,
    },
    /// 删除自定义命令(连带移除其常用标记)
    Delete {
        /// 命令 id
        #[arg(long)]
        id: i64,
    },
}

#[derive(Debug, Subcommand)]
enum PinCommands {
    /// 编辑卡片展示信息；省略保留，空串恢复默认，不更改命令内容
    Update {
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        #[arg(long)]
        id: i64,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        icon: Option<String>,
    },
    /// 重置卡片名称、简介和图标，保留排序
    Reset {
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        #[arg(long)]
        id: i64,
    },
    /// 按逗号分隔的全部卡片 ID 排序
    Reorder {
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        #[arg(long, value_delimiter = ',', required = true)]
        ids: Vec<i64>,
    },
    /// 列出常用命令标记(缺省列出全部项目)
    List {
        /// 限定单个项目(RepoMeow 登记目录)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 标记/取消标记常用命令
    Set {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 条目类型:packageScript/composeFile/composeService/composeAction/customCommand/javaBuild
        #[arg(long)]
        kind: String,
        /// 目标标识(如脚本名、compose 文件:服务名、自定义命令 id)
        #[arg(long)]
        target_key: String,
        /// true 标记 / false 取消
        #[arg(long, action = clap::ArgAction::Set)]
        pinned: bool,
        /// 展示名(--pinned true 标记时必填且非空;--pinned false 取消时忽略)
        #[arg(long)]
        label: Option<String>,
        /// 命令内容快照(--pinned true 标记时必填且非空;--pinned false 取消时忽略)
        #[arg(long)]
        command: Option<String>,
        /// 执行目录(可选)
        #[arg(long)]
        cwd: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum HiddenCommands {
    /// 列出项目的隐藏项
    List {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
    },
    /// 隐藏/取消隐藏条目
    Set {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 条目类型:packageFile/packageScript/composeFile/javaBuild
        #[arg(long)]
        kind: String,
        /// 目标标识
        #[arg(long)]
        target_key: String,
        /// true 隐藏 / false 取消隐藏
        #[arg(long, action = clap::ArgAction::Set)]
        hidden: bool,
    },
}

#[derive(Debug, Subcommand)]
enum AiCommands {
    /// 读取 AI 接入配置(含 apiKey 明文;文件缺失时自动播种;顶层额外返回 configHash)
    ConfigGet,
    /// 从 JSON 文件全量覆盖 AI 接入配置(结构同 config-get 输出;原子写)
    ConfigSave {
        /// 配置 JSON 文件路径
        #[arg(long)]
        file: String,
        /// 乐观并发保护:传 config-get 返回的 configHash;若配置已被外部修改则报 ai_config_conflict(退出码 1),不覆盖
        #[arg(long = "expected-hash")]
        expected_hash: Option<String>,
    },
    /// 单厂商原子 upsert(只替换/插入指定 id 的 provider,其余 provider 原样保留;写后同步 ai 写域)
    ProviderSet {
        #[command(flatten)]
        input: ProviderInput,
    },
    /// 按 id 原子删除单个 AI 厂商(引用它的 defaultModel/chat/taskModels 一并归一清理);写后同步 ai 写域
    ProviderDelete {
        /// 要删除的 provider id
        #[arg(long)]
        id: String,
    },
    /// 从 CC Switch 导入供应商(逐 id 原子合并,不覆盖非同名 provider;同名默认 skip,--overwrite 才更新)
    ImportCcSwitch {
        /// CC Switch 目录或 config.json / cc-switch.db 路径;缺省读 ~/.cc-switch(仅在显式不传 --path 时)
        #[arg(long)]
        path: Option<String>,
        /// 只预览将导入/跳过/覆盖的列表,不写入 ai-config.json
        #[arg(long)]
        dry_run: bool,
        /// 同名 provider 冲突时覆盖更新(默认跳过)
        #[arg(long)]
        overwrite: bool,
    },
    /// 内置厂商目录(含预置模型清单)
    BuiltinProviders,
    /// 列出可用模型(访问厂商 API,只读不写配置):缺省测默认模型所属厂商,传 --provider 测指定厂商
    Models {
        /// 指定 provider id(不存在时报 ai_provider_not_found,退出码 1)
        #[arg(long)]
        provider: Option<String>,
    },
    /// 测试模型连通性(只读不发配置):缺省测默认模型;--provider 测指定厂商;--model 需与 --provider 同用
    Test {
        /// 指定 provider id(缺省用全局默认模型配置)
        #[arg(long)]
        provider: Option<String>,
        /// 指定该厂商下要测的模型 id;必须与 --provider 一起使用(单独传报 invalid_arguments,退出码 2)
        #[arg(long, requires = "provider")]
        model: Option<String>,
    },
    /// AI 用量汇总(调用次数/token/耗时/按日按任务分布)
    UsageSummary,
    /// AI 用量明细日志(分页)
    UsageLog {
        /// 起始偏移,默认 0
        #[arg(long, default_value_t = 0)]
        offset: i64,
        /// 返回条数(1-200),默认 50
        #[arg(long)]
        limit: Option<i64>,
        /// 按任务类型过滤(如 report/wiki/chat/commit)
        #[arg(long)]
        task_type: Option<String>,
    },
    /// 清空 AI 用量日志
    UsageClear,
}

#[derive(Debug, Subcommand)]
enum PromptCommands {
    /// 读取用户自定义提示词(空串 = 使用内置默认)
    Get,
    /// 读取内置默认提示词模板
    Default,
    /// 从文件设置提示词;未指定项保持现状,--clear 将未指定项恢复默认
    Set {
        /// commit 提示词文件
        #[arg(long)]
        commit_file: Option<String>,
        /// report(日报)提示词文件
        #[arg(long)]
        report_file: Option<String>,
        /// report-weekly(周报)提示词文件
        #[arg(long)]
        report_weekly_file: Option<String>,
        /// 将本次未显式指定的提示词恢复默认
        #[arg(long)]
        clear: bool,
    },
}

/// `ai provider-set` 的单厂商 JSON 输入(--file / --content / --stdin 三选一且互斥)。
/// stdin 上限 64 KiB,在 `run_cli` 获取跨进程写锁之前预加载到 `resolved`。
#[derive(Debug, clap::Args)]
struct ProviderInput {
    /// 从 JSON 文件读取 AiProvider JSON(可含 id 字段,或配合 --id 指定)
    #[arg(
        long,
        required_unless_present_any = ["content", "stdin"],
        conflicts_with_all = ["content", "stdin"]
    )]
    file: Option<String>,
    /// 内联 AiProvider JSON 字符串(可含 id 字段,或配合 --id 指定)
    #[arg(
        long,
        required_unless_present_any = ["file", "stdin"],
        conflicts_with_all = ["file", "stdin"]
    )]
    content: Option<String>,
    /// 从标准输入读取 AiProvider JSON(最大 64 KiB)
    #[arg(long, conflicts_with_all = ["file", "content"])]
    stdin: bool,
    /// 目标 provider id;优先于 JSON 内的 id 字段
    #[arg(long)]
    id: Option<String>,
    #[arg(skip)]
    resolved: Option<String>,
}

impl ProviderInput {
    fn load(&mut self) -> Result<(), ToolFailure> {
        const MAX_PROVIDER_BYTES: usize = 64 * 1024;
        let raw = if self.stdin {
            read_stdin_limited(NOTIFY_STDIN_MAX_BYTES)?
        } else if let Some(file) = &self.file {
            let meta = std::fs::metadata(file).map_err(|error| {
                ToolFailure::new("invalid_arguments", "读取厂商 JSON 文件失败")
                    .with_detail(error.to_string())
            })?;
            if !meta.is_file() || meta.len() > MAX_PROVIDER_BYTES as u64 {
                return Err(ToolFailure::new(
                    "invalid_arguments",
                    format!("--file 必须是普通文件且不超过 {MAX_PROVIDER_BYTES} 字节"),
                ));
            }
            std::fs::read_to_string(file).map_err(|error| {
                ToolFailure::new("invalid_arguments", "读取厂商 JSON 文件失败")
                    .with_detail(error.to_string())
            })?
        } else {
            self.content.clone().unwrap_or_default()
        };
        if raw.trim().is_empty() {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "厂商 JSON 内容不能为空",
            ));
        }
        self.resolved = Some(raw);
        Ok(())
    }
}

#[derive(Debug, Subcommand)]
enum AccountCommands {
    /// 列出全部 DB 绑定的 Git 平台账号(token 只回显预览)
    List,
    /// 绑定账号(先调平台 API 验证 token,成功才落库;token 三选一来源)
    Add {
        /// 平台:github / gitee / gitlab
        #[arg(long)]
        provider: String,
        /// 账号备注名
        #[arg(long)]
        label: String,
        /// 访问令牌(注意:会留在 shell history 与进程 argv 中,敏感场景推荐 --token-stdin)
        #[arg(long, conflicts_with_all = ["token_stdin", "token_file"])]
        token: Option<String>,
        /// 从标准输入读取 token(最大 16 KiB,避免 token 进 shell history,推荐用于脚本/Agent)
        #[arg(long = "token-stdin", conflicts_with = "token_file")]
        token_stdin: bool,
        /// 从文件读取 token(最大 16 KiB UTF-8 普通文件,自动 trim 首尾空白)
        #[arg(long = "token-file")]
        token_file: Option<String>,
        /// GitLab 实例地址(gitlab 必填,如 https://gitlab.example.com)
        #[arg(long)]
        base_url: Option<String>,
    },
    /// 更新账号;三种 token 来源均缺省时保留原 token,token/实例地址变化时重新验证
    Update {
        /// 账号 id
        #[arg(long)]
        id: i64,
        /// 账号备注名
        #[arg(long)]
        label: String,
        /// GitLab 实例地址(仅 gitlab)
        #[arg(long)]
        base_url: Option<String>,
        /// 新访问令牌(缺省保留;直接传参有 shell history 泄露风险,优先 --token-stdin)
        #[arg(long, conflicts_with_all = ["token_stdin", "token_file"])]
        token: Option<String>,
        /// 从标准输入读取新 token(最大 16 KiB,空输入报错而非保留)
        #[arg(long = "token-stdin", conflicts_with = "token_file")]
        token_stdin: bool,
        /// 从文件读取新 token(最大 16 KiB UTF-8 普通文件,trim 后不能为空)
        #[arg(long = "token-file")]
        token_file: Option<String>,
    },
    /// 查询账号的远端仓库列表(复用 GUI list_account_repos;输出 RemoteRepo JSON,不含 token 明文)
    Repos {
        /// 账号 id(传 account list 的 id;0 表示 gh CLI 当前登录的虚拟账号)
        #[arg(long)]
        account: i64,
        /// 按 owner/组织名过滤(大小写不敏感精确匹配)
        #[arg(long)]
        owner: Option<String>,
        /// 每页条数(1-1000,默认 100)
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
        /// 页码(1 起,默认 1;分页在 owner 过滤与后端 updatedAt 倒序之后计算)
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        page: u32,
    },
    /// 只读探测 gh / glab 是否安装与登录(各 10 秒超时),并返回 settings.json 中虚拟账号开关状态
    CliStatus {
        /// 只探测指定 CLI(gh 或 glab);缺省两者都探测
        #[arg(long, value_parser = ["gh", "glab"])]
        provider: Option<String>,
    },
    /// 删除账号
    Remove {
        /// 账号 id
        #[arg(long)]
        id: i64,
    },
}

impl AccountCommands {
    /// 在拿跨进程写锁前完成 stdin / token-file 读取与三方互斥、非空校验;
    /// 成功后统一把 token 写回 `token` 字段(Update 未提供任何来源则保持 None 表示保留原 token)。
    fn load_token(&mut self) -> Result<(), ToolFailure> {
        let (is_add, token, token_stdin, token_file) = match self {
            Self::Add {
                token,
                token_stdin,
                token_file,
                ..
            } => (true, token, token_stdin, token_file),
            Self::Update {
                token,
                token_stdin,
                token_file,
                ..
            } => (false, token, token_stdin, token_file),
            _ => return Ok(()),
        };
        if *token_stdin {
            let raw = read_stdin_limited(TOKEN_STDIN_MAX_BYTES)?;
            *token = Some(account_tool::token_from_stdin(&raw)?);
            *token_stdin = false;
        } else if let Some(path) = token_file.take() {
            *token = Some(account_tool::token_from_file(&path)?);
        }
        if let Some(value) = token.as_ref() {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err(ToolFailure::new("invalid_arguments", "--token 不能为空"));
            }
            *token = Some(trimmed.to_string());
        } else if is_add {
            return Err(ToolFailure::new(
                "invalid_arguments",
                "account add 需通过 --token、--token-file 或 --token-stdin 之一提供 token",
            ));
        }
        Ok(())
    }
}

/// 桌面终端视图控制(经桌面 IPC,未运行会启动/唤醒桌面;与 service 操作同一批共享会话,不限制 kind)。
/// output 为桌面展示清洗后的文本快照;需要字节偏移增量日志请用无头的 service logs。
#[derive(Debug, Subcommand)]
enum TerminalCommands {
    /// 列出桌面应用内终端 Tab(-p 可限定项目)
    List {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 读取终端 Tab 当前输出缓冲(清理 PTY 控制字符)
    Output {
        /// 终端 Tab ID(来自 list)
        #[arg(long)]
        id: u64,
        /// 限定项目,防止误操作其他项目的同名 ID
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 向运行中的终端会话写入 PTY 输入(不限 kind,--enter 追加回车;未运行报 service_not_interactive 退出 1)
    Input {
        /// 终端 Tab ID(来自 list)
        #[arg(long)]
        id: u64,
        /// 限定项目,防止误输入其他项目的 Tab
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// 要写入的文本;传空字符串并配合 --enter 可仅发送回车
        #[arg(long)]
        text: String,
        /// 在文本后追加回车,用于提交命令或交互确认
        #[arg(long)]
        enter: bool,
    },
    /// 新建终端 Tab 并执行项目已有的 npm/自定义命令
    Create {
        #[command(subcommand)]
        command: TerminalCreateCommands,
    },
    /// 启动已停止/退出的 Tab(保留原 ID、命令与工作目录;运行中则不重复启动)
    Start {
        /// 终端 Tab ID(来自 list)
        #[arg(long)]
        id: u64,
        /// 限定项目
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 停止运行中的 Tab(Windows 下停止整棵进程树)
    Stop {
        /// 终端 Tab ID(来自 list)
        #[arg(long)]
        id: u64,
        /// 限定项目
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 无论当前状态如何都按原命令与工作目录重启 Tab
    Restart {
        /// 终端 Tab ID(来自 list)
        #[arg(long)]
        id: u64,
        /// 限定项目
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
}

/// 共享会话无头直连(直接读写本地 service runner/注册表,不启动桌面;与 terminal 操作同一批会话)。
#[derive(Debug, Subcommand)]
enum ServiceCommands {
    /// 确保服务在运行:运行中复用,已退出则沿用原 id 重启,不存在则创建
    Up {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 服务名(项目内共享标识;npm/custom 缺省取脚本/命令名)
        #[arg(long)]
        name: Option<String>,
        /// 启动 npm script(如 dev)
        #[arg(long)]
        npm: Option<String>,
        /// package.json 所在项目相对目录,根目录为 .
        #[arg(long)]
        package: Option<String>,
        /// 启动已登记的自定义命令(script list 的 id)
        #[arg(long)]
        custom: Option<i64>,
        /// 启动任意 shell 命令原文(需同时给 --name)
        #[arg(long)]
        command: Option<String>,
        /// 工作目录(项目相对或项目内绝对路径;缺省项目根)
        #[arg(long)]
        cwd: Option<String>,
        /// 展示名(缺省同 name)
        #[arg(long)]
        label: Option<String>,
        /// 显式 shell:cmd / powershell / gitbash / sh(缺省按平台)
        #[arg(long)]
        shell: Option<String>,
        /// 同名服务运行中但命令/目录不同时,允许替换并重启
        #[arg(long)]
        replace: bool,
    },
    /// 列出项目服务(缺省全部项目)
    List {
        /// 限定单个项目(RepoMeow 登记目录)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
    },
    /// 查看单个服务状态(含 generation/restarts/历史命令)
    Status {
        /// 服务 id(来自 service list / up)
        #[arg(long)]
        id: u64,
    },
    /// 读取服务日志(tail 与 offset 二选一)
    Logs {
        /// 服务 id
        #[arg(long)]
        id: u64,
        /// 返回最近 N 行
        #[arg(long)]
        tail: Option<usize>,
        /// 从指定字节偏移续读(与 --tail 二选一)
        #[arg(long)]
        offset: Option<u64>,
        /// 单次最多返回字节数(默认 256KB,上限同默认)
        #[arg(long)]
        max_bytes: Option<usize>,
    },
    /// 向运行中的 PTY 服务写入输入(--enter 追加回车)
    Input {
        /// 服务 id
        #[arg(long)]
        id: u64,
        /// 要写入的文本;传空字符串并配合 --enter 可仅发送回车
        #[arg(long)]
        text: String,
        /// 在文本后追加回车
        #[arg(long)]
        enter: bool,
    },
    /// 按原命令/目录重启:id 不变,输出重新计数
    Restart {
        /// 服务 id
        #[arg(long)]
        id: u64,
    },
    /// 停止服务(整棵进程树);id/历史保留
    Stop {
        /// 服务 id
        #[arg(long)]
        id: u64,
    },
    /// 查看服务命令历史(每次启动/重启一条)
    History {
        /// 服务 id
        #[arg(long)]
        id: u64,
        /// 最多返回条数(1-50)
        #[arg(long)]
        limit: Option<usize>,
    },
    /// 删除服务条目(运行中先停止)
    Remove {
        /// 服务 id
        #[arg(long)]
        id: u64,
    },
    /// 调整运行中 PTY 会话的终端尺寸(列×行,无头直连本地 runner)
    Resize {
        /// 会话 id(来自 service list / terminal list)
        #[arg(long)]
        id: u64,
        /// 列数(1..=1000)
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..=1000))]
        cols: u16,
        /// 行数(1..=1000)
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..=1000))]
        rows: u16,
    },
    /// 修改会话展示名 label(不影响服务身份 name 与运行状态,重启后保留;GUI 轮询可见)
    Rename {
        /// 会话 id(来自 service list / terminal list)
        #[arg(long)]
        id: u64,
        /// 新展示名(trim 后非空,最长 120 字符)
        #[arg(long, visible_alias = "label")]
        name: String,
    },
}

#[derive(Debug, Subcommand)]
enum TerminalCreateCommands {
    /// 执行已发现的 npm script
    Npm {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// script 名称,如 dev
        #[arg(long)]
        name: String,
        /// package.json 所在项目相对目录,根目录为 .
        #[arg(long, default_value = ".")]
        package: String,
    },
    /// 执行已登记的自定义命令(id 来自 script list)
    Custom {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 自定义命令 ID
        #[arg(long)]
        id: i64,
    },
    /// 新建交互式 Shell 会话 Tab(会启动/唤醒桌面应用,在桌面终端面板展示)
    Shell {
        /// RepoMeow 中项目登记使用的目录(缺省取当前工作目录,须已登记未归档)
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: Option<String>,
        /// Shell 类型(Windows:cmd / powershell / gitbash;缺省按应用设置的默认 shell)
        #[arg(long)]
        shell: Option<String>,
        /// 可选页签展示名(缺省按 Shell 1 / Shell 2 自动编号)
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum FileCommands {
    /// 列出项目目录下一层条目(文件/文件夹)
    List {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 项目内子目录(缺省根目录)
        #[arg(long)]
        dir: Option<String>,
    },
    /// 按文件名模糊搜索项目文件
    Search {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 搜索关键词
        #[arg(short, long)]
        query: String,
        /// 返回条数上限
        #[arg(long)]
        limit: Option<u32>,
    },
    /// 全文搜索项目文本内容
    SearchText {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 搜索内容
        #[arg(short, long)]
        query: String,
        /// 区分大小写
        #[arg(long)]
        case_sensitive: bool,
        /// 全词匹配
        #[arg(long)]
        whole_word: bool,
        /// 正则表达式
        #[arg(long)]
        regex: bool,
        /// 包含 glob(如 src/**、*.ts,逗号分隔)
        #[arg(long)]
        include: Option<String>,
        /// 排除 glob
        #[arg(long)]
        exclude: Option<String>,
    },
    /// 写入项目内文本文件(创建或覆盖;上限 512KB,父目录必须已存在)。脚本并发改写时建议带 --expected-content 或 --expected-file 防误覆盖
    Save {
        /// RepoMeow 中项目登记使用的目录
        #[arg(short = 'p', long, value_parser = crate::path_util::absolute_project_path)]
        project_directory: String,
        /// 项目内相对路径(/ 分隔)
        #[arg(long)]
        path: String,
        #[command(flatten)]
        source: file_tool::FileSaveSource,
        /// 乐观锁期望原文:目标文件当前内容须与该文本完全一致才写入(与 --expected-file 二选一;不一致报 save_source_changed 退出 1)
        #[arg(long, conflicts_with = "expected_file")]
        expected_content: Option<String>,
        /// 乐观锁期望原文文件(UTF-8,≤512KiB,与 --expected-content 二选一)
        #[arg(long)]
        expected_file: Option<std::path::PathBuf>,
    },
}

/// CLI 首参数白名单:命中即进入 CLI 模式。
fn is_cli_head(arg: &str) -> bool {
    arg == crate::service::RUNNER_ARG
        || matches!(
            arg,
            "wiki"
                | "project"
                | "workspace"
                | "report"
                | "tag"
                | "script"
                | "hook"
                | "notify"
                | "pin"
                | "hidden"
                | "resource"
                | "ai"
                | "prompt"
                | "account"
                | "file"
                | "terminal"
                | "service"
                | "cli"
                | "settings"
                | "toolchain"
                | "jdk"
                | "chat"
                | "-h"
                | "--help"
                | "-V"
                | "--version"
        )
}

/// 判断是否应以 CLI 模式运行(在 Tauri 初始化前调用)。
pub fn is_cli_mode() -> bool {
    env::args_os()
        .nth(1)
        .and_then(|arg| arg.into_string().ok())
        .is_some_and(|arg| is_cli_head(&arg))
}

/// 内部 runner 参数:首个参数为 `__service-runner` 时返回 spec 文件路径。
fn runner_spec_arg() -> Option<String> {
    let mut args = env::args_os().skip(1);
    let head = args.next()?;
    if head == std::ffi::OsStr::new(crate::service::RUNNER_ARG) {
        args.next()?.into_string().ok()
    } else {
        None
    }
}

/// 以 CLI 模式执行并返回进程退出码。
pub fn run_cli_blocking() -> i32 {
    // runner 不初始化 tokio、不附加父控制台、不输出 JSON:它只负责拉起命令并写日志。
    if let Some(spec_path) = runner_spec_arg() {
        return crate::service::run_hidden_runner(&spec_path);
    }
    #[cfg(windows)]
    attach_parent_console();
    // Windows 主线程默认栈仅 1 MiB,debug 下大型 async 状态机(wiki 生成/更新等)会栈溢出;
    // 在显式 16 MiB 栈的工作线程内创建并驱动运行时。
    let worker = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())?;
            Ok::<i32, String>(runtime.block_on(run_cli()))
        });
    match worker {
        Ok(handle) => match handle.join() {
            Ok(Ok(code)) => code,
            Ok(Err(detail)) => {
                eprintln!(
                    "{}",
                    json!({"code": "runtime_init_failed", "message": "初始化 CLI 运行时失败", "detail": detail})
                );
                1
            }
            Err(_) => 1,
        },
        Err(error) => {
            eprintln!(
                "{}",
                json!({"code": "runtime_init_failed", "message": "启动 CLI 工作线程失败", "detail": error.to_string()})
            );
            1
        }
    }
}

/// release 为 windows_subsystem="windows" 的 GUI 进程,默认无控制台;
/// 附加到父进程控制台使终端内可见输出(输出被管道重定向时本就可写,不受影响)。
#[cfg(windows)]
fn attach_parent_console() {
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
}

/// 帮助与版本保留文本输出;参数解析失败遵循 CLI 的 JSON 错误协议。
fn format_parse_error(error: clap::Error) -> (i32, String) {
    let exit_code = error.exit_code();
    let output = if exit_code == 0 {
        error.to_string()
    } else {
        ToolFailure::new("invalid_arguments", "CLI 参数无效")
            .with_detail(error.to_string())
            .to_json()
            .to_string()
    };
    (exit_code, output)
}

async fn run_cli() -> i32 {
    let mut cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let (exit_code, output) = format_parse_error(error);
            if exit_code == 0 {
                print!("{output}");
            } else {
                eprintln!("{output}");
            }
            return exit_code;
        }
    };
    // 在获取跨进程写锁前读完正文，避免等待管道 EOF 时阻塞其他命令。
    if let Commands::Report(
        ReportCommands::HistoryCreate { body, .. } | ReportCommands::HistoryUpdate { body, .. },
    ) = &mut cli.command
    {
        if let Err(error) = body.load() {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    if let Commands::Report(ReportCommands::ScheduleSet { content, stdin, .. }) = &mut cli.command {
        if *stdin {
            match util::read_stdin_limited(report_tool::SCHEDULE_STDIN_MAX_BYTES) {
                Ok(raw) => {
                    *content = Some(raw);
                    *stdin = false;
                }
                Err(error) => {
                    eprintln!("{}", error.to_json());
                    return failure_exit_code(&error);
                }
            }
        }
    }
    if let Commands::Notify(command) = &mut cli.command {
        if let Err(error) = command.load_input() {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    if let Commands::File(FileCommands::Save {
        source,
        expected_content,
        expected_file,
        ..
    }) = &mut cli.command
    {
        let preloaded = source
            .preload()
            .and_then(|()| preload_expected(expected_content, expected_file));
        if let Err(error) = preloaded {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    // account token(stdin/file)与 provider-set JSON 同样在拿写锁前预加载并校验。
    if let Commands::Account(command) = &mut cli.command {
        if let Err(error) = command.load_token() {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    if let Commands::Ai(AiCommands::ProviderSet { input, .. }) = &mut cli.command {
        if let Err(error) = input.load() {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    if let Commands::Resource(command) = &mut cli.command {
        if let Err(error) = resource_tool::preload(command) {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    // settings set 的 stdin / --patch-file 同样在拿跨进程写锁前读完并校验 JSON 语法。
    if let Commands::Settings(settings_tool::SettingsCommands::Set { patch }) = &mut cli.command {
        if let Err(error) = patch.load() {
            eprintln!("{}", error.to_json());
            return failure_exit_code(&error);
        }
    }
    if let Commands::Chat(ChatCommands::Send {
        stdin: true,
        message,
        ..
    }) = &mut cli.command
    {
        match chat_tool::load_chat_stdin_message() {
            Ok(text) => *message = Some(text),
            Err(error) => {
                eprintln!("{}", error.to_json());
                return failure_exit_code(&error);
            }
        }
    }
    let domains = write_domains(&cli.command);
    let lock_mode = lock_policy::lock_mode_for_command(&cli.command);
    let guard = if domains.is_empty() {
        Ok(None)
    } else {
        repomeow_data_root().and_then(|root| {
            let result = match lock_mode {
                lock_policy::LockMode::Exclusive => {
                    crate::data_sync::begin_write(&root, domains).map(Some)
                }
                lock_policy::LockMode::ShortTransactionOnly => {
                    crate::data_sync::publish_write_intent(&root, domains).map(|()| None)
                }
            };
            result.map_err(|error| {
                ToolFailure::new("data_sync_failed", "准备数据同步失败")
                    .with_detail(error.to_string())
            })
        })
    };
    let _guard = match guard {
        Ok(guard) => guard,
        Err(failure) => {
            eprintln!("{}", failure.to_json());
            return failure_exit_code(&failure);
        }
    };
    let chat_jsonl = matches!(
        &cli.command,
        Commands::Chat(ChatCommands::Send { jsonl: true, .. })
    );
    match dispatch(cli.command).await {
        Ok(value) => {
            if !chat_jsonl {
                println!("{value}");
            }
            0
        }
        Err(failure) => {
            eprintln!("{}", failure.to_json());
            failure_exit_code(&failure)
        }
    }
}

/// 统一退出码契约:`invalid_arguments` 恒为 2(含运行时正文/stdin 校验),其余错误为 1。
fn failure_exit_code(failure: &ToolFailure) -> i32 {
    if failure.code == "invalid_arguments" {
        2
    } else {
        1
    }
}

// Keep read commands quiet; mutations invalidate every cache they can affect.
fn write_domains(command: &Commands) -> &'static [&'static str] {
    match command {
        Commands::Project(
            ProjectCommands::ReadFile { .. }
            | ProjectCommands::Reports { .. }
            | ProjectCommands::Assets { .. }
            | ProjectCommands::Commands { .. }
            | ProjectCommands::List { .. }
            | ProjectCommands::Visits
            | ProjectCommands::Get { .. },
        ) => &[],
        Commands::Notify(
            NotifyCommands::Kinds
            | NotifyCommands::Events
            | NotifyCommands::List
            | NotifyCommands::Get { .. }
            | NotifyCommands::Log { .. },
        ) => &[],
        Commands::Notify(_) => &["notify"],
        Commands::Project(
            ProjectCommands::SetNotifyGitUpdate { .. }
            | ProjectCommands::SetNotifyWikiUpdate { .. },
        ) => &["project"],
        Commands::Project(_) => &[
            "project", "tag", "script", "pin", "hidden", "report", "wiki",
        ],
        Commands::Wiki(
            WikiCommands::Generate { .. }
            | WikiCommands::Update { .. }
            | WikiCommands::RegeneratePage { .. },
        ) => &["wiki", "ai"],
        Commands::Wiki(WikiCommands::ConfigSet { .. } | WikiCommands::Delete { .. }) => &["wiki"],
        Commands::Report(
            ReportCommands::HistoryCreate { .. } | ReportCommands::HistoryUpdate { .. },
        ) => &["report"],
        Commands::Report(
            ReportCommands::Generate { .. }
            | ReportCommands::HistoryDelete { .. }
            | ReportCommands::SchedulesSave { .. }
            | ReportCommands::ScheduleSet { .. }
            | ReportCommands::ScheduleDelete { .. }
            | ReportCommands::ScheduleRun { .. }
            | ReportCommands::SystemScheduleSave { .. },
        ) => &["report", "ai"],
        Commands::Workspace(WorkspaceCommands::List) => &[],
        Commands::Workspace(_) => &["workbench"],
        Commands::Tag(TagCommands::List) => &[],
        Commands::Tag(_) => &["tag", "project"],
        Commands::Script(ScriptCommands::List { .. }) => &[],
        Commands::Script(_) => &["script", "pin"],
        Commands::Hook(
            HookCommands::Save { .. }
            | HookCommands::Update { .. }
            | HookCommands::Reorder { .. }
            | HookCommands::ClearRuns { .. }
            | HookCommands::Delete { .. }
            | HookCommands::SetEnabled { .. },
        ) => &["script"],
        Commands::Pin(PinCommands::List { .. }) => &[],
        Commands::Pin(_) => &["pin"],
        Commands::Hidden(HiddenCommands::Set { .. }) => &["hidden"],
        // models/test 为纯只读探测,不拿写锁也不触发 GUI 失效;配置/厂商写操作声明 ai 域。
        Commands::Resource(command) => match command {
            resource_tool::ResourceCommands::Skill(
                resource_tool::SkillCommands::List
                | resource_tool::SkillCommands::Groups
                | resource_tool::SkillCommands::Get { .. }
                | resource_tool::SkillCommands::Read { .. }
                | resource_tool::SkillCommands::Files { .. }
                | resource_tool::SkillCommands::ReadFile { .. },
            )
            | resource_tool::ResourceCommands::Mcp(
                resource_tool::McpCommands::List | resource_tool::McpCommands::Get { .. },
            )
            | resource_tool::ResourceCommands::Project { action: None, .. }
            | resource_tool::ResourceCommands::Global { action: None, .. } => &[],
            resource_tool::ResourceCommands::Project {
                action: Some(_), ..
            }
            | resource_tool::ResourceCommands::Global {
                action: Some(_), ..
            } => &["project-ai", "resource"],
            _ => &["resource"],
        },
        Commands::Cli(cli_tool::CliToolCommands::InstallSkill { .. }) => &["resource"],
        Commands::Ai(
            AiCommands::ConfigGet
            | AiCommands::Models { .. }
            | AiCommands::Test { .. }
            | AiCommands::UsageSummary
            | AiCommands::UsageLog { .. }
            | AiCommands::BuiltinProviders,
        ) => &[],
        Commands::Ai(
            AiCommands::ConfigSave { .. }
            | AiCommands::ProviderSet { .. }
            | AiCommands::ProviderDelete { .. }
            | AiCommands::ImportCcSwitch { .. }
            | AiCommands::UsageClear,
        ) => &["ai"],
        Commands::Prompt(PromptCommands::Set { .. }) => &["prompt"],
        Commands::Account(
            AccountCommands::Add { .. }
            | AccountCommands::Update { .. }
            | AccountCommands::Remove { .. },
        ) => &["account"],
        Commands::File(FileCommands::Save { .. }) => &["file", "script", "wiki"],
        Commands::Settings(settings_tool::SettingsCommands::Set { .. }) => &["settings"],
        Commands::Settings(settings_tool::SettingsCommands::Get { .. })
        | Commands::Toolchain(_)
        | Commands::Jdk(_) => &[],
        // chat 会话历史由 SQLite 事务保证跨进程原子性;不声明写域以避免长回合持有全局写锁。
        Commands::Chat(_) => &[],
        _ => &[],
    }
}

/// 同步工具实现(子进程/文件 IO)统一丢到 blocking 线程池执行。
async fn blocking_tool<F>(fail_message: &'static str, op: F) -> Result<Value, ToolFailure>
where
    F: FnOnce() -> Result<Value, ToolFailure> + Send + 'static,
{
    tokio::task::spawn_blocking(op).await.map_err(|error| {
        ToolFailure::new("task_failed", fail_message).with_detail(error.to_string())
    })?
}

async fn dispatch(command: Commands) -> Result<Value, ToolFailure> {
    match command {
        Commands::Wiki(WikiCommands::Dir { project_directory }) => Ok(json!(
            get_wiki_directory_impl(GetWikiDirectoryInput { project_directory }, None)?
        )),
        Commands::Wiki(WikiCommands::Pages { project_directory }) => Ok(json!(
            list_wiki_pages_impl(ProjectDirectoryInput { project_directory }, None)?
        )),
        Commands::Wiki(WikiCommands::Read {
            project_directory,
            page_id,
            offset_bytes,
            max_bytes,
        }) => read_wiki_page_impl(
            ReadWikiPageInput {
                project_directory,
                page_id,
            },
            offset_bytes,
            max_bytes,
            None,
        ),
        Commands::Wiki(WikiCommands::Generate {
            project_directory,
            language,
            concurrency,
        }) => generate_wiki_impl(project_directory, language, concurrency, None).await,
        Commands::Wiki(WikiCommands::Update {
            project_directory,
            language,
            fallback_regenerate,
            no_hooks,
        }) => {
            update_wiki_impl(
                project_directory,
                language,
                fallback_regenerate,
                no_hooks,
                None,
            )
            .await
        }
        Commands::Wiki(WikiCommands::RegeneratePage {
            project_directory,
            page_id,
            language,
        }) => regenerate_page_wiki_impl(project_directory, page_id, language, None).await,
        Commands::Project(ProjectCommands::ReadFile {
            project_directory,
            path,
            offset_line,
            max_lines,
        }) => Ok(json!(read_project_file_impl(ReadProjectFileInput {
            project_directory,
            path,
            offset_line,
            max_lines,
        })?)),
        Commands::Project(ProjectCommands::Reports {
            project_directory,
            limit,
            offset,
        }) => list_reports_page_impl(
            ListReportsInput {
                project_directory,
                limit,
            },
            offset,
            None,
        ),
        Commands::Project(ProjectCommands::Assets {
            project_directory,
            kind,
        }) => list_project_assets_impl(&project_directory, kind).await,
        Commands::Project(ProjectCommands::Commands { project_directory }) => {
            list_custom_commands_impl(ProjectDirectoryInput { project_directory }, None)
        }
        Commands::Report(ReportCommands::Generate {
            project_directories,
            period_type,
            date_from,
            date_to,
            author_mode,
            authors,
            split_by_author,
            language,
            no_hooks,
            preview,
            preview_max_bytes,
            dry_run,
        }) => {
            generate_report_with_options_impl(
                GenerateReportInput {
                    project_directories,
                    period_type,
                    date_from,
                    date_to,
                    author_mode,
                    authors,
                    split_by_author,
                    language,
                },
                None,
                GenerateReportOptions {
                    run_hooks: !no_hooks,
                    preview,
                    preview_max_bytes,
                    dry_run,
                },
            )
            .await
        }
        // ── Wiki 管理 ───────────────────────────────────────────────
        Commands::Wiki(WikiCommands::ConfigGet { project_directory }) => {
            wiki_config_get_impl(&project_directory, None)
        }
        Commands::Wiki(WikiCommands::ConfigSet {
            project_directory,
            model,
            thinking,
            concurrency,
            reset_unspecified,
        }) => wiki_config_set_impl(
            &project_directory,
            model,
            thinking,
            concurrency,
            reset_unspecified,
            None,
        ),
        Commands::Wiki(WikiCommands::Delete { project_directory }) => {
            delete_wiki_impl(&project_directory, None)
        }
        // ── 首页工作空间 ──────────────────────────────────────────────
        Commands::Workspace(WorkspaceCommands::List) => list_workspaces_impl(None),
        Commands::Workspace(WorkspaceCommands::Set {
            id,
            name,
            project_directories,
        }) => save_workspace_impl(id, &name, &project_directories, None),
        Commands::Workspace(WorkspaceCommands::Delete { id }) => delete_workspace_impl(&id, None),
        // ── 项目登记管理 ─────────────────────────────────────────────
        Commands::Project(ProjectCommands::List { archived }) => list_projects_impl(archived, None),
        Commands::Project(ProjectCommands::Visits) => list_project_visits_impl(None),
        Commands::Project(ProjectCommands::Get { project_directory }) => {
            get_project_impl(ProjectDirectoryInput { project_directory }, None)
        }
        Commands::Project(ProjectCommands::Add {
            project_directory,
            name,
            description,
        }) => add_project_impl(&project_directory, name, description, None),
        Commands::Project(ProjectCommands::Update {
            project_directory,
            name,
            description,
        }) => update_project_impl(&project_directory, name, description, None),
        Commands::Project(ProjectCommands::Archive { project_directory }) => {
            set_project_archived_impl(&project_directory, true, None)
        }
        Commands::Project(ProjectCommands::Unarchive { project_directory }) => {
            set_project_archived_impl(&project_directory, false, None)
        }
        Commands::Project(ProjectCommands::Delete { project_directory }) => {
            delete_project_impl(&project_directory, None)
        }
        Commands::Project(ProjectCommands::SetFavorite {
            project_directory,
            enabled,
        }) => set_project_flag_impl(&project_directory, "favorite", enabled, None),
        Commands::Project(ProjectCommands::SetAutoPull {
            project_directory,
            enabled,
        }) => set_project_flag_impl(&project_directory, "autoPull", enabled, None),
        Commands::Project(ProjectCommands::SetWikiAutoUpdate {
            project_directory,
            enabled,
        }) => set_project_flag_impl(&project_directory, "wikiAutoUpdate", enabled, None),
        // ── 报告历史与调度 ───────────────────────────────────────────
        Commands::Report(ReportCommands::HistoryCreate {
            project_directories,
            period_type,
            date_from,
            date_to,
            language,
            no_notify,
            body,
        }) => {
            create_report_impl(
                GenerateReportInput {
                    project_directories,
                    period_type,
                    date_from,
                    date_to,
                    language: Some(language),
                    author_mode: None,
                    authors: vec![],
                    split_by_author: false,
                },
                body.text()?,
                no_notify,
            )
            .await
        }
        Commands::Report(ReportCommands::HistoryUpdate { id, body, notify }) => {
            update_report_impl(id, body.text()?, notify).await
        }
        Commands::Report(ReportCommands::HistoryGet { id }) => get_report_impl(id, None),
        Commands::Report(ReportCommands::HistoryDelete { id }) => delete_report_impl(id, None),
        Commands::Report(ReportCommands::Schedules) => list_schedules_impl(None),
        Commands::Report(ReportCommands::SchedulesSave { file }) => {
            save_schedules_impl(&file, None)
        }
        Commands::Report(ReportCommands::HistoryList {
            project_id,
            project_directory,
            date_from,
            date_to,
            period_type,
            tag_id,
            limit,
            offset,
        }) => list_history_filtered_impl(
            project_id,
            project_directory.as_deref(),
            date_from,
            date_to,
            period_type,
            tag_id,
            limit,
            offset,
            None,
        ),
        Commands::Report(ReportCommands::Authors {
            project_directory,
            date_from,
            date_to,
        }) => report_authors_impl(&project_directory, date_from, date_to, None).await,
        Commands::Report(ReportCommands::HistoryExport {
            ids,
            file,
            overwrite,
            language,
        }) => export_report_history_impl(&ids, file.as_deref(), overwrite, &language, None),
        Commands::Report(ReportCommands::ScheduleSet {
            file,
            content,
            stdin,
        }) => upsert_schedule_single_impl(file.as_deref(), content, stdin, None),
        Commands::Report(ReportCommands::ScheduleDelete { id, if_exists }) => {
            delete_schedule_single_impl(&id, if_exists, None)
        }
        Commands::Report(ReportCommands::ScheduleRun { id, wait: _ }) => {
            run_schedule_now_impl(&id, None).await
        }
        Commands::Report(ReportCommands::SystemSchedules) => list_system_schedules_impl(None),
        Commands::Report(ReportCommands::SystemScheduleSave {
            enabled,
            interval_minutes,
        }) => save_system_schedule_impl(enabled, interval_minutes, None),
        // ── 标签 ────────────────────────────────────────────────────
        Commands::Tag(TagCommands::List) => list_tags_impl(None),
        Commands::Tag(TagCommands::Create { name, color }) => {
            create_tag_impl(&name, color.as_deref(), None)
        }
        Commands::Tag(TagCommands::Update { id, name, color }) => {
            update_tag_impl(id, &name, color.as_deref(), None)
        }
        Commands::Tag(TagCommands::Delete { id }) => delete_tag_impl(id, None),
        Commands::Tag(TagCommands::SetProject {
            project_directory,
            tag_ids,
        }) => set_project_tags_impl(&project_directory, tag_ids, None),
        // ── 自定义命令 ───────────────────────────────────────────────
        Commands::Script(ScriptCommands::List { project_directory }) => {
            list_custom_commands_impl(ProjectDirectoryInput { project_directory }, None)
        }
        Commands::Script(ScriptCommands::Create {
            project_directory,
            name,
            command,
            description,
            icon,
        }) => create_command_impl(
            &project_directory,
            &name,
            &command,
            description.as_deref(),
            icon.as_deref(),
            None,
        ),
        Commands::Script(ScriptCommands::Update {
            id,
            name,
            command,
            description,
            icon,
        }) => update_command_impl(
            id,
            &name,
            &command,
            description.as_deref(),
            icon.as_deref(),
            None,
        ),
        Commands::Script(ScriptCommands::Delete { id }) => delete_command_impl(id, None),
        // ── 常用命令标记 / 隐藏项 ─────────────────────────────────────
        Commands::Pin(PinCommands::Update {
            project_directory,
            id,
            name,
            description,
            icon,
        }) => change_card_impl(
            &project_directory,
            CardChange::Update {
                id,
                name,
                description,
                icon,
            },
            None,
        ),
        Commands::Pin(PinCommands::Reset {
            project_directory,
            id,
        }) => change_card_impl(&project_directory, CardChange::Reset { id }, None),
        Commands::Pin(PinCommands::Reorder {
            project_directory,
            ids,
        }) => change_card_impl(&project_directory, CardChange::Reorder { ids }, None),
        Commands::Pin(PinCommands::List { project_directory }) => {
            list_pins_impl(project_directory.as_deref(), None)
        }
        Commands::Pin(PinCommands::Set {
            project_directory,
            kind,
            target_key,
            pinned,
            label,
            command,
            cwd,
        }) => set_pin_impl(
            &project_directory,
            &kind,
            &target_key,
            pinned,
            label.as_deref(),
            command.as_deref(),
            cwd.as_deref(),
            None,
        ),
        Commands::Hidden(HiddenCommands::List { project_directory }) => {
            list_hidden_impl(&project_directory, None)
        }
        Commands::Hidden(HiddenCommands::Set {
            project_directory,
            kind,
            target_key,
            hidden,
        }) => set_hidden_impl(&project_directory, &kind, &target_key, hidden, None),
        // ── AI 配置 / 用量 / 提示词 ───────────────────────────────────
        Commands::Resource(command) => {
            blocking_tool("AI 资源操作失败", move || resource_tool::run(command)).await
        }
        Commands::Cli(command) => {
            blocking_tool("CLI 工具操作失败", move || cli_tool::run(command)).await
        }
        Commands::Ai(AiCommands::ConfigGet) => ai_config_get_impl(None),
        Commands::Ai(AiCommands::ConfigSave {
            file,
            expected_hash,
        }) => ai_config_save_impl(&file, expected_hash.as_deref(), None),
        Commands::Ai(AiCommands::ProviderSet { input }) => ai_provider_set_impl(
            input.resolved.as_deref().unwrap_or_default(),
            input.id.as_deref(),
            None,
        ),
        Commands::Ai(AiCommands::ProviderDelete { id }) => ai_provider_delete_impl(&id, None),
        Commands::Ai(AiCommands::ImportCcSwitch {
            path,
            dry_run,
            overwrite,
        }) => ai_import_cc_switch_impl(path.as_deref(), dry_run, overwrite, None),
        Commands::Ai(AiCommands::BuiltinProviders) => ai_builtin_providers_impl(),
        Commands::Ai(AiCommands::Models { provider }) => {
            ai_models_impl(provider.as_deref(), None).await
        }
        Commands::Ai(AiCommands::Test { provider, model }) => {
            ai_test_impl(provider.as_deref(), model.as_deref(), None).await
        }
        Commands::Ai(AiCommands::UsageSummary) => ai_usage_summary_impl(None),
        Commands::Ai(AiCommands::UsageLog {
            offset,
            limit,
            task_type,
        }) => ai_usage_log_impl(
            offset,
            limit.unwrap_or(50).clamp(1, 200),
            task_type.as_deref(),
            None,
        ),
        Commands::Ai(AiCommands::UsageClear) => ai_usage_clear_impl(None),
        Commands::Prompt(PromptCommands::Get) => prompts_get_impl(None),
        Commands::Prompt(PromptCommands::Default) => prompts_default_impl(),
        Commands::Prompt(PromptCommands::Set {
            commit_file,
            report_file,
            report_weekly_file,
            clear,
        }) => prompts_set_impl(
            commit_file.as_deref(),
            report_file.as_deref(),
            report_weekly_file.as_deref(),
            clear,
            None,
        ),
        // ── Git 账号 ─────────────────────────────────────────────────
        Commands::Account(AccountCommands::List) => list_accounts_impl(None),
        Commands::Account(AccountCommands::Add {
            provider,
            label,
            token,
            base_url,
            ..
        }) => {
            add_account_impl(
                &provider,
                &label,
                base_url.as_deref(),
                token.as_deref().unwrap_or(""),
                None,
            )
            .await
        }
        Commands::Account(AccountCommands::Update {
            id,
            label,
            base_url,
            token,
            ..
        }) => update_account_impl(id, &label, base_url.as_deref(), token.as_deref(), None).await,
        Commands::Account(AccountCommands::Repos {
            account,
            owner,
            limit,
            page,
        }) => list_account_repos_impl(account, owner.as_deref(), limit, page, None).await,
        Commands::Account(AccountCommands::CliStatus { provider }) => {
            account_cli_status_impl(provider.as_deref(), None).await
        }
        Commands::Account(AccountCommands::Remove { id }) => remove_account_impl(id, None),
        // ── 项目服务(无头 runner)────────────────────────────────────
        Commands::Service(ServiceCommands::Up {
            project_directory,
            name,
            npm,
            package,
            custom,
            command,
            cwd,
            label,
            shell,
            replace,
        }) => {
            blocking_tool("启动项目服务任务失败", move || {
                service_tool::up_impl(
                    &project_directory,
                    name,
                    npm,
                    package,
                    custom,
                    command,
                    cwd,
                    label,
                    shell,
                    replace,
                )
            })
            .await
        }
        Commands::Service(ServiceCommands::List { project_directory }) => {
            service_tool::list_impl(project_directory.as_deref())
        }
        Commands::Service(ServiceCommands::Status { id }) => service_tool::status_impl(id),
        Commands::Service(ServiceCommands::Logs {
            id,
            tail,
            offset,
            max_bytes,
        }) => service_tool::logs_impl(id, tail, offset, max_bytes),
        Commands::Service(ServiceCommands::Input { id, text, enter }) => {
            service_tool::input_impl(id, &text, enter)
        }
        Commands::Service(ServiceCommands::Restart { id }) => {
            blocking_tool("重启项目服务任务失败", move || {
                service_tool::restart_impl(id)
            })
            .await
        }
        Commands::Service(ServiceCommands::Stop { id }) => service_tool::stop_impl(id),
        Commands::Service(ServiceCommands::History { id, limit }) => {
            service_tool::history_impl(id, limit)
        }
        Commands::Service(ServiceCommands::Remove { id }) => service_tool::remove_impl(id),
        Commands::Service(ServiceCommands::Resize { id, cols, rows }) => {
            service_tool::resize_impl(id, cols, rows)
        }
        Commands::Service(ServiceCommands::Rename { id, name }) => {
            service_tool::rename_impl(id, &name)
        }
        // ── 项目文件 / 桌面终端 ───────────────────────────────────────
        Commands::Terminal(command) => terminal_tool::execute(command).await,
        Commands::Notify(command) => notify_tool::execute(command).await,
        Commands::Project(ProjectCommands::SetNotifyGitUpdate {
            project_directory,
            enabled,
        }) => set_project_flag_impl(&project_directory, "notifyGitUpdate", enabled, None),
        Commands::Project(ProjectCommands::SetNotifyWikiUpdate {
            project_directory,
            enabled,
        }) => set_project_flag_impl(&project_directory, "notifyWikiUpdate", enabled, None),
        Commands::Hook(command) => hook_tool::execute(command).await,
        Commands::File(FileCommands::List {
            project_directory,
            dir,
        }) => {
            blocking_tool("列出项目文件任务失败", move || {
                list_files_impl(&project_directory, dir.as_deref())
            })
            .await
        }
        Commands::File(FileCommands::Search {
            project_directory,
            query,
            limit,
        }) => {
            blocking_tool("搜索项目文件任务失败", move || {
                search_files_impl(&project_directory, &query, limit)
            })
            .await
        }
        Commands::File(FileCommands::SearchText {
            project_directory,
            query,
            case_sensitive,
            whole_word,
            regex,
            include,
            exclude,
        }) => {
            blocking_tool("搜索项目文本任务失败", move || {
                search_text_impl(
                    &project_directory,
                    &query,
                    case_sensitive,
                    whole_word,
                    regex,
                    include.as_deref(),
                    exclude.as_deref(),
                )
            })
            .await
        }
        Commands::File(FileCommands::Save {
            project_directory,
            path,
            source,
            expected_content,
            ..
        }) => save_file_impl(
            &project_directory,
            &path,
            source.content.as_deref(),
            expected_content.as_deref(),
        ),
        Commands::Settings(settings_tool::SettingsCommands::Get { keys }) => {
            blocking_tool("读取全局设置任务失败", move || {
                settings_tool::get_impl(keys)
            })
            .await
        }
        Commands::Settings(settings_tool::SettingsCommands::Set { patch }) => {
            blocking_tool("写入全局设置任务失败", move || {
                settings_tool::set_impl(&patch)
            })
            .await
        }
        Commands::Toolchain(command) => toolchain_tool::execute(command).await,
        Commands::Jdk(command) => jdk_tool::execute(command).await,
        // ── 项目 AI 问答(chat) ──────────────────────────────────────
        Commands::Chat(ChatCommands::Send {
            project_directory,
            message,
            content,
            stdin: _,
            session_id,
            model,
            thinking,
            jsonl,
            timeout_secs,
            auto_approve,
            allow_tools,
        }) => {
            let text = message.or(content).unwrap_or_default();
            chat_tool::chat_send_impl(
                project_directory,
                text,
                session_id,
                model,
                thinking,
                jsonl,
                timeout_secs,
                auto_approve,
                allow_tools,
            )
            .await
        }
        Commands::Chat(ChatCommands::SessionList {
            project_directory,
            limit,
        }) => chat_tool::chat_session_list_impl(project_directory, limit),
        Commands::Chat(ChatCommands::SessionGet {
            session_id,
            project_directory,
        }) => chat_tool::chat_session_get_impl(project_directory, session_id),
        Commands::Chat(ChatCommands::SessionDelete {
            session_id,
            project_directory,
        }) => chat_tool::chat_session_delete_impl(project_directory, session_id),
    }
}
