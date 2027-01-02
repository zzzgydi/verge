use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use futures::StreamExt;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
    notification::Notification,
    v_flex,
};
use gpui_kit::*;

use crate::assets::Assets;

use crate::domain::{
    AppCommand, AppCommandOutput, CommandActor, CommandApproval, CommandContext, CommandRisk,
    RunMode, RuntimeCommand, SystemProxyCommand, SystemProxyState, UpdateTarget,
};
use crate::i18n::{self, Lang, tr};
use crate::ipc::{ClientEvent, ConnectError, IpcClient};
use crate::pages::settings::SettingsCategory;
use crate::platform::{
    MacNotifier, ProcessRunner, daemon_socket_path, redirect_stderr_to_log, spawn_daemon_child,
};
use crate::tap::{TapCommand, TapCommandOutput, TapCoreUpdateStatus, sidecar::TAP_GITHUB_URL};
use crate::ui::{Page, UiAction, UiRequest, UiResponse};
use crate::view::{
    GoToConnections, GoToDesignSystem, GoToHome, GoToLogs, GoToMitm, GoToProfiles, GoToProxies,
    GoToRules, GoToSettings, GoToTest, MainView, RefreshPage,
};

#[cfg(test)]
#[path = "dialog_mechanism_tests.rs"]
mod dialog_mechanism_tests;

pub(crate) const VERGE_GITHUB_URL: &str = "https://github.com/zzzgydi/verge";
pub(crate) const VERGE_AUTHOR_URL: &str = "https://github.com/zzzgydi";

struct CurrentAppLang(Lang);

impl Global for CurrentAppLang {}

struct MainWindowRef {
    window: AnyWindowHandle,
    view: WeakEntity<MainView>,
    #[cfg(target_os = "macos")]
    full_screen_host: Option<crate::platform::window_drag::FullScreenHost>,
    #[cfg(target_os = "macos")]
    drag: Option<crate::platform::window_drag::WindowDrag>,
}

impl Global for MainWindowRef {}

fn with_main_view(
    cx: &mut App,
    activate: bool,
    action: impl FnOnce(&mut MainView, &mut Window, &mut Context<MainView>) + 'static,
) -> bool {
    let Some((window, view)) = cx
        .try_global::<MainWindowRef>()
        .map(|entry| (entry.window, entry.view.clone()))
    else {
        return false;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            if activate {
                foreground_window(window, cx);
            }
            let _ = view.update(cx, |view, cx| {
                action(view, window, cx);
            });
        });
    });
    true
}

pub(crate) fn open_directory(directory: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("/usr/bin/open");
        command.arg(directory);
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(directory);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer");
        command.arg(directory);
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = directory;
        return Err("opening directories is not supported on this platform".into());
    }
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    {
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

pub(crate) fn resolve_validated_backup_directory(
    data_dir: &Path,
    backup_dir: &Path,
) -> Result<PathBuf, String> {
    let backups_root = crate::config::DataPaths::new(data_dir).backups_dir();
    let backups_meta = std::fs::symlink_metadata(&backups_root)
        .map_err(|error| format!("backups directory is unavailable: {error}"))?;
    if backups_meta.file_type().is_symlink() || !backups_meta.file_type().is_dir() {
        return Err("backups directory cannot be a symlink or non-directory".into());
    }
    let canonical_root = dunce::canonicalize(&backups_root)
        .map_err(|error| format!("backups directory is unavailable: {error}"))?;

    // Reject symlinks on `backup_dir` itself and on every component under `<data_dir>/backups/`.
    if let Ok(rel) = backup_dir.strip_prefix(&backups_root) {
        let mut cursor = backups_root.clone();
        for component in rel.components() {
            match component {
                std::path::Component::Normal(part) => {
                    cursor.push(part);
                    let meta = std::fs::symlink_metadata(&cursor)
                        .map_err(|error| format!("backup folder not found: {error}"))?;
                    if meta.file_type().is_symlink() {
                        return Err("backup path cannot contain symlinks".into());
                    }
                }
                std::path::Component::CurDir => {}
                _ => return Err("backup path is outside Verge backups directory".into()),
            }
        }
    } else if let Ok(rel) = backup_dir.strip_prefix(&canonical_root) {
        let mut cursor = canonical_root.clone();
        for component in rel.components() {
            match component {
                std::path::Component::Normal(part) => {
                    cursor.push(part);
                    let meta = std::fs::symlink_metadata(&cursor)
                        .map_err(|error| format!("backup folder not found: {error}"))?;
                    if meta.file_type().is_symlink() {
                        return Err("backup path cannot contain symlinks".into());
                    }
                }
                std::path::Component::CurDir => {}
                _ => return Err("backup path is outside Verge backups directory".into()),
            }
        }
    } else {
        return Err("backup path is outside Verge backups directory".into());
    }

    let canonical_target = dunce::canonicalize(backup_dir)
        .map_err(|error| format!("backup folder not found: {error}"))?;
    if !canonical_target.is_dir() {
        return Err("backup path is not a directory".into());
    }
    if canonical_target == canonical_root || !canonical_target.starts_with(&canonical_root) {
        return Err("backup path is outside Verge backups directory".into());
    }
    Ok(canonical_target)
}

pub(crate) fn open_quarantine_backup_directory(
    data_dir: &Path,
    backup_dir: &Path,
) -> Result<(), String> {
    let validated = resolve_validated_backup_directory(data_dir, backup_dir)?;
    open_directory(&validated)
}

fn open_data_directory() {
    let Ok(directory) = crate::daemon::data_directory() else {
        return;
    };
    let _ = std::fs::create_dir_all(&directory);
    let _ = open_directory(&directory);
}

/// 使用平台默认方式打开外部链接，并在后台线程 `.wait()` 回收子进程防僵尸。
pub(crate) fn open_external_url(url: &str) {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("/usr/bin/open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "windows")]
    {
        windows_shell_open(url);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = url;
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn about_app_version() -> String {
    let raw = crate::platform::current_app_bundle()
        .and_then(|bundle| crate::platform::bundle_short_version(&bundle).ok())
        .filter(|version| !version.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    format!("v{trimmed}")
}

pub(crate) fn open_about_verge_dialog(window: &mut Window, cx: &mut App) {
    let lang = cx
        .try_global::<CurrentAppLang>()
        .map_or(Lang::En, |current| current.0);
    let app_name = crate::identity::AppChannel::current().name();
    let version = about_app_version();

    window.open_dialog(cx, move |dialog, _, cx| {
        let dark = cx.theme().mode.is_dark();
        let hairline = cx.theme().border;
        let version_text = version.clone();

        let brand_badge = div()
            .size(px(52.))
            .rounded_2xl()
            .bg(cx.theme().group_box)
            .border_1()
            .border_color(
                cx.theme()
                    .list_active_border
                    .opacity(if dark { 0.48 } else { 0.65 }),
            )
            .shadow(crate::appearance::elevated_pill_shadows(cx))
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path("branding/logo.svg")
                    .size(px(28.))
                    .text_color(cx.theme().primary),
            );

        let body = v_flex()
            .debug_selector(|| "about-verge-dialog".into())
            .w_full()
            .gap_4()
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(brand_badge)
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .text_lg()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(app_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .font_features(crate::appearance::tabular_nums())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(version_text),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_center()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "about.tagline")),
                    ),
            )
            .child(div().w_full().h(px(1.)).bg(hairline))
            .child(
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "about.author")),
                            )
                            .child(
                                Button::new("about-verge-author")
                                    .debug_selector(|| "about-verge-author".into())
                                    .small()
                                    .ghost()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .font_medium()
                                            .child("zzzgydi")
                                            .child(Icon::new(IconName::ExternalLink).xsmall()),
                                    )
                                    .on_click(|_, _, _| {
                                        open_external_url(VERGE_AUTHOR_URL);
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "about.license")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(tr(lang, "about.license_value")),
                            ),
                    ),
            );

        dialog
            .title(tr(lang, "about.title"))
            .width(px(368.))
            .child(body)
            .footer(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        Button::new("about-verge-github")
                            .debug_selector(|| "about-verge-github".into())
                            .small()
                            .outline()
                            .icon(Icon::new(IconName::Github).size(px(14.)))
                            .label(tr(lang, "about.github_repo"))
                            .on_click(|_, _, _| {
                                open_external_url(VERGE_GITHUB_URL);
                            }),
                    )
                    .child(
                        Button::new("about-verge-close")
                            .debug_selector(|| "about-verge-close".into())
                            .small()
                            .primary()
                            .label(tr(lang, "common.close"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

actions!(
    app_menu,
    [
        AboutVerge,
        CheckForUpdates,
        CloseWindow,
        HideVerge,
        HideOtherApps,
        ShowAllApps,
        SetModeRule,
        SetModeGlobal,
        SetModeDirect,
        ToggleSystemProxy,
        ToggleTunMode,
        ToggleMitmCapture,
        ToggleMitmPause,
        ClearMitmFlows,
        ToggleSidebar,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullScreen,
        BringAllToFront,
        OpenProjectPage,
        OpenTapProjectPage,
        OpenDataDirectory,
        QuitVerge
    ]
);

pub(crate) fn set_app_menus(lang: Lang, cx: &mut App) {
    cx.set_global(CurrentAppLang(lang));
    cell_ui::theme::set_language(lang.code(), cx);
    cx.set_menus([
        Menu::new(crate::identity::AppChannel::current().name()).items([
            MenuItem::action(tr(lang, "menu.about"), AboutVerge),
            MenuItem::action(tr(lang, "menu.check_updates"), CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.settings"), GoToSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(tr(lang, "menu.services"), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.hide"), HideVerge),
            MenuItem::action(tr(lang, "menu.hide_others"), HideOtherApps),
            MenuItem::action(tr(lang, "menu.show_all"), ShowAllApps),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.quit"), QuitVerge),
        ]),
        Menu::new(tr(lang, "menu.proxy")).items([
            MenuItem::action(tr(lang, "menu.proxy.rule"), SetModeRule),
            MenuItem::action(tr(lang, "menu.proxy.global"), SetModeGlobal),
            MenuItem::action(tr(lang, "menu.proxy.direct"), SetModeDirect),
            MenuItem::separator(),
            MenuItem::action(
                tr(lang, "menu.proxy.toggle_system_proxy"),
                ToggleSystemProxy,
            ),
            MenuItem::action(tr(lang, "menu.proxy.toggle_tun"), ToggleTunMode),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.proxy.refresh"), RefreshPage),
        ]),
        Menu::new(tr(lang, "menu.mitm")).items([
            MenuItem::action(tr(lang, "menu.mitm.toggle_capture"), ToggleMitmCapture),
            MenuItem::action(tr(lang, "menu.mitm.toggle_pause"), ToggleMitmPause),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.mitm.open"), GoToMitm),
            MenuItem::action(tr(lang, "menu.mitm.clear"), ClearMitmFlows),
        ]),
        Menu::new(tr(lang, "menu.view")).items([
            MenuItem::action(tr(lang, "home.title"), GoToHome),
            MenuItem::action(tr(lang, "proxies.title"), GoToProxies),
            MenuItem::action(tr(lang, "profiles.title"), GoToProfiles),
            MenuItem::action(tr(lang, "rules.title"), GoToRules),
            MenuItem::action(tr(lang, "connections.title"), GoToConnections),
            MenuItem::action(tr(lang, "test.title"), GoToTest),
            MenuItem::action(tr(lang, "mitm.title"), GoToMitm),
            MenuItem::action(tr(lang, "logs.title"), GoToLogs),
            MenuItem::action(tr(lang, "settings.title"), GoToSettings),
            MenuItem::action(tr(lang, "nav.design_system"), GoToDesignSystem),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.view.toggle_sidebar"), ToggleSidebar),
        ]),
        Menu::new(tr(lang, "menu.edit")).items([
            MenuItem::os_action(tr(lang, "menu.undo"), Undo, OsAction::Undo),
            MenuItem::os_action(tr(lang, "menu.redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(tr(lang, "menu.cut"), Cut, OsAction::Cut),
            MenuItem::os_action(tr(lang, "menu.copy"), Copy, OsAction::Copy),
            MenuItem::os_action(tr(lang, "menu.paste"), Paste, OsAction::Paste),
            MenuItem::separator(),
            MenuItem::os_action(tr(lang, "menu.select_all"), SelectAll, OsAction::SelectAll),
        ]),
        Menu::new(tr(lang, "menu.window")).items([
            MenuItem::action(tr(lang, "menu.minimize"), MinimizeWindow),
            MenuItem::action(tr(lang, "menu.zoom"), ZoomWindow),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.full_screen"), ToggleFullScreen),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.window.bring_all_to_front"), BringAllToFront),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.close_window"), CloseWindow),
        ]),
        Menu::new(tr(lang, "menu.help")).items([
            MenuItem::action(tr(lang, "menu.help.verge_github"), OpenProjectPage),
            MenuItem::action(tr(lang, "menu.help.tap_github"), OpenTapProjectPage),
            MenuItem::separator(),
            MenuItem::action(tr(lang, "menu.help.open_data_dir"), OpenDataDirectory),
        ]),
    ]);
}

pub(crate) fn quit_request() -> crate::ui::UiRequestEnvelope {
    crate::ui::UiRequestEnvelope {
        request_id: 0,
        operation_id: 0,
        operation_index: 0,
        operation_len: 1,
        context: CommandContext {
            actor: CommandActor::UserInterface,
            approval: Some(CommandApproval {
                max_risk: CommandRisk::Destructive,
            }),
        },
        request: crate::ui::UiRequest::Profile(AppCommand::QuitApplication),
    }
}

/// 独立设计系统预览窗口（`--design-system`）：不依赖守护进程，直接落位 `Page::DesignSystem`。
fn run_design_system_window() {
    let (request_tx, request_rx) =
        std::sync::mpsc::sync_channel::<crate::ui::UiRequestEnvelope>(64);
    std::thread::spawn(move || {
        while request_rx.recv().is_ok() {}
    });

    let application = gpui_kit::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .with_assets(Assets);
    application.on_reopen(|cx| {
        for handle in cx.windows() {
            let _ = handle.update(cx, |_, window, cx| foreground_window(window, cx));
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        if let Err(err) = cell_ui::install_fonts(cx) {
            eprintln!("[verge] [warn] failed to install Cell fonts: {err}");
        }
        cell_ui::install_access(cx);
        configure_notification_layer(cx);
        sync_system_reduce_motion(cx);
        set_app_menus(startup_dialog_lang(None), cx);
        #[cfg(target_os = "macos")]
        cx.bind_keys([
            KeyBinding::new("cmd-q", QuitVerge, None),
            KeyBinding::new("cmd-h", HideVerge, None),
            KeyBinding::new("cmd-alt-h", HideOtherApps, None),
        ]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new("ctrl-q", QuitVerge, None)]);
        cx.on_action(|_: &HideVerge, cx| cx.hide());
        cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
        cx.on_action(|_: &OpenProjectPage, _| open_external_url(VERGE_GITHUB_URL));
        cx.on_action(|_: &OpenTapProjectPage, _| open_external_url(TAP_GITHUB_URL));
        cx.on_action(|_: &OpenDataDirectory, _| open_data_directory());
        cx.on_action(|_: &QuitVerge, cx| cx.quit());
        bind_window_actions(cx);
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let refresh_key = if cfg!(target_os = "macos") {
            "cmd-r"
        } else {
            "ctrl-r"
        };
        cx.bind_keys(crate::view::navigation::key_bindings(modifier));
        cx.bind_keys([KeyBinding::new(refresh_key, RefreshPage, Some("Verge"))]);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(1100.), px(720.)), cx)),
            window_min_size: Some(size(px(960.), px(640.))),
            titlebar: Some(TitlebarOptions {
                title: Some(crate::identity::AppChannel::current().name().into()),
                appears_transparent: true,
                traffic_light_position: Some(point(
                    px(crate::appearance::metrics::MACOS_TRAFFIC_LIGHT_OFFSET),
                    px(crate::appearance::metrics::MACOS_TRAFFIC_LIGHT_OFFSET),
                )),
            }),
            #[cfg(target_os = "linux")]
            app_id: Some(if crate::identity::AppChannel::current().is_dev() {
                "com.zzzgydi.verge.dev".to_owned()
            } else {
                "com.zzzgydi.verge".to_owned()
            }),
            #[cfg(target_os = "linux")]
            window_decorations: Some(WindowDecorations::Client),
            #[cfg(target_os = "linux")]
            window_background: WindowBackgroundAppearance::Transparent,
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        let open_window = gpui_kit::open_window(window_options, cx, |window, cx| {
            window.set_window_title(crate::identity::AppChannel::current().name());
            configure_windows_window_chrome(
                window,
                gpui_kit::component::theme::ThemeMode::from(window.appearance()).is_dark(),
            );
            let view = cx.new(|cx| MainView::new(request_tx, window, cx));
            view.update(cx, |view, cx| {
                #[cfg(target_os = "macos")]
                cx.observe_window_activation(window, |_, window, _| {
                    if window.is_window_active() {
                        crate::platform::finish_gui_window_activation();
                    }
                })
                .detach();
                #[cfg(target_os = "macos")]
                cx.observe_window_bounds(window, |_, _, cx| {
                    if cx.has_global::<MainWindowRef>() {
                        let main = cx.global_mut::<MainWindowRef>();
                        if let Some(drag) = &mut main.drag
                            && drag.moved(&mut main.full_screen_host)
                        {
                            cx.activate(true);
                        }
                    }
                })
                .detach();
                view.state.page = Page::DesignSystem;
                view.sync_theme(window, cx);
                cx.notify();
            });
            view
        });
        cx.spawn(async move |cx| {
            let (handle, view) = open_window.expect("failed to open Verge Design System window");
            let view_ref = view.downgrade();
            let _ = handle.update(cx, |_, window, cx| {
                cx.set_global(MainWindowRef {
                    window: window.window_handle(),
                    view: view_ref,
                    #[cfg(target_os = "macos")]
                    full_screen_host: None,
                    #[cfg(target_os = "macos")]
                    drag: None,
                });
                foreground_window(window, cx);
            });
        })
        .detach();
    });
}

pub fn run() {
    if std::env::args().any(|arg| arg == "--dev-stop") {
        if let Err(error) = crate::daemon::stop_dev_daemon() {
            eprintln!("{}", error.message);
            std::process::exit(1);
        }
        return;
    }
    // 守护进程分叉：同一可执行文件以 --daemon 参数启动，由 GUI 进程拉起或登录项调用。
    if std::env::args().any(|argument| argument == "--daemon") {
        return crate::daemon::run_daemon();
    }
    // 设计系统独立预览模式：无需守护进程，直接打开内置 DesignSystem 页。
    if std::env::args().any(|argument| argument == "--design-system") {
        return run_design_system_window();
    }
    let data_directory = match crate::daemon::data_directory() {
        Ok(directory) => directory,
        Err(error) => {
            let reason = format!("failed to resolve Verge data directory: {}", error.message);
            eprintln!("{reason}");
            show_fatal_startup_dialog(startup_dialog_lang(None), &reason, None);
            return;
        }
    };
    // 双击启动没有终端，GUI 进程 stderr 也落盘到数据目录日志。
    let gui_stderr_log = match redirect_stderr_to_log(&data_directory) {
        Ok(log) => Some(log),
        Err(error) => {
            eprintln!("failed to redirect GUI stderr to log: {error}");
            None
        }
    };
    // 守护优先：先连守护进程，不在则拉起并等待就绪。
    let socket = daemon_socket_path(&data_directory);
    let client = match connect_or_start_daemon(&data_directory, &socket) {
        Ok(client) => client,
        Err(ConnectDaemonError::Duplicate) => {
            eprintln!("已有 Verge 主窗口在运行，本实例退出。");
            if let Some(log) = &gui_stderr_log {
                let _ = log.flush(Duration::from_millis(500));
            }
            return;
        }
        Err(ConnectDaemonError::Fatal(message)) => {
            eprintln!("[verge] [error] GUI fatal startup error: {message}");
            if let Some(log) = &gui_stderr_log {
                let _ = log.flush(Duration::from_millis(500));
            }
            let logs_dir = crate::config::DataPaths::new(&data_directory).logs_dir();
            show_fatal_startup_dialog(
                startup_dialog_lang(Some(&data_directory)),
                &message,
                Some(&logs_dir),
            );
            return;
        }
    };
    let _gui_stderr_log = gui_stderr_log;
    let request_tx = client.request_sender();
    let quit_sender = std::sync::Arc::new(std::sync::Mutex::new(Some(request_tx.clone())));
    let mut events = client.into_events();

    let application = gpui_kit::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .with_assets(Assets);
    application.on_reopen(|cx| {
        for handle in cx.windows() {
            let _ = handle.update(cx, |_, window, cx| foreground_window(window, cx));
        }
    });
    application.run(|cx| {
        gpui_kit::init(cx);
        if let Err(err) = cell_ui::install_fonts(cx) {
            eprintln!("[verge] [warn] failed to install Cell fonts: {err}");
        }
        cell_ui::install_access(cx);
        configure_notification_layer(cx);
        sync_system_reduce_motion(cx);
        set_app_menus(Lang::En, cx);
        #[cfg(target_os = "macos")]
        cx.bind_keys([
            KeyBinding::new("cmd-q", QuitVerge, None),
            KeyBinding::new("cmd-h", HideVerge, None),
            KeyBinding::new("cmd-alt-h", HideOtherApps, None),
        ]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new("ctrl-q", QuitVerge, None)]);
        cx.on_action(|_: &HideVerge, cx| cx.hide());
        cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
        cx.on_action(|_: &OpenProjectPage, _| open_external_url(VERGE_GITHUB_URL));
        cx.on_action(|_: &OpenTapProjectPage, _| open_external_url(TAP_GITHUB_URL));
        cx.on_action(|_: &OpenDataDirectory, _| open_data_directory());
        bind_window_actions(cx);
        let quit_requests = quit_sender.clone();
        cx.on_action(move |_: &QuitVerge, cx| {
            if quit_requests
                .lock()
                .unwrap()
                .as_ref()
                .is_none_or(|sender| sender.try_send(quit_request()).is_err())
            {
                cx.quit();
            } else {
                // Immediately hide UI while the daemon finishes proxy restore and core stop.
                cx.hide();
            }
        });
        // 窗口级快捷键：cmd+1…8 切页面、cmd+r 刷新当前页（“Verge” key context）。
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let refresh_key = if cfg!(target_os = "macos") {
            "cmd-r"
        } else {
            "ctrl-r"
        };
        cx.bind_keys(crate::view::navigation::key_bindings(modifier));
        cx.bind_keys([KeyBinding::new(refresh_key, RefreshPage, Some("Verge"))]);
        let mut notifier = MacNotifier::new(ProcessRunner);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(1100.), px(720.)), cx)),
            window_min_size: Some(size(px(960.), px(640.))),
            titlebar: Some(TitlebarOptions {
                title: Some(crate::identity::AppChannel::current().name().into()),
                appears_transparent: true,
                traffic_light_position: Some(point(
                    px(crate::appearance::metrics::MACOS_TRAFFIC_LIGHT_OFFSET),
                    px(crate::appearance::metrics::MACOS_TRAFFIC_LIGHT_OFFSET),
                )),
            }),
            #[cfg(target_os = "linux")]
            app_id: Some(if crate::identity::AppChannel::current().is_dev() {
                "com.zzzgydi.verge.dev".to_owned()
            } else {
                "com.zzzgydi.verge".to_owned()
            }),
            #[cfg(target_os = "linux")]
            window_decorations: Some(WindowDecorations::Client),
            #[cfg(target_os = "linux")]
            window_background: WindowBackgroundAppearance::Transparent,
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        let open_window = gpui_kit::open_window(window_options, cx, |window, cx| {
            window.set_window_title(crate::identity::AppChannel::current().name());
            configure_windows_window_chrome(
                window,
                gpui_kit::component::theme::ThemeMode::from(window.appearance()).is_dark(),
            );
            let view = cx.new(|cx| MainView::new(request_tx, window, cx));
            view.update(cx, |view, cx| {
                #[cfg(target_os = "macos")]
                cx.observe_window_activation(window, |_, window, _| {
                    if window.is_window_active() {
                        crate::platform::finish_gui_window_activation();
                    }
                })
                .detach();
                #[cfg(target_os = "macos")]
                cx.observe_window_bounds(window, |_, _, cx| {
                    if cx.has_global::<MainWindowRef>() {
                        let main = cx.global_mut::<MainWindowRef>();
                        if let Some(drag) = &mut main.drag && drag.moved(&mut main.full_screen_host) {
                            cx.activate(true);
                        }
                    }
                })
                .detach();
                // 启动时先按系统外观设置一次主题。
                view.sync_theme(window, cx);
            });
            view
        });
        cx.spawn(async move |cx| {
            let weak_view = {
                let (handle, view) = open_window.expect("failed to open Verge window");
                let view_ref = view.downgrade();
                // Activate after AppKit has finished creating and registering the window.
                let _ = handle.update(cx, |_, window, cx| {
                    cx.set_global(MainWindowRef {
                        window: window.window_handle(),
                        view: view_ref,
                        #[cfg(target_os = "macos")]
                        full_screen_host: None,
                        #[cfg(target_os = "macos")]
                        drag: None,
                    });
                    foreground_window(window, cx);
                });
                view.downgrade()
            };
            // IPC 事件驱动消费：Welcome / Response / RealtimeBatch / 窗口控制。
            // 窗口句柄通过 weak_view.update_in 获取，协程不持有 WindowHandle。
            loop {
                while let Some(event) = events.next().await {
                    match event {
                        ClientEvent::Welcome {
                            protocol_version,
                            initial,
                        } => {
                            let _ = weak_view.update_in(cx, |view, window, cx| {
                                // 初始快照直接填充领域态，首帧即有内容。
                                if view.state.connection_notice.take().is_some() {
                                    window.push_notification(Notification::info(tr(view.lang(), "connection.recovered")).autohide(false), cx);
                                }
                                view.apply_initial_snapshot(*initial, window, cx);
                                #[cfg(any(windows, target_os = "linux"))]
                                crate::application::portable_update::confirm_startup();
                                #[cfg(target_os = "macos")]
                                crate::application::mac_trial::confirm_startup();
                                set_app_menus(view.lang(), cx);
                                // 增量补齐：RefreshHome 同时建立实时订阅，
                                // 后续变更全部走 Response / RealtimeBatch。
                                view.refresh_after_connect(cx);
                                cx.notify();
                            });
                            let _ = protocol_version;
                        }
                        ClientEvent::Response(envelope) => {
                            let import_preview_failed = matches!(
                                &envelope.response,
                                UiResponse::Profile {
                                    request: AppCommand::PreviewApplicationSettingsImport { .. },
                                    result: Err(_),
                                }
                            );
                            // toast / OS 通知文案按当前设置语言生成，语言从视图状态取，
                            // 因此移进 update_in 闭包内计算。
                            let mut os_notification = None;
                            {
                                let os_notification_slot = &mut os_notification;
                                let _ = weak_view.update_in(cx, move |view, window, cx| {
                                    let lang = view.lang();
                                    *os_notification_slot = if window.is_window_active() {
                                        None
                                    } else {
                                        notification_for(lang, &envelope.response)
                                    };
                                    let check = match &envelope.response {
                                        UiResponse::Profile {
                                            request: AppCommand::CheckUpdate { target },
                                            result,
                                        } => {
                                            let automatic = envelope.request_id.is_some_and(|id| {
                                                view.automatic_checks.get(target) == Some(&id)
                                            });
                                            if automatic {
                                                view.automatic_checks.remove(target);
                                            }
                                            Some((*target, automatic, result.is_ok()))
                                        }
                                        _ => None,
                                    };
                                    let toast = if matches!(check, Some((_, true, _))) {
                                        None
                                    } else {
                                        toast_for(lang, &envelope.response)
                                    };
                                    let optimization_finished = matches!(&envelope.response, UiResponse::Optimization { result: Ok(snapshot), .. }
                                        if (view.state.optimization.phase == crate::optimization::Phase::Verifying && snapshot.phase == crate::optimization::Phase::Idle)
                                            || matches!(&envelope.response, UiResponse::Optimization { command: crate::optimization::Command::RevertFailover { .. }, result: Ok(_) }));
                                    let refresh_settings = matches!(
                                        &envelope.response,
                                        UiResponse::Profile {
                                            request: AppCommand::ImportApplicationSettings { .. }
                                                | AppCommand::ResetApplicationSettingsScope { .. }
                                                | AppCommand::InstallHelper
                                                | AppCommand::UninstallHelper,
                                            result: Ok(_)
                                        }
                                    ) || matches!(
                                        &envelope.response,
                                        UiResponse::Profile {
                                            request: AppCommand::UninstallHelper,
                                            result: Err(error)
                                        } if crate::ui::is_helper_user_canceled(
                                            &UiRequest::Profile(AppCommand::UninstallHelper),
                                            error
                                        )
                                    );
                                    view.finish_profile_import(&envelope, window, cx);
                                    view.script_response(&envelope, window, cx);
                                    view.details_response(&envelope, window, cx);
                                    view.settings_dialog_response(&envelope, window, cx);
                                    view.profile_sheet_response(&envelope, window, cx);
                                    view.mitm_rules_response(&envelope, window, cx);
                                    view.ruleset_dialog_response(&envelope, window, cx);
                                    let navigate_mitm = matches!(
                                        &envelope.response,
                                        UiResponse::Tap {
                                            result: Ok(TapCommandOutput::NavigateMitm),
                                            ..
                                        }
                                    );
                                    let tap_paused_update = match &envelope.response {
                                        UiResponse::Tap {
                                            request: TapCommand::SetPaused { paused },
                                            result: Ok(_),
                                        } => Some(*paused),
                                        _ => None,
                                    };
                                    let network_test_write_failed = matches!(
                                        &envelope.response,
                                        UiResponse::NetworkTest {
                                            request: crate::domain::NetworkTestCommand::AddCustomSite { .. }
                                                | crate::domain::NetworkTestCommand::RemoveCustomSite { .. }
                                                | crate::domain::NetworkTestCommand::UpdateIpProvider { .. },
                                            result: Err(_),
                                        }
                                    );
                                    let opt_error_action = optimization_error_toast_action(
                                        &envelope.response,
                                        &view.state.optimization,
                                        view.optimization_overlay.is_open(),
                                    );
                                    let had_pinned_rule = view.state.last_pinned_rule.is_some();
                                    let pinned_rule_toast = match &envelope.response {
                                        UiResponse::Profile {
                                            request: AppCommand::PinConnectionRule { .. },
                                            result: Ok(cmd_result),
                                        } => match &cmd_result.output {
                                            AppCommandOutput::PinnedRule { rule, enabled, .. } => {
                                                let kind = if *enabled == Some(false) {
                                                    crate::pages::connections::pin::PinnedRuleNoticeKind::MergeDisabled
                                                } else if cmd_result
                                                    .summary
                                                    .contains(crate::domain::SCRIPT_PRECEDENCE_NOTE)
                                                {
                                                    crate::pages::connections::pin::PinnedRuleNoticeKind::ScriptPrecedence
                                                } else {
                                                    crate::pages::connections::pin::PinnedRuleNoticeKind::Normal
                                                };
                                                Some((rule.clone(), kind))
                                            }
                                            _ => None,
                                        },
                                        _ => None,
                                    };
                                    let settings_exported_toast = match &envelope.response {
                                        UiResponse::Profile {
                                            request: AppCommand::ExportDiagnostics { .. },
                                            result:
                                                Ok(crate::domain::AppCommandResult {
                                                    output: AppCommandOutput::DiagnosticsExported { path },
                                                    ..
                                                }),
                                        } => Some(("toast.diagnostics_exported", path.clone())),
                                        UiResponse::Profile {
                                            request: AppCommand::ExportApplicationSettings { .. },
                                            result:
                                                Ok(crate::domain::AppCommandResult {
                                                    output:
                                                        AppCommandOutput::ApplicationSettingsExported {
                                                            path,
                                                        },
                                                    ..
                                                }),
                                        } => Some(("toast.settings_exported", path.clone())),
                                        _ => None,
                                    };
                                    let mitm_ca_exported_path = match &envelope.response {
                                        UiResponse::Tap {
                                            request: TapCommand::ExportCaCert { .. },
                                            result: Ok(TapCommandOutput::Exported { path }),
                                        } => Some(path.clone()),
                                        _ => None,
                                    };
                                    let response_request_id = envelope.request_id;
                                    let redraw = view.state.apply_response_for_view(*envelope);
                                    if let Some((title_key, path)) = settings_exported_toast {
                                        crate::pages::settings::push_settings_exported_notification(
                                            view.lang(),
                                            title_key,
                                            path,
                                            window,
                                            cx,
                                        );
                                    }
                                    if let Some(path) = mitm_ca_exported_path {
                                        crate::pages::settings::mitm::push_mitm_ca_exported_notification(
                                            view.lang(),
                                            path,
                                            window,
                                            cx,
                                        );
                                    }
                                    if let Some((rule, kind)) = pinned_rule_toast
                                        && view.state.last_pinned_rule.as_deref()
                                            == Some(rule.as_str())
                                    {
                                        view.push_pinned_rule_notification(rule, kind, window, cx);
                                    } else if had_pinned_rule
                                        && view.state.last_pinned_rule.is_none()
                                    {
                                        crate::pages::connections::pin::clear_pinned_rule_notification(
                                            window, cx,
                                        );
                                    } else if view.state.last_pinned_rule.is_some() {
                                        crate::pages::connections::pin::refresh_pinned_rule_notification(
                                            window, cx,
                                        );
                                    }
                                    match opt_error_action {
                                        OptimizationErrorToastAction::Push(err_code) => {
                                            crate::pages::home::optimization::push_optimization_error_notification(
                                                view.lang(),
                                                &err_code,
                                                window,
                                                cx,
                                            );
                                        }
                                        OptimizationErrorToastAction::Clear => {
                                            crate::pages::home::optimization::clear_optimization_error_notification(
                                                window, cx,
                                            );
                                        }
                                        OptimizationErrorToastAction::None => {}
                                    }
                                    if let Some((target, automatic, true)) = check {
                                        view.update_check_finished(target, automatic, window, cx);
                                    }
                                    if navigate_mitm {
                                        foreground_window(window, cx);
                                        view.navigate(Page::Mitm, cx);
                                    }
                                    if let Some(paused) = tap_paused_update
                                        && view.mitm_page.read(cx).is_paused(&view.state.tap_status)
                                            != paused
                                    {
                                        view.mitm_page.update(cx, |mitm, cx| {
                                            mitm.toggle_pause(paused, cx);
                                        });
                                    }
                                    // A rejected delay request has no realtime completion.
                                    view.pump_node_delay_batch(cx);
                                    view.pump_close_connections_after_response(
                                        response_request_id,
                                        cx,
                                    );
                                    view.pump_provider_updates_after_response(
                                        response_request_id,
                                        cx,
                                    );
                                    if optimization_finished { view.dispatch(UiAction::RefreshHome, cx); }
                                    if refresh_settings { view.dispatch(UiAction::RefreshSettings, cx); }
                                    if network_test_write_failed {
                                        view.dispatch(UiAction::LoadNetworkTestConfig, cx);
                                    }
                                    if view.lang() != lang { set_app_menus(view.lang(), cx); }
                                    if import_preview_failed {
                                        view.fail_import_preview();
                                    }
                                    // 设置响应可能改了主题偏好，顺势同步一次。
                                    view.sync_theme(window, cx);
                                    // 设置首次到达后同步一次表单初值。
                                    view.sync_form_inputs(window, cx);
                                    if view.state.page == crate::ui::Page::Connections
                                        || view.lang() != lang
                                    {
                                        view.sync_connections(cx);
                                    }
                                    view.sync_proxies(cx);
                                    // 设置导入预览到达后打开差异确认弹窗。
                                    view.maybe_open_import_preview_dialog(window, cx);
                                    if let Some(toast) = toast {
                                        window.push_notification(toast, cx);
                                    }
                                    if redraw {
                                        cx.notify();
                                    }
                                });
                            }
                            if let Some((title, body)) = os_notification {
                                let title = if crate::identity::AppChannel::current().is_dev() { "Verge Dev" } else { title };
                                let _ = notifier.notify(title, body);
                            }
                        }
                        ClientEvent::RealtimeBatch(events) => {
                            let _ = weak_view.update_in(cx, |view, window, cx| {
                                view.apply_realtime_batch(events, window, cx);
                            });
                        }
                        ClientEvent::ActivateWindow => {
                            let _ = weak_view
                                .update_in(cx, |_, window, cx| foreground_window(window, cx));
                        }
                        ClientEvent::HideWindow => cx.update(|cx| cx.hide()),
                        ClientEvent::Duplicate => {
                            // 已有主 GUI 实例，本实例退出。
                            cx.update(|cx| cx.quit());
                            return;
                        }
                        ClientEvent::Closed { reason } => {
                            eprintln!("Verge daemon closed the connection: {reason}");
                            if reason == "daemon_shutdown" {
                                cx.update(|cx| cx.quit());
                            } else {
                                let _ = weak_view.update_in(cx, |view, window, cx| {
                                    view.daemon_disconnected(window, cx);
                                    view.state.connection_notice = Some(tr(view.lang(), "connection.incompatible").into());
                                    cx.notify();
                                });
                            }
                            return;
                        }
                    }
                }
                // EOF is recoverable. Never unlink a live daemon socket or replay requests.
                *quit_sender.lock().unwrap() = None;
                if weak_view.update_in(cx, |view, window, cx| view.daemon_disconnected(window, cx)).is_err() { return; }
                let mut delay = Duration::from_millis(250);
                loop {
                    cx.background_executor().timer(delay).await;
                    let socket = socket.clone();
                    let result = cx.background_executor().spawn(async move {
                        IpcClient::connect(&socket, env!("CARGO_PKG_VERSION"))
                    }).await;
                    match result {
                        Ok(client) => {
                            let sender = client.request_sender();
                            *quit_sender.lock().unwrap() = Some(sender.clone());
                            if weak_view.update_in(cx, |view, _, _| view.requests = sender).is_err() { return; }
                            events = client.into_events();
                            break;
                        }
                        Err(ConnectError::Duplicate) => {
                            // An old primary may still be draining. Retry after it is released.
                        }
                        Err(ConnectError::Closed { .. } | ConnectError::VersionMismatch { .. } | ConnectError::Protocol(_)) => {
                            let _ = weak_view.update_in(cx, |view, _, cx| {
                                view.state.connection_notice = Some(tr(view.lang(), "connection.incompatible").into());
                                cx.notify();
                            });
                            return;
                        }
                        Err(ConnectError::Io(_)) => {}
                    }
                    delay = (delay * 2).min(Duration::from_secs(5));
                }
            }
        })
        .detach();
    });
}

pub(crate) fn bind_window_actions(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-w", CloseWindow, None),
        KeyBinding::new("f11", ToggleFullScreen, None),
    ]);
    cx.on_action(|_: &AboutVerge, cx| {
        if with_main_view(cx, true, |view, window, cx| {
            view.navigate_to_settings_category(SettingsCategory::About, cx);
            view.clear_settings_search(window, cx);
            cx.notify();
        }) {
            return;
        }
        let handle = cx
            .active_window()
            .or_else(|| cx.windows().into_iter().next());
        if let Some(handle) = handle {
            // Menu/keyboard action dispatch already leases the active window; defer opening the dialog.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    foreground_window(window, cx);
                    open_about_verge_dialog(window, cx);
                });
            });
        }
    });
    cx.on_action(|_: &CheckForUpdates, cx| {
        let _ = with_main_view(cx, true, |view, window, cx| {
            view.navigate_to_settings_category(SettingsCategory::About, cx);
            view.clear_settings_search(window, cx);
            view.check_app_from_menu(cx);
            cx.notify();
        });
    });
    cx.on_action(|_: &SetModeRule, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| {
            view.dispatch(UiAction::SetMode(RunMode::Rule), cx);
        });
    });
    cx.on_action(|_: &SetModeGlobal, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| {
            view.dispatch(UiAction::SetMode(RunMode::Global), cx);
        });
    });
    cx.on_action(|_: &SetModeDirect, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| {
            view.dispatch(UiAction::SetMode(RunMode::Direct), cx);
        });
    });
    cx.on_action(|_: &ToggleSystemProxy, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| {
            let enabled = !view
                .state
                .system_proxy
                .as_ref()
                .is_some_and(SystemProxyState::unified_enabled);
            view.dispatch(UiAction::SetSystemProxy { enabled }, cx);
        });
    });
    cx.on_action(|_: &ToggleTunMode, cx| {
        let _ = with_main_view(cx, false, |view, window, cx| {
            if let Some(settings) = view.state.network_settings.clone() {
                let enable = !settings.tun_enabled;
                if enable
                    && !crate::identity::AppChannel::current().is_dev()
                    && view
                        .state
                        .helper_status
                        .as_ref()
                        .is_some_and(crate::domain::HelperStatus::needs_install_or_repair)
                {
                    foreground_window(window, cx);
                }
                view.request_tun_toggle(enable, window, cx);
            }
        });
    });
    cx.on_action(|_: &ToggleMitmCapture, cx| {
        let _ = with_main_view(cx, false, |view, window, cx| {
            if view.state.tap_status.running {
                view.dispatch(UiAction::StopTap, cx);
            } else {
                view.start_mitm_capture(window, cx);
            }
        });
    });
    cx.on_action(|_: &ToggleMitmPause, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| {
            if view.state.tap_status.running {
                let target_paused = !view.mitm_page.read(cx).is_paused(&view.state.tap_status);
                view.mitm_page.update(cx, |mitm, cx| {
                    mitm.toggle_pause(target_paused, cx);
                });
                view.dispatch(
                    UiAction::SetTapPaused {
                        paused: target_paused,
                    },
                    cx,
                );
            }
        });
    });
    cx.on_action(|_: &ClearMitmFlows, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| {
            view.mitm_page.update(cx, |mitm, cx| mitm.clear_flows(cx));
        });
    });
    cx.on_action(|_: &ToggleSidebar, cx| {
        let _ = with_main_view(cx, false, |view, _, cx| view.toggle_sidebar(cx));
    });
    cx.on_action(|_: &CloseWindow, cx| {
        // Modal focus can leave the platform with no active window during key dispatch.
        // Only fall back when the target is unambiguous.
        let handle = cx.active_window().or_else(|| {
            let windows = cx.windows();
            (windows.len() == 1).then(|| windows[0])
        });
        if let Some(handle) = handle {
            // Keyboard dispatch already leases the window. Update it after dispatch.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    });
    cx.on_action(|_: &MinimizeWindow, cx| {
        if let Some(handle) = cx.active_window() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.minimize_window());
            });
        }
    });
    cx.on_action(|_: &ZoomWindow, cx| {
        if let Some(handle) = cx.active_window() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.zoom_window());
            });
        }
    });
    cx.on_action(|_: &ToggleFullScreen, cx| {
        if let Some(handle) = cx.active_window() {
            cx.defer(move |cx| {
                #[cfg(target_os = "macos")]
                if cx.has_global::<MainWindowRef>() {
                    cx.global_mut::<MainWindowRef>().full_screen_host.take();
                }
                let _ = handle.update(cx, |_, window, _| window.toggle_fullscreen());
            });
        }
    });
    cx.on_action(|_: &BringAllToFront, cx| {
        let handles = cx.windows();
        cx.defer(move |cx| {
            #[cfg(not(target_os = "macos"))]
            cx.activate(true);
            for handle in handles {
                let _ = handle.update(cx, |_, window, cx| foreground_window(window, cx));
            }
        });
    });
}

#[cfg(target_os = "macos")]
pub(crate) fn start_window_drag(window: &mut Window, cx: &mut App) -> bool {
    use crate::platform::window_drag::WindowDrag;
    if !cx.has_global::<MainWindowRef>() {
        return false;
    }
    let Some(drag) = WindowDrag::begin() else {
        return false;
    };
    // GPUI forwards the current event. AppKit needs the original mouseDown.
    let tracking = cx
        .global_mut::<MainWindowRef>()
        .drag
        .replace(drag)
        .is_some();
    window.start_window_move();
    if tracking {
        return true;
    }

    // WindowServer can stop sending moves and consume mouseUp entirely.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let held = WindowDrag::left_button_down();
            cx.update(|cx| {
                let main = cx.global_mut::<MainWindowRef>();
                let activate = main
                    .drag
                    .as_mut()
                    .is_some_and(|drag| drag.update(&mut main.full_screen_host, held));
                if !held {
                    main.drag = None;
                }
                if activate {
                    cx.activate(true);
                }
            });
            if !held {
                break;
            }
        }
    })
    .detach();
    true
}

pub(crate) fn foreground_window(window: &mut Window, cx: &mut App) {
    #[cfg(not(test))]
    crate::platform::restore_gui_windows();
    restore_windows_hwnd(window);
    cx.activate(true);
    window.activate_window();
}

/// Apply Windows 11 native DWM rounded corners (`DWMWCP_ROUND`) and immersive
/// dark-mode frame tint to a frameless GPUI window. No-op on Windows 10 and non-Windows.
pub(crate) fn configure_windows_window_chrome(window: &Window, dark: bool) {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
            DwmSetWindowAttribute,
        };

        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        let corner_preference: u32 = DWMWCP_ROUND as u32;
        let dark_mode: u32 = if dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const corner_preference).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark_mode).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, dark);
    }
}

fn restore_windows_hwnd(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
        };

        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

#[cfg(target_os = "windows")]
fn windows_shell_open(target: &str) {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = std::ffi::OsStr::new("open")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let file: Vec<u16> = std::ffi::OsStr::new(target)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[derive(Debug, Eq, PartialEq)]
enum ConnectDaemonError {
    Duplicate,
    Fatal(String),
}

/// 连接守护进程；未运行时拉起并等待就绪。
fn connect_or_start_daemon(
    data_dir: &Path,
    socket: &Path,
) -> Result<IpcClient, ConnectDaemonError> {
    const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
    // The daemon binds before validating the selected profile (up to 10 s)
    // and checking core health (up to 5 s). Keep one Hello alive throughout.
    const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    let connect = || {
        let remaining = deadline.saturating_duration_since(Instant::now());
        IpcClient::connect_with_welcome_timeout(
            socket,
            APP_VERSION,
            remaining.max(Duration::from_millis(1)),
        )
    };
    // 先试连：守护可能在跑。只有连接失败说明"无守护进程/正在启动"（Io）时才拉起；
    // Duplicate / 版本不匹配 / 被拒都是明确结论，直接返回，绝不能动 socket。
    match connect() {
        Ok(client) => return Ok(client),
        Err(ConnectError::Duplicate) => return Err(ConnectDaemonError::Duplicate),
        Err(ConnectError::VersionMismatch { server, client }) => {
            return Err(ConnectDaemonError::Fatal(format!(
                "Verge version mismatch: daemon protocol {server}, GUI protocol {client}"
            )));
        }
        Err(ConnectError::Closed { reason }) => {
            return Err(ConnectDaemonError::Fatal(format!(
                "Verge daemon refused connection: {reason}"
            )));
        }
        Err(ConnectError::Io(error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) => {}
        Err(error) => {
            return Err(ConnectDaemonError::Fatal(format!(
                "Verge daemon connection failed: {error:?}"
            )));
        }
    }
    // Clear any stale error from a prior launch so this attempt only reports its own failure.
    crate::daemon::clear_daemon_startup_error(data_dir);
    // Binding and stale-socket cleanup belong to the daemon after acquiring its lock.
    let mut child = spawn_daemon_child().map_err(|error| {
        ConnectDaemonError::Fatal(format!("failed to start Verge daemon: {error}"))
    })?;
    let mut delay = Duration::from_millis(10);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        std::thread::sleep(delay.min(remaining));
        delay = (delay * 2).min(Duration::from_millis(100));
        match connect() {
            Ok(client) => return Ok(client),
            Err(ConnectError::VersionMismatch { server, client }) => {
                return Err(ConnectDaemonError::Fatal(format!(
                    "Verge version mismatch: daemon speaks protocol {server}, this build speaks {client}"
                )));
            }
            Err(ConnectError::Closed { reason }) => {
                return Err(ConnectDaemonError::Fatal(format!(
                    "Verge daemon refused the connection: {reason}"
                )));
            }
            Err(ConnectError::Duplicate) => {
                // 已有主 GUI 实例，守护已通知旧实例激活窗口；本实例直接退出。
                return Err(ConnectDaemonError::Duplicate);
            }
            Err(ConnectError::Io(_) | ConnectError::Protocol(_)) => {
                if let Ok(Some(status)) = child.try_wait() {
                    // Another daemon instance may have won the lock race; try connecting once more.
                    match connect() {
                        Ok(client) => return Ok(client),
                        Err(ConnectError::Duplicate) => return Err(ConnectDaemonError::Duplicate),
                        Err(_) => {}
                    }
                    let detail =
                        crate::daemon::read_daemon_startup_error(data_dir).unwrap_or_else(|| {
                            format!("Verge daemon exited during startup ({status})")
                        });
                    return Err(ConnectDaemonError::Fatal(detail));
                }
            }
        }
    }
    let detail = crate::daemon::read_daemon_startup_error(data_dir)
        .unwrap_or_else(|| "Verge daemon did not become ready in time".into());
    Err(ConnectDaemonError::Fatal(detail))
}

fn startup_dialog_lang(data_dir: Option<&Path>) -> Lang {
    if let Some(dir) = data_dir
        && let Ok(store) = crate::config::FileSettingsStore::open(dir)
    {
        return Lang::from_code(&store.get().language);
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSLocale;
        let languages = NSLocale::preferredLanguages();
        if let Some(first) = languages.firstObject()
            && first.to_string().to_ascii_lowercase().starts_with("zh")
        {
            return Lang::ZhCn;
        }
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key)
            && val.to_ascii_lowercase().starts_with("zh")
        {
            return Lang::ZhCn;
        }
    }
    Lang::En
}

fn format_fatal_startup_dialog(
    lang: Lang,
    reason: &str,
    logs_dir: Option<&Path>,
) -> (String, String) {
    let title = tr(lang, "startup.fatal.title").to_owned();
    let clean_reason = crate::config::quarantine::sanitize_log_reason(reason);
    let log_dir_display = logs_dir
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "-".into());
    let body = i18n::fmt(
        lang,
        "startup.fatal.body",
        &[("reason", &clean_reason), ("log_dir", &log_dir_display)],
    );
    (title, body)
}

fn show_fatal_startup_dialog(lang: Lang, reason: &str, logs_dir: Option<&Path>) {
    let (title, body) = format_fatal_startup_dialog(lang, reason, logs_dir);
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSAlert, NSAlertStyle, NSApplication, NSApplicationActivationPolicy};
        use objc2_foundation::NSString;

        if let Some(marker) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(marker);
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            let alert = NSAlert::new(marker);
            alert.setAlertStyle(NSAlertStyle::Critical);
            alert.setMessageText(&NSString::from_str(&title));
            alert.setInformativeText(&NSString::from_str(&body));
            alert.addButtonWithTitle(&NSString::from_str(tr(lang, "startup.fatal.ok")));
            alert.runModal();
        }
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let body_wide: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                body_wide.as_ptr(),
                title_wide.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        eprintln!("{title}: {body}");
    }
}

fn notification_for(lang: Lang, response: &UiResponse) -> Option<(&'static str, &'static str)> {
    let UiResponse::Profile {
        request,
        result: Ok(_),
    } = response
    else {
        return None;
    };
    match request {
        AppCommand::ImportProfile { .. }
        | AppCommand::ImportRemoteProfile { .. }
        | AppCommand::SelectProfile { .. }
        | AppCommand::UpdateProfileYaml { .. }
        | AppCommand::UpdateMergeConfig { .. }
        | AppCommand::UpdateProfileMergeConfig { .. }
        | AppCommand::UpdateRemoteProfile { .. }
        | AppCommand::SetProfileUpdatePolicy { .. }
        | AppCommand::DeleteProfile { .. } => Some(("Verge", tr(lang, "notify.profile_done"))),
        AppCommand::ExportDiagnostics { .. } => {
            Some(("Verge", tr(lang, "notify.diagnostics_exported")))
        }
        _ => None,
    }
}

/// Symmetric top-right inset equal to exactly 2x the 8px subpage-to-window inset (`WINDOW_INSET`)
/// so toasts mirror the outer frame gap inside the floating content pane (8px outer + 8px inner).
const NOTIFICATION_EDGE_INSET: f32 = crate::appearance::metrics::WINDOW_INSET * 2.;

fn notification_margins() -> gpui_kit::base::Edges<Pixels> {
    gpui_kit::base::Edges::all(px(NOTIFICATION_EDGE_INSET))
}

fn configure_notification_layer(cx: &mut App) {
    let notification = &mut gpui_kit::component::theme::Theme::global_mut(cx).notification;
    notification.placement = Anchor::TopRight;
    notification.margins = notification_margins();
}

/// 错误 toast 附带的恢复指引，按错误码给出下一步。
fn recovery_hint(lang: Lang, error: &crate::domain::AppError) -> Option<&'static str> {
    use crate::domain::ErrorCode;
    let key = match error.code {
        ErrorCode::InvalidInput | ErrorCode::ValidationFailed => "hint.invalid_input",
        ErrorCode::NotFound => "hint.not_found",
        ErrorCode::Conflict => "hint.conflict",
        ErrorCode::PermissionDenied => "hint.permission_denied",
        ErrorCode::CoreUnavailable => "hint.core_unavailable",
        ErrorCode::RequestTimeout => "hint.request_timeout",
        ErrorCode::ProxyDelayFailed => "hint.proxy_delay_failed",
        ErrorCode::ConfigValidationTimeout => return None,
        ErrorCode::CoreRejectedConfig => "hint.core_rejected",
        ErrorCode::RuleSetsUnavailable => "profiles.rules_pending_note",
        #[cfg(target_os = "linux")]
        ErrorCode::PlatformFailed if error.message.contains("pkexec") => "hint.helper_polkit",
        ErrorCode::StorageFailed | ErrorCode::PlatformFailed | ErrorCode::Unknown => return None,
    };
    Some(tr(lang, key))
}

fn toast_error_message(lang: Lang, error: &crate::domain::AppError) -> String {
    i18n::fmt_toast_error(
        lang,
        i18n::operation_error_message(lang, error),
        recovery_hint(lang, error),
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum OptimizationErrorToastAction {
    Push(String),
    Clear,
    None,
}

fn optimization_error_toast_action(
    response: &UiResponse,
    prev: &crate::optimization::Snapshot,
    overlay_open: bool,
) -> OptimizationErrorToastAction {
    let UiResponse::Optimization { result, .. } = response else {
        return OptimizationErrorToastAction::None;
    };
    match result {
        Err(error) => {
            if overlay_open {
                OptimizationErrorToastAction::None
            } else {
                // Always surface a fresh failed command response (replacing any visible toast
                // via its fixed NotificationId) so retrying a failing action after dismissing
                // the previous toast still gives immediate feedback.
                OptimizationErrorToastAction::Push(error.message.clone())
            }
        }
        Ok(snapshot) if snapshot.revision >= prev.revision => match snapshot.error.as_deref() {
            Some(err_code) => {
                let is_new_snapshot_error = snapshot.revision > prev.revision
                    && (prev.error.as_deref() != Some(err_code)
                        || prev.phase != crate::optimization::Phase::Idle);
                if is_new_snapshot_error && !overlay_open {
                    OptimizationErrorToastAction::Push(err_code.to_owned())
                } else {
                    OptimizationErrorToastAction::None
                }
            }
            None if prev.error.is_some() => OptimizationErrorToastAction::Clear,
            None => OptimizationErrorToastAction::None,
        },
        Ok(_) => OptimizationErrorToastAction::None,
    }
}

/// 应用内 toast：结果不可见的写操作成功给成功提示（自动隐藏），失败给错误提示并附恢复指引（不自动隐藏）。
/// 结果在界面上直接可见的操作（切换模式、切换节点、开关网络设置等）不再弹成功 toast。
fn toast_for(lang: Lang, response: &UiResponse) -> Option<Notification> {
    let ok = |message: &'static str| Notification::success(message);
    let fail = |error: &crate::domain::AppError| {
        Notification::error(toast_error_message(lang, error)).autohide(false)
    };
    match response {
        UiResponse::Profile { request, result } => {
            let success = match request {
                AppCommand::ImportProfile { .. } | AppCommand::ImportRemoteProfile { .. } => {
                    Some(tr(lang, "toast.profile_imported"))
                }
                AppCommand::SelectProfile { .. } => Some(tr(lang, "toast.profile_selected")),
                AppCommand::UpdateProfileYaml { .. } | AppCommand::UpdateProfileDetails { .. } => {
                    Some(tr(lang, "toast.yaml_saved"))
                }
                AppCommand::UpdateMergeConfig { .. } => Some(tr(lang, "toast.merge_saved")),
                AppCommand::UpdateProfileMergeConfig { .. } => {
                    Some(tr(lang, "toast.profile_merge_saved"))
                }
                AppCommand::ComposeProfile { .. }
                | AppCommand::RegenerateComposedProfile { .. } => {
                    Some(tr(lang, "profiles.compose.saved"))
                }
                AppCommand::PinConnectionRule { .. } => Some(tr(lang, "toast.rule_pinned")),
                AppCommand::UndoLastPinnedRule => Some(tr(lang, "toast.rule_pin_undone")),
                AppCommand::UpdateCoreNetworkSettings { .. } => Some(tr(lang, "network.saved")),
                AppCommand::UpdateRemoteProfile { .. } => Some(tr(lang, "toast.remote_updated")),
                AppCommand::SetProfileUpdatePolicy { .. } => Some(tr(lang, "toast.policy_saved")),
                AppCommand::DeleteProfile { .. } => Some(tr(lang, "toast.profile_deleted")),
                AppCommand::ExportDiagnostics { .. } => {
                    Some(tr(lang, "toast.diagnostics_exported"))
                }
                AppCommand::ExportApplicationSettings { .. } => {
                    Some(tr(lang, "toast.settings_exported"))
                }
                AppCommand::ImportApplicationSettings { .. } => {
                    Some(tr(lang, "toast.settings_imported"))
                }
                AppCommand::ResetApplicationSettingsScope { .. } => {
                    Some(tr(lang, "toast.settings_reset"))
                }
                AppCommand::UpdateGeoData { .. } | AppCommand::ImportGeoData { .. } => {
                    Some(tr(lang, "toast.geo_updated"))
                }
                AppCommand::UpdateMihomo { .. } => Some(tr(lang, "toast.mihomo_updated")),
                AppCommand::UpdateApplication { .. } => Some(tr(lang, "toast.app_updated")),
                AppCommand::RestartApplication => Some(tr(lang, "toast.app_restarting")),
                AppCommand::InstallHelper => Some(tr(lang, "toast.helper_installed")),
                AppCommand::UninstallHelper => Some(tr(lang, "toast.helper_uninstalled")),
                AppCommand::RotateMcpStaticToken => Some(tr(lang, "mcp.toast.token_rotated")),
                AppCommand::RevokeMcpClient { .. } => Some(tr(lang, "mcp.toast.client_revoked")),
                AppCommand::ClearMcpAuditLog => Some(tr(lang, "mcp.toast.audit_cleared")),
                AppCommand::ResolveMcpAuthRequest { approved, .. } => Some(tr(
                    lang,
                    if *approved {
                        "mcp.toast.auth_approved"
                    } else {
                        "mcp.toast.auth_denied"
                    },
                )),
                // UpdateApplicationSettings / CheckAppUpdate：结果在界面上直接可见，不再弹 toast。
                _ => None,
            };
            match result {
                Ok(cmd_result) => match request {
                    AppCommand::ListRuleSets | AppCommand::SaveRuleSet { .. } => match &cmd_result
                        .output
                    {
                        AppCommandOutput::RuleSets { unreadable, .. } if !unreadable.is_empty() => {
                            Some(Notification::warning(unreadable.join("\n")))
                        }
                        _ => success.map(ok),
                    },
                    _ if matches!(
                        cmd_result.output,
                        AppCommandOutput::CompositionReview { .. }
                    ) =>
                    {
                        None
                    }
                    AppCommand::PinConnectionRule { .. }
                        if matches!(cmd_result.output, AppCommandOutput::PinnedRule { .. }) =>
                    {
                        None
                    }
                    AppCommand::ExportDiagnostics { .. }
                        if matches!(
                            cmd_result.output,
                            AppCommandOutput::DiagnosticsExported { .. }
                        ) =>
                    {
                        None
                    }
                    AppCommand::ExportApplicationSettings { .. }
                        if matches!(
                            cmd_result.output,
                            AppCommandOutput::ApplicationSettingsExported { .. }
                        ) =>
                    {
                        None
                    }
                    _ => success.map(ok),
                },
                Err(error)
                    if crate::ui::is_helper_user_canceled(
                        &UiRequest::Profile(request.clone()),
                        error,
                    ) =>
                {
                    Some(Notification::info(tr(lang, "toast.helper_canceled")))
                }
                // 设置保存/更新检查的成功 toast 免了，但失败必须提示。
                Err(error)
                    if success.is_some()
                        || matches!(
                            request,
                            AppCommand::UpdateApplicationSettings { .. }
                                | AppCommand::UpdateSystemProxySettings { .. }
                                | AppCommand::UpdateNetworkScenes { .. }
                                | AppCommand::UpdateTailRemoteTargets { .. }
                                | AppCommand::UpdateMcpSettings { .. }
                                | AppCommand::RevealRuntimeConfig
                                | AppCommand::PreviewApplicationSettingsImport { .. }
                                | AppCommand::CheckUpdate { .. }
                        ) =>
                {
                    let note = fail(error);
                    Some(match request {
                        AppCommand::CheckUpdate { target } => {
                            note.id1::<UpdateTarget>(target.name())
                        }
                        _ => note,
                    })
                }
                Err(_) => None,
            }
        }
        UiResponse::Runtime { request, result } => {
            if matches!(request, RuntimeCommand::TestProxyDelay { .. })
                && result
                    .as_ref()
                    .is_err_and(|error| error.code != crate::domain::ErrorCode::CoreUnavailable)
            {
                // Node-specific failures are rendered on the proxy card with a retry action.
                return None;
            }
            let success = match request {
                RuntimeCommand::UpdateProvider { .. } => Some(tr(lang, "toast.provider_updated")),
                // SetMode / SelectProxy / SetNetworkSettings / CloseConnection 的结果
                // 在界面上直接可见，不再弹成功 toast。
                _ => None,
            };
            let report_error = success.is_some()
                || matches!(
                    request,
                    RuntimeCommand::SetMode { .. }
                        | RuntimeCommand::SetNetworkSettings { .. }
                        | RuntimeCommand::SelectProxy { .. }
                        | RuntimeCommand::CloseAllConnections
                        | RuntimeCommand::CloseConnection { .. }
                        | RuntimeCommand::TestProxyDelay { .. }
                );
            match result {
                Ok(_) => success.map(ok),
                Err(error) if report_error => Some(fail(error)),
                Err(_) => None,
            }
        }
        UiResponse::SystemProxy { request, result } => match result {
            Ok(_) => None,
            Err(error) if !matches!(request, SystemProxyCommand::GetState) => Some(fail(error)),
            Err(_) => None,
        },
        UiResponse::Tap { request, result } => match result {
            Ok(TapCommandOutput::CoreUpdate(update)) => match update.status {
                TapCoreUpdateStatus::Updated => {
                    let version = update
                        .latest_version
                        .as_deref()
                        .or(update.installed_version.as_deref())
                        .unwrap_or("");
                    let normalized = version.trim().trim_start_matches(['v', 'V']);
                    let display = if normalized.is_empty() {
                        String::new()
                    } else {
                        format!("v{normalized}")
                    };
                    Some(Notification::success(i18n::fmt(
                        lang,
                        "toast.tap_core_updated",
                        &[("version", &display)],
                    )))
                }
                TapCoreUpdateStatus::AlreadyUpToDate => {
                    Some(Notification::info(tr(lang, "toast.tap_core_up_to_date")))
                }
                TapCoreUpdateStatus::NoReleasePublished => {
                    Some(Notification::info(tr(lang, "toast.tap_core_no_release")))
                }
            },
            Ok(TapCommandOutput::Status(_)) if matches!(request, TapCommand::TakeOver { .. }) => {
                Some(Notification::success(tr(
                    lang,
                    "mitm.diagnosis.taken_over_toast",
                )))
            }
            Ok(_) => None,
            Err(error)
                if !matches!(
                    request,
                    TapCommand::GetStatus | TapCommand::GetRules | TapCommand::UpdateRules { .. }
                ) =>
            {
                Some(fail(error))
            }
            Err(_) => None,
        },
        UiResponse::NetworkTest { result, .. } => match result {
            Ok(_) => None,
            Err(error) => Some(fail(error)),
        },
        UiResponse::Realtime(_) => None,
        UiResponse::Optimization { .. } => None,
    }
}

#[cfg(target_os = "macos")]
struct ReduceMotionObserver(
    objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>,
);

#[cfg(target_os = "macos")]
impl Drop for ReduceMotionObserver {
    fn drop(&mut self) {
        unsafe {
            objc2_app_kit::NSWorkspace::sharedWorkspace()
                .notificationCenter()
                .removeObserver((*self.0).as_ref());
        }
    }
}

#[cfg(target_os = "macos")]
fn sync_system_reduce_motion(cx: &mut App) {
    use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
    use objc2_foundation::{NSNotification, NSOperationQueue};

    let workspace = NSWorkspace::sharedWorkspace();
    cx.set_reduce_motion(workspace.accessibilityDisplayShouldReduceMotion());

    let (sender, mut receiver) = futures::channel::mpsc::unbounded::<bool>();
    let block = block2::RcBlock::new(move |_notification: std::ptr::NonNull<NSNotification>| {
        let reduce_motion = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        let _ = sender.unbounded_send(reduce_motion);
    });
    let main_queue = NSOperationQueue::mainQueue();
    let observer = unsafe {
        workspace
            .notificationCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
                Some(&main_queue),
                &block,
            )
    };
    let mut guard = Some(ReduceMotionObserver(observer));
    cx.on_app_quit(move |_| {
        guard.take();
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Some(reduce_motion) = receiver.next().await {
            cx.update(|cx| cx.set_reduce_motion(reduce_motion));
        }
    })
    .detach();
}

#[cfg(not(target_os = "macos"))]
fn sync_system_reduce_motion(_cx: &mut App) {}

#[cfg(test)]
mod tests {
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::{Anchor, TestAppContext, px};

    use super::{
        configure_notification_layer, notification_margins, recovery_hint, toast_error_message,
        toast_for,
    };
    use crate::domain::{
        AppCommand, AppCommandOutput, AppCommandResult, AppError, ErrorCode, GeoDataKind,
        HelperStatus,
    };
    use crate::i18n::{Lang, tr};
    use crate::ui::UiResponse;

    #[test]
    #[ignore = "simulates a slow cold-start configuration check"]
    fn startup_waits_for_welcome_after_a_full_validation_timeout() {
        use crate::ipc::{
            ClientMessage, InitialSnapshot, IpcServer, IpcServerEvent, PROTOCOL_VERSION,
        };
        use std::time::Duration;

        #[cfg(unix)]
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        #[cfg(not(unix))]
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon.sock");
        let (server, events) = IpcServer::bind(&socket).unwrap();
        server.spawn_accept();
        let worker = std::thread::spawn(move || {
            let IpcServerEvent::Connected { conn_id, .. } =
                events.recv_timeout(Duration::from_secs(5)).unwrap()
            else {
                panic!("expected GUI connection");
            };
            std::thread::sleep(Duration::from_secs(11));
            let mut initial = InitialSnapshot::default();
            if crate::identity::AppChannel::current().is_dev() {
                initial.capabilities.push("dev_instance_v1".into());
            }
            server
                .send(
                    conn_id,
                    ClientMessage::Welcome {
                        protocol_version: PROTOCOL_VERSION,
                        initial: Box::new(initial),
                    },
                )
                .unwrap();
            server
        });
        let _client = super::connect_or_start_daemon(dir.path(), &socket).unwrap();
        worker.join().unwrap().shutdown();
    }

    #[test]
    fn validation_timeout_has_specific_recovery_instead_of_a_connection_error() {
        let mut error = AppError::new(
            ErrorCode::ConfigValidationTimeout,
            crate::i18n::CONFIG_VALIDATION_TIMEOUT,
        );
        let zh = toast_error_message(Lang::ZhCn, &error);
        assert!(zh.contains("配置校验超时"));
        assert!(zh.contains("Geo"));
        assert!(!zh.contains("无法连接 Mihomo"));
        assert!(toast_error_message(Lang::En, &error).contains("Geo"));
        error.message.push_str("; Geo recovery failed: disk full");
        assert!(toast_error_message(Lang::ZhCn, &error).contains("disk full"));
    }

    #[test]
    fn helper_uninstall_toasts_cover_success_cancel_and_error() {
        let ok = UiResponse::Profile {
            request: AppCommand::UninstallHelper,
            result: Ok(AppCommandResult {
                output: AppCommandOutput::HelperStatus(HelperStatus::NotInstalled),
                summary: "uninstalled".into(),
            }),
        };
        assert!(toast_for(Lang::ZhCn, &ok).is_some());
        assert!(toast_for(Lang::En, &ok).is_some());

        let canceled = UiResponse::Profile {
            request: AppCommand::UninstallHelper,
            result: Err(AppError::new(
                ErrorCode::PermissionDenied,
                "helper uninstall canceled by user: osascript: User canceled. (-128)",
            )),
        };
        assert!(toast_for(Lang::ZhCn, &canceled).is_some());
        assert!(toast_for(Lang::En, &canceled).is_some());

        let failed = UiResponse::Profile {
            request: AppCommand::UninstallHelper,
            result: Err(AppError::new(
                ErrorCode::PlatformFailed,
                "helper uninstall failed: boom",
            )),
        };
        assert!(toast_for(Lang::ZhCn, &failed).is_some());
        assert!(toast_for(Lang::En, &failed).is_some());

        // Linux pkexec exit code 126 cancel recovers quietly; exit code 127 preserves reason.
        let pkexec_cancel_err = AppError::new(
            ErrorCode::PermissionDenied,
            "helper install canceled by user: pkexec exited with code 126",
        );
        let pkexec_cancel = UiResponse::Profile {
            request: AppCommand::InstallHelper,
            result: Err(pkexec_cancel_err.clone()),
        };
        assert!(toast_for(Lang::ZhCn, &pkexec_cancel).is_some());
        assert!(toast_for(Lang::En, &pkexec_cancel).is_some());
        assert!(crate::ui::is_helper_user_canceled(
            &crate::ui::UiRequest::Profile(AppCommand::InstallHelper),
            &pkexec_cancel_err,
        ));

        let pkexec_denied = AppError::new(
            ErrorCode::PlatformFailed,
            "helper install failed: pkexec exited with code 127: Not authorized",
        );
        assert!(!crate::ui::is_helper_user_canceled(
            &crate::ui::UiRequest::Profile(AppCommand::InstallHelper),
            &pkexec_denied,
        ));
        #[cfg(target_os = "linux")]
        assert!(toast_error_message(Lang::En, &pkexec_denied).contains("Polkit"));
        assert!(toast_error_message(Lang::En, &pkexec_denied).contains("127"));
        assert!(toast_error_message(Lang::En, &pkexec_denied).contains("Not authorized"));
    }

    #[test]
    fn geo_update_download_error_toast_omits_core_unavailable_hint() {
        let network_error = AppError::new(
            ErrorCode::PlatformFailed,
            "unable to reach github.com for download; check your network or proxy settings and retry",
        );
        assert_eq!(recovery_hint(Lang::ZhCn, &network_error), None);
        assert_eq!(recovery_hint(Lang::En, &network_error), None);
        let zh_message = toast_error_message(Lang::ZhCn, &network_error);
        let en_message = toast_error_message(Lang::En, &network_error);
        assert!(!zh_message.contains(tr(Lang::ZhCn, "hint.core_unavailable")));
        assert!(!en_message.contains(tr(Lang::En, "hint.core_unavailable")));
        assert!(!zh_message.contains("无法连接 Mihomo"));

        let failed = UiResponse::Profile {
            request: AppCommand::UpdateGeoData {
                kind: GeoDataKind::GeoIp,
            },
            result: Err(network_error),
        };
        assert!(toast_for(Lang::ZhCn, &failed).is_some());
        assert!(toast_for(Lang::En, &failed).is_some());

        let timeout_error = AppError::new(
            ErrorCode::RequestTimeout,
            "download timed out while contacting github.com",
        );
        assert_eq!(
            recovery_hint(Lang::ZhCn, &timeout_error),
            Some(tr(Lang::ZhCn, "hint.request_timeout"))
        );
        assert!(!toast_error_message(Lang::ZhCn, &timeout_error).contains("无法连接 Mihomo"));
    }

    #[gpui_kit::test]
    fn notification_layer_uses_symmetric_top_right_margins_across_theme_changes(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            configure_notification_layer(cx);
            let expected = notification_margins();
            assert_eq!(expected.top, px(16.));
            assert_eq!(expected.right, px(16.));
            assert_eq!(
                expected.top,
                px(crate::appearance::metrics::WINDOW_INSET * 2.)
            );
            assert_eq!(expected.top, expected.right);

            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                crate::appearance::apply(mode, cx);
                let notification = &Theme::global(cx).notification;
                assert_eq!(notification.placement, Anchor::TopRight);
                assert_eq!(notification.margins, expected);
            }
        });
    }

    #[test]
    fn resolve_validated_backup_directory_accepts_backup_subdir_and_rejects_escapes() {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let root = std::env::temp_dir().join(format!(
            "verge-gui-backup-check-{}-{}",
            std::process::id(),
            hex::encode(nonce)
        ));
        let backups = root.join("backups");
        let valid = backups.join("incompatible-20261230-120000");
        let config_dir = root.join("config");
        let outside = std::env::temp_dir();
        std::fs::create_dir_all(&valid).unwrap();
        std::fs::create_dir_all(&config_dir).unwrap();
        let regular_file = backups.join("not-a-dir.txt");
        std::fs::write(&regular_file, "x").unwrap();

        assert_eq!(
            super::resolve_validated_backup_directory(&root, &valid).unwrap(),
            dunce::canonicalize(&valid).unwrap()
        );
        assert!(super::resolve_validated_backup_directory(&root, &backups).is_err());
        assert!(super::resolve_validated_backup_directory(&root, &config_dir).is_err());
        assert!(
            super::resolve_validated_backup_directory(&root, &backups.join("../config")).is_err()
        );
        assert!(super::resolve_validated_backup_directory(&root, &outside).is_err());
        assert!(super::resolve_validated_backup_directory(&root, &regular_file).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let external = std::env::temp_dir().join(format!(
                "verge-gui-backup-ext-{}-{}",
                std::process::id(),
                hex::encode(nonce)
            ));
            let ext_sub = external.join("incompatible-fake");
            std::fs::create_dir_all(&ext_sub).unwrap();
            let linked_sub = backups.join("incompatible-linked");
            symlink(&ext_sub, &linked_sub).unwrap();
            assert!(
                super::resolve_validated_backup_directory(&root, &linked_sub).is_err(),
                "symlink inside backups/ must be rejected"
            );

            let linked_root = root.join("linked-root");
            std::fs::create_dir_all(&linked_root).unwrap();
            symlink(&external, linked_root.join("backups")).unwrap();
            assert!(
                super::resolve_validated_backup_directory(
                    &linked_root,
                    &linked_root.join("backups").join("incompatible-fake"),
                )
                .is_err(),
                "symlinked backups/ root must be rejected"
            );
            let _ = std::fs::remove_dir_all(&external);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn format_fatal_startup_dialog_localizes_and_sanitizes() {
        let logs = std::path::Path::new("/tmp/verge/runtime/logs");
        let (title_en, body_en) = super::format_fatal_startup_dialog(
            Lang::En,
            "failed opening https://secret@example.com/a\nPermissionDenied",
            Some(logs),
        );
        assert_eq!(title_en, tr(Lang::En, "startup.fatal.title"));
        assert!(!body_en.contains("example.com"));
        assert!(body_en.contains("PermissionDenied"));
        assert!(body_en.contains("/tmp/verge/runtime/logs"));

        let (title_zh, body_zh) =
            super::format_fatal_startup_dialog(Lang::ZhCn, "PermissionDenied", Some(logs));
        assert_eq!(title_zh, tr(Lang::ZhCn, "startup.fatal.title"));
        assert!(body_zh.contains("日志目录：/tmp/verge/runtime/logs"));
    }

    #[test]
    fn optimization_error_toast_re_pushes_repeated_command_errors_but_skips_repeated_snapshots() {
        use super::{OptimizationErrorToastAction, optimization_error_toast_action};
        use crate::optimization::{Command, Phase, Snapshot};

        let existing_err = Snapshot {
            revision: 4,
            phase: Phase::Idle,
            error: Some("optimization.storage_failed".into()),
            ..Default::default()
        };

        // Retrying a failing command that yields the exact same error code must re-push
        // so dismissing the first toast does not silence subsequent attempts.
        let repeated_cmd_err = UiResponse::Optimization {
            command: Command::SetActiveProbes { enabled: true },
            result: Err(AppError::new(
                ErrorCode::PlatformFailed,
                "optimization.storage_failed",
            )),
        };
        assert_eq!(
            optimization_error_toast_action(&repeated_cmd_err, &existing_err, false),
            OptimizationErrorToastAction::Push("optimization.storage_failed".into())
        );
        assert_eq!(
            optimization_error_toast_action(&repeated_cmd_err, &existing_err, true),
            OptimizationErrorToastAction::None
        );

        // Background GetState snapshot with unchanged revision/error must NOT re-push.
        let repeated_poll = UiResponse::Optimization {
            command: Command::GetState,
            result: Ok(existing_err.clone()),
        };
        assert_eq!(
            optimization_error_toast_action(&repeated_poll, &existing_err, false),
            OptimizationErrorToastAction::None
        );

        // A new revision transitioning out of Checking with an error pushes once.
        let prev_checking = Snapshot {
            revision: 4,
            phase: Phase::Checking,
            error: Some("optimization.failed".into()),
            ..Default::default()
        };
        let finished_err = UiResponse::Optimization {
            command: Command::GetState,
            result: Ok(Snapshot {
                revision: 5,
                phase: Phase::Idle,
                error: Some("optimization.failed".into()),
                ..Default::default()
            }),
        };
        assert_eq!(
            optimization_error_toast_action(&finished_err, &prev_checking, false),
            OptimizationErrorToastAction::Push("optimization.failed".into())
        );

        // Clearing the error in a newer snapshot requests toast removal.
        let cleared = UiResponse::Optimization {
            command: Command::ClearHistory,
            result: Ok(Snapshot {
                revision: 6,
                phase: Phase::Idle,
                error: None,
                ..Default::default()
            }),
        };
        assert_eq!(
            optimization_error_toast_action(&cleared, &existing_err, false),
            OptimizationErrorToastAction::Clear
        );
    }
}
