use super::*;
use core::prelude::v1::test;
use std::{sync::mpsc, time::Duration};

fn snapshot(a: (u64, u64), b: (u64, u64)) -> Arc<ConnectionSnapshot> {
    Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "a".into(),
                start: "same".into(),
                host: "a.test".into(),
                upload: a.0,
                download: a.1,
                ..Default::default()
            },
            Connection {
                id: "b".into(),
                start: "same".into(),
                host: "b.test".into(),
                upload: b.0,
                download: b.1,
                ..Default::default()
            },
        ],
        connection_count: 2,
        upload_total: a.0 + b.0,
        download_total: a.1 + b.1,
    })
}

#[gpui_kit::test]
fn connection_rates_sort_and_widths_survive_live_updates(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    cx.simulate_resize(size(px(1280.), px(800.)));
    let table = cx.update(|_, cx| view.read(cx).connections_table.clone());
    let now = Instant::now();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Connections;
            cx.notify();
        });
        table.update(cx, |table, cx| {
            let data = table.delegate_mut();
            data.sync_at(
                Some(snapshot((100, 500), (200, 700))),
                Arc::default(),
                Default::default(),
                now,
            );
            data.sync_at(
                Some(snapshot((300, 900), (1000, 900))),
                Arc::default(),
                Default::default(),
                now + Duration::from_secs(2),
            );
            assert_eq!(data.rate_of("a"), (100, 200));
            assert_eq!(data.rate_of("b"), (400, 100));
            data.perform_sort(6, ColumnSort::Descending, window, cx);
            assert_eq!(data.rows, [1, 0]);
            let same = data.snapshot.clone();
            data.sync_at(
                same,
                Arc::default(),
                ConnectionFilter {
                    query: "a.test".into(),
                    ..Default::default()
                },
                now + Duration::from_secs(3),
            );
            assert_eq!(data.rows, [0]);
            assert_eq!(data.rate_of("a"), (100, 200));
            data.sync_at(
                Some(snapshot((2000, 1100), (1200, 1000))),
                Arc::default(),
                Default::default(),
                now + Duration::from_secs(4),
            );
            assert_eq!(data.rate_of("a"), (850, 100));
            assert_eq!(data.rows, [0, 1]);
            data.sync_at(
                Some(snapshot((1, 2), (1, 2))),
                Arc::default(),
                Default::default(),
                now + Duration::from_secs(5),
            );
            assert_eq!(data.rate_of("a"), (0, 0));
            data.sync_at(
                Some(snapshot((2000, 1100), (1200, 1000))),
                Arc::default(),
                Default::default(),
                now + Duration::from_secs(20),
            );
            assert_eq!(data.rate_of("a"), (0, 0));
        });
    });
    cx.update(|_, cx| {
        let snapshot = table.read(cx).delegate().snapshot.clone();
        view.update(cx, |view, cx| {
            view.state.connections = snapshot;
            view.set_connections_layout(ConnectionLayout::Table, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let head = cx.debug_bounds("connection-header-1").unwrap();
    // Drag the actual header divider, then pass another realtime snapshot through MainView.
    let edge = point(head.left() + px(260. - 6.), head.center().y);
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        edge + point(px(70.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    cx.run_until_parked();
    cx.simulate_mouse_move(
        edge + point(px(72.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    cx.run_until_parked();
    cx.simulate_mouse_up(
        edge + point(px(72.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    let width = cx.update(|_, cx| table.read(cx).delegate().columns[1].width);
    assert!(
        width > px(300.),
        "drag must resize the target column: {width:?}"
    );
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.connections = Some(snapshot((2200, 1200), (1300, 1100)));
            view.sync_connections(cx);
        })
    });
    cx.run_until_parked();
    let resized = cx.debug_bounds("connection-header-1").unwrap();
    assert!(resized.size.width > head.size.width + px(40.));
    cx.update(|_, cx| {
        table.update(cx, |table, cx| {
            table.delegate_mut().set_language(Lang::ZhCn);
            table.refresh(cx);
            assert_eq!(table.delegate().columns[1].width, width);
        })
    });
}

#[gpui_kit::test]
fn group_clones_share_storage_and_close_the_displayed_ids_after_refresh(cx: &mut TestAppContext) {
    use crate::{domain::RuntimeCommand, ui::UiRequest};

    cx.update(gpui_kit::init);
    for selector in [
        "close-connection-group-0",
        "connections-inspector-close-group",
    ] {
        let (tx, rx) = mpsc::sync_channel(32);
        let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.state.page = Page::Connections;
                view.state.connections = Some(snapshot((1, 2), (3, 4)));
                view.sync_connections(cx);
                view.set_connections_group_by(ConnectionGroupBy::Chain, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        let close = cx.debug_bounds(selector).unwrap();
        cx.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::default());

        // Mouse-down can repaint. Refresh the model after it, before the displayed button fires.
        cx.update(|_, cx| {
            let table = view.read(cx).connections_table.clone();
            table.update(cx, |table, _| {
                let d = table.delegate_mut();
                let displayed = d.card_groups[0].clone();
                assert!(Rc::ptr_eq(&displayed, &d.card_groups[0]));
                let mut next = snapshot((1, 2), (3, 4));
                Arc::get_mut(&mut next).unwrap().connections[0].id = "replacement".into();
                d.sync(Some(next), Arc::default(), Default::default());
                assert_eq!(d.card_groups[0].key, displayed.key);
                assert_eq!(d.card_groups[0].active_ids, ["replacement", "b"]);
                assert_eq!(displayed.active_ids, ["a", "b"]);
            });
        });

        cx.simulate_mouse_up(close.center(), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let closed: Vec<_> = rx
            .try_iter()
            .filter_map(|env| match env.request {
                UiRequest::Runtime(RuntimeCommand::CloseConnection { id }) => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(closed, ["a", "b"], "{selector}");
    }
}

#[gpui_kit::test]
fn pause_closed_history_and_grouped_cards_work_end_to_end(cx: &mut TestAppContext) {
    use crate::domain::RuntimeCommand;
    use crate::ui::UiRequest;
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1080.), px(720.)));
    let first = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "c1".into(),
                host: "chatgpt.com".into(),
                network: "tcp".into(),
                chains: vec!["KR-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "chatgpt.com".into(),
                upload: 100,
                download: 500,
                start: "2026-12-06T00:00:00Z".into(),
                ..Default::default()
            },
            Connection {
                id: "c2".into(),
                host: "chatgpt.com".into(),
                network: "tcp".into(),
                chains: vec!["KR-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "chatgpt.com".into(),
                upload: 200,
                download: 800,
                start: "2026-12-06T00:00:05Z".into(),
                ..Default::default()
            },
            Connection {
                id: "c3".into(),
                host: "example.org".into(),
                network: "udp".into(),
                chains: vec!["DIRECT".into()],
                rule: "Match".into(),
                upload: 50,
                download: 150,
                start: "2026-12-06T00:00:10Z".into(),
                ..Default::default()
            },
        ],
        connection_count: 3,
        upload_total: 350,
        download_total: 1450,
    });
    let second = Arc::new(ConnectionSnapshot {
        connections: vec![first.connections[0].clone()],
        connection_count: 1,
        upload_total: 350,
        download_total: 1450,
    });

    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Connections;
            view.state.connections = Some(first.clone());
            view.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Group by host collapses 2 chatgpt.com rows into one group with aggregated totals.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.set_connections_group_by(ConnectionGroupBy::Host, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.read(cx);
        let d = table.delegate();
        assert_eq!(d.layout, ConnectionLayout::Radar);
        assert_eq!(d.card_groups.len(), 2);
        let chatgpt = d
            .card_groups
            .iter()
            .find(|g| g.title == "chatgpt.com")
            .unwrap();
        assert_eq!(chatgpt.items.len(), 2);
        assert_eq!(chatgpt.upload, 300);
        assert_eq!(chatgpt.download, 1300);
        assert_eq!(d.card_items.len(), 2);
    });

    // Expanding all reveals child rows under each group header.
    let expand = cx.debug_bounds("connections-expand-all").unwrap();
    cx.simulate_click(expand.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.read(cx);
        assert_eq!(table.delegate().card_items.len(), 5);
    });

    // Closing a group dispatches close commands for every active connection in that group.
    let close_group = cx.debug_bounds("close-connection-group-0").unwrap();
    cx.simulate_click(close_group.center(), Modifiers::default());
    cx.run_until_parked();
    let closed_ids: Vec<String> = rx
        .try_iter()
        .filter_map(|env| match env.request {
            UiRequest::Runtime(RuntimeCommand::CloseConnection { id }) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(closed_ids.len(), 2);
    cx.update(|window, cx| {
        let table = view.read(cx).connections_table.read(cx);
        assert!(
            table.delegate().all_groups_expanded(),
            "clicking close-group button must not collapse the group"
        );
        assert!(
            !window.has_active_sheet(cx),
            "clicking close-group button must not open details sheet"
        );
    });

    // In flat card view, clicking close button must not open the connection details sheet.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.set_connections_group_by(ConnectionGroupBy::None, cx);
        });
    });
    cx.run_until_parked();
    let close_first = cx.debug_bounds("close-connection-0").unwrap();
    cx.simulate_click(close_first.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|env| matches!(
        env.request,
        UiRequest::Runtime(RuntimeCommand::CloseConnection { .. })
    )));
    cx.update(|window, cx| {
        assert!(
            !window.has_active_sheet(cx),
            "clicking card close button must not open details sheet"
        );
    });

    // Pausing freezes the active view even when a new snapshot arrives, and resuming catches up
    // while recording disappeared connections into the Closed tab.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.toggle_connections_pause(cx);
            view.state.connections = Some(second.clone());
            view.sync_connections(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.read(cx);
        assert!(table.delegate().paused);
        assert_eq!(table.delegate().rows.len(), 3);
        assert!(table.delegate().closed.is_empty());
    });

    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.toggle_connections_pause(cx);
            view.set_connections_tab(ConnectionTab::Closed, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.read(cx);
        let d = table.delegate();
        assert!(!d.paused);
        assert_eq!(d.closed.len(), 2);
        assert_eq!(d.rows.len(), 2);
    });

    let clear_closed = cx.debug_bounds("clear-closed-connections").unwrap();
    cx.simulate_click(clear_closed.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.read(cx);
        assert!(table.delegate().closed.is_empty());
        assert!(table.delegate().rows.is_empty());
    });

    // Receiving disconnect (None) while paused must clear the active view upon resume.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.set_connections_tab(ConnectionTab::Active, cx);
            view.toggle_connections_pause(cx);
            view.state.connections = None;
            view.sync_connections(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .connections_table
                .read(cx)
                .delegate()
                .snapshot
                .is_some()
        );
    });
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.toggle_connections_pause(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .connections_table
                .read(cx)
                .delegate()
                .snapshot
                .is_none()
        );
    });
}

#[gpui_kit::test]
fn pin_route_works_from_active_closed_and_details_and_dispatches_undo(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = std::sync::mpsc::sync_channel(32);
    let view_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = view_slot.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Connections;
            v.state
                .daemon_capabilities
                .push(crate::ipc::protocol::PIN_ROUTE.into());
            v.state.proxies = std::sync::Arc::new(crate::domain::ProxySnapshot {
                groups: vec![crate::domain::ProxyGroup {
                    name: "PROXY".into(),
                    kind: "Selector".into(),
                    selected: Some("JP-01".into()),
                    members: vec!["JP-01".into()],
                }],
                proxies: Default::default(),
            });
            v.state.connections = Some(std::sync::Arc::new(ConnectionSnapshot {
                upload_total: 100,
                download_total: 200,
                connection_count: 1,
                connections: vec![Connection {
                    id: "c-1".into(),
                    host: "api.github.com".into(),
                    destination: "140.82.113.6:443".into(),
                    chains: vec!["PROXY".into()],
                    upload: 100,
                    download: 200,
                    ..Default::default()
                }],
            }));
            v.sync_connections(cx);
        });
        *slot.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();

    // 1) Row omits the '+' pin column; Pin Route is triggered from the right inspector -> opens dialog -> defaults to exact DOMAIN + DIRECT -> dispatches PinConnectionRule.
    assert!(
        cx.debug_bounds("pin-connection-0").is_none(),
        "connection rows must not render the '+' quick-pin column"
    );
    let pin_btn = cx
        .debug_bounds("connections-inspector-pin")
        .expect("right live inspector must show pin route button");
    cx.simulate_click(pin_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let confirm = cx
        .debug_bounds("pin-route-confirm")
        .expect("pin route dialog confirm button must render");
    cx.simulate_click(confirm.center(), Modifiers::default());
    cx.run_until_parked();

    let first_env = rx.try_recv().expect("pin request dispatched");
    assert!(matches!(
        &first_env.request,
        crate::ui::UiRequest::Profile(crate::domain::AppCommand::PinConnectionRule { request })
            if request.match_kind == crate::domain::PinMatchKind::Domain
                && request.pattern == "api.github.com"
                && request.target == "DIRECT"
    ));
    let crate::ui::UiRequest::Profile(first_cmd) = first_env.request.clone() else {
        unreachable!();
    };
    while rx.try_recv().is_ok() {}

    // 2) Applying PinnedRule response shows floating Undo notification with zero layout shift,
    //    and clicking Undo dispatches UndoLastPinnedRule.
    let baseline_summary = cx
        .debug_bounds("connections-summary-strip")
        .expect("summary strip before pin");
    let baseline_filters = cx
        .debug_bounds("connections-filters")
        .expect("filters before pin");
    let baseline_list = cx
        .debug_bounds("connections-card-list")
        .expect("card list before pin");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            let rule = "DOMAIN-SUFFIX,github.com,DIRECT".to_owned();
            v.state
                .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                    &first_env,
                    crate::ui::UiResponse::Profile {
                        request: first_cmd,
                        result: Ok(crate::domain::AppCommandResult {
                            output: crate::domain::AppCommandOutput::PinnedRule {
                                rule: rule.clone(),
                                profile_id: None,
                                enabled: Some(true),
                            },
                            summary: "Pinned".into(),
                        }),
                    },
                ));
            v.push_pinned_rule_notification(
                rule,
                super::pin::PinnedRuleNoticeKind::Normal,
                window,
                cx,
            );
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("connections-pin-banner").is_none(),
        "pinning must not insert an inline banner that shifts Connections layout"
    );
    assert_eq!(
        cx.debug_bounds("connections-summary-strip").unwrap(),
        baseline_summary
    );
    assert_eq!(
        cx.debug_bounds("connections-filters").unwrap(),
        baseline_filters
    );
    assert_eq!(
        cx.debug_bounds("connections-card-list").unwrap(),
        baseline_list
    );

    let undo_btn = cx
        .debug_bounds("connections-undo-pin-rule")
        .expect("undo action button must be visible in floating notification after pinning");
    cx.simulate_click(undo_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let undo_env = rx.try_recv().expect("undo request dispatched");
    assert!(matches!(
        undo_env.request,
        crate::ui::UiRequest::Profile(crate::domain::AppCommand::UndoLastPinnedRule)
    ));
    while rx.try_recv().is_ok() {}

    // Undo toast stays open while in-flight and remains retryable if backend rejects transiently.
    assert!(
        cx.debug_bounds("connections-undo-pin-rule").is_some(),
        "undo notification must remain visible until UndoLastPinnedRule succeeds"
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            assert!(v.state.last_pinned_rule.is_some());
            v.state
                .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                    &undo_env,
                    crate::ui::UiResponse::Profile {
                        request: crate::domain::AppCommand::UndoLastPinnedRule,
                        result: Err(crate::domain::AppError::new(
                            crate::domain::ErrorCode::PlatformFailed,
                            "verification busy",
                        )),
                    },
                ));
            super::pin::refresh_pinned_rule_notification(window, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let retry_undo_btn = cx
        .debug_bounds("connections-undo-pin-rule")
        .expect("undo action must remain retryable after transient failure");
    cx.simulate_click(retry_undo_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let retry_env = rx.try_recv().expect("retry undo request dispatched");
    assert!(matches!(
        retry_env.request,
        crate::ui::UiRequest::Profile(crate::domain::AppCommand::UndoLastPinnedRule)
    ));
    while rx.try_recv().is_ok() {}

    // Once UndoLastPinnedRule succeeds, last_pinned_rule clears and the toast dismisses cleanly.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state
                .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                    &retry_env,
                    crate::ui::UiResponse::Profile {
                        request: crate::domain::AppCommand::UndoLastPinnedRule,
                        result: Ok(crate::domain::AppCommandResult {
                            output: crate::domain::AppCommandOutput::None,
                            summary: "Undone".into(),
                        }),
                    },
                ));
            assert!(v.state.last_pinned_rule.is_none());
            super::pin::clear_pinned_rule_notification(window, cx);
            cx.notify();
        });
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(cx.debug_bounds("connections-undo-pin-rule").is_none());

    // 3) Closed tab also retains Pin Route button and details sheet Pin Route action.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(std::sync::Arc::new(ConnectionSnapshot {
                upload_total: 0,
                download_total: 0,
                connection_count: 0,
                connections: Vec::new(),
            }));
            v.sync_connections(cx);
            v.set_connections_tab(ConnectionTab::Closed, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("pin-connection-0").is_none(),
        "closed card must not render the '+' quick-pin column"
    );
    assert!(
        cx.debug_bounds("connections-inspector-pin").is_some(),
        "right live inspector must expose pin route action on closed tab too"
    );

    // 4) Without PIN_ROUTE capability, dispatching PinConnectionRule or UndoLastPinnedRule fails locally.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.daemon_capabilities.clear();
            v.dispatch(UiAction::UndoLastPinnedRule, cx);
            assert!(v.state.last_error.is_some());
        });
    });
    assert!(rx.try_recv().is_err());
}

#[gpui_kit::test]
fn three_views_aggregate_dimensions_and_outbound_quick_filters(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.update(|window, _| window.activate_window());

    let snap = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "p1".into(),
                host: "api.openai.com".into(),
                destination: "104.18.0.1:443".into(),
                network: "tcp".into(),
                process: "Arc".into(),
                chains: vec!["JP-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "openai.com".into(),
                upload: 1_000,
                download: 9_000,
                start: "2026-12-23T00:00:00Z".into(),
                ..Default::default()
            },
            Connection {
                id: "p2".into(),
                host: "api.openai.com".into(),
                destination: "104.18.0.2:443".into(),
                network: "tcp".into(),
                process: "Codex".into(),
                chains: vec!["JP-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "openai.com".into(),
                upload: 500,
                download: 2_500,
                start: "2026-12-23T00:00:01Z".into(),
                ..Default::default()
            },
            Connection {
                id: "d1".into(),
                host: "cdn.local.test".into(),
                destination: "192.168.1.5:80".into(),
                network: "tcp".into(),
                process: "Arc".into(),
                chains: vec!["DIRECT".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "local.test".into(),
                upload: 200,
                download: 800,
                start: "2026-12-23T00:00:02Z".into(),
                ..Default::default()
            },
            Connection {
                id: "t1".into(),
                host: "mac-studio.tail.ts.net".into(),
                destination: "100.64.0.10:7443".into(),
                network: "udp".into(),
                process: "Safari".into(),
                chains: vec!["Verge-Tailscale".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "ts.net".into(),
                upload: 400,
                download: 1_600,
                start: "2026-12-23T00:00:03Z".into(),
                ..Default::default()
            },
        ],
        connection_count: 4,
        upload_total: 2_100,
        download_total: 13_900,
    });

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snap.clone());
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Default Radar (By domain) aggregates 4 connections into 3 domain groups and reports accurate outbound counts.
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.read(cx);
        let d = table.delegate();
        assert_eq!(d.layout, ConnectionLayout::Radar);
        assert_eq!(d.radar_group_by, RadarGroupBy::Host);
        assert_eq!(d.outbound_counts(), (2, 1, 1));
        assert_eq!(d.card_groups.len(), 3);
        let share_sum: f32 = d.card_groups.iter().map(|g| g.share_ratio).sum();
        assert!((share_sum - 1.0).abs() < 0.01);
        let ts = d
            .card_groups
            .iter()
            .find(|g| g.title == "mac-studio.tail.ts.net")
            .unwrap();
        assert_eq!(ts.outbound, ConnectionOutboundKind::Tailscale);
    });

    // 2) Switch Radar dimensions: By chain -> By process -> By domain.
    let chain_btn = cx.debug_bounds("connections-radar-chain").unwrap();
    cx.simulate_click(chain_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.radar_group_by, RadarGroupBy::Chain);
        assert_eq!(d.card_groups.len(), 3);
    });

    let proc_btn = cx.debug_bounds("connections-radar-process").unwrap();
    cx.simulate_click(proc_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.radar_group_by, RadarGroupBy::Process);
        assert_eq!(d.card_groups.len(), 3);
        let arc_group = d.card_groups.iter().find(|g| g.title == "Arc").unwrap();
        assert_eq!(arc_group.items.len(), 2);
    });

    // 3) Outbound quick filters: Proxy / Direct / Tailscale / All.
    for (selector, expected_rows, expected_outbound) in [
        (
            "connections-outbound-proxy",
            2usize,
            ConnectionOutboundFilter::Proxy,
        ),
        (
            "connections-outbound-direct",
            1usize,
            ConnectionOutboundFilter::Direct,
        ),
        (
            "connections-outbound-tailscale",
            1usize,
            ConnectionOutboundFilter::Tailscale,
        ),
        (
            "connections-outbound-all",
            4usize,
            ConnectionOutboundFilter::All,
        ),
    ] {
        let pill = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(pill.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.filters.connections.outbound, expected_outbound);
            assert_eq!(
                v.connections_table.read(cx).delegate().rows.len(),
                expected_rows,
                "quick filter {selector}"
            );
        });
    }

    // 4) Three-view switching: Stream -> Table -> Radar.
    let stream_btn = cx.debug_bounds("connections-view-stream").unwrap();
    cx.simulate_click(stream_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.layout, ConnectionLayout::Stream);
        assert_eq!(d.stream_group_by, ConnectionGroupBy::None);
        assert_eq!(d.card_items.len(), 4);
    });
    assert!(cx.debug_bounds("connections-group-host").is_some());
    assert!(cx.debug_bounds("connections-group-chain").is_some());

    let table_btn = cx.debug_bounds("connections-view-table").unwrap();
    cx.simulate_click(table_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.layout, ConnectionLayout::Table);
    });
    assert!(cx.debug_bounds("connections-table-view").is_some());

    let radar_btn = cx.debug_bounds("connections-view-radar").unwrap();
    cx.simulate_click(radar_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.layout, ConnectionLayout::Radar);
        assert_eq!(d.radar_group_by, RadarGroupBy::Process);
    });
}

#[gpui_kit::test]
fn inspector_switches_states_handles_vanished_selection_and_animates_with_zero_idle_frames(
    cx: &mut TestAppContext,
) {
    use crate::domain::RuntimeCommand;
    use crate::ui::UiRequest;
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(false);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    let c1 = Connection {
        id: "c1".into(),
        host: "api.github.com".into(),
        destination: "140.82.113.6:443".into(),
        network: "tcp".into(),
        process: "git".into(),
        chains: vec!["HK-01".into(), "Proxy".into()],
        rule: "DomainSuffix".into(),
        rule_payload: "github.com".into(),
        upload: 300,
        download: 1200,
        start: "2026-12-23T00:00:00Z".into(),
        ..Default::default()
    };
    let c2 = Connection {
        id: "c2".into(),
        host: "api.github.com".into(),
        destination: "140.82.113.7:443".into(),
        network: "tcp".into(),
        process: "curl".into(),
        chains: vec!["HK-01".into(), "Proxy".into()],
        rule: "DomainSuffix".into(),
        rule_payload: "github.com".into(),
        upload: 100,
        download: 400,
        start: "2026-12-23T00:00:02Z".into(),
        ..Default::default()
    };

    cx.update(|window, _| window.activate_window());

    // 0) Entering Connections with 0 connections must NOT open or render the right-hand inspector.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: Vec::new(),
                connection_count: 0,
                upload_total: 0,
                download_total: 0,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("connections-inspector").is_none(),
        "empty active connections page must not render right-hand details panel"
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_tab(ConnectionTab::Closed, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("connections-inspector").is_none(),
        "empty closed connections page must not render right-hand details panel"
    );

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_tab(ConnectionTab::Active, cx);
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![c1.clone(), c2.clone()],
                connection_count: 2,
                upload_total: 400,
                download_total: 1600,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Radar auto-selects first group and renders Group Aggregate inspector state.
    assert!(cx.debug_bounds("connections-inspector").is_some());
    assert!(cx.debug_bounds("connections-inspector-group").is_some());
    assert!(cx.debug_bounds("connections-inspector-pin").is_some());
    assert!(
        cx.debug_bounds("connections-inspector-close-group")
            .is_some()
    );

    // Click group row to expand it, then click child c2 -> switches inspector to Single Connection state.
    let group_row = cx.debug_bounds("connection-group-0").unwrap();
    cx.simulate_click(group_row.center(), Modifiers::default());
    cx.run_until_parked();
    let child_c2 = cx
        .debug_bounds("connection-child-c2")
        .expect("expanded radar group must render child c2");
    cx.simulate_click(child_c2.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("connections-inspector-connection")
            .is_some(),
        "clicking child connection switches inspector to single connection view"
    );
    let close_one = cx
        .debug_bounds("connections-inspector-close")
        .expect("single connection inspector exposes close button");
    cx.simulate_click(close_one.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|env| matches!(
        env.request,
        UiRequest::Runtime(RuntimeCommand::CloseConnection { id }) if id == "c2"
    )));

    // 2) Safe fallback when selected connection disappears, and clean empty inspector when list empties.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![c1.clone()],
                connection_count: 1,
                upload_total: 300,
                download_total: 1200,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("connections-inspector-group").is_some(),
        "disappeared child selection safely falls back to first visible radar group"
    );

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: Vec::new(),
                connection_count: 0,
                upload_total: 0,
                download_total: 0,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("connections-inspector").is_none(),
        "inspector must hide automatically when connection list becomes empty"
    );
    assert!(cx.debug_bounds("connections-inspector-empty").is_none());
    assert!(cx.debug_bounds("connections-inspector-pin").is_none());
    assert!(cx.debug_bounds("connections-inspector-close").is_none());

    // Restore an active connection so the inspector reappears for toggle/animation tests.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![c1.clone()],
                connection_count: 1,
                upload_total: 300,
                download_total: 1200,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("connections-inspector").is_some());

    // 3) Smooth collapsible animation converges cleanly to 0 idle frames & supports mid-flight interruption.
    let toggle = cx.debug_bounds("connections-inspector-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        let insp = &view.read(cx).connections_inspector;
        assert!(
            insp.is_animating(),
            "expected animating: active={} reduce_motion={} eff_open={} progress={} toggle={toggle:?} viewport={:?}",
            window.is_window_active(),
            cx.reduce_motion(),
            insp.is_effectively_open(),
            insp.progress(),
            window.viewport_size(),
        );
        assert!(insp.frames_requested() >= 1);
    });
    // Advance halfway and interrupt by toggling back open.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.connections_inspector.advance_test_time_ms(70.0);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let mid_progress = cx.update(|_, cx| view.read(cx).connections_inspector.progress());
    assert!(mid_progress > 0.05 && mid_progress < 0.95);

    // Interrupt mid-close by toggling back open, then advance past duration to settle at 1.0.
    let toggle = cx.debug_bounds("connections-inspector-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.connections_inspector.advance_test_time_ms(260.0);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            assert!(!v.connections_inspector.is_animating());
            assert_eq!(v.connections_inspector.progress(), 1.0);
            v.connections_inspector.reset_frames_requested();
        });
    });
    cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).connections_inspector.frames_requested(),
            0,
            "settled inspector must schedule zero idle animation frames"
        );
    });

    // 4) Navigating away from Connections settles any in-flight animation immediately.
    let toggle = cx.debug_bounds("connections-inspector-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert!(view.read(cx).connections_inspector.is_animating()));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate(Page::Home, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let insp = &view.read(cx).connections_inspector;
        assert!(!insp.is_animating());
        assert_eq!(insp.progress(), 0.0);
    });

    // 5) Reduce motion snaps instantaneously with zero animation frames.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.navigate(Page::Connections, cx);
            v.connections_inspector.reset_frames_requested();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let toggle = cx.debug_bounds("connections-inspector-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let insp = &view.read(cx).connections_inspector;
        assert!(!insp.is_animating());
        assert_eq!(insp.progress(), 1.0);
        assert_eq!(insp.frames_requested(), 0);
    });
    assert!(cx.debug_bounds("connections-inspector").is_some());
}

#[gpui_kit::test]
fn narrow_960x640_auto_collapses_inspector_and_falls_back_to_sheet(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![Connection {
                    id: "narrow-1".into(),
                    host: "example.com".into(),
                    destination: "93.184.216.34:443".into(),
                    network: "tcp".into(),
                    process: "Safari".into(),
                    chains: vec!["DIRECT".into()],
                    ..Default::default()
                }],
                connection_count: 1,
                upload_total: 100,
                download_total: 200,
            }));
            v.sync_connections(cx);
            v.set_connections_layout(ConnectionLayout::Stream, cx);
            cx.notify();
        });
    });

    // Wide desktop shows docked inspector.
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    let insp_bounds = cx
        .debug_bounds("connections-inspector")
        .expect("desktop wide viewport docks right live inspector");
    assert!((insp_bounds.size.width - px(metrics::CONNECTIONS_INSPECTOR_WIDTH)).abs() <= px(1.));

    // Narrow 960x640 with expanded sidebar (content width 748px < 840px) auto-collapses inspector
    // and opens the details Sheet when clicking a connection row.
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("connections-inspector").is_none(),
        "narrow 960x640 must auto-collapse docked inspector"
    );
    let row = cx.debug_bounds("connection-row-0").unwrap();
    cx.simulate_click(row.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(
            window.has_active_sheet(cx),
            "clicking a connection row on narrow viewport opens details sheet"
        );
    });
}

#[gpui_kit::test]
fn table_row_highlight_tracks_selected_connection_id_across_reordering_and_disappearance(
    cx: &mut TestAppContext,
) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    let mk = |id: &str, host: &str, download: u64| Connection {
        id: id.into(),
        host: host.into(),
        download,
        ..Default::default()
    };
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.set_connections_layout(ConnectionLayout::Table, cx);
            v.set_connections_sort(ConnectionSortKey::Download, cx);
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![
                    mk("c1", "alpha.test", 300),
                    mk("c2", "beta.test", 200),
                    mk("c3", "gamma.test", 100),
                ],
                connection_count: 3,
                upload_total: 0,
                download_total: 600,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Select row 2 ("c3") in TableState -> inspector tracks "c3".
    let table = cx.update(|_, cx| view.read(cx).connections_table.clone());
    cx.update(|_, cx| {
        table.update(cx, |t, cx| t.set_selected_row(2, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let t = table.read(cx);
        assert_eq!(t.selected_row(), Some(2));
        assert_eq!(
            t.delegate().selected,
            Some(ConnectionSelection::Connection("c3".into()))
        );
    });

    // Live snapshot spikes "c3" download so "c3" jumps from row 2 to row 0.
    // TableState highlight MUST move to row 0 to stay locked with inspector ID "c3".
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![
                    mk("c1", "alpha.test", 300),
                    mk("c2", "beta.test", 200),
                    mk("c3", "gamma.test", 9_000),
                ],
                connection_count: 3,
                upload_total: 0,
                download_total: 9_500,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let t = table.read(cx);
        assert_eq!(
            t.delegate().selected,
            Some(ConnectionSelection::Connection("c3".into()))
        );
        assert_eq!(
            t.selected_row(),
            Some(0),
            "table highlight must follow selected connection ID after live reorder"
        );
    });

    // When "c3" disappears, fallback selects row 0 ("c1") and keeps TableState highlight in sync.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![mk("c1", "alpha.test", 300), mk("c2", "beta.test", 200)],
                connection_count: 2,
                upload_total: 0,
                download_total: 500,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let t = table.read(cx);
        assert_eq!(
            t.delegate().selected,
            Some(ConnectionSelection::Connection("c1".into()))
        );
        assert_eq!(t.selected_row(), Some(0));
    });

    // When snapshot becomes empty, TableState clears row selection too.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: Vec::new(),
                connection_count: 0,
                upload_total: 0,
                download_total: 0,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let t = table.read(cx);
        assert_eq!(t.delegate().selected, None);
        assert_eq!(t.selected_row(), None);
    });
}

#[gpui_kit::test]
fn toolbar_sort_and_table_header_sort_stay_unified_across_all_columns(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.set_connections_layout(ConnectionLayout::Table, cx);
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![
                    Connection {
                        id: "c1".into(),
                        process: "Safari".into(),
                        host: "b.test".into(),
                        rule: "Match".into(),
                        chains: vec!["US-01".into()],
                        upload: 100,
                        download: 500,
                        ..Default::default()
                    },
                    Connection {
                        id: "c2".into(),
                        process: "Arc".into(),
                        host: "a.test".into(),
                        rule: "DomainSuffix".into(),
                        chains: vec!["DIRECT".into()],
                        upload: 400,
                        download: 200,
                        ..Default::default()
                    },
                ],
                connection_count: 2,
                upload_total: 500,
                download_total: 700,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let table = cx.update(|_, cx| view.read(cx).connections_table.clone());

    // 1) All 8 sortable columns map cleanly between table header sort and ConnectionSortKey.
    let upload_rate_ix = ConnectionSortKey::ALL
        .iter()
        .position(|&key| key == ConnectionSortKey::UploadRate)
        .unwrap();
    let download_rate_ix = ConnectionSortKey::ALL
        .iter()
        .position(|&key| key == ConnectionSortKey::DownloadRate)
        .unwrap();
    let upload_ix = ConnectionSortKey::ALL
        .iter()
        .position(|&key| key == ConnectionSortKey::Upload)
        .unwrap();
    let download_ix = ConnectionSortKey::ALL
        .iter()
        .position(|&key| key == ConnectionSortKey::Download)
        .unwrap();
    assert!(
        upload_rate_ix < download_rate_ix,
        "UploadRate must precede DownloadRate in sort menu"
    );
    assert!(
        upload_ix < download_ix,
        "Upload must precede Download in sort menu"
    );
    for (col_ix, expected_key) in [
        (0usize, ConnectionSortKey::Process),
        (1, ConnectionSortKey::Target),
        (2, ConnectionSortKey::Rule),
        (3, ConnectionSortKey::Chains),
        (4, ConnectionSortKey::Upload),
        (5, ConnectionSortKey::Download),
        (6, ConnectionSortKey::UploadRate),
        (7, ConnectionSortKey::DownloadRate),
    ] {
        assert_eq!(
            ConnectionSortKey::from_table_column(col_ix),
            Some(expected_key)
        );
        assert_eq!(expected_key.table_column(), Some(col_ix));
        cx.update(|window, cx| {
            table.update(cx, |t, cx| {
                t.delegate_mut()
                    .perform_sort(col_ix, ColumnSort::Ascending, window, cx);
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let d = table.read(cx).delegate();
            assert_eq!(d.sort_key, expected_key);
            assert!(!d.sort_desc);
            assert_eq!(d.columns[col_ix].sort, Some(ColumnSort::Ascending));
            for (other, column) in d.columns.iter().enumerate().take(8) {
                if other != col_ix {
                    assert_eq!(column.sort, Some(ColumnSort::Default));
                }
            }
        });
    }

    // 2) Switching sort via toolbar updates delegate columns AND refreshes cached TableState headers.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_sort(ConnectionSortKey::Process, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = table.read(cx).delegate();
        assert_eq!(d.sort_key, ConnectionSortKey::Process);
        assert_eq!(d.columns[0].sort, Some(ColumnSort::Ascending));
        assert_eq!(d.columns[7].sort, Some(ColumnSort::Default));
        assert_eq!(d.rows, vec![1, 0]);
    });

    // Toggling sort direction flips Process to Descending and reverses row order.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_connections_sort_direction(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = table.read(cx).delegate();
        assert_eq!(d.columns[0].sort, Some(ColumnSort::Descending));
        assert_eq!(d.rows, vec![0, 1]);
    });

    // Selecting a non-column sort (LiveRate) clears all column header sort indicators.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_sort(ConnectionSortKey::LiveRate, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = table.read(cx).delegate();
        assert_eq!(d.sort_key, ConnectionSortKey::LiveRate);
        for column in d.columns.iter().take(8) {
            assert_eq!(column.sort, Some(ColumnSort::Default));
        }
    });
}

#[gpui_kit::test]
fn tailscale_outbound_uses_proxy_snapshot_kind_without_substring_false_positives(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ProxyDetails, ProxySnapshot};
    use gpui_kit::component::Root;
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.proxies = Arc::new(ProxySnapshot {
                groups: Vec::new(),
                proxies: BTreeMap::from([
                    (
                        "HK-01".into(),
                        ProxyDetails {
                            kind: "Shadowsocks".into(),
                            ..Default::default()
                        },
                    ),
                    (
                        "My-Tailscale-Proxy".into(),
                        ProxyDetails {
                            kind: "Selector".into(),
                            ..Default::default()
                        },
                    ),
                    (
                        "Office-Mesh".into(),
                        ProxyDetails {
                            kind: "Tailscale".into(),
                            ..Default::default()
                        },
                    ),
                ]),
            });
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![
                    Connection {
                        id: "fake-ts".into(),
                        host: "proxy.example.com".into(),
                        chains: vec!["HK-01".into(), "My-Tailscale-Proxy".into()],
                        upload: 100,
                        download: 200,
                        ..Default::default()
                    },
                    Connection {
                        id: "custom-ts".into(),
                        host: "nas.internal".into(),
                        chains: vec!["Office-Mesh".into(), "Corp".into()],
                        upload: 150,
                        download: 350,
                        ..Default::default()
                    },
                    Connection {
                        id: "direct-1".into(),
                        host: "lan.local".into(),
                        chains: vec!["DIRECT".into()],
                        upload: 50,
                        download: 50,
                        ..Default::default()
                    },
                ],
                connection_count: 3,
                upload_total: 300,
                download_total: 600,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.outbound_counts(), (1, 1, 1));
        let fake_group = d
            .card_groups
            .iter()
            .find(|g| g.title == "proxy.example.com")
            .unwrap();
        assert_eq!(fake_group.outbound, ConnectionOutboundKind::Proxy);
        let real_ts_group = d
            .card_groups
            .iter()
            .find(|g| g.title == "nas.internal")
            .unwrap();
        assert_eq!(real_ts_group.outbound, ConnectionOutboundKind::Tailscale);
    });

    // Tailscale quick filter matches ONLY custom-ts (kind: Tailscale), not My-Tailscale-Proxy.
    let ts_pill = cx.debug_bounds("connections-outbound-tailscale").unwrap();
    cx.simulate_click(ts_pill.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.rows.len(), 1);
        let (conn, _, _) = d.entry(d.rows[0]).unwrap();
        assert_eq!(conn.id, "custom-ts");
    });

    // Proxy quick filter matches ONLY fake-ts.
    let proxy_pill = cx.debug_bounds("connections-outbound-proxy").unwrap();
    cx.simulate_click(proxy_pill.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let d = view.read(cx).connections_table.read(cx).delegate();
        assert_eq!(d.rows.len(), 1);
        let (conn, _, _) = d.entry(d.rows[0]).unwrap();
        assert_eq!(conn.id, "fake-ts");
    });
}

#[gpui_kit::test]
fn group_close_over_32_connections_drains_via_bounded_queue_without_dropping_requests(
    cx: &mut TestAppContext,
) {
    use crate::domain::{RuntimeCommand, RuntimeCommandOutput, RuntimeCommandResult};
    use crate::ui::{UiRequest, UiResponse, UiResponseEnvelope};
    use gpui_kit::component::Root;
    use std::{cell::RefCell, collections::HashSet, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    const GROUP_SIZE: usize = 42;
    let connections: Vec<Connection> = (0..GROUP_SIZE)
        .map(|ix| Connection {
            id: format!("conn-{ix:02}"),
            host: "heavy.example.com".into(),
            chains: vec!["HK-01".into(), "Proxy".into()],
            upload: 10,
            download: 20,
            ..Default::default()
        })
        .collect();

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connection_count: connections.len(),
                upload_total: 420,
                download_total: 840,
                connections,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // Click close-group on a 42-connection group (> MAX_PENDING=32).
    let close_group = cx.debug_bounds("close-connection-group-0").unwrap();
    cx.simulate_click(close_group.center(), Modifiers::default());
    cx.run_until_parked();

    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            v.state.last_error.is_none(),
            "bounded group close must never trigger connection.busy"
        );
        assert!(
            v.state.pending_request_count() <= 32,
            "in-flight close requests must stay within MAX_PENDING"
        );
    });

    // Drain every dispatched CloseConnection and feed back responses so the queue pumps all 42.
    let mut closed_ids: HashSet<String> = HashSet::new();
    for _ in 0..100 {
        let batch: Vec<_> = rx.try_iter().collect();
        if batch.is_empty() {
            break;
        }
        for env in batch {
            let UiRequest::Runtime(RuntimeCommand::CloseConnection { ref id }) = env.request else {
                continue;
            };
            let id = id.clone();
            assert!(
                closed_ids.insert(id.clone()),
                "duplicate close request for {id}"
            );
            let resp = UiResponseEnvelope::for_request(
                &env,
                UiResponse::Runtime {
                    request: RuntimeCommand::CloseConnection { id },
                    result: Ok(RuntimeCommandResult {
                        output: RuntimeCommandOutput::None,
                        summary: String::new(),
                    }),
                },
            );
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    let req_id = resp.request_id;
                    v.state.apply_response_envelope(resp);
                    v.pump_close_connections_after_response(req_id, cx);
                });
            });
        }
        cx.run_until_parked();
    }

    assert_eq!(
        closed_ids.len(),
        GROUP_SIZE,
        "every single active connection in a 42-connection group must be dispatched"
    );
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.state.last_error.is_none());
        assert_eq!(v.state.pending_request_count(), 0);
    });
}

#[gpui_kit::test]
fn topbar_search_width_and_summary_strip_fit_without_clipping(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(Arc::new(ConnectionSnapshot {
                connections: vec![
                    Connection {
                        id: "fit-1".into(),
                        host: "example.com".into(),
                        destination: "93.184.216.34:443".into(),
                        network: "tcp".into(),
                        process: "Safari".into(),
                        chains: vec!["Proxy".into()],
                        upload: 12_000,
                        download: 98_000,
                        ..Default::default()
                    },
                    Connection {
                        id: "fit-2".into(),
                        host: "direct.test".into(),
                        destination: "1.1.1.1:443".into(),
                        network: "tcp".into(),
                        process: "curl".into(),
                        chains: vec!["DIRECT".into()],
                        upload: 4_000,
                        download: 16_000,
                        ..Default::default()
                    },
                ],
                connection_count: 2,
                upload_total: 16_000,
                download_total: 114_000,
            }));
            v.sync_connections(cx);
            cx.notify();
        });
    });

    for (width, height, min_search_width) in
        [(960., 640., 120.), (1100., 720., 240.), (1280., 800., 260.)]
    {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();

        let topbar = cx.debug_bounds("connections-topbar").unwrap();
        let search = cx.debug_bounds("connections-search").unwrap();
        let close_all = cx.debug_bounds("close-all-connections").unwrap();
        let pause = cx.debug_bounds("connections-pause-toggle").unwrap();
        assert!(
            (search.size.height - px(metrics::TOOLBAR_CONTROL_HEIGHT)).abs() <= px(1.),
            "connections search input must keep 28px toolbar height at {width}x{height}"
        );
        assert!(
            search.size.width >= px(min_search_width),
            "connections search width {:?} below expected {min_search_width}px at {width}x{height}",
            search.size.width
        );
        assert!(
            pause.right() <= close_all.left() && close_all.right() <= topbar.right(),
            "right-side topbar actions must stay inside topbar at {width}x{height}"
        );

        let strip = cx.debug_bounds("connections-summary-strip").unwrap();
        let total = cx.debug_bounds("connections-summary-total").unwrap();
        let outbound = cx.debug_bounds("connections-summary-outbound").unwrap();
        let proxy_chip = cx
            .debug_bounds("connections-summary-outbound-proxy")
            .unwrap();
        let direct_chip = cx
            .debug_bounds("connections-summary-outbound-direct")
            .unwrap();
        let tailscale_chip = cx
            .debug_bounds("connections-summary-outbound-tailscale")
            .unwrap();
        assert!(
            strip.size.height >= px(58.),
            "summary strip height {:?} should have comfortable vertical breathing room at {width}x{height}",
            strip.size.height
        );
        assert!(
            total.right() <= outbound.left() + px(1.),
            "summary strip keeps total traffic on left and outbound split on right"
        );
        assert!(
            proxy_chip.right() <= direct_chip.left()
                && direct_chip.right() <= tailscale_chip.left()
                && tailscale_chip.right() <= strip.right(),
            "all outbound chips including Tailscale must fit on one line without clipping at {width}x{height}"
        );
    }
}

fn simulate_double_click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_click(position, Modifiers::default());
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
    });
    cx.run_until_parked();
}

fn simulate_rapid_cross_row_click(
    cx: &mut VisualTestContext,
    first: Point<Pixels>,
    second: Point<Pixels>,
) {
    cx.simulate_click(first, Modifiers::default());
    cx.simulate_event(MouseDownEvent {
        position: second,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: second,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn grouped_child_dividers_group_header_metric_order_and_no_filter_clear_button(
    cx: &mut TestAppContext,
) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.update(|window, _| window.activate_window());

    let snap = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "c1".into(),
                host: "api.openai.com".into(),
                destination: "104.18.0.1:443".into(),
                network: "tcp".into(),
                process: "Arc".into(),
                chains: vec!["JP-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "openai.com".into(),
                upload: 20_000,
                download: 2_000_000,
                start: "2026-12-23T00:00:00Z".into(),
                ..Default::default()
            },
            Connection {
                id: "c2".into(),
                host: "api.openai.com".into(),
                destination: "104.18.0.2:443".into(),
                network: "tcp".into(),
                process: "Arc".into(),
                chains: vec!["JP-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "openai.com".into(),
                upload: 10_000,
                download: 700_000,
                start: "2026-12-23T00:00:01Z".into(),
                ..Default::default()
            },
            Connection {
                id: "d1".into(),
                host: "cdn.local.test".into(),
                destination: "192.168.1.5:80".into(),
                network: "tcp".into(),
                process: "Safari".into(),
                chains: vec!["DIRECT".into()],
                rule: "Match".into(),
                upload: 1_000,
                download: 50_000,
                start: "2026-12-23T00:00:02Z".into(),
                ..Default::default()
            },
        ],
        connection_count: 3,
        upload_total: 31_000,
        download_total: 2_750_000,
    });

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snap.clone());
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) All three Radar grouping modes share indented horizontal child dividers and
    //    display cumulative traffic to the left of the share percentage + progress bar.
    for mode in [
        RadarGroupBy::Host,
        RadarGroupBy::Chain,
        RadarGroupBy::Process,
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.set_connections_radar_group_by(mode, cx);
                v.set_all_connection_groups_expanded(true, cx);
            });
        });
        cx.run_until_parked();

        let traffic = cx
            .debug_bounds("connection-group-traffic-0")
            .expect("group header traffic must render");
        let share = cx
            .debug_bounds("connection-group-share-0")
            .expect("group header share bar must render");
        assert!(
            cx.debug_bounds("pin-connection-group-0").is_none(),
            "group header must not render the '+' quick-pin column in {mode:?}"
        );
        let close = cx
            .debug_bounds("close-connection-group-0")
            .expect("group header close button must render");
        assert!(
            traffic.right() <= share.left(),
            "cumulative traffic must appear to the left of percentage+progress bar in {mode:?}: {traffic:?} vs {share:?}"
        );
        assert!(
            share.right() <= close.left(),
            "percentage+progress bar must appear to the left of close button in {mode:?}: {share:?} vs {close:?}"
        );
        assert!(
            (share.size.width - px(cards::GROUP_SHARE_WIDTH)).abs() <= px(1.),
            "group share column width must match GROUP_SHARE_WIDTH in {mode:?}: {share:?}"
        );
        let pie = cx
            .debug_bounds("connection-group-share-pie-0")
            .expect("group header mini pie chart must render");
        assert!(
            (pie.size.width - px(cards::GROUP_SHARE_PIE_SIZE)).abs() <= px(0.5)
                && (pie.size.height - px(cards::GROUP_SHARE_PIE_SIZE)).abs() <= px(0.5),
            "mini pie chart must be a compact square in {mode:?}: {pie:?}"
        );
        assert!(
            pie.left() >= share.left() - px(0.5) && pie.right() <= share.right() + px(0.5),
            "mini pie chart must sit inside group share slot in {mode:?}: {pie:?} vs {share:?}"
        );
        let pct = cx
            .debug_bounds("connection-group-share-pct-0")
            .expect("group header share percentage must render below mini pie");
        assert!(
            pie.bottom() <= pct.top() + px(0.5),
            "mini pie chart must stack vertically above percentage label in {mode:?}: {pie:?} vs {pct:?}"
        );
        assert!(
            (pie.center().x - share.center().x).abs() <= px(1.)
                && (pct.center().x - share.center().x).abs() <= px(1.),
            "mini pie and percentage label must center horizontally in fixed-width share slot in {mode:?}: {share:?}, {pie:?}, {pct:?}"
        );

        for (child_selector, divider_selector) in [
            ("connection-child-c1", "connection-child-divider-c1"),
            ("connection-child-c2", "connection-child-divider-c2"),
        ] {
            let child_row = cx
                .debug_bounds(child_selector)
                .expect("expanded child row must render");
            let divider = cx
                .debug_bounds(divider_selector)
                .expect("expanded child row must render indented horizontal hairline");
            assert!(
                (divider.left() - (child_row.left() + px(cards::GROUP_CHILD_INDENT))).abs()
                    <= px(1.),
                "child divider must be inset by GROUP_CHILD_INDENT in {mode:?}: {child_row:?} vs {divider:?}"
            );
            assert!(
                (divider.size.height - px(1.)).abs() <= px(0.5),
                "child divider must be a 1px horizontal hairline in {mode:?}: {divider:?}"
            );
        }
    }

    // 2) Activating filters must not render a standalone Clear button on the secondary toolbar.
    let proxy_pill = cx.debug_bounds("connections-outbound-proxy").unwrap();
    cx.simulate_click(proxy_pill.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(view.read(cx).filters.active(Page::Connections));
    });
    assert!(
        cx.debug_bounds("clear-connections-filter").is_none(),
        "connections filter bar must not render a standalone Clear button"
    );

    // 3) Secondary filter toolbar controls must all share TOOLBAR_CONTROL_HEIGHT and align vertically.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_sort(ConnectionSortKey::Download, cx);
        });
    });
    cx.run_until_parked();
    let network = cx
        .debug_bounds("connections-network")
        .expect("protocol dropdown must render");
    for selector in [
        "connections-outbound-filter",
        "connections-network",
        "connections-radar-group-switcher",
        "connections-expand-all",
        "connections-sort",
        "connections-sort-dir",
        "connections-inspector-toggle",
    ] {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} must render on secondary toolbar"));
        assert!(
            (bounds.size.height - px(metrics::TOOLBAR_CONTROL_HEIGHT)).abs() <= px(1.),
            "{selector} height {:?} must equal TOOLBAR_CONTROL_HEIGHT ({}px)",
            bounds.size.height,
            metrics::TOOLBAR_CONTROL_HEIGHT
        );
        assert!(
            (bounds.top() - network.top()).abs() <= px(1.)
                && (bounds.bottom() - network.bottom()).abs() <= px(1.),
            "{selector} must vertically align with protocol dropdown: {bounds:?} vs {network:?}"
        );
    }
    assert!(
        cx.debug_bounds("connections-count").is_none(),
        "connections secondary toolbar must not render redundant visible/total count badge"
    );
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_layout(ConnectionLayout::Stream, cx);
        });
    });
    cx.run_until_parked();
    let stream_network = cx.debug_bounds("connections-network").unwrap();
    let stream_group = cx
        .debug_bounds("connections-group-switcher")
        .expect("stream group switcher must render");
    assert!(
        (stream_group.size.height - px(metrics::TOOLBAR_CONTROL_HEIGHT)).abs() <= px(1.),
        "stream group switcher height {:?} must equal TOOLBAR_CONTROL_HEIGHT",
        stream_group.size.height
    );
    assert!(
        (stream_group.top() - stream_network.top()).abs() <= px(1.)
            && (stream_group.bottom() - stream_network.bottom()).abs() <= px(1.),
        "stream group switcher must vertically align with protocol dropdown: {stream_group:?} vs {stream_network:?}"
    );
}

#[gpui_kit::test]
fn double_clicking_connection_rows_toggles_inspector_across_grouped_stream_and_table_views(
    cx: &mut TestAppContext,
) {
    use crate::domain::RuntimeCommand;
    use crate::ui::UiRequest;
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.update(|window, _| window.activate_window());

    let snap = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "c1".into(),
                host: "api.github.com".into(),
                destination: "140.82.113.6:443".into(),
                network: "tcp".into(),
                process: "git".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "github.com".into(),
                upload: 300,
                download: 1200,
                start: "2026-12-23T00:00:00Z".into(),
                ..Default::default()
            },
            Connection {
                id: "c2".into(),
                host: "api.github.com".into(),
                destination: "140.82.113.7:443".into(),
                network: "tcp".into(),
                process: "curl".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "github.com".into(),
                upload: 100,
                download: 400,
                start: "2026-12-23T00:00:02Z".into(),
                ..Default::default()
            },
        ],
        connection_count: 2,
        upload_total: 400,
        download_total: 1600,
    });

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snap.clone());
            v.sync_connections(cx);
            v.set_all_connection_groups_expanded(true, cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Grouped child rows (Radar view):
    //    Inspector starts open on Group 0; double-clicking child c1 switches to c1 and keeps open.
    let child_c1 = cx.debug_bounds("connection-child-c1").unwrap();
    simulate_double_click(cx, child_c1.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c1".into()))
        );
    });
    assert!(
        cx.debug_bounds("connections-inspector-connection")
            .is_some()
    );

    // Double-clicking the already-displayed child c1 collapses the inspector.
    let child_c1 = cx.debug_bounds("connection-child-c1").unwrap();
    simulate_double_click(cx, child_c1.center());
    cx.update(|_, cx| {
        assert!(!view.read(cx).connections_inspector.is_effectively_open());
    });
    assert!(cx.debug_bounds("connections-inspector").is_none());

    // Double-clicking child c2 while collapsed selects c2 and opens the inspector.
    let child_c2 = cx.debug_bounds("connection-child-c2").unwrap();
    simulate_double_click(cx, child_c2.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c2".into()))
        );
    });
    assert!(
        cx.debug_bounds("connections-inspector-connection")
            .is_some()
    );

    // Double-clicking a different child c1 while inspector is open on c2 switches to c1 without closing.
    let child_c1 = cx.debug_bounds("connection-child-c1").unwrap();
    simulate_double_click(cx, child_c1.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c1".into()))
        );
    });

    // 2) Flat Stream view rows:
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_group_by(ConnectionGroupBy::None, cx);
        });
    });
    cx.run_until_parked();

    // Inspector is open on c1; double-clicking row 0 (c1) collapses it.
    let stream_row_0 = cx.debug_bounds("connection-row-0").unwrap();
    simulate_double_click(cx, stream_row_0.center());
    cx.update(|_, cx| {
        assert!(!view.read(cx).connections_inspector.is_effectively_open());
    });

    // Double-clicking row 1 (c2) opens inspector on c2.
    let stream_row_1 = cx.debug_bounds("connection-row-1").unwrap();
    simulate_double_click(cx, stream_row_1.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c2".into()))
        );
    });

    // Double-clicking row 0 (c1) while open on c2 switches to c1 and stays open.
    let stream_row_0 = cx.debug_bounds("connection-row-0").unwrap();
    simulate_double_click(cx, stream_row_0.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c1".into()))
        );
    });

    // 3) Table view rows:
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_layout(ConnectionLayout::Table, cx);
        });
    });
    cx.run_until_parked();

    // Inspector is open on c1; double-clicking table row 0 collapses it without opening a sheet.
    let table_row_0 = cx.debug_bounds("connection-table-row-0").unwrap();
    simulate_double_click(cx, table_row_0.center());
    cx.update(|window, cx| {
        assert!(!view.read(cx).connections_inspector.is_effectively_open());
        assert!(!window.has_active_sheet(cx));
    });

    // Double-clicking table row 1 (c2) selects c2 and opens the docked inspector without a sheet.
    let table_row_1 = cx.debug_bounds("connection-table-row-1").unwrap();
    simulate_double_click(cx, table_row_1.center());
    cx.update(|window, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c2".into()))
        );
        assert!(!window.has_active_sheet(cx));
    });

    // Double-clicking table row 0 (c1) while open on c2 switches to c1 and keeps inspector open.
    let table_row_0 = cx.debug_bounds("connection-table-row-0").unwrap();
    simulate_double_click(cx, table_row_0.center());
    cx.update(|window, cx| {
        let v = view.read(cx);
        assert!(v.connections_inspector.is_effectively_open());
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c1".into()))
        );
        assert!(!window.has_active_sheet(cx));
    });

    // Clicking the row-end Close button still dispatches CloseConnection without toggling inspector.
    cx.update(|_, cx| {
        let table = view.read(cx).connections_table.clone();
        table.update(cx, |table, cx| table.scroll_to_col(8, cx));
    });
    cx.run_until_parked();
    let close_btn = cx.debug_bounds("close-connection-0").unwrap();
    cx.simulate_click(close_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|env| matches!(
        env.request,
        UiRequest::Runtime(RuntimeCommand::CloseConnection { id }) if id == "c1"
    )));
    cx.update(|_, cx| {
        assert!(view.read(cx).connections_inspector.is_effectively_open());
    });
}

#[gpui_kit::test]
fn rapid_cross_row_clicks_do_not_trigger_double_click_inspector_toggle(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.update(|window, _| window.activate_window());

    let snap = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "c1".into(),
                host: "api.github.com".into(),
                destination: "140.82.113.6:443".into(),
                network: "tcp".into(),
                process: "git".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "github.com".into(),
                upload: 300,
                download: 1200,
                start: "2026-12-23T00:00:00Z".into(),
                ..Default::default()
            },
            Connection {
                id: "c2".into(),
                host: "api.github.com".into(),
                destination: "140.82.113.7:443".into(),
                network: "tcp".into(),
                process: "curl".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "github.com".into(),
                upload: 100,
                download: 400,
                start: "2026-12-23T00:00:02Z".into(),
                ..Default::default()
            },
        ],
        connection_count: 2,
        upload_total: 400,
        download_total: 1600,
    });

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snap.clone());
            v.sync_connections(cx);
            v.set_all_connection_groups_expanded(true, cx);
            // Start with inspector closed.
            v.connections_inspector.toggle(false, true);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(!view.read(cx).connections_inspector.is_effectively_open());
    });

    // 1) Grouped child rows: rapid click c1 (click_count=1) then c2 (click_count=2)
    //    must select c2 without opening the collapsed inspector.
    let child_c1 = cx.debug_bounds("connection-child-c1").unwrap();
    let child_c2 = cx.debug_bounds("connection-child-c2").unwrap();
    simulate_rapid_cross_row_click(cx, child_c1.center(), child_c2.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            !v.connections_inspector.is_effectively_open(),
            "rapid cross-row click in Grouped view must not open collapsed inspector"
        );
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c2".into()))
        );
    });

    // 2) Stream rows: rapid click row 0 (c1) then row 1 (c2) keeps inspector closed.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_group_by(ConnectionGroupBy::None, cx);
        });
    });
    cx.run_until_parked();
    let row_0 = cx.debug_bounds("connection-row-0").unwrap();
    let row_1 = cx.debug_bounds("connection-row-1").unwrap();
    simulate_rapid_cross_row_click(cx, row_0.center(), row_1.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            !v.connections_inspector.is_effectively_open(),
            "rapid cross-row click in Stream view must not open collapsed inspector"
        );
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c2".into()))
        );
    });

    // 3) Table rows: rapid click row 0 (c1) then row 1 (c2) keeps inspector closed and no sheet.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_connections_layout(ConnectionLayout::Table, cx);
        });
    });
    cx.run_until_parked();
    let table_row_0 = cx.debug_bounds("connection-table-row-0").unwrap();
    let table_row_1 = cx.debug_bounds("connection-table-row-1").unwrap();
    simulate_rapid_cross_row_click(cx, table_row_0.center(), table_row_1.center());
    cx.update(|window, cx| {
        assert!(!window.has_active_sheet(cx));
        let v = view.read(cx);
        assert!(
            !v.connections_inspector.is_effectively_open(),
            "rapid cross-row click in Table view must not open collapsed inspector"
        );
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c2".into()))
        );
    });

    // When inspector is open on c1, rapid click c2 (click_count=1) then c1 (click_count=2)
    // must keep inspector open (not treat c1 as a same-row double-click collapse).
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.connections_inspector.toggle(false, true);
            v.select_connection("c1", cx);
        });
    });
    cx.run_until_parked();
    let table_row_0 = cx.debug_bounds("connection-table-row-0").unwrap();
    let table_row_1 = cx.debug_bounds("connection-table-row-1").unwrap();
    simulate_rapid_cross_row_click(cx, table_row_1.center(), table_row_0.center());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(
            v.connections_inspector.is_effectively_open(),
            "rapid cross-row click back to previously selected row must not collapse inspector"
        );
        assert_eq!(
            v.connections_table.read(cx).delegate().selected,
            Some(ConnectionSelection::Connection("c1".into()))
        );
    });
}

#[gpui_kit::test]
fn connections_summary_strip_locks_height_when_toggling_pause(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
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
            v.state.page = Page::Connections;
            v.state.connections = Some(snapshot((12_000, 98_000), (4_000, 16_000)));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let capture = |cx: &mut VisualTestContext| {
        (
            cx.debug_bounds("connections-summary-strip").unwrap(),
            cx.debug_bounds("connections-summary-total").unwrap(),
            cx.debug_bounds("connections-summary-total-label").unwrap(),
            cx.debug_bounds("connections-summary-total-value").unwrap(),
            cx.debug_bounds("connections-summary-outbound").unwrap(),
            cx.debug_bounds("connections-summary-outbound-label")
                .unwrap(),
            cx.debug_bounds("connections-summary-outbound-value")
                .unwrap(),
        )
    };

    let before = capture(cx);
    assert!((before.0.size.height - px(SUMMARY_STRIP_HEIGHT)).abs() <= px(0.5));
    assert!((before.2.size.height - px(SUMMARY_LABEL_ROW_HEIGHT)).abs() <= px(0.5));
    assert!((before.5.size.height - px(SUMMARY_LABEL_ROW_HEIGHT)).abs() <= px(0.5));
    assert!((before.2.top() - before.5.top()).abs() <= px(0.5));

    // Toggle pause ON: paused badge appears beside total label without shifting any row.
    let pause_btn = cx.debug_bounds("connections-pause-toggle").unwrap();
    cx.simulate_click(pause_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let paused_state =
        cx.update(|_, cx| view.read(cx).connections_table.read(cx).delegate().paused);
    assert!(paused_state);

    let paused = capture(cx);
    for (name, a, b) in [
        ("strip", before.0, paused.0),
        ("total", before.1, paused.1),
        ("total-label", before.2, paused.2),
        ("total-value", before.3, paused.3),
        ("outbound", before.4, paused.4),
        ("outbound-label", before.5, paused.5),
        ("outbound-value", before.6, paused.6),
    ] {
        assert!(
            (a.size.height - b.size.height).abs() <= px(0.5),
            "{name} height shifted when pausing: before={a:?}, paused={b:?}"
        );
        assert!(
            (a.top() - b.top()).abs() <= px(0.5),
            "{name} vertical position shifted when pausing: before={a:?}, paused={b:?}"
        );
    }

    // Toggle pause OFF: heights and positions remain identical.
    cx.simulate_click(pause_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let resumed_state =
        cx.update(|_, cx| view.read(cx).connections_table.read(cx).delegate().paused);
    assert!(!resumed_state);

    let resumed = capture(cx);
    assert!((before.0.size.height - resumed.0.size.height).abs() <= px(0.5));
    assert!((before.2.top() - resumed.2.top()).abs() <= px(0.5));
    assert!((before.5.top() - resumed.5.top()).abs() <= px(0.5));
}

#[gpui_kit::test]
fn pin_route_dialog_always_shows_active_profile_merge_scope_hint(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = std::sync::mpsc::sync_channel(32);
    let view_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = view_slot.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = crate::ui::Page::Connections;
            v.state
                .daemon_capabilities
                .push(crate::ipc::protocol::PIN_ROUTE.into());
            v.state.proxies = std::sync::Arc::new(crate::domain::ProxySnapshot {
                groups: vec![crate::domain::ProxyGroup {
                    name: "示例代理.example".into(),
                    kind: "Selector".into(),
                    selected: Some("HK-01".into()),
                    members: vec!["HK-01".into()],
                }],
                proxies: Default::default(),
            });
            v.state.connections = Some(std::sync::Arc::new(ConnectionSnapshot {
                upload_total: 100,
                download_total: 200,
                connection_count: 1,
                connections: vec![Connection {
                    id: "c-scope".into(),
                    host: "203.0.113.67".into(),
                    destination: "203.0.113.67:443".into(),
                    chains: vec!["示例代理.example".into()],
                    upload: 100,
                    download: 200,
                    ..Default::default()
                }],
            }));
            v.sync_connections(cx);
        });
        *slot.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let _view = view_slot.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("pin-connection-0").is_none(),
        "connection rows must not render the '+' quick-pin column"
    );
    let pin_btn = cx
        .debug_bounds("connections-inspector-pin")
        .expect("right live inspector must show pin route button");
    cx.simulate_click(pin_btn.center(), Modifiers::default());
    cx.run_until_parked();

    // Default target for a proxied connection is DIRECT -> always active-profile Profile Merge hint.
    assert!(
        cx.debug_bounds("pin-route-scope-profile").is_some(),
        "DIRECT target must show active-profile Profile Merge scope hint"
    );
    assert!(cx.debug_bounds("pin-route-scope-global").is_none());

    // Selecting a proxy group target keeps the active-profile Profile Merge scope hint.
    let group_btn = cx
        .debug_bounds("pin-route-target-2")
        .expect("proxy group target button must render");
    cx.simulate_click(group_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("pin-route-scope-profile").is_some(),
        "proxy group target must show active-profile Profile Merge scope hint"
    );
    assert!(cx.debug_bounds("pin-route-scope-global").is_none());

    // Selecting REJECT also keeps the active-profile Profile Merge scope hint.
    let reject_btn = cx
        .debug_bounds("pin-route-target-1")
        .expect("REJECT target button must render");
    cx.simulate_click(reject_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("pin-route-scope-profile").is_some(),
        "REJECT target must show active-profile Profile Merge scope hint"
    );
    assert!(cx.debug_bounds("pin-route-scope-global").is_none());
}

#[gpui_kit::test]
fn error_toast_suppresses_duplicate_global_error_overlay_and_keeps_fallback(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = std::sync::mpsc::sync_channel(32);
    let view_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = view_slot.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let view = view_slot.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();

    // 1) Failed response that pushes a GPUI notification toast AND sets state.last_error must NOT
    //    render a duplicate bottom-right global-operation-error-overlay.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::InvalidInput,
                "proxy target missing",
            ));
            cx.notify();
        });
        window.push_notification(
            gpui_kit::component::notification::Notification::error("proxy target missing")
                .autohide(false),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("global-operation-error-overlay").is_none(),
        "error already surfaced as a toast must not render duplicate bottom-right overlay"
    );

    // 2) Dismissing the toast must NOT resurrect the suppressed overlay for the same error.
    cx.update(|window, cx| {
        window.clear_notifications(cx);
        view.update(cx, |_, cx| cx.notify());
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("global-operation-error-overlay").is_none(),
        "clearing the toast must not resurrect a duplicate error overlay"
    );

    // 3) A subsequent error without any notification toast still falls back to the floating alert.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.set_error(crate::domain::AppError::new(
                crate::domain::ErrorCode::PlatformFailed,
                "fallback alert error",
            ));
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("global-operation-error-overlay").is_some(),
        "errors without a notification toast must still surface in global-operation-error-overlay"
    );
}

#[gpui_kit::test]
fn outbound_category_colors_have_high_hue_separation_in_light_and_dark_themes(
    cx: &mut TestAppContext,
) {
    fn circular_hue_distance(a: f32, b: f32) -> f32 {
        let diff = (a - b).abs();
        diff.min(1.0 - diff)
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        for mode in [
            gpui_kit::component::theme::ThemeMode::Light,
            gpui_kit::component::theme::ThemeMode::Dark,
        ] {
            crate::appearance::apply(mode, cx);
            let proxy = cards::outbound_color(ConnectionOutboundKind::Proxy, cx);
            let direct = cards::outbound_color(ConnectionOutboundKind::Direct, cx);
            let tailscale = cards::outbound_color(ConnectionOutboundKind::Tailscale, cx);

            assert!(
                (0.04..=0.14).contains(&tailscale.h),
                "{mode:?} tailscale outbound color must use warm amber/copper instead of blue, got {tailscale:?}"
            );
            assert!(
                circular_hue_distance(tailscale.h, cx.theme().chart_2.h) >= 0.30,
                "{mode:?} tailscale outbound color must stay clearly separate from upload blue ({tailscale:?} vs {:?})",
                cx.theme().chart_2
            );
            for (label, lhs, rhs) in [
                ("proxy vs direct", proxy, direct),
                ("proxy vs tailscale", proxy, tailscale),
                ("direct vs tailscale", direct, tailscale),
            ] {
                let dist = circular_hue_distance(lhs.h, rhs.h);
                assert!(
                    dist >= 0.15,
                    "{mode:?} {label} hue separation must be >= 54° (0.15 turns), got {dist:.3} ({lhs:?} vs {rhs:?})"
                );
            }
        }
    });
}

#[gpui_kit::test]
fn group_share_column_keeps_fixed_width_and_vertical_stack_across_digit_counts(
    cx: &mut TestAppContext,
) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    let snap = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "share-91".into(),
                host: "dominant.example".into(),
                destination: "1.1.1.1:443".into(),
                network: "tcp".into(),
                process: "Safari".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                upload: 0,
                download: 91_000,
                ..Default::default()
            },
            Connection {
                id: "share-7".into(),
                host: "small.example".into(),
                destination: "8.8.8.8:443".into(),
                network: "tcp".into(),
                process: "curl".into(),
                chains: vec!["DIRECT".into()],
                upload: 0,
                download: 7_000,
                ..Default::default()
            },
            Connection {
                id: "share-2".into(),
                host: "tiny.example".into(),
                destination: "9.9.9.9:443".into(),
                network: "tcp".into(),
                process: "curl".into(),
                chains: vec!["DIRECT".into()],
                upload: 0,
                download: 2_000,
                ..Default::default()
            },
        ],
        connection_count: 3,
        upload_total: 0,
        download_total: 100_000,
    });

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snap.clone());
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let mut widths = Vec::new();
    for (ix, (share_id, pie_id, pct_id)) in [
        (
            "connection-group-share-0",
            "connection-group-share-pie-0",
            "connection-group-share-pct-0",
        ),
        (
            "connection-group-share-1",
            "connection-group-share-pie-1",
            "connection-group-share-pct-1",
        ),
        (
            "connection-group-share-2",
            "connection-group-share-pie-2",
            "connection-group-share-pct-2",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let share = cx
            .debug_bounds(share_id)
            .unwrap_or_else(|| panic!("share slot {ix} must render"));
        let pie = cx
            .debug_bounds(pie_id)
            .unwrap_or_else(|| panic!("share pie {ix} must render"));
        let pct = cx
            .debug_bounds(pct_id)
            .unwrap_or_else(|| panic!("share pct {ix} must render"));
        assert!(
            (share.size.width - px(cards::GROUP_SHARE_WIDTH)).abs() <= px(1.),
            "group {ix} share width {:?} must match GROUP_SHARE_WIDTH ({})",
            share.size.width,
            cards::GROUP_SHARE_WIDTH
        );
        assert!(
            pie.bottom() <= pct.top() + px(0.5),
            "group {ix} mini pie must sit above percentage label: {pie:?} vs {pct:?}"
        );
        assert!(
            (pie.center().x - share.center().x).abs() <= px(1.)
                && (pct.center().x - share.center().x).abs() <= px(1.),
            "group {ix} pie and pct must center horizontally inside fixed share column"
        );
        widths.push(share.size.width);
    }

    // Filter down to Proxy only so the single remaining group renders a 3-digit "100%" share.
    let proxy_pill = cx.debug_bounds("connections-outbound-proxy").unwrap();
    cx.simulate_click(proxy_pill.center(), Modifiers::default());
    cx.run_until_parked();

    let share_100 = cx
        .debug_bounds("connection-group-share-0")
        .expect("100% share slot must render");
    let pie_100 = cx
        .debug_bounds("connection-group-share-pie-0")
        .expect("100% share pie must render");
    let pct_100 = cx
        .debug_bounds("connection-group-share-pct-0")
        .expect("100% share pct must render");
    assert!(
        (share_100.size.width - px(cards::GROUP_SHARE_WIDTH)).abs() <= px(1.),
        "3-digit 100% share width {:?} must match GROUP_SHARE_WIDTH ({})",
        share_100.size.width,
        cards::GROUP_SHARE_WIDTH
    );
    assert!(
        pie_100.bottom() <= pct_100.top() + px(0.5),
        "100% mini pie must sit above percentage label: {pie_100:?} vs {pct_100:?}"
    );
    for width in widths {
        assert!(
            (share_100.size.width - width).abs() <= px(0.5),
            "share column width must not shift between 1-digit, 2-digit, and 3-digit percentages: {width:?} vs {:?}",
            share_100.size.width
        );
    }
}

#[gpui_kit::test]
fn inspector_compact_metrics_metadata_layout_and_single_row_actions(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    // Verify simplified inspector action & metric locale keys.
    assert_eq!(
        tr(Lang::ZhCn, "connections.inspector.live_speed"),
        "实时速率"
    );
    assert_eq!(
        tr(Lang::En, "connections.inspector.live_speed"),
        "Live Speed"
    );
    assert_eq!(
        tr(Lang::ZhCn, "connections.inspector.add_route"),
        "添加此路由"
    );
    assert_eq!(tr(Lang::En, "connections.inspector.add_route"), "Add Route");
    assert_eq!(
        tr(Lang::ZhCn, "connections.inspector.close_group"),
        "断开分组连接"
    );
    assert_eq!(
        tr(Lang::En, "connections.inspector.close_group"),
        "Disconnect Group"
    );
    assert_eq!(
        tr(Lang::ZhCn, "connections.inspector.close_one"),
        "断开连接"
    );
    assert_eq!(
        tr(Lang::En, "connections.inspector.close_one"),
        "Disconnect"
    );

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    let snap = Arc::new(ConnectionSnapshot {
        connections: vec![
            Connection {
                id: "insp-c1".into(),
                host: "api.github.com".into(),
                destination: "140.82.121.6:443".into(),
                source: "127.0.0.1:51000".into(),
                network: "tcp".into(),
                process: "Safari".into(),
                rule: "DOMAIN-SUFFIX".into(),
                rule_payload: "github.com".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                upload: 24_000,
                download: 96_000,
                start: "2026-12-26T00:00:00Z".into(),
            },
            Connection {
                id: "insp-c2".into(),
                host: "api.github.com".into(),
                destination: "140.82.121.6:443".into(),
                source: "127.0.0.1:51001".into(),
                network: "tcp".into(),
                process: "curl".into(),
                rule: "DOMAIN-SUFFIX".into(),
                rule_payload: "github.com".into(),
                chains: vec!["HK-01".into(), "Proxy".into()],
                upload: 12_000,
                download: 48_000,
                start: "2026-12-26T00:00:05Z".into(),
            },
        ],
        connection_count: 2,
        upload_total: 36_000,
        download_total: 144_000,
    });

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snap.clone());
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1) Group inspector: compact header (no redundant active count line), compact stacked metric rows,
    //    horizontal left-right outbounds/processes, vertical representative rule, single-row actions.
    let group_header = cx
        .debug_bounds("connections-inspector-group-header")
        .expect("group inspector header must render");
    assert!(
        group_header.size.height <= px(78.),
        "group header without redundant active-count subtitle should stay compact: {group_header:?}"
    );

    let metrics_box = cx
        .debug_bounds("connections-inspector-metrics")
        .expect("group inspector metrics block must render");
    assert!(
        metrics_box.size.height <= px(100.),
        "compact stacked metrics rows should save vertical space: {metrics_box:?}"
    );
    let live_speed = cx
        .debug_bounds("connections-inspector-live-speed")
        .expect("merged live speed row must render");
    let total_traffic = cx
        .debug_bounds("connections-inspector-total-traffic")
        .expect("total traffic row must render");
    let share_row = cx
        .debug_bounds("connections-inspector-share")
        .expect("bandwidth share row must render");
    assert!(
        live_speed.bottom() <= total_traffic.top() + px(1.)
            && total_traffic.bottom() <= share_row.top() + px(1.),
        "group metrics rows must stack vertically: {live_speed:?}, {total_traffic:?}, {share_row:?}"
    );

    for (meta_id, label_id, value_id) in [
        (
            "connections-inspector-outbounds",
            "connections-inspector-outbounds-label",
            "connections-inspector-outbounds-value",
        ),
        (
            "connections-inspector-processes",
            "connections-inspector-processes-label",
            "connections-inspector-processes-value",
        ),
    ] {
        let label = cx
            .debug_bounds(label_id)
            .unwrap_or_else(|| panic!("{meta_id}-label must render"));
        let value = cx
            .debug_bounds(value_id)
            .unwrap_or_else(|| panic!("{meta_id}-value must render"));
        assert!(
            label.right() <= value.left() + px(1.),
            "{meta_id} must render label left of value: {label:?} vs {value:?}"
        );
        assert!(
            (label.center().y - value.center().y).abs() <= px(4.),
            "{meta_id} label and value must sit on one horizontal row: {label:?} vs {value:?}"
        );
    }

    let rules_label = cx
        .debug_bounds("connections-inspector-rules-label")
        .expect("group rules label must render");
    let rules_value = cx
        .debug_bounds("connections-inspector-rules-value")
        .expect("group rules value must render");
    assert!(
        rules_label.bottom() <= rules_value.top() + px(1.),
        "representative rules must keep vertical top-to-bottom layout: {rules_label:?} vs {rules_value:?}"
    );

    let pin_btn = cx
        .debug_bounds("connections-inspector-pin")
        .expect("group add-route button must render");
    let close_group_btn = cx
        .debug_bounds("connections-inspector-close-group")
        .expect("group disconnect button must render");
    assert!(
        pin_btn.right() <= close_group_btn.left(),
        "inspector bottom buttons must sit side-by-side on one row: {pin_btn:?} vs {close_group_btn:?}"
    );
    assert!(
        (pin_btn.top() - close_group_btn.top()).abs() <= px(1.)
            && (pin_btn.bottom() - close_group_btn.bottom()).abs() <= px(1.),
        "inspector bottom buttons must align vertically on one row: {pin_btn:?} vs {close_group_btn:?}"
    );
    assert!(
        (pin_btn.size.width - close_group_btn.size.width).abs() <= px(2.),
        "inspector bottom buttons must share flex_1 width: {pin_btn:?} vs {close_group_btn:?}"
    );
    assert!(
        (pin_btn.size.height - px(metrics::CONTROL)).abs() <= px(1.)
            && (close_group_btn.size.height - px(metrics::CONTROL)).abs() <= px(1.),
        "inspector bottom buttons must match metrics::CONTROL height: {pin_btn:?} vs {close_group_btn:?}"
    );

    // 2) Single connection inspector: expand group, click child connection, and verify matching layout.
    let group_row = cx.debug_bounds("connection-group-0").unwrap();
    cx.simulate_click(group_row.center(), Modifiers::default());
    cx.run_until_parked();
    let child_row = cx.debug_bounds("connection-child-insp-c1").unwrap();
    cx.simulate_click(child_row.center(), Modifiers::default());
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("connections-inspector-connection")
            .is_some(),
        "clicking child connection must open single connection inspector"
    );
    let conn_live = cx
        .debug_bounds("connections-inspector-live-speed")
        .expect("single connection live speed row must render");
    let conn_total = cx
        .debug_bounds("connections-inspector-total-traffic")
        .expect("single connection total traffic row must render");
    let conn_duration = cx
        .debug_bounds("connections-inspector-duration")
        .expect("single connection duration row must render");
    assert!(
        conn_live.bottom() <= conn_total.top() + px(1.)
            && conn_total.bottom() <= conn_duration.top() + px(1.),
        "single connection metrics rows must stack vertically: {conn_live:?}, {conn_total:?}, {conn_duration:?}"
    );

    for (meta_id, label_id, value_id) in [
        (
            "connections-inspector-route",
            "connections-inspector-route-label",
            "connections-inspector-route-value",
        ),
        (
            "connections-inspector-process",
            "connections-inspector-process-label",
            "connections-inspector-process-value",
        ),
    ] {
        let label = cx
            .debug_bounds(label_id)
            .unwrap_or_else(|| panic!("{meta_id}-label must render"));
        let value = cx
            .debug_bounds(value_id)
            .unwrap_or_else(|| panic!("{meta_id}-value must render"));
        assert!(
            label.right() <= value.left() + px(1.)
                && (label.center().y - value.center().y).abs() <= px(4.),
            "{meta_id} must render as a horizontal left-right row: {label:?} vs {value:?}"
        );
    }
    let conn_rule_label = cx
        .debug_bounds("connections-inspector-rules-label")
        .expect("single connection rule label must render");
    let conn_rule_value = cx
        .debug_bounds("connections-inspector-rules-value")
        .expect("single connection rule value must render");
    assert!(
        conn_rule_label.bottom() <= conn_rule_value.top() + px(1.),
        "single connection rule must stay vertical top-to-bottom: {conn_rule_label:?} vs {conn_rule_value:?}"
    );

    let conn_pin = cx
        .debug_bounds("connections-inspector-pin")
        .expect("single connection add-route button must render");
    let conn_close = cx
        .debug_bounds("connections-inspector-close")
        .expect("single connection disconnect button must render");
    assert!(
        conn_pin.right() <= conn_close.left()
            && (conn_pin.top() - conn_close.top()).abs() <= px(1.)
            && (conn_pin.size.width - conn_close.size.width).abs() <= px(2.)
            && (conn_pin.size.height - px(metrics::CONTROL)).abs() <= px(1.),
        "single connection bottom buttons must sit side-by-side with equal flex_1 widths and CONTROL height: {conn_pin:?} vs {conn_close:?}"
    );
}

#[gpui_kit::test]
fn connections_page_left_optical_spine_aligns_with_page_inset(cx: &mut TestAppContext) {
    use gpui_kit::component::Root;
    use std::{cell::RefCell, rc::Rc};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder: Rc<RefCell<Option<Entity<MainView>>>> = Default::default();
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1280.), px(800.)));

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Connections;
            v.state.connections = Some(snapshot((10_000, 90_000), (5_000, 20_000)));
            v.sync_connections(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let topbar = cx.debug_bounds("connections-topbar").unwrap();
    let page_header = cx.debug_bounds("page-header").unwrap();
    let summary_label = cx.debug_bounds("connections-summary-total-label").unwrap();
    let summary_value = cx.debug_bounds("connections-summary-total-value").unwrap();
    let filters_bar = cx.debug_bounds("connections-filters").unwrap();
    let outbound_frame = cx.debug_bounds("connections-outbound-filter").unwrap();
    let outbound_all = cx.debug_bounds("connections-outbound-all").unwrap();

    let spine_x = topbar.left() + px(metrics::PAGE_INSET);
    assert!(
        (page_header.left() - spine_x).abs() <= px(1.),
        "topbar page header must start at 20px PAGE_INSET spine: {page_header:?} vs spine {spine_x:?}"
    );
    assert!(
        (summary_label.left() - spine_x).abs() <= px(1.)
            && (summary_value.left() - spine_x).abs() <= px(1.),
        "summary strip total label and value must align with 20px PAGE_INSET spine: {summary_label:?}, {summary_value:?} vs {spine_x:?}"
    );
    assert!(
        (outbound_frame.left() - (filters_bar.left() + px(FILTER_BAR_LEFT_INSET))).abs() <= px(1.),
        "segmented filter frame must offset left by FILTER_BAR_LEFT_INSET: {outbound_frame:?} vs {filters_bar:?}"
    );
    assert!(
        (outbound_all.left() - spine_x).abs() <= px(1.5),
        "first segmented pill ('All') visual left edge must align optically with 20px PAGE_INSET spine: {outbound_all:?} vs {spine_x:?}"
    );
}
