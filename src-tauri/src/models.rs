use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 首页工作空间；ids 为成员项目 id，一个项目最多属于一个工作空间。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub ids: Vec<i64>,
}

/// 主动打开项目的访问统计；at 为 Unix 毫秒，count 为累计次数。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Visit {
    pub at: i64,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkbenchState {
    pub workspaces: Vec<Workspace>,
    pub visits: HashMap<i64, Visit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitStatus {
    pub is_repo: bool,
    #[serde(default)]
    pub is_shallow: bool,
    pub branch: Option<String>,
    pub ahead: i32,
    pub behind: i32,
    pub staged: i32,
    /// 未暂存修改数(含冲突文件,保证「工作区干净」判断不变)
    pub modified: i32,
    pub untracked: i32,
    /// 合并冲突文件数(porcelain 的 u 条目)
    pub conflicted: i32,
    pub remote_ahead: i32,
    pub last_fetch_at: Option<i64>,
    /// HEAD 最新提交时间(Unix 秒);无提交的仓库为 None
    pub last_commit_at: Option<i64>,
}

/// `git pull` 的结果:最新状态 + 产生的合并冲突文件(为空表示无冲突)
#[derive(Debug, Clone, Serialize)]
pub struct GitPullResult {
    pub status: GitStatus,
    pub conflicts: Vec<String>,
}

/// 本地分支与其 upstream 的跟踪差值(ahead=领先远端,behind=落后远端)
#[derive(Debug, Clone, Serialize)]
pub struct GitBranchTrack {
    /// 本地分支名(与 GitBranches::local 中一致)
    pub name: String,
    /// upstream 短名(如 origin/dev);upstream 已删除([gone])时为 None
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

/// 本地/远程分支列表(remote 不含 origin/HEAD 这类符号引用;
/// tracking 只收录配置了 upstream 的本地分支)
#[derive(Debug, Clone, Serialize)]
pub struct GitBranches {
    pub local: Vec<String>,
    pub remote: Vec<String>,
    pub tracking: Vec<GitBranchTrack>,
}

/// 一条 Git stash 记录。列表由 libgit2 读取，index 对应 `stash@{index}`。
#[derive(Debug, Clone, Serialize)]
pub struct GitStash {
    pub index: usize,
    pub oid: String,
    pub message: String,
    pub author: String,
    pub created_at: i64,
}

/// 一个 git worktree(来自 `git worktree list --porcelain`)
#[derive(Debug, Clone, Serialize)]
pub struct GitWorktree {
    /// 绝对路径(git 输出,Windows 上为 '/' 分隔)
    pub path: String,
    /// 检出的短分支名;detached 时为 None
    pub branch: Option<String>,
    /// HEAD 完整 hash
    pub head: String,
    /// 是否主工作区(porcelain 输出的第一条)
    pub is_main: bool,
    /// 是否 detached HEAD
    pub detached: bool,
    /// worktree 目录已被外部删除(git 的 prunable 状态):登记残留,
    /// 仅保留路径供面板移除;此时 branch/head 读不到,均为空
    pub missing: bool,
    /// 创建来源分支:新建分支时记录在 `branch.<name>.repomeow-base`;
    /// 无记录时回退为上游跟踪分支(origin/x 形式);都没有则为 None
    pub base_branch: Option<String>,
    /// 来源分支领先 HEAD 的提交数(>0 表示变基可带入新提交);
    /// 无来源分支或来源引用无法解析(已删除等)时为 None
    pub base_behind: Option<usize>,
}

/// `git merge` 的结果:最新状态 + 产生的合并冲突文件(为空表示无冲突)
#[derive(Debug, Clone, Serialize)]
pub struct GitMergeResult {
    pub status: GitStatus,
    pub conflicts: Vec<String>,
    /// 实际执行合并的工作区路径;目标分支未被任何 worktree 检出时走快进,
    /// 不产生工作区改动,此字段为空串
    pub merged_in: String,
}

/// `git rebase` 的结果:最新状态 + 冲突文件 + 变基是否处于中断状态(待解决后继续/中止)
#[derive(Debug, Clone, Serialize)]
pub struct GitRebaseResult {
    pub status: GitStatus,
    pub conflicts: Vec<String>,
    pub in_progress: bool,
}

/// 一个可读取文本内容的未跟踪新文件(二进制/超限文件不会出现在此)
#[derive(Debug, Clone, Serialize)]
pub struct GitUntrackedFile {
    pub path: String,
    pub content: String,
    /// 内容是否因超长被截断
    pub truncated: bool,
}

/// 生成提交信息所需的变更上下文(diff 可能已被截断)
#[derive(Debug, Clone, Serialize)]
pub struct GitCommitContext {
    /// `git diff --stat` 摘要
    pub stat: String,
    /// 相对 HEAD 的完整 diff(超长时截断并追加标记;已排除锁文件等噪声)
    pub diff: String,
    /// diff 是否因超长被截断
    pub truncated: bool,
    /// 全部未跟踪文件名(含无内容的,供模型感知新增文件)
    pub untracked: Vec<String>,
    /// 未跟踪文件中可读取的文本内容(跳过二进制与超限文件)
    pub untracked_files: Vec<GitUntrackedFile>,
}

/// 一条 git 提交记录(日报生成用)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitInfo {
    pub hash: String,
    pub author: String,
    /// 本地时间 "YYYY-MM-DD HH:MM"
    pub date: String,
    pub subject: String,
}

/// 提交图谱中的一条提交(含分支拓扑所需的父提交与引用装饰)
#[derive(Debug, Clone, Serialize)]
pub struct GitGraphCommit {
    /// 完整 hash
    pub hash: String,
    /// 父提交 hash(合并提交有多个,根提交为空)
    pub parents: Vec<String>,
    pub author: String,
    /// 本地时间 "YYYY-MM-DD HH:MM"
    pub date: String,
    pub subject: String,
    /// 指向该提交的引用:"main"、"origin/main"、"tag: v1.0"(tag 保留前缀供前端区分)
    pub refs: Vec<String>,
    /// HEAD 是否指向此提交
    pub is_head: bool,
}

/// git_graph_log 流式输出的一个批次;done 为 true 表示提交序列结束(commits 可能为空)
#[derive(Debug, Clone, Serialize)]
pub struct GitGraphBatch {
    pub commits: Vec<GitGraphCommit>,
    pub done: bool,
}

/// 某次提交触及的一个文件(git_commit_files)
#[derive(Debug, Clone, Serialize)]
pub struct GitCommitFile {
    /// 仓库相对路径(重命名时为新路径)
    pub path: String,
    /// 重命名前的旧路径(仅 status = R 时有值)
    pub old_path: Option<String>,
    /// 变更类型:A 新增 / M 修改 / D 删除 / R 重命名 / T 类型变更
    pub status: String,
    /// 新增行数;二进制文件为 None(numstat 显示 -)
    pub additions: Option<u32>,
    /// 删除行数;二进制文件为 None
    pub deletions: Option<u32>,
}

/// 某次提交中单个文件的 diff(git_commit_file_diff;超长时截断)
#[derive(Debug, Clone, Serialize)]
pub struct GitCommitFileDiff {
    pub diff: String,
    /// diff 是否因超长被截断
    pub truncated: bool,
}

/// 项目级 git 统计(git_project_stats,图谱页数据分析面板用);全量历史聚合,只回传聚合结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitProjectStats {
    pub total_commits: u64,
    pub merge_commits: u64,
    /// 最早提交的 committer 时间(Unix 秒)
    pub first_commit_at: Option<i64>,
    /// 最新提交的 committer 时间(Unix 秒)
    pub last_commit_at: Option<i64>,
    /// 有提交的天然日数量(按提交者本地时区)
    pub active_days: u64,
    /// 累计增删行(仅统计非合并提交,且受 churn 上限约束;二进制不计)
    pub total_additions: u64,
    pub total_deletions: u64,
    /// 提交数超过 churn 统计上限时为 true:增删行只覆盖最近一部分提交
    pub churn_truncated: bool,
    /// 逐提交增删行(仅非合并提交,受 churn 上限约束),按 committer 时间升序
    pub churn_commits: Vec<GitCommitChurn>,
    /// 按提交数降序
    pub authors: Vec<GitAuthorStat>,
    /// 7*24 行主序:行 = 周一..周日,列 = 0..23 时(提交者本地时间)
    pub weekday_hour: Vec<u32>,
    /// 按天然日升序
    pub by_day: Vec<GitDayStat>,
    /// HEAD 树按扩展名分布,按字节数降序
    pub file_types: Vec<GitFileTypeStat>,
    pub total_files: u64,
    pub total_bytes: u64,
}

/// 一位提交者的统计(email 归并,展示名为最近一次使用的名字)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitAuthorStat {
    pub name: String,
    pub email: String,
    pub commits: u64,
    pub additions: u64,
    pub deletions: u64,
    pub first_commit_at: i64,
    pub last_commit_at: i64,
}

/// 一天的提交聚合;t 为该日零点的 Unix 秒(提交者本地时区)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDayStat {
    pub t: i64,
    pub count: u32,
    pub additions: u64,
    pub deletions: u64,
}

/// 单次非合并提交的增删行(代码变更趋势逐提交 K 线的数据点)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitChurn {
    /// committer 时间(Unix 秒,真实时刻;与 by_day 仅作日历标识的 t 不同)
    pub t: i64,
    /// 短 hash(前 7 位)
    pub short_id: String,
    /// 提交信息首行(截断 80 字符)
    pub subject: String,
    pub additions: u64,
    pub deletions: u64,
}

/// HEAD 树上一种扩展名的文件分布
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileTypeStat {
    /// 小写扩展名(不含点);无扩展名的特殊文件名按文件名归并(如 dockerfile),其余进 "(other)"
    pub ext: String,
    pub files: u64,
    pub bytes: u64,
}

/// 工作区待提交的一个变更文件(git_worktree_files,提交对话框变更预览用)
#[derive(Debug, Clone, Serialize)]
pub struct GitWorktreeFile {
    /// 仓库相对路径(重命名时为新路径)
    pub path: String,
    /// 重命名前的旧路径(仅 status = R 时有值)
    pub old_path: Option<String>,
    /// 变更类型:A 新增 / M 修改 / D 删除 / R 重命名 / T 类型变更
    pub status: String,
    /// 新增行数;二进制文件为 None(numstat 显示 -)
    pub additions: Option<u32>,
    /// 删除行数;二进制文件为 None
    pub deletions: Option<u32>,
    /// 是否未跟踪文件(勾选"包含未跟踪文件"才会被提交)
    pub untracked: bool,
}

/// 仓库当前 git 用户身份(user.name / user.email,含全局配置回退)
#[derive(Debug, Clone, Serialize)]
pub struct GitUser {
    pub name: String,
    pub email: String,
}

/// 提交作者身份(name + email),用于「指定作者」过滤与分作者生成。
/// 匹配规则见 `commands::git::author_matches`:email 非空时按 email 精确匹配,
/// 否则按姓名匹配 —— 同名不同 email 的两个人可以被区分开。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitAuthor {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<Tag>,
    pub git: Option<GitStatus>,
    /// 运行时计算:登记的目录当前是否仍存在(被移动/删除/盘符离线时为 false)
    pub path_exists: bool,
    pub archived_at: Option<i64>,
    /// 收藏时间(NULL = 未收藏;列表中收藏项目置顶,组内按收藏时间倒序)
    pub favorited_at: Option<i64>,
    /// 跟踪更新:开启后后台循环在远端有更新时自动快进拉取(无法快进即取消,不提醒)
    pub auto_pull: bool,
    /// Wiki 自动增量更新(项目级):本地 HEAD 变化且 relevantFiles 命中时自动增量更新;
    /// 本地 HEAD 变化后按前端全局/项目级策略触发,与 auto_pull 相互独立
    pub wiki_auto_update: bool,
    /// 项目级「代码更新通知」:跟踪更新拉取到的更新是否推送到通知渠道
    /// (不影响是否拉取,与 auto_pull 相互独立)
    pub notify_git_update: bool,
    /// 项目级「Wiki 更新通知」:Wiki 自动增量更新完成是否推送到通知渠道
    /// (不影响是否更新,与 wiki_auto_update 相互独立)
    pub notify_wiki_update: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackageScript {
    pub name: String,
    pub command: String,
}

/// 一个 package.json 的 scripts 分组(monorepo 下可能有多个)
#[derive(Debug, Clone, Serialize)]
pub struct PackageScriptsGroup {
    /// package.json 所在目录的相对路径('/' 分隔),根目录为 "."
    pub dir: String,
    /// package.json 的 name 字段(可能缺失)
    pub package_name: Option<String>,
    /// 该包该用哪个包管理器跑脚本("pnpm" / "yarn" / "bun" / "npm"):
    /// 按 packageManager 字段 → lockfile → 默认 npm 的顺序判定。
    /// 前端据此拼 `pnpm run` 等命令(旧版写死 npm run,与本项目「禁用 npm」的约定冲突)
    pub package_manager: String,
    pub scripts: Vec<PackageScript>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CustomCommand {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub command: String,
    pub description: String,
    pub icon: String,
    pub sort_order: i64,
}

/// 项目阶段 Hook 配置:在指定阶段执行命令或动作(通知 Webhook / AI 提示词等)。
/// kind: packageScript / customCommand / inlineCommand / dockerCompose / webhook / aiPrompt
#[derive(Debug, Clone, Serialize)]
pub struct ProjectHook {
    pub id: i64,
    pub project_id: i64,
    pub stage: String,
    pub kind: String,
    pub target_key: String,
    pub label: String,
    pub args: String,
    pub action_config: String,
    pub working_dir: String,
    pub enabled: bool,
    pub timeout_secs: i64,
    pub wait_mode: String,
    pub on_failure: String,
    pub branch_filter: String,
    pub path_filter: String,
    pub source_filter: String,
    pub cwd_mode: String,
    pub notify_on_failure: bool,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 创建/编辑 Hook 的可提交字段(不含 id/project_id/sort_order/created_at)。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectHookInput {
    pub stage: String,
    pub kind: String,
    #[serde(default)]
    pub target_key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub action_config: String,
    #[serde(default)]
    pub working_dir: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_hook_timeout_secs")]
    pub timeout_secs: i64,
    #[serde(default = "default_hook_wait_mode")]
    pub wait_mode: String,
    #[serde(default = "default_hook_on_failure")]
    pub on_failure: String,
    #[serde(default)]
    pub branch_filter: String,
    #[serde(default)]
    pub path_filter: String,
    #[serde(default = "default_hook_source_filter")]
    pub source_filter: String,
    #[serde(default = "default_hook_cwd_mode")]
    pub cwd_mode: String,
    #[serde(default = "default_true")]
    pub notify_on_failure: bool,
}

fn default_true() -> bool {
    true
}
fn default_hook_timeout_secs() -> i64 {
    600
}
fn default_hook_wait_mode() -> String {
    "exit".into()
}
fn default_hook_on_failure() -> String {
    "continue".into()
}
fn default_hook_source_filter() -> String {
    "all".into()
}
fn default_hook_cwd_mode() -> String {
    "project".into()
}

impl Default for ProjectHookInput {
    fn default() -> Self {
        Self {
            stage: "code_update".into(),
            kind: "packageScript".into(),
            target_key: String::new(),
            label: String::new(),
            args: String::new(),
            action_config: String::new(),
            working_dir: String::new(),
            enabled: true,
            timeout_secs: default_hook_timeout_secs(),
            wait_mode: default_hook_wait_mode(),
            on_failure: default_hook_on_failure(),
            branch_filter: String::new(),
            path_filter: String::new(),
            source_filter: default_hook_source_filter(),
            cwd_mode: default_hook_cwd_mode(),
            notify_on_failure: true,
        }
    }
}

impl ProjectHookInput {
    /// 从已有配置拷贝可编辑字段(用于跨项目复制/导入)。
    pub fn from_hook(hook: &ProjectHook) -> Self {
        Self {
            stage: hook.stage.clone(),
            kind: hook.kind.clone(),
            target_key: hook.target_key.clone(),
            label: hook.label.clone(),
            args: hook.args.clone(),
            action_config: hook.action_config.clone(),
            working_dir: hook.working_dir.clone(),
            enabled: hook.enabled,
            timeout_secs: hook.timeout_secs,
            wait_mode: hook.wait_mode.clone(),
            on_failure: hook.on_failure.clone(),
            branch_filter: hook.branch_filter.clone(),
            path_filter: hook.path_filter.clone(),
            source_filter: hook.source_filter.clone(),
            cwd_mode: hook.cwd_mode.clone(),
            notify_on_failure: hook.notify_on_failure,
        }
    }
}

/// 一次 Hook 执行记录(status: queued / running / succeeded / failed / timeout / skipped)。
#[derive(Debug, Clone, Serialize)]
pub struct ProjectHookRun {
    pub id: i64,
    pub batch_id: String,
    pub hook_id: Option<i64>,
    pub project_id: i64,
    pub stage: String,
    pub label: String,
    pub kind: String,
    pub status: String,
    pub trigger_source: String,
    pub exit_code: Option<i32>,
    pub session_id: Option<u64>,
    pub error_message: String,
    pub output_summary: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub duration_ms: Option<i64>,
}

/// 跨项目复制或 JSON 导入结果。
#[derive(Debug, Clone, Serialize)]
pub struct CopyHooksResult {
    pub added: i64,
    pub skipped_labels: Vec<String>,
}

/// 触发上下文:贯穿命令环境变量、参数模板、过滤条件与 AI/Webhook 渲染。
#[derive(Debug, Clone, Default)]
pub struct HookTriggerContext {
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    /// 实际触发事件的目录(主工作区或具体 worktree / 新建 worktree 路径)。
    pub work_dir: Option<String>,
    pub branch: Option<String>,
    /// manual / automatic / cli(其中 cli 在 source_filter 上按 manual 归类)。
    pub trigger_source: String,
    pub stage: String,
    pub old_head: Option<String>,
    pub new_head: Option<String>,
    pub changed_files: Vec<String>,
    pub wiki_updated_pages: Vec<String>,
    pub report_schedule_name: Option<String>,
}

/// 项目原生 Git hooks 探测结果(用于与 RepoMeow 应用事件 Hook 区分展示)。
#[derive(Debug, Clone, Serialize)]
pub struct NativeGitHooksInfo {
    pub hooks_dir: String,
    pub core_hooks_path: Option<String>,
    pub hooks: Vec<NativeGitHookEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeGitHookEntry {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub executable: bool,
}

/// 内嵌终端会话状态(run_command_session 系列命令)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalSessionStatus {
    Running,
    /// 进程自行退出(exit_code 携带退出码,非 0 也表示异常结束)
    Exited,
    /// 用户主动停止
    Stopped,
    /// 进程启动失败(如 shell 不可用)
    SpawnFailed,
}

/// 内嵌终端会话元数据。输出通过独立 Runner 读取或经
/// get_command_session_output 回放,不随元数据重复传输。
#[derive(Debug, Clone, Serialize)]
pub struct TerminalSessionInfo {
    pub generation: u64,
    pub id: u64,
    pub project_id: i64,
    pub project_name: String,
    /// 展示名(npm script 名 / 自定义命令名 / docker 操作),缺省回退 command
    pub label: String,
    /// 来源分类:npm / docker / custom / java / shell
    pub kind: String,
    pub command: String,
    /// 是否为手动新建的常驻 Shell;一次性命令同样支持 PTY 交互
    pub interactive: bool,
    /// 实际工作目录(绝对路径)
    pub cwd: String,
    pub status: TerminalSessionStatus,
    pub exit_code: Option<i32>,
    /// 启动时间(Unix 秒)
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

/// 文件预览内容(read_file_preview):text 为 None 表示二进制文件不可预览
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreview {
    pub text: Option<String>,
    /// 文本是否因超过大小上限被截断
    pub truncated: bool,
    /// 完整文本按固定 o200k_base 编码器统计的 token 数;截断或二进制文件为 None。
    pub token_count: Option<i64>,
}

/// 项目根目录 README(read_project_readme)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReadme {
    pub file_name: String,
    pub content: String,
    pub truncated: bool,
}

/// 项目文件清单条目(list_project_files / search_project_files)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileEntry {
    /// 项目相对路径('/' 分隔)
    pub path: String,
    /// 是否被 .gitignore / .ignore 排除(前端灰显用)
    pub ignored: bool,
    /// 是否目录(list_project_files 逐层返回会包含目录,空目录因此可见)
    pub is_dir: bool,
}

/// 全文搜索结果中的一行命中(search_project_text)
#[derive(Debug, Clone, Serialize)]
pub struct TextSearchLine {
    /// 1-based 行号
    pub line: u32,
    /// 行内容(超长行截取首个匹配附近窗口,首尾以 … 标记)
    pub text: String,
}

/// 全文搜索结果中单个文件的命中(search_project_text)
#[derive(Debug, Clone, Serialize)]
pub struct TextSearchHit {
    /// 项目相对路径('/' 分隔)
    pub path: String,
    /// 该文件内的匹配总数
    pub count: u32,
    /// 命中行(按行号升序)
    pub lines: Vec<TextSearchLine>,
}

/// 全文搜索结果(search_project_text)
#[derive(Debug, Clone, Serialize)]
pub struct TextSearchOutcome {
    /// 命中文件(按路径排序)
    pub hits: Vec<TextSearchHit>,
    /// 是否因命中数/文件数上限被截断(前端提示仍有更多匹配)
    pub truncated: bool,
}

/// 一条可浏览器访问的端口映射:宿主机发布端口 -> 容器端口
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ComposePort {
    /// 宿主机发布端口(浏览器访问入口)
    pub published: u16,
    /// 容器内目标端口
    pub target: u16,
}

/// compose 文件中的一个服务及其对外可访问的宿主机端口
#[derive(Debug, Clone, Serialize)]
pub struct ComposeService {
    pub name: String,
    /// 端口映射(按发布端口去重升序);仅含可浏览器访问的固定发布端口
    pub ports: Vec<ComposePort>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComposeFile {
    /// 相对项目根的路径('/' 分隔),如 "compose.yml" 或 "deploy/app.yml"
    pub path: String,
    pub file_name: String,
    pub services: Vec<ComposeService>,
}

/// `docker compose ps` 查询到的单个服务运行状态
#[derive(Debug, Clone, Serialize)]
pub struct ComposeServiceState {
    pub name: String,
    pub running: bool,
    /// 原始状态文案,如 "Up 2 hours" / "Exited (0) 5 minutes ago"
    pub status: String,
}

/// Java 构建工具类型
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JavaBuildTool {
    Maven,
    Gradle,
}

/// 「更多操作」下拉里的一条常用命令(maven/gradle 生命周期目标)
#[derive(Debug, Clone, Serialize)]
pub struct JavaCommandAction {
    /// 前端 i18n 键(java.clean / java.package / java.install / java.test / java.build)
    pub key: String,
    pub command: String,
}

/// 一个 Spring Boot 构建文件的运行分组(monorepo 下可能有多个)。
/// 只收录构建文件声明了 spring-boot 运行插件的目录,普通 Java 项目不产出。
#[derive(Debug, Clone, Serialize)]
pub struct JavaBuildGroup {
    /// 构建文件所在目录的相对路径('/' 分隔),根目录为 "."
    pub dir: String,
    pub tool: JavaBuildTool,
    /// 运行命令应执行的工作目录的相对路径:
    /// 多模块 Maven/Gradle 子模块在实际构建根目录执行(见 build_run_spec)
    pub run_dir: String,
    /// 平台相关的运行命令(优先项目内 wrapper,否则用 PATH 上的 mvn/gradle)
    pub run_command: String,
    /// 常用操作(clean/package/install/test 等),与 run_command 同一执行目录
    pub more_actions: Vec<JavaCommandAction>,
}

/// 详情页资产扫描结果(scan_project_assets):单次目录遍历同时产出,
/// 避免 package scripts / compose 文件 / java 构建文件分别全量扫描
#[derive(Debug, Clone, Serialize)]
pub struct ProjectAssets {
    pub package_scripts: Vec<PackageScriptsGroup>,
    pub compose_files: Vec<ComposeFile>,
    pub java_builds: Vec<JavaBuildGroup>,
}

/// 自动探测到的 JDK 候选(detect_jdks);install_jdk 安装成功也返回同一结构
#[derive(Debug, Clone, Serialize)]
pub struct JdkCandidate {
    /// JDK 根目录(JAVA_HOME)
    pub path: String,
    /// `java -version` 解析出的版本串,如 "17.0.2" / "1.8.0_392"
    pub version: String,
}

/// 在线安装 JDK 的发行源(list_remote_jdks / install_jdk 命令参数)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JdkVendor {
    /// Eclipse Adoptium(Temurin),元数据 api.adoptium.net
    Adoptium,
    /// Azul Zulu,元数据 api.azul.com
    Zulu,
    /// OpenJDK 官方参考实现(RI),download.java.net,仅 Windows/Linux x64
    Openjdk,
}

/// 某安装源可在线安装的 JDK 大版本(list_remote_jdks)
#[derive(Debug, Clone, Serialize)]
pub struct RemoteJdkRelease {
    /// 主版本号(8 / 11 / 17 / 21 / 25 ...)
    pub major: u32,
    /// 该主版本当前最新的完整版本串,如 "17.0.20+8"
    pub version: String,
}

/// 工具链所属生态(detect_toolchains 输出的分组)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolchainKind {
    Rust,
    Python,
    Node,
    Dotnet,
    Go,
    Git,
    Powershell,
    /// Apple 工具链(Xcode / 命令行工具),仅 macOS 产出;
    /// 与 `Git` 等其他分组并列,前端分组顺序见 `src/lib/toolchain.ts`
    Apple,
}

/// 版本管理器登记的一个版本(rustup 工具链 / nvm·fnm·vp 的 Node 版本 / uv 的 Python 版本 / dotnet SDK)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolchainVersion {
    /// 版本或工具链名,如 "22.11.0" / "stable-x86_64-pc-windows-msvc"
    pub name: String,
    /// 是否为当前生效的全局默认
    pub current: bool,
}

/// 该工具在当前平台/安装来源下支持的操作(设置页按钮可见性;
/// detect_toolchains 与 toolchain_op 共用同一套判定,保证按钮与实际命令一致)
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ToolchainCaps {
    pub can_install: bool,
    pub can_update: bool,
    pub can_uninstall: bool,
    /// 是否有版本管理能力(列出/切换全局版本/装卸指定版本;dotnet 只列出不可切换)
    pub can_switch: bool,
    /// 「添加版本」能否拉取远端可安装列表(list_toolchain_versions);
    /// 否(rustup 工具链名、unix nvm)时前端退化为自由输入
    pub can_list_remote: bool,
}

/// 「添加版本」的远端可装版本(list_toolchain_versions)
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolchainRemoteVersion {
    pub name: String,
    /// 版本线标记文字,直接取自数据源原样展示:nvm 为表格列头
    /// (CURRENT / LTS / OLD STABLE / OLD UNSTABLE),vp 为 LTS / Current;
    /// 无从判定为 None
    pub tag: Option<String>,
}

/// 「关于」页的系统信息(get_system_info)。
///
/// 字段全为 `Option`:取不到就整行不渲染,不用空串去冒充一个值。非 macOS 上
/// 全部为 `None`(整块由前端按 `isMacOS()` 隐藏),所以命令在三个平台上都能
/// 用同一个签名注册。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    /// `sw_vers -productVersion`(如 `27.3`)
    pub product_version: Option<String>,
    /// `sw_vers -buildVersion`(如 `26C5056a`)
    pub build_version: Option<String>,
    /// `uname -m`:内核给本进程报告的架构(Apple Silicon 原生 `arm64`,Rosetta 下 `x86_64`)
    pub machine: Option<String>,
    /// `sysctl -n sysctl.proc_translated`:`true` = 正被 Rosetta 翻译执行;
    /// `None` = 未知(Intel 机器没这个键、命令失败或输出非 0/1)
    pub proc_translated: Option<bool>,
    /// `arch`:BSD 系 `arch` 命令的原始输出。**在 Rosetta 翻译进程下会报 `i386`**,
    /// 与 `machine` 的 `x86_64` 不同(该命令自身行为,不是缺陷)
    pub arch: Option<String>,
    /// `arch` 与 `machine` 是否给出了不同的字符串(Rosetta 下为 true);
    /// 任一侧缺失时为 false(没有可对比的两个值,前端不该凭空提示)
    pub arch_disagrees_with_machine: bool,
}

/// 单个工具链工具的检测结果(detect_toolchains)
#[derive(Debug, Clone, Serialize)]
pub struct ToolchainStatus {
    /// CLI 名(rustup / rustc / cargo / uv / node / nvm / fnm / vp / dotnet / go / git / gh / xcode)
    pub id: String,
    pub kind: ToolchainKind,
    pub found: bool,
    /// `--version` 解析出的版本串;工具已装但输出无法解析时为 None
    pub version: Option<String>,
    /// PATH 上命中的可执行文件路径(unix nvm 是 shell 函数无二进制,回退填 ~/.nvm 目录)
    pub path: Option<String>,
    /// 安装来源:"winget" / "rustup" / "brew" / "nvm" / "fnm" / "volta" / "standalone"
    /// (决定更新/卸载命令)
    pub source: Option<String>,
    /// 一次性提示(xcode 的状态说明等):明确「要做/不要做什么」而不是只能说
    /// 「已安装 / 未检测到」。前端直接展示;None 时无提示。
    /// git 也用它:Apple 自带的 `/usr/bin/git` 在 CLT / Xcode 不可用时只是个桩,
    /// 与 xcode 共用同一组词条(文案只有一份)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<ToolchainHint>,
    /// 版本管理器探测到的版本列表(无版本管理能力为空)
    pub versions: Vec<ToolchainVersion>,
    /// gh:当前登录用户名(`gh auth status` 解析;未登录/探测失败为 None)
    pub account: Option<String>,
    pub caps: ToolchainCaps,
}
/// 前端可直接展示的工具状态提示(xcode 与 git 共用:区分「仅 CLT / 完整 Xcode /
/// 都没装」三种状态,避免用户只看到一句「未检测到」)
///
/// `allow(dead_code)` 的理由:这个枚举被 `ToolchainStatus.hint` 在所有平台引用,
/// 但四个变体只在 macOS 的 `detect_xcode_status` 里构造(macOS 专属状态)。
/// 非 macOS 的 lib 目标因此一个变体都构造不到,而删枚举又会破坏在所有平台都
/// 需要序列化的 `ToolchainStatus`:故单点放行非 macOS 的 dead_code,不加全局 allow。
/// test 目标不放行——单测会构造全部变体(`xcode.rs` 的 `hint_maps_to_found_and_spotlight`)。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolchainHint {
    /// 完整 Xcode:`xcode-select -p` 指向 /Applications/Xcode*.app/Contents/Developer
    XcodeFull,
    /// 仅命令行工具:指向 /Library/Developer/CommandLineTools
    CommandLineToolsOnly,
    /// 都没装:需要 `xcode-select --install`(git 检测项也复用它作为降级原因)
    XcodeMissing,
    /// 路径已设置但目录不存在(用户手动删过 Xcode/CLT,典型的一地碎片);
    /// `/usr/bin/git` 同样跑不起来(`DEVELOPER_DIR` 陈旧时的等价形态)
    XcodeDeveloperDirStale,
}

/// 「更新」按钮的自动检测结果(check_toolchain_update)
///
/// `Unknown` 与 `CheckFailed` **必须分开**:前者是「这个工具/安装来源根本没有
/// 可用的查询通道」(xcode 只能走 App Store、git 由命令行工具/发行版管理),
/// 后者是「有通道但这次查询没成功」(网络、超时、输出解析不出)。两者都不得
/// 被前端渲染成「已是最新」,但对用户的意义不同 —— 前者无可重试,后者点一下
/// 就该重查。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolchainUpdateState {
    /// 无查询通道;前端退化为原「点击即更新」
    Unknown,
    /// 有查询通道但本次查询失败;前端展示「检测失败」并提供重试
    CheckFailed,
    UpToDate,
    UpdateAvailable,
}

/// 单个工具的更新检测结果
#[derive(Debug, Clone, Serialize)]
pub struct ToolchainUpdateInfo {
    pub tool: String,
    pub state: ToolchainUpdateState,
    /// UpdateAvailable 时的目标版本(远端查到的那个);包管理器通道只报
    /// 「有/没有」且拿不到版本时为 None,前端退化为只说「有更新」
    pub latest: Option<String>,
}

/// 项目维度被隐藏的 UI 项
/// kind: "packageFile"(整个 package.json 分组)/ "packageScript"(分组内单条命令)/ "composeFile" / "javaBuild"(Spring Boot 构建组)
/// target_key: packageFile = 分组 dir;packageScript = "<dir>\n<name>";composeFile = 文件相对路径;
///             javaBuild = "<dir>\n<tool>"
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenItem {
    pub kind: String,
    pub target_key: String,
}

/// 一条被标记为「常用」的命令,在托盘弹窗项目列表中可直接执行
/// kind: "packageScript" / "composeFile" / "composeService" / "customCommand" / "javaBuild"
/// target_key: packageScript = "<dir>\n<name>";composeFile = 文件相对路径;
///             composeService = "<file>\n<service>";customCommand = 命令 id;
///             javaBuild = "<dir>\n<tool>"
/// command: npm/自定义/javaBuild 为完整命令(javaBuild 执行时按项目解析 JAVA_HOME 注入);
///          compose 类为基础前缀 `docker compose -f "..."`,动作在执行时拼接
#[derive(Debug, Clone, Serialize)]
pub struct PinnedCommand {
    pub id: i64,
    pub project_id: i64,
    pub kind: String,
    pub target_key: String,
    pub label: String,
    pub command: String,
    /// 可选工作目录:相对项目根(monorepo 子包),执行时拼接 project.path,迁移目录后仍可用
    pub cwd: Option<String>,
    pub card_name: Option<String>,
    pub card_description: Option<String>,
    pub card_icon: Option<String>,
    pub sort_order: Option<i64>,
    pub description: Option<String>,
    /// 自定义命令的图标名(list 时 LEFT JOIN custom_commands 实时取,其他 kind 恒为 None)
    pub icon: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorKind {
    Explorer,
    Vscode,
    Cursor,
    Windsurf,
    Trae,
    Vscodium,
    Zed,
    Sublime,
    Idea,
    Webstorm,
    Goland,
    Pycharm,
    Clion,
    Rustrover,
    Xcode,
    Terminal,
}

// ── AI 用量统计 ───────────────────────────────────────────────────────

/// ai_usage_log 的一行(明细日志)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageEntry {
    pub id: i64,
    pub created_at: i64,
    pub task_type: String,
    pub model: String,
    /// provider 未返回 usage 时为 None(不计入汇总求和,调用次数仍统计)
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub duration_ms: Option<i64>,
    /// 缓存命中的输入 tokens(input_tokens 的子集);未返回时为 None
    pub cached_tokens: Option<i64>,
}

/// 一次用量记录的入参(id/created_at 由落库时补)
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageRecord {
    pub task_type: String,
    #[serde(default)]
    pub model: String,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub duration_ms: Option<i64>,
    pub cached_tokens: Option<i64>,
}

/// 汇总统计(get_ai_usage_summary 返回)
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageSummary {
    pub total_calls: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_tokens: i64,
    pub total_cached_tokens: i64,
    pub by_task: Vec<AiUsageTaskStat>,
    /// 按日本机时区分组,最近约半年(190 天)倒序
    pub by_day: Vec<AiUsageDayStat>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageTaskStat {
    pub task_type: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub cached_tokens: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageDayStat {
    /// YYYY-MM-DD
    pub day: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub cached_tokens: i64,
}
