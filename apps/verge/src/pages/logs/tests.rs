use core::prelude::v1::test;
use gpui_kit::component::Root;
use gpui_kit::component::scroll::ScrollbarHandle as _;
use gpui_kit::*;
use std::{cell::RefCell, rc::Rc, sync::mpsc};

use crate::{
    domain::{LogEvent, RealtimeEvent},
    ui::Page,
    view::MainView,
};

#[gpui_kit::test]
fn multiline_logs_fit_and_longest_log_scrolls_both_axes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.simulate_resize(size(px(960.), px(640.)));
    let view = holder.borrow().clone().unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "debug".into(),
                payload: "short first line".into(),
            }));
            view.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "warning".into(),
                payload: "[Update padding failed]\r\nsecond response\n\n🇬🇧 节点详情\tEND".into(),
            }));
            // The longest line isn't the first or initially visible item.
            for i in 2..120 {
                view.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                    source: crate::domain::LogSource::Mihomo,
                    level: "debug".into(),
                    payload: if i == 100 {
                        format!("{} END-OF-LONG-LOG", "long payload 中文 / ".repeat(100))
                    } else {
                        format!("message {i}")
                    },
                }));
            }
            view.navigate(Page::Logs, cx);
        })
    });
    cx.run_until_parked();
    assert!(matches!(
        rx.try_recv().unwrap().request,
        crate::ui::UiRequest::Profile(crate::domain::AppCommand::GetCoreNetworkSettings)
    ));
    let row = cx.debug_bounds("log-row-1").unwrap();
    let text = cx.debug_bounds("log-text-1").unwrap();
    let next = cx.debug_bounds("log-row-2").unwrap();
    assert_eq!(row.size.height, px(96.));
    assert!(
        text.top() >= row.top() && text.bottom() <= row.bottom(),
        "{text:?} vs {row:?}"
    );
    assert_eq!(row.bottom(), next.top());
    let viewport = cx.debug_bounds("log-viewport").unwrap();
    let scroll = cx.update(|_, cx| view.read(cx).log_scroll.clone());
    assert!(
        (scroll.bounds().right() - viewport.right()).abs() <= px(0.5),
        "log scroll container must span full viewport width: {:?} vs {:?}",
        scroll.bounds(),
        viewport
    );
    assert!(
        (scroll.bounds().bottom() - viewport.bottom()).abs() <= px(0.5),
        "log scroll container must span full viewport height: {:?} vs {:?}",
        scroll.bounds(),
        viewport
    );
    assert!(scroll.content_size().width > viewport.size.width * 4.);
    let before = cx.debug_bounds("log-row-0").unwrap();
    cx.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(-320.), px(0.))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.run_until_parked();
    assert!(scroll.offset().x < px(-100.));
    assert!(cx.debug_bounds("log-row-0").unwrap().left() < before.left() - px(100.));
    cx.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-350.))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.run_until_parked();
    assert!(scroll.offset().y < px(-100.));
    cx.update(|_, cx| {
        view.update(cx, |_, cx| {
            scroll.scroll_to_item(100, ScrollStrategy::Top);
            scroll.set_offset(point(px(-1_000_000.), scroll.offset().y));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let longest = cx.debug_bounds("log-row-100").unwrap();
    let longest_text = cx.debug_bounds("log-text-100").unwrap();
    assert!(
        longest.right() <= viewport.right() - px(16.) + px(0.5),
        "longest line must clear vertical scrollbar track: {:?} vs {:?}",
        longest,
        viewport
    );
    assert!(
        (longest.right() - (scroll.bounds().right() - px(super::LOG_LIST_RIGHT_PAD))).abs()
            <= px(1.),
        "end of longest line must stop left of internal right padding: {:?} vs {:?}",
        longest,
        scroll.bounds()
    );
    assert!(
        longest_text.right() <= longest.right(),
        "{longest_text:?} vs {longest:?}"
    );
    let offset = scroll.offset();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: "new event while scrolled".into(),
            }));
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(scroll.offset(), offset);
    cx.update(|_, cx| {
        view.update(cx, |_, cx| {
            scroll.set_offset(point(px(0.), px(-1_000_000.)));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let last_row = cx.debug_bounds("log-row-120").unwrap();
    let last_text = cx.debug_bounds("log-text-120").unwrap();
    assert!(
        last_row.bottom() <= viewport.bottom() - px(16.) + px(0.5),
        "bottom-most log row must clear horizontal scrollbar track: {:?} vs {:?}",
        last_row,
        viewport
    );
    assert!(
        (last_row.bottom() - (scroll.bounds().bottom() - px(super::LOG_LIST_BOTTOM_PAD))).abs()
            <= px(1.),
        "bottom-most log row must stop above internal bottom padding: {:?} vs {:?}",
        last_row,
        scroll.bounds()
    );
    assert!(
        last_text.bottom() <= last_row.bottom(),
        "{last_text:?} vs {last_row:?}"
    );
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.filters.logs.level = Some("warning".into());
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(scroll.offset(), point(px(0.), px(0.)));
    assert!(scroll.content_size().width <= viewport.size.width);
    assert_eq!(scroll.max_offset().x, px(0.));
    assert!(cx.debug_bounds("log-row-1").is_some());
    // Buffer eviction must discard cached widths instead of keeping an old outlier.
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.filters.logs.level = None;
            for _ in 0..510 {
                view.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                    source: crate::domain::LogSource::Mihomo,
                    level: "info".into(),
                    payload: "short replacement".into(),
                }));
            }
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(scroll.content_size().width <= viewport.size.width);
    assert_eq!(scroll.max_offset().x, px(0.));
    assert_eq!(cx.debug_bounds("log-row-0").unwrap().size.height, px(24.));
}

#[gpui_kit::test]
fn log_level_pruning_invalidates_cached_dimensions(cx: &mut TestAppContext) {
    use crate::domain::{AppCommand, AppCommandOutput, AppCommandResult, CoreNetworkSettings};
    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.state.page = Page::Logs;
            for (level, text) in [
                ("error", "first"),
                ("debug", "discard"),
                ("warning", "a\nb\nc"),
                ("error", "last"),
            ] {
                view.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                    source: crate::domain::LogSource::Mihomo,
                    level: level.into(),
                    payload: text.into(),
                }));
            }
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("log-row-2").unwrap().size.height, px(72.));
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let settings = CoreNetworkSettings {
                log_level: "warning".into(),
                ..Default::default()
            };
            view.state.apply_profile(
                &AppCommand::UpdateCoreNetworkSettings {
                    settings: settings.clone(),
                },
                AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(settings),
                    summary: String::new(),
                },
            );
            cx.notify();
        })
    });
    cx.run_until_parked();
    let multiline = cx.debug_bounds("log-row-1").unwrap();
    assert_eq!(multiline.size.height, px(72.));
    assert_eq!(
        multiline.bottom(),
        cx.debug_bounds("log-row-2").unwrap().top()
    );
}

#[test]
fn selected_log_recomputes_live_line_number_after_front_eviction() {
    let selected = super::SelectedLog {
        seq_id: 12,
        epoch: 3,
        line_number: 13,
        event: LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "info".into(),
            payload: "retained event".into(),
        },
    };
    assert_eq!(selected.current_line_number(0, 3), 13);
    assert_eq!(selected.current_line_number(5, 3), 8);
    assert_eq!(selected.current_line_number(12, 3), 1);
    // Evicted past seq_id or epoch changed falls back cleanly to snapshot line number.
    assert_eq!(selected.current_line_number(15, 3), 13);
    assert_eq!(selected.current_line_number(5, 4), 13);
}

#[gpui_kit::test]
fn logs_source_switcher_decouples_mihomo_and_tap_logs_clear_and_polling(cx: &mut TestAppContext) {
    use crate::domain::{TapCommand, TapCommandOutput};
    use crate::tap::TapLogEntry;
    use crate::ui::UiRequest;
    use std::time::Duration;

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(64);
    let holder = Rc::new(RefCell::new(None));
    let slot = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(680.)));
    cx.update(|window, app| {
        window.activate_window();
        view.update(app, |v, cx| {
            v.state.page = Page::Logs;
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: "mihomo runtime message".into(),
            }));
            cx.notify();
        });
    });
    cx.run_until_parked();

    let app = cx.debug_bounds("logs-source-app").unwrap();
    let mihomo = cx.debug_bounds("logs-source-mihomo").unwrap();
    let tap = cx.debug_bounds("logs-source-tap").unwrap();
    assert!(app.right() <= mihomo.left() && mihomo.right() <= tap.left());
    assert_eq!(
        cx.read_entity(&view, |v, _| v.log_source),
        super::LogSource::Mihomo
    );
    assert!(cx.debug_bounds("log-row-0").is_some());
    assert!(!cx.read_entity(&view, |v, _| v.has_tap_logs_poll_task()));

    // App has its own history and selection, even at the same revision as Mihomo.
    cx.simulate_resize(size(px(960.), px(640.)));
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: super::LogSource::App,
                level: "info".into(),
                payload: "System proxy phase=write\nbackend=helper".into(),
            }));
            cx.notify();
        });
    });
    cx.run_until_parked();
    let app_btn = cx.debug_bounds("logs-source-app").unwrap();
    let group = cx.debug_bounds("logs-source-group").unwrap();
    let search = cx.debug_bounds("logs-search").unwrap();
    assert!(group.right() <= search.left());
    let first_height = cx.debug_bounds("log-row-0").unwrap().size.height;
    cx.simulate_click(app_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.log_source),
        super::LogSource::App
    );
    assert!(cx.debug_bounds("log-row-0").unwrap().size.height > first_height);
    assert!(!cx.read_entity(&view, |v, _| v.has_tap_logs_poll_task()));
    let clear = cx.debug_bounds("logs-clear-entries").unwrap();
    assert!(clear.right() <= px(960.));
    cx.simulate_click(clear.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-row-0").is_none());
    assert!(cx.read_entity(&view, |v, _| {
        v.state.logs_for(super::LogSource::App).entries.is_empty()
    }));
    assert_eq!(
        cx.read_entity(&view, |v, _| v
            .state
            .logs_for(super::LogSource::Mihomo)
            .entries
            .len()),
        1
    );
    assert!(
        !rx.try_iter()
            .any(|e| matches!(e.request, UiRequest::Tap(_)))
    );

    // Switch to Tap while stopped with no logs -> shows empty state with quick jump to MitM.
    let tap_btn = cx.debug_bounds("logs-source-tap").unwrap();
    cx.simulate_click(tap_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_entity(&view, |v, _| v.log_source),
        super::LogSource::Tap
    );
    assert!(cx.debug_bounds("log-row-0").is_none());
    assert!(cx.debug_bounds("logs-open-mitm").is_some());
    assert!(!cx.read_entity(&view, |v, _| v.has_tap_logs_poll_task()));
    let mut saw_status = false;
    let mut saw_get_logs = false;
    while let Ok(envelope) = rx.try_recv() {
        match envelope.request {
            UiRequest::Tap(TapCommand::GetStatus) => saw_status = true,
            UiRequest::Tap(TapCommand::GetLogs) => saw_get_logs = true,
            _ => {}
        }
    }
    assert!(saw_status && saw_get_logs);

    // Populate Tap logs and mark running -> renders Tap rows and polls every 1s.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.tap_status.running = true;
            v.state.apply_tap(
                &TapCommand::GetLogs,
                TapCommandOutput::Logs(vec![
                    TapLogEntry {
                        level: "error".into(),
                        payload: "tapd dial timeout".into(),
                    },
                    TapLogEntry {
                        level: "info".into(),
                        payload: "tapd proxy listening".into(),
                    },
                ]),
            );
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("log-row-0").is_some());
    assert!(cx.debug_bounds("log-row-1").is_some());
    assert!(cx.read_entity(&view, |v, _| v.has_tap_logs_poll_task()));

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let mut polled = false;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(envelope.request, UiRequest::Tap(TapCommand::GetLogs)) {
            polled = true;
        }
    }
    assert!(
        polled,
        "active Tap logs view must poll RefreshTapLogs after 1s"
    );

    // Clearing Tap logs dispatches ClearTapLogs and leaves Mihomo logs untouched.
    let clear_btn = cx.debug_bounds("logs-clear-entries").unwrap();
    cx.simulate_click(clear_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |v, _| {
        v.state.logs_for(super::LogSource::Tap).entries.is_empty()
    }));
    assert_eq!(
        cx.read_entity(&view, |v, _| v
            .state
            .logs_for(super::LogSource::Mihomo)
            .entries
            .len()),
        1
    );
    let mut saw_clear_tap = false;
    while let Ok(envelope) = rx.try_recv() {
        if matches!(envelope.request, UiRequest::Tap(TapCommand::ClearLogs)) {
            saw_clear_tap = true;
        }
    }
    assert!(saw_clear_tap);

    // Switching back to Mihomo cancels Tap polling and shows Mihomo logs intact.
    let mihomo_btn = cx.debug_bounds("logs-source-mihomo").unwrap();
    cx.simulate_click(mihomo_btn.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!cx.read_entity(&view, |v, _| v.has_tap_logs_poll_task()));
    assert!(cx.debug_bounds("log-row-0").is_some());

    // Clicking the MitM button from Tap stopped empty state navigates to Page::Mitm.
    cx.update(|_, app| {
        view.update(app, |v, cx| {
            v.state.tap_status.running = false;
            v.log_source = super::LogSource::Tap;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let open_mitm = cx.debug_bounds("logs-open-mitm").unwrap();
    cx.simulate_click(open_mitm.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.read_entity(&view, |v, _| v.state.page), Page::Mitm);
    assert!(!cx.read_entity(&view, |v, _| v.has_tap_logs_poll_task()));
}
