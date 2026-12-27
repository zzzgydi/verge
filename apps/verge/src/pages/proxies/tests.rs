use super::model::NodeRow;
use crate::{
    domain::{ProxyDetails, ProxyGroup, RuntimeCommand},
    ui::{Page, UiRequest},
};
use crate::{
    domain::{ProxySnapshot, RunMode},
    view::MainView,
};
use gpui_kit::component::{ActiveTheme as _, Root};
use gpui_kit::{
    AppContext as _, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point, px, size,
};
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

fn select_dropdown_item(
    cx: &mut VisualTestContext,
    trigger_selector: &'static str,
    item_index: usize,
) {
    let trigger = cx
        .debug_bounds(trigger_selector)
        .unwrap_or_else(|| panic!("missing dropdown trigger {trigger_selector}"));
    cx.simulate_click(trigger.center(), Modifiers::default());
    cx.run_until_parked();
    for _ in 0..=item_index {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn new_group_toolbar_renders_before_search_input_preparation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let (view, cx) = cx.add_window_view(|window, cx| MainView::new(tx, window, cx));
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Proxies;
            view.state.mode = Some(RunMode::Rule);
            view.state.proxies = Arc::new(snapshot());
            page.update(cx, |page, _| page.query = "Node 005".into());
            view.sync_proxies(cx);
        });
        page.update(cx, |page, cx| {
            assert_eq!(page.active_group_index(), Some(0));
            assert_eq!(
                *page.rows,
                [NodeRow {
                    group: 0,
                    members: vec![5]
                }]
            );
            assert!(!page.group_searches.contains_key("Route"));
            // Construct the real toolbar before yielding to the spawned task.
            // The former hard index panicked at this exact point.
            let hairline = cx.theme().border;
            let _ = super::tools::render(0, page, hairline, window, cx);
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
    assert!(cx.debug_bounds("proxy-group-nav").is_some());
    assert!(cx.debug_bounds("proxy-group-nav-header").is_some());
    assert!(cx.debug_bounds("proxy-group-0").is_some());
    assert!(cx.debug_bounds("proxy-group-1").is_none());
    let first = cx.debug_bounds("proxy-card-0-0").unwrap();
    let second = cx.debug_bounds("proxy-card-0-1").unwrap();
    let viewport = cx.debug_bounds("proxy-list").unwrap();
    assert!(second.right() <= viewport.right() + px(1.));
    assert!((first.size.width - second.size.width).abs() < px(2.));
    // A compact two-line hairline cell must fit the text and leave room for more rows.
    assert!((first.size.height - px(64.)).abs() <= px(1.5));
    let name = cx.debug_bounds("proxy-name-0-0").unwrap();
    assert!(name.top() >= first.top() + px(4.));
    assert!(name.bottom() <= first.bottom() - px(4.));
    let test_button = cx.debug_bounds("delay-0-0").unwrap();
    assert!((test_button.center().y - first.center().y).abs() < px(1.5));
    assert!((test_button.size.width - px(super::rows::DELAY_BUTTON_WIDTH)).abs() < px(0.5));
    assert!((test_button.size.height - px(super::rows::DELAY_BUTTON_HEIGHT)).abs() < px(0.5));
    cx.update(|window, cx| {
        let search = page.read(cx).search.clone();
        search.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.simulate_input("Node 005");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            *page.read(cx).rows,
            [NodeRow {
                group: 0,
                members: vec![5]
            }]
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
    assert!(
        cx.debug_bounds("proxy-marker-0-140").is_none(),
        "selected node must not render redundant active pill badge"
    );
    let list = cx.debug_bounds("proxy-list").unwrap();
    assert!(node.top() >= list.top() && node.bottom() <= list.bottom());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.mode = Some(RunMode::Global);
            view.sync_proxies(cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-group-nav").is_none());
    assert!(cx.debug_bounds("proxy-group-0").is_none());
    assert!(cx.debug_bounds("proxies-health-rail").is_none());
    assert!(cx.debug_bounds("proxies-latency-strip").is_some());
    // At 1200px wide in Global mode, matrix width >= 800px -> 3 columns.
    cx.update(|_, cx| assert_eq!(page.read(cx).columns, 3));
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.run_until_parked();
    // At 960px wide in Global mode, matrix width is ~704px (480..800) -> 2 columns.
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).columns, 2);
        assert_eq!(page.read(cx).rows.len(), 80);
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
    assert!(cx.debug_bounds("proxies-direct-empty").is_some());
    assert!(cx.debug_bounds("direct-switch-rule").is_some());
    assert!(cx.debug_bounds("proxies-latency-strip").is_none());
    cx.update(|_, cx| assert!(page.read(cx).rows.is_empty()));
}

#[gpui_kit::test]
fn group_animation_filters_and_batch_tests_keep_retained_state(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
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
    let tools = cx.debug_bounds("proxy-tools-0").unwrap();
    let card = cx.debug_bounds("proxy-card-0-0").unwrap();
    let group = cx.debug_bounds("proxy-group-0").unwrap();
    assert!(card.left() >= group.right() - px(1.));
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
                [NodeRow {
                    group: 0,
                    members: vec![1]
                }]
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
    // Core going offline immediately clears the queue and dispatches no further probes.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.core_status = crate::ui::CoreStatus::Offline;
            view.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let page = page.read(cx);
        assert_eq!(page.queued_test_count(), 0);
        assert_eq!(page.batch_progress(), None);
    });
    assert_eq!(rx.try_iter().count(), 0);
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
    let cols = cx.update(|_, cx| page.read(cx).columns);
    let down_steps = 14 / cols;
    let right_steps = 14 % cols;
    for _ in 0..down_steps {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
    }
    for _ in 0..right_steps {
        cx.simulate_keystrokes("right");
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
    let expected_next = format!("Node {:03}", 14 + cols);
    assert!(rx.try_iter().any(|r| matches!(r.request, UiRequest::Runtime(RuntimeCommand::SelectProxy {proxy,..}) if proxy == expected_next)));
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
    // Clicking group command-band quick test queues probes for active group 0.
    let test_btn = cx.debug_bounds("test-group-0").unwrap();
    cx.simulate_click(test_btn.center(), Modifiers::default());
    cx.run_until_parked();
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert!(dispatched.iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. })
    )));
    // Pick fastest selects SG-01 (38ms) in Selector group 0.
    let fastest = cx.debug_bounds("pick-fastest-0").unwrap();
    cx.simulate_click(fastest.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::SelectProxy { group, proxy })
            if group == "Proxy" && proxy == "SG-01"
    )));
    // Flat toggle buttons are replaced by native Sort/Filter dropdowns; left rail keeps group type label.
    assert!(cx.debug_bounds("udp-only-0").is_none());
    assert!(cx.debug_bounds("hide-unavailable-0").is_none());
    assert!(cx.debug_bounds("node-sort-0").is_some());
    assert!(cx.debug_bounds("group-type-0").is_some());
    assert!(cx.debug_bounds("proxy-meta-0-0").is_some());
    assert!(cx.debug_bounds("proxy-meta-0-1").is_some());
    // UDP-only filter via native Filter dropdown retains only UDP-capable nodes (HK-01, US-01) in group 0.
    select_dropdown_item(cx, "node-filter-0", 0);
    cx.update(|_, cx| {
        let group0_members: Vec<usize> = page
            .read(cx)
            .rows
            .iter()
            .filter(|row| row.group == 0)
            .flat_map(|row| row.members.iter().copied())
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
    assert_eq!(single_delay.right(), idle_delay.right());
    assert!(single_delay.size.width >= idle_delay.size.width);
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

#[gpui_kit::test]
fn p1_left_rail_switching_per_group_filters_and_global_search_coordination(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(64);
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

    let multi_group = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Route".into(),
                kind: "Selector".into(),
                selected: Some("HK-01".into()),
                members: vec!["HK-01".into(), "SG-01".into(), "JP-01".into()],
            },
            ProxyGroup {
                name: "Media".into(),
                kind: "Selector".into(),
                selected: Some("US-01".into()),
                members: vec!["US-01".into(), "UK-01".into()],
            },
            ProxyGroup {
                name: "Work".into(),
                kind: "URLTest".into(),
                selected: Some("DE-Work".into()),
                members: vec!["DE-Work".into(), "FR-Work".into()],
            },
        ],
        proxies: [
            (
                "HK-01".into(),
                ProxyDetails {
                    kind: "VLESS".into(),
                    udp: Some(true),
                    delay: Some(40),
                    ..Default::default()
                },
            ),
            (
                "SG-01".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
                    udp: Some(false),
                    delay: Some(80),
                    ..Default::default()
                },
            ),
            (
                "JP-01".into(),
                ProxyDetails {
                    kind: "Shadowsocks".into(),
                    udp: Some(true),
                    delay: Some(0),
                    ..Default::default()
                },
            ),
            (
                "US-01".into(),
                ProxyDetails {
                    kind: "VLESS".into(),
                    udp: Some(true),
                    delay: Some(120),
                    ..Default::default()
                },
            ),
            (
                "UK-01".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
                    udp: Some(true),
                    delay: Some(0),
                    ..Default::default()
                },
            ),
            (
                "DE-Work".into(),
                ProxyDetails {
                    kind: "AnyTLS".into(),
                    udp: Some(true),
                    delay: Some(55),
                    ..Default::default()
                },
            ),
            (
                "FR-Work".into(),
                ProxyDetails {
                    kind: "AnyTLS".into(),
                    udp: Some(false),
                    delay: Some(90),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect(),
    };

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(multi_group);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1. Apply per-group filter on Route: query "HK" + UDP-only.
    cx.update(|window, cx| {
        page.read(cx).group_searches["Route"]
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    });
    cx.simulate_input("HK");
    cx.run_until_parked();
    assert!(cx.debug_bounds("udp-only-0").is_none());
    assert!(cx.debug_bounds("hide-unavailable-0").is_none());
    select_dropdown_item(cx, "node-filter-0", 0);
    assert!(
        cx.debug_bounds("clear-group-filter-0").is_none(),
        "filter row must not render a redundant clear-filters button"
    );
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.active_group_index(), Some(0));
        assert_eq!(p.group_filters["Route"].query, "HK");
        assert!(p.group_filters["Route"].udp_only);
        assert_eq!(
            *p.rows,
            [NodeRow {
                group: 0,
                members: vec![0]
            }]
        );
    });

    // 2. Switch to Media via left rail and set hide-unavailable on Media via Filter dropdown.
    let media_row = cx.debug_bounds("proxy-group-1").unwrap();
    cx.simulate_click(media_row.center(), Modifiers::default());
    cx.run_until_parked();
    select_dropdown_item(cx, "node-filter-1", 1);
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.active_group_index(), Some(1));
        assert!(p.group_filters["Media"].available_only);
        // UK-01 has delay 0 -> hidden, only US-01 (index 0) remains.
        assert_eq!(
            *p.rows,
            [NodeRow {
                group: 1,
                members: vec![0]
            }]
        );
    });

    // 3. Switch back to Route -> Route's independent GroupFilter is completely preserved!
    let route_row = cx.debug_bounds("proxy-group-0").unwrap();
    cx.simulate_click(route_row.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.active_group_index(), Some(0));
        assert_eq!(p.group_filters["Route"].query, "HK");
        assert!(p.group_filters["Route"].udp_only);
        assert!(p.group_filters["Media"].available_only);
        assert_eq!(
            *p.rows,
            [NodeRow {
                group: 0,
                members: vec![0]
            }]
        );
    });

    // 4. Global cross-group search matching only Work auto-switches to Work and filters left rail,
    //    then clearing restores Route with its per-group filter intact.
    cx.update(|window, cx| {
        page.read(cx)
            .search
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    });
    cx.simulate_input("DE-Work");
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-group-0").is_none());
    assert!(cx.debug_bounds("proxy-group-1").is_none());
    assert!(cx.debug_bounds("proxy-group-2").is_some());
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.active_group_index(), Some(2));
        assert_eq!(
            *p.rows,
            [NodeRow {
                group: 2,
                members: vec![0]
            }]
        );
    });

    cx.simulate_keystrokes("secondary-a backspace");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.active_group_index(), Some(0));
        assert_eq!(p.group_filters["Route"].query, "HK");
        assert!(p.group_filters["Route"].udp_only);
    });

    // 5. Empty filtered result renders clear-filters button and clicking restores all nodes.
    cx.update(|window, cx| {
        let search = page.read(cx).group_searches["Route"].clone();
        search.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("NO-SUCH-NODE");
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-empty-filtered").is_some());
    let clear_btn = cx.debug_bounds("proxies-clear-filters").unwrap();
    cx.simulate_click(clear_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(!p.group_filters.contains_key("Route"));
        let count: usize = p.rows.iter().map(|r| r.members.len()).sum();
        assert_eq!(count, 3);
    });

    // 6. Narrow window (< 660px content width) degrades left rail to top horizontal group strip.
    cx.simulate_resize(size(px(840.), px(640.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-group-nav").is_none());
    assert!(cx.debug_bounds("proxy-group-strip").is_some());
}

#[gpui_kit::test]
fn p1_full_bleed_bounds_and_horizontal_spectrum_popover_motion_and_bridge(cx: &mut TestAppContext) {
    use std::time::Duration;

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(false);
    });
    let (tx, _rx) = mpsc::sync_channel(64);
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
    cx.update(|window, _| window.activate_window());

    let mixed_snapshot = ProxySnapshot {
        groups: vec![ProxyGroup {
            name: "Proxy".into(),
            kind: "Selector".into(),
            selected: Some("Fast-01".into()),
            members: vec![
                "Fast-01".into(),
                "Slow-01".into(),
                "Dead-01".into(),
                "Untested-01".into(),
                "DIRECT".into(),
            ],
        }],
        proxies: [
            (
                "Fast-01".into(),
                ProxyDetails {
                    kind: "VLESS".into(),
                    delay: Some(42),
                    ..Default::default()
                },
            ),
            (
                "Slow-01".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
                    delay: Some(320),
                    ..Default::default()
                },
            ),
            (
                "Dead-01".into(),
                ProxyDetails {
                    kind: "Shadowsocks".into(),
                    delay: Some(0),
                    ..Default::default()
                },
            ),
            (
                "Untested-01".into(),
                ProxyDetails {
                    kind: "AnyTLS".into(),
                    delay: None,
                    ..Default::default()
                },
            ),
            (
                "DIRECT".into(),
                ProxyDetails {
                    kind: "Direct".into(),
                    delay: Some(1),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect(),
    };

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(mixed_snapshot);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();

    // 1. Full-bleed bounds: zero 20px inset inside content-pane, no right vertical rail,
    //    horizontal latency spectrum sits flush across middle pane, and toolbars stay equal height.
    let content_pane = cx.debug_bounds("content-pane").unwrap();
    let page_content = cx.debug_bounds("page-content").unwrap();
    let topbar = cx.debug_bounds("proxies-topbar").unwrap();
    assert!(
        cx.debug_bounds("proxies-health-rail").is_none(),
        "old 42px vertical right health rail must be removed"
    );
    let nav_header = cx
        .debug_bounds("proxy-group-nav-header")
        .expect("left rail must render group section header");
    let nav = cx.debug_bounds("proxy-group-nav").unwrap();
    assert!((nav_header.top() - nav.top()).abs() <= px(1.));
    let nav_header_title = cx
        .debug_bounds("proxy-group-nav-header-title")
        .expect("left rail must render group section title");
    let first_group_name = cx
        .debug_bounds("group-nav-name-0")
        .expect("left rail must render first group name");
    assert!(
        (nav_header_title.left() - (nav.left() + px(crate::appearance::metrics::PAGE_INSET))).abs()
            <= px(0.5),
        "left rail header title {:?} must align to PAGE_INSET from nav left {:?}",
        nav_header_title.left(),
        nav.left()
    );
    assert!(
        (first_group_name.left() - (nav.left() + px(crate::appearance::metrics::PAGE_INSET))).abs()
            <= px(0.5),
        "left rail group name {:?} must align to PAGE_INSET from nav left {:?}",
        first_group_name.left(),
        nav.left()
    );
    let strip = cx
        .debug_bounds("proxies-latency-strip")
        .expect("horizontal latency spectrum strip must render in middle pane");
    let tools = cx.debug_bounds("proxy-tools-0").unwrap();
    let list = cx.debug_bounds("proxy-list").unwrap();
    assert!(
        (topbar.left() - page_content.left()).abs() <= px(1.),
        "topbar must sit flush to page-content left edge (no 20px inset)"
    );
    assert!(
        (topbar.top() - page_content.top()).abs() <= px(1.),
        "topbar must sit flush to page-content top edge (no 20px inset)"
    );
    assert!(
        (page_content.left() - content_pane.left()).abs() <= px(2.),
        "page-content must sit flush inside content-pane"
    );
    assert!(
        strip.top() >= tools.top() && strip.bottom() <= tools.bottom(),
        "mini spectrum strip must sit inline inside proxy-tools command band"
    );
    assert!(
        list.top() >= tools.bottom() - px(1.),
        "proxy list must begin immediately below the 2-row command band"
    );

    // Equal-height alignment across topbar and middle toolbar controls (TOOLBAR_CONTROL_HEIGHT = 28px).
    for selector in [
        "proxies-global-search",
        "test-all-groups",
        "refresh-proxies",
    ] {
        let bounds = cx.debug_bounds(selector).unwrap();
        assert!(
            (bounds.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT)).abs()
                <= px(0.5),
            "topbar control {selector} must be {}px tall, got {:?}",
            crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT,
            bounds.size.height
        );
    }
    assert!(
        cx.debug_bounds("udp-only-0").is_none(),
        "flat UDP toggle button must be replaced by native Filter dropdown"
    );
    assert!(
        cx.debug_bounds("hide-unavailable-0").is_none(),
        "flat hide-unavailable button must be replaced by native Filter dropdown"
    );
    for selector in [
        "group-search-0",
        "node-sort-0",
        "node-filter-0",
        "proxies-latency-strip",
        "pick-fastest-0",
        "locate-0",
        "test-group-0",
    ] {
        let bounds = cx.debug_bounds(selector).unwrap();
        assert!(
            (bounds.size.height - px(28.)).abs() <= px(0.5),
            "middle toolbar control {selector} must be 28px tall, got {:?}",
            bounds.size.height
        );
    }
    assert!(
        cx.debug_bounds("group-active-delay-0").is_none(),
        "redundant single-node delay pill must be removed from group header"
    );
    assert!(
        cx.debug_bounds("group-active-tailnet-0").is_none(),
        "redundant active route badge must be removed from group header"
    );
    let locate = cx.debug_bounds("locate-0").unwrap();
    let pick_fastest = cx.debug_bounds("pick-fastest-0").unwrap();
    let test_group = cx.debug_bounds("test-group-0").unwrap();
    let topbar_test_all = cx.debug_bounds("test-all-groups").unwrap();
    let topbar_refresh = cx.debug_bounds("refresh-proxies").unwrap();
    assert!(
        (locate.size.width - topbar_refresh.size.width).abs() <= px(0.5),
        "locate icon button width {:?} must match topbar refresh width {:?}",
        locate.size.width,
        topbar_refresh.size.width
    );
    assert!(
        (test_group.size.height - topbar_test_all.size.height).abs() <= px(0.5),
        "group test button height {:?} must match topbar test-all height {:?}",
        test_group.size.height,
        topbar_test_all.size.height
    );
    assert!(
        (test_group.size.width - topbar_test_all.size.width).abs() <= px(0.5),
        "group test button width {:?} must match topbar test-all width {:?}",
        test_group.size.width,
        topbar_test_all.size.width
    );
    assert!(
        topbar_refresh.right() < topbar_test_all.left(),
        "topbar action order must be [Refresh] [Test all]"
    );
    assert!(
        locate.right() < pick_fastest.left() && pick_fastest.right() < test_group.left(),
        "header action order must be [Locate] [Pick fastest] [Test group]"
    );
    assert!(
        cx.debug_bounds("proxy-chain-0").is_none(),
        "redundant chain breadcrumb next to group title must be removed"
    );
    let group_title = cx
        .debug_bounds("proxy-group-title-0")
        .expect("clean group title must render in identity row");
    assert!(
        cx.debug_bounds("group-type-0").is_some(),
        "left rail must keep group type label"
    );
    let group_search = cx.debug_bounds("group-search-0").unwrap();
    let first_name = cx.debug_bounds("proxy-name-0-0").unwrap();
    let first_meta = cx.debug_bounds("proxy-meta-0-0").unwrap();
    assert!(
        (group_search.left() - group_title.left()).abs() <= px(0.5),
        "group filter input {:?} must left-align with group title {:?}",
        group_search.left(),
        group_title.left()
    );
    assert!(
        (first_name.left() - group_title.left()).abs() <= px(0.5),
        "left-column node name {:?} must left-align with group title {:?}",
        first_name.left(),
        group_title.left()
    );
    assert!(
        (first_meta.left() - group_title.left()).abs() <= px(0.5),
        "left-column node metadata {:?} must left-align with group title {:?}",
        first_meta.left(),
        group_title.left()
    );
    let node_sort = cx.debug_bounds("node-sort-0").unwrap();
    let node_filter = cx.debug_bounds("node-filter-0").unwrap();
    assert!(
        cx.debug_bounds("proxies-rail-total").is_none(),
        "numeric node count next to inline latency spectrum must be removed"
    );
    assert!(
        node_sort.right() < node_filter.left() && node_filter.right() < strip.left(),
        "filter row order must be [Search] [Sort dropdown] [Filter dropdown] [Mini spectrum]"
    );
    assert!(
        (strip.center().y - node_filter.center().y).abs() <= px(1.),
        "mini spectrum bar must share the exact same toolbar row as Sort/Filter dropdowns"
    );
    assert!(
        (test_group.right() - topbar_test_all.right()).abs() <= px(0.5),
        "test-group right {:?} must flush-align with topbar test-all right {:?}",
        test_group.right(),
        topbar_test_all.right()
    );
    assert!(
        (strip.right() - test_group.right()).abs() <= px(0.5),
        "inline spectrum strip right {:?} must flush-align with test-group right {:?}",
        strip.right(),
        test_group.right()
    );
    assert!(
        (strip.left() - test_group.left()).abs() <= px(0.5),
        "inline spectrum strip left {:?} must align with test-group left {:?}",
        strip.left(),
        test_group.left()
    );
    let cols = cx.read_entity(&page, |p, _| p.columns.max(1));
    let rightmost_selector = match cols {
        1 => "delay-0-0",
        2 => "delay-0-1",
        _ => "delay-0-2",
    };
    let rightmost_delay = cx.debug_bounds(rightmost_selector).unwrap();
    assert!(
        (rightmost_delay.right() - topbar_test_all.right()).abs() <= px(0.5),
        "rightmost node delay button {:?} must flush-align with topbar test-all right {:?}",
        rightmost_delay.right(),
        topbar_test_all.right()
    );
    let group_delay = cx.debug_bounds("group-delay-0").unwrap();
    assert!(
        (group_delay.size.width - px(52.)).abs() <= px(0.5),
        "left rail delay text must use compact 52px min width, got {:?}",
        group_delay.size.width
    );

    // 2. Idle concentric horizontal spectrum geometry (6px inner bar in 10px capsule) and 0 idle frames.
    let idle_capsule = cx.debug_bounds("proxies-latency-capsule").unwrap();
    assert!((f32::from(idle_capsule.size.height) - 10.0).abs() < 0.5);
    assert!(
        (idle_capsule.size.width - test_group.size.width).abs() <= px(0.5)
            && (idle_capsule.right() - test_group.right()).abs() <= px(0.5),
        "latency capsule {:?} must match test-group width and right edge {:?}",
        idle_capsule,
        test_group
    );
    let first_seg = cx.debug_bounds("proxies-latency-segment-first").unwrap();
    let last_seg = cx.debug_bounds("proxies-latency-segment-last").unwrap();
    assert!(first_seg.top() >= idle_capsule.top() + px(1.5));
    assert!(first_seg.bottom() <= idle_capsule.bottom() - px(1.5));
    assert!((f32::from(first_seg.size.height) - 6.0).abs() < 0.5);
    assert!(first_seg.size.width >= px(6.0));
    assert!(last_seg.size.width >= px(6.0));
    assert!(first_seg.right() <= last_seg.left());
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "idle Proxies page must schedule 0 animation frames"
    );
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.pending.insert("Fast-01".into());
            cx.notify();
        });
    });
    cx.run_until_parked();
    let testing_delay = cx.debug_bounds("group-delay-0").unwrap();
    assert!(
        testing_delay.size.width >= px(52.),
        "pending English Testing label must not shrink below 52px min width, got {:?}",
        testing_delay.size.width
    );
    assert!(
        (testing_delay.right() - group_delay.right()).abs() <= px(0.5),
        "pending delay text must stay right-aligned without shifting"
    );
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.pending.remove("Fast-01");
            cx.notify();
        });
    });
    cx.run_until_parked();
    // Drain the frame callbacks queued while the pending spinners were mounted.
    let _ = cx.update(|window, app| window.simulate_next_frame(app));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "clearing pending state must return to 0 scheduled frames"
    );

    let icons = cx.read_entity(&view, |v, _| v.kubai_icons.clone());
    let advance_frame = |cx: &mut VisualTestContext,
                         page: &gpui_kit::Entity<super::ProxyPage>,
                         icons: &gpui_kit::Entity<crate::kubai_icons::KubaiIcons>,
                         delta_ms: f64|
     -> usize {
        let frames = cx.update(|window, app| {
            page.update(app, |p, _| p.rail_overlay.advance_test_clock_ms(delta_ms));
            icons.update(app, |ic, _| ic.advance_test_clock_ms(delta_ms));
            window.simulate_next_frame(app)
        });
        cx.run_until_parked();
        frames
    };

    // 3. Hover enter: downward slide + fade-in + capsule height expansion, settling at ~8px gap and 0 frames.
    let spectrum = cx.debug_bounds("proxies-latency-spectrum").unwrap();
    let frames_before = cx.read_entity(&page, |p, _| p.rail_overlay.frames_requested());
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("proxies-latency-popover").is_none(),
        "popover must wait for 300ms hover-intent delay before mounting"
    );
    assert_eq!(
        cx.read_entity(&page, |p, _| p.rail_overlay.frames_requested()),
        frames_before,
        "hover-intent wait must not spin animation frames"
    );
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "hover-intent wait must keep 0 scheduled idle frames"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("proxies-latency-popover").is_none(),
        "popover must still remain hidden before 300ms hover dwell completes"
    );
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
    let start_bounds = cx
        .debug_bounds("proxies-latency-popover")
        .expect("popover mounts after 300ms hover dwell");
    assert!(
        cx.debug_bounds("proxies-latency-gradient-bar").is_none(),
        "popover must not duplicate the horizontal latency spectrum bar"
    );
    assert!(
        cx.debug_bounds("proxies-latency-close").is_none(),
        "hover-only popover must not render a pin/close button"
    );
    assert!(
        cx.debug_bounds("proxies-popover-test-group").is_none(),
        "popover must not render a bottom test-group button"
    );
    assert!(cx.read_entity(&page, |p, _| p.rail_overlay.is_animating()));
    assert!(cx.read_entity(&page, |p, _| p.rail_overlay.frames_requested()) > frames_before);

    let mid_frames = advance_frame(cx, &page, &icons, 30.0);
    assert!(mid_frames > 0);
    let (mid_opacity, mid_slide) = cx.read_entity(&page, |p, _| p.rail_overlay.popover_progress());
    assert!(mid_opacity > 0.0 && mid_opacity < 1.0);
    assert!(mid_slide < 0.0 && mid_slide > -8.0);
    let mid_bounds = cx.debug_bounds("proxies-latency-popover").unwrap();
    assert!(mid_bounds.top() > start_bounds.top());
    let mid_highlight = cx.read_entity(&page, |p, _| p.rail_overlay.spectrum_highlight_progress());
    assert!(
        mid_highlight > 0.0 && mid_highlight < 1.0,
        "expected mid highlight in (0, 1), got {mid_highlight}"
    );
    let mid_capsule = cx.debug_bounds("proxies-latency-capsule").unwrap();
    assert!(f32::from(mid_capsule.size.height) > 10.0 && f32::from(mid_capsule.size.height) < 12.0);

    let _ = advance_frame(cx, &page, &icons, 200.0);
    for _ in 0..3 {
        let _ = advance_frame(cx, &page, &icons, 400.0);
    }
    let (settled_opacity, settled_slide) =
        cx.read_entity(&page, |p, _| p.rail_overlay.popover_progress());
    assert!((settled_opacity - 1.0).abs() < 1e-4);
    assert!(settled_slide.abs() < 1e-4);
    assert!(
        (cx.read_entity(&page, |p, _| p.rail_overlay.spectrum_highlight_progress()) - 1.0).abs()
            < 1e-4
    );
    assert!(!cx.read_entity(&page, |p, _| p.rail_overlay.is_animating()));
    let settled_bounds = cx.debug_bounds("proxies-latency-popover").unwrap();
    let gap = settled_bounds.top() - spectrum.bottom();
    assert!(
        gap >= px(6.) && gap <= px(10.),
        "expected ~8px vertical gap below spectrum bar, got {gap:?}"
    );
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "settled popover must schedule 0 frames"
    );

    // 4. 25ms stepped pointer movement across vertical hover bridge from spectrum to popover never closes it.
    let x = settled_bounds
        .center()
        .x
        .min(spectrum.right() - px(8.))
        .max(spectrum.left() + px(8.));
    let start_y = f32::from(spectrum.center().y);
    let end_y = f32::from(settled_bounds.center().y);
    for step in 1..=12 {
        let frac = step as f32 / 12.0;
        let y = start_y + (end_y - start_y) * frac;
        cx.simulate_mouse_move(point(x, px(y)), None, Modifiers::default());
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("proxies-latency-popover").is_some(),
            "popover must not close while crossing hover bridge at step {step}"
        );
    }

    // 5. Exit animation + interruptible reversal + click does not pin + hover-out closes cleanly + 0-frame convergence.
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(220));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_some());
    assert!(cx.read_entity(&page, |p, _| p.rail_overlay.is_animating()));
    let _ = advance_frame(cx, &page, &icons, 55.0);
    let (exit_opacity, exit_slide) =
        cx.read_entity(&page, |p, _| p.rail_overlay.popover_progress());
    assert!(exit_opacity > 0.0 && exit_opacity < 1.0);
    assert!(exit_slide < 0.0 && exit_slide > -6.0);
    // Re-enter mid-exit smoothly reverses without jumping to 0.
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    let (rev_opacity, _) = cx.read_entity(&page, |p, _| p.rail_overlay.popover_progress());
    assert!(rev_opacity >= exit_opacity - 0.05);
    let _ = advance_frame(cx, &page, &icons, 200.0);
    // Clicking the spectrum bar does not pin; moving away closes after hover delay + exit animation.
    cx.simulate_click(spectrum.center(), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    let _ = advance_frame(cx, &page, &icons, 200.0);
    for _ in 0..3 {
        let _ = advance_frame(cx, &page, &icons, 400.0);
    }
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "closed popover must converge to 0 scheduled frames"
    );

    // 6. Reduced motion snaps open/closed immediately with 0 animation frames,
    //    and navigating away dismisses any active overlay immediately.
    cx.update(|_, app| app.set_reduce_motion(true));
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_some());
    assert!(!cx.read_entity(&page, |p, _| p.rail_overlay.is_animating()));
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "reduce_motion must schedule 0 frames on popover open"
    );
    cx.update(|_, app| {
        view.update(app, |v, cx| v.navigate(Page::Home, cx));
    });
    cx.run_until_parked();
    assert!(!cx.read_entity(&page, |p, _| p.has_active_overlay()));
}

#[gpui_kit::test]
fn p1_rail_popover_occludes_clicks_over_underlying_proxy_nodes(cx: &mut TestAppContext) {
    use std::time::Duration;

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
    cx.update(|window, _| window.activate_window());

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snapshot());
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    while rx.try_recv().is_ok() {}

    // Hover horizontal spectrum bar to open the latency popover over the top-left proxy cards.
    let spectrum = cx.debug_bounds("proxies-latency-spectrum").unwrap();
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("proxies-latency-popover").is_none(),
        "popover must not mount before 300ms hover dwell"
    );
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    let popover = cx
        .debug_bounds("proxies-latency-popover")
        .expect("popover should open on hover");
    assert!(cx.debug_bounds("proxies-latency-gradient-bar").is_none());
    assert!(cx.debug_bounds("proxies-latency-close").is_none());
    assert!(cx.debug_bounds("proxies-popover-test-group").is_none());

    // Find an unselected proxy card behind the popover and click inside the popover over that card.
    let mut overlap_point = None;
    for selector in [
        "proxy-card-0-0",
        "proxy-card-0-1",
        "proxy-card-0-2",
        "proxy-card-0-3",
        "proxy-card-0-4",
        "proxy-card-0-5",
        "proxy-card-0-6",
        "proxy-card-0-7",
        "proxy-card-0-8",
        "proxy-card-0-9",
        "proxy-card-0-10",
        "proxy-card-0-11",
    ] {
        if let Some(card) = cx.debug_bounds(selector) {
            let left = card.left().max(popover.left() + px(8.));
            let right = card.right().min(popover.right() - px(8.));
            let top = card.top().max(popover.top() + px(8.));
            let bottom = card.bottom().min(popover.bottom() - px(8.));
            if right > left + px(4.) && bottom > top + px(4.) {
                overlap_point = Some(point((left + right) / 2., (top + bottom) / 2.));
                break;
            }
        }
    }
    let click_pt = overlap_point
        .expect("popover must overlap at least one underlying proxy node card at 1200x800");
    cx.simulate_mouse_move(click_pt, None, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_click(click_pt, Modifiers::default());
    cx.run_until_parked();
    let leaked: Vec<_> = rx.try_iter().collect();
    assert!(
        leaked.is_empty(),
        "clicking blank popover surface must not click through to underlying proxy cards, got {leaked:?}"
    );
    assert!(
        cx.debug_bounds("proxies-latency-popover").is_some(),
        "clicking inside hovered popover keeps it open"
    );

    // Moving the pointer off the popover closes it after the hover delay.
    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());
}

#[gpui_kit::test]
fn rail_popover_quick_sweep_under_300ms_never_opens(cx: &mut TestAppContext) {
    use std::time::Duration;

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(false);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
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
    cx.update(|window, _| window.activate_window());

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.core_status = crate::ui::CoreStatus::Running;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snapshot());
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let _ = window.simulate_next_frame(app);
    });
    cx.run_until_parked();

    let spectrum = cx.debug_bounds("proxies-latency-spectrum").unwrap();
    let frames_before = cx.read_entity(&page, |p, _| p.rail_overlay.frames_requested());

    // Sweep pointer onto the latency spectrum and leave before 300ms.
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());

    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());

    cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
    cx.run_until_parked();

    // Even long after the original 300ms window passes, the cancelled sweep never opens the popover.
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());
    assert!(!cx.read_entity(&page, |p, _| p.has_active_overlay()));
    assert_eq!(
        cx.read_entity(&page, |p, _| p.rail_overlay.frames_requested()),
        frames_before,
        "quick sweep must not trigger popover animation frames"
    );
    assert_eq!(
        cx.update(|window, app| window.simulate_next_frame(app)),
        0,
        "cancelled sweep must schedule 0 idle frames"
    );

    // Re-entering starts a fresh 300ms dwell timer and opens once dwell completes.
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-latency-popover").is_none());
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("proxies-latency-popover").is_some(),
        "dwelling >= 300ms on the latency spectrum must open the popover"
    );
}

#[gpui_kit::test]
fn p1_clear_filters_restores_pre_search_group_and_jump_to_group_handles_search_and_global(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(64);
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

    let snap = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "Route".into(),
                kind: "Selector".into(),
                selected: Some("Auto".into()),
                members: vec!["Auto".into(), "HK-01".into()],
            },
            ProxyGroup {
                name: "Media".into(),
                kind: "Selector".into(),
                selected: Some("US-01".into()),
                members: vec!["US-01".into()],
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
                selected: Some("Auto".into()),
                members: vec!["Auto".into(), "HK-01".into(), "US-01".into()],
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
                    ..Default::default()
                },
            ),
            (
                "US-01".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
                    ..Default::default()
                },
            ),
        ]
        .into_iter()
        .collect(),
    };

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snap);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1. Select Media (index 1), search for a non-existent keyword -> empty group match state,
    //    then click "Clear filters" -> must restore Media (index 1), not reset to Route (index 0).
    let media_row = cx.debug_bounds("proxy-group-1").unwrap();
    cx.simulate_click(media_row.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        page.read(cx)
            .search
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    });
    cx.simulate_input("NO-SUCH-GROUP-XYZ");
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxies-no-group-match").is_some());
    let clear_btn = cx.debug_bounds("proxies-clear-filters").unwrap();
    cx.simulate_click(clear_btn.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.query.is_empty());
        assert!(p.search.read(cx).value().is_empty());
        assert_eq!(
            p.active_group_index(),
            Some(1),
            "clearing no-match search must restore pre-search group Media"
        );
    });

    // 2. In Rule mode, when global search excludes target group "Auto" (index 2) while showing "Route" (index 0),
    //    jump_to_group(2) must clear the excluding global search and land cleanly on "Auto".
    cx.update(|window, cx| {
        page.read(cx)
            .search
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    });
    cx.simulate_input("Route");
    cx.run_until_parked();
    assert!(cx.debug_bounds("proxy-group-0").is_some());
    assert!(cx.debug_bounds("proxy-group-2").is_none());
    cx.update(|window, cx| {
        page.update(cx, |p, cx| p.jump_to_group(2, window, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.query.is_empty());
        assert!(p.search.read(cx).value().is_empty());
        assert_eq!(p.active_group_index(), Some(2));
    });
    assert!(cx.debug_bounds("proxy-group-2").is_some());
    cx.update(|_, cx| {
        assert_eq!(
            super::rows::jump_target_group(page.read(cx), "Auto"),
            Some(2)
        );
    });

    // 3. In Global mode, jump_to_group is a no-op and GLOBAL remains active.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.mode = Some(RunMode::Global);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert_eq!(super::rows::jump_target_group(page.read(cx), "Auto"), None);
        page.update(cx, |p, cx| p.jump_to_group(2, window, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(page.read(cx).active_group_index(), Some(3));
    });
}

#[gpui_kit::test]
fn trailing_toolbar_actions_match_exact_width_and_edges_in_both_languages(cx: &mut TestAppContext) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot};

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
    let page = cx.update(|_, cx| view.read(cx).proxy_page.clone());
    cx.simulate_resize(size(px(1200.), px(800.)));

    for language in ["zh-CN", "en"] {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.state.page = Page::Proxies;
                view.state.mode = Some(RunMode::Rule);
                view.state.proxies = Arc::new(snapshot());
                view.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings {
                        language: language.into(),
                        ..Default::default()
                    },
                    data_directory: "/tmp/verge-proxies-toolbar-test".into(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                view.sync_proxies(cx);
                cx.notify();
            });
        });
        cx.run_until_parked();

        let test_group = cx.debug_bounds("test-group-0").unwrap();
        let topbar_test_all = cx.debug_bounds("test-all-groups").unwrap();
        assert!(
            (test_group.size.width - topbar_test_all.size.width).abs() < px(0.5),
            "{language}: test-group width {:?} must match topbar test-all width {:?}",
            test_group.size.width,
            topbar_test_all.size.width
        );
        assert!(
            (test_group.right() - topbar_test_all.right()).abs() < px(0.5),
            "{language}: test-group right {:?} must align with topbar test-all right {:?}",
            test_group.right(),
            topbar_test_all.right()
        );
        let node_sort = cx.debug_bounds("node-sort-0").unwrap();
        let node_filter = cx.debug_bounds("node-filter-0").unwrap();
        let strip = cx.debug_bounds("proxies-latency-strip").unwrap();
        let spectrum = cx.debug_bounds("proxies-latency-spectrum").unwrap();
        let capsule = cx.debug_bounds("proxies-latency-capsule").unwrap();
        assert!(cx.debug_bounds("proxies-rail-total").is_none());
        assert!(cx.debug_bounds("hide-unavailable-0").is_none());
        assert!(cx.debug_bounds("udp-only-0").is_none());
        assert!(
            (test_group.right() - spectrum.right()).abs() < px(0.5)
                && (test_group.left() - spectrum.left()).abs() < px(0.5)
                && (test_group.size.width - spectrum.size.width).abs() < px(0.5),
            "{language}: test-group {:?} must match latency spectrum width and edges {:?}",
            test_group,
            spectrum
        );
        assert!(
            (test_group.right() - capsule.right()).abs() < px(0.5)
                && (test_group.left() - capsule.left()).abs() < px(0.5)
                && (test_group.size.width - capsule.size.width).abs() < px(0.5),
            "{language}: test-group {:?} must match latency capsule width and edges {:?}",
            test_group,
            capsule
        );
        for (name, bounds) in [
            ("test-group", test_group),
            ("node-sort", node_sort),
            ("node-filter", node_filter),
            ("proxies-latency-strip", strip),
        ] {
            assert!(
                (bounds.size.height - px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT)).abs()
                    < px(0.5),
                "{language}: {name} height {:?} must equal TOOLBAR_CONTROL_HEIGHT",
                bounds.size.height
            );
        }

        // Batch-testing cancel state ("Stop" / "停止") must keep the exact same width and edges.
        cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                page.test_queued.insert("Node 000".into());
                assert!(page.group_stats(0).queued > 0);
                cx.notify();
            });
        });
        cx.run_until_parked();
        let stop_group = cx.debug_bounds("test-group-0").unwrap();
        assert!((stop_group.left() - test_group.left()).abs() < px(0.5));
        assert!((stop_group.right() - test_group.right()).abs() < px(0.5));
        assert!((stop_group.size.width - test_group.size.width).abs() < px(0.5));

        cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                page.test_queued.clear();
                cx.notify();
            });
        });
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn delay_button_keeps_spinner_signal_icon_and_label_unclipped_in_both_languages(
    cx: &mut TestAppContext,
) {
    use crate::domain::{ApplicationSettings, ApplicationSettingsSnapshot};

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(32);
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

    for language in ["zh-CN", "en"] {
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.state.page = Page::Proxies;
                view.state.mode = Some(RunMode::Rule);
                view.state.proxies = Arc::new(snapshot());
                view.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings {
                        language: language.into(),
                        ..Default::default()
                    },
                    data_directory: "/tmp/verge-proxies-delay-button-test".into(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                view.sync_proxies(cx);
                cx.notify();
            });
            page.update(cx, |page, cx| {
                page.pending.clear();
                page.delays.clear();
                page.delay_errors.clear();
                page.pending.insert("Node 000".into());
                page.delays.insert("Node 001".into(), 179);
                page.delays.insert("Node 002".into(), 1024);
                page.delays.insert("Node 003".into(), 0);
                cx.notify();
            });
        });
        cx.run_until_parked();

        let member_selectors = [
            (
                "delay-0-0",
                "delay-content-0-0",
                "delay-label-0-0",
                "delay-icon-0-0",
            ),
            (
                "delay-0-1",
                "delay-content-0-1",
                "delay-label-0-1",
                "delay-icon-0-1",
            ),
            (
                "delay-0-2",
                "delay-content-0-2",
                "delay-label-0-2",
                "delay-icon-0-2",
            ),
            (
                "delay-0-3",
                "delay-content-0-3",
                "delay-label-0-3",
                "delay-icon-0-3",
            ),
            (
                "delay-0-4",
                "delay-content-0-4",
                "delay-label-0-4",
                "delay-icon-0-4",
            ),
        ];
        let mut expected_width = None;
        for (member, (button_sel, content_sel, label_sel, icon_sel)) in
            member_selectors.into_iter().enumerate()
        {
            let button = cx
                .debug_bounds(button_sel)
                .unwrap_or_else(|| panic!("{language}: missing delay button for member {member}"));
            let content = cx
                .debug_bounds(content_sel)
                .unwrap_or_else(|| panic!("{language}: missing delay content for member {member}"));
            let label = cx
                .debug_bounds(label_sel)
                .unwrap_or_else(|| panic!("{language}: missing delay label for member {member}"));

            assert!(
                button.size.width <= px(60.5),
                "{language}: member {member} delay button width {:?} must stay compact (<= 60px)",
                button.size.width
            );
            assert!(
                (button.size.width - px(super::rows::DELAY_BUTTON_WIDTH)).abs() < px(0.5),
                "{language}: member {member} delay button width {:?} must equal fixed {}px",
                button.size.width,
                super::rows::DELAY_BUTTON_WIDTH
            );
            if let Some(width) = expected_width {
                assert!(
                    (button.size.width - width).abs() < px(0.5),
                    "{language}: member {member} delay button width {:?} must match other states {:?}",
                    button.size.width,
                    width
                );
            } else {
                expected_width = Some(button.size.width);
            }
            assert!(
                (button.size.height - px(super::rows::DELAY_BUTTON_HEIGHT)).abs() < px(0.5),
                "{language}: member {member} delay button height {:?} must match compact {}px",
                button.size.height,
                super::rows::DELAY_BUTTON_HEIGHT
            );
            assert!(
                content.right() <= button.right() - px(0.5),
                "{language}: member {member} content right {:?} clipped inside button right {:?}",
                content.right(),
                button.right()
            );
            assert!(
                label.right() <= button.right() - px(0.5),
                "{language}: member {member} label right {:?} clipped inside button right {:?}",
                label.right(),
                button.right()
            );

            match member {
                0 => {
                    assert!(
                        cx.debug_bounds(icon_sel).is_none(),
                        "{language}: pending delay button uses Button spinner, not static icon"
                    );
                    assert!(
                        label.left() >= button.left() + px(16.5),
                        "{language}: pending spinner needs full left room before label ({:?} vs {:?})",
                        label.left(),
                        button.left()
                    );
                }
                1 | 2 | 4 => {
                    assert!(
                        cx.debug_bounds(icon_sel).is_none(),
                        "{language}: member {member} numeric/untested delay must render text only without leading icon"
                    );
                    assert!(
                        label.left() >= button.left() + px(6.),
                        "{language}: member {member} label left {:?} clipped inside button left {:?}",
                        label.left(),
                        button.left()
                    );
                    let signal_bars: &[&'static str] = match member {
                        1 => &[
                            "delay-signal-bar-0-1-0",
                            "delay-signal-bar-0-1-1",
                            "delay-signal-bar-0-1-2",
                            "delay-signal-bar-0-1-3",
                        ],
                        2 => &[
                            "delay-signal-bar-0-2-0",
                            "delay-signal-bar-0-2-1",
                            "delay-signal-bar-0-2-2",
                            "delay-signal-bar-0-2-3",
                        ],
                        _ => &[],
                    };
                    for &bar_sel in signal_bars {
                        assert!(
                            cx.debug_bounds(bar_sel).is_none(),
                            "{language}: normal numeric latency must not render signal bar {bar_sel}"
                        );
                    }
                }
                3 => {
                    let icon = cx.debug_bounds(icon_sel).unwrap_or_else(|| {
                        panic!("{language}: timeout delay button must keep alert icon")
                    });
                    assert!(
                        icon.left() >= button.left() + px(1.5),
                        "{language}: member {member} icon left {:?} clipped inside button left {:?}",
                        icon.left(),
                        button.left()
                    );
                    assert!(
                        icon.size.width >= px(12.5),
                        "{language}: member {member} icon box {:?} must include 1px horizontal breathing room",
                        icon.size.width
                    );
                    assert!(
                        icon.right() <= label.left() + px(0.5),
                        "{language}: member {member} icon {:?} must not overlap label {:?}",
                        icon.right(),
                        label.left()
                    );
                }
                _ => unreachable!(),
            }
        }

        // Switching a measured node into testing must not shift its delay button horizontally.
        let idle_bounds = cx.debug_bounds("delay-0-1").unwrap();
        cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                page.pending.insert("Node 001".into());
                cx.notify();
            });
        });
        cx.run_until_parked();
        let testing_bounds = cx.debug_bounds("delay-0-1").unwrap();
        assert!(
            (testing_bounds.left() - idle_bounds.left()).abs() < px(0.5)
                && (testing_bounds.right() - idle_bounds.right()).abs() < px(0.5)
                && (testing_bounds.size.width - idle_bounds.size.width).abs() < px(0.5),
            "{language}: idle delay bounds {:?} must match testing bounds {:?} with zero shift",
            idle_bounds,
            testing_bounds
        );
    }
}

#[gpui_kit::test]
fn r13b2_sort_and_filter_dropdowns_update_order_and_reset(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(64);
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

    let snap = ProxySnapshot {
        groups: vec![ProxyGroup {
            name: "Main".into(),
            kind: "Selector".into(),
            selected: Some("Zeta".into()),
            members: vec!["Zeta".into(), "Alpha".into(), "Beta".into()],
        }],
        proxies: [
            (
                "Zeta".into(),
                ProxyDetails {
                    kind: "AnyTLS".into(),
                    udp: Some(true),
                    delay: Some(180),
                    ..Default::default()
                },
            ),
            (
                "Alpha".into(),
                ProxyDetails {
                    kind: "VLESS".into(),
                    udp: Some(false),
                    delay: Some(40),
                    ..Default::default()
                },
            ),
            (
                "Beta".into(),
                ProxyDetails {
                    kind: "Trojan".into(),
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
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snap);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let member_order = |cx: &mut VisualTestContext| -> Vec<usize> {
        cx.update(|_, cx| {
            page.read(cx)
                .rows
                .iter()
                .flat_map(|row| row.members.iter().copied())
                .collect()
        })
    };
    assert_eq!(member_order(cx), vec![0, 1, 2]);

    // Sort dropdown: item 1 = Latency Asc (Alpha 40ms, Zeta 180ms, Beta 0ms/failed last).
    select_dropdown_item(cx, "node-sort-0", 1);
    assert_eq!(member_order(cx), vec![1, 0, 2]);
    cx.update(|_, cx| assert_eq!(page.read(cx).group_filters["Main"].sort, 2));

    // Sort dropdown: item 2 = Name Asc (Alpha, Beta, Zeta).
    select_dropdown_item(cx, "node-sort-0", 2);
    assert_eq!(member_order(cx), vec![1, 2, 0]);
    cx.update(|_, cx| assert_eq!(page.read(cx).group_filters["Main"].sort, 1));

    // Filter dropdown: item 0 = UDP only (Beta, Zeta), then item 1 = Hide unavailable (Zeta only).
    select_dropdown_item(cx, "node-filter-0", 0);
    assert_eq!(member_order(cx), vec![2, 0]);
    select_dropdown_item(cx, "node-filter-0", 1);
    assert_eq!(member_order(cx), vec![0]);

    // Filter dropdown: item 2 = Reset filters (skips separator), restoring all 3 while keeping Name Asc sort.
    select_dropdown_item(cx, "node-filter-0", 2);
    assert_eq!(member_order(cx), vec![1, 2, 0]);
    cx.update(|_, cx| {
        let filter = &page.read(cx).group_filters["Main"];
        assert!(!filter.udp_only);
        assert!(!filter.available_only);
        assert_eq!(filter.sort, 1);
    });

    // Sort dropdown: item 0 = Default restores original order [0, 1, 2].
    select_dropdown_item(cx, "node-sort-0", 0);
    assert_eq!(member_order(cx), vec![0, 1, 2]);
}

#[gpui_kit::test]
fn r13b2_spectrum_summary_includes_subgroups_and_leaf_nodes_in_total(cx: &mut TestAppContext) {
    use std::collections::HashMap;
    use std::time::Duration;

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (tx, _rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|window, _| window.activate_window());

    // Build a group with 7 nested sub-groups + 79 leaf nodes = 86 total items.
    let mut members = Vec::with_capacity(86);
    let mut groups = Vec::with_capacity(8);
    let mut proxies = std::collections::BTreeMap::new();
    for i in 0..7 {
        let sub_name = format!("SubGroup-{i}");
        members.push(sub_name.clone());
        proxies.insert(
            sub_name.clone(),
            ProxyDetails {
                kind: "URLTest".into(),
                selected: Some("Leaf-00".into()),
                ..Default::default()
            },
        );
        groups.push(ProxyGroup {
            name: sub_name,
            kind: "URLTest".into(),
            selected: Some("Leaf-00".into()),
            members: vec!["Leaf-00".into()],
        });
    }
    for i in 0..79 {
        let leaf_name = format!("Leaf-{i:02}");
        members.push(leaf_name.clone());
        let delay = if i < 30 {
            Some(80)
        } else if i < 50 {
            Some(320)
        } else if i < 60 {
            Some(0)
        } else {
            None
        };
        proxies.insert(
            leaf_name,
            ProxyDetails {
                kind: "AnyTLS".into(),
                udp: Some(true),
                delay,
                ..Default::default()
            },
        );
    }
    groups.insert(
        0,
        ProxyGroup {
            name: "Proxy".into(),
            kind: "Selector".into(),
            selected: Some("SubGroup-0".into()),
            members,
        },
    );
    let snap = ProxySnapshot { groups, proxies };

    let summary = super::rail::GroupSpectrumSummary::from_group(
        &snap,
        0,
        &HashMap::new(),
        &HashMap::new(),
        None,
    );
    assert_eq!(summary.low, 30);
    assert_eq!(summary.slow, 20);
    assert_eq!(summary.failed, 10);
    assert_eq!(summary.untested, 19);
    assert_eq!(summary.subgroups, 7);
    assert_eq!(
        summary.total(),
        86,
        "spectrum total must include both nested sub-groups (7) and leaf nodes (79)"
    );

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Proxies;
            v.state.mode = Some(RunMode::Rule);
            v.state.proxies = Arc::new(snap);
            v.sync_proxies(cx);
            cx.notify();
        });
    });
    cx.run_until_parked();

    let spectrum = cx.debug_bounds("proxies-latency-spectrum").unwrap();
    cx.simulate_mouse_move(spectrum.center(), None, Modifiers::default());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(320));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("proxies-latency-popover").is_some(),
        "hovering inline mini spectrum bar must open breakdown popover after 300ms"
    );
    assert!(
        cx.debug_bounds("proxies-latency-tier-subgroups").is_some(),
        "popover must show the sub-groups tier row when the group contains nested sub-groups"
    );
}

#[gpui_kit::test]
fn direct_mode_centers_description_and_rule_action(
    cx: &mut TestAppContext,
) {
    use crate::{
        appearance::metrics,
        domain::{ApplicationSettings, ApplicationSettingsSnapshot},
    };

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

    for (width, height) in [(1280., 800.), (960., 640.), (520., 640.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for language in ["zh-CN", "en"] {
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.state.page = Page::Proxies;
                    view.state.mode = Some(RunMode::Direct);
                    view.state.proxies = Arc::new(snapshot());
                    view.state.application_settings = Some(ApplicationSettingsSnapshot {
                        settings: ApplicationSettings {
                            language: language.into(),
                            ..Default::default()
                        },
                        data_directory: "/tmp/verge-proxies-direct-empty-test".into(),
                        app_version: None,
                        network_scene_status: Default::default(),
                    });
                    view.sync_proxies(cx);
                    cx.notify();
                });
            });
            cx.run_until_parked();
            let body = cx.debug_bounds("proxies-direct-empty").unwrap();
            let icon = cx.debug_bounds("empty-state-icon").unwrap();
            let desc = cx.debug_bounds("empty-state-description").unwrap();
            let button = cx.debug_bounds("direct-switch-rule").unwrap();
            let gap = button.top() - desc.bottom();
            assert!((px(16.)..=px(20.5)).contains(&gap), "{language} at {width}: {gap:?}");
            let center = (icon.top() + button.bottom()) * 0.5;
            assert!((center - body.center().y).abs() <= px(2.));
            for bounds in [icon, desc, button] {
                assert!((bounds.center().x - body.center().x).abs() <= px(2.));
                assert!(bounds.left() >= body.left() + px(metrics::PAGE_INSET - 1.));
                assert!(bounds.right() <= body.right() - px(metrics::PAGE_INSET - 1.));
            }
            if language == "en" {
                assert!(desc.size.height > px(24.), "English description should wrap");
            }
        }
    }

    let button = cx.debug_bounds("direct-switch-rule").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(rx.try_iter().any(|r| matches!(
        r.request,
        UiRequest::Runtime(RuntimeCommand::SetMode {
            mode: RunMode::Rule
        })
    )));
}
