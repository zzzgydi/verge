use super::{OVERLAY_RADIUS_PX, Panel, SubView, floating_card_shadows, overlay_scrim_color};
use crate::{
    appearance,
    i18n::Lang,
    optimization::{Command, Finding, Measurement, Report, Severity, Snapshot},
    ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Root,
    theme::{Theme, ThemeMode},
};
use gpui_kit::{AppContext as _, Modifiers, TestAppContext, px, size};
use std::{cell::RefCell, rc::Rc, sync::mpsc};

#[gpui_kit::test]
fn comparison_does_not_guess_a_group_or_reuse_another_reports_choice(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = Page::Home;
            v.state
                .daemon_capabilities
                .push(crate::optimization::CAPABILITY.into());
            v.state.optimization = Snapshot {
                active_probes: true,
                report: Some(Report {
                    id: 1,
                    groups: vec!["A-working".into(), "B-failed".into()],
                    measurements: vec![Measurement {
                        node: "B-node".into(),
                        target: 0,
                        delay_ms: None,
                        captured_at: 1,
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
            v.sync_form_inputs(window, cx);
            *slot.borrow_mut() = Some(v.optimization_panel.clone());
        });
        let root = Root::new(view.clone(), window, cx);
        window.defer(cx, move |w, cx| {
            view.update(cx, |v, cx| v.open_optimization(false, w, cx))
        });
        root
    });
    let panel = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("health-primary").is_none(),
        "inline comparison should own the single primary CTA"
    );
    let compare = cx.debug_bounds("health-optimize").unwrap();
    cx.simulate_click(compare.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        rx.try_recv().is_err(),
        "no unrelated default group may be tested"
    );
    let picker = cx.debug_bounds("health-group-picker").unwrap();
    cx.simulate_click(picker.center(), Modifiers::default());
    cx.run_until_parked();
    let choice = cx.update(|window, _| {
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .find(|e| e.visible() && e.label() == Some("B-failed"))
            .expect("group choice is visible")
            .bounds()
    });
    cx.simulate_click(choice.center(), Modifiers::default());
    cx.run_until_parked();
    let compare = cx.debug_bounds("health-optimize").unwrap();
    cx.simulate_click(compare.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        matches!(rx.try_recv().unwrap().request, UiRequest::Optimization(Command::Optimize { group }) if group == "B-failed")
    );
    cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            let mut next = p.snapshot.clone();
            next.report.as_mut().unwrap().id = 2;
            p.sync(next, Lang::En, false, false, cx);
            assert!(
                p.selected_group.is_none(),
                "new evidence must not reuse a previous choice"
            );
        })
    });
}

#[gpui_kit::test]
fn settings_link_navigates_to_automation_and_sole_report_can_be_cleared(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state
                .daemon_capabilities
                .push(crate::optimization::CAPABILITY.into());
            v.state.optimization.report = Some(Report {
                id: 1,
                ..Default::default()
            });
            v.state.optimization.error = Some("optimization.storage_failed".into());
        });
        *slot.borrow_mut() = Some(view.clone());
        let root = Root::new(view.clone(), window, cx);
        window.defer(cx, move |w, cx| {
            view.update(cx, |v, cx| v.open_optimization(false, w, cx))
        });
        root
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();

    assert!(cx.debug_bounds("health-operation-error").is_some());
    let history = cx.debug_bounds("health-subview-history").unwrap();
    cx.simulate_click(history.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("health-operation-error").is_some());
    let clear = cx.debug_bounds("health-clear").unwrap();
    let bar = cx.debug_bounds("optimization-topbar").unwrap();
    assert!(clear.top() >= bar.top() && clear.bottom() <= bar.bottom());
    assert!(cx.debug_bounds("health-retention").unwrap().top() >= bar.bottom());
    cx.simulate_click(clear.center(), Modifiers::default());
    cx.run_until_parked();
    let clear_request = rx.try_recv().unwrap();
    assert!(matches!(
        clear_request.request,
        UiRequest::Optimization(Command::ClearHistory)
    ));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state
                .apply_response_envelope(UiResponseEnvelope::for_request(
                    &clear_request,
                    UiResponse::Optimization {
                        command: Command::ClearHistory,
                        result: Ok(Snapshot {
                            revision: 10,
                            ..Default::default()
                        }),
                    },
                ));
            v.sync_form_inputs(window, cx);
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("health-clear").is_none());
    assert!(cx.debug_bounds("health-operation-error").is_none());

    let back = cx.debug_bounds("health-subview-back").unwrap();
    cx.simulate_click(back.center(), Modifiers::default());
    cx.run_until_parked();

    // Clicking Settings closes the overlay and jumps straight to Settings -> Automation.
    let settings = cx.debug_bounds("health-open-settings").unwrap();
    cx.simulate_click(settings.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_none());
    assert_eq!(cx.read_entity(&view, |v, _| v.state.page), Page::Settings);
    assert_eq!(
        cx.read_entity(&view, |v, _| v.settings_category),
        crate::pages::settings::SettingsCategory::Automation
    );
}

#[gpui_kit::test]
fn historical_terminal_failure_keeps_the_incomplete_verdict(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let report = Report {
        findings: vec![Finding {
            code: "check_failed".into(),
            severity: Severity::Unknown,
            detail: String::new(),
        }],
        measurements: (0..2)
            .map(|target| Measurement {
                node: "a".into(),
                target,
                delay_ms: Some(20),
                captured_at: 1,
            })
            .collect(),
        ..Default::default()
    };
    let (_, cx) = cx.add_window_view(|window, cx| {
        let panel = cx.new(|_| Panel {
            subview: SubView::History,
            snapshot: Snapshot {
                history: vec![report],
                ..Default::default()
            },
            ..Default::default()
        });
        Root::new(panel, window, cx)
    });
    cx.run_until_parked();
    assert!(cx.update(|window, _| {
        gpui_kit::base::test_support::snapshots(window)
            .iter()
            .any(|e| {
                e.label().is_some_and(|label| {
                    label.contains(crate::i18n::tr(Lang::En, "health.incomplete"))
                })
            })
    }));
}

#[gpui_kit::test]
fn direct_check_runs_without_consent_wall_and_probes_toggle_in_place(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state
                .daemon_capabilities
                .push(crate::optimization::CAPABILITY.into());
            assert!(v.state.optimization.active_probes);
        });
        let root = Root::new(view.clone(), window, cx);
        window.defer(cx, move |w, cx| {
            view.update(cx, |v, cx| v.open_optimization(false, w, cx))
        });
        root
    });
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    let primary = cx.debug_bounds("health-primary").unwrap();
    cx.simulate_click(primary.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(matches!(
        rx.try_recv().unwrap().request,
        UiRequest::Optimization(Command::Check)
    ));
    assert!(rx.try_recv().is_err());
}

#[gpui_kit::test]
fn healthy_report_with_manual_groups_hides_manual_replacement_and_keeps_config_audit(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let healthy_with_groups = Report {
        id: 1,
        groups: vec!["Proxy".into(), "Media".into()],
        findings: vec![
            Finding {
                code: "profile".into(),
                severity: Severity::Pass,
                detail: String::new(),
            },
            Finding {
                code: "config_audit".into(),
                severity: Severity::Notice,
                detail: "tcp-concurrent=off; process-rules=46".into(),
            },
        ],
        measurements: (0..2)
            .map(|target| Measurement {
                node: "HK-01".into(),
                target,
                delay_ms: Some(42),
                captured_at: 1,
            })
            .collect(),
        ..Default::default()
    };
    let (_, cx) = cx.add_window_view(|window, cx| {
        let panel = cx.new(|_| Panel {
            optimize: true,
            snapshot: Snapshot {
                active_probes: true,
                report: Some(healthy_with_groups),
                ..Default::default()
            },
            ..Default::default()
        });
        Root::new(panel, window, cx)
    });
    cx.simulate_resize(size(px(450.), px(720.)));
    cx.run_until_parked();

    assert!(cx.debug_bounds("health-primary").is_some());
    assert!(
        cx.debug_bounds("health-open-compare").is_none(),
        "healthy report must hide compare alternatives button"
    );
    assert!(
        cx.debug_bounds("health-group-picker").is_none(),
        "healthy report must hide manual group picker even when optimize flag is set"
    );
    assert!(
        cx.debug_bounds("health-optimize").is_none(),
        "healthy report must hide find replacement CTA"
    );
    assert!(
        cx.debug_bounds("health-alerts-card").is_some(),
        "static config audit card must remain visible in healthy state"
    );
}

#[gpui_kit::test]
fn degraded_report_shows_manual_replacement_controls_and_preserves_static_config_audit(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let degraded = Report {
        id: 2,
        groups: vec!["Proxy".into(), "Media".into()],
        findings: vec![
            Finding {
                code: "profile".into(),
                severity: Severity::Pass,
                detail: String::new(),
            },
            Finding {
                code: "config_audit".into(),
                severity: Severity::Notice,
                detail: "tcp-concurrent=off".into(),
            },
        ],
        measurements: vec![Measurement {
            node: "HK-01".into(),
            target: 0,
            delay_ms: None,
            captured_at: 1,
        }],
        ..Default::default()
    };
    let (_, cx) = cx.add_window_view(|window, cx| {
        let panel = cx.new(|_| Panel {
            snapshot: Snapshot {
                active_probes: true,
                report: Some(degraded),
                ..Default::default()
            },
            ..Default::default()
        });
        Root::new(panel, window, cx)
    });
    cx.simulate_resize(size(px(450.), px(720.)));
    cx.run_until_parked();

    assert!(cx.debug_bounds("health-group-picker").is_some());
    assert!(cx.debug_bounds("health-optimize").is_some());
    assert!(
        cx.debug_bounds("health-alerts-card").is_some(),
        "static config audit card must remain visible in degraded state"
    );
    let picker_label = cx.debug_bounds("health-group-picker-label").unwrap();
    let picker_icon = cx.debug_bounds("health-group-picker-icon").unwrap();
    assert!(
        picker_label.right() <= picker_icon.left(),
        "group picker label must sit to the left of its dropdown chevron"
    );
}

#[gpui_kit::test]
fn healthy_report_without_manual_groups_hides_secondary_compare_action(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let healthy_no_groups = Report {
        id: 1,
        groups: Vec::new(),
        measurements: (0..2)
            .map(|target| Measurement {
                node: "HK-01".into(),
                target,
                delay_ms: Some(42),
                captured_at: 1,
            })
            .collect(),
        ..Default::default()
    };
    let (_, cx) = cx.add_window_view(|window, cx| {
        let panel = cx.new(|_| Panel {
            snapshot: Snapshot {
                active_probes: true,
                report: Some(healthy_no_groups),
                ..Default::default()
            },
            ..Default::default()
        });
        Root::new(panel, window, cx)
    });
    cx.simulate_resize(size(px(450.), px(720.)));
    cx.run_until_parked();

    assert!(cx.debug_bounds("health-primary").is_some());
    assert!(cx.debug_bounds("health-open-compare").is_none());
}

#[gpui_kit::test]
fn floating_card_margins_dismiss_paths_and_motion_settle_cleanly(cx: &mut TestAppContext) {
    use gpui_kit::{MouseButton, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_none());

    // Measure from the content pane so the title bar stays clear on decorated windows.
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();
    let card = cx
        .debug_bounds("optimization-floating-card")
        .expect("floating card must be mounted");
    let pane = cx.debug_bounds("content-pane").unwrap();
    let backdrop = cx.debug_bounds("optimization-overlay-backdrop").unwrap();
    let titlebar_bottom = cx
        .debug_bounds("desktop-window-titlebar")
        .map_or(px(0.), |bar| bar.bottom());
    assert_eq!(backdrop.top(), titlebar_bottom);
    assert!((card.top() - pane.top() - px(8.)).abs() < px(1.));
    assert!((card.right() - px(944.)).abs() < px(1.));
    assert!((card.bottom() - px(624.)).abs() < px(1.));
    assert!((card.size.width - px(440.)).abs() < px(1.));
    let topbar = cx
        .debug_bounds("optimization-topbar")
        .expect("floating card topbar must be mounted");
    assert!(topbar.top() >= card.top() + px(0.5));
    assert!(topbar.left() >= card.left() + px(0.5));
    assert!(topbar.right() <= card.right() - px(0.5));
    let home_topbar = cx
        .debug_bounds("home-topbar")
        .expect("home topbar must be mounted behind floating card");
    assert!(
        (topbar.bottom() - home_topbar.bottom()).abs() < px(1.),
        "Network Doctor topbar bottom hairline ({:?}) must align flush with Home topbar bottom hairline ({:?})",
        topbar.bottom(),
        home_topbar.bottom(),
    );
    let scroll = cx
        .debug_bounds("optimization-scroll-viewport")
        .expect("floating card scroll viewport must be mounted");
    assert!(
        scroll.bottom() <= card.bottom() - px(OVERLAY_RADIUS_PX) + px(0.5),
        "scroll viewport must stay above the floating card bottom corner arc: scroll={scroll:?}, card={card:?}"
    );

    // Narrow window clamps width to window_width - 32px.
    cx.simulate_resize(size(px(360.), px(640.)));
    cx.run_until_parked();
    let narrow_card = cx.debug_bounds("optimization-floating-card").unwrap();
    assert!((narrow_card.size.width - px(328.)).abs() < px(1.));
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();

    // Close button dismisses card.
    let close_btn = cx.debug_bounds("optimization-close").unwrap();
    cx.simulate_click(close_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_none());

    // Backdrop click dismisses card.
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_some());
    cx.simulate_mouse_down(
        point(px(120.), px(200.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_none());

    // Escape key dismisses card.
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_none());

    // With motion enabled, opening and closing animate smoothly and settle to 0% idle CPU.
    cx.update(|window, app| {
        app.set_reduce_motion(false);
        window.activate_window();
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| v.optimization_overlay.is_animating()));
    cx.update(|window, app| {
        view.update(app, |v, _| {
            v.optimization_overlay.advance_test_clock_ms(260.0)
        });
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert!(!cx.read_entity(&view, |v, _| v.optimization_overlay.is_animating()));
    assert!((cx.read_entity(&view, |v, _| v.optimization_overlay.progress()) - 1.0).abs() < 0.001);
    let settled_frames = cx.read_entity(&view, |v, _| v.optimization_overlay.frames_requested());
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.optimization_overlay.frames_requested()),
        settled_frames,
        "settled floating card must request zero animation frames"
    );
}

#[gpui_kit::test]
fn floating_overlay_blocks_backdrop_scroll_traps_tab_focus_and_restores_focus_on_esc(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{MouseButton, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    // Short window so Home's body is scrollable.
    cx.simulate_resize(size(px(960.), px(420.)));
    cx.run_until_parked();

    let home_body = cx.debug_bounds("home-body").unwrap();
    let kpi_initial_top = cx.debug_bounds("home-kpi-strip").unwrap().top();
    let scroll_point = point(home_body.left() + px(80.), home_body.top() + px(80.));

    // Baseline: scrolling over Home moves its content vertically.
    cx.simulate_event(ScrollEvent {
        position: scroll_point,
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.run_until_parked();
    let kpi_after_baseline_scroll = cx.debug_bounds("home-kpi-strip").unwrap().top();
    assert!(
        kpi_after_baseline_scroll < kpi_initial_top,
        "baseline scroll must move home-body: before={kpi_initial_top:?}, after={kpi_after_baseline_scroll:?}"
    );

    // Focus a trigger/root handle before opening so we can verify focus restoration.
    let focus_before_open = cx.update(|window, app| window.focused(app));
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();

    let card = cx
        .debug_bounds("optimization-floating-card")
        .expect("floating card must be mounted");
    assert!(
        scroll_point.x < card.left(),
        "scroll point {scroll_point:?} must lie on the backdrop outside card {card:?}"
    );

    // Scrolling on the backdrop must NOT scroll Home underneath.
    cx.simulate_event(ScrollEvent {
        position: scroll_point,
        delta: ScrollDelta::Pixels(point(px(0.), px(-180.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.run_until_parked();
    let kpi_after_backdrop_scroll = cx.debug_bounds("home-kpi-strip").unwrap().top();
    assert_eq!(
        kpi_after_backdrop_scroll, kpi_after_baseline_scroll,
        "backdrop scroll wheel must not scroll underlying Home page"
    );

    // Right-clicking on the backdrop over a sidebar entry must not navigate or dismiss.
    let nav_profiles = cx.debug_bounds("nav-Profiles").unwrap();
    cx.simulate_mouse_down(
        nav_profiles.center(),
        MouseButton::Right,
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_some());
    assert_eq!(
        cx.read_entity(&view, |v, _| v.state.page),
        crate::ui::Page::Home
    );

    // Tab and Shift+Tab must stay trapped strictly inside the floating card.
    let mut visited_forward = Vec::new();
    for step in 0..20 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let (in_trap, focused) = cx.update(|window, app| {
            let trap = view.read(app).optimization_overlay.focus_handle().clone();
            let focused = window.focused(app);
            (trap.contains_focused(window, app), focused)
        });
        assert!(
            in_trap,
            "Tab step {step} escaped optimization overlay focus trap (focused={focused:?})"
        );
        if let Some(handle) = focused
            && !visited_forward.contains(&handle)
        {
            visited_forward.push(handle);
        }
    }
    assert!(
        visited_forward.len() >= 2,
        "Tab must cycle across focusable controls inside the floating card, saw {visited_forward:?}"
    );

    for step in 0..20 {
        cx.simulate_keystrokes("shift-tab");
        cx.run_until_parked();
        let in_trap = cx.update(|window, app| {
            view.read(app)
                .optimization_overlay
                .focus_handle()
                .contains_focused(window, app)
        });
        assert!(
            in_trap,
            "Shift+Tab step {step} escaped optimization overlay focus trap"
        );
    }

    // Escape closes the overlay and restores focus cleanly.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("optimization-floating-card").is_none());
    let focus_after_close = cx.update(|window, app| window.focused(app));
    assert_eq!(
        focus_after_close, focus_before_open,
        "closing floating diagnostics must restore previous focus"
    );
}

#[gpui_kit::test]
fn redesigned_hierarchy_prioritizes_alerts_and_places_trailing_arrows_right_of_labels(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let report = Report {
        id: 7,
        captured_at: crate::optimization::now(),
        groups: vec!["Proxy".into()],
        findings: vec![
            Finding {
                code: "profile".into(),
                severity: Severity::Pass,
                detail: String::new(),
            },
            Finding {
                code: "core".into(),
                severity: Severity::Pass,
                detail: String::new(),
            },
            Finding {
                code: "config_audit".into(),
                severity: Severity::Notice,
                detail: "tcp-concurrent=off; process-rules=46".into(),
            },
        ],
        measurements: (0..2)
            .map(|target| Measurement {
                node: "HK-01".into(),
                target,
                delay_ms: Some(42),
                captured_at: 1,
            })
            .collect(),
        ..Default::default()
    };
    let (_, cx) = cx.add_window_view(|window, cx| {
        let panel = cx.new(|_| Panel {
            lang: Lang::ZhCn,
            snapshot: Snapshot {
                active_probes: true,
                report: Some(report),
                ..Default::default()
            },
            ..Default::default()
        });
        Root::new(panel, window, cx)
    });
    cx.simulate_resize(size(px(450.), px(900.)));
    cx.run_until_parked();

    let hero = cx
        .debug_bounds("health-hero-card")
        .expect("hero verdict card must render");
    let alerts = cx
        .debug_bounds("health-alerts-card")
        .expect("alerts card must render when suggestions exist");
    let nodes = cx
        .debug_bounds("health-node-results")
        .expect("node results card must render");
    let details = cx
        .debug_bounds("health-details-card")
        .expect("collapsible details card must render");

    assert!(hero.bottom() <= alerts.top());
    assert!(alerts.bottom() <= nodes.top());
    assert!(nodes.bottom() <= details.top());

    for (label_sel, icon_sel) in [
        ("health-local-fix-label-0", "health-local-fix-icon-0"),
        ("health-local-passed-label", "health-local-passed-icon"),
        ("health-details-label", "health-details-icon"),
    ] {
        let label = cx
            .debug_bounds(label_sel)
            .unwrap_or_else(|| panic!("missing {label_sel}"));
        let icon = cx
            .debug_bounds(icon_sel)
            .unwrap_or_else(|| panic!("missing {icon_sel}"));
        assert!(
            label.right() <= icon.left(),
            "{label_sel} ({label:?}) must sit to the left of {icon_sel} ({icon:?})"
        );
    }

    assert!(
        cx.debug_bounds("health-open-compare").is_none(),
        "healthy report must hide manual replacement controls while preserving static config audit"
    );
    assert!(cx.debug_bounds("health-group-picker").is_none());
    assert!(cx.debug_bounds("health-optimize").is_none());
}

#[gpui_kit::test]
fn history_scrollbar_stays_in_the_viewport_as_reports_scroll(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (panel, cx) = cx.add_window_view(|_, _| Panel {
        subview: SubView::History,
        snapshot: Snapshot {
            history: (1..=50)
                .map(|id| Report {
                    id,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        },
        ..Default::default()
    });
    cx.simulate_resize(size(px(440.), px(640.)));
    cx.run_until_parked();
    let scroll = cx.read_entity(&panel, |panel, _| panel.history_scroll.clone());
    let viewport = cx.debug_bounds("optimization-scroll-viewport").unwrap();
    let track = cx.debug_bounds("scrollbar-overlay").unwrap();
    assert_eq!(track, viewport);
    let limit = scroll.max_offset().y;
    assert!(limit > viewport.size.height);
    for (delta, expected) in [(-180., px(-180.)), (-5000., -limit), (5000., px(0.))] {
        cx.simulate_event(ScrollEvent {
            position: viewport.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert_eq!(scroll.offset().y, expected);
        assert_eq!(cx.debug_bounds("scrollbar-overlay").unwrap(), track);
    }

    // Click the fixed track, then grab the thumb. Grabbing must not jump the list.
    let middle = point(track.right() - px(5.), track.center().y);
    cx.simulate_mouse_move(middle, None, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_click(middle, Modifiers::default());
    cx.run_until_parked();
    let offset = scroll.offset().y;
    assert!((offset + limit / 2.).abs() < px(2.), "{offset:?} of {limit:?}");
    cx.simulate_click(middle, Modifiers::default());
    cx.run_until_parked();
    assert!((scroll.offset().y - offset).abs() < px(1.));
}

#[gpui_kit::test]
fn unified_topbar_aligns_history_settings_and_close_on_one_row(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.optimization = Snapshot {
                active_probes: true,
                report: Some(Report {
                    id: 1,
                    captured_at: crate::optimization::now(),
                    findings: vec![Finding {
                        code: "profile".into(),
                        severity: Severity::Unknown,
                        detail: String::new(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();

    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("health-last-check-time").is_none(),
        "timestamp badge next to Network Doctor title must be removed"
    );
    let history = cx.debug_bounds("health-subview-history").unwrap();
    let settings = cx.debug_bounds("health-open-settings").unwrap();
    let close = cx.debug_bounds("optimization-close").unwrap();
    assert!((history.center().y - close.center().y).abs() < px(3.));
    assert!((settings.center().y - close.center().y).abs() < px(3.));

    let status_pill = cx
        .debug_bounds("health-status-pill")
        .expect("inline status pill must render");
    let headline = cx
        .debug_bounds("health-headline-title")
        .expect("inline headline must render");
    assert!(
        status_pill.right() <= headline.left(),
        "status badge ({status_pill:?}) must sit inline to the left of headline ({headline:?})"
    );
    assert!(
        (status_pill.center().y - headline.center().y).abs() < px(14.),
        "status badge and headline must share the same horizontal row"
    );

    let primary_label = cx.debug_bounds("health-primary-label").unwrap();
    let primary_icon = cx.debug_bounds("health-primary-icon").unwrap();
    assert!(
        primary_label.right() <= primary_icon.left(),
        "primary navigation CTA label must sit to the left of its arrow icon"
    );
}

#[gpui_kit::test]
fn subview_transitions_refocus_overlay_so_focus_trap_and_escape_keep_working(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.optimization = Snapshot {
                active_probes: true,
                report: Some(Report {
                    id: 12,
                    captured_at: crate::optimization::now(),
                    groups: vec!["Proxy".into()],
                    findings: vec![Finding {
                        code: "profile".into(),
                        severity: Severity::Pass,
                        detail: "Main".into(),
                    }],
                    measurements: vec![
                        crate::optimization::Measurement {
                            node: "HK-01".into(),
                            target: 0,
                            delay_ms: Some(45),
                            captured_at: crate::optimization::now(),
                        },
                        crate::optimization::Measurement {
                            node: "HK-01".into(),
                            target: 1,
                            delay_ms: Some(52),
                            captured_at: crate::optimization::now(),
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            };
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();

    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();

    let assert_focus_trapped = |cx: &mut gpui_kit::VisualTestContext, step: &str| {
        let in_trap = cx.update(|window, app| {
            view.read(app)
                .optimization_overlay
                .focus_handle()
                .contains_focused(window, app)
        });
        assert!(
            in_trap,
            "overlay focus handle must retain focus after {step}"
        );
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let still_trapped = cx.update(|window, app| {
            view.read(app)
                .optimization_overlay
                .focus_handle()
                .contains_focused(window, app)
        });
        assert!(
            still_trapped,
            "Tab must stay trapped inside floating diagnostics after {step}"
        );
    };

    // Main -> History -> Main
    let history = cx.debug_bounds("health-subview-history").unwrap();
    cx.simulate_click(history.center(), Modifiers::default());
    cx.run_until_parked();
    assert_focus_trapped(cx, "entering History subview");

    let back = cx.debug_bounds("health-subview-back").unwrap();
    cx.simulate_click(back.center(), Modifiers::default());
    cx.run_until_parked();
    assert_focus_trapped(cx, "returning from History subview");

    assert!(cx.debug_bounds("health-open-compare").is_none());

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("optimization-floating-card").is_none(),
        "Escape must close floating diagnostics after subview transitions"
    );
}

#[gpui_kit::test]
fn inline_compare_open_proxies_cta_places_trailing_arrow_right_of_label(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.optimization = Snapshot {
                active_probes: true,
                report: Some(Report {
                    id: 13,
                    captured_at: crate::optimization::now(),
                    groups: Vec::new(),
                    findings: vec![Finding {
                        code: "profile".into(),
                        severity: Severity::Pass,
                        detail: "Main".into(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();

    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(true, window, cx));
    });
    cx.run_until_parked();

    let label = cx.debug_bounds("health-primary-label").unwrap();
    let icon = cx.debug_bounds("health-primary-icon").unwrap();
    assert!(
        label.right() <= icon.left(),
        "inline compare Open Proxies CTA must place arrow icon to the right of label"
    );
}

#[gpui_kit::test]
fn degraded_result_replacement_controls_and_recheck_share_height_and_alignment(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, _| {
            v.state.optimization = Snapshot {
                active_probes: true,
                report: Some(Report {
                    id: 14,
                    captured_at: crate::optimization::now(),
                    groups: vec!["Proxy".into()],
                    findings: vec![Finding {
                        code: "profile".into(),
                        severity: Severity::Pass,
                        detail: "Main".into(),
                    }],
                    measurements: vec![crate::optimization::Measurement {
                        node: "HK-01".into(),
                        target: 0,
                        delay_ms: None,
                        captured_at: crate::optimization::now(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
        });
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();

    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();

    let picker = cx
        .debug_bounds("health-group-picker")
        .expect("group picker must render in degraded result card");
    let optimize = cx
        .debug_bounds("health-optimize")
        .expect("find replacement button must render beside group picker");
    let recheck = cx
        .debug_bounds("health-run")
        .expect("recheck button must render alongside replacement controls");
    assert!(
        (picker.size.height - optimize.size.height).abs() < px(0.5),
        "picker ({picker:?}) and optimize ({optimize:?}) buttons must share identical height"
    );
    assert!(
        (optimize.size.height - recheck.size.height).abs() < px(0.5),
        "optimize ({optimize:?}) and recheck ({recheck:?}) buttons must share identical height"
    );
    assert!(
        (picker.center().y - optimize.center().y).abs() < px(1.),
        "picker ({picker:?}) and optimize ({optimize:?}) buttons must align on one row"
    );
}

#[gpui_kit::test]
fn overlay_scrim_uses_theme_overlay_and_elevation_scales_with_progress(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            Theme::change(mode, None, cx);
            appearance::apply(mode, cx);
            let theme_overlay = cx.theme().overlay;
            assert_eq!(overlay_scrim_color(cx, 1.0), theme_overlay);
            assert_eq!(overlay_scrim_color(cx, 0.0).a, 0.0);
            assert!(
                (overlay_scrim_color(cx, 0.5).a - theme_overlay.a * 0.5).abs() < 0.001,
                "{mode:?}: scrim alpha must scale linearly with progress"
            );

            let shadows = floating_card_shadows(cx, 1.0);
            assert_eq!(shadows.len(), 3);
            assert!(shadows[0].inset, "first layer is 1px top surface highlight");
            assert!(
                !shadows[1].inset,
                "second layer is tight ambient contact shadow"
            );
            assert!(!shadows[2].inset, "third layer is wide soft key shadow");
        }
    });
}
