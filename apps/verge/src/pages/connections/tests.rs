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
                Default::default(),
                now,
            );
            data.sync_at(
                Some(snapshot((300, 900), (1000, 900))),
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
                Default::default(),
                now + Duration::from_secs(4),
            );
            assert_eq!(data.rate_of("a"), (850, 100));
            assert_eq!(data.rows, [0, 1]);
            data.sync_at(
                Some(snapshot((1, 2), (1, 2))),
                Default::default(),
                now + Duration::from_secs(5),
            );
            assert_eq!(data.rate_of("a"), (0, 0));
            data.sync_at(
                Some(snapshot((2000, 1100), (1200, 1000))),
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
        assert_eq!(d.layout, ConnectionLayout::Cards);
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

    // 1) Active card shows Pin Route button -> opens dialog -> defaults to exact DOMAIN + DIRECT -> dispatches PinConnectionRule.
    let pin_btn = cx
        .debug_bounds("pin-connection-0")
        .expect("active card must show pin route button");
    cx.simulate_click(pin_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let confirm = cx
        .debug_bounds("pin-route-confirm")
        .expect("pin route dialog confirm button must render");
    cx.simulate_click(confirm.center(), Modifiers::default());
    cx.run_until_parked();

    let first_req = rx.try_recv().expect("pin request dispatched").request;
    assert!(matches!(
        first_req,
        crate::ui::UiRequest::Profile(crate::domain::AppCommand::PinConnectionRule { request })
            if request.match_kind == crate::domain::PinMatchKind::Domain
                && request.pattern == "api.github.com"
                && request.target == "DIRECT"
    ));
    while rx.try_recv().is_ok() {}

    // 2) Applying PinnedRule response shows Undo banner, and clicking Undo dispatches UndoLastPinnedRule.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.apply_profile(
                &crate::domain::AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::DomainSuffix,
                        pattern: "github.com".into(),
                        target: "DIRECT".into(),
                    },
                },
                crate::domain::AppCommandResult {
                    output: crate::domain::AppCommandOutput::PinnedRule {
                        rule: "DOMAIN-SUFFIX,github.com,DIRECT".into(),
                    },
                    summary: "Pinned".into(),
                },
            );
            cx.notify();
        });
    });
    cx.run_until_parked();

    let undo_btn = cx
        .debug_bounds("connections-undo-pin-rule")
        .expect("undo banner button must be visible after pinning");
    cx.simulate_click(undo_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let undo_req = rx.try_recv().expect("undo request dispatched").request;
    assert!(matches!(
        undo_req,
        crate::ui::UiRequest::Profile(crate::domain::AppCommand::UndoLastPinnedRule)
    ));
    while rx.try_recv().is_ok() {}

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
        cx.debug_bounds("pin-connection-0").is_some(),
        "closed card must also expose pin route button"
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
