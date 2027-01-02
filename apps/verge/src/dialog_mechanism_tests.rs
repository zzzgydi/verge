//! Root / Dialog / Sheet 机制的 UI 测试。
//!
//! 用 gpui 的 `add_window_view`（与 GPUI Kit 官方测试一致的环境）验证：
//! 1. dialog/sheet 打开后由 Root 自动挂载到画面，不由 MainView 手动渲染浮层；
//! 2. sheet builder 渲染时不能读 MainView 实体（已用 SheetState 解耦）。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;

use gpui_kit::component::{ActiveTheme as _, Root, WindowExt as _};
use gpui_kit::{AppContext as _, Styled as _, TestAppContext, VisualTestContext};

use crate::i18n::Lang;
use crate::view::MainView;

type ViewHolder = Rc<RefCell<Option<gpui_kit::Entity<MainView>>>>;

fn sheet_content_is_visible(window: &gpui_kit::Window) -> bool {
    let sheet_content = gpui_kit::ElementId::from("sheet-content");
    gpui_kit::base::test_support::snapshots(window)
        .iter()
        .any(|element| element.visible() && element.path().contains(&sheet_content))
}

#[gpui_kit::test]
fn system_proxy_switch_stays_in_place_and_waits_for_confirmation(cx: &mut TestAppContext) {
    use crate::{
        domain::*,
        ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
    };
    use gpui_kit::{Modifiers, px, size};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings::default(),
                data_directory: "/tmp/test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            v.state.runtime_settings = Some(RuntimeSettings {
                system_proxy_services: vec!["Wi-Fi".into()],
                system_proxy_endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                system_proxy_socks_endpoint: None,
                system_proxy_unified: true,
            });
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    for page in [Page::Home, Page::Settings] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.page = page;
                v.settings_category = crate::pages::settings::SettingsCategory::Network;
                cx.notify();
            })
        });
        cx.run_until_parked();
        let id = if page == Page::Home {
            "system-proxy"
        } else {
            "settings-system-proxy-toggle"
        };
        let toggle = cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|element| {
                    element.visible() && element.path().contains(&gpui_kit::ElementId::from(id))
                })
                .expect("system proxy switch is visible")
                .bounds()
        });
        cx.simulate_click(toggle.center(), Modifiers::default());
        cx.run_until_parked();
        let request = rx.try_recv().unwrap();
        assert_eq!(
            request.request,
            UiRequest::SystemProxy(SystemProxyCommand::SetEnabled { enabled: true })
        );
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                assert!(v.state.system_proxy_switching());
                assert!(!v.state.system_proxy_enabled());
            })
        });
        let progress = cx.debug_bounds("system-proxy-progress").unwrap();
        assert!(progress.right() <= toggle.left());
        let initial_bounds = toggle;
        let toggle = cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|element| {
                    element.visible() && element.path().contains(&gpui_kit::ElementId::from(id))
                })
                .expect("system proxy switch is visible")
                .bounds()
        });
        assert_eq!(
            toggle, initial_bounds,
            "switch moved while waiting for confirmation"
        );
        if page == Page::Home {
            let controls = cx.debug_bounds("home-controls").unwrap();
            assert!((controls.right() - toggle.right()).abs() <= px(1.));
        }
        cx.simulate_click(toggle.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(
            rx.try_recv().is_err(),
            "pending switch cannot enqueue another mutation"
        );
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state
                    .apply_response_envelope(UiResponseEnvelope::for_request(
                        &request,
                        UiResponse::SystemProxy {
                            request: SystemProxyCommand::SetEnabled { enabled: true },
                            result: Err(AppError::new(
                                ErrorCode::PlatformFailed,
                                "simulated failure",
                            )),
                        },
                    ));
                assert!(!v.state.system_proxy_switching());
                assert!(!v.state.system_proxy_enabled());
                assert!(v.state.last_error.is_some());
                // Compare the switch layout without the separate page-level error banner.
                v.state.clear_error();
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("system-proxy-progress").is_none());
        let restored = cx.update(|window, _| {
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|element| {
                    element.visible() && element.path().contains(&gpui_kit::ElementId::from(id))
                })
                .unwrap()
                .bounds()
        });
        assert_eq!(
            restored, initial_bounds,
            "switch moved after a failed request"
        );
    }
}

#[gpui_kit::test]
fn optimization_overview_buttons_and_sheet_work_in_both_themes(cx: &mut TestAppContext) {
    use crate::{
        optimization::{Command, Phase, Report, Snapshot},
        ui::{Page, UiRequest, UiResponse},
    };
    use gpui_kit::component::theme::{Theme, ThemeMode};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |view, _| {
            view.state.page = Page::Home;
            view.state
                .daemon_capabilities
                .push(crate::optimization::CAPABILITY.into());
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height) in [(960., 640.), (1280., 800.)] {
            cx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)));
            cx.update(|window, cx| {
                Theme::change(mode, Some(window), cx);
                view.update(cx, |view, cx| {
                    view.state.pending.clear();
                    view.state.optimization = Snapshot::default();
                    view.close_optimization(window, cx);
                    view.sync_form_inputs(window, cx);
                    cx.notify();
                });
            });
            cx.run_until_parked();
            let check = cx.debug_bounds("home-health-check").unwrap();
            assert!(
                cx.debug_bounds("home-health-optimize").is_none(),
                "duplicate topbar optimize entry must be removed"
            );
            assert!(check.bottom() < gpui_kit::px(height));
            assert!(check.right() < gpui_kit::px(width));
            cx.simulate_click(check.center(), gpui_kit::Modifiers::default());
            cx.run_until_parked();
            let check_request = rx.try_recv().unwrap();
            assert!(matches!(
                check_request.request,
                UiRequest::Optimization(Command::Check)
            ));
            let card = cx
                .debug_bounds("optimization-floating-card")
                .expect("network diagnostics must open as a floating rounded card overlay");
            assert!(
                !cx.update(|window, cx| window.has_active_sheet(cx)),
                "network diagnostics must not open a full-height Sheet"
            );
            let pane = cx.debug_bounds("content-pane").unwrap();
            assert!(
                card.top() > pane.top()
                    && card.top() >= gpui_kit::px(15.)
                    && card.right() <= gpui_kit::px(width - 15.)
                    && card.bottom() <= gpui_kit::px(height - 15.),
                "floating card {card:?} must preserve outer margins inside {width}x{height} without crowding the window top edge"
            );
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.state
                        .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                            &check_request,
                            UiResponse::Optimization {
                                command: Command::Check,
                                result: Ok(Snapshot {
                                    revision: 2,
                                    phase: Phase::Checking,
                                    report: Some(Report {
                                        id: 1,
                                        partial: true,
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                }),
                            },
                        ));
                    view.sync_form_inputs(window, cx);
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let cancel = cx.debug_bounds("health-cancel").unwrap();
            assert!(cancel.bottom() < gpui_kit::px(height));
            cx.simulate_click(cancel.center(), gpui_kit::Modifiers::default());
            cx.run_until_parked();
            let cancel_request = rx.try_recv().unwrap();
            assert!(matches!(
                cancel_request.request,
                UiRequest::Optimization(Command::Cancel)
            ));
            assert!(rx.try_recv().is_err());
            cx.update(|_, cx| {
                view.update(cx, |view, _| {
                    view.state
                        .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                            &cancel_request,
                            UiResponse::Optimization {
                                command: Command::Cancel,
                                result: Ok(Snapshot {
                                    revision: 3,
                                    ..Default::default()
                                }),
                            },
                        ));
                })
            });
        }
    }
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.pending.clear();
            view.state.optimization = Snapshot {
                revision: 20,
                active_probes: false,
                report: Some(Report {
                    id: 20,
                    findings: vec![crate::optimization::Finding {
                        code: "probes_disabled".into(),
                        severity: crate::optimization::Severity::Unknown,
                        detail: String::new(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
            view.sync_form_inputs(window, cx);
            view.open_optimization(false, window, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("health-active-probes").is_none(),
        "consent wall card must not be rendered"
    );
    let primary = cx.debug_bounds("health-primary").unwrap();
    cx.simulate_click(primary.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Optimization(Command::AllowProbesAndCheck)
    ));
    assert!(
        rx.try_recv().is_err(),
        "one click dispatches one atomic request"
    );
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(960.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.pending.clear();
            view.state.optimization = Snapshot {
                revision: 30,
                active_probes: true,
                report: Some(Report {
                    id: 30,
                    captured_at: crate::optimization::now(),
                    plan: Some(crate::optimization::Plan {
                        id: "bound-confirmation".into(),
                        group: "Manual".into(),
                        previous: "Old node".into(),
                        proposed: "New node".into(),
                        expires_at: crate::optimization::now() + 120,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            };
            view.sync_form_inputs(window, cx);
            view.open_optimization(true, window, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(rx.try_recv().is_err(), "showing a proposal cannot apply it");
    assert!(
        cx.debug_bounds("health-primary").is_none(),
        "plan confirmation card owns the single primary CTA"
    );
    let apply = cx.debug_bounds("health-apply").unwrap();
    assert!(apply.bottom() < gpui_kit::px(960.));
    cx.simulate_click(apply.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        matches!(rx.try_recv().unwrap().request, UiRequest::Optimization(Command::Apply { id }) if id == "bound-confirmation")
    );
    assert!(rx.try_recv().is_err());
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.pending.clear();
            view.state.optimization = Snapshot {
                revision: 35,
                active_probes: true,
                report: Some(Report {
                    id: 35,
                    groups: vec!["Manual".into()],
                    measurements: (0..20)
                        .map(|index| crate::optimization::Measurement {
                            node: format!("Long node name {index}"),
                            target: 0,
                            delay_ms: None,
                            captured_at: crate::optimization::now(),
                        })
                        .collect(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            view.sync_form_inputs(window, cx);
            view.open_optimization(false, window, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("health-primary").is_none(),
        "inline group comparison owns the single primary CTA"
    );
    let compare = cx.debug_bounds("health-optimize").unwrap();
    assert!(
        compare.bottom() < gpui_kit::px(640.),
        "next action must appear above the node list"
    );
    cx.simulate_click(compare.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "comparison requires an explicit group choice"
    );
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.pending.clear();
            view.state.optimization = Snapshot {
                revision: 40,
                report: Some(Report {
                    id: 40,
                    findings: vec![crate::optimization::Finding {
                        code: "profile".into(),
                        severity: crate::optimization::Severity::Unknown,
                        detail: String::new(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
            view.sync_form_inputs(window, cx);
            view.open_optimization(false, window, cx);
        });
    });
    cx.run_until_parked();
    let history = cx.debug_bounds("health-subview-history").unwrap();
    cx.simulate_click(history.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("health-primary").is_none(),
        "history subview is not mixed into results"
    );
    let back = cx.debug_bounds("health-subview-back").unwrap();
    cx.simulate_click(back.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let open_settings = cx.debug_bounds("health-open-settings").unwrap();
    cx.simulate_click(open_settings.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(!sheet_content_is_visible(window));
        view.read_with(cx, |view, _| {
            assert_eq!(view.state.page, Page::Settings);
            assert_eq!(
                view.settings_category,
                crate::pages::settings::SettingsCategory::Automation
            );
        });
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_optimization(false, window, cx);
        });
    });
    cx.run_until_parked();
    let primary = cx.debug_bounds("health-primary").unwrap();
    cx.simulate_click(primary.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(!sheet_content_is_visible(window));
        view.read_with(cx, |view, _| assert_eq!(view.state.page, Page::Profiles));
    });
}

/// 创建窗口：MainView + Root（与真实 main() 同构）。
fn setup(cx: &mut TestAppContext) -> (gpui_kit::Entity<Root>, ViewHolder, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (request_tx, _request_rx) = mpsc::sync_channel(32);
    let view_holder: ViewHolder = Default::default();
    let holder = view_holder.clone();
    let (root, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(request_tx, window, cx));
        *holder.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx).bg(cx.theme().background)
    });
    (root, view_holder, cx)
}

#[gpui_kit::test]
fn import_dialog_opens_and_renders(cx: &mut TestAppContext) {
    let (_, view_holder, cx) = setup(cx);
    let view = view_holder
        .borrow()
        .clone()
        .expect("view should be created");

    // 直接调用按钮回调路径（VisualTestContext 上下文，不经 WindowHandle::update，
    // 避免无谓的 root lease）。
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.open_import_dialog(window, cx));
    });
    cx.run_until_parked();

    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(
        cx.debug_bounds("dialog-layer").is_some(),
        "dialog must reach the Root overlay"
    );
}

#[gpui_kit::test]
fn yaml_sheet_opens_and_renders(cx: &mut TestAppContext) {
    let (_, view_holder, cx) = setup(cx);
    let view = view_holder
        .borrow()
        .clone()
        .expect("view should be created");

    let id = crate::domain::ProfileId::parse("demo").unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.open_yaml_sheet(id, window, cx));
    });
    cx.run_until_parked();

    assert!(cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(
        cx.update(|window, _| sheet_content_is_visible(window)),
        "sheet must reach the Root overlay"
    );
}

#[gpui_kit::test]
fn merge_sheet_opens_and_renders_without_reading_main_view(cx: &mut TestAppContext) {
    let (_, view_holder, cx) = setup(cx);
    let view = view_holder
        .borrow()
        .clone()
        .expect("view should be created");

    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.open_merge_sheet(window, cx));
    });
    // 渲染（sheet builder 执行）；此前 builder 读 MainView 会 double-lease panic，
    // 现在状态在 SheetState 实体里，渲染必须无 panic 且渲染层存在。
    cx.run_until_parked();

    assert!(cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(
        cx.update(|window, _| sheet_content_is_visible(window)),
        "merge sheet must reach the Root overlay"
    );
}

#[gpui_kit::test]
fn merged_sheet_opens_and_renders(cx: &mut TestAppContext) {
    let (_, view_holder, cx) = setup(cx);
    let view = view_holder
        .borrow()
        .clone()
        .expect("view should be created");

    let id = crate::domain::ProfileId::parse("demo").unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.open_merged_sheet(id, window, cx));
    });
    cx.run_until_parked();

    assert!(cx.update(|window, cx| window.has_active_sheet(cx)));
    assert!(
        cx.update(|window, _| sheet_content_is_visible(window)),
        "merged sheet must reach the Root overlay"
    );
}

/// 语言切换：设置写入后 MainView::lang 立即反映新语言，sync_form_inputs
/// 同步重设输入框占位（状态驱动，无需重启；占位内容正确性由 i18n 查表测试覆盖）。
#[gpui_kit::test]
fn language_switch_updates_view_language(cx: &mut TestAppContext) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot};

    let (_, view_holder, cx) = setup(cx);
    let view = view_holder
        .borrow()
        .clone()
        .expect("view should be created");

    // 设置未加载时回退英文（与 domain 默认语言一致）。
    cx.update(|_, cx| {
        view.update(cx, |view, _| assert_eq!(view.lang(), Lang::En));
    });

    // 写入 zh-CN 设置并同步表单：语言随即切换。
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..Default::default()
                },
                data_directory: "/tmp/verge-i18n-test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            view.sync_form_inputs(window, cx);
            assert_eq!(view.lang(), Lang::ZhCn);
        });
    });

    // 切回英文同样即时生效。
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            if let Some(snapshot) = view.state.application_settings.as_mut() {
                snapshot.settings.language = "en".into();
            }
            view.sync_form_inputs(window, cx);
            assert_eq!(view.lang(), Lang::En);
        });
    });
}

#[gpui_kit::test]
fn connection_table_shares_snapshot_and_updates_before_render(cx: &mut TestAppContext) {
    use crate::domain::{Connection, ConnectionSnapshot, RealtimeEvent};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .apply_realtime(RealtimeEvent::Connections(ConnectionSnapshot {
                    upload_total: 0,
                    download_total: 0,
                    connection_count: 1,
                    connections: vec![Connection {
                        id: "test-connection".into(),
                        ..Default::default()
                    }],
                }));
            view.sync_connections(cx);
            let snapshot = view.state.connections.as_ref().unwrap();
            let table = view.connections_table.read(cx);
            assert!(std::sync::Arc::ptr_eq(
                snapshot,
                table.delegate().snapshot.as_ref().unwrap()
            ));
            assert_eq!(
                table.delegate().snapshot.as_ref().unwrap().connections[0].id,
                "test-connection"
            );
        });
    });
}

#[gpui_kit::test]
fn all_pages_render_at_minimum_window_size(cx: &mut TestAppContext) {
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    for page in [
        crate::ui::Page::Home,
        crate::ui::Page::Proxies,
        crate::ui::Page::Rules,
        crate::ui::Page::Connections,
        crate::ui::Page::Profiles,
        crate::ui::Page::Test,
        crate::ui::Page::Mitm,
        crate::ui::Page::Logs,
        crate::ui::Page::Settings,
    ] {
        cx.update(|_, cx| view.update(cx, |view, cx| view.navigate(page, cx)));
        cx.run_until_parked();
        let header = cx
            .debug_bounds("page-header")
            .expect("every page has one shared header");
        assert_eq!(header.size.height, gpui_kit::px(32.), "{page:?}");
        assert!(header.right() <= gpui_kit::px(960.), "{page:?}");
        let pane = cx.debug_bounds("content-pane").unwrap();
        let expected_top = if cfg!(target_os = "windows") {
            gpui_kit::px(crate::appearance::metrics::DESKTOP_TITLEBAR_HEIGHT)
        } else {
            gpui_kit::px(8.)
        };
        assert_eq!(
            pane.top(),
            expected_top,
            "content-pane top must align cleanly with platform window chrome on {page:?}"
        );
        assert_eq!(
            pane.bottom(),
            gpui_kit::px(632.),
            "only an 8px inset, no footer on {page:?}"
        );
        assert_eq!(
            pane.right(),
            gpui_kit::px(952.),
            "shared rounded content pane on {page:?}"
        );
        let topbar_sel = match page {
            crate::ui::Page::Home => "home-topbar",
            crate::ui::Page::Proxies => "proxies-topbar",
            crate::ui::Page::Connections => "connections-topbar",
            crate::ui::Page::Profiles => "profiles-topbar",
            crate::ui::Page::Rules => "rules-topbar",
            crate::ui::Page::Test => "test-topbar",
            crate::ui::Page::Mitm => "mitm-topbar",
            crate::ui::Page::Logs => "logs-topbar",
            crate::ui::Page::Settings => "settings-topbar",
        };
        let page_content = cx.debug_bounds("page-content").unwrap();
        let topbar = cx
            .debug_bounds(topbar_sel)
            .expect("every full-bleed page renders a flush topbar");
        assert_eq!(topbar.top(), page_content.top(), "{page:?}");
        if page == crate::ui::Page::Home {
            assert_eq!(topbar.top(), pane.top() + gpui_kit::px(1.));
        }
        let dev_tag = cx.debug_bounds("home-dev-tag");
        assert_eq!(
            dev_tag.is_some(),
            page == crate::ui::Page::Home && crate::identity::AppChannel::current().is_dev(),
            "Dev tag belongs only to the Overview header in Dev builds"
        );
        if let Some(tag) = dev_tag {
            let status = cx.debug_bounds("home-core-status").unwrap();
            assert!(tag.top() >= header.top() && tag.bottom() <= header.bottom());
            assert!(tag.left() > header.left() && tag.right() < status.left());
        }
        assert!(
            (topbar.left() - page_content.left()).abs() <= gpui_kit::px(1.),
            "full-bleed topbar sits flush to pane left on {page:?}"
        );
        assert!(
            (topbar.right() - page_content.right()).abs() <= gpui_kit::px(1.),
            "full-bleed topbar sits flush to pane right on {page:?}"
        );
        assert!(
            (page_content.left() - pane.left()).abs() <= gpui_kit::px(2.),
            "full-bleed page-content sits flush inside content-pane on {page:?}"
        );
        assert_eq!(
            topbar.size.height,
            gpui_kit::px(crate::appearance::metrics::FULL_BLEED_HEADER_HEIGHT),
            "full-bleed topbar height on {page:?} must be exactly 56px"
        );
        let corner_mask = cx
            .debug_bounds("content-pane-corner-mask")
            .expect("content-pane renders four-corner mask on every page");
        assert!(
            (corner_mask.left() - pane.left()).abs() <= gpui_kit::px(2.)
                && (corner_mask.right() - pane.right()).abs() <= gpui_kit::px(2.)
                && (corner_mask.top() - pane.top()).abs() <= gpui_kit::px(2.)
                && (corner_mask.bottom() - pane.bottom()).abs() <= gpui_kit::px(2.),
            "corner mask covers content-pane corners without leak on {page:?}"
        );
    }
}

#[gpui_kit::test]
fn overview_prioritizes_traffic_and_keeps_controls_inside_configuration(cx: &mut TestAppContext) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, RunMode, ThemePreference,
    };
    use gpui_kit::{px, size};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    for (width, height) in [(960., 640.), (1280., 800.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for dark in [false, true] {
            cx.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.state.application_settings = Some(ApplicationSettingsSnapshot {
                        settings: ApplicationSettings {
                            language: "en".into(),
                            theme: if dark {
                                ThemePreference::Dark
                            } else {
                                ThemePreference::Light
                            },
                            ..Default::default()
                        },
                        data_directory: "/tmp/verge-layout-test".into(),
                        app_version: None,
                        network_scene_status: Default::default(),
                    });
                    v.state.mode = Some(RunMode::Rule);
                    v.sync_theme(window, cx);
                    cx.notify();
                });
            });
            cx.run_until_parked();
            let config = cx.debug_bounds("home-configuration").unwrap();
            let network = cx.debug_bounds("home-network-status").unwrap();
            let controls = cx.debug_bounds("home-controls").unwrap();
            let mode = cx.debug_bounds("mode-Direct").unwrap();
            let kpi_dl = cx.debug_bounds("home-kpi-download").unwrap();
            let kpi_ul = cx.debug_bounds("home-kpi-upload").unwrap();
            let kpi_lat = cx.debug_bounds("home-kpi-latency").unwrap();
            let kpi_conn = cx.debug_bounds("home-kpi-connections").unwrap();
            let traffic = cx.debug_bounds("home-telemetry-panel").unwrap();
            let rail = cx.debug_bounds("home-health-rail").unwrap();
            let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
            let chart = cx.debug_bounds("home-traffic-chart").unwrap();
            assert!(mode.right() <= config.right());
            assert!(mode.bottom() <= config.bottom());
            assert!(network.bottom() <= config.bottom());
            assert!(traffic.right() <= rail.left());
            assert_eq!(
                rail.size.width,
                px(crate::appearance::metrics::OVERVIEW_HEALTH_RAIL_WIDTH)
            );
            assert!(traffic.size.width > rail.size.width * 10.);
            assert_eq!(traffic.top(), rail.top());
            assert_eq!(traffic.bottom(), rail.bottom());
            assert!(pillar.top() >= rail.top());
            assert!(pillar.bottom() <= rail.bottom());
            assert!(kpi_dl.bottom() <= traffic.top());
            assert!(traffic.bottom() <= config.top());
            assert!(chart.size.height >= px(crate::appearance::metrics::OVERVIEW_CHART_MIN_HEIGHT));
            if width < 1100. {
                assert!(mode.top() >= controls.bottom());
                assert_eq!(kpi_ul.top(), kpi_dl.top());
                assert!(kpi_ul.right() <= kpi_dl.left());
                assert!(kpi_lat.top() >= kpi_ul.bottom());
                assert_eq!(kpi_lat.top(), kpi_conn.top());
                let header = cx.debug_bounds("page-header").unwrap();
                cx.simulate_event(gpui_kit::ScrollEvent {
                    position: gpui_kit::point(config.center().x, header.bottom() + px(40.)),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-600.))),
                    modifiers: Default::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                    source: gpui_kit::ScrollSource::Pointer,
                });
                cx.run_until_parked();
                assert_eq!(cx.debug_bounds("page-header").unwrap(), header);
                assert!(
                    cx.debug_bounds("home-health-report").is_none(),
                    "duplicate bottom-right AI button must be removed"
                );
                let scrolled_mode = cx.debug_bounds("mode-Direct").unwrap();
                assert!(
                    scrolled_mode.bottom() <= px(height),
                    "bottom pipeline band remains reachable by scrolling"
                );
                cx.simulate_event(gpui_kit::ScrollEvent {
                    position: gpui_kit::point(config.center().x, header.bottom() + px(40.)),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(600.))),
                    modifiers: Default::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                    source: gpui_kit::ScrollSource::Pointer,
                });
                cx.run_until_parked();
            } else {
                assert!(network.right() < mode.left());
                assert_eq!(kpi_ul.top(), kpi_dl.top());
                assert_eq!(kpi_dl.top(), kpi_lat.top());
                assert_eq!(kpi_lat.top(), kpi_conn.top());
                assert!(kpi_ul.right() <= kpi_dl.left());
                assert!(kpi_dl.right() <= kpi_lat.left());
                assert!(kpi_lat.right() <= kpi_conn.left());
            }
        }
    }
}

#[gpui_kit::test]
fn overview_limits_routes_and_view_all_opens_proxies(cx: &mut TestAppContext) {
    use crate::domain::{ProxyGroup, ProxySnapshot, RunMode};
    use gpui_kit::{px, size};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    for (width, height) in [(960., 640.), (1280., 800.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for count in [0, 1, 2, 3, 8] {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.state.page = crate::ui::Page::Home;
                    v.state.mode = Some(RunMode::Rule);
                    v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                        groups: (0..count)
                            .map(|i| ProxyGroup {
                                name: format!("Route {i}"),
                                kind: "Selector".into(),
                                selected: Some("A long selected node name for truncation".into()),
                                members: vec!["Node".into()],
                            })
                            .collect(),
                        ..Default::default()
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            for selector in ["home-route-0", "home-route-1"]
                .into_iter()
                .take(count.min(2))
            {
                assert!(cx.debug_bounds(selector).is_some());
            }
            assert!(cx.debug_bounds("home-route-2").is_none());
            let traffic = cx.debug_bounds("home-telemetry-panel").unwrap();
            let rail = cx.debug_bounds("home-health-rail").unwrap();
            assert_eq!(traffic.bottom(), rail.bottom(), "{count} routes at {width}");
            assert!(cx.debug_bounds("home-health-report").is_none());
            let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
            assert!(pillar.bottom() <= rail.bottom());
            let more = cx.debug_bounds("home-view-routes").unwrap();
            if more.bottom() > px(height - 24.) {
                cx.simulate_event(gpui_kit::ScrollEvent {
                    position: gpui_kit::point(traffic.left() + px(30.), px(height - 80.)),
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-600.))),
                    modifiers: Default::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                    source: gpui_kit::ScrollSource::Pointer,
                });
                cx.run_until_parked();
            }
            let more = cx.debug_bounds("home-view-routes").unwrap();
            cx.simulate_click(more.center(), Default::default());
            cx.update(|_, cx| assert_eq!(view.read(cx).state.page, crate::ui::Page::Proxies));
        }
    }
}

#[gpui_kit::test]
fn overview_report_stays_named_and_reachable_with_large_counts(cx: &mut TestAppContext) {
    use crate::domain::*;
    use gpui_kit::{px, size};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    for (width, height) in [(960., 640.), (1280., 800.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for language in ["en", "zh-CN"] {
            cx.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.state.application_settings = Some(ApplicationSettingsSnapshot {
                        settings: ApplicationSettings {
                            language: language.into(),
                            theme: ThemePreference::Light,
                            ..Default::default()
                        },
                        data_directory: "/tmp/verge-layout-test".into(),
                        app_version: None,
                        network_scene_status: Default::default(),
                    });
                    v.state.mode = Some(RunMode::Rule);
                    v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                        groups: (0..4)
                            .map(|i| ProxyGroup {
                                name: format!("Route {i}"),
                                kind: "Selector".into(),
                                selected: Some("Selected node".into()),
                                members: vec!["Selected node".into()],
                            })
                            .collect(),
                        ..Default::default()
                    });
                    v.state.rules = vec![
                        RuleEntry {
                            kind: "DOMAIN".into(),
                            payload: "example.net".into(),
                            proxy: "DIRECT".into(),
                            size: 0
                        };
                        100_000
                    ]
                    .into();
                    v.state.providers = (0..100)
                        .map(|i| ProviderSummary {
                            name: format!("Provider {i}"),
                            kind: ProviderKind::Rule,
                            vehicle: "HTTP".into(),
                            updated_at: String::new(),
                            item_count: 1000,
                        })
                        .collect();
                    v.sync_form_inputs(window, cx);
                    v.sync_theme(window, cx);
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let rail = cx.debug_bounds("home-health-rail").unwrap();
            assert!(cx.debug_bounds("home-health-report").is_none());
            let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
            let check_btn = cx.debug_bounds("home-health-check").unwrap();
            let topbar = cx.debug_bounds("home-topbar").unwrap();
            let config = cx.debug_bounds("home-configuration").unwrap();
            let groups_btn = cx.debug_bounds("home-view-groups").unwrap();
            let rules_btn = cx.debug_bounds("home-view-rules").unwrap();
            let providers_btn = cx.debug_bounds("home-view-providers").unwrap();
            let mode = cx.debug_bounds("mode-Rule").unwrap();
            assert!(
                pillar.bottom() <= rail.bottom(),
                "{language} at {width}: pillar {pillar:?} outside {rail:?}"
            );
            assert!(
                check_btn.left() >= topbar.left() && check_btn.right() <= topbar.right(),
                "{language} at {width}: diagnostics button {check_btn:?} outside topbar {topbar:?}"
            );
            assert_eq!(
                rail.bottom(),
                cx.debug_bounds("home-telemetry-panel").unwrap().bottom()
            );
            for (name, btn) in [
                ("groups", groups_btn),
                ("rules", rules_btn),
                ("providers", providers_btn),
            ] {
                assert!(
                    btn.left() >= config.left() && btn.right() <= config.right(),
                    "{language} at {width}: {name} {btn:?} overflows {config:?}"
                );
                assert!(
                    btn.bottom() <= mode.top(),
                    "{language} at {width}: {name} {btn:?} overlaps mode selector {mode:?}"
                );
            }
            cx.simulate_event(gpui_kit::ScrollEvent {
                position: gpui_kit::point(rail.center().x, px(height - 80.)),
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-1000.))),
                modifiers: Default::default(),
                touch_phase: gpui_kit::TouchPhase::Moved,
                source: gpui_kit::ScrollSource::Pointer,
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds("home-health-report").is_none());
            let check = cx.debug_bounds("home-health-check").unwrap();
            assert!(check.bottom() < px(height - 8.));
            cx.update(|window, _| {
                let snapshots = gpui_kit::base::test_support::snapshots(window);
                let check_snapshot = snapshots
                    .iter()
                    .find(|s| {
                        s.path()
                            .contains(&gpui_kit::ElementId::from("home-health-check"))
                    })
                    .unwrap();
                assert!(check_snapshot.visible());
                assert_eq!(
                    check_snapshot.label(),
                    Some(crate::i18n::tr(
                        Lang::from_code(language),
                        "optimization.check"
                    ))
                );
            });
            cx.simulate_click(check.center(), Default::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("optimization-floating-card").is_some());
            cx.update(|window, cx| {
                assert!(!window.has_active_sheet(cx));
                view.update(cx, |v, cx| v.close_optimization(window, cx));
            });
            cx.run_until_parked();
        }
    }
}

#[gpui_kit::test]
fn overview_fits_single_screen_without_scroll_at_standard_desktop_size(cx: &mut TestAppContext) {
    use crate::domain::*;
    use crate::pages::settings::SettingsCategory;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{Modifiers, px, size};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();

    for (width, height) in [(1100., 720.), (1160., 700.), (1280., 800.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for language in ["zh-CN", "en"] {
            cx.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.state.page = Page::Home;
                    v.state.core_status = CoreStatus::Running;
                    v.state.mihomo_version = Some("v1.19.2".into());
                    v.state.mode = Some(RunMode::Rule);
                    v.state.application_settings = Some(ApplicationSettingsSnapshot {
                        settings: ApplicationSettings {
                            language: language.into(),
                            theme: ThemePreference::Dark,
                            ..Default::default()
                        },
                        data_directory: "/tmp/verge-e2-test".into(),
                        app_version: None,
                        network_scene_status: Default::default(),
                    });
                    v.state.runtime_settings = Some(RuntimeSettings {
                        system_proxy_services: vec!["Wi-Fi".into()],
                        system_proxy_endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                        system_proxy_socks_endpoint: None,
                        system_proxy_unified: true,
                    });
                    v.state.network_settings = Some(NetworkSettings {
                        tun_enabled: true,
                        dns_enabled: true,
                        ipv6_enabled: false,
                    });
                    let profile_id = ProfileId::parse("prod").unwrap();
                    v.state.profiles = vec![Profile {
                        id: profile_id.clone(),
                        name: "Studio Global Subscription".into(),
                        source: ProfileSource::Remote {
                            url: "https://example.com/sub.yaml".into(),
                        },
                        update_policy: UpdatePolicy::Interval { seconds: 3600 },
                        updated_at: 1_700_000_000,
                        next_update_at: None,
                        consecutive_failures: 0,
                        subscription: Default::default(),
                        last_error: None,
                        user_agent: None,
                    }];
                    v.state.selected_profile = Some(profile_id);
                    v.state.rules = vec![
                        RuleEntry {
                            kind: "DOMAIN".into(),
                            payload: "example.com".into(),
                            proxy: "Proxy".into(),
                            size: 0,
                        };
                        698
                    ]
                    .into();
                    v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                        groups: vec![
                            ProxyGroup {
                                name: "Proxy".into(),
                                kind: "Selector".into(),
                                selected: Some("HK-01".into()),
                                members: vec!["HK-01".into(), "JP-01".into()],
                            },
                            ProxyGroup {
                                name: "Media".into(),
                                kind: "Selector".into(),
                                selected: Some("JP-01".into()),
                                members: vec!["JP-01".into()],
                            },
                        ],
                        proxies: std::collections::BTreeMap::from([
                            (
                                "HK-01".into(),
                                ProxyDetails {
                                    kind: "Shadowsocks".into(),
                                    delay: Some(46),
                                    udp: Some(true),
                                    ..Default::default()
                                },
                            ),
                            (
                                "JP-01".into(),
                                ProxyDetails {
                                    kind: "Vless".into(),
                                    delay: Some(88),
                                    udp: Some(true),
                                    ..Default::default()
                                },
                            ),
                        ]),
                    });
                    v.telemetry.update(cx, |t, cx| {
                        t.apply(
                            &[
                                RealtimeEvent::Traffic(TrafficEvent {
                                    down: 1_536_000,
                                    up: 256_000,
                                }),
                                RealtimeEvent::Memory(MemoryEvent {
                                    inuse: 64 * 1024 * 1024,
                                    oslimit: 0,
                                }),
                                RealtimeEvent::Connections(ConnectionSnapshot {
                                    connection_count: 19,
                                    connections: Vec::new(),
                                    download_total: 420 * 1024 * 1024,
                                    upload_total: 48 * 1024 * 1024,
                                }),
                            ],
                            cx,
                        );
                    });
                    v.sync_theme(window, cx);
                    v.sync_form_inputs(window, cx);
                    cx.notify();
                });
            });
            cx.run_until_parked();

            let pane = cx.debug_bounds("content-pane").unwrap();
            let topbar = cx.debug_bounds("home-topbar").unwrap();
            let header = cx.debug_bounds("page-header").unwrap();
            let body = cx.debug_bounds("home-body").unwrap();
            let e2 = cx.debug_bounds("home-e2-panel").unwrap();
            let kpi_strip = cx.debug_bounds("home-kpi-strip").unwrap();
            let middle_band = cx.debug_bounds("home-dashboard").unwrap();
            let pipeline_band = cx.debug_bounds("home-configuration").unwrap();
            assert!(cx.debug_bounds("home-health-report").is_none());
            let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
            let chart = cx.debug_bounds("home-traffic-chart").unwrap();
            let routes_label = cx.debug_bounds("home-view-routes-label").unwrap();
            let routes_icon = cx.debug_bounds("home-view-routes-icon").unwrap();
            let has_manage_profiles = cx.update(|window, _| {
                gpui_kit::base::test_support::snapshots(window)
                    .iter()
                    .any(|element| {
                        element
                            .path()
                            .contains(&gpui_kit::ElementId::from("manage-profiles"))
                    })
            });
            assert!(
                !has_manage_profiles,
                "{language} at {width}x{height}: manage-profiles button must be removed from Home topbar"
            );
            assert!(
                kpi_strip.size.height >= px(118.) && kpi_strip.size.height <= px(124.),
                "{language} at {width}x{height}: KPI strip height {:?} must sit in 118..=124px",
                kpi_strip.size.height
            );
            assert!(
                routes_label.right() <= routes_icon.left(),
                "{language} at {width}x{height}: home-view-routes must place ChevronRight after label (label={routes_label:?}, icon={routes_icon:?})"
            );

            let expected_top = if cfg!(target_os = "windows") {
                px(crate::appearance::metrics::DESKTOP_TITLEBAR_HEIGHT)
            } else {
                px(8.)
            };
            assert_eq!(pane.top(), expected_top);
            assert_eq!(
                topbar.top(),
                pane.top() + px(1.),
                "{language} at {width}x{height}: topbar must be flush to content-pane top border"
            );
            assert_eq!(
                topbar.left(),
                pane.left() + px(1.),
                "{language} at {width}x{height}: topbar must be flush to content-pane left border"
            );
            assert_eq!(
                topbar.right(),
                pane.right() - px(1.),
                "{language} at {width}x{height}: topbar must be flush to content-pane right border"
            );
            assert_eq!(
                e2.left(),
                body.left(),
                "no nested horizontal gutter on Home"
            );
            assert_eq!(
                e2.right(),
                body.right(),
                "no nested horizontal gutter on Home"
            );
            assert_eq!(
                body.bottom(),
                pane.bottom() - px(1.),
                "home-body must reach content-pane bottom border"
            );
            assert!(header.top() >= pane.top());
            assert!(body.top() >= header.bottom());
            assert!(kpi_strip.top() >= header.bottom());
            assert!(kpi_strip.bottom() <= middle_band.top());
            assert!(middle_band.bottom() <= pipeline_band.top());
            assert!(
                e2.bottom() <= body.bottom(),
                "{language} at {width}x{height}: E2 panel {e2:?} overflows home-body viewport {body:?}"
            );
            assert_eq!(
                e2.bottom(),
                body.bottom(),
                "{language} at {width}x{height}: E2 panel must fill content-pane without bottom gutter"
            );
            assert_eq!(
                pipeline_band.bottom(),
                body.bottom(),
                "{language} at {width}x{height}: bottom pipeline band must sit flush to content-pane bottom"
            );
            assert!(
                pipeline_band.size.height >= px(164.) && pipeline_band.size.height <= px(176.),
                "{language} at {width}x{height}: bottom pipeline height {:?} must sit in 164..=176px",
                pipeline_band.size.height
            );
            assert!(
                pillar.bottom() <= body.bottom(),
                "{language} at {width}x{height}: latency pillar {pillar:?} overflows home-body viewport {body:?}"
            );
            assert!(chart.size.height >= px(crate::appearance::metrics::OVERVIEW_CHART_MIN_HEIGHT));
        }
    }

    // Verify height elasticity priority: when window shrinks vertically (1160x760 -> 1160x640),
    // top KPI strip and bottom pipeline keep stable heights while the middle traffic band compresses first.
    cx.simulate_resize(size(px(1160.), px(760.)));
    cx.run_until_parked();
    let body_760 = cx.debug_bounds("home-body").unwrap();
    let e2_760 = cx.debug_bounds("home-e2-panel").unwrap();
    let kpi_760 = cx.debug_bounds("home-kpi-strip").unwrap();
    let mid_760 = cx.debug_bounds("home-dashboard").unwrap();
    let pipe_760 = cx.debug_bounds("home-configuration").unwrap();
    let chart_760 = cx.debug_bounds("home-traffic-chart").unwrap();
    assert_eq!(e2_760.bottom(), body_760.bottom());

    cx.simulate_resize(size(px(1160.), px(640.)));
    cx.run_until_parked();
    let body_640 = cx.debug_bounds("home-body").unwrap();
    let e2_640 = cx.debug_bounds("home-e2-panel").unwrap();
    let kpi_640 = cx.debug_bounds("home-kpi-strip").unwrap();
    let mid_640 = cx.debug_bounds("home-dashboard").unwrap();
    let pipe_640 = cx.debug_bounds("home-configuration").unwrap();
    let chart_640 = cx.debug_bounds("home-traffic-chart").unwrap();
    assert_eq!(e2_640.bottom(), body_640.bottom());
    assert_eq!(kpi_760.size.height, kpi_640.size.height);
    assert_eq!(pipe_760.size.height, pipe_640.size.height);
    assert!(
        pipe_640.size.height >= px(164.) && pipe_640.size.height <= px(176.),
        "pipeline height {:?} must stay comfortably expanded in 164..=176px",
        pipe_640.size.height
    );
    assert_eq!(
        mid_760.size.height - mid_640.size.height,
        px(120.),
        "middle traffic band must absorb the full 120px height drop"
    );
    assert!(chart_640.size.height < chart_760.size.height);
    assert!(chart_640.size.height >= px(crate::appearance::metrics::OVERVIEW_CHART_MIN_HEIGHT));

    // Below the safe floor (1160x540), middle band clamps at OVERVIEW_MIN_HEIGHT and scrolling activates.
    cx.simulate_resize(size(px(1160.), px(540.)));
    cx.run_until_parked();
    let pane_540 = cx.debug_bounds("content-pane").unwrap();
    let header_540 = cx.debug_bounds("page-header").unwrap();
    let e2_540 = cx.debug_bounds("home-e2-panel").unwrap();
    let kpi_540 = cx.debug_bounds("home-kpi-strip").unwrap();
    let mid_540 = cx.debug_bounds("home-dashboard").unwrap();
    let pipe_540 = cx.debug_bounds("home-configuration").unwrap();
    let chart_540 = cx.debug_bounds("home-traffic-chart").unwrap();
    assert_eq!(kpi_540.size.height, kpi_760.size.height);
    assert_eq!(pipe_540.size.height, pipe_760.size.height);
    assert!(mid_540.size.height >= px(crate::appearance::metrics::OVERVIEW_MIN_HEIGHT));
    assert!(mid_540.size.height <= px(crate::appearance::metrics::OVERVIEW_MIN_HEIGHT + 8.));
    assert!(chart_540.size.height >= px(crate::appearance::metrics::OVERVIEW_CHART_MIN_HEIGHT));
    assert!(
        e2_540.bottom() > pane_540.bottom() - px(1.),
        "scrolling activates once middle band hits its safe floor"
    );
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: gpui_kit::point(pipe_540.center().x, header_540.bottom() + px(40.)),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: gpui_kit::ScrollSource::Pointer,
    });
    cx.run_until_parked();
    let scrolled_pipe_540 = cx.debug_bounds("home-configuration").unwrap();
    assert!(
        scrolled_pipe_540.bottom() <= pane_540.bottom() - px(1.),
        "scrolling brings bottom pipeline cleanly into view when window is shorter than safe floor: {scrolled_pipe_540:?} vs {pane_540:?}"
    );
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: gpui_kit::point(pipe_540.center().x, header_540.bottom() + px(40.)),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(200.))),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: gpui_kit::ScrollSource::Pointer,
    });
    cx.run_until_parked();

    // A connection warning floats in the bottom-right overlay with zero layout shift.
    cx.simulate_resize(size(px(1160.), px(700.)));
    cx.run_until_parked();
    let baseline_topbar = cx.debug_bounds("home-topbar").unwrap();
    let baseline_body = cx.debug_bounds("home-body").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connection_notice = Some("Reconnecting to daemon…".into());
            cx.notify();
        });
    });
    cx.run_until_parked();
    let pane = cx.debug_bounds("content-pane").unwrap();
    let topbar = cx.debug_bounds("home-topbar").unwrap();
    let notice = cx.debug_bounds("daemon-connection-notice").unwrap();
    let body = cx.debug_bounds("home-body").unwrap();
    assert_eq!(topbar, baseline_topbar);
    assert_eq!(body, baseline_body);
    assert_eq!(topbar.top(), pane.top() + px(1.));
    assert!((pane.right() - notice.right() - px(16.)).abs() <= px(2.));
    assert!((pane.bottom() - notice.bottom() - px(16.)).abs() <= px(2.));
    assert!(body.bottom() <= pane.bottom());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connection_notice = None;
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Verify E2 quick links: port & TUN/DNS/IPv6 capsules -> Settings::Network, Rules link -> Rules, Connections KPI -> Connections.
    for pill in [
        "home-proxy-port",
        "home-net-tun",
        "home-net-dns",
        "home-net-ipv6",
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Home;
                v.settings_category = SettingsCategory::General;
                v.state.connection_notice = None;
                v.state.last_error = None;
                cx.notify();
            });
        });
        cx.run_until_parked();
        let target = cx.debug_bounds(pill).unwrap();
        cx.simulate_click(target.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.state.page, Page::Settings, "{pill} opens Settings");
            assert_eq!(
                v.settings_category,
                SettingsCategory::Network,
                "{pill} selects Network settings"
            );
        });
    }

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.connection_notice = None;
            v.state.last_error = None;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let rules_link = cx.debug_bounds("home-view-rules").unwrap();
    cx.simulate_click(rules_link.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).state.page, Page::Rules));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.connection_notice = None;
            v.state.last_error = None;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let conn_kpi = cx.debug_bounds("home-kpi-connections").unwrap();
    cx.simulate_click(conn_kpi.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).state.page, Page::Connections));
}

#[gpui_kit::test]
fn overview_latency_pillar_hover_pin_popover_and_lifecycle_cleanup(cx: &mut TestAppContext) {
    use crate::domain::*;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{Modifiers, point, px, size};
    use std::time::Duration;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.activate_window();
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Fast".into()),
                    members: vec![
                        "Fast".into(),
                        "Slow".into(),
                        "Failed".into(),
                        "Untested".into(),
                    ],
                }],
                proxies: std::collections::BTreeMap::from([
                    (
                        "Fast".into(),
                        ProxyDetails {
                            kind: "Shadowsocks".into(),
                            delay: Some(42),
                            ..Default::default()
                        },
                    ),
                    (
                        "Slow".into(),
                        ProxyDetails {
                            kind: "Vless".into(),
                            delay: Some(320),
                            ..Default::default()
                        },
                    ),
                    (
                        "Failed".into(),
                        ProxyDetails {
                            kind: "Trojan".into(),
                            delay: Some(0),
                            ..Default::default()
                        },
                    ),
                    (
                        "Untested".into(),
                        ProxyDetails {
                            kind: "WireGuard".into(),
                            delay: None,
                            ..Default::default()
                        },
                    ),
                ]),
            });
            v.sync_proxies(cx);
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let traffic_before = cx.debug_bounds("home-telemetry-panel").unwrap();
    let rail = cx.debug_bounds("home-health-rail").unwrap();
    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    assert!(cx.debug_bounds("home-latency-popover").is_none());

    // Hover pillar -> leftward gradient popover appears without squeezing waveform width.
    // Quick sweep (< 300ms) must not open the popover.
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("home-latency-popover").is_none(),
        "hovering latency pillar for < 300ms must not open popover prematurely"
    );
    cx.simulate_mouse_move(point(px(40.), px(40.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(350));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("home-latency-popover").is_none(),
        "leaving pillar before 300ms must cancel pending open"
    );

    // Dwell >= 300ms -> leftward gradient popover opens cleanly.
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    let popover = cx
        .debug_bounds("home-latency-popover")
        .expect("hovering latency pillar opens gradient popover");
    assert!(
        cx.debug_bounds("home-nodes-evidence").is_none(),
        "home latency popover must omit the removed disclaimer description"
    );
    assert!(cx.debug_bounds("home-latency-gradient-bar").is_some());
    assert!(
        popover.right() <= rail.left(),
        "popover {popover:?} must float to the left of rail {rail:?}"
    );
    assert!(popover.left() >= px(0.) && popover.bottom() <= px(760.));
    assert_eq!(
        cx.debug_bounds("home-telemetry-panel").unwrap().size.width,
        traffic_before.size.width,
        "floating popover must not squeeze waveform width"
    );

    // Move pointer into popover -> stays open and cancels close timer.
    cx.simulate_mouse_move(popover.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_some());
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.has_pending_timer()));

    // Move pointer away -> debounced close dismisses popover and clears timer.
    cx.simulate_mouse_move(point(px(40.), px(40.)), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.has_pending_timer()));

    // Click pillar to pin -> remains open after mouse leaves, closes on Close button.
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(40.), px(40.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_some());
    let close_btn = cx
        .debug_bounds("home-latency-close")
        .expect("pinned popover exposes Close button");
    cx.simulate_click(close_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());

    // Pin again -> click outside dismisses cleanly.
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_some());
    // Second click on pillar toggles pin off cleanly without reopening.
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_some());
    cx.simulate_click(traffic_before.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());

    // Pin again -> navigating away from Home dismisses popover and timers.
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    let view_nodes = cx.debug_bounds("home-view-nodes").unwrap();
    cx.simulate_click(view_nodes.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        let v = view.read(app);
        assert_eq!(v.state.page, Page::Proxies);
        assert_eq!(v.home_overlay.active(), None);
        assert!(!v.home_overlay.has_pending_timer());
    });

    // Return to Home, pin again -> window deactivation clears popover and timers.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_some());
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.has_pending_timer()));
}

#[gpui_kit::test]
fn overview_test_all_nodes_dispatches_real_delay_tests_and_handles_offline_and_cancel(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::ui::{CoreStatus, Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, requests) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, _| window.activate_window());

    let drain_delay_tests = || -> Vec<String> {
        let mut tested = Vec::new();
        while let Ok(env) = requests.try_recv() {
            if let UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) = env.request {
                tested.push(proxy);
            }
        }
        tested
    };

    // Offline or empty -> disabled, dispatches zero requests.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Offline;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let _ = drain_delay_tests();
    let btn = cx.debug_bounds("home-test-all-nodes").unwrap();
    cx.simulate_click(btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(drain_delay_tests().is_empty());

    // Populate 6 real testable nodes plus DIRECT, hidden node, and Selector group.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            let mut proxies = std::collections::BTreeMap::new();
            let mut members = Vec::new();
            for idx in 1..=6 {
                let name = format!("Node-{idx:02}");
                members.push(name.clone());
                proxies.insert(
                    name,
                    ProxyDetails {
                        kind: "Vless".into(),
                        ..Default::default()
                    },
                );
            }
            proxies.insert(
                "DIRECT".into(),
                ProxyDetails {
                    kind: "Direct".into(),
                    ..Default::default()
                },
            );
            proxies.insert(
                "Hidden-Node".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
                    hidden: true,
                    ..Default::default()
                },
            );
            proxies.insert(
                "Proxy".into(),
                ProxyDetails {
                    kind: "Selector".into(),
                    selected: Some("Node-01".into()),
                    ..Default::default()
                },
            );
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Node-01".into()),
                    members,
                }],
                proxies,
            });
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let _ = drain_delay_tests();

    // Click top rail button -> enqueues all 6 real nodes, dispatches first 4 in-flight slots.
    let btn = cx.debug_bounds("home-test-all-nodes").unwrap();
    cx.simulate_click(btn.center(), Modifiers::default());
    cx.run_until_parked();
    let dispatched = drain_delay_tests();
    assert_eq!(dispatched.len(), 4, "4 concurrent delay test slots");
    assert!(dispatched.iter().all(|name| name.starts_with("Node-")));
    cx.update(|_, app| {
        let proxy_page = view.read(app).proxy_page.read(app);
        assert_eq!(proxy_page.batch_progress(), Some((0, 6)));
        assert_eq!(proxy_page.queued_test_count(), 2);
    });

    // Clicking again while cancellable stops remaining queued tests.
    let btn = cx.debug_bounds("home-test-all-nodes").unwrap();
    cx.simulate_click(btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        let proxy_page = view.read(app).proxy_page.read(app);
        assert_eq!(proxy_page.queued_test_count(), 0);
        assert_eq!(proxy_page.batch_progress(), None);
    });

    // Clear in-flight state and verify popover primary button triggers the same real pipeline.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.delay_pending.clear();
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    cx.simulate_click(pillar.center(), Modifiers::default());
    cx.run_until_parked();
    let popover_btn = cx.debug_bounds("home-popover-test-all").unwrap();
    cx.simulate_click(popover_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(drain_delay_tests().len(), 4);
}

#[gpui_kit::test]
fn overview_ai_button_hover_summary_and_click_opens_sheet(cx: &mut TestAppContext) {
    use crate::optimization::{Finding, Phase, Report, Severity, Snapshot};
    use crate::ui::Page;
    use gpui_kit::{Modifiers, MouseButton, point, px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.activate_window();
    });
    cx.run_until_parked();

    let scenarios = [
        (Snapshot::default(), None),
        (
            Snapshot {
                phase: Phase::Checking,
                ..Default::default()
            },
            None,
        ),
        (
            Snapshot {
                report: Some(Report {
                    findings: vec![Finding {
                        code: "stale".into(),
                        severity: Severity::Unknown,
                        detail: String::new(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
            None,
        ),
        (
            Snapshot {
                report: Some(Report {
                    findings: vec![Finding {
                        code: "core".into(),
                        severity: Severity::Warning,
                        detail: String::new(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
            None,
        ),
        (
            Snapshot::default(),
            Some("Background service disconnected".to_owned()),
        ),
    ];

    let traffic_width = cx.debug_bounds("home-telemetry-panel").unwrap().size.width;
    assert!(
        cx.debug_bounds("home-health-report").is_none(),
        "duplicate bottom-right AI button must be removed"
    );
    assert!(cx.debug_bounds("home-optimization-popover").is_none());

    for (snapshot, disconnected) in scenarios {
        let is_disconnected = disconnected.is_some();
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Home;
                v.state.optimization = snapshot;
                v.state.connection_notice = disconnected;
                v.close_optimization(window, cx);
                v.sync_form_inputs(window, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-health-report").is_none());
        assert_eq!(
            cx.debug_bounds("home-telemetry-panel").unwrap().size.width,
            traffic_width
        );
        let check_btn = cx.debug_bounds("home-health-check").unwrap();
        cx.simulate_click(check_btn.center(), Modifiers::default());
        cx.run_until_parked();
        if is_disconnected {
            assert!(
                cx.debug_bounds("optimization-floating-card").is_none(),
                "diagnostics button stays disabled when daemon is disconnected"
            );
        } else {
            let card = cx
                .debug_bounds("optimization-floating-card")
                .expect("topbar diagnostics button must open floating card overlay");
            assert!(!cx.update(|window, cx| window.has_active_sheet(cx)));
            assert!(card.top() >= px(15.) && card.right() <= px(1200. - 15.));
            let close_btn = cx.debug_bounds("optimization-close").unwrap();
            cx.simulate_click(close_btn.center(), Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("optimization-floating-card").is_none());
        }
    }

    // Clicking topbar diagnostics button while Checking or Optimizing still opens the floating card,
    // and dismisses cleanly via backdrop click and Escape.
    for busy_phase in [Phase::Checking, Phase::Optimizing] {
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Home;
                v.state.connection_notice = None;
                v.state.optimization = Snapshot {
                    phase: busy_phase,
                    ..Default::default()
                };
                v.sync_form_inputs(window, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        let check_btn = cx.debug_bounds("home-health-check").unwrap();
        cx.simulate_click(check_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("optimization-floating-card").is_some(),
            "topbar diagnostics button must remain clickable during {busy_phase:?}"
        );
        if busy_phase == Phase::Checking {
            cx.simulate_mouse_down(
                point(px(120.), px(240.)),
                MouseButton::Left,
                Modifiers::default(),
            );
        } else {
            cx.simulate_keystrokes("escape");
        }
        cx.run_until_parked();
        assert!(cx.debug_bounds("optimization-floating-card").is_none());
    }
}

#[gpui_kit::test]
fn overview_popovers_anchor_flush_to_rail_and_survive_stepped_hover_move(cx: &mut TestAppContext) {
    use crate::domain::*;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{Modifiers, point, px, size};
    use std::time::Duration;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    let settle_overlay = |cx: &mut VisualTestContext, view: &gpui_kit::Entity<MainView>| {
        for _ in 0..4 {
            cx.update(|window, app| {
                view.update(app, |v, _| v.home_overlay.advance_test_clock_ms(80.0));
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }
    };

    for (width, height) in [(960., 640.), (1200., 760.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.update(|window, cx| {
            window.activate_window();
            view.update(cx, |v, cx| {
                v.state.page = Page::Home;
                v.state.core_status = CoreStatus::Running;
                v.state.mode = Some(RunMode::Rule);
                v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                    groups: vec![ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("Fast".into()),
                        members: vec!["Fast".into(), "Slow".into()],
                    }],
                    proxies: std::collections::BTreeMap::from([
                        (
                            "Fast".into(),
                            ProxyDetails {
                                kind: "Shadowsocks".into(),
                                delay: Some(45),
                                ..Default::default()
                            },
                        ),
                        (
                            "Slow".into(),
                            ProxyDetails {
                                kind: "Vless".into(),
                                delay: Some(260),
                                ..Default::default()
                            },
                        ),
                    ]),
                });
                v.sync_proxies(cx);
                v.sync_form_inputs(window, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();

        let traffic_width = cx.debug_bounds("home-telemetry-panel").unwrap().size.width;
        let rail = cx.debug_bounds("home-health-rail").unwrap();
        assert!(cx.debug_bounds("home-health-report").is_none());

        for (trigger_sel, popover_sel) in [("home-latency-pillar", "home-latency-popover")] {
            let trigger = cx.debug_bounds(trigger_sel).unwrap();
            cx.simulate_mouse_move(trigger.center(), None, Modifiers::default());
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(320));
            cx.run_until_parked();
            settle_overlay(cx, &view);
            let popover = cx.debug_bounds(popover_sel).unwrap_or_else(|| {
                panic!("{width}x{height}: hovering {trigger_sel} must open {popover_sel}")
            });
            let gap = rail.left() - popover.right();
            assert!(
                gap >= px(4.) && gap <= px(16.),
                "{width}x{height} {popover_sel}: expected tight gap 4..=16px from rail left {:?}, got gap={gap:?} (popover={popover:?})",
                rail.left()
            );
            assert!(
                popover.left() >= px(0.)
                    && popover.top() >= px(0.)
                    && popover.bottom() <= px(height),
                "{width}x{height} {popover_sel} must stay within viewport: {popover:?}"
            );
            assert_eq!(
                cx.debug_bounds("home-telemetry-panel").unwrap().size.width,
                traffic_width
            );

            // Step pointer horizontally leftward at 25ms intervals from trigger center into popover.
            let start_x = f32::from(trigger.center().x);
            let end_x = f32::from(popover.center().x);
            let y = trigger.center().y;
            let steps = 14;
            for step in 1..=steps {
                let x = start_x + (end_x - start_x) * (step as f32 / steps as f32);
                cx.simulate_mouse_move(point(px(x), y), None, Modifiers::default());
                cx.executor().advance_clock(Duration::from_millis(25));
                cx.update(|window, app| {
                    view.update(app, |v, _| v.home_overlay.advance_test_clock_ms(25.0));
                    let _ = window.simulate_next_frame(app);
                });
                cx.run_until_parked();
                assert!(
                    cx.debug_bounds(popover_sel).is_some(),
                    "{width}x{height} {popover_sel}: closed prematurely at step {step}/{steps} (x={x}, rail.left={:?}, popover.right={:?})",
                    rail.left(),
                    popover.right()
                );
            }

            // Leaving both trigger and popover closes cleanly after debounce + exit fade-out.
            cx.simulate_mouse_move(point(px(20.), px(20.)), None, Modifiers::default());
            cx.executor().advance_clock(Duration::from_millis(250));
            cx.run_until_parked();
            settle_overlay(cx, &view);
            assert!(cx.debug_bounds(popover_sel).is_none());
            assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
        }
    }
}

#[gpui_kit::test]
fn overview_switching_popovers_in_short_window_prevents_exiting_card_from_stealing_hover(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::pages::home::HomePopoverKind;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{Modifiers, point, px, size};
    use std::time::Duration;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.update(|window, cx| {
        cx.set_reduce_motion(false);
        window.activate_window();
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Fast".into()),
                    members: vec!["Fast".into(), "Slow".into(), "Failed".into()],
                }],
                proxies: std::collections::BTreeMap::from([
                    (
                        "Fast".into(),
                        ProxyDetails {
                            kind: "Shadowsocks".into(),
                            delay: Some(45),
                            ..Default::default()
                        },
                    ),
                    (
                        "Slow".into(),
                        ProxyDetails {
                            kind: "Vless".into(),
                            delay: Some(260),
                            ..Default::default()
                        },
                    ),
                    (
                        "Failed".into(),
                        ProxyDetails {
                            kind: "Trojan".into(),
                            delay: Some(0),
                            ..Default::default()
                        },
                    ),
                ]),
            });
            v.sync_proxies(cx);
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let advance_overlay =
        |cx: &mut VisualTestContext, view: &gpui_kit::Entity<MainView>, delta_ms: f64| {
            cx.update(|window, app| {
                view.update(app, |v, _| v.home_overlay.advance_test_clock_ms(delta_ms));
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        };

    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    assert!(cx.debug_bounds("home-health-report").is_none());

    // 1. Open and settle the latency popover.
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    for _ in 0..3 {
        advance_overlay(cx, &view, 80.0);
    }
    assert_eq!(
        cx.read_entity(&view, |v, _| v.home_overlay.active()),
        Some(HomePopoverKind::Latency)
    );
    let latency_bounds = cx.debug_bounds("home-latency-popover").unwrap();

    // 2. Leave pillar so Latency enters its exit fade-out, then re-enter mid-exit without flicker.
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(220));
    cx.run_until_parked();
    advance_overlay(cx, &view, 30.0);
    let (lat_exit_opacity, _) = cx.read_entity(&view, |v, _| {
        v.home_overlay.popover_progress(HomePopoverKind::Latency)
    });
    assert!(
        lat_exit_opacity > 0.0 && lat_exit_opacity < 1.0,
        "latency popover must still be mid-exit at 30ms, got opacity={lat_exit_opacity}"
    );

    // 3. Re-enter pillar mid-exit and slide leftward into the popover; it must reverse cleanly and stay open.
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    let start_x = f32::from(pillar.center().x);
    let end_x = f32::from(latency_bounds.center().x);
    let mid_y = pillar.center().y;
    let steps = 8;
    for step in 1..=steps {
        let x = start_x + (end_x - start_x) * (step as f32 / steps as f32);
        cx.simulate_mouse_move(point(px(x), mid_y), None, Modifiers::default());
        cx.executor().advance_clock(Duration::from_millis(15));
        advance_overlay(cx, &view, 15.0);
        assert_eq!(
            cx.read_entity(&view, |v, _| v.home_overlay.active()),
            Some(HomePopoverKind::Latency),
            "re-entering latency popover lost active state at step {step}/{steps} (x={x})"
        );
        assert!(
            cx.debug_bounds("home-latency-popover").is_some(),
            "latency popover disappeared while sliding into card at step {step}/{steps}"
        );
    }

    // 4. After transition settles, Latency stays mounted at full opacity.
    cx.executor().advance_clock(Duration::from_millis(250));
    for _ in 0..3 {
        advance_overlay(cx, &view, 80.0);
    }
    assert_eq!(
        cx.read_entity(&view, |v, _| v.home_overlay.active()),
        Some(HomePopoverKind::Latency)
    );
    let (lat_opacity, lat_slide) = cx.read_entity(&view, |v, _| {
        v.home_overlay.popover_progress(HomePopoverKind::Latency)
    });
    assert!((lat_opacity - 1.0).abs() < 1e-4);
    assert!(lat_slide.abs() < 1e-4);
    assert!(cx.debug_bounds("home-latency-popover").is_some());
}

#[gpui_kit::test]
fn overview_popovers_and_pillar_animate_enter_exit_reversal_and_respect_reduce_motion(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::pages::home::HomePopoverKind;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{Modifiers, point, px, size};
    use std::time::Duration;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, cx| {
        cx.set_reduce_motion(false);
        window.activate_window();
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Fast".into()),
                    members: vec!["Fast".into(), "Slow".into(), "Failed".into()],
                }],
                proxies: std::collections::BTreeMap::from([
                    (
                        "Fast".into(),
                        ProxyDetails {
                            kind: "Shadowsocks".into(),
                            delay: Some(42),
                            ..Default::default()
                        },
                    ),
                    (
                        "Slow".into(),
                        ProxyDetails {
                            kind: "Vless".into(),
                            delay: Some(280),
                            ..Default::default()
                        },
                    ),
                    (
                        "Failed".into(),
                        ProxyDetails {
                            kind: "Trojan".into(),
                            delay: Some(0),
                            ..Default::default()
                        },
                    ),
                ]),
            });
            v.sync_proxies(cx);
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    // Flush initial one-shot focus IME callback and settle initial KPI cross-fade so frame count starts at 0.
    let kpi = cx.read_entity(&view, |v, _| v.telemetry_kpi.clone());
    cx.update(|window, app| {
        kpi.update(app, |k, _| k.advance_test_clock_ms(500.0));
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();

    let icons = cx.read_entity(&view, |v, _| v.kubai_icons.clone());
    let advance_frame = |cx: &mut VisualTestContext,
                         view: &gpui_kit::Entity<MainView>,
                         icons: &gpui_kit::Entity<crate::kubai_icons::KubaiIcons>,
                         delta_ms: f64|
     -> usize {
        let frames = cx.update(|window, app| {
            view.update(app, |v, _| v.home_overlay.advance_test_clock_ms(delta_ms));
            icons.update(app, |ic, _| ic.advance_test_clock_ms(delta_ms));
            window.simulate_next_frame(app)
        });
        cx.run_until_parked();
        frames
    };

    // Idle vertical latency pillar geometry: 12px outer capsule, endcaps strictly inset & >= 8px tall.
    let idle_capsule = cx.debug_bounds("home-latency-capsule").unwrap();
    assert!((f32::from(idle_capsule.size.width) - 12.0).abs() < 0.5);
    let first_seg = cx.debug_bounds("home-latency-segment-first").unwrap();
    let last_seg = cx.debug_bounds("home-latency-segment-last").unwrap();
    assert!(first_seg.left() >= idle_capsule.left() + px(1.5));
    assert!(first_seg.right() <= idle_capsule.right() - px(1.5));
    assert!(first_seg.top() >= idle_capsule.top() + px(1.5));
    assert!(last_seg.bottom() <= idle_capsule.bottom() - px(1.5));
    assert!(first_seg.size.height >= px(8.0));
    assert!(last_seg.size.height >= px(8.0));
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "idle Home view must schedule 0 animation frames"
    );

    let rail = cx.debug_bounds("home-health-rail").unwrap();
    assert!(cx.debug_bounds("home-health-report").is_none());
    for (kind, trigger_sel, popover_sel) in [(
        HomePopoverKind::Latency,
        "home-latency-pillar",
        "home-latency-popover",
    )] {
        let trigger = cx.debug_bounds(trigger_sel).unwrap();
        let frames_before = cx.read_entity(&view, |v, _| v.home_overlay.frames_requested());

        // Enter: hovering trigger starts smooth slide-left + fade-in.
        cx.simulate_mouse_move(trigger.center(), None, Modifiers::default());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(320));
        cx.run_until_parked();
        let start_bounds = cx
            .debug_bounds(popover_sel)
            .expect("popover mounts on hover enter");
        assert!(cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
        assert!(cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()) > frames_before);

        let mid_frames = advance_frame(cx, &view, &icons, 30.0);
        assert!(mid_frames > 0, "{popover_sel} must schedule enter frames");
        let (mid_opacity, mid_slide) =
            cx.read_entity(&view, |v, _| v.home_overlay.popover_progress(kind));
        assert!(
            mid_opacity > 0.0 && mid_opacity < 1.0,
            "{popover_sel}: expected intermediate opacity in (0, 1), got {mid_opacity}"
        );
        assert!(
            mid_slide > 0.0 && mid_slide < 12.0,
            "{popover_sel}: expected intermediate slide_x in (0, 12), got {mid_slide}"
        );
        let mid_bounds = cx.debug_bounds(popover_sel).unwrap();
        assert!(
            mid_bounds.left() < start_bounds.left(),
            "{popover_sel} must slide leftward during enter"
        );
        if kind == HomePopoverKind::Latency {
            let mid_highlight =
                cx.read_entity(&view, |v, _| v.home_overlay.pillar_highlight_progress());
            assert!(
                mid_highlight > 0.0 && mid_highlight < 1.0,
                "pillar highlight progress should be in (0, 1), got {mid_highlight}"
            );
            let mid_capsule = cx.debug_bounds("home-latency-capsule").unwrap();
            let w = f32::from(mid_capsule.size.width);
            assert!(
                w > 12.0 && w < 14.0,
                "pillar width should interpolate smoothly between 12 and 14, got {w}"
            );
        }

        // Converge enter -> settles at ~8px left of rail and stops scheduling frames.
        let _ = advance_frame(cx, &view, &icons, 180.0);
        // Drain any icon hover animation frames so global simulate_next_frame reaches 0.
        for _ in 0..3 {
            let _ = advance_frame(cx, &view, &icons, 400.0);
        }
        let (settled_opacity, settled_slide) =
            cx.read_entity(&view, |v, _| v.home_overlay.popover_progress(kind));
        assert!((settled_opacity - 1.0).abs() < 1e-4);
        assert!(settled_slide.abs() < 1e-4);
        assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
        let settled_bounds = cx.debug_bounds(popover_sel).unwrap();
        let gap = rail.left() - settled_bounds.right();
        assert!(
            gap >= px(6.) && gap <= px(10.),
            "{popover_sel}: expected settled ~8px anchor gap from rail, got {gap:?}"
        );
        if kind == HomePopoverKind::Latency {
            let active_capsule = cx.debug_bounds("home-latency-capsule").unwrap();
            assert!((f32::from(active_capsule.size.width) - 14.0).abs() < 0.5);
            assert!(
                (cx.read_entity(&view, |v, _| v.home_overlay.pillar_highlight_progress()) - 1.0)
                    .abs()
                    < 1e-4
            );
        }
        assert_eq!(
            cx.update(|window, app| window.simulate_next_frame(app)),
            0,
            "{popover_sel}: settled popover must schedule 0 frames"
        );

        // Exit + interruptible reversal: leave -> wait debounce -> mid-exit -> re-enter smoothly.
        cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
        cx.executor().advance_clock(Duration::from_millis(220));
        cx.run_until_parked();
        assert!(
            cx.debug_bounds(popover_sel).is_some(),
            "{popover_sel} must stay mounted during exit fade-out"
        );
        assert!(cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));

        let exit_frames = advance_frame(cx, &view, &icons, 55.0);
        assert!(exit_frames > 0, "{popover_sel} must schedule exit frames");
        let (exit_opacity, exit_slide) =
            cx.read_entity(&view, |v, _| v.home_overlay.popover_progress(kind));
        assert!(
            exit_opacity > 0.0 && exit_opacity < 1.0,
            "{popover_sel}: expected mid-exit opacity in (0, 1), got {exit_opacity}"
        );
        assert!(
            exit_slide > 0.0 && exit_slide < 10.0,
            "{popover_sel}: expected mid-exit rightward slide in (0, 10), got {exit_slide}"
        );
        let exit_bounds = cx.debug_bounds(popover_sel).unwrap();
        assert!(
            exit_bounds.left() > settled_bounds.left(),
            "{popover_sel} must slide rightward during exit"
        );

        // Re-enter trigger mid-exit -> reverses continuously without unmounting or jumping to 0.
        cx.simulate_mouse_move(trigger.center(), None, Modifiers::default());
        cx.run_until_parked();
        let (rev_start_opacity, rev_start_slide) =
            cx.read_entity(&view, |v, _| v.home_overlay.popover_progress(kind));
        assert!(
            (rev_start_opacity - exit_opacity).abs() < 0.05
                && (rev_start_slide - exit_slide).abs() < 0.5,
            "{popover_sel}: interruptible reversal must continue from mid-exit state without jumping"
        );
        let _ = advance_frame(cx, &view, &icons, 50.0);
        let (rev_mid_opacity, rev_mid_slide) =
            cx.read_entity(&view, |v, _| v.home_overlay.popover_progress(kind));
        assert!(rev_mid_opacity > rev_start_opacity);
        assert!(rev_mid_slide < rev_start_slide);

        for _ in 0..3 {
            let _ = advance_frame(cx, &view, &icons, 400.0);
        }
        let (re_settled_opacity, re_settled_slide) =
            cx.read_entity(&view, |v, _| v.home_overlay.popover_progress(kind));
        assert!((re_settled_opacity - 1.0).abs() < 1e-4);
        assert!(re_settled_slide.abs() < 1e-4);
        assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

        // Full exit -> unmounts cleanly and stops all frame scheduling.
        cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
        cx.executor().advance_clock(Duration::from_millis(220));
        cx.run_until_parked();
        for _ in 0..3 {
            let _ = advance_frame(cx, &view, &icons, 200.0);
        }
        assert!(cx.debug_bounds(popover_sel).is_none());
        assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
        assert_eq!(
            cx.update(|window, app| window.simulate_next_frame(app)),
            0,
            "{popover_sel}: after full exit, 0 frames must be scheduled"
        );
    }

    // Window blur immediately collapses an in-flight transition with 0 lingering frames.
    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    let _ = advance_frame(cx, &view, &icons, 50.0);
    assert!(cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    // Flush any queued frame callback scheduled prior to blur, then verify 0 new frames.
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

    // Navigating away from Home mid-transition immediately collapses popover and stops frames.
    cx.update(|window, app| {
        window.activate_window();
        view.update(app, |_, cx| cx.notify());
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.run_until_parked();
    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    let _ = advance_frame(cx, &view, &icons, 30.0);
    assert!(cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    cx.update(|_, app| {
        view.update(app, |v, cx| v.navigate(Page::Proxies, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    let frames_after_nav = cx.read_entity(&view, |v, _| v.home_overlay.frames_requested());
    for _ in 0..3 {
        let _ = advance_frame(cx, &view, &icons, 400.0);
    }
    assert_eq!(
        cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()),
        frames_after_nav,
        "navigating away from Home must not schedule any further home_overlay frames"
    );
    assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

    // Opening Optimization Sheet mid-transition immediately collapses popover and stops frames.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.run_until_parked();
    let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    let _ = advance_frame(cx, &view, &icons, 30.0);
    assert!(cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    let frames_after_sheet = cx.read_entity(&view, |v, _| v.home_overlay.frames_requested());
    for _ in 0..3 {
        let _ = advance_frame(cx, &view, &icons, 400.0);
    }
    assert_eq!(
        cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()),
        frames_after_sheet,
        "opening optimization sheet must stop home_overlay frames immediately"
    );
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.update(|window, app| {
        view.update(app, |v, cx| v.close_optimization(window, cx));
    });
    cx.run_until_parked();
    for _ in 0..3 {
        cx.update(|_, app| {
            view.update(app, |v, _| {
                v.optimization_overlay.advance_test_clock_ms(400.0)
            });
        });
        let _ = advance_frame(cx, &view, &icons, 400.0);
    }
    assert!(cx.debug_bounds("optimization-floating-card").is_none());
    assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

    // reduce_motion snaps instantaneously with zero animation frames scheduled.
    cx.update(|window, app| {
        app.set_reduce_motion(true);
        window.activate_window();
        view.update(app, |_, cx| cx.notify());
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.run_until_parked();
    let frames_before_rm = cx.read_entity(&view, |v, _| v.home_overlay.frames_requested());
    cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    let (rm_opacity, rm_slide) = cx.read_entity(&view, |v, _| {
        v.home_overlay.popover_progress(HomePopoverKind::Latency)
    });
    assert!((rm_opacity - 1.0).abs() < 1e-4);
    assert!(rm_slide.abs() < 1e-4);
    assert!(!cx.read_entity(&view, |v, _| v.home_overlay.is_animating()));
    assert_eq!(
        cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()),
        frames_before_rm
    );
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "reduce_motion hover enter must schedule 0 frames"
    );
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(220));
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-latency-popover").is_none());
    assert_eq!(
        cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()),
        frames_before_rm
    );
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "reduce_motion hover exit must schedule 0 frames"
    );
}

#[gpui_kit::test]
fn overview_batch_test_cancels_queue_and_blocks_dispatch_when_core_goes_offline(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::ui::{CoreStatus, Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, requests) = mpsc::sync_channel(64);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, _| window.activate_window());

    let drain_delay_tests = || -> Vec<String> {
        let mut tested = Vec::new();
        while let Ok(env) = requests.try_recv() {
            if let UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) = env.request {
                tested.push(proxy);
            }
        }
        tested
    };

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            let mut proxies = std::collections::BTreeMap::new();
            let mut members = Vec::new();
            for idx in 1..=8 {
                let name = format!("Node-{idx:02}");
                members.push(name.clone());
                proxies.insert(
                    name,
                    ProxyDetails {
                        kind: "Vless".into(),
                        ..Default::default()
                    },
                );
            }
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Node-01".into()),
                    members,
                }],
                proxies,
            });
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let _ = drain_delay_tests();

    // Start batch test -> 4 in-flight, 4 queued.
    let btn = cx.debug_bounds("home-test-all-nodes").unwrap();
    cx.simulate_click(btn.center(), Modifiers::default());
    cx.run_until_parked();
    let initial = drain_delay_tests();
    assert_eq!(initial.len(), 4);
    cx.update(|_, app| {
        let page = view.read(app).proxy_page.read(app);
        assert_eq!(page.batch_progress(), Some((0, 8)));
        assert_eq!(page.queued_test_count(), 4);
    });

    // Core goes offline at the same moment an in-flight node finishes and frees a slot.
    let completed_node = initial[0].clone();
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Offline;
            v.state.delay_pending.remove(&completed_node);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        drain_delay_tests().is_empty(),
        "offline core must never dispatch queued batch nodes when an in-flight slot completes"
    );
    cx.update(|_, app| {
        let page = view.read(app).proxy_page.read(app);
        assert_eq!(page.queued_test_count(), 0);
        assert_eq!(page.batch_progress(), None);
    });
}

#[gpui_kit::test]
fn overview_global_mode_batch_test_shows_progress_and_stop_on_proxies_page(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::ui::{CoreStatus, Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, requests) = mpsc::sync_channel(64);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, _| window.activate_window());

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Global);
            let mut proxies = std::collections::BTreeMap::new();
            let mut members = Vec::new();
            for idx in 1..=8 {
                let name = format!("Global-{idx:02}");
                members.push(name.clone());
                proxies.insert(
                    name,
                    ProxyDetails {
                        kind: "Shadowsocks".into(),
                        ..Default::default()
                    },
                );
            }
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "GLOBAL".into(),
                    kind: "Selector".into(),
                    selected: Some("Global-01".into()),
                    members,
                }],
                proxies,
            });
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    while requests.try_recv().is_ok() {}

    // Start batch test from Home in Global mode.
    let btn = cx.debug_bounds("home-test-all-nodes").unwrap();
    cx.simulate_click(btn.center(), Modifiers::default());
    cx.run_until_parked();
    let mut dispatched = 0usize;
    while let Ok(env) = requests.try_recv() {
        if matches!(
            env.request,
            UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. })
        ) {
            dispatched += 1;
        }
    }
    assert_eq!(dispatched, 4);

    // Switch to Proxies page -> Global mode must show stop-all-tests button with live progress.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.page = Page::Proxies;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let stop_btn = cx
        .debug_bounds("stop-all-tests")
        .expect("Proxies toolbar must show stop-all-tests during Global-mode batch test");
    cx.simulate_click(stop_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, app| {
        let page = view.read(app).proxy_page.read(app);
        assert_eq!(page.queued_test_count(), 0);
        assert_eq!(page.batch_progress(), None);
    });
    assert!(cx.debug_bounds("stop-all-tests").is_none());
}

#[gpui_kit::test]
fn overview_profile_resource_counts_navigate_to_proxies_rules_and_profiles(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::ui::Page;
    use gpui_kit::{Modifiers, px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.mode = Some(RunMode::Rule);
            let profile_id = ProfileId::parse("main").unwrap();
            v.state.profiles = vec![Profile {
                id: profile_id.clone(),
                name: "1111".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 1_700_000_000,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            }];
            v.state.selected_profile = Some(profile_id);
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("HK-01".into()),
                    members: vec!["HK-01".into()],
                }],
                ..Default::default()
            });
            v.state.rules = vec![
                RuleEntry {
                    kind: "DOMAIN".into(),
                    payload: "example.com".into(),
                    proxy: "Proxy".into(),
                    size: 0,
                };
                12
            ]
            .into();
            v.state.providers = vec![ProviderSummary {
                name: "sub".into(),
                kind: ProviderKind::Proxy,
                vehicle: "HTTP".into(),
                updated_at: String::new(),
                item_count: 10,
            }];
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    for (selector, expected_page) in [
        ("home-view-groups", Page::Proxies),
        ("home-view-rules", Page::Rules),
        ("home-view-providers", Page::Profiles),
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Home;
                v.state.connection_notice = None;
                v.state.last_error = None;
                cx.notify();
            });
        });
        cx.run_until_parked();
        let btn = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(btn.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).state.page,
                expected_page,
                "{selector} should navigate to {expected_page:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn pipeline_beam_respects_reduce_motion_inactive_window_page_switch_and_proxy_off(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        AutoProxyState, ProxyEndpoint, ProxyProtocolState, RunMode, SystemProxyServiceState,
        SystemProxyState,
    };
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{px, size};

    let make_proxy_state = |enabled: bool| {
        let endpoint = ProxyEndpoint::new("127.0.0.1", 7897).unwrap();
        let proto = ProxyProtocolState { enabled, endpoint };
        SystemProxyState {
            services: vec![SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: proto.clone(),
                secure_web: proto.clone(),
                socks: proto,
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: Vec::new(),
            }],
            recovery_pending: false,
        }
    };

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(false);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.system_proxy = Some(make_proxy_state(true));
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let mut visual_cx = gpui_kit::VisualTestContext::from_window(window.into(), cx);
    let cx = &mut visual_cx;
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        window.activate_window();
        view.update(cx, |_, cx| cx.notify());
    });
    cx.run_until_parked();
    // Flush MainView::new's one-shot focus IME coordinate callback.
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();

    let beam = cx.read_entity(&view, |v, _| v.pipeline_beam.clone());
    let icons = cx.read_entity(&view, |v, _| v.kubai_icons.clone());

    // Waiting phase: enabled with cancellable timer, 0 animation frames scheduled.
    cx.update(|window, app| {
        let state = beam.read(app);
        assert!(state.is_enabled(app));
        assert!(state.has_pending_timer());
        assert!(!state.is_sweeping());
        assert_eq!(state.frames_requested(), 0);
        assert_eq!(
            window.simulate_next_frame(app),
            0,
            "idle wait interval must schedule 0 frames"
        );
    });

    // Active sweep phase: schedules frames while advancing, then converges cleanly to wait phase.
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    let mut frames = 0usize;
    for _ in 0..4 {
        cx.update(|window, app| {
            beam.update(app, |b, _| b.advance_test_clock_ms(120.0));
            frames += window.simulate_next_frame(app);
        });
        cx.run_until_parked();
    }
    assert!(frames > 0, "active sweep must schedule frames");
    assert!(cx.read_entity(&beam, |b, _| b.frames_requested()) > 0);
    assert!(cx.read_entity(&beam, |b, _| b.is_sweeping()));

    cx.update(|window, app| {
        beam.update(app, |b, _| b.advance_test_clock_ms(1500.0));
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert!(!beam.read(app).is_sweeping());
        assert!(beam.read(app).has_pending_timer());
        assert_eq!(window.simulate_next_frame(app), 0);
    });

    // Helper to assert an active sweep stops immediately with 0 frames and 0 leaked timers.
    let assert_stopped =
        |cx: &mut gpui_kit::VisualTestContext, reason: &str, check_window_idle: bool| {
            cx.run_until_parked();
            let before = cx.read_entity(&beam, |b, _| b.frames_requested());
            for _ in 0..3 {
                cx.update(|window, app| {
                    icons.update(app, |i, _| i.advance_test_clock_ms(2000.0));
                    let _ = window.simulate_next_frame(app);
                });
                cx.run_until_parked();
            }
            cx.update(|window, app| {
                let state = beam.read(app);
                assert!(!state.is_sweeping(), "{reason}: sweep must stop");
                assert!(
                    !state.has_pending_timer(),
                    "{reason}: pending timer must cancel"
                );
                assert_eq!(
                    state.frames_requested(),
                    before,
                    "{reason}: beam must request 0 animation frames"
                );
                if check_window_idle {
                    assert_eq!(
                        window.simulate_next_frame(app),
                        0,
                        "{reason}: window must schedule 0 frames"
                    );
                }
            });
        };

    // 1. Reduce motion
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        app.set_reduce_motion(true);
        view.update(app, |_, cx| cx.notify());
    });
    assert_stopped(cx, "reduce_motion", true);
    cx.update(|_, app| {
        app.set_reduce_motion(false);
        view.update(app, |_, cx| cx.notify());
    });
    cx.run_until_parked();

    // 2. System proxy off
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.system_proxy = Some(make_proxy_state(false));
            cx.notify();
        });
    });
    // Switch widget runs its own brief thumb transition when checked changes; assert beam schedules 0 frames.
    assert_stopped(cx, "system_proxy_off", false);
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.system_proxy = Some(make_proxy_state(true));
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 3. Core offline
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Offline;
            cx.notify();
        });
    });
    assert_stopped(cx, "core_offline", false);
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Running;
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 4. Page switch away from Home
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.navigate(Page::Profiles, cx);
            v.state.pending.clear();
            cx.notify();
        });
    });
    assert_stopped(cx, "page_switch", true);
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.page = Page::Home;
            v.pipeline_beam.update(cx, |b, cx| b.set_on_home(true, cx));
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 5. Window inactive
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    cx.deactivate_window();
    assert_stopped(cx, "window_inactive", true);
    cx.update(|window, app| {
        window.activate_window();
        view.update(app, |_, cx| cx.notify());
    });
    cx.run_until_parked();

    // 6. Narrow compact layout (< 820px content width)
    cx.update(|_, app| {
        beam.update(app, |b, cx| b.trigger_test_sweep(cx));
    });
    cx.run_until_parked();
    cx.simulate_resize(size(px(960.), px(640.)));
    assert_stopped(cx, "compact_layout", false);
}

#[gpui_kit::test]
fn overview_kpi_number_flow_animates_then_stops_at_zero_frames(cx: &mut TestAppContext) {
    use crate::domain::{
        ConnectionSnapshot, MemoryEvent, ProxyDetails, ProxyGroup, ProxySnapshot, RealtimeEvent,
        RunMode, TrafficEvent,
    };
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(false);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let window = cx.open_window(size(px(1280.), px(800.)), |window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("HK-01".into()),
                    members: vec!["HK-01".into()],
                }],
                proxies: std::collections::BTreeMap::from([(
                    "HK-01".into(),
                    ProxyDetails {
                        kind: "Shadowsocks".into(),
                        delay: Some(42),
                        ..Default::default()
                    },
                )]),
            });
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[
                        RealtimeEvent::Traffic(TrafficEvent { down: 8_499, up: 0 }),
                        RealtimeEvent::Memory(MemoryEvent {
                            inuse: 32 * 1024 * 1024,
                            oslimit: 0,
                        }),
                        RealtimeEvent::Connections(ConnectionSnapshot {
                            connection_count: 56,
                            connections: Vec::new(),
                            download_total: 1024 * 1024,
                            upload_total: 128 * 1024,
                        }),
                    ],
                    cx,
                );
            });
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let mut visual_cx = gpui_kit::VisualTestContext::from_window(window.into(), cx);
    let cx = &mut visual_cx;
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, app| {
        window.activate_window();
        view.update(app, |_, cx| cx.notify());
    });
    cx.run_until_parked();
    // Flush MainView::new's one-shot focus IME callback.
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();

    let kpi = cx.read_entity(&view, |v, _| v.telemetry_kpi.clone());
    // First mount renders initial metrics statically without rolling from zero.
    cx.update(|window, app| {
        let strip = kpi.read(app);
        assert!(!strip.is_animating());
        assert_eq!(strip.frames_requested(), 0);
        assert_eq!(strip.download_flow().target_display(), "8.3 KB/s");
        assert_eq!(strip.connections_flow().target_display(), "56");
        assert_eq!(window.simulate_next_frame(app), 0);
    });

    // Real value change starts per-digit rolling and requests frames until settled.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.delays.insert("HK-01".into(), 128);
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[
                        RealtimeEvent::Traffic(TrafficEvent {
                            down: 60_211,
                            up: 8_499,
                        }),
                        RealtimeEvent::Connections(ConnectionSnapshot {
                            connection_count: 57,
                            connections: Vec::new(),
                            download_total: 2 * 1024 * 1024,
                            upload_total: 256 * 1024,
                        }),
                    ],
                    cx,
                );
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&kpi, |k, _| k.is_animating()));
    assert!(cx.read_entity(&kpi, |k, _| k.frames_requested()) > 0);

    let mut mid_frames = 0usize;
    for _ in 0..2 {
        cx.update(|window, app| {
            kpi.update(app, |k, _| k.advance_test_clock_ms(120.0));
            mid_frames += window.simulate_next_frame(app);
        });
        cx.run_until_parked();
    }
    assert!(mid_frames > 0, "rolling KPI digits must advance frames");
    assert!(cx.read_entity(&kpi, |k, _| k.is_animating()));

    // Past ROLL_DURATION_MS, all slots converge and schedule 0 further frames.
    cx.update(|window, app| {
        kpi.update(app, |k, _| k.advance_test_clock_ms(300.0));
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert!(!kpi.read(app).is_animating());
        assert_eq!(
            window.simulate_next_frame(app),
            0,
            "settled KPI NumberFlow must schedule 0 animation frames"
        );
    });

    // reduce_motion snaps immediately with 0 frames.
    cx.update(|_, app| {
        app.set_reduce_motion(true);
        view.update(app, |v, cx| {
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[RealtimeEvent::Connections(ConnectionSnapshot {
                        connection_count: 58,
                        connections: Vec::new(),
                        download_total: 2 * 1024 * 1024,
                        upload_total: 256 * 1024,
                    })],
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert!(!kpi.read(app).is_animating());
        assert_eq!(window.simulate_next_frame(app), 0);
        app.set_reduce_motion(false);
    });
    cx.run_until_parked();

    // Deactivating the window mid-roll stops animating and schedules 0 frames.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[RealtimeEvent::Connections(ConnectionSnapshot {
                        connection_count: 59,
                        connections: Vec::new(),
                        download_total: 2 * 1024 * 1024,
                        upload_total: 256 * 1024,
                    })],
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&kpi, |k, _| k.is_animating()));
    cx.deactivate_window();
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        assert!(!kpi.read(app).is_animating());
        assert_eq!(window.simulate_next_frame(app), 0);
        window.activate_window();
        view.update(app, |_, cx| cx.notify());
    });
    cx.run_until_parked();

    // Navigating away from Home mid-roll snaps cleanly and stops all frame scheduling.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[RealtimeEvent::Connections(ConnectionSnapshot {
                        connection_count: 60,
                        connections: Vec::new(),
                        download_total: 2 * 1024 * 1024,
                        upload_total: 256 * 1024,
                    })],
                    cx,
                );
            });
        });
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&kpi, |k, _| k.is_animating()));
    let icons = cx.read_entity(&view, |v, _| v.kubai_icons.clone());
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.navigate(Page::Proxies, cx);
            v.state.pending.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();
    let kpi_frames_after_nav = cx.read_entity(&kpi, |k, _| k.frames_requested());
    for _ in 0..3 {
        cx.update(|window, app| {
            icons.update(app, |i, _| i.advance_test_clock_ms(2000.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();
    }
    cx.update(|window, app| {
        assert!(!kpi.read(app).is_animating());
        assert_eq!(kpi.read(app).frames_requested(), kpi_frames_after_nav);
        assert_eq!(window.simulate_next_frame(app), 0);
    });
}

#[gpui_kit::test]
fn overview_primary_latency_kpi_handles_direct_untested_timeout_and_offline(
    cx: &mut TestAppContext,
) {
    use crate::domain::*;
    use crate::pages::home::telemetry::{
        PrimaryLatencyState, format_primary_latency, resolve_leaf, resolve_primary_latency,
    };
    use crate::ui::CoreStatus;
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::{px, size};
    use std::collections::BTreeMap;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    // Helper to build a proxy snapshot with nested groups and a cycle group.
    let make_nested_snapshot = |hk_delay: Option<u32>| {
        std::sync::Arc::new(ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Auto".into()),
                    members: vec!["Auto".into()],
                },
                ProxyGroup {
                    name: "Auto".into(),
                    kind: "URLTest".into(),
                    selected: Some("HK-01".into()),
                    members: vec!["HK-01".into()],
                },
                ProxyGroup {
                    name: "GLOBAL".into(),
                    kind: "Selector".into(),
                    selected: Some("US-01".into()),
                    members: vec!["US-01".into()],
                },
            ],
            proxies: BTreeMap::from([
                (
                    "Proxy".into(),
                    ProxyDetails {
                        kind: "Selector".into(),
                        selected: Some("Auto".into()),
                        ..Default::default()
                    },
                ),
                (
                    "Auto".into(),
                    ProxyDetails {
                        kind: "URLTest".into(),
                        selected: Some("HK-01".into()),
                        ..Default::default()
                    },
                ),
                (
                    "HK-01".into(),
                    ProxyDetails {
                        kind: "Shadowsocks".into(),
                        delay: hk_delay,
                        ..Default::default()
                    },
                ),
                (
                    "US-01".into(),
                    ProxyDetails {
                        kind: "Vless".into(),
                        delay: Some(260),
                        ..Default::default()
                    },
                ),
            ]),
        })
    };

    // 1. Cycle protection, unselected groups, and depth exhaustion must never treat a group as a leaf.
    let cycle_snapshot = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "LoopA".into(),
                kind: "Selector".into(),
                selected: Some("LoopB".into()),
                members: vec!["LoopB".into()],
            },
            ProxyGroup {
                name: "LoopB".into(),
                kind: "Selector".into(),
                selected: Some("LoopA".into()),
                members: vec!["LoopA".into()],
            },
        ],
        proxies: BTreeMap::from([
            (
                "LoopA".into(),
                ProxyDetails {
                    kind: "Selector".into(),
                    selected: Some("LoopB".into()),
                    delay: Some(45),
                    ..Default::default()
                },
            ),
            (
                "LoopB".into(),
                ProxyDetails {
                    kind: "Selector".into(),
                    selected: Some("LoopA".into()),
                    delay: Some(62),
                    ..Default::default()
                },
            ),
        ]),
    };
    assert_eq!(resolve_leaf(&cycle_snapshot, "LoopA"), None);

    // Cyclic group with historical group delays must still resolve to Unavailable ("—", "—").
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = std::sync::Arc::new(cycle_snapshot.clone());
            v.state.delays.insert("LoopA".into(), 33);
            v.state.delays.insert("LoopB".into(), 44);
            assert_eq!(
                resolve_primary_latency(&v.state),
                PrimaryLatencyState::Unavailable
            );
            let (value, sub, _) =
                format_primary_latency(&resolve_primary_latency(&v.state), Lang::ZhCn, cx);
            assert_eq!(value, "—");
            assert_eq!(sub, "—");
            v.state.delays.clear();
        });
    });

    // Unselected top-level group and unselected nested group with historical group delay both resolve to Unavailable.
    let unselected_nested = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Proxy".into(),
                kind: "Selector".into(),
                selected: Some("EmptyAuto".into()),
                members: vec!["EmptyAuto".into()],
            },
            ProxyGroup {
                name: "EmptyAuto".into(),
                kind: "URLTest".into(),
                selected: None,
                members: vec![],
            },
        ],
        proxies: BTreeMap::from([(
            "EmptyAuto".into(),
            ProxyDetails {
                kind: "URLTest".into(),
                selected: None,
                delay: Some(38),
                ..Default::default()
            },
        )]),
    };
    assert_eq!(resolve_leaf(&unselected_nested, "EmptyAuto"), None);
    cx.update(|_, app| {
        view.update(app, |v, _| {
            v.state.proxies = std::sync::Arc::new(unselected_nested);
            v.state.delays.insert("EmptyAuto".into(), 29);
            assert_eq!(
                resolve_primary_latency(&v.state),
                PrimaryLatencyState::Unavailable
            );
            v.state.proxies = std::sync::Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: None,
                    members: vec!["HK-01".into()],
                }],
                proxies: BTreeMap::new(),
            });
            assert_eq!(
                resolve_primary_latency(&v.state),
                PrimaryLatencyState::Unavailable
            );
            v.state.delays.clear();
        });
    });

    // Depth-exhausted chain (> 16 nested groups) must not fall back to the intermediate group's delay.
    let mut deep_groups = Vec::new();
    let mut deep_proxies = BTreeMap::new();
    for depth in 0..18 {
        let name = format!("G{depth}");
        let next = if depth == 17 {
            "DeepLeaf".into()
        } else {
            format!("G{}", depth + 1)
        };
        deep_groups.push(ProxyGroup {
            name: name.clone(),
            kind: "Selector".into(),
            selected: Some(next.clone()),
            members: vec![next.clone()],
        });
        deep_proxies.insert(
            name,
            ProxyDetails {
                kind: "Selector".into(),
                selected: Some(next),
                delay: Some(25),
                ..Default::default()
            },
        );
    }
    deep_proxies.insert(
        "DeepLeaf".into(),
        ProxyDetails {
            kind: "Shadowsocks".into(),
            delay: Some(50),
            ..Default::default()
        },
    );
    let deep_snapshot = ProxySnapshot {
        groups: deep_groups,
        proxies: deep_proxies,
    };
    assert_eq!(resolve_leaf(&deep_snapshot, "G1"), None);
    cx.update(|_, app| {
        view.update(app, |v, _| {
            v.state.proxies = std::sync::Arc::new(deep_snapshot);
            assert_eq!(
                resolve_primary_latency(&v.state),
                PrimaryLatencyState::Unavailable
            );
        });
    });

    // 2. Measured via nested group (Proxy -> Auto -> HK-01, 48 ms).
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..Default::default()
                },
                data_directory: "/tmp/verge-latency-test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = make_nested_snapshot(Some(48));
            v.state.delays.clear();
            v.state.delay_errors.clear();
            assert_eq!(
                resolve_primary_latency(&v.state),
                PrimaryLatencyState::Measured {
                    delay_ms: 48,
                    node_name: "HK-01".into(),
                }
            );
            let (value, sub, color) =
                format_primary_latency(&resolve_primary_latency(&v.state), Lang::ZhCn, cx);
            assert_eq!(value, "48 ms");
            assert_eq!(sub, "HK-01");
            assert_eq!(color, cx.theme().success);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let kpi = view.read(app).telemetry_kpi.read(app);
        assert_eq!(
            kpi.primary_latency_state(),
            &PrimaryLatencyState::Measured {
                delay_ms: 48,
                node_name: "HK-01".into()
            }
        );
        let snapshot = gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .find(|s| {
                s.path()
                    .contains(&gpui_kit::ElementId::from("home-kpi-latency"))
            })
            .unwrap();
        assert!(snapshot.label().unwrap().contains("48 ms"));
        assert!(snapshot.label().unwrap().contains("HK-01"));
    });

    // 3. Timeout via delay_errors superseding cached delay & via delay == Some(0).
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.delay_errors.insert(
                "HK-01".into(),
                AppError::new(ErrorCode::RequestTimeout, "timeout"),
            );
            let resolved = resolve_primary_latency(&v.state);
            assert_eq!(
                resolved,
                PrimaryLatencyState::Timeout {
                    node_name: "HK-01".into()
                }
            );
            let (value, sub, color) = format_primary_latency(&resolved, Lang::ZhCn, cx);
            assert_eq!(value, "超时");
            assert_ne!(value, "0 ms");
            assert_eq!(sub, "HK-01");
            assert_eq!(color, cx.theme().danger);

            v.state.delay_errors.clear();
            v.state.proxies = make_nested_snapshot(Some(0));
            assert_eq!(
                resolve_primary_latency(&v.state),
                PrimaryLatencyState::Timeout {
                    node_name: "HK-01".into()
                }
            );
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 4. Untested (delay == None): truthful "—", never "0 ms".
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.proxies = make_nested_snapshot(None);
            let resolved = resolve_primary_latency(&v.state);
            assert_eq!(
                resolved,
                PrimaryLatencyState::Untested {
                    node_name: "HK-01".into()
                }
            );
            let (value, sub, color) = format_primary_latency(&resolved, Lang::ZhCn, cx);
            assert_eq!(value, "—");
            assert!(sub.contains("未测速"));
            assert!(sub.contains("HK-01"));
            assert_eq!(color, cx.theme().muted_foreground);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 5. Direct mode: displays 直连 / 不经过代理节点.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.mode = Some(RunMode::Direct);
            let resolved = resolve_primary_latency(&v.state);
            assert_eq!(resolved, PrimaryLatencyState::Direct);
            let (value, sub, color) = format_primary_latency(&resolved, Lang::ZhCn, cx);
            assert_eq!(value, "直连");
            assert_eq!(sub, "不经过代理节点");
            assert_eq!(color, cx.theme().chart_2);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 6. Global mode anchors on GLOBAL group (US-01, 260 ms -> warning color).
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.mode = Some(RunMode::Global);
            let resolved = resolve_primary_latency(&v.state);
            assert_eq!(
                resolved,
                PrimaryLatencyState::Measured {
                    delay_ms: 260,
                    node_name: "US-01".into(),
                }
            );
            let (value, sub, color) = format_primary_latency(&resolved, Lang::ZhCn, cx);
            assert_eq!(value, "260 ms");
            assert_eq!(sub, "US-01");
            assert_eq!(color, cx.theme().warning);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 7. Offline core takes precedence over cached delays and Direct mode.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Offline;
            let resolved = resolve_primary_latency(&v.state);
            assert_eq!(resolved, PrimaryLatencyState::Offline);
            let (value, sub, color) = format_primary_latency(&resolved, Lang::ZhCn, cx);
            assert_eq!(value, "—");
            assert_eq!(sub, "离线");
            assert_eq!(color, cx.theme().muted_foreground);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 8. No profile / empty groups -> Unavailable ("—", "—").
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = std::sync::Arc::new(ProxySnapshot::default());
            let resolved = resolve_primary_latency(&v.state);
            assert_eq!(resolved, PrimaryLatencyState::Unavailable);
            let (value, sub, _) = format_primary_latency(&resolved, Lang::ZhCn, cx);
            assert_eq!(value, "—");
            assert_eq!(sub, "—");
            cx.notify();
        });
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn overview_axis_ticks_fit_large_scales_on_one_line(cx: &mut TestAppContext) {
    use crate::domain::{RealtimeEvent, TrafficEvent};
    use gpui_kit::{px, size};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    for (peak, top_label) in [
        (512, "1000"),
        (819_200, "1000"),
        (1_073_600_000, "2000"),
        (u64::MAX, "20000000000"),
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.telemetry.update(cx, |t, cx| {
                    t.apply(
                        &[RealtimeEvent::Traffic(TrafficEvent { up: 0, down: peak })],
                        cx,
                    )
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        let required_width = cx.update(|window, _| {
            window
                .text_system()
                .shape_line(
                    top_label.into(),
                    px(12.),
                    &[gpui_kit::TextRun {
                        len: top_label.len(),
                        font: window.text_style().font(),
                        ..Default::default()
                    }],
                    None,
                )
                .width()
        });
        assert!(cx.debug_bounds("home-traffic-tick-0").unwrap().size.width >= required_width);
        for selector in [
            "home-traffic-tick-0",
            "home-traffic-tick-1",
            "home-traffic-tick-2",
        ] {
            let tick = cx.debug_bounds(selector).unwrap();
            assert_eq!(tick.size.height, px(12.), "peak {peak}: {tick:?}");
        }
    }
}

#[gpui_kit::test]
fn connection_close_button_dispatches_immediately(cx: &mut TestAppContext) {
    use crate::domain::{Connection, ConnectionSnapshot, RealtimeEvent, RuntimeCommand};
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    let view = holder.borrow().clone().unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state
                .apply_realtime(RealtimeEvent::Connections(ConnectionSnapshot {
                    upload_total: 0,
                    download_total: 0,
                    connection_count: 1,
                    connections: vec![Connection {
                        id: "close-now".into(),
                        ..Default::default()
                    }],
                }));
            view.sync_connections(cx);
            view.navigate(crate::ui::Page::Connections, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.clone();
        table.update(cx, |table, cx| table.scroll_to_col(8, cx));
    });
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds("close-connection-0")
        .expect("close button must be visible");
    assert!(
        bounds.right() <= gpui_kit::px(936.),
        "last-column action must be reachable at minimum width"
    );
    cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
    assert!(matches!(rx.try_recv().unwrap().request,
        crate::ui::UiRequest::Runtime(RuntimeCommand::CloseConnection { id }) if id == "close-now"));
}

#[gpui_kit::test]
fn first_profile_activation_keeps_follow_up_reads_and_subscription(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.dispatch(
                crate::ui::UiAction::SelectProfile(
                    crate::domain::ProfileId::parse("first").unwrap(),
                ),
                cx,
            );
        })
    });
    let requests: Vec<_> = rx.try_iter().collect();
    assert!(requests.iter().any(|r| matches!(
        r.request,
        crate::ui::UiRequest::Runtime(crate::domain::RuntimeCommand::StartRealtime { .. })
    )));
    assert!(requests.iter().any(|r| matches!(
        r.request,
        crate::ui::UiRequest::Runtime(crate::domain::RuntimeCommand::GetMode)
    )));
    assert!(requests.iter().all(|r| r.operation_len == requests.len()));
}

#[gpui_kit::test]
fn populated_proxy_and_rule_lists_scroll_inside_viewport(cx: &mut TestAppContext) {
    use crate::{
        domain::{ProviderKind, ProviderSummary, ProxyGroup, RuleEntry},
        ui::Page,
    };
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|_, cx| {
        view.update(cx, |view, _| {
            view.state.proxies = std::sync::Arc::new(crate::domain::ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "GLOBAL".into(),
                    kind: "Selector".into(),
                    selected: None,
                    members: (0..500).map(|i| format!("Node {i}")).collect(),
                }],
                ..Default::default()
            });
            view.state.mode = Some(crate::domain::RunMode::Global);
            view.state.rules = (0..500)
                .map(|i| RuleEntry {
                    kind: "DOMAIN".into(),
                    payload: format!("{i}.example.test"),
                    proxy: "DIRECT".into(),
                    size: 0,
                })
                .collect::<Vec<_>>()
                .into();
            view.state.providers = (0..20)
                .map(|i| ProviderSummary {
                    name: format!("Provider {i}"),
                    kind: ProviderKind::Rule,
                    vehicle: "HTTP".into(),
                    updated_at: String::new(),
                    item_count: 500,
                })
                .collect();
        })
    });
    for (page, id) in [(Page::Proxies, "proxy-list"), (Page::Rules, "rule-list")] {
        cx.update(|_, cx| view.update(cx, |view, cx| view.navigate(page, cx)));
        cx.run_until_parked();
        let bounds = cx.debug_bounds(id).expect("list must have bounds");
        if page == Page::Rules {
            let header = cx.debug_bounds("page-header").unwrap();
            let refresh = cx.debug_bounds("refresh-rules").unwrap();
            assert!(refresh.right() <= header.right());
            assert!(refresh.bottom() <= header.bottom());
        }
        assert!(
            bounds.size.height > gpui_kit::px(100.) && bounds.size.height < gpui_kit::px(550.),
            "{id}: {bounds:?}"
        );
        cx.simulate_event(gpui_kit::ScrollEvent {
            position: bounds.center(),
            delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                gpui_kit::px(0.),
                gpui_kit::px(-350.),
            )),
            modifiers: Default::default(),
            touch_phase: gpui_kit::TouchPhase::Moved,
            source: gpui_kit::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let view = view.read(cx);
            let scroll = if page == Page::Proxies {
                &view.proxy_page.read(cx).scroll
            } else {
                &view.rule_scroll
            };
            if page == Page::Rules {
                assert_eq!(scroll.bounds().right(), bounds.right());
            }
            assert!(
                scroll.offset().y < gpui_kit::px(-100.),
                "{id} must move on wheel input: {:?}",
                scroll.offset()
            );
        });
    }
}

#[gpui_kit::test]
fn proxy_mode_buttons_dispatch_all_three_modes(cx: &mut TestAppContext) {
    use crate::{
        domain::{RunMode, RuntimeCommand},
        ui::{Page, UiRequest},
    };
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    for mode in [RunMode::Global, RunMode::Direct, RunMode::Rule] {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                // Fake a settled daemon snapshot for each independent click.
                view.state = crate::ui::UiState::default();
                view.state.page = Page::Proxies;
                view.state.mode = Some(if mode == RunMode::Rule {
                    RunMode::Global
                } else {
                    RunMode::Rule
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        let bounds = cx
            .debug_bounds(match mode {
                RunMode::Rule => "mode-Rule",
                RunMode::Global => "mode-Global",
                RunMode::Direct => "mode-Direct",
            })
            .expect("mode control visible even with no groups");
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        assert!(rx.try_iter().any(|request| matches!(request.request, UiRequest::Runtime(RuntimeCommand::SetMode { mode: value }) if value == mode)));
    }
}

#[gpui_kit::test]
fn sidebar_navigation_and_collapsed_alignment(cx: &mut TestAppContext) {
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.run_until_parked();
    let profiles = cx.debug_bounds("nav-Profiles").unwrap();
    cx.simulate_click(profiles.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).state.page, crate::ui::Page::Profiles));
    let toggle = cx.debug_bounds("sidebar-toggle").unwrap();
    cx.simulate_click(toggle.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    for _ in 0..90 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let toggle = cx.debug_bounds("sidebar-toggle").unwrap();
    let profiles = cx.debug_bounds("nav-Profiles").unwrap();
    let home = cx.debug_bounds("nav-Home").unwrap();
    assert!(cx.debug_bounds("theme-toggle").is_none());
    let traffic = cx
        .debug_bounds("sidebar-traffic")
        .expect("non-Home sidebar must render live traffic strip");
    assert!(
        (toggle.center().x - profiles.center().x).abs() < gpui_kit::px(1.),
        "toggle {toggle:?}, menu {profiles:?}"
    );
    assert!(
        (traffic.center().x - profiles.center().x).abs() < gpui_kit::px(1.),
        "traffic {traffic:?}, menu {profiles:?}"
    );
    assert_eq!(home.origin.x, profiles.origin.x);
    assert_eq!(home.size, profiles.size);
    cx.simulate_click(home.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).state.page, crate::ui::Page::Home));
    assert!(
        cx.debug_bounds("sidebar-traffic").is_none(),
        "sidebar traffic strip must hide on Home page"
    );
}

#[gpui_kit::test]
fn sidebar_animation_reverses_without_jumping(cx: &mut TestAppContext) {
    use crate::appearance::metrics::{SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_EXPANDED_WIDTH};
    use gpui_kit::{Modifiers, px};
    use std::time::Duration;
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.run_until_parked();
    let width = cx.debug_bounds("verge-sidebar").unwrap().size.width;
    assert_eq!(width, px(SIDEBAR_EXPANDED_WIDTH));
    let toggle = cx.debug_bounds("sidebar-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("verge-sidebar").unwrap().size.width, width);
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    let intermediate = cx.debug_bounds("verge-sidebar").unwrap().size.width;
    assert!(intermediate > px(SIDEBAR_COLLAPSED_WIDTH) && intermediate < width);
    // Invoke the same handler while the hit target is moving. Synthetic pointer
    // down/up events can straddle different animation frames in the test runner.
    cx.update(|_, cx| view.update(cx, |view, cx| view.toggle_sidebar(cx)));
    cx.run_until_parked();
    let reversed = cx.debug_bounds("verge-sidebar").unwrap().size.width;
    assert!(
        reversed > px(SIDEBAR_COLLAPSED_WIDTH) && reversed < width,
        "reverse must preserve an intermediate width"
    );
    for _ in 0..90 {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    assert_eq!(cx.debug_bounds("verge-sidebar").unwrap().size.width, width);

    // Native GPUI motion preference resolves to the final layout immediately.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let toggle = cx.debug_bounds("sidebar-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("verge-sidebar").unwrap().size.width,
        px(SIDEBAR_COLLAPSED_WIDTH)
    );
}

#[gpui_kit::test]
fn sidebar_theme_toggle_and_traffic_light_safe_area_hold_in_both_states(cx: &mut TestAppContext) {
    use crate::appearance::metrics::{
        MACOS_TRAFFIC_LIGHT_SAFE_HEIGHT, SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_EXPANDED_WIDTH,
    };
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, RealtimeEvent, ThemePreference,
        TrafficEvent,
    };
    use gpui_kit::{px, size};

    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        view.update(cx, |v, cx| {
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    theme: ThemePreference::System,
                    ..Default::default()
                },
                data_directory: "/tmp/verge-chrome-test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            v.sync_theme(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    for (collapsed, expected_width) in [
        (false, SIDEBAR_EXPANDED_WIDTH),
        (true, SIDEBAR_COLLAPSED_WIDTH),
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                if v.sidebar_collapsed() != collapsed {
                    v.toggle_sidebar(cx);
                }
                v.navigate(crate::ui::Page::Home, cx);
            });
        });
        cx.run_until_parked();

        let sidebar = cx.debug_bounds("verge-sidebar").unwrap();
        let drag = cx.debug_bounds("sidebar-window-drag").unwrap();
        let toggle = cx.debug_bounds("sidebar-toggle").unwrap();
        let settings = cx.debug_bounds("nav-Settings").unwrap();
        let pane = cx.debug_bounds("content-pane").unwrap();

        assert_eq!(sidebar.size.width, px(expected_width));
        let expected_top = if cfg!(target_os = "windows") {
            px(crate::appearance::metrics::DESKTOP_TITLEBAR_HEIGHT)
        } else {
            px(8.)
        };
        assert_eq!(pane.top(), expected_top);
        assert!(
            pane.left() >= px(68.),
            "content-pane left {:?} must clear macOS traffic lights (~68px) when collapsed={collapsed}",
            pane.left()
        );
        if cfg!(target_os = "macos") {
            assert_eq!(drag.size.height, px(MACOS_TRAFFIC_LIGHT_SAFE_HEIGHT));
            assert!(
                toggle.top() >= drag.bottom(),
                "sidebar-toggle {toggle:?} must sit below macOS traffic-light safe area {drag:?}"
            );
        }
        assert!(
            cx.debug_bounds("theme-toggle").is_none(),
            "legacy theme-toggle must be removed from sidebar"
        );
        assert!(
            cx.debug_bounds("sidebar-traffic").is_none(),
            "sidebar-traffic must stay hidden on Home when collapsed={collapsed}"
        );

        // On non-Home pages, sidebar-traffic mounts cleanly below nav-Settings inside the sidebar.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.navigate(crate::ui::Page::Proxies, cx);
                v.state.core_status = crate::ui::CoreStatus::Running;
                v.telemetry.update(cx, |t, cx| {
                    t.apply(
                        &[RealtimeEvent::Traffic(TrafficEvent {
                            up: 512_000,
                            down: 2_400_000,
                        })],
                        cx,
                    );
                });
            });
        });
        cx.run_until_parked();
        let traffic = cx
            .debug_bounds("sidebar-traffic")
            .expect("sidebar-traffic must render on non-Home pages");
        assert!(
            traffic.top() > settings.bottom(),
            "sidebar-traffic {traffic:?} must sit below nav-Settings {settings:?}"
        );
        assert!(
            traffic.bottom() <= sidebar.bottom()
                && traffic.left() >= sidebar.left()
                && traffic.right() <= sidebar.right(),
            "sidebar-traffic {traffic:?} must stay inside sidebar {sidebar:?} when collapsed={collapsed}"
        );
    }
}

#[gpui_kit::test]
fn network_dialogs_render_and_save_only_after_backend_success(cx: &mut TestAppContext) {
    use crate::{
        domain::{AppCommand, AppCommandOutput, AppCommandResult, CoreNetworkSettings},
        ui::UiRequest,
    };
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1080.), gpui_kit::px(800.)));
    cx.run_until_parked();
    for dns in [false, true] {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.state.core_network_settings = Some(CoreNetworkSettings::default());
                view.open_core_network_dialog(dns, window, cx);
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        for _ in 0..25 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        if dns {
            let toggle = cx.debug_bounds("dialog-dns-enabled").unwrap();
            cx.simulate_click(toggle.center(), gpui_kit::Modifiers::default());
            cx.run_until_parked();
        }
        let bounds = cx
            .debug_bounds("network-dialog-save")
            .expect("network save button");
        cx.simulate_mouse_move(bounds.center(), None, gpui_kit::Modifiers::default());
        cx.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
        cx.run_until_parked();
        let envelope = rx.try_recv().expect("save sends a request");
        let UiRequest::Profile(command @ AppCommand::UpdateCoreNetworkSettings { .. }) =
            envelope.request.clone()
        else {
            panic!("wrong save command");
        };
        if let AppCommand::UpdateCoreNetworkSettings { settings } = &command {
            assert_eq!(
                settings.dns_override, dns,
                "dialog toggles update retained draft"
            );
        }
        assert!(
            cx.update(|window, cx| window.has_active_dialog(cx)),
            "keep draft until backend confirms"
        );
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let response = crate::ui::UiResponseEnvelope::for_request(
                    &envelope,
                    crate::ui::UiResponse::Profile {
                        request: command.clone(),
                        result: Ok(AppCommandResult {
                            output: AppCommandOutput::CoreNetworkSettings(
                                CoreNetworkSettings::default(),
                            ),
                            summary: "saved".into(),
                        }),
                    },
                );
                view.settings_dialog_response(&response, window, cx);
                view.state.apply_response_envelope(response);
                view.sync_form_inputs(window, cx);
            })
        });
        cx.run_until_parked();
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        while rx.try_recv().is_ok() {}
    }
}
#[test]
fn delay_timeouts_stay_on_the_node_but_core_failures_still_notify() {
    use crate::domain::{AppError, ErrorCode, RuntimeCommand};
    use crate::ui::UiResponse;
    for code in [
        ErrorCode::RequestTimeout,
        ErrorCode::ProxyDelayFailed,
        ErrorCode::CoreUnavailable,
    ] {
        let response = UiResponse::Runtime {
            request: RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "Node".into(),
                url: "https://example.invalid".into(),
                timeout_ms: 5000,
            },
            result: Err(AppError::new(code, "test failed")),
        };
        assert_eq!(
            super::toast_for(crate::i18n::Lang::En, &response).is_some(),
            code == ErrorCode::CoreUnavailable
        );
    }
}

#[test]
fn unknown_error_has_no_misleading_recovery_hint() {
    let error: crate::domain::AppError =
        serde_json::from_str(r#"{"code":"future_busy","message":"Try again later"}"#).unwrap();
    assert_eq!(super::recovery_hint(Lang::ZhCn, &error), None);
    assert_eq!(error.message, "Try again later");
}

#[gpui_kit::test]
fn cmd_w_closes_main_window_with_focused_input(cx: &mut TestAppContext) {
    let (_, view_holder, visual) = setup(cx);
    let view = view_holder.borrow().clone().unwrap();
    visual.update(|window, cx| {
        super::bind_window_actions(cx);
        view.update(cx, |view, cx| view.open_import_dialog(window, cx));
    });
    visual.run_until_parked();
    let close_key = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    visual.simulate_keystrokes(close_key);
    assert!(
        cx.windows().is_empty(),
        "Cmd+W closes the window even with a dialog/input focused"
    );
}

#[gpui_kit::test]
fn cmd_w_closes_window_from_main_view(cx: &mut TestAppContext) {
    let (_, _, visual) = setup(cx);
    visual.update(|_, cx| super::bind_window_actions(cx));
    visual.run_until_parked();
    let close_key = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    visual.simulate_keystrokes(close_key);
    assert!(cx.windows().is_empty());
}

#[gpui_kit::test]
fn system_proxy_dialog_keeps_draft_until_success_and_fits_small_window(cx: &mut TestAppContext) {
    use crate::{domain::*, ui::UiRequest};
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings::default(),
                data_directory: "/tmp/test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            view.open_system_proxy_dialog(window, cx);
        })
    });
    cx.run_until_parked();
    for _ in 0..25 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let bounds = cx.debug_bounds("system-proxy-dialog-scroll").unwrap();
    let before = cx.debug_bounds("proxy-bypass-editor").unwrap();
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: bounds.center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
            gpui_kit::px(0.),
            gpui_kit::px(-500.),
        )),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: gpui_kit::ScrollSource::Pointer,
    });
    cx.run_until_parked();
    let after = cx.debug_bounds("proxy-bypass-editor").unwrap();
    assert!(
        after.top() < before.top(),
        "bounds={bounds:?}, before={before:?}, after={after:?}"
    );
    assert!(
        after.bottom() <= bounds.bottom(),
        "custom bypass editor must be reachable"
    );
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: bounds.center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(500.))),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: gpui_kit::ScrollSource::Pointer,
    });
    cx.run_until_parked();
    let toggle = cx.debug_bounds("proxy-pac-mode").unwrap();
    cx.simulate_click(toggle.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let save = cx.debug_bounds("proxy-dialog-save").unwrap();
    assert!(save.bottom() <= gpui_kit::px(640.));
    cx.simulate_click(save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let envelope = rx.try_recv().unwrap();
    let UiRequest::Profile(AppCommand::UpdateSystemProxySettings { settings }) =
        envelope.request.clone()
    else {
        panic!("wrong request")
    };
    assert!(settings.pac_mode);
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(
                !view
                    .state
                    .application_settings
                    .as_ref()
                    .unwrap()
                    .settings
                    .system_proxy
                    .pac_mode
            );
            view.state
                .application_settings
                .as_mut()
                .unwrap()
                .settings
                .system_proxy = settings;
            let response = crate::ui::UiResponseEnvelope::for_request(
                &envelope,
                crate::ui::UiResponse::Profile {
                    request: match envelope.request.clone() {
                        UiRequest::Profile(command) => command,
                        _ => unreachable!(),
                    },
                    result: Ok(AppCommandResult {
                        output: AppCommandOutput::None,
                        summary: "saved".into(),
                    }),
                },
            );
            view.settings_dialog_response(&response, window, cx);
            view.sync_form_inputs(window, cx);
        })
    });
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn daemon_recovery_preserves_drafts_and_never_replays_writes(cx: &mut TestAppContext) {
    use crate::{
        domain::RunMode,
        ui::{Page, UiAction},
    };
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.yaml_editor.update(cx, |input, cx| {
                input.set_value("draft: retained", window, cx)
            });
            view.dispatch(UiAction::SetMode(RunMode::Global), cx);
            let original = rx.try_recv().unwrap();
            assert!(!view.state.pending.is_empty());
            view.daemon_disconnected(window, cx);
            assert!(view.state.pending.is_empty());
            view.dispatch(UiAction::SetMode(RunMode::Direct), cx);
            view.navigate(Page::Profiles, cx);
            assert_eq!(view.state.page, Page::Profiles);
            assert!(rx.try_recv().is_err());
            assert_eq!(
                view.yaml_editor.read(cx).value().as_str(),
                "draft: retained"
            );
            let (new_tx, new_rx) = mpsc::sync_channel(32);
            view.requests = new_tx;
            view.state.connection_notice = None;
            view.dispatch(UiAction::RefreshProfiles, cx);
            let recovered: Vec<_> = new_rx.try_iter().collect();
            assert_eq!(recovered.len(), 2);
            assert!(recovered.iter().all(|env| {
                env.request_id > original.request_id
                    && env.request.risk() == crate::domain::CommandRisk::ReadOnly
            }));
            assert!(matches!(
                recovered[0].request,
                crate::ui::UiRequest::Profile(crate::domain::AppCommand::ListProfiles)
            ));
            assert!(matches!(
                recovered[1].request,
                crate::ui::UiRequest::Profile(crate::domain::AppCommand::GetMergeConfig)
            ));
        })
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn welcome_and_repeated_navigation_share_pending_home_queries(cx: &mut TestAppContext) {
    use crate::{
        domain::{ProfileId, RuntimeCommand},
        ui::{Page, UiAction, UiRequest},
    };
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.selected_profile = Some(ProfileId::parse("test").unwrap());
            view.refresh_after_connect(cx);
            let initial: Vec<_> = rx.try_iter().collect();
            let queries = initial
                .iter()
                .filter(|e| {
                    matches!(
                        &e.request,
                        UiRequest::Runtime(
                            RuntimeCommand::GetMode
                                | RuntimeCommand::GetNetworkSettings
                                | RuntimeCommand::ListProxyGroups
                                | RuntimeCommand::ListRules
                                | RuntimeCommand::ListProviders
                        )
                    )
                })
                .count();
            assert_eq!(
                queries, 5,
                "welcome should request each Mihomo snapshot once"
            );
            for (i, request) in initial.iter().enumerate() {
                assert!(
                    !initial[..i]
                        .iter()
                        .any(|other| other.request == request.request)
                );
            }
            for _ in 0..10 {
                for page in [
                    Page::Home,
                    Page::Proxies,
                    Page::Rules,
                    Page::Settings,
                    Page::Profiles,
                    Page::Logs,
                ] {
                    view.navigate(page, cx);
                    view.refresh_current_page(cx);
                }
            }
            assert!(rx.try_recv().is_err(), "pending snapshots should be reused");
            assert!(view.state.last_error.is_none());
            let mode = initial
                .iter()
                .find(|e| e.request == UiRequest::Runtime(RuntimeCommand::GetMode))
                .unwrap();
            view.state
                .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                    mode,
                    crate::ui::UiResponse::Runtime {
                        request: RuntimeCommand::GetMode,
                        result: Err(crate::domain::AppError::new(
                            crate::domain::ErrorCode::RequestTimeout,
                            "test timeout",
                        )),
                    },
                ));
            view.dispatch(UiAction::RefreshProxies, cx);
            let retry = rx.try_recv().unwrap();
            assert_eq!(retry.request, mode.request);
            assert!(retry.request_id > mode.request_id);
            assert!(rx.try_recv().is_err());

            // A mutation invalidates sharing with earlier reads; its follow-up
            // refresh must observe the updated state, not reuse the old request.
            view.dispatch(UiAction::SetMode(crate::domain::RunMode::Global), cx);
            assert!(matches!(
                rx.try_recv().unwrap().request,
                UiRequest::Runtime(RuntimeCommand::SetMode { .. })
            ));
            view.dispatch(UiAction::RefreshProxies, cx);
            let after_write: Vec<_> = rx.try_iter().collect();
            assert_eq!(after_write.len(), 2);
            assert!(after_write.iter().all(|e| e.request_id > retry.request_id));

            // A new daemon session must receive fresh reads and subscriptions.
            view.state.disconnect("reconnecting".into());
            view.dispatch(UiAction::SetMode(crate::domain::RunMode::Rule), cx);
            assert!(view.state.last_error.is_some());
            assert!(rx.try_recv().is_err(), "offline actions must stay local");
            // Welcome clears the notice, then runs this refresh chain. Starting
            // the accepted reads already clears the offline-action Alert.
            view.state.connection_notice.take();
            view.refresh_after_connect(cx);
            assert!(view.state.last_error.is_none());
            assert_eq!(rx.try_iter().count(), initial.len());
        })
    });
}

#[gpui_kit::test]
fn daemon_requests_are_bounded_while_responses_are_stalled(cx: &mut TestAppContext) {
    use crate::ui::UiAction;
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for _ in 0..100 {
                view.dispatch(UiAction::SetMode(crate::domain::RunMode::Rule), cx);
            }
            assert_eq!(rx.try_iter().count(), 32);
            assert_eq!(view.state.pending_request_count(), 32);
        })
    });
}

#[gpui_kit::test]
fn connection_details_and_close_all_use_real_overlays(cx: &mut TestAppContext) {
    use crate::domain::{Connection, RuntimeCommand};
    use crate::ui::{UiAction, UiRequest};
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_connection_details(
                Connection {
                    host: "test.example".into(),
                    ..Default::default()
                },
                window,
                cx,
            );
            assert!(window.has_active_sheet(cx));
            view.confirm_close_all_connections(window, cx);
            assert!(window.has_active_dialog(cx));
            assert!(rx.try_recv().is_err());
            view.dispatch(UiAction::CloseAllConnections, cx);
            assert!(
                rx.try_recv().is_err(),
                "unsupported daemon must not receive new command"
            );
            view.state
                .daemon_capabilities
                .push(crate::ipc::protocol::CLOSE_ALL_CONNECTIONS.into());
            view.dispatch_confirmed(UiAction::CloseAllConnections, cx);
            assert!(matches!(
                rx.try_recv().unwrap().request,
                UiRequest::Runtime(RuntimeCommand::CloseAllConnections)
            ));
        })
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn merge_preview_keeps_editor_draft_and_opens_a_result_dialog(cx: &mut TestAppContext) {
    use crate::domain::ProfileId;
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.merge_editor
                .update(cx, |editor, cx| editor.set_value("rules: []", window, cx));
            let id = ProfileId::parse("draft").unwrap();
            view.sheet_state.update(cx, |state, _| {
                state.request_id = Some(42);
                state.pending_merged = Some(id.clone());
                state.merge_preview_dialog = true;
            });
            view.profile_sheet_response(
                &crate::ui::UiResponseEnvelope {
                    request_id: Some(42),
                    operation_id: Some(42),
                    response: crate::ui::UiResponse::Profile {
                        request: crate::domain::AppCommand::PreviewMergeConfig {
                            id: id.clone(),
                            yaml: "rules: []".into(),
                        },
                        result: Ok(crate::domain::AppCommandResult {
                            output: crate::domain::AppCommandOutput::MergedProfileYaml {
                                id,
                                yaml: "mode: global".into(),
                            },
                            summary: String::new(),
                        }),
                    },
                },
                window,
                cx,
            );
            assert!(window.has_active_dialog(cx));
            assert_eq!(view.merge_editor.read(cx).value().as_str(), "rules: []");
            assert_eq!(view.merged_editor.read(cx).value().as_str(), "mode: global");
        })
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn page_headers_stay_visible_and_scroll_offsets_are_isolated(cx: &mut TestAppContext) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, Profile, ProfileId, ProfileSource,
        UpdatePolicy,
    };
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px, size};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings::default(),
                data_directory: "/tmp/verge-test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            view.state.profiles = (0..12)
                .map(|i| {
                    Profile::new(
                        ProfileId::parse(format!("p-{i}")).unwrap(),
                        format!("Profile {i}"),
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        0,
                        None,
                    )
                    .unwrap()
                })
                .collect();
            view.state.page = crate::ui::Page::Profiles;
            view.sync_form_inputs(window, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let mut last_header = None;
    for page in [crate::ui::Page::Profiles, crate::ui::Page::Settings] {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.state.page = page;
                cx.notify();
            })
        });
        cx.run_until_parked();
        let header = cx.debug_bounds("page-header").unwrap();
        cx.simulate_event(ScrollEvent {
            position: point(px(800.), px(480.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-600.))),
            modifiers: Default::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("page-header").unwrap(), header);
        last_header = Some(header);
    }
    let settings_header = last_header.unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.settings_category = crate::pages::settings::SettingsCategory::About;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let core = cx
        .debug_bounds("settings-category-settings.group.about")
        .unwrap();
    assert!(core.top() >= settings_header.bottom());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = crate::ui::Page::Home;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let home_header = cx.debug_bounds("page-header").unwrap();
    assert!(cx.debug_bounds("home-profile-name").unwrap().top() >= home_header.bottom());
}

#[gpui_kit::test]
fn log_limit_draft_does_not_write_until_committed(cx: &mut TestAppContext) {
    use crate::{
        domain::{ApplicationSettings, ApplicationSettingsSnapshot},
        ui::UiRequest,
    };
    use gpui_kit::component::input::InputEvent;
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings::default(),
                data_directory: String::new(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            view.log_limit.update(cx, |input, cx| {
                input.set_value("1", window, cx);
                cx.emit(InputEvent::Change);
            });
        })
    });
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    cx.update(|_, cx| {
        view.read(cx)
            .log_limit
            .clone()
            .update(cx, |_, cx| cx.emit(InputEvent::Blur))
    });
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "invalid limit must not reach the daemon"
    );
    cx.update(|window, cx| {
        view.read(cx).log_limit.clone().update(cx, |input, cx| {
            input.set_value("1500", window, cx);
            cx.emit(InputEvent::Blur);
        })
    });
    cx.run_until_parked();
    assert!(
        matches!(rx.try_recv().unwrap().request, UiRequest::Profile(crate::domain::AppCommand::UpdateApplicationSettings { settings }) if settings.log_limit == 1500)
    );
}

#[gpui_kit::test]
fn late_settings_response_cannot_close_another_dialog(cx: &mut TestAppContext) {
    use crate::{
        domain::{AppCommand, AppCommandOutput, AppCommandResult, CoreNetworkSettings},
        ui::{UiAction, UiResponse, UiResponseEnvelope},
    };
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let focus = window.focused(cx).unwrap();
            let id = view
                .dispatch_sheet_request(
                    UiAction::UpdateCoreNetworkSettings(CoreNetworkSettings::default()),
                    cx,
                )
                .unwrap();
            view.network_form.pending_dialog = Some((id, focus));
        })
    });
    let request = rx.try_recv().unwrap();
    cx.update(|window, cx| {
        window.open_dialog(cx, |dialog, _, _| dialog.title("Unrelated confirmation"))
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let response = UiResponseEnvelope::for_request(
                &request,
                UiResponse::Profile {
                    request: AppCommand::UpdateCoreNetworkSettings {
                        settings: CoreNetworkSettings::default(),
                    },
                    result: Ok(AppCommandResult {
                        output: AppCommandOutput::None,
                        summary: String::new(),
                    }),
                },
            );
            view.settings_dialog_response(&response, window, cx);
        })
    });
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn navigation_shortcuts_follow_sidebar_including_ai(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys(crate::view::navigation::key_bindings("cmd"));
    });
    let (tx, _rx) = mpsc::sync_channel(64);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    assert_eq!(crate::view::navigation::ENTRIES.len(), 9);
    assert_eq!(crate::view::navigation::ENTRIES[5].0, crate::ui::Page::Test);
    assert_eq!(crate::view::navigation::ENTRIES[6].0, crate::ui::Page::Mitm);
    for (index, (page, _, _)) in crate::view::navigation::ENTRIES.iter().enumerate() {
        cx.simulate_keystrokes(&format!("cmd-{}", index + 1));
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| view.read(cx).state.page), *page);
    }
    let test_nav = cx
        .debug_bounds("nav-Test")
        .expect("sidebar must render nav-Test entry");
    cx.simulate_click(test_nav.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.page),
        crate::ui::Page::Test
    );
}

#[gpui_kit::test]
fn settings_menu_and_standard_shortcut_preserve_modal_context(cx: &mut TestAppContext) {
    use crate::{i18n::tr, ui::Page, view::GoToSettings};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.update(|_, cx| {
        let bindings = crate::view::navigation::key_bindings("cmd");
        // The macOS menu adapter displays the earliest binding for this action.
        let settings = bindings
            .iter()
            .find(|binding| binding.action().as_any().is::<GoToSettings>())
            .unwrap();
        assert_eq!(
            settings.keystrokes()[0].unparse(gpui_kit::OperatingSystem::Mac),
            "cmd-,"
        );
        cx.bind_keys(bindings);
        crate::gui::set_app_menus(Lang::En, cx);
        let menus = cx.get_menus().unwrap();
        assert!(menus[0].items.iter().any(|item| matches!(item,
            gpui_kit::OwnedMenuItem::Action { name, action, .. }
                if name == tr(Lang::En, "menu.settings") && action.as_any().is::<GoToSettings>())));
    });
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.state.page, Page::Settings);
            v.state.page = Page::Home;
            v.filters
                .rule_search
                .update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
        })
    });
    // A real page input remains in the key dispatch tree.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Rules;
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.filters
                .rule_search
                .update(cx, |input, cx| input.focus(window, cx));
        })
    });
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).state.page), Page::Settings);
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.open_import_dialog(window, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).state.page), Page::Home);
    cx.update(|window, cx| window.dispatch_action(Box::new(GoToSettings), cx));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).state.page), Page::Home);
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[cfg(windows)]
#[gpui_kit::test]
fn silent_login_switch_requires_login_and_dispatches_tray_mode(cx: &mut TestAppContext) {
    use crate::{
        domain::{AppCommand, ApplicationSettings, ApplicationSettingsSnapshot},
        pages::settings::SettingsCategory,
        ui::{Page, UiRequest},
    };
    use gpui_kit::{Modifiers, px, size};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    for launch_at_login in [false, true] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Settings;
                v.settings_category = SettingsCategory::General;
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings {
                        launch_at_login,
                        ..Default::default()
                    },
                    data_directory: "/tmp/verge-test".into(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        let toggle = cx.update(|window, _| {
            let id = gpui_kit::ElementId::from("switch-launch-in-tray");
            gpui_kit::base::test_support::snapshots(window)
                .into_iter()
                .find(|element| element.visible() && element.path().contains(&id))
                .map(|element| element.bounds())
        });
        assert_eq!(toggle.is_some(), launch_at_login);
        if let Some(bounds) = toggle {
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.run_until_parked();
            if crate::identity::AppChannel::current().is_dev() {
                assert!(rx.try_recv().is_err());
            } else {
                assert!(matches!(
                    rx.try_recv().unwrap().request,
                    UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings })
                        if settings.launch_at_login && settings.launch_in_tray
                ));
            }
        }
    }
}

#[gpui_kit::test]
fn home_and_settings_switches_have_localized_names(cx: &mut TestAppContext) {
    use crate::{domain::*, ui::Page};
    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(1600.)));
    for language in ["en", "zh-CN"] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings {
                        language: language.into(),
                        ..Default::default()
                    },
                    data_directory: "/tmp/hig-tests".into(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                v.state.runtime_settings = Some(RuntimeSettings {
                    system_proxy_services: vec!["Wi-Fi".into()],
                    system_proxy_endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                    system_proxy_socks_endpoint: None,
                    system_proxy_unified: true,
                });
                v.state.core_network_settings = Some(CoreNetworkSettings::default());
                v.state.network_settings = Some(NetworkSettings {
                    tun_enabled: false,
                    dns_enabled: true,
                    ipv6_enabled: true,
                });
                cx.notify();
            })
        });
        for page in [Page::Home, Page::Settings] {
            for category in [
                crate::pages::settings::SettingsCategory::General,
                crate::pages::settings::SettingsCategory::Network,
            ] {
                cx.update(|_, cx| {
                    view.update(cx, |v, cx| {
                        v.state.page = page;
                        v.settings_category = category;
                        cx.notify();
                    })
                });
                cx.run_until_parked();
                cx.update(|window, _| {
                    let switches: Vec<_> = gpui_kit::base::test_support::snapshots(window)
                        .into_iter()
                        .filter(|s| s.visible() && s.role() == Some(gpui_kit::Role::Switch))
                        .collect();
                    assert!(!switches.is_empty());
                    for switch in switches {
                        assert!(
                            switch.label().is_some_and(|label| !label.is_empty()),
                            "{switch:?}"
                        );
                    }
                });
            }
        }
        for dialog in [0, 1, 2] {
            cx.update(|window, cx| {
                view.update(cx, |v, cx| match dialog {
                    0 => v.open_core_network_dialog(true, window, cx),
                    1 => v.open_core_network_dialog(false, window, cx),
                    _ => v.open_system_proxy_dialog(window, cx),
                })
            });
            cx.run_until_parked();
            cx.update(|window, cx| {
                let switches: Vec<_> = gpui_kit::base::test_support::snapshots(window)
                    .into_iter()
                    .filter(|s| s.visible() && s.role() == Some(gpui_kit::Role::Switch))
                    .collect();
                assert!(!switches.is_empty());
                for switch in switches {
                    assert!(
                        switch.label().is_some_and(|label| !label.is_empty()),
                        "{switch:?}"
                    );
                }
                window.close_dialog(cx);
            });
        }
    }
}

#[gpui_kit::test]
fn cancelling_network_save_clears_its_request_marker(cx: &mut TestAppContext) {
    use crate::domain::CoreNetworkSettings;
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.core_network_settings = Some(CoreNetworkSettings::default());
            view.open_core_network_dialog(true, window, cx);
        })
    });
    cx.run_until_parked();
    for _ in 0..25 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let save = cx.debug_bounds("network-dialog-save").unwrap();
    cx.simulate_click(save.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).network_form.pending_dialog.is_some()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).network_form.pending_dialog.is_none()));
}

#[gpui_kit::test]
fn dns_dialog_effective_tab_renders_provenance_yaml_and_live_domain_lookup(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        AppCommand, AppCommandOutput, AppCommandResult, CoreNetworkSettings, DnsPolicyEntry,
        DnsSourceLayer, DnsSourcedEntry, EffectiveDnsSnapshot, FakeIpFilterMode, ProfileId,
    };
    use crate::ui::{UiRequest, UiResponse};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state
                .daemon_capabilities
                .push(crate::ipc::protocol::DNS_INSPECT_V1.into());
            view.state.core_network_settings = Some(CoreNetworkSettings::default());
            view.open_core_network_dialog(true, window, cx);
        })
    });
    cx.run_until_parked();

    assert!(
        rx.try_iter()
            .any(|env| env.request == UiRequest::Profile(AppCommand::InspectEffectiveDns))
    );

    let snapshot = EffectiveDnsSnapshot {
        profile_id: Some(ProfileId::parse("daily").unwrap()),
        profile_name: Some("Daily".into()),
        dns_override_active: true,
        dns_enabled: true,
        dns_enabled_source: DnsSourceLayer::GlobalDnsOverride,
        effective_source: DnsSourceLayer::GlobalDnsOverride,
        enhanced_mode: Some("fake-ip".into()),
        enhanced_mode_source: DnsSourceLayer::GlobalDnsOverride,
        fake_ip_range: Some("198.18.0.1/16".into()),
        fake_ip_range_source: DnsSourceLayer::GlobalDnsOverride,
        fake_ip_filter_mode: FakeIpFilterMode::Blacklist,
        fake_ip_filter_mode_source: DnsSourceLayer::Default,
        nameserver: vec![DnsSourcedEntry {
            value: "https://dns.cloudflare.com/dns-query".into(),
            source: DnsSourceLayer::GlobalDnsOverride,
        }],
        nameserver_policy: vec![DnsPolicyEntry {
            pattern: "+.ts.net".into(),
            servers: vec!["tailscale://Verge-Tailscale".into()],
            source: DnsSourceLayer::TailscaleMagicDns,
        }],
        fake_ip_filter: vec![DnsSourcedEntry {
            value: "*.lan".into(),
            source: DnsSourceLayer::GlobalDnsOverride,
        }],
        effective_yaml: "enable: true\nenhanced-mode: fake-ip\n".into(),
        credentials_redacted: false,
        ..Default::default()
    };
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.apply_response(UiResponse::Profile {
                request: AppCommand::InspectEffectiveDns,
                result: Ok(AppCommandResult {
                    output: AppCommandOutput::EffectiveDns(Box::new(snapshot)),
                    summary: "Effective DNS configuration inspected".into(),
                }),
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    for _ in 0..10 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }

    assert!(cx.debug_bounds("dialog-dns-enabled").is_some());
    let effective_tab = cx.debug_bounds("dns-tab-effective").unwrap();
    cx.simulate_click(effective_tab.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dns-effective-view").is_some());
    assert!(cx.debug_bounds("dns-domain-lookup").is_some());
    assert!(cx.debug_bounds("dns-domain-lookup-result").is_none());

    let toggle_yaml = cx.debug_bounds("dns-effective-toggle-yaml").unwrap();
    cx.simulate_click(toggle_yaml.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dns-effective-yaml-block").is_some());

    let lookup = cx.debug_bounds("dns-domain-lookup").unwrap();
    cx.simulate_click(lookup.center(), gpui_kit::Modifiers::default());
    cx.simulate_keystrokes("w w w . g s t a t i c . c o m");
    cx.run_until_parked();
    assert!(cx.debug_bounds("dns-domain-lookup-result").is_some());

    let override_tab = cx.debug_bounds("dns-tab-override").unwrap();
    cx.simulate_click(override_tab.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("dialog-dns-enabled").is_some());
}

#[gpui_kit::test]
fn settings_automation_tab_toggles_failover_and_opens_scene_dialog(cx: &mut TestAppContext) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot};
    use crate::ui::UiRequest;
    use gpui_kit::{px, size};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.page = crate::ui::Page::Settings;
            v.settings_category = crate::pages::settings::SettingsCategory::Automation;
            v.state.daemon_capabilities = vec![
                crate::optimization::CAPABILITY.into(),
                crate::ipc::protocol::AUTOMATION_V1.into(),
            ];
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings::default(),
                data_directory: "/tmp/verge-auto-test".into(),
                app_version: None,
                network_scene_status: crate::domain::NetworkSceneStatus {
                    context: crate::domain::NetworkContext {
                        primary_service: Some("Wi-Fi".into()),
                        primary_interface: Some("en0".into()),
                        wifi_ssid: Some("Office-5G".into()),
                    },
                    ..Default::default()
                },
            });
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let _view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1080.), px(760.)));
    cx.run_until_parked();

    let toggle = cx
        .debug_bounds("smart-failover-toggle")
        .expect("Smart Failover toggle must render on Automation tab");
    cx.simulate_click(toggle.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let req = rx.try_recv().expect("ConfigureFailover dispatched").request;
    assert!(matches!(
        req,
        UiRequest::Optimization(crate::optimization::Command::ConfigureFailover { policy })
            if policy.enabled
    ));

    let add_scene = cx
        .debug_bounds("settings-add-scene")
        .expect("Add Scene button must render on Automation tab");
    cx.simulate_click(add_scene.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("scene-dialog-save").is_some(),
        "Add Network Scene dialog must open"
    );
}

#[gpui_kit::test]
fn rules_r2_switcher_and_r3_spectrum_filter_toggle(cx: &mut TestAppContext) {
    use crate::domain::{ProviderKind, ProviderSummary, RuleEntry, TAILSCALE_PROXY};
    use crate::ui::Page;
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.page = Page::Rules;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.rules = vec![
                RuleEntry {
                    kind: "DOMAIN-SUFFIX".into(),
                    payload: "github.com".into(),
                    proxy: "ProxyGroup".into(),
                    size: 0,
                },
                RuleEntry {
                    kind: "DOMAIN".into(),
                    payload: "cn.example.com".into(),
                    proxy: "DIRECT".into(),
                    size: 0,
                },
                RuleEntry {
                    kind: "DOMAIN-KEYWORD".into(),
                    payload: "ads".into(),
                    proxy: "REJECT".into(),
                    size: 0,
                },
                RuleEntry {
                    kind: "IP-CIDR".into(),
                    payload: "100.64.0.0/10".into(),
                    proxy: TAILSCALE_PROXY.into(),
                    size: 0,
                },
                RuleEntry {
                    kind: "MATCH".into(),
                    payload: String::new(),
                    proxy: "PASS".into(),
                    size: 0,
                },
            ]
            .into();
            v.state.providers = vec![
                ProviderSummary {
                    name: "Apple-CN".into(),
                    kind: ProviderKind::Rule,
                    vehicle: "HTTP".into(),
                    updated_at: "2026-12-23T08:00:00Z".into(),
                    item_count: 120,
                },
                ProviderSummary {
                    name: "JP-Nodes".into(),
                    kind: ProviderKind::Proxy,
                    vehicle: "File".into(),
                    updated_at: "2026-12-23T08:05:00Z".into(),
                    item_count: 24,
                },
            ];
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.run_until_parked();

    assert!(cx.debug_bounds("rules-topbar").is_some());
    assert!(cx.debug_bounds("rules-tab-band").is_some());
    assert!(cx.debug_bounds("rules-spectrum-band").is_some());
    assert!(cx.debug_bounds("rules-spectrum-bar").is_some());
    let row = cx.debug_bounds("rule-row-0").unwrap();
    let viewport = cx.debug_bounds("rule-list").unwrap();
    assert_eq!(row.left(), viewport.left());
    assert_eq!(row.right(), viewport.right());
    assert!(cx.debug_bounds("rule-row-4").is_some());
    assert!(cx.debug_bounds("provider-row-0").is_none());

    // R3: Clicking Direct spectrum segment filters down to Direct rules only; clicking again clears.
    let direct_seg = cx
        .debug_bounds("rules-spectrum-segment-direct")
        .expect("direct spectrum segment must render");
    cx.simulate_click(direct_seg.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("rule-row-1").is_some());
    assert!(cx.debug_bounds("rule-row-0").is_none());
    assert!(cx.debug_bounds("rule-row-2").is_none());

    let direct_seg = cx
        .debug_bounds("rules-spectrum-segment-direct")
        .expect("direct spectrum segment remains clickable");
    cx.simulate_click(direct_seg.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("rule-row-0").is_some());
    assert!(cx.debug_bounds("rule-row-1").is_some());
    assert!(cx.debug_bounds("rule-row-2").is_some());

    // R3: Legend click filters by Reject, displays its count, and clicking again clears without a standalone Clear button.
    let reject_legend = cx
        .debug_bounds("rules-spectrum-legend-reject")
        .expect("reject legend item must render");
    cx.simulate_click(reject_legend.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("rule-row-2").is_some());
    assert!(cx.debug_bounds("rule-row-0").is_none());
    assert!(
        cx.debug_bounds("rules-spectrum-legend-count-reject")
            .is_some(),
        "highlighted reject legend item must display its count"
    );
    assert!(
        cx.debug_bounds("clear-rules-filter").is_none(),
        "rules filter bar must not render a standalone Clear button"
    );

    let reject_legend = cx
        .debug_bounds("rules-spectrum-legend-reject")
        .expect("reject legend item remains clickable to toggle off");
    cx.simulate_click(reject_legend.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("rules-spectrum-legend-count-reject")
            .is_none(),
        "clearing reject legend filter must hide its count again"
    );
    assert!(cx.debug_bounds("rule-row-0").is_some());
    assert!(cx.debug_bounds("rule-row-4").is_some());

    // R2: Switching to Providers tab shows providers + Update All and hides spectrum band.
    let providers_tab = cx
        .debug_bounds("rules-tab-providers")
        .expect("providers tab must render");
    cx.simulate_click(providers_tab.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("rules-spectrum-band").is_none());
    let providers_search = cx
        .debug_bounds("rules-search")
        .expect("Providers tab must retain search input");
    assert!(
        cx.debug_bounds("clear-rules-filter").is_none(),
        "Providers tab must not render a standalone Clear button"
    );
    assert!(
        (providers_search.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
            .abs()
            <= px(0.5),
        "Providers tab search input must match TOOLBAR_CONTROL_HEIGHT"
    );
    let row = cx.debug_bounds("provider-row-0").unwrap();
    let viewport = cx.debug_bounds("rule-list").unwrap();
    assert_eq!(row.left(), viewport.left());
    assert_eq!(row.right(), viewport.right());
    assert!(cx.debug_bounds("provider-row-1").is_some());
    // Filtering providers via shared search query remains visible and clearable on Providers tab.
    cx.update(|window, cx| {
        let input = view.read(cx).filters.rule_search.clone();
        input.update(cx, |state, cx| state.set_value("JP-Nodes", window, cx));
        view.update(cx, |v, cx| {
            v.filters.rules.query = "JP-Nodes".into();
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("provider-row-0").is_none());
    assert!(cx.debug_bounds("provider-row-1").is_some());
    assert!(cx.debug_bounds("clear-rules-filter").is_none());
    cx.update(|window, cx| {
        let input = view.read(cx).filters.rule_search.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        view.update(cx, |v, cx| {
            v.filters.rules.query.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("provider-row-0").is_some());
    assert!(cx.debug_bounds("provider-row-1").is_some());
    while rx.try_recv().is_ok() {}
    let update_all = cx
        .debug_bounds("update-all-providers")
        .expect("Update All button renders when providers are within bound");
    cx.simulate_click(update_all.center(), Modifiers::default());
    cx.run_until_parked();
    let mut updated_providers = Vec::new();
    while let Ok(env) = rx.try_recv() {
        if let crate::ui::UiRequest::Runtime(crate::domain::RuntimeCommand::UpdateProvider {
            name,
            ..
        }) = env.request
        {
            updated_providers.push(name);
        }
    }
    assert_eq!(
        updated_providers,
        vec!["Apple-CN".to_string(), "JP-Nodes".to_string()],
        "Update All must dispatch one UpdateProvider request per provider"
    );

    // Switching back to Routing Rules restores spectrum and rule rows.
    let rules_tab = cx
        .debug_bounds("rules-tab-rules")
        .expect("routing rules tab must render");
    cx.simulate_click(rules_tab.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("rules-spectrum-band").is_some());
    assert!(cx.debug_bounds("rule-row-0").is_some());
    assert!(cx.read_entity(&view, |v, _| v.state.page == Page::Rules));
}

#[gpui_kit::test]
fn logs_l3_drawer_toggle_and_zero_frame_convergence(cx: &mut TestAppContext) {
    use crate::domain::{LogEvent, RealtimeEvent};
    use crate::ui::Page;
    use gpui_kit::{Modifiers, px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, app| {
        app.set_reduce_motion(false);
        window.activate_window();
        view.update(app, |v, cx| {
            v.state.page = Page::Logs;
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "error".into(),
                payload: "[TCP] 127.0.0.1:51234 --> api.github.com:443 match RuleSet(github) using ProxyGroup"
                    .into(),
            }));
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "warning".into(),
                payload: "multiline warning\nsecond detail line".into(),
            }));
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: "routine info message".into(),
            }));
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("logs-topbar").is_some());
    assert!(cx.debug_bounds("log-detail-drawer").is_none());
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));

    // 1) Click row 0 -> opens drawer smoothly and converges to 0 idle frames.
    let row0 = cx.debug_bounds("log-row-0").expect("log-row-0 must render");
    cx.simulate_click(row0.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_some());
    assert!(cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));

    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.log_drawer.advance_test_time_ms(260.0);
            cx.notify();
        });
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    assert!((cx.read_entity(&view, |v, _| v.log_drawer.progress()) - 1.0).abs() < 1e-4);
    assert!(cx.debug_bounds("log-detail-drawer").is_some());
    assert!(cx.debug_bounds("log-detail-raw").is_some());

    // Settled open drawer must schedule 0 animation frames.
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.log_drawer.reset_frames_requested();
            cx.notify();
        });
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.log_drawer.frames_requested()),
        0,
        "settled open log drawer must schedule 0 idle frames"
    );

    // 2) Copy full log keeps drawer open; clicking row 1 switches selection; clicking row 1 again closes it.
    let copy_btn = cx
        .debug_bounds("log-detail-copy")
        .expect("copy full log button must render");
    cx.simulate_click(copy_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_some());

    let row1 = cx.debug_bounds("log-row-1").expect("log-row-1 must render");
    cx.simulate_click(row1.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_some());

    let row1 = cx
        .debug_bounds("log-row-1")
        .expect("log-row-1 still visible");
    cx.simulate_click(row1.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));

    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.log_drawer.advance_test_time_ms(220.0);
            cx.notify();
        });
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    assert_eq!(cx.read_entity(&view, |v, _| v.log_drawer.progress()), 0.0);
    assert!(cx.debug_bounds("log-detail-drawer").is_none());

    // 3) Navigating away from Logs mid-animation immediately closes drawer with 0 lingering frames.
    let row0 = cx.debug_bounds("log-row-0").unwrap();
    cx.simulate_click(row0.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    cx.update(|_, app| {
        view.update(app, |v, cx| v.navigate(Page::Rules, cx));
    });
    cx.run_until_parked();
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    assert!(cx.debug_bounds("log-detail-drawer").is_none());
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.log_drawer.reset_frames_requested();
            cx.notify();
        });
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.log_drawer.frames_requested()),
        0,
        "leaving Page::Logs must schedule 0 drawer frames"
    );

    // 4) Window blur mid-animation immediately settles with 0 lingering frames.
    cx.update(|_, app| {
        view.update(app, |v, cx| v.navigate(Page::Logs, cx));
    });
    cx.run_until_parked();
    let row0 = cx.debug_bounds("log-row-0").unwrap();
    cx.simulate_click(row0.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.log_drawer.reset_frames_requested();
            cx.notify();
        });
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.log_drawer.frames_requested()),
        0,
        "window blur must settle log drawer with 0 further frames"
    );
}

#[gpui_kit::test]
fn logs_l3_drawer_opens_switches_and_closes_under_reduce_motion_and_inactive_window(
    cx: &mut TestAppContext,
) {
    use crate::domain::{LogEvent, RealtimeEvent};
    use crate::ui::Page;
    use gpui_kit::{Modifiers, px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.update(|window, app| {
        app.set_reduce_motion(true);
        window.activate_window();
        view.update(app, |v, cx| {
            v.state.page = Page::Logs;
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "error".into(),
                payload: "first reduce-motion log".into(),
            }));
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "warning".into(),
                payload: "second reduce-motion log".into(),
            }));
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("log-detail-drawer").is_none());

    // Under reduce_motion = true: click row 0 opens drawer immediately at progress 1.0, 0 frames.
    let row0 = cx.debug_bounds("log-row-0").unwrap();
    cx.simulate_click(row0.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_some());
    assert!(cx.debug_bounds("log-detail-raw").is_some());
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
    assert!((cx.read_entity(&view, |v, _| v.log_drawer.progress()) - 1.0).abs() < 1e-4);

    // Clicking row 1 switches selection while keeping drawer open.
    let row1 = cx.debug_bounds("log-row-1").unwrap();
    cx.simulate_click(row1.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_some());

    // Clicking row 1 again closes the drawer immediately.
    let row1 = cx.debug_bounds("log-row-1").unwrap();
    cx.simulate_click(row1.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_none());
    assert_eq!(cx.read_entity(&view, |v, _| v.log_drawer.progress()), 0.0);

    // Also works when motion is enabled but the window is inactive.
    cx.update(|_, app| app.set_reduce_motion(false));
    cx.deactivate_window();
    cx.run_until_parked();
    let row0 = cx.debug_bounds("log-row-0").unwrap();
    cx.simulate_click(row0.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-detail-drawer").is_some());
    assert!(!cx.read_entity(&view, |v, _| v.log_drawer.is_animating()));
}

#[gpui_kit::test]
fn rules_update_all_disables_when_core_offline_and_queues_batches_without_drops(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        ProviderKind, ProviderSummary, RuntimeCommand, RuntimeCommandOutput, RuntimeCommandResult,
    };
    use crate::ui::{
        CoreStatus, Page, UiRequest, UiRequestEnvelope, UiResponse, UiResponseEnvelope,
    };
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(128);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.page = Page::Rules;
            v.state.core_status = CoreStatus::Offline;
            v.state.providers = (0..15)
                .map(|i| ProviderSummary {
                    name: format!("Prov-{i:02}"),
                    kind: ProviderKind::Rule,
                    vehicle: "HTTP".into(),
                    updated_at: String::new(),
                    item_count: 10,
                })
                .collect();
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.run_until_parked();

    let providers_tab = cx.debug_bounds("rules-tab-providers").unwrap();
    cx.simulate_click(providers_tab.center(), Modifiers::default());
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // 1) Core offline -> button disabled, click dispatches nothing.
    let update_all = cx
        .debug_bounds("update-all-providers")
        .expect("Update All button still renders for > 12 providers");
    cx.simulate_click(update_all.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "Update All must not dispatch while core is offline"
    );

    // 2) Core running with 18 pre-existing pending requests and 15 providers -> bounded queue updates all 15 without drops.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.core_status = CoreStatus::Running;
            for fake_id in 500..518 {
                v.state.begin_envelope(&UiRequestEnvelope {
                    request_id: fake_id,
                    operation_id: fake_id,
                    operation_index: 0,
                    operation_len: 1,
                    request: UiRequest::Runtime(RuntimeCommand::GetMode),
                    context: crate::domain::CommandContext {
                        actor: crate::domain::CommandActor::UserInterface,
                        approval: None,
                    },
                });
            }
            cx.notify();
        });
    });
    cx.run_until_parked();
    let update_all = cx.debug_bounds("update-all-providers").unwrap();
    cx.simulate_click(update_all.center(), Modifiers::default());
    cx.run_until_parked();

    let mut updated_names = Vec::new();
    let mut initial_batch = Vec::new();
    while let Ok(env) = rx.try_recv() {
        initial_batch.push(env);
    }
    assert!(
        !initial_batch.is_empty() && initial_batch.len() <= 8,
        "initial burst must respect pending headroom, got {}",
        initial_batch.len()
    );

    let mut queue = std::collections::VecDeque::from(initial_batch);
    while let Some(env) = queue.pop_front() {
        let req_id = env.request_id;
        let response_body = match env.request.clone() {
            UiRequest::Runtime(RuntimeCommand::UpdateProvider { kind, name }) => {
                updated_names.push(name.clone());
                UiResponse::Runtime {
                    request: RuntimeCommand::UpdateProvider { kind, name },
                    result: Ok(RuntimeCommandResult {
                        output: RuntimeCommandOutput::None,
                        summary: String::new(),
                    }),
                }
            }
            UiRequest::Runtime(RuntimeCommand::ListProviders) => UiResponse::Runtime {
                request: RuntimeCommand::ListProviders,
                result: Ok(RuntimeCommandResult {
                    output: RuntimeCommandOutput::Providers(Vec::new()),
                    summary: String::new(),
                }),
            },
            other => panic!("unexpected request: {other:?}"),
        };
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.apply_response_envelope(UiResponseEnvelope {
                    request_id: Some(req_id),
                    operation_id: Some(env.operation_id),
                    response: response_body,
                });
                v.pump_provider_updates_after_response(Some(req_id), cx);
            });
        });
        while let Ok(next_env) = rx.try_recv() {
            queue.push_back(next_env);
        }
    }

    let expected: Vec<String> = (0..15).map(|i| format!("Prov-{i:02}")).collect();
    assert_eq!(
        updated_names, expected,
        "bounded queue must update every single provider without silent drops"
    );
    assert!(!cx.read_entity(&view, |v, _| v.has_pending_provider_updates()));
}

#[gpui_kit::test]
fn settings_s1_full_bleed_rail_search_narrow_and_corner_mask(cx: &mut TestAppContext) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings, HelperStatus,
        NetworkSettings, ProxyEndpoint, RuntimeSettings,
    };
    use crate::pages::settings::SettingsCategory;
    use crate::ui::Page;
    use gpui_kit::{Modifiers, px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::General;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "en".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.network_settings = Some(NetworkSettings::default());
            v.state.runtime_settings = Some(RuntimeSettings {
                system_proxy_services: vec!["Wi-Fi".into()],
                system_proxy_endpoint: ProxyEndpoint {
                    host: "127.0.0.1".into(),
                    port: 7897,
                },
                system_proxy_socks_endpoint: Some(ProxyEndpoint {
                    host: "127.0.0.1".into(),
                    port: 7897,
                }),
                system_proxy_unified: true,
            });
            v.state.helper_status =
                Some(HelperStatus::ready(verge_helper_protocol::PROTOCOL_VERSION));
            v.state.mihomo_version = Some("v1.19.0".into());
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Topbar exact 56px, search input exact 28px, and four-corner mask covers content-pane.
    let pane = cx.debug_bounds("content-pane").unwrap();
    let topbar = cx.debug_bounds("settings-topbar").unwrap();
    let search_box = cx.debug_bounds("settings-search").unwrap();
    let corner_mask = cx.debug_bounds("content-pane-corner-mask").unwrap();
    assert_eq!(
        topbar.size.height,
        px(crate::appearance::metrics::FULL_BLEED_HEADER_HEIGHT)
    );
    assert!(
        (search_box.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT)).abs()
            <= px(0.5)
    );
    assert!((corner_mask.left() - pane.left()).abs() <= px(2.));
    assert!((corner_mask.right() - pane.right()).abs() <= px(2.));
    assert!((corner_mask.top() - pane.top()).abs() <= px(2.));
    assert!((corner_mask.bottom() - pane.bottom()).abs() <= px(2.));

    // 2) Left navigation rail renders 9 pure entries with no secondary group headers or badges.
    let rail = cx
        .debug_bounds("settings-nav-rail")
        .expect("desktop settings shows left navigation rail");
    assert!(cx.debug_bounds("settings-nav-strip").is_none());
    assert_eq!(rail.size.width, px(192.));
    let category_selectors = [
        "settings-category-settings.group.general",
        "settings-category-settings.group.network",
        "settings-category-ts.title",
        "settings-category-settings.group.automation",
        "settings-category-settings.group.mcp",
        "settings-category-settings.group.mitm",
        "settings-category-settings.group.core",
        "settings-category-settings.group.system",
        "settings-category-settings.group.about",
    ];
    let category_bounds: Vec<_> = category_selectors
        .iter()
        .map(|sel| {
            cx.debug_bounds(sel)
                .unwrap_or_else(|| panic!("missing left rail entry {sel}"))
        })
        .collect();
    for pair in category_bounds.windows(2) {
        let vertical_gap = pair[1].top() - pair[0].bottom();
        assert!(
            vertical_gap.abs() <= px(0.5),
            "full-bleed hairline rail rows must sit edge-to-edge with zero vertical gap, got {vertical_gap:?}"
        );
    }
    for row in &category_bounds {
        assert!(
            (row.left() - rail.left()).abs() <= px(0.5)
                && (rail.right() - row.right()).abs() <= px(1.5),
            "settings rail row {row:?} must span full-bleed across rail {rail:?}"
        );
    }
    assert!(cx.debug_bounds("settings-general").is_some());
    assert!(cx.debug_bounds("settings-general-category-badge").is_none());
    assert!(cx.debug_bounds("settings-network").is_none());

    // 3) Cross-category search filters across Network + Tailscale and renders highlight & category badges.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("DNS", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-general").is_none());
    assert!(cx.debug_bounds("settings-network").is_some());
    assert!(cx.debug_bounds("settings-network-category-badge").is_some());
    assert!(cx.debug_bounds("settings-tailscale").is_some());
    assert!(
        cx.debug_bounds("settings-tailscale-category-badge")
            .is_some()
    );
    assert!(
        cx.debug_bounds("settings-highlight-match").is_some(),
        "active search highlights matching substrings"
    );

    // Unmatched query renders empty state with clear button, which restores default category.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| {
            state.set_value("zz-unmatched-query-xyz", window, cx)
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-network").is_none());
    let clear_btn = cx
        .debug_bounds("settings-clear-search")
        .expect("empty search renders clear action");
    assert!(
        (clear_btn.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT)).abs()
            <= px(0.5)
    );
    cx.simulate_click(clear_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, cx| v
            .settings_search
            .read(cx)
            .value()
            .to_string()),
        ""
    );
    assert!(cx.debug_bounds("settings-general").is_some());

    // 4) Switching category clears active search and navigates cleanly.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("DNS", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-network").is_some());
    let about_tab = cx
        .debug_bounds("settings-category-settings.group.about")
        .unwrap();
    cx.simulate_click(about_tab.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, cx| v
            .settings_search
            .read(cx)
            .value()
            .to_string()),
        ""
    );
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        SettingsCategory::About
    );
    assert!(cx.debug_bounds("settings-app-update").is_some());
    assert!(cx.debug_bounds("settings-core").is_none());
    assert!(cx.debug_bounds("settings-tap-update").is_none());
    assert!(cx.debug_bounds("settings-network").is_none());

    // Core category hosts Mihomo and Verge Tap groups immediately before System.
    let core_tab = cx
        .debug_bounds("settings-category-settings.group.core")
        .unwrap();
    cx.simulate_click(core_tab.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        SettingsCategory::Core
    );
    assert!(cx.debug_bounds("settings-core").is_some());
    assert!(cx.debug_bounds("settings-tap-update").is_some());
    assert!(cx.debug_bounds("settings-app-update").is_none());
    assert!(cx.debug_bounds("settings-network").is_none());

    // Searching across categories finds Core sections with their category badge.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("Mihomo", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-core").is_some());
    assert!(cx.debug_bounds("settings-core-category-badge").is_some());
    let core_tab = cx
        .debug_bounds("settings-category-settings.group.core")
        .unwrap();
    cx.simulate_click(core_tab.center(), Modifiers::default());
    cx.run_until_parked();

    // 5) Narrow viewport (< 760px content width) collapses rail into horizontal strip.
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-nav-rail").is_none());
    let strip = cx
        .debug_bounds("settings-nav-strip")
        .expect("narrow viewport renders horizontal category strip");
    assert!(strip.top() >= cx.debug_bounds("settings-topbar").unwrap().bottom() - px(1.));
    assert_eq!(
        cx.debug_bounds("settings-topbar").unwrap().size.height,
        px(crate::appearance::metrics::FULL_BLEED_HEADER_HEIGHT)
    );
    for sel in category_selectors {
        assert!(
            cx.debug_bounds(sel).is_some(),
            "narrow strip retains category entry {sel}"
        );
    }
}

#[gpui_kit::test]
fn settings_s1_review_regressions(cx: &mut TestAppContext) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings, NetworkSettings,
    };
    use crate::pages::settings::SettingsCategory;
    use crate::ui::Page;
    use gpui_kit::{
        Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px, size,
    };

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(460.)));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::General;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "en".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.network_settings = Some(NetworkSettings::default());
            v.state.optimization.failover_error = Some("failover_invalid".into());
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Log limit NumberInput lives in Network (not General) and aligns to 112px x 28px.
    assert!(
        cx.debug_bounds("settings-log-limit").is_none(),
        "General must not render log limit NumberInput"
    );

    // 2) Switching category resets scroll position instead of reusing the prior scroll handle.
    let network_tab = cx
        .debug_bounds("settings-category-settings.group.network")
        .unwrap();
    cx.simulate_click(network_tab.center(), Modifiers::default());
    cx.run_until_parked();
    let log_limit = cx
        .debug_bounds("settings-log-limit")
        .expect("Network renders log limit NumberInput");
    assert!(
        (log_limit.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT)).abs()
            <= px(0.5),
        "expected 28px NumberInput height, got {:?}",
        log_limit.size.height
    );
    assert!(
        (log_limit.size.width - px(112.)).abs() <= px(0.5),
        "expected 112px log limit NumberInput width, got {:?}",
        log_limit.size.width
    );
    let pane_bounds = cx.debug_bounds("settings-scroll-pane").unwrap();
    let initial_proxy_top = cx.debug_bounds("settings-system-proxy").unwrap().top();
    cx.simulate_event(ScrollEvent {
        position: pane_bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-240.))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.run_until_parked();
    let scrolled_proxy_top = cx.debug_bounds("settings-system-proxy").unwrap().top();
    assert!(
        scrolled_proxy_top < initial_proxy_top - px(20.),
        "expected Network pane to scroll down: initial={initial_proxy_top:?}, scrolled={scrolled_proxy_top:?}"
    );
    let general_tab = cx
        .debug_bounds("settings-category-settings.group.general")
        .unwrap();
    cx.simulate_click(general_tab.center(), Modifiers::default());
    cx.run_until_parked();
    let general_top = cx.debug_bounds("settings-general").unwrap().top();
    assert!(
        (general_top - pane_bounds.top()).abs() <= px(2.),
        "switching category must reset scroll to top: general_top={general_top:?}, pane_top={:?}",
        pane_bounds.top()
    );

    // 3) Searching editable Tailscale settings (e.g. MagicDNS) keeps the save/connect action row.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("MagicDNS", window, cx));
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("ts-connect").is_some(),
        "searching MagicDNS must retain Tailscale save/connect action"
    );

    // 4) Searching Failover rows retains inline error banner.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("Cooldown", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-automation-failover").is_some());
    assert!(
        cx.debug_bounds("settings-failover-error").is_some(),
        "searching Cooldown must preserve Failover inline error banner"
    );

    // 4b) Doctor check errors do not appear under Smart Failover and do not insert inline
    //     notices under Settings -> Automation (they surface as deduplicated floating notifications).
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.optimization.failover_error = None;
            v.state.optimization.error = Some("optimization.failed".into());
            let input = v.settings_search.clone();
            input.update(cx, |state, cx| state.set_value("", window, cx));
            v.navigate_to_settings_category(SettingsCategory::Automation, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("settings-failover-error").is_none(),
        "diagnosis error must not appear under Smart Failover"
    );
    assert!(
        cx.debug_bounds("settings-doctor-error").is_none(),
        "transient diagnosis error must not insert an inline row shifting Settings -> Automation"
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.settings_category = SettingsCategory::General;
            let input = v.settings_search.clone();
            input.update(cx, |state, cx| state.set_value("Cooldown", window, cx));
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 5) Leaving Page::Settings clears search state so returning does not show stale filtered results.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| v.navigate(Page::Home, cx));
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, cx| v
            .settings_search
            .read(cx)
            .value()
            .to_string()),
        ""
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| v.navigate(Page::Settings, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-general").is_some());
    assert!(cx.debug_bounds("settings-general-category-badge").is_none());

    // 6) Deep-linking to a specific category clears active search and opens that category cleanly.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("MagicDNS", window, cx));
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("settings-tailscale-category-badge")
            .is_some()
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate_to_settings_category(SettingsCategory::Network, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, cx| v
            .settings_search
            .read(cx)
            .value()
            .to_string()),
        ""
    );
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        SettingsCategory::Network
    );
    let network_bounds = cx
        .debug_bounds("settings-network")
        .expect("Network section must render");
    let port_bounds = cx
        .debug_bounds("settings-network-port")
        .expect("Proxy port row must render first inside Network section");
    let proxy_bounds = cx
        .debug_bounds("settings-system-proxy")
        .expect("System Proxy row must render inside Network section");
    let tun_bounds = cx
        .debug_bounds("settings-network-tun")
        .expect("TUN row must render below System Proxy inside Network section");
    let copy_env_bounds = cx
        .debug_bounds("copy-proxy-env")
        .expect("Proxy port row must render copy-proxy-env button");
    assert!(
        port_bounds.top() > network_bounds.top()
            && proxy_bounds.top() >= port_bounds.bottom()
            && tun_bounds.top() >= proxy_bounds.bottom()
            && tun_bounds.bottom() <= network_bounds.bottom(),
        "Network top rows must follow Proxy port -> System Proxy -> TUN order: network={network_bounds:?}, port={port_bounds:?}, proxy={proxy_bounds:?}, tun={tun_bounds:?}"
    );
    assert!(
        port_bounds.top() - network_bounds.top() <= px(90.)
            && copy_env_bounds.top() >= port_bounds.top()
            && copy_env_bounds.bottom() <= port_bounds.bottom(),
        "Proxy port must sit as the first row of Network section with copy-proxy-env: network={network_bounds:?}, port={port_bounds:?}, copy_env={copy_env_bounds:?}"
    );
    assert!(cx.debug_bounds("settings-network-category-badge").is_none());

    // 7) Searching System Proxy matches inside the unified Network section with no standalone header.
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("System Proxy", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-network").is_some());
    assert!(cx.debug_bounds("settings-system-proxy").is_some());
    assert!(cx.debug_bounds("settings-network-dns").is_none());
    assert!(cx.debug_bounds("settings-network-tun").is_none());
    assert!(cx.debug_bounds("copy-proxy-env").is_none());
    assert!(cx.debug_bounds("settings-network-category-badge").is_some());
    assert!(
        cx.debug_bounds("settings-system-proxy-category-badge")
            .is_none(),
        "System Proxy must not render a standalone section header"
    );

    // Searching Chinese "系统代理" must only match System Proxy row, not DNS/TUN via section subtitle.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            if let Some(snapshot) = v.state.application_settings.as_mut() {
                snapshot.settings.language = "zh-CN".into();
            }
            cx.notify();
        });
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("系统代理", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-system-proxy").is_some());
    assert!(cx.debug_bounds("settings-network-dns").is_none());
    assert!(cx.debug_bounds("settings-network-tun").is_none());
    assert!(cx.debug_bounds("copy-proxy-env").is_none());
}

#[gpui_kit::test]
fn settings_wide_nav_rail_supports_keyboard_tab_and_enter_space_activation(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings};
    use crate::pages::settings::SettingsCategory;
    use crate::ui::Page;
    use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, px, size};

    fn press_key(cx: &mut gpui_kit::VisualTestContext, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::General;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "en".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-nav-rail").is_some());

    // Focus the topbar search input, then Tab into the wide nav rail:
    // 1st Tab -> General, 2nd Tab -> Network, Enter activates Network.
    cx.update(|window, cx| {
        let search = view.read(cx).settings_search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    press_key(cx, "enter");
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        SettingsCategory::Network,
        "Tab + Enter on wide settings nav rail must switch to Network category"
    );
    assert!(cx.debug_bounds("settings-network").is_some());

    // Next Tab stop in the wide rail is Tailscale; Space must activate it.
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    press_key(cx, "space");
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        SettingsCategory::Tailscale,
        "Tab + Space on wide settings nav rail must switch to Tailscale category"
    );
}

#[gpui_kit::test]
fn sidebar_traffic_recovers_after_reconnecting_on_fresh_traffic_sample(cx: &mut TestAppContext) {
    use crate::domain::{RealtimeEvent, TrafficEvent};
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{px, size};
    use std::time::Duration;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate(Page::Proxies, cx);
            v.state.core_status = CoreStatus::Running;
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[RealtimeEvent::Traffic(TrafficEvent {
                        down: 1024,
                        up: 512,
                    })],
                    cx,
                );
            });
            cx.notify();
        });
    });
    cx.run_until_parked();

    let strip = cx.read_entity(&view, |v, _| v.sidebar_traffic.clone());
    assert_eq!(
        cx.read_entity(&strip, |s, _| {
            let (down, up, offline) = s.rendered_rates();
            (down.to_owned(), up.to_owned(), offline)
        }),
        ("1.0 KB/s".into(), "512 B/s".into(), false)
    );

    // Reconnecting marks core offline and blanks sidebar rates.
    let reconnecting = RealtimeEvent::Reconnecting {
        attempt: 1,
        delay: Duration::from_secs(1),
    };
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.telemetry
                .update(cx, |t, cx| t.apply(std::slice::from_ref(&reconnecting), cx));
            v.state.apply_realtime(reconnecting);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.state.core_status),
        CoreStatus::Offline
    );
    assert_eq!(
        cx.read_entity(&strip, |s, _| {
            let (down, up, offline) = s.rendered_rates();
            (down.to_owned(), up.to_owned(), offline)
        }),
        ("—".into(), "—".into(), true)
    );

    // Even before MainView redraws, a fresh Traffic sample immediately restores live rates.
    let fresh = RealtimeEvent::Traffic(TrafficEvent {
        down: 4096,
        up: 2048,
    });
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.telemetry
                .update(cx, |t, cx| t.apply(std::slice::from_ref(&fresh), cx));
            v.state.apply_realtime(fresh);
        });
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.state.core_status),
        CoreStatus::Running
    );
    assert_eq!(
        cx.read_entity(&strip, |s, _| {
            let (down, up, offline) = s.rendered_rates();
            (down.to_owned(), up.to_owned(), offline)
        }),
        ("4.0 KB/s".into(), "2.0 KB/s".into(), false)
    );
}

#[gpui_kit::test]
fn non_home_unchanged_rate_or_memory_frames_trigger_zero_redundant_redraws(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ConnectionSnapshot, MemoryEvent, RealtimeEvent, TrafficEvent};
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{px, size};
    use std::cell::Cell;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    let strip = cx.read_entity(&view, |v, _| v.sidebar_traffic.clone());
    let main_notifies = Rc::new(Cell::new(0usize));
    let strip_notifies = Rc::new(Cell::new(0usize));
    let _subs = cx.update(|_, cx| {
        let main_counter = main_notifies.clone();
        let strip_counter = strip_notifies.clone();
        (
            cx.observe(&view, move |_, _| main_counter.set(main_counter.get() + 1)),
            cx.observe(&strip, move |_, _| {
                strip_counter.set(strip_counter.get() + 1)
            }),
        )
    });

    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate(Page::Settings, cx);
            v.state.core_status = CoreStatus::Running;
            v.telemetry.update(cx, |t, cx| {
                t.apply(
                    &[RealtimeEvent::Traffic(TrafficEvent { down: 0, up: 0 })],
                    cx,
                );
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&strip, |s, _| {
            let (down, up, offline) = s.rendered_rates();
            (down.to_owned(), up.to_owned(), offline)
        }),
        ("0 B/s".into(), "0 B/s".into(), false)
    );

    // Reset counters after initial settle.
    main_notifies.set(0);
    strip_notifies.set(0);

    // Repeated identical 0 B/s traffic, memory updates, and connection totals must NOT notify.
    cx.update(|_, cx| {
        let telemetry = view.read(cx).telemetry.clone();
        for step in 0..5u64 {
            telemetry.update(cx, |t, cx| {
                t.apply(
                    &[
                        RealtimeEvent::Traffic(TrafficEvent { down: 0, up: 0 }),
                        RealtimeEvent::Memory(MemoryEvent {
                            inuse: 64_000_000 + step * 1024,
                            oslimit: 0,
                        }),
                        RealtimeEvent::Connections(ConnectionSnapshot {
                            connection_count: (step as usize) + 1,
                            connections: Vec::new(),
                            download_total: 100_000 * (step + 1),
                            upload_total: 50_000 * (step + 1),
                        }),
                    ],
                    cx,
                );
            });
        }
    });
    cx.run_until_parked();
    assert_eq!(
        main_notifies.get(),
        0,
        "unchanged rates and memory/total frames must not redraw MainView"
    );
    assert_eq!(
        strip_notifies.get(),
        0,
        "unchanged rates and memory/total frames must not redraw SidebarTrafficStrip"
    );

    // A genuinely different rate notifies only SidebarTrafficStrip (once), not MainView.
    cx.update(|_, cx| {
        let telemetry = view.read(cx).telemetry.clone();
        telemetry.update(cx, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    down: 2048,
                    up: 1024,
                })],
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert_eq!(main_notifies.get(), 0);
    assert_eq!(strip_notifies.get(), 1);
    assert_eq!(
        cx.read_entity(&strip, |s, _| {
            let (down, up, offline) = s.rendered_rates();
            (down.to_owned(), up.to_owned(), offline)
        }),
        ("2.0 KB/s".into(), "1.0 KB/s".into(), false)
    );

    // Switching to Home hides the sidebar strip; fresh traffic must trigger zero strip redraws.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| v.navigate(Page::Home, cx));
    });
    cx.run_until_parked();
    strip_notifies.set(0);
    cx.update(|_, cx| {
        let telemetry = view.read(cx).telemetry.clone();
        telemetry.update(cx, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    down: 8192,
                    up: 4096,
                })],
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert_eq!(
        strip_notifies.get(),
        0,
        "hidden sidebar strip on Home must not notify on telemetry updates"
    );
}

#[gpui_kit::test]
fn settings_mcp_s1_rail_search_controls_and_actions(cx: &mut TestAppContext) {
    use crate::domain::{
        AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings,
        MCP_SCOPE_READ, MCP_SCOPE_WRITE, McpAccessMode, McpAuditEntry, McpAuthKind, McpCallKind,
        McpClientGrant, McpSettings, McpSnapshot,
    };
    use crate::pages::settings::SettingsCategory;
    use crate::ui::{Page, UiRequest};
    use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, px, size};

    fn press_key(cx: &mut VisualTestContext, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(64);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(1400.)));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::General;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.mcp_snapshot = Some(McpSnapshot {
                settings: McpSettings {
                    enabled: true,
                    port: 31415,
                    access_mode: McpAccessMode::ReadWrite,
                    static_token_enabled: true,
                },
                running: true,
                bound_url: Some("http://127.0.0.1:31415/mcp".into()),
                last_error: Some("Port 31415 warning sample".into()),
                static_token: Some("vrg_test_token_123456".into()),
                clients: vec![
                    McpClientGrant {
                        client_id: "cursor-1".into(),
                        client_name: "Cursor".into(),
                        scopes: vec![MCP_SCOPE_READ.into(), MCP_SCOPE_WRITE.into()],
                        created_at: 1_700_000_000,
                        last_used_at: Some(1_700_000_600),
                        revoked: false,
                    },
                    McpClientGrant {
                        client_id: "revoked-2".into(),
                        client_name: "RevokedClient".into(),
                        scopes: vec![MCP_SCOPE_READ.into()],
                        created_at: 1_700_000_000,
                        last_used_at: None,
                        revoked: true,
                    },
                ],
                recent_calls: vec![
                    McpAuditEntry {
                        id: 11,
                        timestamp: 1_700_000_700,
                        client_name: "Cursor".into(),
                        auth_kind: McpAuthKind::OAuth,
                        kind: McpCallKind::Tool,
                        target: "verge_select_proxy".into(),
                        write_action: true,
                        ok: true,
                        summary: "Switched Proxy to HK-01".into(),
                    },
                    McpAuditEntry {
                        id: 10,
                        timestamp: 1_700_000_500,
                        client_name: "Static Bearer Token".into(),
                        auth_kind: McpAuthKind::StaticToken,
                        kind: McpCallKind::Tool,
                        target: "verge_status".into(),
                        write_action: false,
                        ok: true,
                        summary: "Read core status".into(),
                    },
                ],
                pending_auth_requests: Vec::new(),
                undo_history_count: 0,
                undo_history: Vec::new(),
            });
            v.sync_form_inputs(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // 1) Keyboard Tab navigation reaches MCP category (5th rail entry) and loads snapshot.
    cx.update(|window, cx| {
        let search = view.read(cx).settings_search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
    });
    cx.run_until_parked();
    for _ in 0..5 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
    }
    press_key(cx, "enter");
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        SettingsCategory::Mcp
    );
    let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(
        sent.iter()
            .any(|env| env.request == UiRequest::Profile(AppCommand::GetMcpSnapshot)),
        "activating MCP category must dispatch GetMcpSnapshot"
    );
    // Clear in-flight state so interactive assertions below aren't throttled by test channel.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.pending.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 2) MCP sections and Clients/Audit setting rows render, and controls align to 28px.
    for section_id in [
        "settings-mcp-service",
        "settings-mcp-connect",
        "settings-mcp-clients-row",
        "settings-mcp-audit-row",
        "settings-mcp-error",
    ] {
        assert!(
            cx.debug_bounds(section_id).is_some(),
            "expected MCP element {section_id} to be rendered"
        );
    }
    let expected_height = px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT);
    for control_id in [
        "mcp-copy-endpoint",
        "mcp-port-input",
        "mcp-save-port",
        "mcp-access-mode-group",
        "mcp-toggle-token",
        "mcp-copy-token",
        "mcp-rotate-token",
        "mcp-copy-oauth-url",
        "mcp-client-select",
        "mcp-copy-client-config",
        "mcp-open-clients",
        "mcp-open-audit",
    ] {
        let bounds = cx
            .debug_bounds(control_id)
            .unwrap_or_else(|| panic!("missing MCP control {control_id}"));
        assert!(
            (bounds.size.height - expected_height).abs() <= px(0.5),
            "control {control_id} height {:?} must align to 28px",
            bounds.size.height
        );
    }

    // 3) Copy buttons write expected OAuth URL and client snippets to clipboard.
    let oauth_btn = cx.debug_bounds("mcp-copy-oauth-url").unwrap();
    cx.simulate_click(oauth_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("http://127.0.0.1:31415/mcp")
    );

    assert_eq!(
        cx.read_entity(&view, |v, _| v.mcp_form.selected_client),
        crate::pages::settings::mcp::McpClientSnippetKind::Codex
    );
    let copy_btn = cx.debug_bounds("mcp-copy-client-config").unwrap();
    cx.simulate_click(copy_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let codex_text = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap();
    assert!(codex_text.contains("[mcp_servers.verge]"));
    assert!(codex_text.contains("http://127.0.0.1:31415/mcp"));
    assert!(codex_text.contains("Bearer vrg_test_token_123456"));

    view.update(cx, |v, cx| {
        v.mcp_form.selected_client = crate::pages::settings::mcp::McpClientSnippetKind::Cursor;
        cx.notify();
    });
    cx.run_until_parked();
    let copy_btn = cx.debug_bounds("mcp-copy-client-config").unwrap();
    cx.simulate_click(copy_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let cursor_text = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap();
    assert!(cursor_text.contains("\"mcpServers\""));
    assert!(cursor_text.contains("http://127.0.0.1:31415/mcp"));
    assert!(cursor_text.contains("Bearer vrg_test_token_123456"));

    // 4) Reveal token toggle flips retained state; revoke & clear dispatch expected commands.
    let toggle_btn = cx.debug_bounds("mcp-toggle-token").unwrap();
    cx.simulate_click(toggle_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| v.mcp_form.reveal_static_token));

    // Open Authorized Clients modal dialog and verify active/revoked filtering + revoke action.
    let open_clients_btn = cx.debug_bounds("mcp-open-clients").unwrap();
    cx.simulate_click(open_clients_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("mcp-revoke-client-cursor-1").is_some());
    assert!(
        cx.debug_bounds("mcp-revoke-client-revoked-2").is_none(),
        "revoked OAuth clients must not be shown"
    );
    let revoke_btn = cx.debug_bounds("mcp-revoke-client-cursor-1").unwrap();
    cx.simulate_click(revoke_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let revoke_req = rx.try_recv().expect("expected RevokeMcpClient request");
    assert_eq!(
        revoke_req.request,
        UiRequest::Profile(AppCommand::RevokeMcpClient {
            client_id: "cursor-1".into()
        })
    );
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.state.pending.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Open Call Records modal dialog and verify entries + clear action.
    let open_audit_btn = cx.debug_bounds("mcp-open-audit").unwrap();
    cx.simulate_click(open_audit_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.debug_bounds("mcp-audit-entry-11").is_some());
    assert!(cx.debug_bounds("mcp-audit-entry-10").is_some());
    assert_eq!(
        rx.try_recv()
            .expect("refresh capture identity on audit open")
            .request,
        UiRequest::Tap(crate::tap::TapCommand::GetStatus)
    );
    let clear_btn = cx.debug_bounds("mcp-clear-audit").unwrap();
    cx.simulate_click(clear_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let clear_req = rx.try_recv().expect("expected ClearMcpAuditLog request");
    assert_eq!(
        clear_req.request,
        UiRequest::Profile(AppCommand::ClearMcpAuditLog)
    );
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.state.pending.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 5) Rotate token requires confirmation alert dialog before dispatching.
    let rotate_btn = cx.debug_bounds("mcp-rotate-token").unwrap();
    cx.simulate_click(rotate_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(
        rx.try_recv().is_err(),
        "rotate token must wait for user confirmation"
    );
    cx.update(|window, cx| window.close_dialog(cx));
    cx.run_until_parked();

    // 6) Cross-category search hits MCP terms (OAuth, 令牌, Cursor, 端口) and preserves port save button.
    for query in ["OAuth", "令牌", "Cursor", "Claude", "Codex"] {
        cx.update(|window, cx| {
            let input = view.read(cx).settings_search.clone();
            input.update(cx, |state, cx| state.set_value(query, window, cx));
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("settings-mcp-connect").is_some(),
            "searching {query:?} must match MCP Quick Connect section"
        );
    }
    cx.update(|window, cx| {
        let input = view.read(cx).settings_search.clone();
        input.update(cx, |state, cx| state.set_value("监听端口", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-mcp-service").is_some());
    assert!(cx.debug_bounds("settings-highlight-match").is_some());
    assert!(cx.debug_bounds("mcp-port-input").is_some());
    assert!(
        cx.debug_bounds("mcp-save-port").is_some(),
        "searching MCP port must retain save action button"
    );

    // Updating port in search results and saving dispatches UpdateMcpSettings.
    cx.update(|window, cx| {
        let port_input = view.read(cx).mcp_form.port.clone();
        port_input.update(cx, |state, cx| state.set_value("32000", window, cx));
    });
    cx.run_until_parked();
    let save_port_btn = cx.debug_bounds("mcp-save-port").unwrap();
    cx.simulate_click(save_port_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let save_req = rx.try_recv().expect("expected UpdateMcpSettings request");
    assert_eq!(
        save_req.request,
        UiRequest::Profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: 32000,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            }
        })
    );
}

#[gpui_kit::test]
fn mcp_realtime_activity_updates_state_and_pushes_write_toast(cx: &mut TestAppContext) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, MCP_AUDIT_LIMIT, McpAuditEntry,
        McpAuthKind, McpCallKind, McpSnapshot, RealtimeEvent,
    };
    use crate::ui::Page;
    use gpui_kit::{px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            let existing = (1..=MCP_AUDIT_LIMIT as u64)
                .map(|id| McpAuditEntry {
                    id,
                    timestamp: 1_700_000_000 + id as i64,
                    client_name: "Cursor".into(),
                    auth_kind: McpAuthKind::OAuth,
                    kind: McpCallKind::Tool,
                    target: "verge_status".into(),
                    write_action: false,
                    ok: true,
                    summary: "Status read".into(),
                })
                .collect();
            v.state.mcp_snapshot = Some(McpSnapshot {
                recent_calls: existing,
                ..McpSnapshot::default()
            });
            cx.notify();
        });
    });
    cx.run_until_parked();

    let read_entry = McpAuditEntry {
        id: 1001,
        timestamp: 1_700_001_000,
        client_name: "Cursor".into(),
        auth_kind: McpAuthKind::OAuth,
        kind: McpCallKind::Tool,
        target: "verge_status".into(),
        write_action: false,
        ok: true,
        summary: "Read status".into(),
    };
    let failed_write = McpAuditEntry {
        id: 1002,
        timestamp: 1_700_001_001,
        client_name: "Cursor".into(),
        auth_kind: McpAuthKind::OAuth,
        kind: McpCallKind::Tool,
        target: "verge_set_mode".into(),
        write_action: true,
        ok: false,
        summary: "Permission denied".into(),
    };
    let ok_write = McpAuditEntry {
        id: 1003,
        timestamp: 1_700_001_002,
        client_name: "Cursor".into(),
        auth_kind: McpAuthKind::OAuth,
        kind: McpCallKind::Tool,
        target: "verge_select_proxy".into(),
        write_action: true,
        ok: true,
        summary: "Switched Proxy to JP-01".into(),
    };

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.apply_realtime_batch(
                vec![
                    RealtimeEvent::McpActivity(read_entry.clone()),
                    RealtimeEvent::McpActivity(failed_write.clone()),
                    RealtimeEvent::McpActivity(ok_write.clone()),
                ],
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    cx.read_entity(&view, |v, _| {
        assert_eq!(v.state.latest_mcp_activity, Some(ok_write.clone()));
        let calls = &v.state.mcp_snapshot.as_ref().unwrap().recent_calls;
        assert_eq!(calls.len(), MCP_AUDIT_LIMIT);
        assert_eq!(calls[0].id, 1003);
        assert_eq!(calls[1].id, 1002);
        assert_eq!(calls[2].id, 1001);
    });

    let notif_count = cx.update(|window, cx| window.notifications(cx).len());
    assert_eq!(
        notif_count, 1,
        "only successful MCP write actions should trigger GUI info toast"
    );
}

#[gpui_kit::test]
fn mcp_pending_auth_dialog_and_settings_row_dispatch_resolve_command(cx: &mut TestAppContext) {
    use crate::domain::{
        AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, MCP_SCOPE_READ,
        MCP_SCOPE_WRITE, McpAccessMode, McpSettings, McpSnapshot, PendingMcpAuthRequest,
        RealtimeEvent,
    };
    use crate::ui::{Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = std::sync::mpsc::sync_channel(64);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));

    // Start in ReadOnly global mode: write scope option must remain locked even if client requested write.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-data".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            v.state.mcp_snapshot = Some(McpSnapshot {
                settings: McpSettings {
                    enabled: true,
                    port: 31415,
                    access_mode: McpAccessMode::ReadOnly,
                    static_token_enabled: true,
                },
                running: true,
                bound_url: Some("http://127.0.0.1:31415/mcp".into()),
                ..McpSnapshot::default()
            });
            cx.notify();
            let _ = window;
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    let pending = PendingMcpAuthRequest {
        request_id: "vrg_req_ui_test_1".into(),
        client_id: "vrg_cli_cursor".into(),
        client_name: "Cursor Desktop".into(),
        redirect_uri: "http://127.0.0.1:45555/callback".into(),
        requested_scopes: vec![MCP_SCOPE_READ.into(), MCP_SCOPE_WRITE.into()],
        created_at: 1_700_000_000,
        expires_at: 1_700_000_300,
    };

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.apply_realtime_batch(
                vec![RealtimeEvent::McpAuthPending(pending.clone())],
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    cx.read_entity(&view, |v, _| {
        let list = &v.state.mcp_snapshot.as_ref().unwrap().pending_auth_requests;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].request_id, "vrg_req_ui_test_1");
    });

    // Clicking Approve in the opened dialog while global mode is ReadOnly must grant_write = false.
    let approve_btn = cx
        .debug_bounds("mcp-auth-dialog-approve")
        .expect("expected native MCP auth approval dialog button");
    cx.simulate_click(approve_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let req = rx
        .try_recv()
        .expect("expected ResolveMcpAuthRequest command from dialog");
    assert_eq!(
        req.request,
        UiRequest::Profile(AppCommand::ResolveMcpAuthRequest {
            request_id: "vrg_req_ui_test_1".into(),
            approved: true,
            grant_write: false,
        })
    );

    // Live RealtimeEvent::McpClientsUpdated must update the client list in place without leaving Settings -> MCP.
    let live_clients = vec![crate::domain::McpClientGrant {
        client_id: "vrg_cli_cursor".into(),
        client_name: "Cursor Desktop".into(),
        scopes: vec![MCP_SCOPE_READ.into()],
        created_at: 1_700_000_010,
        last_used_at: Some(1_700_000_010),
        revoked: false,
    }];
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.apply_realtime_batch(
                vec![RealtimeEvent::McpClientsUpdated(live_clients.clone())],
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    cx.read_entity(&view, |v, _| {
        let clients = &v.state.mcp_snapshot.as_ref().unwrap().clients;
        assert_eq!(clients, &live_clients);
    });
}

#[gpui_kit::test]
fn failover_target_group_dropdown_preserves_and_toggles_multi_group_policies(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ProxyGroup, ProxySnapshot};
    use crate::optimization::{Command as OptCommand, FailoverPolicy};
    use crate::pages::settings::SettingsCategory;
    use crate::ui::{Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};
    use std::{cell::RefCell, rc::Rc, sync::Arc, sync::mpsc};

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|window, app| {
        window.activate_window();
        view.update(app, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::Automation;
            v.state.daemon_capabilities = vec![
                crate::optimization::CAPABILITY.into(),
                crate::ipc::protocol::AUTOMATION_V1.into(),
            ];
            v.state.application_settings = Some(crate::domain::ApplicationSettingsSnapshot {
                settings: crate::domain::ApplicationSettings::default(),
                data_directory: "/tmp/verge-data".into(),
                app_version: None,
                network_scene_status: crate::domain::NetworkSceneStatus::default(),
            });
            v.state.proxies = Arc::new(ProxySnapshot {
                groups: vec![
                    ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("HK-01".into()),
                        members: vec!["HK-01".into()],
                    },
                    ProxyGroup {
                        name: "AI".into(),
                        kind: "Selector".into(),
                        selected: Some("US-01".into()),
                        members: vec!["US-01".into()],
                    },
                    ProxyGroup {
                        name: "Stream".into(),
                        kind: "Selector".into(),
                        selected: Some("JP-01".into()),
                        members: vec!["JP-01".into()],
                    },
                ],
                proxies: Default::default(),
            });
            v.state.optimization.active_probes = true;
            v.state.optimization.failover_policy = FailoverPolicy {
                enabled: true,
                target_groups: vec!["Proxy".into(), "AI".into()],
                failure_threshold: 2,
                cooldown_secs: 300,
            };
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    let dropdown = cx
        .debug_bounds("failover-target-group")
        .expect("failover target group dropdown must render");
    assert!(
        (dropdown.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT)).abs()
            <= px(1.),
        "failover target group dropdown must keep 28px toolbar control height"
    );

    // Menu items: [0] Auto, [1] Proxy (checked), [2] AI (checked), [3] Stream (unchecked).
    // Selecting Stream appends it while keeping existing legacy groups ["Proxy", "AI"].
    cx.simulate_click(dropdown.center(), Modifiers::default());
    cx.run_until_parked();
    for key in ["down", "down", "down", "down", "enter"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
    }
    let added = rx
        .try_recv()
        .expect("toggling Stream must dispatch ConfigureFailover");
    assert_eq!(
        added.request,
        UiRequest::Optimization(OptCommand::ConfigureFailover {
            policy: FailoverPolicy {
                enabled: true,
                target_groups: vec!["Proxy".into(), "AI".into(), "Stream".into()],
                failure_threshold: 2,
                cooldown_secs: 300,
            },
        })
    );
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.pending.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Toggling an already-checked group (AI) removes only AI and preserves Proxy.
    cx.simulate_click(dropdown.center(), Modifiers::default());
    cx.run_until_parked();
    for key in ["down", "down", "down", "enter"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
    }
    let removed = rx
        .try_recv()
        .expect("unchecking AI must dispatch ConfigureFailover");
    assert_eq!(
        removed.request,
        UiRequest::Optimization(OptCommand::ConfigureFailover {
            policy: FailoverPolicy {
                enabled: true,
                target_groups: vec!["Proxy".into()],
                failure_threshold: 2,
                cooldown_secs: 300,
            },
        })
    );
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.pending.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Selecting Auto clears all target groups.
    cx.simulate_click(dropdown.center(), Modifiers::default());
    cx.run_until_parked();
    for key in ["down", "enter"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
    }
    let cleared = rx
        .try_recv()
        .expect("selecting Auto must dispatch ConfigureFailover");
    assert_eq!(
        cleared.request,
        UiRequest::Optimization(OptCommand::ConfigureFailover {
            policy: FailoverPolicy {
                enabled: true,
                target_groups: Vec::new(),
                failure_threshold: 2,
                cooldown_secs: 300,
            },
        })
    );
}

#[gpui_kit::test]
fn home_traffic_chart_20fps_smooth_scroll_guards_and_initial_snapshot_hydration(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ClosedConnectionEntry, Connection, RealtimeEvent, TrafficEvent};
    use crate::ipc::InitialSnapshot;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{px, size};
    use std::cell::Cell;
    use std::time::Duration;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    let telemetry = cx.read_entity(&view, |v, _| v.telemetry.clone());
    let traffic_chart = cx.read_entity(&view, |v, _| v.traffic_chart.clone());
    let kpi = cx.read_entity(&view, |v, _| v.telemetry_kpi.clone());
    let sidebar = cx.read_entity(&view, |v, _| v.sidebar_traffic.clone());
    cx.simulate_resize(size(px(1100.), px(720.)));

    // 1. InitialSnapshot hydrates Telemetry on frame 1 (full 41-point window) & Connections Closed tab.
    let real_closed_at = 1_700_000_123i64;
    let initial = InitialSnapshot {
        traffic_history: (1..=60)
            .map(|i| TrafficEvent {
                up: i * 100,
                down: i * 250,
            })
            .collect(),
        traffic_peak_up: 9_999,
        traffic_peak_down: 25_000,
        traffic_total_up: 123_456,
        traffic_total_down: 654_321,
        closed_connections: vec![ClosedConnectionEntry {
            connection: Connection {
                id: "closed-bg-1".into(),
                network: "tcp".into(),
                host: "api.closed.example".into(),
                destination: "1.2.3.4:443".into(),
                process: "curl".into(),
                upload: 512,
                download: 1024,
                start: "2026-12-24T00:00:00Z".into(),
                rule: "DOMAIN".into(),
                rule_payload: "api.closed.example".into(),
                chains: vec!["PROXY".into(), "HK-01".into()],
                ..Default::default()
            },
            closed_at: Some(real_closed_at),
        }],
        ..Default::default()
    };
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.state.core_status = CoreStatus::Running;
            v.apply_initial_snapshot(initial, window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let t = telemetry.read(app);
        assert_eq!(t.history_len(), 41, "frame 1 chart buffer must be full");
        assert_eq!(t.upload_peak(), Some(9_999));
        assert_eq!(t.download_peak(), Some(25_000));
        assert_eq!(t.totals(), Some((654_321, 123_456)));
        let chart = traffic_chart.read(app);
        assert!(chart.displayed_maximum().is_some());
        assert!(
            !chart.has_pending_scroll_timer(),
            "initial snapshot renders settled without spinning idle timers"
        );
        let table = view.read(app).connections_table.read(app);
        let delegate = table.delegate();
        assert_eq!(
            delegate.closed_count(),
            1,
            "closed history must hydrate from InitialSnapshot"
        );
        assert_eq!(
            delegate.closed_entry_at(0).map(|entry| entry.closed_at),
            Some(real_closed_at),
            "seeded closed connection must preserve daemon closed_at timestamp"
        );
    });

    // Settle KPI NumberFlow so we can assert scroll ticks never wake MainView, Telemetry, KPI, or Sidebar.
    cx.update(|window, app| {
        kpi.update(app, |k, _| k.advance_test_clock_ms(500.0));
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();

    let main_notifies = Rc::new(Cell::new(0usize));
    let telemetry_notifies = Rc::new(Cell::new(0usize));
    let kpi_notifies = Rc::new(Cell::new(0usize));
    let sidebar_notifies = Rc::new(Cell::new(0usize));
    let _subs = cx.update(|_, app| {
        let mc = main_notifies.clone();
        let tc = telemetry_notifies.clone();
        let kc = kpi_notifies.clone();
        let sc = sidebar_notifies.clone();
        (
            app.observe(&view, move |_, _| mc.set(mc.get() + 1)),
            app.observe(&telemetry, move |_, _| tc.set(tc.get() + 1)),
            app.observe(&kpi, move |_, _| kc.set(kc.get() + 1)),
            app.observe(&sidebar, move |_, _| sc.set(sc.get() + 1)),
        )
    });

    // 2. Live traffic starts 20fps smooth scrolling; 50ms steps advance t linearly without waking Telemetry or its observers.
    cx.update(|_, app| {
        telemetry.update(app, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    up: 40_000,
                    down: 120_000,
                })],
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()));
    main_notifies.set(0);
    telemetry_notifies.set(0);
    kpi_notifies.set(0);
    sidebar_notifies.set(0);
    let scheduled_before = cx.read_entity(&traffic_chart, |c, _| c.scroll_frames_scheduled());

    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    let progress_250 = cx.read_entity(&traffic_chart, |c, app| {
        c.current_scroll_progress(false, app)
    });
    assert!(
        (progress_250 - 0.25).abs() < 0.02,
        "expected linear progress ~0.25 after 250ms, got {progress_250}"
    );
    assert!(
        cx.read_entity(&traffic_chart, |c, _| c.scroll_frames_scheduled()) > scheduled_before,
        "20fps timer must advance frames"
    );
    assert_eq!(
        main_notifies.get(),
        0,
        "scroll ticks must never notify MainView"
    );
    assert_eq!(
        telemetry_notifies.get(),
        0,
        "20fps chart ticks must never notify Telemetry entity"
    );
    assert_eq!(
        kpi_notifies.get(),
        0,
        "scroll ticks must never notify TelemetryKpiStrip"
    );
    assert_eq!(
        sidebar_notifies.get(),
        0,
        "scroll ticks must never notify SidebarTrafficStrip"
    );

    // 3. Unfocused window MUST KEEP 20fps scrolling alive (secondary/split-screen requirement).
    cx.deactivate_window();
    cx.run_until_parked();
    let scheduled_unfocused = cx.read_entity(&traffic_chart, |c, _| c.scroll_frames_scheduled());
    for _ in 0..4 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    assert!(
        cx.read_entity(&traffic_chart, |c, _| c.scroll_frames_scheduled()) > scheduled_unfocused,
        "unfocused Home window must keep 20fps scrolling running"
    );
    assert!(cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()));

    // 4. Stale sample (> 1.5s without new sample) slides to t=1.0 and stops scheduling timers cleanly.
    cx.executor().advance_clock(Duration::from_millis(2_000));
    cx.run_until_parked();
    assert!(
        (cx.read_entity(&traffic_chart, |c, app| c
            .current_scroll_progress(false, app))
            - 1.0)
            .abs()
            < 1e-6
    );
    assert!(
        !cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()),
        "stale stream > 1.5s must stop 20fps timer"
    );

    // 5. Navigating away from Home immediately cancels 20fps timer.
    cx.update(|_, app| {
        telemetry.update(app, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    up: 20_000,
                    down: 60_000,
                })],
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()));
    cx.update(|_, app| {
        view.update(app, |v, cx| v.navigate(Page::Proxies, cx));
    });
    cx.run_until_parked();
    assert!(
        !cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()),
        "leaving Home must stop 20fps timer immediately"
    );

    // 6. reduce_motion falls back to discrete 1s refresh with 0 timers.
    cx.update(|_, app| {
        app.set_reduce_motion(true);
        view.update(app, |v, cx| v.navigate(Page::Home, cx));
        telemetry.update(app, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    up: 12_000,
                    down: 34_000,
                })],
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(
        !cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()),
        "reduce_motion must disable 20fps scrolling"
    );
    assert_eq!(
        cx.read_entity(&traffic_chart, |c, app| c
            .current_scroll_progress(true, app)),
        1.0
    );

    // 7. All-zero stationary baseline schedules 0 timers and never deadlocks run_until_parked.
    cx.update(|_, app| {
        app.set_reduce_motion(false);
        telemetry.update(app, |t, cx| {
            let zeros = vec![TrafficEvent { up: 0, down: 0 }; 45];
            t.seed_initial(&zeros, 0, 0, 0, 0, cx);
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent { up: 0, down: 0 })],
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(
        !cx.read_entity(&traffic_chart, |c, _| c.has_pending_scroll_timer()),
        "all-zero baseline must schedule 0 timers for 0% idle CPU"
    );
}

#[gpui_kit::test]
fn sidebar_traffic_frameless_sparkline_mounts_expanded_and_hides_collapsed(
    cx: &mut TestAppContext,
) {
    use crate::domain::TrafficEvent;
    use crate::ipc::InitialSnapshot;
    use crate::ui::{CoreStatus, Page};
    use gpui_kit::{px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    let strip = cx.read_entity(&view, |v, _| v.sidebar_traffic.clone());
    cx.simulate_resize(size(px(1100.), px(720.)));

    let initial = InitialSnapshot {
        traffic_history: (1..=40)
            .map(|i| TrafficEvent {
                up: i * 64,
                down: i * 128,
            })
            .collect(),
        ..Default::default()
    };
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.navigate(Page::Proxies, cx);
            v.state.core_status = CoreStatus::Running;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let sidebar = cx.debug_bounds("verge-sidebar").unwrap();
    let traffic = cx.debug_bounds("sidebar-traffic").unwrap();
    let sparkline = cx
        .debug_bounds("sidebar-traffic-sparkline")
        .expect("expanded non-Home sidebar must render mini sparkline");
    assert!(cx.read_entity(&strip, |s, _| s.has_sparkline_samples()));
    assert!(f32::from(sparkline.size.height) >= 24.0 && f32::from(sparkline.size.height) <= 28.0);
    assert!(
        sparkline.left() >= traffic.left()
            && sparkline.right() <= traffic.right()
            && traffic.right() <= sidebar.right()
    );

    // Collapsed sidebar hides mini sparkline and keeps compact rates inside sidebar bounds.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.toggle_sidebar(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("sidebar-traffic-sparkline").is_none(),
        "collapsed sidebar must hide mini sparkline"
    );
    assert!(!cx.read_entity(&strip, |s, _| s.has_sparkline_samples()));
    let collapsed_sidebar = cx.debug_bounds("verge-sidebar").unwrap();
    let collapsed_traffic = cx.debug_bounds("sidebar-traffic").unwrap();
    assert!(collapsed_traffic.right() <= collapsed_sidebar.right());
}

#[gpui_kit::test]
fn network_and_system_settings_r5_regressions(cx: &mut TestAppContext) {
    use crate::domain::{
        AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings,
        HelperStatus, NetworkSettings,
    };
    use crate::pages::settings::SettingsCategory;
    use crate::ui::{Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::Network;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-r5-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.network_settings = Some(NetworkSettings {
                tun_enabled: false,
                ..NetworkSettings::default()
            });
            v.state.helper_status = Some(HelperStatus::NotInstalled);
            v.sync_form_inputs(window, cx);
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx).bg(cx.theme().background)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(720.)));
    cx.run_until_parked();

    // 1) Network top 3 rows order: Proxy port -> System proxy -> TUN Mode.
    let port = cx
        .debug_bounds("settings-network-port")
        .expect("Proxy port row must render");
    let proxy = cx
        .debug_bounds("settings-system-proxy")
        .expect("System proxy row must render");
    let tun = cx
        .debug_bounds("settings-network-tun")
        .expect("TUN row must render");
    assert!(
        port.bottom() <= proxy.top() && proxy.bottom() <= tun.top(),
        "expected Proxy port -> System proxy -> TUN order: port={port:?}, proxy={proxy:?}, tun={tun:?}"
    );

    // 2) Helper NotInstalled shows TUN gear left of Install Helper button and hides TUN switch when off.
    let tun_gear = cx
        .debug_bounds("settings-tun-configure")
        .expect("TUN row must show settings gear button");
    let install_btn = cx
        .debug_bounds("network-install-helper")
        .expect("TUN row must show install helper button when helper is not installed");
    assert!(
        tun_gear.right() <= install_btn.left(),
        "TUN gear button must sit to the left of Install Helper: gear={tun_gear:?}, install={install_btn:?}"
    );
    assert!(cx.debug_bounds("network-repair-helper").is_none());
    assert!(cx.debug_bounds("switch-tun").is_none());
    cx.simulate_click(install_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let mut dispatched_install = false;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::InstallHelper)
        ) {
            dispatched_install = true;
        }
    }
    assert!(
        dispatched_install,
        "clicking TUN row install button must dispatch InstallHelper"
    );

    // Incompatible helper shows Repair Helper button instead.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.helper_status = Some(HelperStatus::incompatible(
                Some(crate::domain::HelperIncompatibilityReason::ProtocolMismatch),
                "old protocol",
            ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    let tun_gear = cx
        .debug_bounds("settings-tun-configure")
        .expect("TUN row must show settings gear button");
    let repair_btn = cx
        .debug_bounds("network-repair-helper")
        .expect("TUN row must show repair helper button when helper is incompatible");
    assert!(
        tun_gear.right() <= repair_btn.left(),
        "TUN gear button must sit to the left of Repair Helper: gear={tun_gear:?}, repair={repair_btn:?}"
    );
    assert!(cx.debug_bounds("network-install-helper").is_none());
    assert!(cx.debug_bounds("switch-tun").is_none());

    // Ready helper hides install/repair buttons and renders the TUN switch to the right of the gear.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.helper_status =
                Some(HelperStatus::ready(verge_helper_protocol::PROTOCOL_VERSION));
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("network-install-helper").is_none());
    assert!(cx.debug_bounds("network-repair-helper").is_none());
    assert!(cx.debug_bounds("network-upgrade-helper").is_none());
    let tun_gear = cx
        .debug_bounds("settings-tun-configure")
        .expect("TUN row must show settings gear button");
    let tun_switch = cx
        .debug_bounds("switch-tun")
        .expect("TUN row must show switch when helper is ready");
    assert!(
        tun_gear.right() <= tun_switch.left(),
        "TUN gear button must sit to the left of TUN switch: gear={tun_gear:?}, switch={tun_switch:?}"
    );

    // Compatible older helper shows optional Upgrade Helper button WITHOUT hiding/blocking TUN switch.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.pending.remove("helper_write");
            v.state.helper_status = Some(HelperStatus::Ready {
                protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
                helper_version: Some("0.0.9".into()),
                bundled_version: Some("0.1.0".into()),
                upgrade_available: true,
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    let tun_gear = cx
        .debug_bounds("settings-tun-configure")
        .expect("TUN gear must remain visible");
    let upgrade_btn = cx
        .debug_bounds("network-upgrade-helper")
        .expect("Compatible older helper must render optional Upgrade Helper button");
    let tun_switch = cx
        .debug_bounds("switch-tun")
        .expect("Compatible older helper must keep TUN switch enabled and visible");
    assert!(
        tun_gear.right() <= upgrade_btn.left() && upgrade_btn.right() <= tun_switch.left(),
        "expected gear -> upgrade -> switch order: gear={tun_gear:?}, upgrade={upgrade_btn:?}, switch={tun_switch:?}"
    );
    while rx.try_recv().is_ok() {}
    cx.simulate_click(upgrade_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let mut dispatched_upgrade = false;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::InstallHelper)
        ) {
            dispatched_upgrade = true;
        }
    }
    assert!(
        dispatched_upgrade,
        "clicking Upgrade Helper must explicitly dispatch InstallHelper"
    );

    // Clearing pending state, toggling TUN on with compatible older helper proceeds directly.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.pending.remove("helper_write");
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.request_tun_toggle(true, window, cx));
    });
    cx.run_until_parked();
    let mut dispatched_tun_enable = false;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(
            envelope.request,
            UiRequest::Runtime(crate::domain::RuntimeCommand::SetNetworkSettings { ref settings })
                if settings.tun_enabled
        ) {
            dispatched_tun_enable = true;
        }
    }
    assert!(
        dispatched_tun_enable,
        "compatible older helper must not block enabling TUN"
    );

    // Incompatible helper (e.g. Windows managed core mismatch) opens pre-TUN repair guidance
    // dialog instead of enabling TUN, and declining keeps normal proxy without dispatching.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.pending.remove("network_settings_write");
            v.state.helper_status = Some(HelperStatus::incompatible(
                Some(crate::domain::HelperIncompatibilityReason::ManagedCoreMismatch),
                "core sha mismatch",
            ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.request_tun_toggle(true, window, cx));
    });
    cx.run_until_parked();
    assert!(
        cx.update(|window, cx| window.has_active_dialog(cx)),
        "enabling TUN with incompatible helper must open repair guidance dialog"
    );
    assert!(
        rx.try_recv().is_err(),
        "declining or before confirming pre-TUN repair must not dispatch TUN enable or helper install"
    );
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.state.helper_status =
                Some(HelperStatus::ready(verge_helper_protocol::PROTOCOL_VERSION));
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 3) System page: Open Folder / Copy Path on data dir, native file chooser import entry,
    // and Reveal in Finder / Copy Path on exported diagnostic notice.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate_to_settings_category(SettingsCategory::System, cx);
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-data-dir").is_some());
    assert!(cx.debug_bounds("open-data-dir").is_some());
    assert!(cx.debug_bounds("copy-data-dir").is_some());
    assert!(cx.debug_bounds("preview-settings-import").is_some());
    assert!(cx.debug_bounds("settings-exported-notice").is_none());
    assert!(cx.debug_bounds("reveal-exported-file").is_none());
    assert!(cx.debug_bounds("copy-exported-path").is_none());
    let baseline_reset = cx.debug_bounds("settings-reset-default").unwrap();

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let path = "/tmp/verge-settings-export.json".to_owned();
            v.state.last_diagnostic_path = Some(path.clone());
            crate::pages::settings::push_settings_exported_notification(
                v.lang(),
                "toast.settings_exported",
                path,
                window,
                cx,
            );
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("settings-exported-notice").is_none(),
        "exporting settings must not insert an inline row shifting Settings"
    );
    assert_eq!(
        cx.debug_bounds("settings-reset-default").unwrap(),
        baseline_reset
    );
    assert!(cx.debug_bounds("reveal-exported-file").is_some());
    assert!(cx.debug_bounds("copy-exported-path").is_some());

    // 4) Native file picker import path preserves trailing spaces without trimming.
    let trailing_space_path = "/tmp/verge settings export .json ";
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.preview_settings_import_path(trailing_space_path.to_owned(), cx)
                .unwrap();
        });
    });
    cx.run_until_parked();
    let mut dispatched_exact = false;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::PreviewApplicationSettingsImport { ref source })
                if source == trailing_space_path
        ) {
            dispatched_exact = true;
        }
    }
    assert!(
        dispatched_exact,
        "native file picker path must preserve trailing whitespace"
    );
}

#[gpui_kit::test]
fn sidebar_spacing_home_proxy_gap_and_helper_uninstall_entry(cx: &mut TestAppContext) {
    use crate::appearance::metrics;
    use crate::domain::{
        AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings,
        HelperStatus, NetworkSettings, ProxyEndpoint, RuntimeSettings,
    };
    use crate::pages::settings::SettingsCategory;
    use crate::ui::{CoreStatus, Page, UiRequest};
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.core_status = CoreStatus::Running;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-ui-polish-data".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.network_settings = Some(NetworkSettings::default());
            v.state.runtime_settings = Some(RuntimeSettings {
                system_proxy_services: vec!["Wi-Fi".into()],
                system_proxy_endpoint: ProxyEndpoint {
                    host: "127.0.0.1".into(),
                    port: 7897,
                },
                system_proxy_socks_endpoint: Some(ProxyEndpoint {
                    host: "127.0.0.1".into(),
                    port: 7897,
                }),
                system_proxy_unified: true,
            });
            v.state.helper_status = Some(HelperStatus::NotInstalled);
            v.sync_form_inputs(window, cx);
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx).bg(cx.theme().background)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();

    // 1) Home local proxy card: vertical gap between System Proxy and Listen Port is 14px,
    //    and network capsules stay cleanly inside home-configuration.
    let sys_proxy_row = cx
        .debug_bounds("home-system-proxy-row")
        .expect("home-system-proxy-row must render");
    let listen_port_row = cx
        .debug_bounds("home-proxy-endpoint-row")
        .expect("home-proxy-endpoint-row must render");
    let home_config = cx
        .debug_bounds("home-configuration")
        .expect("home-configuration must render");
    let net_capsules = cx
        .debug_bounds("home-network-status")
        .expect("home-network-status must render");
    let row_gap = f32::from(listen_port_row.top() - sys_proxy_row.bottom());
    assert!(
        (row_gap - 14.0).abs() <= 1.0,
        "expected ~14px gap between system proxy and listen port rows, got {row_gap}"
    );
    assert!(net_capsules.top() >= listen_port_row.bottom());
    assert!(net_capsules.bottom() <= home_config.bottom());

    // 2) Navigate to Settings -> System: verify sidebar traffic bottom inset in expanded & collapsed states.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate_to_settings_category(SettingsCategory::System, cx);
        });
    });
    cx.run_until_parked();

    let sidebar = cx.debug_bounds("verge-sidebar").unwrap();
    let traffic = cx.debug_bounds("sidebar-traffic").unwrap();
    let sparkline = cx.debug_bounds("sidebar-traffic-sparkline").unwrap();
    assert!(traffic.bottom() <= sidebar.bottom() - px(metrics::WINDOW_INSET - 0.5));
    assert!(
        f32::from(traffic.bottom() - sparkline.bottom()) >= 48.0,
        "expanded sidebar traffic must keep generous bottom breathing room below rates"
    );

    // 3) Settings -> System Privileged Helper buttons across NotInstalled / Incompatible / Ready.
    assert!(cx.debug_bounds("settings-helper").is_some());
    let install_btn = cx
        .debug_bounds("install-helper")
        .expect("NotInstalled must render install-helper");
    assert!((f32::from(install_btn.size.height) - metrics::TOOLBAR_CONTROL_HEIGHT).abs() <= 0.5);
    assert!(cx.debug_bounds("uninstall-helper").is_none());

    // Incompatible shows Install/Repair AND Uninstall side by side at uniform 28px height.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.helper_status = Some(HelperStatus::incompatible(
                Some(crate::domain::HelperIncompatibilityReason::ProtocolMismatch),
                "protocol mismatch",
            ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    let install_btn = cx
        .debug_bounds("install-helper")
        .expect("Incompatible must render install-helper");
    let uninstall_btn = cx
        .debug_bounds("uninstall-helper")
        .expect("Incompatible must render uninstall-helper alongside install-helper");
    assert!((f32::from(install_btn.size.height) - metrics::TOOLBAR_CONTROL_HEIGHT).abs() <= 0.5);
    assert!((f32::from(uninstall_btn.size.height) - metrics::TOOLBAR_CONTROL_HEIGHT).abs() <= 0.5);
    assert!(install_btn.right() <= uninstall_btn.left());

    // Ready with optional upgrade shows Upgrade (install-helper) AND Uninstall side by side.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.helper_status = Some(HelperStatus::Ready {
                protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
                helper_version: Some("0.0.9".into()),
                bundled_version: Some("0.1.0".into()),
                upgrade_available: true,
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    let upgrade_btn = cx
        .debug_bounds("install-helper")
        .expect("Ready with upgrade_available must render install-helper upgrade button");
    let uninstall_btn = cx
        .debug_bounds("uninstall-helper")
        .expect("Ready with upgrade_available must render uninstall-helper");
    assert!(upgrade_btn.right() <= uninstall_btn.left());

    // Ready hides install-helper and shows uninstall-helper; clicking opens confirmation dialog.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.helper_status =
                Some(HelperStatus::ready(verge_helper_protocol::PROTOCOL_VERSION));
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("install-helper").is_none());
    let uninstall_btn = cx
        .debug_bounds("uninstall-helper")
        .expect("Ready must render uninstall-helper");
    assert!((f32::from(uninstall_btn.size.height) - metrics::TOOLBAR_CONTROL_HEIGHT).abs() <= 0.5);

    while rx.try_recv().is_ok() {}
    cx.simulate_click(uninstall_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.update(|window, cx| window.has_active_dialog(cx)),
        "clicking uninstall-helper must open confirmation dialog"
    );
    assert!(
        rx.try_recv().is_err(),
        "UninstallHelper must not dispatch before dialog confirmation"
    );
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.dispatch_confirmed(crate::ui::UiAction::UninstallHelper, cx);
        });
    });
    cx.run_until_parked();
    let mut dispatched = Vec::new();
    while let Ok(envelope) = rx.try_recv() {
        dispatched.push(envelope.request);
    }
    assert!(
        dispatched.contains(&UiRequest::Profile(AppCommand::UninstallHelper))
            && dispatched.contains(&UiRequest::Profile(AppCommand::GetHelperStatus)),
        "confirmed UninstallHelper must dispatch UninstallHelper and GetHelperStatus, got {dispatched:?}"
    );

    // Collapsed sidebar keeps traffic strip inside bounds with matching bottom spacing.
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.toggle_sidebar(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let collapsed_sidebar = cx.debug_bounds("verge-sidebar").unwrap();
    let collapsed_traffic = cx.debug_bounds("sidebar-traffic").unwrap();
    assert!(
        collapsed_traffic.bottom() <= collapsed_sidebar.bottom() - px(metrics::WINDOW_INSET - 0.5)
    );
    assert!(
        f32::from(collapsed_traffic.size.height) >= 48.0,
        "collapsed sidebar traffic must include 16px bottom padding, got {:?}",
        collapsed_traffic.size.height
    );
}

#[gpui_kit::test]
fn system_proxy_dialog_copy_status_and_default_bypass_grouping(cx: &mut TestAppContext) {
    use crate::appearance::metrics;
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, AutoProxyState, ProxyEndpoint,
        ProxyProtocolState, SystemProxyServiceState, SystemProxyState,
    };
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx).bg(cx.theme().background)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(680.)));

    // 1. Disabled/unloaded state hides the copy button and positions default bypass preview
    // directly below the default-bypass toggle and above validate-bypass.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-proxy-dialog-test".into(),
                app_version: None,
                network_scene_status: Default::default(),
            });
            v.state.system_proxy = None;
            v.open_system_proxy_dialog(window, cx);
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-status-banner").is_some());
    assert!(
        cx.debug_bounds("proxy-copy-status-address").is_none(),
        "copy button must be hidden when system proxy has no active endpoint"
    );

    let scroll = cx.debug_bounds("system-proxy-dialog-scroll").unwrap();
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: scroll.center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-280.))),
        modifiers: Default::default(),
        touch_phase: gpui_kit::TouchPhase::Moved,
        source: gpui_kit::ScrollSource::Pointer,
    });
    cx.run_until_parked();

    let default_toggle = cx
        .debug_bounds("proxy-default-bypass")
        .expect("default bypass switch must be rendered");
    let preview = cx
        .debug_bounds("proxy-default-bypass-preview")
        .expect("default bypass preview must be rendered when enabled");
    let validate_toggle = cx
        .debug_bounds("proxy-validate-bypass")
        .expect("validate bypass switch must be rendered");
    let bypass_editor = cx
        .debug_bounds("proxy-bypass-editor")
        .expect("custom bypass editor must be rendered");
    assert!(
        default_toggle.bottom() <= preview.top()
            && preview.bottom() <= validate_toggle.top()
            && validate_toggle.bottom() <= bypass_editor.top(),
        "expected default_toggle -> preview -> validate_toggle -> editor, got default={default_toggle:?}, preview={preview:?}, validate={validate_toggle:?}, editor={bypass_editor:?}"
    );

    // Toggling default bypass off collapses the preview; toggling back on expands it.
    cx.simulate_click(default_toggle.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("proxy-default-bypass-preview").is_none(),
        "default bypass preview must collapse when switch is turned off"
    );

    let default_toggle = cx.debug_bounds("proxy-default-bypass").unwrap();
    cx.simulate_click(default_toggle.center(), Modifiers::default());
    cx.run_until_parked();
    let restored_preview = cx
        .debug_bounds("proxy-default-bypass-preview")
        .expect("default bypass preview must reappear when switch is turned back on");
    let validate_toggle = cx.debug_bounds("proxy-validate-bypass").unwrap();
    assert!(restored_preview.bottom() <= validate_toggle.top());

    // 2. Enabled manual proxy shows 28px copy button and copies host:port to clipboard.
    let manual_endpoint = ProxyEndpoint {
        host: "127.0.0.1".into(),
        port: 7897,
    };
    let manual_proto = ProxyProtocolState {
        enabled: true,
        endpoint: manual_endpoint,
    };
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.state.system_proxy = Some(SystemProxyState {
                services: vec![SystemProxyServiceState {
                    service: "Wi-Fi".into(),
                    web: manual_proto.clone(),
                    secure_web: manual_proto.clone(),
                    socks: manual_proto,
                    auto_proxy: AutoProxyState {
                        enabled: false,
                        url: None,
                    },
                    bypass: Vec::new(),
                }],
                recovery_pending: false,
            });
            v.open_system_proxy_dialog(window, cx);
        });
    });
    cx.run_until_parked();

    let banner = cx.debug_bounds("proxy-status-banner").unwrap();
    let copy_btn = cx
        .debug_bounds("proxy-copy-status-address")
        .expect("enabled manual proxy must show copy button");
    assert!(
        (f32::from(copy_btn.size.width) - metrics::TOOLBAR_CONTROL_HEIGHT).abs() <= 0.5
            && (f32::from(copy_btn.size.height) - metrics::TOOLBAR_CONTROL_HEIGHT).abs() <= 0.5,
        "copy button must be 28x28 aligned, got {:?}",
        copy_btn.size
    );
    assert!(copy_btn.right() <= banner.right());

    cx.simulate_click(copy_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("127.0.0.1:7897")
    );

    // 3. Enabled PAC proxy copies the PAC URL to clipboard.
    let off_proto = ProxyProtocolState {
        enabled: false,
        endpoint: ProxyEndpoint {
            host: String::new(),
            port: 0,
        },
    };
    cx.update(|window, cx| {
        window.close_dialog(cx);
        view.update(cx, |v, cx| {
            v.state.system_proxy = Some(SystemProxyState {
                services: vec![SystemProxyServiceState {
                    service: "Wi-Fi".into(),
                    web: off_proto.clone(),
                    secure_web: off_proto.clone(),
                    socks: off_proto,
                    auto_proxy: AutoProxyState {
                        enabled: true,
                        url: Some("http://127.0.0.1:17897/proxy.pac".into()),
                    },
                    bypass: Vec::new(),
                }],
                recovery_pending: false,
            });
            v.open_system_proxy_dialog(window, cx);
        });
    });
    cx.run_until_parked();
    let pac_copy_btn = cx
        .debug_bounds("proxy-copy-status-address")
        .expect("enabled PAC proxy must show copy button");
    cx.simulate_click(pac_copy_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("http://127.0.0.1:17897/proxy.pac")
    );
}

#[gpui_kit::test]
fn about_verge_menu_action_opens_native_dialog_after_dispatch(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    let (_, _, visual) = setup(cx);
    visual.update(|_, cx| {
        super::set_app_menus(Lang::ZhCn, cx);
        super::bind_window_actions(cx);
        cx.dispatch_action(&super::AboutVerge);
    });
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("about-verge-dialog").is_some(),
        "AboutVerge menu action must open the native About dialog without failing on window lease"
    );
    assert!(visual.debug_bounds("about-verge-author").is_some());
    assert!(visual.debug_bounds("about-verge-github").is_some());
    let close_btn = visual
        .debug_bounds("about-verge-close")
        .expect("About dialog must render a close button");
    visual.simulate_click(close_btn.center(), Modifiers::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("about-verge-dialog").is_none());
}

#[gpui_kit::test]
fn settings_topbar_github_button_and_updates_homepage_row_render(cx: &mut TestAppContext) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot};
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1100.), gpui_kit::px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Settings;
            v.settings_category = crate::pages::settings::SettingsCategory::About;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings::default(),
                data_directory: "/tmp/verge-test".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("settings-github").is_some(),
        "Settings topbar must render the GitHub icon button"
    );
    assert!(
        cx.debug_bounds("settings-about-verge-github").is_some(),
        "Settings -> About must render the Verge GitHub row"
    );
    assert!(
        cx.debug_bounds("settings-about-mihomo-github").is_none(),
        "Settings -> About must not render the Mihomo GitHub row"
    );
    assert!(
        cx.debug_bounds("settings-about-tap-github").is_none(),
        "Settings -> About must not render the Verge Tap GitHub row"
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.tap_status.binary_available = true;
            v.state.tap_status.diagnostics_capability =
                crate::tap::TapDiagnosticsCapability::Legacy;
            v.settings_category = crate::pages::settings::SettingsCategory::Core;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("settings-about-mihomo-github").is_some(),
        "Settings -> Core must render the Mihomo GitHub row"
    );
    assert!(
        cx.debug_bounds("settings-about-tap-github").is_some(),
        "Settings -> Core must render the Verge Tap GitHub row"
    );
    assert!(
        cx.debug_bounds("settings-core-geo").is_some(),
        "Settings -> Core must render the Geo data row"
    );
    assert!(
        cx.debug_bounds("settings-tap-version").is_some(),
        "Settings -> Core must render the Verge Tap version row"
    );
    assert!(
        cx.debug_bounds("settings-about-verge-github").is_none(),
        "Settings -> Core must not render the Verge GitHub row"
    );
    assert!(cx.debug_bounds("settings-mitm-capability-badge").is_none());
    assert!(cx.debug_bounds("update-tap-core").is_some());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.settings_category = crate::pages::settings::SettingsCategory::Mitm;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-mitm-capability-badge").is_some());
    assert!(cx.debug_bounds("mitm-legacy-update-tap-core").is_some());
}

#[gpui_kit::test]
fn settings_r6_reset_in_system_merged_update_row_and_export_controls(cx: &mut TestAppContext) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot};
    use crate::i18n::{Lang, tr};
    use crate::pages::settings::SettingsCategory;
    use gpui_kit::{px, size};

    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(900.)));

    let make_snapshot = || ApplicationSettingsSnapshot {
        settings: ApplicationSettings::default(),
        data_directory: "/tmp/verge-test".into(),
        app_version: Some("0.1.0".into()),
        network_scene_status: Default::default(),
    };

    // 1. About: Check Updates button is merged inside the Application Version row.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Settings;
            v.settings_category = SettingsCategory::About;
            v.state.application_settings = Some(make_snapshot());
            cx.notify();
        });
    });
    cx.run_until_parked();

    let version_row = cx
        .debug_bounds("settings-app-version")
        .expect("About page must render Application Version row");
    let check_btn = cx
        .debug_bounds("check-app-update")
        .expect("About page must render Check Updates button");
    assert!(
        check_btn.top() >= version_row.top() - px(1.)
            && check_btn.bottom() <= version_row.bottom() + px(1.),
        "Check Updates button ({check_btn:?}) must be merged inside Application Version row ({version_row:?})"
    );

    // 2. General: Reset Settings must no longer appear in General.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.settings_category = SettingsCategory::General;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-reset-default").is_none());
    assert!(cx.debug_bounds("reset-scope-Appearance").is_none());
    assert!(cx.debug_bounds("reset-scope-Network").is_none());
    assert!(cx.debug_bounds("reset-scope-System").is_none());

    // 3. System: Helper, unified Export actions, and Reset Settings all render in System.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.settings_category = SettingsCategory::System;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-helper").is_some());
    assert!(cx.debug_bounds("export-diagnostics").is_some());
    assert!(cx.debug_bounds("export-application-settings").is_some());
    assert!(cx.debug_bounds("settings-reset-default").is_some());
    assert!(cx.debug_bounds("reset-scope-Appearance").is_some());
    assert!(cx.debug_bounds("reset-scope-Network").is_some());
    assert!(cx.debug_bounds("reset-scope-System").is_some());

    // 4. Unified locale labels for Export, Back, and Choose File.
    assert_eq!(tr(Lang::ZhCn, "settings.system.diagnostics.export"), "导出");
    assert_eq!(
        tr(Lang::ZhCn, "settings.system.settings_export.button"),
        "导出"
    );
    assert_eq!(tr(Lang::En, "settings.system.diagnostics.export"), "Export");
    assert_eq!(
        tr(Lang::En, "settings.system.settings_export.button"),
        "Export"
    );
    assert_eq!(tr(Lang::ZhCn, "common.back"), "返回");
    assert_eq!(tr(Lang::En, "common.back"), "Back");
    assert_eq!(tr(Lang::ZhCn, "profiles.choose_file"), "选择本地文件…");
    assert_eq!(tr(Lang::En, "profiles.choose_file"), "Choose Local File…");
}

#[gpui_kit::test]
fn test_page_topbar_privacy_filters_add_dialog_and_route_probe_idle(cx: &mut TestAppContext) {
    use crate::domain::{
        IpEndpointInfo, OutboundIpPair, RuleEntry, RunMode, SiteProbeResult, SiteRouteKind,
    };
    use crate::pages::test::{SiteFilter, TestTab};
    use crate::ui::Page;
    use gpui_kit::{Modifiers, point, px, size};

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.mode = Some(RunMode::Rule);
            v.state.rules = vec![
                RuleEntry {
                    kind: "DOMAIN-SUFFIX".into(),
                    payload: "github.com".into(),
                    proxy: "Proxy".into(),
                    size: -1,
                },
                RuleEntry {
                    kind: "MATCH".into(),
                    payload: String::new(),
                    proxy: "DIRECT".into(),
                    size: -1,
                },
            ]
            .into();
            v.test_page.update(cx, |page, cx| {
                page.direct_outbound = Some(OutboundIpPair {
                    ipv4: Some(IpEndpointInfo {
                        ip: "203.0.113.10".into(),
                        country: Some("China".into()),
                        country_code: Some("CN".into()),
                        city: Some("Shanghai".into()),
                        isp: Some("China Telecom".into()),
                        asn: Some("AS4134".into()),
                        latency_ms: Some(18),
                        error: None,
                    }),
                    ipv6: Some(IpEndpointInfo {
                        ip: "2001:db8::1".into(),
                        country: None,
                        country_code: Some("CN".into()),
                        city: None,
                        isp: None,
                        asn: None,
                        latency_ms: Some(22),
                        error: None,
                    }),
                    error: None,
                });
                let mut github_res = SiteProbeResult::new("github");
                github_res.record_probe(Some(82), true, None, SiteRouteKind::Proxy, "Proxy".into());
                page.site_results.insert("github".into(), github_res);
                cx.notify();
            });
            v.navigate(Page::Test, cx);
        });
    });
    cx.run_until_parked();

    // 1. Full-bleed 56px topbar flush to page-content.
    let page_content = cx
        .debug_bounds("page-content")
        .expect("Page::Test must mount page-content");
    let topbar = cx
        .debug_bounds("test-topbar")
        .expect("Page::Test must mount flush test-topbar");
    assert!((topbar.left() - page_content.left()).abs() <= px(1.));
    assert!((topbar.right() - page_content.right()).abs() <= px(1.));
    assert_eq!(
        topbar.size.height,
        px(crate::appearance::metrics::FULL_BLEED_HEADER_HEIGHT),
        "test-topbar height must be 56px"
    );
    assert!(cx.debug_bounds("test-tab-overview").is_some());
    assert!(cx.debug_bounds("test-tab-route").is_some());
    assert!(cx.debug_bounds("test-retest-all").is_some());

    // 2. Privacy mask toggle and reachable count badge are removed; raw IP copy buttons
    // and all 7 official site SVG icons remain mounted.
    assert!(
        cx.debug_bounds("test-mask-ip").is_none(),
        "test-mask-ip button must be removed from topbar"
    );
    assert!(
        cx.debug_bounds("test-sites-summary").is_none(),
        "reachable count summary must be removed from site header"
    );
    assert!(
        cx.debug_bounds("test-copy-direct-v4").is_some(),
        "IPv4 copy button must mount"
    );
    assert!(
        cx.debug_bounds("test-copy-direct-v6").is_some(),
        "IPv6 copy button must mount"
    );
    for (selector, asset_path) in [
        (
            "test-site-brand-icon-builtin-cloudflare",
            "icons/sites/cloudflare.svg",
        ),
        (
            "test-site-brand-icon-builtin-github",
            "icons/sites/github.svg",
        ),
        (
            "test-site-brand-icon-builtin-google",
            "icons/sites/google.svg",
        ),
        (
            "test-site-brand-icon-builtin-youtube",
            "icons/sites/youtube.svg",
        ),
        (
            "test-site-brand-icon-builtin-apple",
            "icons/sites/apple.svg",
        ),
        (
            "test-site-brand-icon-builtin-openai",
            "icons/sites/openai.svg",
        ),
        (
            "test-site-brand-icon-builtin-claude",
            "icons/sites/claude.svg",
        ),
        ("test-site-brand-icon-builtin-meta", "icons/sites/meta.svg"),
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "official brand SVG badge must mount for {selector}"
        );
        let loaded = gpui_kit::AssetSource::load(&crate::assets::Assets, asset_path)
            .expect("site SVG asset load must succeed");
        assert!(
            loaded
                .as_deref()
                .is_some_and(|bytes| bytes.windows(4).any(|window| window == b"<svg")),
            "official SVG asset must load cleanly: {asset_path}"
        );
    }

    // 3. Route filter pills (Proxy / Direct / Custom / All).
    for (selector, expected) in [
        ("test-filter-proxy", SiteFilter::Proxy),
        ("test-filter-direct", SiteFilter::Direct),
        ("test-filter-custom", SiteFilter::Custom),
        ("test-filter-all", SiteFilter::All),
    ] {
        let pill = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing site filter pill {selector}"));
        cx.simulate_click(pill.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_entity(&view, |v, cx| v.test_page.read(cx).site_filter),
            expected,
            "clicking {selector} must select {expected:?}"
        );
    }

    // 4. "+ Add Site" opens native dialog and closes cleanly on Cancel.
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    let add_btn = cx
        .debug_bounds("test-add-site")
        .expect("test-add-site button must render on Overview tab");
    cx.simulate_click(add_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.update(|window, cx| window.has_active_dialog(cx)),
        "clicking test-add-site must open native dialog"
    );
    assert!(
        cx.debug_bounds("test-add-site-confirm").is_some(),
        "Add Custom Site dialog must render confirm button"
    );
    let cancel_btn = cx
        .debug_bounds("test-add-site-cancel")
        .expect("Add Custom Site dialog must render cancel button");
    cx.simulate_click(cancel_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        !cx.update(|window, cx| window.has_active_dialog(cx)),
        "clicking cancel must close Add Custom Site dialog"
    );

    // 5. Switch to "Route Probe" tab and verify clean render + 0 idle frame scheduling.
    let route_tab = cx
        .debug_bounds("test-tab-route")
        .expect("test-tab-route tab button must render");
    cx.simulate_click(route_tab.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, cx| v.test_page.read(cx).active_tab),
        TestTab::RouteProbe
    );
    let route_input = cx
        .debug_bounds("test-route-probe-input")
        .expect("Route Probe tab must render probe input");
    let route_run = cx
        .debug_bounds("test-route-probe-run")
        .expect("Route Probe tab must render probe run button");
    assert!(
        (route_input.size.height - route_run.size.height).abs() <= px(1.),
        "Route Probe input height ({:?}) must match run button height ({:?})",
        route_input.size.height,
        route_run.size.height
    );
    assert!(
        cx.debug_bounds("test-add-site").is_none(),
        "Overview-only site section must unmount on Route Probe tab"
    );

    // Move pointer off interactive buttons and drain any one-shot hover/focus callbacks.
    cx.simulate_mouse_move(point(px(0.), px(0.)), None, Modifiers::default());
    cx.run_until_parked();
    let icons = cx.read_entity(&view, |v, _| v.kubai_icons.clone());
    for _ in 0..8 {
        let frames = cx.update(|window, app| {
            icons.update(app, |icons, _| icons.advance_test_clock_ms(200.0));
            window.simulate_next_frame(app)
        });
        cx.run_until_parked();
        if frames == 0 {
            break;
        }
    }
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "idle Page::Test Route Probe tab must schedule 0 frames"
    );
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "idle Page::Test Route Probe tab must remain at 0 frames on consecutive ticks"
    );
}

#[gpui_kit::test]
fn test_page_generations_prevent_overwrite_invalidate_on_switch_and_refresh_routes(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        NetworkSettings, ProfileId, ProxyGroup, ProxySnapshot, RuleEntry, RunMode, SiteRouteKind,
    };
    use crate::network_test::SingleSiteProbeSample;
    use crate::ui::Page;
    use std::sync::Arc;

    let (_, holder, cx) = setup(cx);
    let view = holder.borrow().clone().unwrap();

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.selected_profile = Some(ProfileId::parse("profile-a").unwrap());
            v.state.mode = Some(RunMode::Rule);
            v.state.network_settings = Some(NetworkSettings {
                tun_enabled: true,
                dns_enabled: true,
                ipv6_enabled: false,
            });
            v.navigate(Page::Test, cx);
        });
    });
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("test-direct-tun-subtitle").is_some(),
        "TUN enabled must show honest TUN routing notice on Direct Outbound column"
    );

    // 1. Bulk vs single-site independent generation: newer single-site retest must never be
    // overwritten by stale bulk sample or cleared by bulk batch cleanup.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.test_page.update(cx, |page, _| {
                page.batch_sites_probing = true;
                let bulk_gen = 0;
                let github_bulk_gen = page.next_site_gen("builtin-github");
                let google_bulk_gen = page.next_site_gen("builtin-google");
                page.in_flight_sites.insert("builtin-github".into());
                page.in_flight_sites.insert("builtin-google".into());

                // Single-site probe starts for github with a higher site_gen.
                let github_single_gen = page.next_site_gen("builtin-github");
                assert!(github_single_gen > github_bulk_gen);

                // Stale bulk sample for github arrives -> must be dropped.
                let stale_applied = page.apply_site_sample_if_current(
                    SingleSiteProbeSample {
                        site_id: "builtin-github".into(),
                        latency_ms: Some(999),
                        ok: true,
                        error: None,
                        route_kind: SiteRouteKind::Unknown,
                        route_label: String::new(),
                    },
                    github_bulk_gen,
                );
                assert!(!stale_applied);
                assert!(page.in_flight_sites.contains("builtin-github"));

                // Bulk finishes google and cleans up -> must NOT clear github's in_flight state.
                assert!(page.apply_site_sample_if_current(
                    SingleSiteProbeSample {
                        site_id: "builtin-google".into(),
                        latency_ms: Some(55),
                        ok: true,
                        error: None,
                        route_kind: SiteRouteKind::Unknown,
                        route_label: String::new(),
                    },
                    google_bulk_gen,
                ));
                assert!(page.finish_bulk_batch_if_current(
                    bulk_gen,
                    &[
                        ("builtin-github".into(), github_bulk_gen),
                        ("builtin-google".into(), google_bulk_gen),
                    ],
                ));
                assert!(!page.batch_sites_probing);
                assert!(
                    page.in_flight_sites.contains("builtin-github"),
                    "bulk completion must not clear a newer single-site probe in flight"
                );

                // Fresh single-site sample lands cleanly.
                assert!(page.apply_site_sample_if_current(
                    SingleSiteProbeSample {
                        site_id: "builtin-github".into(),
                        latency_ms: Some(42),
                        ok: true,
                        error: None,
                        route_kind: SiteRouteKind::Unknown,
                        route_label: String::new(),
                    },
                    github_single_gen,
                ));
                assert!(!page.in_flight_sites.contains("builtin-github"));
                assert_eq!(
                    page.site_results
                        .get("builtin-github")
                        .and_then(|res| res.latest_ms),
                    Some(42)
                );
            });
        });
    });

    // 2. Async rules & proxies arrival refreshes cached site route labels without locking stale Unknown.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.rules = vec![
                RuleEntry {
                    kind: "DOMAIN-SUFFIX".into(),
                    payload: "github.com".into(),
                    proxy: "Proxy".into(),
                    size: -1,
                },
                RuleEntry {
                    kind: "RULE-SET".into(),
                    payload: "google".into(),
                    proxy: "Proxy".into(),
                    size: 100,
                },
                RuleEntry {
                    kind: "MATCH".into(),
                    payload: String::new(),
                    proxy: "DIRECT".into(),
                    size: -1,
                },
            ]
            .into();
            v.state.rules_revision += 1;
            v.state.proxies = Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Tokyo-01".into()),
                    members: vec!["Tokyo-01".into(), "Singapore-01".into()],
                }],
                proxies: Default::default(),
            });
            v.state.proxy_revision += 1;
            v.state.proxy_topology_revision += 1;
            v.sync_proxies(cx);
        });
    });
    cx.run_until_parked();

    cx.read_entity(&view, |v, cx| {
        let page = v.test_page.read(cx);
        let gh = page.site_results.get("builtin-github").unwrap();
        assert_eq!(gh.route_kind, SiteRouteKind::Proxy);
        assert_eq!(gh.route_label, "Tokyo-01");
        let google = page.site_results.get("builtin-google").unwrap();
        assert_eq!(google.route_kind, SiteRouteKind::Rule);
    });

    // 3. Switching active profile, mode, or proxy selection invalidates in-flight probes.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.test_page.update(cx, |page, _| {
                page.direct_probing = true;
                page.route_probing = true;
                page.in_flight_sites.insert("builtin-github".into());
            });
            v.state.page = Page::Home;
            v.state.proxy_revision += 1;
            v.sync_proxies(cx);
            assert!(v.test_page.read(cx).direct_probing);
            v.state.mode = Some(RunMode::Direct);
            v.sync_proxies(cx);
        });
    });
    cx.read_entity(&view, |v, cx| {
        let page = v.test_page.read(cx);
        assert!(!page.direct_probing);
        assert!(!page.route_probing);
        assert!(page.in_flight_sites.is_empty());
        let gh = page.site_results.get("builtin-github").unwrap();
        assert_eq!(gh.route_kind, SiteRouteKind::Direct);
        assert_eq!(gh.route_label, "DIRECT");
    });
}

#[gpui_kit::test]
fn global_error_overlay_never_shifts_overview_layout_and_startup_probes_do_not_flash(
    cx: &mut TestAppContext,
) {
    use crate::{
        domain::{AppError, ErrorCode, ProfileId, RuntimeCommand},
        ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.), gpui_kit::px(700.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state.selected_profile = Some(ProfileId::parse("daily").unwrap());
            v.refresh_after_connect(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let initial_header = cx.debug_bounds("page-header").unwrap();
    let initial_body = cx.debug_bounds("home-body").unwrap();

    // 1. A transient failure on an initial connect-refresh probe must not flash a red banner.
    let startup_mode = rx
        .try_iter()
        .find(|env| env.request == UiRequest::Runtime(RuntimeCommand::GetMode))
        .expect("refresh_after_connect should dispatch GetMode");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .apply_response_envelope(UiResponseEnvelope::for_request(
                    &startup_mode,
                    UiResponse::Runtime {
                        request: RuntimeCommand::GetMode,
                        result: Err(AppError::new(ErrorCode::CoreUnavailable, "core warming up")),
                    },
                ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| v.state.last_error.is_none()));
    assert!(cx.debug_bounds("global-operation-error-overlay").is_none());
    assert_eq!(cx.debug_bounds("page-header").unwrap(), initial_header);
    assert_eq!(cx.debug_bounds("home-body").unwrap(), initial_body);

    // 2. Even when a real write failure sets last_error, the floating error overlay must not push
    //    the page header or body downward.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.set_error(AppError::new(
                ErrorCode::PlatformFailed,
                "system proxy write failed",
            ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("global-operation-error-overlay").is_some());
    assert_eq!(
        cx.debug_bounds("page-header").unwrap(),
        initial_header,
        "floating global error overlay must not displace page-header"
    );
    assert_eq!(
        cx.debug_bounds("home-body").unwrap(),
        initial_body,
        "floating global error overlay must not displace home-body"
    );
}

#[gpui_kit::test]
fn core_checks_only_install_the_reviewed_version_after_explicit_click(cx: &mut TestAppContext) {
    use crate::{
        domain::*,
        pages::settings::SettingsCategory,
        ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
    };
    use gpui_kit::{Modifiers, px, size};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::Core;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    auto_update_checks: crate::domain::AutomaticChecks {
                        app: false,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                data_directory: "/tmp/verge-test".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.check_enabled_updates(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    let target = UpdateTarget::Mihomo;
    for (automatic, button) in [
        (true, None),
        (false, Some("cancel-update")),
        (false, Some("install-update")),
    ] {
        if automatic {
            let toggle = cx.debug_bounds("auto-check-mihomo").unwrap();
            cx.simulate_click(toggle.center(), Modifiers::default());
            cx.run_until_parked();
            let save = rx.try_recv().unwrap();
            let UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings }) =
                &save.request
            else {
                panic!("Checking for updates must be opt-in");
            };
            assert!(settings.auto_update_checks.mihomo);
            assert!(!settings.auto_update_checks.app && !settings.auto_update_checks.tap);
            let read = rx.try_recv().unwrap();
            assert_eq!(
                read.request,
                UiRequest::Profile(AppCommand::GetApplicationSettings)
            );
            assert!(rx.try_recv().is_err());
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    let mut snapshot = v.state.application_settings.clone().unwrap();
                    snapshot.settings = settings.clone();
                    for request in [&save, &read] {
                        let UiRequest::Profile(command) = &request.request else {
                            unreachable!()
                        };
                        v.state
                            .apply_response_envelope(UiResponseEnvelope::for_request(
                                request,
                                UiResponse::Profile {
                                    request: command.clone(),
                                    result: Ok(AppCommandResult {
                                        output: AppCommandOutput::ApplicationSettings(Box::new(
                                            snapshot.clone(),
                                        )),
                                        summary: String::new(),
                                    }),
                                },
                            ));
                    }
                    v.check_enabled_updates(cx);
                    v.check_enabled_updates(cx);
                })
            });
        } else {
            let check = cx.debug_bounds("update-mihomo").unwrap();
            cx.simulate_click(check.center(), Modifiers::default());
        }
        cx.run_until_parked();
        let request = rx.try_recv().expect("one metadata check");
        assert_eq!(
            request.request,
            UiRequest::Profile(AppCommand::CheckUpdate { target })
        );
        assert!(request.context.approval.is_none());
        assert!(rx.try_recv().is_err());
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.automatic_checks.remove(&target).is_some(), automatic);
                v.state
                    .apply_response_envelope(UiResponseEnvelope::for_request(
                        &request,
                        UiResponse::Profile {
                            request: AppCommand::CheckUpdate { target },
                            result: Ok(AppCommandResult {
                                output: AppCommandOutput::UpdateChecked(Some(AppUpdateStatus {
                                    current_version: Some("1.0.0".into()),
                                    latest_version: "2.0.0".into(),
                                    update_available: true,
                                    asset_url: String::new(),
                                    release_notes: Some(
                                        "## Changes\n\n- **Fixes** for `rules`\n\n".repeat(100),
                                    ),
                                })),
                                summary: String::new(),
                            }),
                        },
                    ));
                v.update_check_finished(target, automatic, window, cx);
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("update-release-notes").is_some(),
            !automatic
        );
        assert!(rx.try_recv().is_err());
        if automatic {
            assert_eq!(cx.update(|window, cx| window.notifications(cx).len()), 1);
        }
        if let Some(button) = button {
            let bounds = cx.debug_bounds(button).unwrap();
            assert!(bounds.bottom() <= px(720.));
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.run_until_parked();
            assert!(cx.debug_bounds("update-release-notes").is_none());
            if button == "install-update" {
                let install = rx.try_recv().unwrap();
                assert_eq!(
                    install.request,
                    UiRequest::Profile(AppCommand::UpdateMihomo {
                        version: "2.0.0".into()
                    })
                );
                assert!(install.context.approval.is_some());
            }
            assert!(rx.try_recv().is_err());
        }
    }
}

#[gpui_kit::test]
fn manual_update_feedback_never_inserts_settings_rows(cx: &mut TestAppContext) {
    use crate::{domain::*, pages::settings::SettingsCategory, ui::Page};
    use gpui_kit::{Modifiers, px, size};
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(900.)));
    for (target, category, selector) in [
        (UpdateTarget::App, SettingsCategory::About, "auto-check-app"),
        (
            UpdateTarget::Mihomo,
            SettingsCategory::Core,
            "auto-check-mihomo",
        ),
        (UpdateTarget::Tap, SettingsCategory::Core, "auto-check-tap"),
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Settings;
                v.settings_category = category;
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings::default(),
                    data_directory: "/tmp/verge-test".into(),
                    app_version: Some("1.0.0".into()),
                    network_scene_status: Default::default(),
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        let before = cx.debug_bounds(selector).unwrap();
        for release in [None, Some("1.0.0"), Some("2.0.0")] {
            let newer = release == Some("2.0.0");
            cx.update(|window, cx| window.clear_notifications(cx));
            // GPUI retains dismissed notifications through their 200 ms exit.
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(250));
            cx.run_until_parked();
            cx.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.state.apply_profile(
                        &AppCommand::CheckUpdate { target },
                        AppCommandResult {
                            output: AppCommandOutput::UpdateChecked(release.map(|version| {
                                AppUpdateStatus {
                                    current_version: Some("1.0.0".into()),
                                    latest_version: version.into(),
                                    update_available: newer,
                                    asset_url: String::new(),
                                    release_notes: None,
                                }
                            })),
                            summary: String::new(),
                        },
                    );
                    v.update_check_finished(target, false, window, cx);
                    cx.notify();
                })
            });
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("update-release-notes").is_some(), newer);
            assert_eq!(
                cx.update(|w, cx| w.notifications(cx).len()),
                usize::from(!newer)
            );
            if newer {
                let cancel = cx.debug_bounds("cancel-update").unwrap();
                cx.simulate_click(cancel.center(), Modifiers::default());
                cx.run_until_parked();
            }
            assert_eq!(
                cx.debug_bounds(selector),
                Some(before),
                "{target:?} {release:?}"
            );
            assert!(
                rx.try_recv().is_err(),
                "Checking or cancelling must not install"
            );
        }
    }
}

#[gpui_kit::test]
fn clicking_update_notification_opens_dialog_without_reentrant_panic(cx: &mut TestAppContext) {
    use crate::{domain::*, pages::settings::SettingsCategory, ui::Page};
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::{Modifiers, point, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::Core;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    auto_update_checks: crate::domain::AutomaticChecks {
                        tap: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                data_directory: "/tmp/verge-test".into(),
                app_version: Some("0.2.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.apply_profile(
                &AppCommand::CheckUpdate {
                    target: UpdateTarget::Tap,
                },
                AppCommandResult {
                    output: AppCommandOutput::UpdateChecked(Some(AppUpdateStatus {
                        current_version: Some("0.1.0".into()),
                        latest_version: "0.1.1".into(),
                        update_available: true,
                        asset_url: String::new(),
                        release_notes: Some("## Fixes\n\n- SNI handling".into()),
                    })),
                    summary: String::new(),
                },
            );
            v.update_check_finished(UpdateTarget::Tap, true, window, cx);
            cx.notify();
        });
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(450));
    cx.run_until_parked();

    assert_eq!(cx.update(|window, cx| window.notifications(cx).len()), 1);
    assert!(cx.debug_bounds("update-release-notes").is_none());

    let click_pos = cx.update(|window, cx| {
        let settings = &cx.theme().notification;
        point(
            window.viewport_size().width - settings.margins.right - settings.width / 2.,
            settings.margins.top + px(24.),
        )
    });
    cx.simulate_click(click_pos, Modifiers::default());
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("update-release-notes").is_some(),
        "clicking an update notification must open the update review dialog"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(250));
    cx.run_until_parked();
    assert!(
        cx.update(|window, cx| window.notifications(cx).is_empty()),
        "clicking an update notification must dismiss the toast"
    );

    let cancel = cx.debug_bounds("cancel-update").unwrap();
    cx.simulate_click(cancel.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("update-release-notes").is_none());
    assert!(rx.try_recv().is_err());
}

#[gpui_kit::test]
fn settings_network_log_limit_and_tun_helper_regressions(cx: &mut TestAppContext) {
    use crate::domain::{
        AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings,
        HelperStatus, NetworkSettings,
    };
    use crate::pages::settings::SettingsCategory;
    use crate::ui::{Page, UiRequest};
    use gpui_kit::component::input::InputEvent;
    use gpui_kit::{Modifiers, px, size};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: ViewHolder = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = Page::Settings;
            v.settings_category = SettingsCategory::General;
            v.state.application_settings = Some(ApplicationSettingsSnapshot {
                settings: ApplicationSettings {
                    language: "zh-CN".into(),
                    ..ApplicationSettings::default()
                },
                data_directory: "/tmp/verge-network-test".into(),
                app_version: Some("0.1.0".into()),
                network_scene_status: Default::default(),
            });
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.network_settings = Some(NetworkSettings {
                tun_enabled: false,
                ..NetworkSettings::default()
            });
            v.state.helper_status = Some(HelperStatus::NotInstalled);
            v.sync_form_inputs(window, cx);
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx).bg(cx.theme().background)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(720.)));
    cx.run_until_parked();

    // 1) General no longer renders Log Buffer.
    assert!(cx.debug_bounds("settings-general").is_some());
    assert!(cx.debug_bounds("settings-network-log-limit").is_none());
    assert!(cx.debug_bounds("settings-log-limit").is_none());

    // 2) Network renders Log Buffer directly below Log Level and directly before External Controller.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate_to_settings_category(SettingsCategory::Network, cx);
        });
    });
    cx.run_until_parked();
    let log_level_row = cx
        .debug_bounds("settings-network-log-level")
        .expect("Network renders Log Level row");
    let log_limit_row = cx
        .debug_bounds("settings-network-log-limit")
        .expect("Network renders Log Buffer row");
    let controller_row = cx
        .debug_bounds("settings-network-controller")
        .expect("Network renders External Controller row");
    let log_limit_input = cx
        .debug_bounds("settings-log-limit")
        .expect("Network renders 112px Log Buffer NumberInput");
    assert!(
        log_level_row.bottom() <= log_limit_row.top()
            && (log_limit_row.top() - log_level_row.bottom()).abs() <= px(1.)
            && log_limit_row.bottom() <= controller_row.top()
            && (controller_row.top() - log_limit_row.bottom()).abs() <= px(1.),
        "Log Buffer must sit directly below Log Level and before External Controller: log_level={log_level_row:?}, log_limit={log_limit_row:?}, controller={controller_row:?}"
    );
    assert!(
        log_limit_input.top() >= log_limit_row.top()
            && log_limit_input.bottom() <= log_limit_row.bottom()
            && (log_limit_input.size.width - px(112.)).abs() <= px(0.5)
            && (log_limit_input.size.height
                - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
            .abs()
                <= px(0.5),
        "Log Buffer NumberInput must remain 112px x 28px inside its row: row={log_limit_row:?}, input={log_limit_input:?}"
    );

    // 3) TUN row without Helper places gear on the left and Install Helper on the right,
    //    preserving click dispatch, pending loading/disabled guards, and dialog opening.
    let tun_row = cx
        .debug_bounds("settings-network-tun")
        .expect("TUN row must render");
    let tun_gear = cx
        .debug_bounds("settings-tun-configure")
        .expect("TUN gear button must render");
    let install_btn = cx
        .debug_bounds("network-install-helper")
        .expect("Install Helper button must render when helper is NotInstalled");
    assert!(
        tun_gear.top() >= tun_row.top()
            && tun_gear.bottom() <= tun_row.bottom()
            && install_btn.top() >= tun_row.top()
            && install_btn.bottom() <= tun_row.bottom()
            && tun_gear.right() <= install_btn.left(),
        "TUN gear must sit left of Install Helper inside TUN row: row={tun_row:?}, gear={tun_gear:?}, install={install_btn:?}"
    );
    cx.simulate_click(install_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let mut install_dispatches = 0;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::InstallHelper)
        ) {
            install_dispatches += 1;
        }
    }
    assert_eq!(
        install_dispatches, 1,
        "clicking Install Helper must dispatch InstallHelper once"
    );
    assert!(
        cx.read_entity(&view, |v, _| v.is_pending(&["helper_write"])),
        "InstallHelper dispatch must mark helper_write pending for loading/disabled guard"
    );
    let loading_install_btn = cx.debug_bounds("network-install-helper").unwrap();
    cx.simulate_click(loading_install_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "disabled/loading Install Helper button must ignore clicks while helper_write is pending"
    );

    // While core_network_write is pending, both TUN gear and Install Helper stay disabled.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.pending.remove("helper_write");
            v.state.pending.insert("core_network_write");
            cx.notify();
        });
    });
    cx.run_until_parked();
    let tun_gear = cx.debug_bounds("settings-tun-configure").unwrap();
    let install_btn = cx.debug_bounds("network-install-helper").unwrap();
    cx.simulate_click(install_btn.center(), Modifiers::default());
    cx.simulate_click(tun_gear.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(
        cx.debug_bounds("tun-dialog-helper-section").is_none(),
        "disabled TUN gear button must not open dialog while core_network_write is pending"
    );

    // Once idle, clicking the left-side TUN gear button opens the TUN settings dialog.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.pending.remove("core_network_write");
            cx.notify();
        });
    });
    cx.run_until_parked();
    let tun_gear = cx.debug_bounds("settings-tun-configure").unwrap();
    cx.simulate_click(tun_gear.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("tun-dialog-helper-section").is_some(),
        "clicking TUN gear button must open TUN settings dialog"
    );
    cx.update(|window, cx| window.close_dialog(cx));
    cx.run_until_parked();

    // 4) Search attribution: Log Buffer matches Network only (zh-CN & en).
    cx.update(|window, cx| {
        let search = view.read(cx).settings_search.clone();
        search.update(cx, |input, cx| input.set_value("日志缓冲", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-general").is_none());
    assert!(cx.debug_bounds("settings-network").is_some());
    assert!(cx.debug_bounds("settings-network-category-badge").is_some());
    assert!(cx.debug_bounds("settings-log-limit").is_some());

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            if let Some(snapshot) = v.state.application_settings.as_mut() {
                snapshot.settings.language = "en".into();
            }
            cx.notify();
        });
        let search = view.read(cx).settings_search.clone();
        search.update(cx, |input, cx| input.set_value("Log Buffer", window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-general").is_none());
    assert!(cx.debug_bounds("settings-network").is_some());
    assert!(cx.debug_bounds("settings-network-category-badge").is_some());
    assert!(cx.debug_bounds("settings-log-limit").is_some());

    // 5) Without an active profile / core network settings, Log Buffer stays searchable under
    //    Network, remains visible in Network, enforces 100..=5000, and persists via ApplicationSettings.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.core_network_settings = None;
            v.state.runtime_settings = None;
            v.state.network_settings = None;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-general").is_none());
    assert!(cx.debug_bounds("settings-network").is_some());
    assert!(cx.debug_bounds("settings-network-category-badge").is_some());
    assert!(cx.debug_bounds("settings-log-limit").is_some());

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate_to_settings_category(SettingsCategory::Network, cx);
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-network-log-limit").is_some());
    let no_profile_limit = cx
        .debug_bounds("settings-log-limit")
        .expect("Log Buffer must remain visible and editable without an active profile");
    assert!((no_profile_limit.size.width - px(112.)).abs() <= px(0.5));
    // Navigating to Network queues read-only refreshes before the edit.
    for request in rx.try_iter() {
        assert!(!matches!(
            request.request,
            UiRequest::Profile(AppCommand::UpdateApplicationSettings { .. })
        ));
    }

    cx.update(|window, cx| {
        view.read(cx).log_limit.clone().update(cx, |input, cx| {
            input.set_value("5001", window, cx);
            cx.emit(InputEvent::Blur);
        });
    });
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "out-of-range log limit (> 5000) must not dispatch UpdateApplicationSettings"
    );
    assert_eq!(
        cx.read_entity(&view, |v, cx| v.log_limit.read(cx).value().to_string()),
        ApplicationSettings::default().log_limit.to_string(),
        "invalid log limit must revert to current application setting"
    );

    cx.update(|window, cx| {
        view.read(cx).log_limit.clone().update(cx, |input, cx| {
            input.set_value("1200", window, cx);
            cx.emit(InputEvent::Blur);
        });
    });
    cx.run_until_parked();
    assert!(
        matches!(
            rx.try_recv().unwrap().request,
            UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings })
                if settings.log_limit == 1200
        ),
        "editing Log Buffer without an active profile must persist via UpdateApplicationSettings"
    );
}

#[gpui_kit::test]
fn tun_failure_banner_persists_across_pages_copies_redacted_diagnostics_and_dismisses(
    cx: &mut TestAppContext,
) {
    use crate::{
        domain::{
            AppCommand, ApplicationSettings, ApplicationSettingsSnapshot, NetworkSettings,
            TunFailureAlert, TunFailureReason,
        },
        i18n::{Lang, tr},
        ipc::InitialSnapshot,
        ui::{Page, UiRequest},
        view::format_tun_alert_summary,
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.), gpui_kit::px(700.)));

    let diagnostics = concat!(
        "Verge TUN Recovery Failure Diagnostics (Redacted)\n",
        "reason: managed_core_exited\n",
        "recovery_attempts: 3 (backoff_seconds: 1, 3, 5)\n",
        "traffic_notice: TUN stopped after automatic recovery failed; system traffic may go direct (no Kill Switch).\n",
    )
    .to_owned();
    let alert = TunFailureAlert {
        id: 42,
        reason: TunFailureReason::ManagedCoreExited,
        initial_detail: "TUN-managed Mihomo core exited with code 1".into(),
        last_error: "Elevated Mihomo core exited before becoming healthy".into(),
        attempts: 3,
        backoff_seconds: vec![1, 3, 5],
        occurred_at: 1_735_280_000,
        diagnostics: diagnostics.clone(),
    };

    // Bilingual summary & suggestion formatting cover both zh-CN and en.
    let zh_summary = format_tun_alert_summary(Lang::ZhCn, &alert);
    let en_summary = format_tun_alert_summary(Lang::En, &alert);
    assert!(zh_summary.contains("TUN 托管内核异常退出"));
    assert!(zh_summary.contains("3"));
    assert!(zh_summary.contains("直连"));
    assert!(en_summary.contains("TUN-managed Mihomo core exited unexpectedly"));
    assert!(en_summary.contains("3"));
    assert!(en_summary.contains("direct"));
    assert!(!tr(Lang::ZhCn, alert.reason.suggestion_key()).is_empty());
    assert!(!tr(Lang::En, alert.reason.suggestion_key()).is_empty());

    // Establish baseline Home bounds before hydrating TUN failure alert.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let baseline_topbar = cx.debug_bounds("home-topbar").unwrap();
    let baseline_body = cx.debug_bounds("home-body").unwrap();

    // Hydrate via InitialSnapshot (simulating opening the GUI after recovery already failed).
    let initial = InitialSnapshot {
        application_settings: ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                language: "zh-CN".into(),
                ..Default::default()
            },
            data_directory: "/tmp/verge".into(),
            app_version: None,
            network_scene_status: Default::default(),
        },
        tun_failure_alert: Some(alert),
        ..Default::default()
    };
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.state.network_settings = Some(NetworkSettings {
                tun_enabled: false,
                dns_enabled: true,
                ipv6_enabled: false,
            });
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let pane = cx.debug_bounds("content-pane").unwrap();
    let banner = cx
        .debug_bounds("tun-failure-banner")
        .expect("persistent TUN failure banner must be visible on Home");
    let topbar = cx.debug_bounds("home-topbar").unwrap();
    let body = cx.debug_bounds("home-body").unwrap();
    // Zero layout shift: Home topbar and body keep exact same bounds.
    assert_eq!(topbar, baseline_topbar);
    assert_eq!(body, baseline_body);
    assert_eq!(topbar.top(), pane.top() + gpui_kit::px(1.));
    assert!((pane.right() - banner.right() - gpui_kit::px(16.)).abs() <= gpui_kit::px(2.));
    assert!((pane.bottom() - banner.bottom() - gpui_kit::px(16.)).abs() <= gpui_kit::px(2.));

    // Reconnecting while a persistent TUN failure is present stacks inside the floating overlay
    // with zero layout shift on Home topbar or body.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connection_notice = Some(tr(Lang::ZhCn, "connection.reconnecting").into());
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("home-topbar").unwrap(), baseline_topbar);
    assert_eq!(cx.debug_bounds("home-body").unwrap(), baseline_body);
    let notice = cx.debug_bounds("daemon-connection-notice").unwrap();
    let banner = cx.debug_bounds("tun-failure-banner").unwrap();
    assert!(notice.top() >= pane.top());
    assert!(banner.top() >= notice.bottom());
    assert!((pane.right() - notice.right() - gpui_kit::px(16.)).abs() <= gpui_kit::px(2.));
    assert!((pane.bottom() - banner.bottom() - gpui_kit::px(16.)).abs() <= gpui_kit::px(2.));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connection_notice = None;
            cx.notify();
        });
    });

    // Banner persists across page navigation (Home -> Proxies -> Settings).
    for page in [Page::Proxies, Page::Settings, Page::Home] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.navigate(page, cx);
            });
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("tun-failure-banner").is_some(),
            "TUN failure banner must persist on {page:?}"
        );
    }

    // Clicking "Copy Diagnostics" writes the redacted diagnostics to clipboard.
    let copy_btn = cx
        .debug_bounds("tun-alert-copy-diagnostics")
        .expect("copy diagnostics button");
    cx.simulate_click(copy_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let copied = cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(diagnostics.as_str()));

    // Clicking "Dismiss" clears the banner and dispatches DismissTunFailureAlert to daemon.
    let dismiss_btn = cx
        .debug_bounds("tun-alert-dismiss")
        .expect("dismiss button");
    cx.simulate_click(dismiss_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("tun-failure-banner").is_none());
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(
        dispatched
            .iter()
            .any(|env| env.request == UiRequest::Profile(AppCommand::DismissTunFailureAlert)),
        "dismissing banner must notify daemon to clear persistent alert"
    );
}

#[gpui_kit::test]
fn unknown_linux_desktop_disables_system_proxy_and_offers_copy_and_tun_guidance(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, CoreNetworkSettings, DesktopCapabilities,
        DesktopEnvironmentKind, NetworkSettings, ProxyEndpoint, RuntimeSettings,
        SystemProxyCommand,
    };
    use crate::ipc::InitialSnapshot;
    use crate::ui::{Page, UiRequest};

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.), gpui_kit::px(760.)));
    let unknown_desktop = DesktopCapabilities {
        system_proxy_supported: false,
        desktop_kind: DesktopEnvironmentKind::Unknown,
        detected_desktop: Some("Hyprland".into()),
        global_hotkey_uses_portal: true,
    };
    let runtime = RuntimeSettings {
        system_proxy_services: vec!["Default".into()],
        system_proxy_endpoint: ProxyEndpoint {
            host: "127.0.0.1".into(),
            port: 7897,
        },
        system_proxy_socks_endpoint: Some(ProxyEndpoint {
            host: "127.0.0.1".into(),
            port: 7897,
        }),
        system_proxy_unified: true,
    };
    let initial = InitialSnapshot {
        application_settings: ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                language: "en".into(),
                ..Default::default()
            },
            data_directory: "/tmp/verge".into(),
            app_version: None,
            network_scene_status: Default::default(),
        },
        runtime_settings: Some(runtime),
        desktop_capabilities: unknown_desktop,
        ..Default::default()
    };

    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.state.core_network_settings = Some(CoreNetworkSettings::default());
            v.state.network_settings = Some(NetworkSettings {
                tun_enabled: false,
                dns_enabled: true,
                ipv6_enabled: false,
            });
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Home page shows degraded guidance and provides copy address / copy env / Use TUN.
    assert!(cx.debug_bounds("home-system-proxy-unsupported").is_some());

    let copy_addr = cx
        .debug_bounds("home-unsupported-copy-address")
        .expect("home copy address button");
    cx.simulate_click(copy_addr.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let copied = cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("127.0.0.1:7897"));

    let copy_env = cx
        .debug_bounds("home-unsupported-copy-env")
        .expect("home copy command button");
    cx.simulate_click(copy_env.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let copied = cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()));
    let posix = "export https_proxy=http://127.0.0.1:7897 http_proxy=http://127.0.0.1:7897 all_proxy=socks5://127.0.0.1:7897";
    assert_eq!(
        copied.as_deref(),
        Some(if cfg!(windows) {
            "$env:https_proxy='http://127.0.0.1:7897'; $env:http_proxy='http://127.0.0.1:7897'; $env:all_proxy='socks5://127.0.0.1:7897'"
        } else {
            posix
        })
    );

    cx.simulate_click(
        copy_env.center(),
        gpui_kit::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    cx.run_until_parked();
    let copied = cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(posix));

    // Clicking "Use TUN" navigates directly to Settings -> Network.
    let open_tun = cx
        .debug_bounds("home-unsupported-open-tun")
        .expect("home open tun button");
    cx.simulate_click(open_tun.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let on_settings = cx.update(|_, app| view.read(app).state.page == Page::Settings);
    assert!(on_settings);
    assert!(
        cx.debug_bounds("settings-system-proxy-unsupported")
            .is_some()
    );

    // Clicking Enable TUN in the Settings degraded card dispatches TUN enable without touching system proxy.
    let enable_tun = cx
        .debug_bounds("settings-unsupported-tun-action")
        .expect("settings enable tun button");
    cx.simulate_click(enable_tun.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(
        !dispatched.iter().any(|env| matches!(
            env.request,
            UiRequest::SystemProxy(SystemProxyCommand::SetEnabled { .. })
        )),
        "unsupported desktop must not dispatch SetSystemProxy"
    );
    assert!(
        dispatched.iter().any(|env| matches!(
            env.request,
            UiRequest::Runtime(crate::domain::RuntimeCommand::SetNetworkSettings {
                settings: NetworkSettings {
                    tun_enabled: true,
                    ..
                }
            })
        )),
        "TUN guidance action must enable TUN"
    );

    // Supported desktop (GNOME) hides the degraded card on both Settings and Home.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.desktop_capabilities = DesktopCapabilities {
                system_proxy_supported: true,
                desktop_kind: DesktopEnvironmentKind::Gnome,
                detected_desktop: Some("GNOME".into()),
                global_hotkey_uses_portal: true,
            };
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("settings-system-proxy-unsupported")
            .is_none()
    );
}

#[gpui_kit::test]
fn global_hotkey_portal_status_renders_feedback_in_settings(cx: &mut TestAppContext) {
    use crate::domain::{
        ApplicationSettings, ApplicationSettingsSnapshot, DesktopCapabilities,
        DesktopEnvironmentKind, GlobalHotkeyBackendKind, GlobalHotkeyState, GlobalHotkeyStatus,
        RealtimeEvent,
    };
    use crate::ipc::InitialSnapshot;
    use crate::pages::settings::SettingsCategory;

    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.), gpui_kit::px(760.)));
    let initial = InitialSnapshot {
        application_settings: ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                language: "zh-CN".into(),
                global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
                ..Default::default()
            },
            data_directory: "/tmp/verge".into(),
            app_version: None,
            network_scene_status: Default::default(),
        },
        desktop_capabilities: DesktopCapabilities {
            system_proxy_supported: true,
            desktop_kind: DesktopEnvironmentKind::Gnome,
            detected_desktop: Some("GNOME".into()),
            global_hotkey_uses_portal: true,
        },
        ..Default::default()
    };

    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.navigate_to_settings_category(SettingsCategory::General, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-global-hotkey").is_some());
    assert!(cx.debug_bounds("settings-global-hotkey-status").is_none());

    // Portal authorization denied -> visible inline notice.
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_realtime_batch(
                vec![RealtimeEvent::GlobalHotkeyStatus(GlobalHotkeyStatus {
                    backend: GlobalHotkeyBackendKind::WaylandPortal,
                    state: GlobalHotkeyState::PermissionDenied,
                    active_trigger: None,
                    detail: None,
                })],
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-global-hotkey-status").is_some());

    // Portal becomes Active -> error/warning notice clears.
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_realtime_batch(
                vec![RealtimeEvent::GlobalHotkeyStatus(GlobalHotkeyStatus {
                    backend: GlobalHotkeyBackendKind::WaylandPortal,
                    state: GlobalHotkeyState::Active,
                    active_trigger: Some("Ctrl+Shift+V".into()),
                    detail: None,
                })],
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-global-hotkey-status").is_none());
}

#[gpui_kit::test]
fn startup_config_quarantine_toast_floats_without_layout_shift_and_dismisses(
    cx: &mut TestAppContext,
) {
    use crate::{
        domain::{
            AppCommand, ApplicationSettings, ApplicationSettingsSnapshot,
            StartupConfigQuarantineNotice,
        },
        ipc::InitialSnapshot,
        ui::{Page, UiRequest},
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.), gpui_kit::px(700.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let baseline_topbar = cx.debug_bounds("home-topbar").unwrap();
    let baseline_body = cx.debug_bounds("home-body").unwrap();
    assert!(cx.debug_bounds("startup-config-quarantine-toast").is_none());

    let initial = InitialSnapshot {
        application_settings: ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                language: "zh-CN".into(),
                ..Default::default()
            },
            data_directory: "/tmp/verge".into(),
            app_version: None,
            network_scene_status: Default::default(),
        },
        startup_config_quarantine: Some(StartupConfigQuarantineNotice {
            backup_dir: "/tmp/verge/backups/incompatible-20261230-120000".into(),
            files: vec![
                "profiles/profiles.json".into(),
                "profiles/nodes.json".into(),
            ],
        }),
        ..Default::default()
    };
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Zero layout shift: Home topbar and body keep exact same bounds!
    assert_eq!(cx.debug_bounds("home-topbar").unwrap(), baseline_topbar);
    assert_eq!(cx.debug_bounds("home-body").unwrap(), baseline_body);

    let pane = cx.debug_bounds("content-pane").unwrap();
    let toast = cx
        .debug_bounds("startup-config-quarantine-toast")
        .expect("floating startup quarantine toast must be rendered");
    assert!(
        (pane.right() - toast.right() - gpui_kit::px(16.)).abs() <= gpui_kit::px(2.),
        "toast must be anchored to bottom-right of content-pane"
    );
    assert!(
        (pane.bottom() - toast.bottom() - gpui_kit::px(16.)).abs() <= gpui_kit::px(2.),
        "toast must be anchored to bottom-right of content-pane"
    );
    assert!(cx.debug_bounds("startup-quarantine-open-backup").is_some());

    // Clicking Dismiss clears the toast and dispatches DismissStartupConfigQuarantine.
    let dismiss = cx
        .debug_bounds("startup-quarantine-dismiss")
        .expect("dismiss button");
    cx.simulate_click(dismiss.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("startup-config-quarantine-toast").is_none());
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(
        dispatched.iter().any(|env| {
            env.request == UiRequest::Profile(AppCommand::DismissStartupConfigQuarantine)
        }),
        "dismissing toast must notify daemon to clear startup quarantine notice"
    );
}

#[gpui_kit::test]
fn startup_config_quarantine_toast_stays_compact_and_dismissible_with_many_files(
    cx: &mut TestAppContext,
) {
    use crate::{
        domain::{
            AppCommand, ApplicationSettings, ApplicationSettingsSnapshot,
            StartupConfigQuarantineNotice,
        },
        i18n::Lang,
        ipc::InitialSnapshot,
        ui::{Page, UiRequest},
        view::format_quarantined_files_summary,
    };

    let files: Vec<String> = (1..=40)
        .map(|idx| format!("profiles/profile-{idx:02}/pipeline.yaml"))
        .collect();
    let en_summary = format_quarantined_files_summary(Lang::En, &files).unwrap();
    assert!(en_summary.contains("(+37 more)"));
    let zh_summary = format_quarantined_files_summary(Lang::ZhCn, &files).unwrap();
    assert!(zh_summary.contains("另有 37 个"));

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1160.), gpui_kit::px(620.)));

    let initial = InitialSnapshot {
        application_settings: ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                language: "en".into(),
                ..Default::default()
            },
            data_directory: "/tmp/verge".into(),
            app_version: None,
            network_scene_status: Default::default(),
        },
        startup_config_quarantine: Some(StartupConfigQuarantineNotice {
            backup_dir: "/tmp/verge/backups/incompatible-20261230-120000".into(),
            files,
        }),
        ..Default::default()
    };
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let pane = cx.debug_bounds("content-pane").unwrap();
    let toast = cx.debug_bounds("startup-config-quarantine-toast").unwrap();
    let dismiss = cx.debug_bounds("startup-quarantine-dismiss").unwrap();
    let open_btn = cx.debug_bounds("startup-quarantine-open-backup").unwrap();

    // Compact toast stays well inside content-pane and never clips Dismiss or Open Backup Folder.
    assert!(toast.top() >= pane.top());
    assert!(toast.bottom() <= pane.bottom());
    assert!(toast.size.height < gpui_kit::px(220.));
    assert!(dismiss.top() >= pane.top() && dismiss.bottom() <= pane.bottom());
    assert!(open_btn.top() >= pane.top() && open_btn.bottom() <= pane.bottom());

    cx.simulate_click(dismiss.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("startup-config-quarantine-toast").is_none());
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(dispatched.iter().any(|env| {
        env.request == UiRequest::Profile(AppCommand::DismissStartupConfigQuarantine)
    }));
}

#[gpui_kit::test]
fn stacked_runtime_overlays_with_long_error_stay_bounded_and_keep_tun_actions_reachable(
    cx: &mut TestAppContext,
) {
    use crate::{
        domain::{
            AppCommand, AppError, ApplicationSettings, ApplicationSettingsSnapshot, ErrorCode,
            NetworkSettings, StartupConfigQuarantineNotice, TunFailureAlert, TunFailureReason,
        },
        ipc::InitialSnapshot,
        ui::{Page, UiRequest},
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    // Minimum supported desktop viewport (960x640).
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(640.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let baseline_topbar = cx.debug_bounds("home-topbar").unwrap();
    let baseline_body = cx.debug_bounds("home-body").unwrap();

    let diagnostics =
        "Verge TUN Recovery Failure Diagnostics (Redacted)\nreason: managed_core_exited\n"
            .to_owned();
    let long_error = (1..=40)
        .map(|i| format!("line {i:02}: subsystem failure while syncing routes and listeners"))
        .collect::<Vec<_>>()
        .join("\n");
    let alert = TunFailureAlert {
        id: 77,
        reason: TunFailureReason::ManagedCoreExited,
        initial_detail: "TUN-managed Mihomo core exited with code 1".into(),
        last_error: "Elevated Mihomo core exited before becoming healthy ".repeat(12),
        attempts: 3,
        backoff_seconds: vec![1, 3, 5],
        occurred_at: 1_735_280_000,
        diagnostics: diagnostics.clone(),
    };
    let initial = InitialSnapshot {
        application_settings: ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                language: "en".into(),
                ..Default::default()
            },
            data_directory: "/tmp/verge".into(),
            app_version: None,
            network_scene_status: Default::default(),
        },
        tun_failure_alert: Some(alert),
        startup_config_quarantine: Some(StartupConfigQuarantineNotice {
            backup_dir: "/tmp/verge/backups/incompatible-20261230-120000".into(),
            files: vec![
                "profiles/profiles.json".into(),
                "profiles/nodes.json".into(),
            ],
        }),
        ..Default::default()
    };
    cx.update(|window, app| {
        view.update(app, |v, cx| {
            v.apply_initial_snapshot(initial, window, cx);
            v.state.network_settings = Some(NetworkSettings {
                tun_enabled: false,
                dns_enabled: true,
                ipv6_enabled: false,
            });
            v.state.connection_notice = Some("Reconnecting to daemon…".into());
            v.state
                .set_error(AppError::new(ErrorCode::PlatformFailed, long_error));
            v.state.page = Page::Home;
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Zero layout shift even with all floating cards stacked simultaneously.
    assert_eq!(cx.debug_bounds("home-topbar").unwrap(), baseline_topbar);
    assert_eq!(cx.debug_bounds("home-body").unwrap(), baseline_body);

    let pane = cx.debug_bounds("content-pane").unwrap();
    let stack = cx
        .debug_bounds("floating-bottom-right-overlays")
        .expect("bounded overlay stack");
    assert!(
        stack.top() >= pane.top(),
        "overlay stack must not overflow above content-pane"
    );
    assert!(
        stack.bottom() <= pane.bottom(),
        "overlay stack must stay inside content-pane"
    );

    // TUN banner and all its action controls remain inside content-pane and reachable.
    for selector in [
        "tun-failure-banner",
        "tun-alert-copy-diagnostics",
        "tun-alert-open-settings",
        "tun-alert-dismiss",
    ] {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} must be rendered"));
        assert!(
            bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom(),
            "{selector} must remain visible within content-pane in 960x640 window"
        );
    }
    if let Some(retry) = cx.debug_bounds("tun-alert-retry") {
        assert!(retry.top() >= pane.top() && retry.bottom() <= pane.bottom());
    }

    let copy_btn = cx.debug_bounds("tun-alert-copy-diagnostics").unwrap();
    cx.simulate_click(copy_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    let copied = cx.update(|_, app| app.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(diagnostics.as_str()));

    // Once daemon reconnects (`connection_notice` clears), dismissing the TUN alert
    // dispatches DismissTunFailureAlert while the other overlays remain stacked.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.connection_notice = None;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let dismiss_btn = cx.debug_bounds("tun-alert-dismiss").unwrap();
    cx.simulate_click(dismiss_btn.center(), gpui_kit::Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("tun-failure-banner").is_none());
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(
        dispatched
            .iter()
            .any(|env| env.request == UiRequest::Profile(AppCommand::DismissTunFailureAlert))
    );
}
