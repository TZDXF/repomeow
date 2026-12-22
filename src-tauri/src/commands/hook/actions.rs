//! Hook 动作解析与执行:模板渲染、环境变量、各类命令构建、Webhook/AI 动作与失败通知。

use tauri::AppHandle;

use crate::error::AppResult;
use crate::models::{HookTriggerContext, ProjectHook};

/// 模板变量替换:{{PROJECT_PATH}} {{WORK_DIR}} {{BRANCH}} {{OLD_HEAD}} {{NEW_HEAD}}
/// {{CHANGED_FILES}}(空格连接) {{WIKI_UPDATED_PAGES}} {{TRIGGER_SOURCE}} {{STAGE}}。
pub(crate) fn render_template(template: &str, ctx: &HookTriggerContext) -> String {
    let _ = (template, ctx);
    todo!("actions::render_template")
}

/// 构造注入命令进程的环境变量(REPOMEOW_HOOK_STAGE / REPOMEOW_TRIGGER_SOURCE / REPOMEOW_PROJECT_PATH /
/// REPOMEOW_WORK_DIR / REPOMEOW_BRANCH / REPOMEOW_OLD_HEAD / REPOMEOW_NEW_HEAD /
/// REPOMEOW_CHANGED_FILES(换行连接) / REPOMEOW_WIKI_UPDATED_PAGES(换行连接))。
pub(crate) fn build_hook_env(ctx: &HookTriggerContext) -> Vec<(String, String)> {
    let _ = (ctx,);
    todo!("actions::build_hook_env")
}

/// 解析命令型 Hook(packageScript / customCommand / inlineCommand / dockerCompose):
/// 入参 base_cwd 为已按 cwd_mode 选好的基础工作目录,args_rendered 为模板替换后的附加参数。
/// 返回 (完整命令字符串, 绝对工作目录)。
pub(crate) fn resolve_command_action(
    base_cwd: &str,
    hook: &ProjectHook,
    args_rendered: &str,
) -> AppResult<(String, String)> {
    let _ = (base_cwd, hook, args_rendered);
    todo!("actions::resolve_command_action")
}

/// 执行非命令型 Hook(webhook / aiPrompt),成功返回 output_summary(截断到安全长度),失败返回 AppError。
pub(crate) async fn execute_non_command_action(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
) -> AppResult<String> {
    let _ = (app, hook, ctx);
    todo!("actions::execute_non_command_action")
}

/// Hook 失败时向订阅了 hook_failure 事件的通知渠道推送失败详情(旁路,内部消化错误仅 eprintln)。
pub(crate) async fn send_failure_notification(
    app: &AppHandle,
    hook: &ProjectHook,
    ctx: &HookTriggerContext,
    exit_code: Option<i32>,
    detail: &str,
) {
    let _ = (app, hook, ctx, exit_code, detail);
}
