use super::model::Row;
use crate::{
    domain::{ProxyDetails, ProxyGroup, RuntimeCommand},
    ui::{Page, UiRequest},
};
use crate::{
    domain::{ProxySnapshot, RunMode},
    view::MainView,
};
use gpui_kit::component::Root;
use gpui_kit::{AppContext as _, Focusable as _, Modifiers, TestAppContext, point, px, size};
use std::{cell::RefCell, sync::mpsc};
use std::{rc::Rc, sync::Arc};

fn snapshot() -> ProxySnapshot {
    let members: Vec<String> = (0..160).map(|i| format!("Node {i:03}")).collect();
    ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Route".into(),
                kind: "Selector".into(),
                selected: Some("Node 140".into()),
                members: members.clone(),
            },
            ProxyGroup {
                name: "GLOBAL".into(),
                kind: "Selector".into(),
                selected: Some("Node 002".into()),
                members: members.clone(),
            },
        ],
        proxies: members
            .into_iter()
            .map(|name| {
                (
                    name,
                    ProxyDetails {
                        kind: "Shadowsocks".into(),
                        udp: Some(true),
                        ..Default::default()
                    },
                )
            })
            .collect(),
    }
}

#[gpui_kit::test]
fn new_group_toolbar_renders_before_search_input_preparation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Proxies;
            view.state.mode = Some(RunMode::Rule);
            view.state.proxies = Arc::new(snapshot());
            page.update(cx, |page, _| page.query = "Node 005".into());
            view.sync_proxies(cx);
        });
        page.update(cx, |page, cx| {
            assert!(page.rows.contains(&Row::Toolbar(0)));
            assert!(!page.group_searches.contains_key("Route"));
            // Construct the real toolbar before yielding to the spawned task.
            // The former hard index panicked at this exact point.
            let _ = super::tools::render(0, page, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        let search = page.read(cx).group_searches["Route"].clone();
        search.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.simulate_input("Node 005");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).group_filters["Route"].query, "Node 005");
    });
}

#[gpui_kit::test]
fn group_filter_locate_selection_and_global_layout(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Proxies;
            view.state.mode = Some(RunMode::Rule);
            view.state.proxies = Arc::new(snapshot());
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.update(|_, cx| {
        assert_eq!(*page.read(cx).rows, [Row::Group(0)]);
    });
    assert!(cx.debug_bounds("proxy-group-0").is_some());
    assert!(cx.debug_bounds("proxy-group-1").is_none());
    let bounds = cx.debug_bounds("proxy-group-0").unwrap();
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
    let first = cx.debug_bounds("proxy-card-0-0").unwrap();
    let second = cx.debug_bounds("proxy-card-0-1").unwrap();
    let viewport = cx.debug_bounds("proxy-list").unwrap();
    assert!(second.right() >= viewport.right() - px(20.));
    assert!((first.size.width - second.size.width).abs() < px(1.));
    // A compact two-line card must fit the text and leave room for more rows.
    assert_eq!(first.size.height, px(64.));
    let name = cx.debug_bounds("proxy-name-0-0").unwrap();
    assert!(name.top() >= first.top() + px(8.));
    assert!(name.bottom() <= first.bottom() - px(8.));
    let marker = cx.debug_bounds("proxy-marker-0-0").unwrap();
    let test_button = cx.debug_bounds("delay-0-0").unwrap();
    assert!((marker.center().y - first.center().y).abs() < px(1.));
    assert!((test_button.center().y - first.center().y).abs() < px(1.));
    assert!(test_button.size.height >= px(28.));
    cx.update(|window, cx| {
        let search = page.read(cx).search.clone();
        search.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.simulate_input("Node 005");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            *page.read(cx).rows,
            [
                Row::Group(0),
                Row::Toolbar(0),
                Row::Nodes {
                    group: 0,
                    members: vec![5]
                }
            ]
        )
    });
    let bounds = cx.debug_bounds("proxy-card-0-5").unwrap();
    cx.simulate_click(
        point(bounds.left() + px(50.), bounds.top() + px(20.)),
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r|matches!(r.request,UiRequest::Runtime(RuntimeCommand::SelectProxy { group,proxy }) if group=="Route" && proxy=="Node 005")));
    let delay = cx.debug_bounds("delay-0-5").unwrap();
    cx.simulate_click(delay.center(), Modifiers::default());
    cx.run_until_parked();
    let requests: Vec<_> = rx.try_iter().collect();
    assert!(requests.iter().any(|r| matches!(&r.request, UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) if proxy == "Node 005")));
    assert!(!requests.iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::SelectProxy { .. })
    )));
    // Deliver an actual failed command response through the UI reducer and retained page.
    let request = &requests
        .iter()
        .find(|r| {
            matches!(
                r.request,
                UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. })
            )
        })
        .unwrap()
        .request;
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.core_status = crate::ui::CoreStatus::Running;
            view.state.fail(
                request,
                crate::domain::AppError::new(
                    crate::domain::ErrorCode::RequestTimeout,
                    "test timed out",
                ),
            );
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(!page.read(cx).pending.contains("Node 005"));
        assert_eq!(
            page.read(cx).delay_errors["Node 005"].code,
            crate::domain::ErrorCode::RequestTimeout
        );
        assert!(view.read(cx).state.last_error.is_none());
    });
    // The failed card remains clickable and starts a fresh test without selecting it.
    let retry = cx.debug_bounds("delay-0-5").unwrap();
    cx.simulate_click(retry.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. })
    )));
    let locate = cx.debug_bounds("locate-0").unwrap();
    cx.simulate_click(locate.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let page = page.read(cx);
        assert!(page.query.is_empty());
        assert!(page.scroll.offset().y < px(-500.));
    });
    let node = cx
        .debug_bounds("proxy-card-0-140")
        .expect("selected node must be painted after locating");
    let selected_marker = cx.debug_bounds("proxy-marker-0-140").unwrap();
    assert_eq!(selected_marker.size, size(px(20.), px(20.)));
    assert!((selected_marker.center().y - node.center().y).abs() < px(1.));
    let list = cx.debug_bounds("proxy-list").unwrap();
    assert!(node.top() >= list.top() && node.bottom() <= list.bottom());
    let collapse = cx.debug_bounds("collapse-proxies").unwrap();
    cx.simulate_click(collapse.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(*page.read(cx).rows, [Row::Group(0)]));
    let locate = cx.debug_bounds("locate-0").unwrap();
    cx.simulate_click(locate.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-card-0-140").is_some());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.mode = Some(RunMode::Global);
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-group-0").is_none());
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).columns, 1);
        assert_eq!(page.read(cx).rows.len(), 160);
    });
    let node = cx.debug_bounds("proxy-card-1-0").unwrap();
    cx.simulate_click(
        point(node.left() + px(50.), node.top() + px(20.)),
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r|matches!(r.request,UiRequest::Runtime(RuntimeCommand::SelectProxy { group,.. }) if group=="GLOBAL")));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.mode = Some(RunMode::Direct);
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert!(page.read(cx).rows.is_empty()));
}

#[gpui_kit::test]
fn group_animation_filters_and_batch_tests_keep_retained_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    cx.simulate_resize(size(px(960.), px(640.)));
    let page = cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Proxies;
            view.state.proxies = Arc::new(snapshot());
            view.state.mode = Some(RunMode::Rule);
            view.sync_proxies(cx);
            cx.notify();
        });
        view.read(cx).proxy_page.clone()
    });
    cx.run_until_parked();
    cx.update(|_, cx| page.update(cx, |page, cx| page.toggle(0, cx)));
    for _ in 0..4 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }
    cx.update(|_, cx| {
        let page = page.read(cx);
        assert!(page.animation["Route"] > 0.1 && page.animation["Route"] < 1.);
        assert!(
            page.row_height(&Row::Nodes {
                group: 0,
                members: vec![0]
            }) < super::model::NODES_HEIGHT
        );
    });
    for _ in 0..8 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }
    cx.update(|_, cx| assert!(page.read(cx).animation.is_empty()));
    let tools = cx.debug_bounds("proxy-tools-0").unwrap();
    let card = cx.debug_bounds("proxy-card-0-0").unwrap();
    let group = cx.debug_bounds("proxy-group-0").unwrap();
    assert!(card.left() >= group.left() + px(24.));
    assert!(tools.bottom() <= card.top());
    cx.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.group_searches["Route"]
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        })
    });
    cx.simulate_input("Node 001");
    cx.run_until_parked();
    cx.update(|window, cx| {
        page.update(cx, |page, cx| {
            assert_eq!(
                *page.rows,
                [
                    Row::Group(0),
                    Row::Toolbar(0),
                    Row::Nodes {
                        group: 0,
                        members: vec![1]
                    }
                ]
            );
            page.locate(0, window, cx);
            assert!(
                !page.group_filters.contains_key("Route")
                    || page.group_filters["Route"].query.is_empty()
            );
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| page.update(cx, |page, cx| page.test_all(0, cx)));
    cx.run_until_parked();
    let requests: Vec<_> = rx.try_iter().collect();
    assert_eq!(requests.len(), 4, "batch testing has four in-flight slots");
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for request in &requests {
                let crate::ui::UiRequest::Runtime(command) = &request.request else {
                    panic!()
                };
                view.state
                    .apply_response_envelope(crate::ui::UiResponseEnvelope::for_request(
                        request,
                        crate::ui::UiResponse::Runtime {
                            request: command.clone(),
                            result: Ok(crate::domain::RuntimeCommandResult {
                                output: crate::domain::RuntimeCommandOutput::Delay(42),
                                summary: String::new(),
                            }),
                        },
                    ));
            }
            view.sync_proxies(cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(
        rx.try_iter().count(),
        4,
        "completed batch refills only four slots"
    );
    cx.update(|_, cx| page.update(cx, |page, cx| page.toggle(0, cx)));
    for _ in 0..4 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }
    cx.update(|_, cx| {
        let page = page.read(cx);
        assert!(page.animation["Route"] > 0. && page.animation["Route"] < 1.);
        assert!(
            page.rows.iter().any(|r| matches!(r, Row::Nodes { .. })),
            "collapse keeps rows until animation ends"
        );
    });
    for _ in 0..8 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }
    cx.update(|_, cx| assert_eq!(*page.read(cx).rows, [Row::Group(0)]));
}

#[gpui_kit::test]
fn keyboard_selects_virtualized_nodes_and_copy_does_not_switch(cx: &mut TestAppContext) {
    use gpui_kit::Role;
    use gpui_kit::test::TestWindowExt as _;
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Proxies;
            view.state.mode = Some(RunMode::Global);
            view.state.proxies = Arc::new(snapshot());
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let page = cx.update(|window, cx| {
        let mut reached = false;
        for _ in 0..64 {
            window.focus_next(cx);
            window.render_frame(cx);
            if window.find("proxy-card-6-GLOBALNode 000").focused() == Some(true) {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab reaches the proxy selection control");
        assert_eq!(
            window.find("proxy-card-6-GLOBALNode 000").role(),
            Some(Role::RadioButton)
        );
        assert_eq!(
            window.find("proxy-card-6-GLOBALNode 002").selected(),
            Some(true)
        );
        assert_eq!(
            window.find("proxy-card-6-GLOBALNode 000").label(),
            Some("GLOBAL: Node 000")
        );
        let page = view.read(cx).proxy_page.clone();
        page.read(cx).node_focus.clone().focus(window, cx);
        page
    });
    cx.run_until_parked();
    for _ in 0..14 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
    }
    cx.update(|window, cx| {
        assert_eq!(page.read(cx).cursor, Some((1, 14)));
        assert_eq!(
            window.find("proxy-card-6-GLOBALNode 014").focused(),
            Some(true)
        );
    });
    assert!(cx.debug_bounds("proxy-card-1-14").is_some());
    assert!(
        rx.try_recv().is_err(),
        "arrows move focus without switching nodes"
    );
    cx.simulate_keystrokes("cmd-c");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("Node 014")
        )
    });
    assert!(rx.try_recv().is_err());
    cx.simulate_event(gpui_kit::KeyDownEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
    cx.run_until_parked();
    assert!(
        matches!(rx.try_recv().unwrap().request, UiRequest::Runtime(RuntimeCommand::SelectProxy {group,proxy}) if group=="GLOBAL" && proxy=="Node 014")
    );
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    cx.simulate_event(gpui_kit::KeyDownEvent {
        keystroke: gpui_kit::Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("space").unwrap(),
    });
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(r.request, UiRequest::Runtime(RuntimeCommand::SelectProxy {proxy,..}) if proxy=="Node 015")));
}

#[gpui_kit::test]
fn workbench_chain_resolution_pick_fastest_udp_filter_and_cancel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(800.)));
    let chained_snapshot = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Proxy".into(),
                kind: "Selector".into(),
                selected: Some("Auto".into()),
                members: vec![
                    "Auto".into(),
                    "HK-01".into(),
                    "SG-01".into(),
                    "US-01".into(),
                ],
            },
            ProxyGroup {
                name: "Auto".into(),
                kind: "URLTest".into(),
                selected: Some("HK-01".into()),
                members: vec!["HK-01".into(), "SG-01".into(), "US-01".into()],
            },
        ],
        proxies: [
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
                    kind: "VLESS".into(),
                    udp: Some(true),
                    delay: Some(120),
                    ..Default::default()
                },
            ),
            (
                "SG-01".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
                    udp: Some(false),
                    delay: Some(38),
                    ..Default::default()
                },
            ),
            (
                "US-01".into(),
                ProxyDetails {
                    kind: "Shadowsocks".into(),
                    udp: Some(true),
                    delay: Some(0),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect(),
    };
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Proxies;
            view.state.mode = Some(RunMode::Rule);
            view.state.proxies = Arc::new(chained_snapshot);
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    // Chain resolves Proxy -> Auto -> HK-01 with HK-01's 120ms latency.
    cx.update(|_, cx| {
        let page = page.read(cx);
        let route = page.resolve_route("Auto");
        assert_eq!(route.leaf, "HK-01");
        assert!(route.chained);
        assert_eq!(route.delay, Some(120));
        let stats = page.group_stats(0);
        assert_eq!(stats.fastest, Some(("SG-01".into(), 38)));
        assert_eq!(stats.fast, 2);
        assert_eq!(stats.failed, 1);
    });
    // Clicking group-header quick test queues probes without expanding the group.
    let test_btn = cx.debug_bounds("test-group-0").unwrap();
    cx.simulate_click(test_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(*page.read(cx).rows, [Row::Group(0), Row::Group(1)]);
    });
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(dispatched.iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. })
    )));
    // Expand all opens both groups.
    let expand = cx.debug_bounds("expand-proxies").unwrap();
    cx.simulate_click(expand.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let rows = &page.read(cx).rows;
        assert!(rows.contains(&Row::Toolbar(0)));
        assert!(rows.contains(&Row::Toolbar(1)));
    });
    // Pick fastest selects SG-01 (38ms) in Selector group 0.
    let fastest = cx.debug_bounds("pick-fastest-0").unwrap();
    cx.simulate_click(fastest.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::SelectProxy { group, proxy })
            if group == "Proxy" && proxy == "SG-01"
    )));
    // UDP-only filter retains only UDP-capable nodes (HK-01, US-01) in group 0.
    let udp_btn = cx.debug_bounds("udp-only-0").unwrap();
    cx.simulate_click(udp_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let group0_members: Vec<usize> = page
            .read(cx)
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Nodes { group: 0, members } => Some(members.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        assert_eq!(group0_members, vec![1, 3]);
    });
    // Cancel batch testing clears pending queue immediately.
    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.test_queue.push_back("HK-01".into());
            page.test_queued.insert("HK-01".into());
            page.cancel_group_tests(0, cx);
            assert!(page.test_queue.is_empty());
            assert!(page.test_queued.is_empty());
            assert!(page.batch_targets.is_empty());
        });
    });
}

#[gpui_kit::test]
fn delay_testing_does_not_shift_group_header_layout_and_tracks_batch_progress(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    let snap = snapshot();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snap);
            v.state.page = Page::Proxies;
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let idle_delay = cx.debug_bounds("group-delay-0").unwrap();
    let idle_test = cx.debug_bounds("test-group-0").unwrap();

    // Single-node delay test must not trigger batch progress or shift any column.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.delay_pending.insert("Node 140".into());
            v.sync_proxies(cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).batch_progress(), None);
    });
    let single_delay = cx.debug_bounds("group-delay-0").unwrap();
    let single_test = cx.debug_bounds("test-group-0").unwrap();
    assert_eq!(single_delay.origin.x, idle_delay.origin.x);
    assert_eq!(single_delay.size.width, idle_delay.size.width);
    assert_eq!(single_test.origin.x, idle_test.origin.x);
    assert_eq!(single_test.size.width, idle_test.size.width);

    // Starting a group batch test tracks exact batch progress and keeps header buttons fixed width.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.delay_pending.clear();
            v.sync_proxies(cx);
        });
        page.update(cx, |p, cx| p.test_all(0, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).batch_progress(), Some((0, 160)));
    });
    let batch_delay = cx.debug_bounds("group-delay-0").unwrap();
    let batch_test = cx.debug_bounds("test-group-0").unwrap();
    assert_eq!(batch_delay.origin.x, idle_delay.origin.x);
    assert_eq!(batch_delay.size.width, idle_delay.size.width);
    assert_eq!(batch_test.origin.x, idle_test.origin.x);
    assert_eq!(batch_test.size.width, idle_test.size.width);
}

#[gpui_kit::test]
fn trailing_odd_proxy_card_matches_full_row_column_width(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.simulate_resize(size(px(1200.), px(800.)));
    let members: Vec<String> = (1..=5).map(|i| format!("Node {i:02}")).collect();
    let proxies = members
        .iter()
        .map(|name| {
            (
                name.clone(),
                ProxyDetails {
                    kind: "AnyTLS".into(),
                    delay: Some(0),
                    ..Default::default()
                },
            )
        })
        .collect();
    let snap = ProxySnapshot {
        groups: vec![ProxyGroup {
            name: "Proxy".into(),
            kind: "Selector".into(),
            selected: Some("Node 01".into()),
            members,
        }],
        proxies,
    };
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snap);
            v.state.page = Page::Proxies;
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let header = cx.debug_bounds("proxy-group-0").unwrap();
    cx.simulate_click(header.center(), Modifiers::default());
    cx.run_until_parked();

    let columns = cx.update(|_, cx| page.read(cx).columns);
    assert!(columns >= 2, "expected multi-column grid, got {columns}");
    let first_row_left = cx.debug_bounds("proxy-card-0-0").unwrap();
    let trailing_selector = match columns {
        2 => "proxy-card-0-4",
        3 => "proxy-card-0-3",
        4 => "proxy-card-0-4",
        other => panic!("unexpected column count: {other}"),
    };
    let trailing_card = cx.debug_bounds(trailing_selector).unwrap();
    assert_eq!(trailing_card.origin.x, first_row_left.origin.x);
    assert_eq!(trailing_card.size.width, first_row_left.size.width);
    assert_eq!(trailing_card.right(), first_row_left.right());
}

#[gpui_kit::test]
fn tailscale_nodes_skip_delay_tests_without_exit_node_and_clean_up_on_toggle(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        AppCommand, AppCommandOutput, AppCommandResult, AppError, CoreNetworkSettings, ErrorCode,
        LoginUrl, TAILSCALE_PROXY, TailscaleOutboundMode, TailscaleSettings, TailscaleStatus,
    };
    use crate::i18n::{Lang, tr};
    use std::net::Ipv4Addr;

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.simulate_resize(size(px(1200.), px(800.)));

    let ts_snapshot = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Proxy".into(),
                kind: "Selector".into(),
                selected: Some("HK-01".into()),
                members: vec![
                    "HK-01".into(),
                    TAILSCALE_PROXY.into(),
                    "Custom-Tailnet".into(),
                    "Custom-Exit".into(),
                ],
            },
            ProxyGroup {
                name: "GLOBAL".into(),
                kind: "Selector".into(),
                selected: Some("HK-01".into()),
                members: vec![
                    "HK-01".into(),
                    TAILSCALE_PROXY.into(),
                    "Custom-Tailnet".into(),
                    "Custom-Exit".into(),
                ],
            },
        ],
        proxies: [
            (
                "HK-01".into(),
                ProxyDetails {
                    kind: "Shadowsocks".into(),
                    delay: Some(45),
                    ..Default::default()
                },
            ),
            (
                TAILSCALE_PROXY.into(),
                ProxyDetails {
                    kind: "Tailscale".into(),
                    tailscale_exit_node: Some(false),
                    ..Default::default()
                },
            ),
            (
                "Custom-Tailnet".into(),
                ProxyDetails {
                    kind: "tailscale".into(),
                    tailscale_exit_node: Some(false),
                    ..Default::default()
                },
            ),
            (
                "Custom-Exit".into(),
                ProxyDetails {
                    kind: "Tailscale".into(),
                    tailscale_exit_node: Some(true),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect(),
    };

    let mut no_exit = CoreNetworkSettings::default();
    *no_exit.tailscale = TailscaleSettings::from_inputs("verge", "", "").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.mode = Some(RunMode::Global);
            v.state.core_network_settings = Some(no_exit.clone());
            v.state.tailscale_status = TailscaleStatus::Authorized {
                ipv4: Some(Ipv4Addr::new(100, 64, 0, 8)),
            };
            v.state.proxies = Arc::new(ts_snapshot);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let _ = rx.try_iter().count();

    // Tailnet-only cards render status pills instead of delay test buttons.
    assert!(cx.debug_bounds("delay-1-0").is_some());
    assert!(cx.debug_bounds("delay-1-1").is_none());
    assert!(cx.debug_bounds("tailnet-status-1-1").is_some());
    assert!(cx.debug_bounds("delay-1-2").is_none());
    assert!(cx.debug_bounds("tailnet-status-1-2").is_some());
    assert!(cx.debug_bounds("delay-1-3").is_some());

    // Group stats exclude tailnet-only nodes from testable and failed counts.
    cx.update(|_, cx| {
        let stats = page.read(cx).group_stats(1);
        assert_eq!(stats.testable, 2);
        assert_eq!(stats.failed, 0);
    });

    // Clicking the tailnet-only card selects it in GLOBAL mode without dispatching TestProxyDelay.
    let card = cx.debug_bounds("proxy-card-1-1").unwrap();
    cx.simulate_click(
        point(card.left() + px(40.), card.center().y),
        Modifiers::default(),
    );
    cx.run_until_parked();
    let click_requests: Vec<_> = rx.try_iter().map(|env| env.request).collect();
    assert!(click_requests.iter().any(|req| {
        matches!(
            req,
            UiRequest::Runtime(RuntimeCommand::SelectProxy { group, proxy })
            if group == "GLOBAL" && proxy == TAILSCALE_PROXY
        )
    }));
    assert!(!click_requests.iter().any(|req| matches!(
        req,
        UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. })
    )));

    // All batch test paths (test_all, test_all_visible_groups, test_all_nodes) skip tailnet-only nodes.
    let drain_tested = || -> Vec<String> {
        let mut names: Vec<String> = rx
            .try_iter()
            .filter_map(|env| match env.request {
                UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) => Some(proxy),
                _ => None,
            })
            .collect();
        names.sort();
        names
    };

    cx.update(|_, cx| page.update(cx, |p, cx| p.test_all(1, cx)));
    cx.run_until_parked();
    assert_eq!(drain_tested(), vec!["Custom-Exit", "HK-01"]);

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.delay_pending.clear();
            v.state.mode = Some(RunMode::Rule);
            v.sync_proxies(cx);
        });
        page.update(cx, |p, cx| p.test_all_visible_groups(cx));
    });
    cx.run_until_parked();
    assert_eq!(drain_tested(), vec!["Custom-Exit", "HK-01"]);

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.delay_pending.clear();
            v.sync_proxies(cx);
        });
        page.update(cx, |p, cx| p.test_all_nodes(cx));
    });
    cx.run_until_parked();
    assert_eq!(drain_tested(), vec!["Custom-Exit", "HK-01"]);

    // Configure an exit node on Verge-Tailscale -> delay button appears and single-node test works.
    let mut with_exit = CoreNetworkSettings::default();
    *with_exit.tailscale = TailscaleSettings::from_inputs("verge", "", "100.64.1.1").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.delay_pending.clear();
            v.state.mode = Some(RunMode::Global);
            v.state.apply_profile(
                &AppCommand::UpdateCoreNetworkSettings {
                    settings: with_exit.clone(),
                },
                AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(with_exit.clone()),
                    summary: String::new(),
                },
            );
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let _ = rx.try_iter().count();

    assert!(cx.debug_bounds("tailnet-status-1-1").is_none());
    let delay_btn = cx.debug_bounds("delay-1-1").unwrap();
    cx.simulate_click(delay_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(drain_tested(), vec![TAILSCALE_PROXY]);

    // When exit-node test fails, targeted failure hint is produced without developer jargon,
    // and clearing exit_node removes stale failure state immediately.
    let err = AppError::new(ErrorCode::ProxyDelayFailed, "503 outbound netstack");
    let tip_zh = super::rows::delay_failure_tooltip(
        TailscaleOutboundMode::ExitNode,
        Some(&err),
        None,
        Lang::ZhCn,
    )
    .unwrap();
    assert_eq!(
        tip_zh,
        tr(Lang::ZhCn, "proxies.tailscale_exit_failed_tooltip")
    );
    assert!(!tip_zh.contains("503"));
    assert!(!tip_zh.contains("outbound"));
    assert!(!tip_zh.contains("netstack"));

    cx.update(|_, cx| {
        let sign_in = super::rows::tailnet_status_presentation(
            TAILSCALE_PROXY,
            &TailscaleStatus::SignIn(LoginUrl::parse("https://login.tailscale.com/a/abc").unwrap()),
            Lang::ZhCn,
            cx,
        );
        assert_eq!(sign_in.label, tr(Lang::ZhCn, "proxies.tailscale_sign_in"));
        let auth = super::rows::tailnet_status_presentation(
            TAILSCALE_PROXY,
            &TailscaleStatus::Authorized {
                ipv4: Some(Ipv4Addr::new(100, 64, 0, 8)),
            },
            Lang::ZhCn,
            cx,
        );
        assert_eq!(auth.label, tr(Lang::ZhCn, "proxies.tailscale_tailnet_only"));
        assert!(auth.tooltip.contains("100.64.0.8"));

        view.update(cx, |v, cx| {
            v.state.delay_errors.insert(TAILSCALE_PROXY.into(), err);
            v.state.apply_profile(
                &AppCommand::UpdateCoreNetworkSettings {
                    settings: no_exit.clone(),
                },
                AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(no_exit),
                    summary: String::new(),
                },
            );
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(!page.read(cx).delay_errors.contains_key(TAILSCALE_PROXY));
        assert_eq!(page.read(cx).group_stats(1).failed, 0);
    });
    assert!(cx.debug_bounds("delay-1-1").is_none());
    assert!(cx.debug_bounds("tailnet-status-1-1").is_some());
}

#[gpui_kit::test]
fn nested_group_selecting_tailnet_only_tailscale_is_skipped_in_batch_tests_and_stats(
    cx: &mut TestAppContext,
) {
    use crate::domain::{
        AppError, CoreNetworkSettings, ErrorCode, TAILSCALE_PROXY, TailscaleSettings,
    };

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.simulate_resize(size(px(1200.), px(800.)));

    let nested_snapshot = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Outer".into(),
                kind: "Selector".into(),
                selected: Some("HK-01".into()),
                members: vec!["HK-01".into(), "Inner".into()],
            },
            ProxyGroup {
                name: "Inner".into(),
                kind: "Selector".into(),
                selected: Some(TAILSCALE_PROXY.into()),
                members: vec![TAILSCALE_PROXY.into(), "HK-01".into()],
            },
        ],
        proxies: [
            (
                "Outer".into(),
                ProxyDetails {
                    kind: "Selector".into(),
                    selected: Some("HK-01".into()),
                    ..Default::default()
                },
            ),
            (
                "Inner".into(),
                ProxyDetails {
                    kind: "Selector".into(),
                    selected: Some(TAILSCALE_PROXY.into()),
                    ..Default::default()
                },
            ),
            (
                "HK-01".into(),
                ProxyDetails {
                    kind: "Shadowsocks".into(),
                    delay: Some(36),
                    ..Default::default()
                },
            ),
            (
                TAILSCALE_PROXY.into(),
                ProxyDetails {
                    kind: "Tailscale".into(),
                    tailscale_exit_node: Some(false),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect(),
    };

    let mut no_exit = CoreNetworkSettings::default();
    *no_exit.tailscale = TailscaleSettings::from_inputs("verge", "", "").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.mode = Some(RunMode::Rule);
            v.state.core_network_settings = Some(no_exit);
            v.state.proxies = Arc::new(nested_snapshot);
            v.state.delay_errors.insert(
                "Inner".into(),
                AppError::new(ErrorCode::ProxyDelayFailed, "stale nested error"),
            );
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    let _ = rx.try_iter().count();

    // Outer group's stats must exclude Inner because Inner currently resolves to tailnet-only Verge-Tailscale.
    cx.update(|_, cx| {
        let stats = page.read(cx).group_stats(0);
        assert_eq!(stats.testable, 1);
        assert_eq!(stats.failed, 0);
        assert!(!page.read(cx).is_delay_testable("Inner"));
    });

    // Batch testing Outer or all visible groups must not enqueue Inner or Verge-Tailscale.
    let drain_tested = || -> Vec<String> {
        let mut names: Vec<String> = rx
            .try_iter()
            .filter_map(|env| match env.request {
                UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) => Some(proxy),
                _ => None,
            })
            .collect();
        names.sort();
        names
    };
    cx.update(|_, cx| page.update(cx, |p, cx| p.test_all(0, cx)));
    cx.run_until_parked();
    assert_eq!(drain_tested(), vec!["HK-01"]);

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.delay_pending.clear();
            v.sync_proxies(cx);
        });
        page.update(cx, |p, cx| p.test_all_visible_groups(cx));
    });
    cx.run_until_parked();
    assert_eq!(drain_tested(), vec!["HK-01"]);
}
