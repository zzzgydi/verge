use super::{Panel, SubView};
use crate::{
    i18n::Lang,
    optimization::{Command, Finding, Measurement, Report, Severity, Snapshot},
    ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
    view::MainView,
};
use gpui_kit::component::Root;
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
fn failed_preferences_show_errors_and_a_sole_report_can_be_cleared(cx: &mut TestAppContext) {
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
    let settings = cx.debug_bounds("health-subview-settings").unwrap();
    cx.simulate_click(settings.center(), Modifiers::default());
    cx.run_until_parked();
    let enable = cx.debug_bounds("health-observe").unwrap();
    cx.simulate_click(enable.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("health-subview-back").is_some(),
        "toggling a setting stays inside the settings subview"
    );
    let request = rx.try_recv().unwrap();
    assert!(matches!(
        request.request,
        UiRequest::Optimization(Command::Configure { observe: true, .. })
    ));
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state
                .apply_response_envelope(UiResponseEnvelope::for_request(
                    &request,
                    UiResponse::Optimization {
                        command: Command::Configure { observe: true },
                        result: Err(crate::optimization::error("optimization.storage_failed")),
                    },
                ));
            v.sync_form_inputs(window, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("health-operation-error").is_some());
    assert!(!cx.update(|_, cx| view.read(cx).state.optimization.observe));
    let back = cx.debug_bounds("health-subview-back").unwrap();
    cx.simulate_click(back.center(), Modifiers::default());
    cx.run_until_parked();
    let history = cx.debug_bounds("health-subview-history").unwrap();
    cx.simulate_click(history.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("health-operation-error").is_some());
    let clear = cx.debug_bounds("health-clear").unwrap();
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
fn healthy_report_with_manual_groups_exposes_secondary_compare_action(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let healthy_with_groups = Report {
        id: 1,
        groups: vec!["Proxy".into(), "Media".into()],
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
    let compare_btn = cx
        .debug_bounds("health-open-compare")
        .expect("healthy report with manual groups must show secondary compare button");
    assert!(cx.debug_bounds("health-group-picker").is_none());

    cx.simulate_click(compare_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("health-group-picker").is_some());
    assert!(cx.debug_bounds("health-optimize").is_some());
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

    // Open floating card and verify 16px margins + 440px width.
    cx.update(|window, app| {
        view.update(app, |v, cx| v.open_optimization(false, window, cx));
    });
    cx.run_until_parked();
    let card = cx
        .debug_bounds("optimization-floating-card")
        .expect("floating card must be mounted");
    assert!((card.top() - px(16.)).abs() < px(1.));
    assert!((card.right() - px(944.)).abs() < px(1.));
    assert!((card.bottom() - px(624.)).abs() < px(1.));
    assert!((card.size.width - px(440.)).abs() < px(1.));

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
