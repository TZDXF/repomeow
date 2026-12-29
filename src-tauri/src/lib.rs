mod agent;
mod ai;
mod background_task;
pub mod cli;
mod commands;
mod data_sync;
mod db;
#[cfg(feature = "desktop-bench")]
mod desktop_bench;
mod env_refresh;
mod error;
mod menu;
mod models;
mod path_util;
mod scheduler;
mod service;
mod service_exit;
mod terminal_ipc;
mod time_util;
mod tray;
mod workday;

use std::sync::Arc;

use db::Db;
use tauri::Manager;
use tokio::sync::Notify;

/// 应用数据目录名(位于用户主目录下)
pub(crate) const APP_DATA_DIR_NAME: &str = ".repomeow";

/// RepoMeow 持久化数据根目录。AI、提示词、Wiki 等后端模块统一从这里派生路径。
pub(crate) fn app_data_dir(app: &tauri::AppHandle) -> error::AppResult<std::path::PathBuf> {
    if let Some(root) = std::env::var_os("REPOMEOW_DATA_DIR").filter(|root| !root.is_empty()) {
        return Ok(root.into());
    }
    let home = app
        .path()
        .home_dir()
        .map_err(|e| error::AppError::coded(error::ErrorCode::IoError, e.to_string()))?;
    Ok(home.join(APP_DATA_DIR_NAME))
}

/// 运行期缓存根目录:通常位于安装目录(exe 所在目录)下的 `data/` 子目录,
/// 用于编辑器图标提取产物(icons/)与 chinese-days 缓存等可再生的运行期文件。
/// 安装目录不可写时缓存写入静默失败,功能按既有降级语义处理
/// (图标回退 lucide 通用图标、chinese-days 每次重新拉取)。
/// dev 模式(tauri dev)下 exe 位于 target/debug/,缓存随之落在 target/debug/data/。
/// macOS 正式包的签名会封装应用目录,运行期写入会使签名失效,因此缓存改放到
/// `REPOMEOW_DATA_DIR/data`(未设置时为 `~/.repomeow/data`)。
pub(crate) fn runtime_data_root() -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(root) = std::env::var_os("REPOMEOW_DATA_DIR").filter(|root| !root.is_empty()) {
            return std::path::PathBuf::from(root).join("data");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
            return std::path::PathBuf::from(home)
                .join(APP_DATA_DIR_NAME)
                .join("data");
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("data")))
        .unwrap_or_default()
}

/// 追加到 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 的 Chromium 特性开关。
///
/// - `msWebView2EnableDraggableRegions`:让 CSS `app-region`(前端 `app-drag-region` 类)生效。
///   WebView2 在命中测试阶段把该区域按标题栏处理,窗口拖动交给系统移动循环,触屏/触笔/鼠标一致;
///   Tauri 内置 `data-tauri-drag-region` 只监听 `mousedown`,触屏拖不动(上游 tauri#4746 仍未修)。
#[cfg(any(target_os = "windows", test))]
const WEBVIEW2_ENABLED_FEATURES: &[&str] = &["msWebView2EnableDraggableRegions"];

/// 把应用依赖的 Chromium 开关并入已有的浏览器参数串,保留其中全部参数。
///
/// `--enable-features` 在 Chromium 命令行里重复出现时只有最后一个生效,所以不能再追加一个,
/// 必须并进已有列表,避免覆盖用户已经开启的特性。
#[cfg(any(target_os = "windows", test))]
fn merge_webview2_browser_args(existing: &str) -> String {
    const ENABLE_FEATURES: &str = "--enable-features=";
    let args: Vec<&str> = existing.split_whitespace().collect();
    let mut features: Vec<&str> = args
        .iter()
        .filter_map(|arg| arg.strip_prefix(ENABLE_FEATURES))
        .flat_map(|list| list.split(','))
        .filter(|feature| !feature.is_empty())
        .collect();
    for feature in WEBVIEW2_ENABLED_FEATURES {
        if !features.contains(feature) {
            features.push(feature);
        }
    }
    // 原位替换第一个 --enable-features(其余重复项丢弃),输出与输入顺序一致、可重复合并
    let mut enable_features = Some(format!("{ENABLE_FEATURES}{}", features.join(",")));
    let mut merged: Vec<String> = Vec::with_capacity(args.len() + 1);
    for arg in &args {
        if arg.starts_with(ENABLE_FEATURES) {
            if let Some(features) = enable_features.take() {
                merged.push(features);
            }
        } else {
            merged.push((*arg).to_string());
        }
    }
    merged.extend(enable_features);
    merged.join(" ")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // WebView2 官方支持经环境变量追加浏览器参数,必须在创建任何 WebView 之前设置。
    // 走环境变量而不是 tauri.conf.json 的 additionalBrowserArgs:主窗口与托盘迷你弹窗
    // 共用数据目录,两者浏览器参数必须一致,环境变量对进程内所有 WebView 统一生效。
    #[cfg(target_os = "windows")]
    {
        const ARGS_KEY: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
        let existing = std::env::var(ARGS_KEY).unwrap_or_default();
        std::env::set_var(ARGS_KEY, merge_webview2_browser_args(&existing));
    }
    let builder = tauri::Builder::default()
        // 单实例:必须最先注册,第二次启动时聚焦已有窗口并退出新进程
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            terminal_ipc::handle_desktop_args(app, &args);
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // 开机自启(Windows 注册表 Run 项 / macOS LaunchAgent,由设置页开关控制);
        // 自启时附带 --autostart 参数,用于静默启动(只驻留托盘、不弹主窗口)
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args(["--autostart"])
                .build(),
        );
    let builder = menu::configure_builder(builder);
    builder
        .setup(|app| {
            // macOS 从 Finder/Dock 启动时只有最小 PATH。登录 Shell 的 PATH 探测是
            // 阻塞的(上限 5s),而 docker / git 会在 async 任务里首次用到它;
            // 在启动阶段先预热一次,首次进详情页/首次 clone 不再承担这份阻塞。
            commands::toolchain::warm_startup();

            // 数据库文件: ~/.repomeow/projects.db
            // (Windows: C:\Users\<user>\.repomeow\projects.db)
            let dir = app_data_dir(app.handle())?;
            #[cfg(feature = "desktop-bench")]
            desktop_bench::install(app.handle(), &dir);
            let db = Db::open(&dir.join("projects.db"))?;
            // 清洗入库归一化前的存量登记路径(统一分隔符风格,消除同目录重复登记)
            commands::project::normalize_stored_paths(&db.0.lock().unwrap());
            // AI 用量日志保留期清理(190 天前)
            commands::usage::prune_old_entries(&db.0.lock().unwrap());
            app.manage(db);
            app.manage(std::sync::Mutex::new(data_sync::Revisions::new()));

            // 调度通知:用于定时任务变更时唤醒后台 scheduler
            let notify = Arc::new(Notify::new());
            app.manage(commands::report::ScheduleNotify(notify));
            let git_monitor_notify = Arc::new(Notify::new());
            app.manage(commands::git::GitMonitorNotify(git_monitor_notify));

            // 终端与服务共用数据根
            app.manage(Arc::new(commands::terminal::TerminalManager(dir.clone())));

            // 系统托盘(图标 + 迷你项目列表弹窗)
            tray::setup(app)?;

            // 主窗口配置为初始不可见(visible: false):正常启动时在这里统一显示;
            // 开机自启(带 --autostart 参数)保持隐藏,静默驻留托盘
            let silent_start = std::env::args().any(|arg| arg == "--autostart");
            if !silent_start {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    #[cfg(feature = "desktop-bench")]
                    let _ = std::fs::write(dir.join("shown"), []);
                    let _ = window.set_focus();
                }
            }

            // CLI 在桌面未运行时以内部参数启动本进程;待终端状态注册后再处理。
            terminal_ipc::handle_desktop_args(app.handle(), &std::env::args().collect::<Vec<_>>());

            // 启动日报/周报定时调度器(后台 tokio 任务,仅 App 运行时生效)
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                scheduler::run(handle).await;
            });

            // 统一 Git 检查循环:本地状态、fetch、自动快进与事件发布共用同一入口
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                commands::git::monitor_loop(handle).await;
            });

            // 资源库非阻塞同步检查:配置了备份远端才在后台跑一次(失败静默)
            commands::ai::startup_sync_check(app.handle());
            data_sync::monitor(app.handle().clone());

            Ok(())
        })
        // 每个页面开始加载时给 WebView 做平台适配:macOS 上让它接受非 key 窗口上的首次点击
        .on_page_load(|webview, _| commands::window::prepare_webview(webview))
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if window.label() == tray::TRAY_POPUP_LABEL {
                    // 迷你弹窗永不真正关闭,只隐藏
                    api.prevent_close();
                    let _ = window.hide();
                } else if window.label() == tray::MAIN_WINDOW_LABEL {
                    // 关闭主窗口:按设置项决定最小化到托盘还是直接退出(默认托盘)
                    let action = tray::read_setting_string(window.app_handle(), "closeAction")
                        .unwrap_or_else(|| "tray".to_string());
                    if action == "exit" {
                        // 迷你弹窗(隐藏)也属于窗口,会阻止"全部窗口关闭即退出"的默认行为,
                        // 因此直接退出整个应用
                        api.prevent_close();
                        window.app_handle().exit(0);
                    } else {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
            tauri::WindowEvent::Focused(false)
                // 迷你弹窗失焦自动收起(类似 JetBrains Toolbox);
                // 显示瞬间的焦点迁移(WebView2 子窗口夺取键盘焦点)不算真正失焦
                if window.label() == tray::TRAY_POPUP_LABEL && !tray::should_ignore_popup_blur() => {
                    let _ = window.hide();
                }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            menu::set_app_menu_language,
            data_sync::get_app_data_dir,
            data_sync::cli_data_revisions,
            commands::project::add_project,
            commands::project::list_projects,
            commands::project::get_project,
            commands::project::get_project_by_path,
            commands::project::update_project,
            commands::project::update_project_path,
            commands::project::move_project_dir,
            commands::project::archive_project,
            commands::project::list_archived_projects,
            commands::project::unarchive_project,
            commands::project::set_project_favorite,
            commands::project::set_project_auto_pull,
            commands::project::set_project_wiki_auto_update,
            commands::project::set_project_notify_git_update,
            commands::project::set_project_notify_wiki_update,
            commands::project::delete_project,
            commands::workbench::get_workbench_state,
            commands::workbench::save_workspace,
            commands::workbench::delete_workspace,
            commands::workbench::record_project_visit,
            commands::workbench::import_legacy_workbench,
            commands::git::check_git_status,
            commands::git::list_git_remotes,
            commands::git::list_git_branches,
            commands::git::list_git_stashes,
            commands::git::git_stash_files,
            commands::git::git_stash_file_diff,
            commands::git::git_init,
            commands::git::git_checkout,
            commands::git::git_commit,
            commands::git::git_pull,
            commands::git::git_unshallow,
            commands::git::git_push,
            commands::git::git_branch_delete,
            commands::git::git_remote_branch_delete,
            commands::git::git_remote_branch_fetch,
            commands::git::git_remote_branches_fetch,
            commands::git::git_stash_push,
            commands::git::git_stash_pop,
            commands::git::git_stash_drop,
            commands::git::git_commit_context,
            commands::git::git_log,
            commands::git::git_graph_log,
            commands::git::git_project_stats,
            commands::git::git_commit_files,
            commands::git::git_commit_file_diff,
            commands::git::git_commit_file_blob,
            commands::file_history::git_file_history,
            commands::file_history::git_file_history_version,
            commands::file_history::git_file_history_diff,
            commands::file_history::restore_git_file_version,
            commands::git::git_layer_diff,
            commands::git::git_branch_rename,
            commands::git::git_stage_files,
            commands::git::git_unstage_files,
            commands::git::git_discard_files,
            commands::git::git_ignore_files,
            commands::git::git_commit_preflight,
            commands::git::git_integration_continue,
            commands::git::git_compare_files,
            commands::git::git_compare_file_diff,
            commands::git::list_git_tags,
            commands::git::git_tag_create,
            commands::git::git_tag_push,
            commands::git::git_tag_delete_local,
            commands::git::git_tag_delete_remote,
            commands::git::git_ff_only_pull,
            commands::git::git_revert_commit,
            commands::git::git_file_states,
            commands::git::git_worktree_files,
            commands::git::git_worktree_file_diff,
            commands::git::git_current_user,
            commands::git::git_clone,
            commands::git::cancel_git_clone,
            commands::git::list_project_remote_urls,
            commands::git::list_git_worktrees,
            commands::git::git_worktree_add,
            commands::git::git_worktree_remove,
            commands::git::git_merge,
            commands::git::git_merge_abort,
            commands::git::git_rebase,
            commands::git::git_rebase_abort,
            commands::account::list_git_accounts,
            commands::account::add_git_account,
            commands::account::update_git_account,
            commands::account::remove_git_account,
            commands::account::list_account_repos,
            commands::account::get_gh_cli_account,
            commands::account::get_gh_cli_status,
            commands::account::list_glab_cli_accounts,
            commands::open::open_with,
            commands::open::open_with_custom_command,
            commands::open::open_in_editor,
            commands::open::open_path,
            commands::open::detect_editors,
            commands::open::detect_terminal_capabilities,
            commands::open::detect_mac_terminal_capabilities,
            commands::editor_icon::get_editor_icons,
            commands::window::show_main_window,
            commands::window::hide_tray_popup,
            commands::window::toggle_devtools,
            commands::window::sync_macos_traffic_lights,
            #[cfg(target_os = "macos")]
            commands::window::macos_titlebar_zoom,
            #[cfg(target_os = "macos")]
            commands::window::sync_titlebar_touch_region,
            commands::cli::cli_install_builtin_skills,
            commands::cli::cli_get_path_status,
            commands::cli::cli_set_user_path,
            commands::prompt::get_ai_prompts,
            commands::prompt::get_default_ai_prompts,
            commands::prompt::set_ai_prompts,
            commands::prompt::open_prompts_dir,
            commands::tag::list_tags,
            commands::tag::create_tag,
            commands::tag::update_tag,
            commands::tag::delete_tag,
            commands::tag::set_project_tags,
            commands::scan::scan_project_assets,
            commands::overview::get_project_overview,
            commands::script::create_custom_command,
            commands::script::update_custom_command,
            commands::script::delete_custom_command,
            commands::hook::list_project_hooks,
            commands::hook::create_project_hook,
            commands::hook::update_project_hook,
            commands::hook::set_project_hook_enabled,
            commands::hook::delete_project_hook,
            commands::hook::reorder_project_hooks,
            commands::hook::run_project_hooks_now,
            commands::hook::list_project_hook_runs,
            commands::hook::clear_project_hook_runs,
            commands::hook::get_native_git_hooks,
            commands::terminal::run_command_session,
            commands::terminal::create_shell_session,
            commands::terminal::rename_command_session,
            commands::terminal::list_command_sessions,
            commands::terminal::get_command_session_output,
            commands::terminal::stop_command_session,
            commands::terminal::restart_command_session,
            commands::terminal::write_command_session,
            commands::terminal::resize_command_session,
            commands::terminal::remove_command_session,
            commands::service::list_service_sessions,
            commands::service::get_service_session,
            commands::service::get_service_session_logs,
            commands::service::get_service_pty_output,
            commands::service::write_service_input,
            commands::service::resize_service_session,
            commands::service::restart_service_session,
            commands::service::stop_service_session,
            commands::service::remove_service_session,
            commands::files::save_text_file,
            commands::files::list_project_files,
            commands::files::search_project_files,
            commands::files::read_file_preview,
            commands::files::read_project_readme,
            commands::code_pulse::subscribe_code_pulse,
            commands::code_pulse::unsubscribe_code_pulse,
            commands::code_pulse::get_code_pulse_monitoring_state,
            commands::code_pulse::stop_code_pulse_monitoring,
            commands::code_pulse::open_code_pulse_window,
            commands::files::resolve_markdown_image,
            commands::files::watch_project_files,
            commands::files::unwatch_project_files,
            commands::files::project_file_exists,
            commands::files::search_project_text,
            commands::docker::compose_ps_batch,
            commands::docker::compose_export,
            commands::java::detect_jdks,
            commands::java::check_jdk,
            commands::java::list_remote_jdks,
            commands::java::install_jdk,
            commands::toolchain::detect_toolchains,
            commands::toolchain::get_system_info,
            commands::toolchain::toolchain_op,
            commands::toolchain::list_toolchain_versions,
            commands::toolchain::check_toolchain_update,
            commands::hidden::set_hidden_item,
            commands::pin::list_pinned_commands,
            commands::pin::set_pinned_command,
            commands::pin::import_command_cards,
            commands::pin::change_command_card,
            commands::report::list_report_history,
            commands::report::get_report_history,
            commands::report::delete_report_history,
            commands::report::get_calendar_meta,
            commands::report::get_holiday_data,
            commands::report::get_reports_by_date,
            commands::report::get_reports_by_range,
            commands::report::get_work_week_ranges,
            commands::report::plan_batch_report_ranges,
            commands::report::list_report_dates,
            commands::report::list_report_schedules,
            commands::report::save_report_schedules,
            commands::report::run_report_schedule_now,
            commands::report::list_report_authors,
            commands::notify::list_notify_channels,
            commands::notify::save_notify_channels,
            // 单渠道增量写:避免 GUI 整表覆盖删掉并发 CLI 新增的渠道
            commands::notify::upsert_notify_channel,
            commands::notify::patch_notify_channel,
            commands::notify::delete_notify_channel_by_id,
            commands::notify::test_notify_channel,
            commands::notify::list_notify_log,
            commands::notify::notify_app_update,
            commands::git::list_system_schedules,
            commands::git::save_system_schedule,
            commands::wiki::get_wiki_dir,
            commands::wiki::load_wiki_config,
            commands::wiki::save_wiki_config,
            commands::wiki::load_wiki,
            commands::wiki::has_wiki,
            commands::wiki::delete_wiki,
            commands::wiki::open_wiki_dir,
            commands::agent::agent_list,
            commands::agent::conflict::resolve_git_conflicts_with_agent,
            commands::agent::acp_start,
            commands::agent::acp_prompt,
            commands::agent::acp_cancel,
            commands::agent::acp_test,
            commands::ai::ai_config_get,
            commands::ai::ai_config_save,
            commands::ai::ai_config_reveal,
            commands::ai::ai_config_builtin_providers,
            commands::ai::ai_cc_switch_providers,
            commands::ai::scan_project_ai_assets,
            commands::ai::project_ai_targets,
            commands::ai::global_ai_resources,
            commands::ai::global_ai_assign,
            commands::ai::global_ai_import,
            commands::ai::project_ai_resources,
            commands::ai::project_ai_add,
            commands::ai::project_ai_assign,
            commands::ai::project_ai_assign_local,
            commands::ai::project_ai_remove,
            commands::ai::project_ai_repair,
            commands::ai::project_ai_import,
            commands::ai::project_ai_claim_local,
            commands::ai::project_ai_delete_unmanaged,
            commands::ai::rl_library_info,
            commands::ai::rl_library_open_dir,
            commands::ai::rl_skill_list,
            commands::ai::rl_skill_group_create,
            commands::ai::rl_skill_group_rename,
            commands::ai::rl_skill_group_delete,
            commands::ai::rl_skill_group_reorder,
            commands::ai::rl_skill_group_set_skills,
            commands::ai::rl_skill_open_dir,
            commands::ai::rl_skill_create,
            commands::ai::rl_skill_update,
            commands::ai::rl_skill_delete,
            commands::ai::rl_skill_import_folder,
            commands::ai::rl_skill_import_archive,
            commands::ai::rl_skill_import_url,
            commands::ai::rl_skill_body_read,
            commands::ai::rl_skill_body_write,
            commands::ai::rl_skill_tokens,
            commands::ai::rl_skill_dir_path,
            commands::ai::rl_skill_file_read,
            commands::ai::rl_skill_scan,
            commands::ai::skill_dir_overview,
            commands::ai::skill_dir_file_read,
            commands::ai::skill_dir_scan,
            commands::ai::rl_marketplace_list,
            commands::ai::rl_marketplace_audits,
            commands::ai::rl_marketplace_audit_detail,
            commands::ai::rl_marketplace_install,
            commands::ai::rl_marketplace_check_updates,
            commands::ai::rl_marketplace_update_skill,
            commands::ai::rl_mcp_list,
            commands::ai::rl_mcp_create,
            commands::ai::rl_mcp_update,
            commands::ai::rl_mcp_delete,
            commands::ai::rl_mcp_import,
            commands::ai::rl_remote_configure,
            commands::ai::rl_remote_remove,
            commands::ai::rl_sync_status,
            commands::ai::rl_sync_once,
            commands::ai::rl_resolve_fork,
            commands::ai::ai_list_models,
            commands::ai::ai_test_connection,
            commands::ai::ai_translate_markdown,
            commands::ai::ai_generate_commit_message,
            commands::ai::ai_generate_agents_md,
            commands::ai::ai_generate_and_save_report,
            commands::ai::ai_generate_and_save_reports,
            commands::ai::ai_generate_batch_reports,
            commands::ai::ai_generate_wiki,
            commands::ai::ai_regenerate_wiki_page,
            commands::ai::ai_update_wiki,
            commands::ai::ai_cancel_run,
            commands::usage::get_ai_usage_summary,
            commands::usage::list_ai_usage_log,
            commands::usage::clear_ai_usage_log,
            commands::chat::chat_send,
            commands::chat::chat_abort,
            commands::chat::chat_new_session,
            commands::chat::chat_history_get,
            commands::chat::chat_history_save,
            commands::chat::chat_history_select,
            commands::chat::chat_history_delete,
            commands::chat::chat_truncate_last_turn,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        // 事件循环回调。直接传函数项(而非包一层闭包):
        // `clippy::redundant_closure`(由 `-D warnings` 升级成 error)会把
        // `|app_handle, event| handle_run_event(app_handle, event)` 打红。
        // 参数名保持 `app_handle` 而不加下划线:macOS 分支真的在用它,
        // 加了下划线会撞 `clippy::used_underscore_binding`(pedantic)。
        // Windows/Linux 上该参数的使用者由 `handle_run_event` 的兑底分支声明。
        .run(handle_run_event);
}

/// 事件循环回调的本体。
///
/// 单拉出来一个函数(而不是闭包里直接 `match`)有两个原因:
/// 1. Windows/Linux 上 `RunEvent::Reopen` 不存在(该变体在 Tauri 里是 macOS 专属),
///    `app_handle` 于是无任何使用者,`clippy --all-targets -- -D warnings` 会把未使用
///    的参数打成 error——非 macOS 分支里显式 `let _ = app_handle;` 消费一次即可,
///    比给参数加下划线前缀干净(`used_underscore_binding` 不会误报);
/// 2. 让 `lib.rs` 里「Reopen 真接上了」与「Exit 仍会清理子进程」两件事在源码上各自成段,
///    接线钉(`tray::tests::run_event_loop_wires_reopen_to_restore`)可以精确取到它们。
fn handle_run_event(app_handle: &tauri::AppHandle, event: tauri::RunEvent) {
    match event {
        // macOS 点击 Dock 图标:AppKit 的 applicationShouldHandleReopen 转成 Reopen 事件。
        // 此前这里只处理 Exit,未接 Reopen,于是 red-close 隐藏主窗口后点 Dock 图标
        // 整条路径没有任何响应(只有标题栏双击经 drag.js 缩放才看起来「能打开」)。
        // 走与托盘双击 / 菜单「显示主窗口」同一个 show_main_window,三个入口语义一致。
        //
        // `has_visible_windows` 原样交给 tray::reopen_branch：那里**有意忽略**该值
        // （它是「全应用是否有任何可见窗口」，托盘弹窗开着时为 true 而主窗口仍可能隐藏）。
        // 刻意**不**在这里写 `if has_visible_windows { 不恢复 }`：那正是本次缺陷的坑，
        // 且会让「弹窗开着 + 主窗口隐藏 + 点 Dock」依旧无反应。
        // 这条不变式由 `tray::tests` 的行为断言守护（计数桩 + 传值穿透，不是源码文本）。
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows,
            ..
        } => tray::handle_macos_reopen(app_handle, has_visible_windows),
        tauri::RunEvent::ExitRequested { code, api, .. } if code.is_none() || code == Some(0) => {
            service_exit::request(app_handle, api)
        }
        // 事件循环退出前(正常关闭 / 退出到托盘 / 系统关机销毁窗口):
        // 杀掉所有仍在运行的 git/agent 子进程,避免其成为孤儿
        tauri::RunEvent::Exit => {
            commands::git::cleanup_on_exit();
            commands::agent::cleanup_on_exit();
        }
        // 兜底分支兼作「`app_handle` 在本平台确实被用到」的声明:Windows/Linux 上
        // `RunEvent::Reopen` 分支不存在(该变体是 macOS 专属),若不在这里引用一次,
        // `clippy --all-targets -- -D warnings` 会把未使用的函数参数打成 error。
        // 用 `let _ = app_handle;`(而不是把参数写成 `_app_handle`)是为了避开
        // `used_underscore_binding` 对 macOS 那个真实使用的误报。
        //
        // ⚠️ 新增需要处理的 `RunEvent` 变体必须在此**显式加一条 arm**:
        // 这条 `_` 会静默吞掉所有未列出的变体,不报错也不提醒。
        _ => {
            let _ = app_handle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::merge_webview2_browser_args;

    #[test]
    fn webview2_args_enable_required_features_from_scratch() {
        assert_eq!(
            merge_webview2_browser_args(""),
            "--enable-features=msWebView2EnableDraggableRegions"
        );
    }

    #[test]
    fn webview2_args_keep_user_args_and_merge_enable_features() {
        // Chromium 的 --enable-features 以最后一次出现为准:并入同一个列表,
        // 用户自己开的特性才不会被应用追加的那一个顶掉
        let merged = merge_webview2_browser_args("--flag=1 --enable-features=Foo --flag=2");
        assert_eq!(
            merged,
            "--flag=1 --enable-features=Foo,msWebView2EnableDraggableRegions --flag=2"
        );
        assert_eq!(merged.matches("--enable-features").count(), 1);
    }

    #[test]
    fn webview2_args_merge_is_idempotent() {
        let once = merge_webview2_browser_args("--enable-features=Foo");
        assert_eq!(merge_webview2_browser_args(&once), once);
    }
}
