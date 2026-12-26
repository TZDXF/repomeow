//! macOS 原生系统菜单栏(NSMenu)。
//!
//! Windows/Linux 维持无边框窗口与原行为,不注册应用菜单(`configure_builder` 原样返回 builder);
//! 语言与前端 `settings.json` 的 `language` 键一致:启动时后端直接读取该文件,切换语言时前端调用
//! `set_app_menu_language` 重建菜单。纯菜单结构由 `build_menu_spec` 生成,与 Tauri 菜单对象解耦便于单测。

#[cfg(target_os = "macos")]
use tauri::Manager;

use crate::error::AppResult;

/// 「设置…」菜单项与点击后通知前端跳转的自定义 ID / 事件名(避开托盘 `tray-open`/`tray-quit`
/// 以及 Tauri 内置 `__tauri_window_menu__`/`__tauri_help_menu__`)。
#[cfg(any(target_os = "macos", test))]
pub(crate) const SETTINGS_MENU_ITEM_ID: &str = "app-menu-settings";
#[cfg(any(target_os = "macos", test))]
pub(crate) const HELP_REPO_MENU_ITEM_ID: &str = "app-menu-help-repository";
#[cfg(any(target_os = "macos", test))]
pub(crate) const HELP_ISSUES_MENU_ITEM_ID: &str = "app-menu-help-issues";
#[cfg(target_os = "macos")]
pub(crate) const OPEN_SETTINGS_EVENT: &str = "main://open-settings";

#[cfg(any(target_os = "macos", test))]
pub(crate) const APP_BRAND_NAME: &str = "RepoMeow";
#[cfg(any(target_os = "macos", test))]
pub(crate) const SETTINGS_ACCELERATOR: &str = "Cmd+,";

#[cfg(any(target_os = "macos", test))]
const REPO_URL: &str = "https://github.com/TZDXF/repomeow";
#[cfg(any(target_os = "macos", test))]
const REPO_ISSUES_URL: &str = "https://github.com/TZDXF/repomeow/issues";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuLanguage {
    ZhCn,
    EnUs,
}

impl MenuLanguage {
    /// 与前端 settings store 的默认值一致:除明确 `en-US` 外都按 `zh-CN`。
    pub(crate) fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("en-US") => Self::EnUs,
            _ => Self::ZhCn,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MenuTexts {
    file_title: &'static str,
    edit_title: &'static str,
    view_title: &'static str,
    window_title: &'static str,
    help_title: &'static str,
    about: &'static str,
    settings: &'static str,
    services: &'static str,
    hide: &'static str,
    hide_others: &'static str,
    show_all: &'static str,
    quit: &'static str,
    close_window: &'static str,
    undo: &'static str,
    redo: &'static str,
    cut: &'static str,
    copy: &'static str,
    paste: &'static str,
    select_all: &'static str,
    fullscreen: &'static str,
    minimize: &'static str,
    maximize: &'static str,
    help_repository: &'static str,
    help_issues: &'static str,
}

#[cfg(any(target_os = "macos", test))]
impl MenuTexts {
    fn for_language(language: MenuLanguage) -> Self {
        match language {
            MenuLanguage::ZhCn => Self {
                file_title: "文件",
                edit_title: "编辑",
                view_title: "显示",
                window_title: "窗口",
                help_title: "帮助",
                about: "关于 RepoMeow",
                settings: "设置…",
                services: "服务",
                hide: "隐藏 RepoMeow",
                hide_others: "隐藏其他",
                show_all: "全部显示",
                quit: "退出 RepoMeow",
                close_window: "关闭窗口",
                undo: "撤销",
                redo: "重做",
                cut: "剪切",
                copy: "拷贝",
                paste: "粘贴",
                select_all: "全选",
                fullscreen: "切换全屏",
                minimize: "最小化",
                maximize: "最大化",
                help_repository: "GitHub 仓库",
                help_issues: "问题反馈",
            },
            MenuLanguage::EnUs => Self {
                file_title: "File",
                edit_title: "Edit",
                view_title: "View",
                window_title: "Window",
                help_title: "Help",
                about: "About RepoMeow",
                settings: "Settings…",
                services: "Services",
                hide: "Hide RepoMeow",
                hide_others: "Hide Others",
                show_all: "Show All",
                quit: "Quit RepoMeow",
                close_window: "Close Window",
                undo: "Undo",
                redo: "Redo",
                cut: "Cut",
                copy: "Copy",
                paste: "Paste",
                select_all: "Select All",
                fullscreen: "Toggle Full Screen",
                minimize: "Minimize",
                maximize: "Maximize",
                help_repository: "GitHub Repository",
                help_issues: "Report an Issue",
            },
        }
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MenuItemSpec {
    Separator,
    About {
        text: String,
    },
    Settings {
        text: String,
        accelerator: &'static str,
    },
    Services {
        text: String,
    },
    Hide {
        text: String,
    },
    HideOthers {
        text: String,
    },
    ShowAll {
        text: String,
    },
    Quit {
        text: String,
    },
    CloseWindow {
        text: String,
    },
    Undo {
        text: String,
    },
    Redo {
        text: String,
    },
    Cut {
        text: String,
    },
    Copy {
        text: String,
    },
    Paste {
        text: String,
    },
    SelectAll {
        text: String,
    },
    Fullscreen {
        text: String,
    },
    Minimize {
        text: String,
    },
    Maximize {
        text: String,
    },
    OpenUrl {
        id: &'static str,
        text: String,
        url: &'static str,
    },
}

#[cfg(any(target_os = "macos", test))]
impl MenuItemSpec {
    #[cfg(test)]
    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::Separator => None,
            Self::About { text }
            | Self::Settings { text, .. }
            | Self::Services { text }
            | Self::Hide { text }
            | Self::HideOthers { text }
            | Self::ShowAll { text }
            | Self::Quit { text }
            | Self::CloseWindow { text }
            | Self::Undo { text }
            | Self::Redo { text }
            | Self::Cut { text }
            | Self::Copy { text }
            | Self::Paste { text }
            | Self::SelectAll { text }
            | Self::Fullscreen { text }
            | Self::Minimize { text }
            | Self::Maximize { text }
            | Self::OpenUrl { text, .. } => Some(text.as_str()),
        }
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubmenuSpec {
    pub id: &'static str,
    pub title: String,
    pub items: Vec<MenuItemSpec>,
}

/// 按 macOS HIG 生成菜单结构:应用菜单 / 文件 / 编辑 / 显示 / 窗口 / 帮助。
/// 窗口菜单使用 `WINDOW_SUBMENU_ID`,帮助菜单使用 `HELP_SUBMENU_ID`,
/// Tauri 的 `init_app_menu` 会据此调用 NSApp 的 windowsMenu / helpMenu(自动补窗口列表与菜单搜索)。
#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_menu_spec(language: MenuLanguage) -> Vec<SubmenuSpec> {
    let t = MenuTexts::for_language(language);
    vec![
        SubmenuSpec {
            id: "app-menu-application",
            title: APP_BRAND_NAME.to_string(),
            items: vec![
                MenuItemSpec::About {
                    text: t.about.to_string(),
                },
                MenuItemSpec::Settings {
                    text: t.settings.to_string(),
                    accelerator: SETTINGS_ACCELERATOR,
                },
                MenuItemSpec::Separator,
                MenuItemSpec::Services {
                    text: t.services.to_string(),
                },
                MenuItemSpec::Separator,
                MenuItemSpec::Hide {
                    text: t.hide.to_string(),
                },
                MenuItemSpec::HideOthers {
                    text: t.hide_others.to_string(),
                },
                MenuItemSpec::ShowAll {
                    text: t.show_all.to_string(),
                },
                MenuItemSpec::Separator,
                MenuItemSpec::Quit {
                    text: t.quit.to_string(),
                },
            ],
        },
        SubmenuSpec {
            id: "app-menu-file",
            title: t.file_title.to_string(),
            items: vec![MenuItemSpec::CloseWindow {
                text: t.close_window.to_string(),
            }],
        },
        SubmenuSpec {
            id: "app-menu-edit",
            title: t.edit_title.to_string(),
            items: vec![
                MenuItemSpec::Undo {
                    text: t.undo.to_string(),
                },
                MenuItemSpec::Redo {
                    text: t.redo.to_string(),
                },
                MenuItemSpec::Separator,
                MenuItemSpec::Cut {
                    text: t.cut.to_string(),
                },
                MenuItemSpec::Copy {
                    text: t.copy.to_string(),
                },
                MenuItemSpec::Paste {
                    text: t.paste.to_string(),
                },
                MenuItemSpec::SelectAll {
                    text: t.select_all.to_string(),
                },
            ],
        },
        SubmenuSpec {
            id: "app-menu-view",
            title: t.view_title.to_string(),
            items: vec![MenuItemSpec::Fullscreen {
                text: t.fullscreen.to_string(),
            }],
        },
        SubmenuSpec {
            id: tauri::menu::WINDOW_SUBMENU_ID,
            title: t.window_title.to_string(),
            items: vec![
                MenuItemSpec::Minimize {
                    text: t.minimize.to_string(),
                },
                MenuItemSpec::Maximize {
                    text: t.maximize.to_string(),
                },
                MenuItemSpec::Separator,
                MenuItemSpec::CloseWindow {
                    text: t.close_window.to_string(),
                },
            ],
        },
        SubmenuSpec {
            id: tauri::menu::HELP_SUBMENU_ID,
            title: t.help_title.to_string(),
            items: vec![
                MenuItemSpec::OpenUrl {
                    id: HELP_REPO_MENU_ITEM_ID,
                    text: t.help_repository.to_string(),
                    url: REPO_URL,
                },
                MenuItemSpec::OpenUrl {
                    id: HELP_ISSUES_MENU_ITEM_ID,
                    text: t.help_issues.to_string(),
                    url: REPO_ISSUES_URL,
                },
            ],
        },
    ]
}

#[cfg(any(target_os = "macos", test))]
fn menu_language_from_json(content: &str) -> MenuLanguage {
    let language = serde_json::from_str::<serde_json::Value>(content)
        .ok()
        .and_then(|value| {
            value
                .get("language")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        });
    MenuLanguage::from_setting(language.as_deref())
}

#[cfg(target_os = "macos")]
fn read_initial_menu_language(app: &tauri::AppHandle) -> MenuLanguage {
    crate::app_data_dir(app)
        .ok()
        .and_then(|dir| std::fs::read_to_string(dir.join("settings.json")).ok())
        .map_or(MenuLanguage::ZhCn, |content| {
            menu_language_from_json(&content)
        })
}

/// 仅 macOS 挂接应用菜单与菜单事件;其他平台保持 Tauri 原默认(不创建应用菜单)。
pub(crate) fn configure_builder(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    #[cfg(target_os = "macos")]
    {
        builder
            .menu(|app| build_macos_menu(app, read_initial_menu_language(app)))
            .on_menu_event(handle_menu_event)
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder
    }
}

#[cfg(target_os = "macos")]
fn build_macos_menu(
    app: &tauri::AppHandle,
    language: MenuLanguage,
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{
        AboutMetadata, IsMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu,
    };

    let mut submenus = Vec::new();
    for submenu_spec in build_menu_spec(language) {
        let mut items: Vec<MenuItemKind<tauri::Wry>> = Vec::with_capacity(submenu_spec.items.len());
        for item_spec in &submenu_spec.items {
            let kind = match item_spec {
                MenuItemSpec::Separator => {
                    MenuItemKind::Predefined(PredefinedMenuItem::separator(app)?)
                }
                MenuItemSpec::About { text } => {
                    let metadata = AboutMetadata {
                        name: Some(APP_BRAND_NAME.to_string()),
                        version: Some(app.package_info().version.to_string()),
                        copyright: app.config().bundle.copyright.clone(),
                        authors: app
                            .config()
                            .bundle
                            .publisher
                            .clone()
                            .map(|publisher| vec![publisher]),
                        ..Default::default()
                    };
                    MenuItemKind::Predefined(PredefinedMenuItem::about(
                        app,
                        Some(text),
                        Some(metadata),
                    )?)
                }
                MenuItemSpec::Settings { text, accelerator } => MenuItemKind::MenuItem(
                    MenuItem::with_id(app, SETTINGS_MENU_ITEM_ID, text, true, Some(*accelerator))?,
                ),
                MenuItemSpec::Services { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::services(app, Some(text))?)
                }
                MenuItemSpec::Hide { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::hide(app, Some(text))?)
                }
                MenuItemSpec::HideOthers { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::hide_others(app, Some(text))?)
                }
                MenuItemSpec::ShowAll { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::show_all(app, Some(text))?)
                }
                MenuItemSpec::Quit { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::quit(app, Some(text))?)
                }
                MenuItemSpec::CloseWindow { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::close_window(app, Some(text))?)
                }
                MenuItemSpec::Undo { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::undo(app, Some(text))?)
                }
                MenuItemSpec::Redo { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::redo(app, Some(text))?)
                }
                MenuItemSpec::Cut { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::cut(app, Some(text))?)
                }
                MenuItemSpec::Copy { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::copy(app, Some(text))?)
                }
                MenuItemSpec::Paste { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::paste(app, Some(text))?)
                }
                MenuItemSpec::SelectAll { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::select_all(app, Some(text))?)
                }
                MenuItemSpec::Fullscreen { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::fullscreen(app, Some(text))?)
                }
                MenuItemSpec::Minimize { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::minimize(app, Some(text))?)
                }
                MenuItemSpec::Maximize { text } => {
                    MenuItemKind::Predefined(PredefinedMenuItem::maximize(app, Some(text))?)
                }
                MenuItemSpec::OpenUrl { id, text, .. } => {
                    MenuItemKind::MenuItem(MenuItem::with_id(app, *id, text, true, None::<&str>)?)
                }
            };
            items.push(kind);
        }
        let item_refs: Vec<&dyn IsMenuItem<tauri::Wry>> = items
            .iter()
            .map(|item| item as &dyn IsMenuItem<tauri::Wry>)
            .collect();
        submenus.push(Submenu::with_id_and_items(
            app,
            submenu_spec.id,
            &submenu_spec.title,
            true,
            &item_refs,
        )?);
    }

    let submenu_refs: Vec<&dyn IsMenuItem<tauri::Wry>> = submenus
        .iter()
        .map(|submenu| submenu as &dyn IsMenuItem<tauri::Wry>)
        .collect();
    Menu::with_items(app, &submenu_refs)
}

#[cfg(target_os = "macos")]
fn handle_menu_event(app: &tauri::AppHandle, event: tauri::menu::MenuEvent) {
    use tauri_plugin_opener::OpenerExt;

    match event.id().as_ref() {
        SETTINGS_MENU_ITEM_ID => {
            // 与托盘「显示主窗口」一致还原主窗口(unminimize/show/focus),再通知主窗口跳设置页。
            // 直接发给 main 窗口,避免托盘迷你弹窗等辅助窗口的路由跟着跳走。
            crate::tray::show_main_window(app, None);
            if let Some(window) = app.get_webview_window(crate::tray::MAIN_WINDOW_LABEL) {
                let _ = tauri::Emitter::emit(&window, OPEN_SETTINGS_EVENT, ());
            }
        }
        HELP_REPO_MENU_ITEM_ID => {
            let _ = app.opener().open_url(REPO_URL, None::<&str>);
        }
        HELP_ISSUES_MENU_ITEM_ID => {
            let _ = app.opener().open_url(REPO_ISSUES_URL, None::<&str>);
        }
        _ => {}
    }
}

/// 前端切换语言后调用,立即重建 macOS 原生菜单;非 macOS 为安全 no-op。
#[tauri::command]
pub fn set_app_menu_language(app: tauri::AppHandle, language: String) -> AppResult<()> {
    let language = MenuLanguage::from_setting(Some(&language));
    #[cfg(target_os = "macos")]
    {
        let menu = build_macos_menu(&app, language).map_err(|err| {
            crate::error::AppError::coded(crate::error::ErrorCode::IoError, err.to_string())
        })?;
        app.set_menu(menu).map_err(|err| {
            crate::error::AppError::coded(crate::error::ErrorCode::IoError, err.to_string())
        })?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, language);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_submenu<'a>(spec: &'a [SubmenuSpec], id: &str) -> &'a SubmenuSpec {
        spec.iter()
            .find(|submenu| submenu.id == id)
            .unwrap_or_else(|| panic!("missing submenu {id}"))
    }

    #[test]
    fn startup_language_reads_settings_json_directly() {
        assert_eq!(
            menu_language_from_json(r#"{"language":"en-US"}"#),
            MenuLanguage::EnUs
        );
        assert_eq!(
            menu_language_from_json(r#"{"language":"zh-CN"}"#),
            MenuLanguage::ZhCn
        );
        assert_eq!(menu_language_from_json("not json"), MenuLanguage::ZhCn);
        assert_eq!(menu_language_from_json("{}"), MenuLanguage::ZhCn);
    }

    #[test]
    fn language_follows_setting_with_chinese_default() {
        assert_eq!(
            MenuLanguage::from_setting(Some("en-US")),
            MenuLanguage::EnUs
        );
        assert_eq!(
            MenuLanguage::from_setting(Some("zh-CN")),
            MenuLanguage::ZhCn
        );
        assert_eq!(MenuLanguage::from_setting(None), MenuLanguage::ZhCn);
        assert_eq!(
            MenuLanguage::from_setting(Some("other")),
            MenuLanguage::ZhCn
        );
    }

    #[test]
    fn app_menu_brand_about_settings_and_standard_items() {
        for (language, about, settings, hide, hide_others, show_all, quit) in [
            (
                MenuLanguage::ZhCn,
                "关于 RepoMeow",
                "设置…",
                "隐藏 RepoMeow",
                "隐藏其他",
                "全部显示",
                "退出 RepoMeow",
            ),
            (
                MenuLanguage::EnUs,
                "About RepoMeow",
                "Settings…",
                "Hide RepoMeow",
                "Hide Others",
                "Show All",
                "Quit RepoMeow",
            ),
        ] {
            let spec = build_menu_spec(language);
            let app_menu = &spec[0];
            assert_eq!(app_menu.title, "RepoMeow");
            assert_eq!(app_menu.items.len(), 10);
            assert_eq!(
                app_menu.items[0],
                MenuItemSpec::About {
                    text: about.to_string()
                }
            );
            assert_eq!(
                app_menu.items[1],
                MenuItemSpec::Settings {
                    text: settings.to_string(),
                    accelerator: "Cmd+,"
                }
            );
            assert_eq!(app_menu.items[2], MenuItemSpec::Separator);
            assert!(matches!(app_menu.items[3], MenuItemSpec::Services { .. }));
            assert_eq!(app_menu.items[4], MenuItemSpec::Separator);
            assert_eq!(
                app_menu.items[5],
                MenuItemSpec::Hide {
                    text: hide.to_string()
                }
            );
            assert_eq!(
                app_menu.items[6],
                MenuItemSpec::HideOthers {
                    text: hide_others.to_string()
                }
            );
            assert_eq!(
                app_menu.items[7],
                MenuItemSpec::ShowAll {
                    text: show_all.to_string()
                }
            );
            assert_eq!(app_menu.items[8], MenuItemSpec::Separator);
            assert_eq!(
                app_menu.items[9],
                MenuItemSpec::Quit {
                    text: quit.to_string()
                }
            );
        }
    }

    #[test]
    fn submenu_titles_and_edit_window_items_are_localized() {
        for (language, titles, edit_texts) in [
            (
                MenuLanguage::ZhCn,
                ["RepoMeow", "文件", "编辑", "显示", "窗口", "帮助"],
                ["撤销", "重做", "剪切", "拷贝", "粘贴", "全选"],
            ),
            (
                MenuLanguage::EnUs,
                ["RepoMeow", "File", "Edit", "View", "Window", "Help"],
                ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"],
            ),
        ] {
            let spec = build_menu_spec(language);
            assert_eq!(
                spec.iter()
                    .map(|submenu| submenu.title.as_str())
                    .collect::<Vec<_>>(),
                titles
            );

            let edit = find_submenu(&spec, "app-menu-edit");
            assert_eq!(
                edit.items
                    .iter()
                    .filter_map(MenuItemSpec::text)
                    .collect::<Vec<_>>(),
                edit_texts
            );
            assert!(matches!(edit.items[2], MenuItemSpec::Separator));

            let window = find_submenu(&spec, tauri::menu::WINDOW_SUBMENU_ID);
            assert!(matches!(window.items[0], MenuItemSpec::Minimize { .. }));
            assert!(matches!(window.items[1], MenuItemSpec::Maximize { .. }));
            assert_eq!(window.items[2], MenuItemSpec::Separator);
            assert!(matches!(window.items[3], MenuItemSpec::CloseWindow { .. }));

            let help = find_submenu(&spec, tauri::menu::HELP_SUBMENU_ID);
            assert_eq!(help.items.len(), 2);

            // 所有标题/菜单项文案都不得残留小写包名 repomeow
            for submenu in &spec {
                assert!(!submenu.title.contains("repomeow"));
                for item in &submenu.items {
                    if let Some(text) = item.text() {
                        assert!(
                            !text.contains("repomeow"),
                            "unexpected lowercase brand: {text}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn custom_ids_do_not_collide_with_builtin_or_tray_ids() {
        for id in [
            SETTINGS_MENU_ITEM_ID,
            HELP_REPO_MENU_ITEM_ID,
            HELP_ISSUES_MENU_ITEM_ID,
            "app-menu-application",
            "app-menu-file",
            "app-menu-edit",
            "app-menu-view",
        ] {
            assert!(!id.starts_with("__tauri_"));
            assert!(!id.starts_with("tray-"));
            assert_ne!(id, tauri::menu::WINDOW_SUBMENU_ID);
            assert_ne!(id, tauri::menu::HELP_SUBMENU_ID);
        }
    }
}
