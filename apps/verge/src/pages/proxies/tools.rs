use super::{ProxyPage, model::Row};
use crate::{
    appearance::{self, metrics},
    i18n::{fmt, tr},
    pages::filters::{cmp_ignore_case, contains_ignore_case},
    ui::UiAction,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[derive(Default)]
pub(super) struct GroupFilter {
    pub(super) query: String,
    sort: u8,
    available_only: bool,
    udp_only: bool,
}

impl ProxyPage {
    pub(super) fn ensure_group_searches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_lang != self.lang {
            for input in self.group_searches.values() {
                input.update(cx, |input, cx| {
                    input.set_placeholder(tr(self.lang, "proxies.filter_nodes"), window, cx)
                });
            }
            self.search_lang = self.lang;
        }
        for group in &self.snapshot.groups {
            if self.group_searches.contains_key(&group.name) {
                continue;
            }
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(self.lang, "proxies.filter_nodes"))
            });
            let name = group.name.clone();
            self.group_subscriptions.insert(
                group.name.clone(),
                cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.group_filters.entry(name.clone()).or_default().query =
                            input.read(cx).value().to_string();
                        this.rebuild();
                        cx.notify();
                    }
                }),
            );
            self.group_searches.insert(group.name.clone(), input);
        }
    }

    pub(super) fn filter_rows(&self, rows: Vec<Row>) -> Vec<Row> {
        let mut output = Vec::new();
        let mut rows = rows.into_iter().peekable();
        while let Some(row) = rows.next() {
            let Row::Nodes { group, mut members } = row else {
                output.push(row);
                continue;
            };
            while matches!(rows.peek(), Some(Row::Nodes {group:g,..}) if *g == group) {
                if let Some(Row::Nodes { members: more, .. }) = rows.next() {
                    members.extend(more);
                }
            }
            let entry = &self.snapshot.groups[group];
            if let Some(filter) = self.group_filters.get(&entry.name) {
                let query = filter.query.trim().to_lowercase();
                members.retain(|&ix| {
                    let name = &entry.members[ix];
                    let detail = self.snapshot.proxies.get(name);
                    let delay = self
                        .delays
                        .get(name)
                        .copied()
                        .or_else(|| detail.and_then(|p| p.delay));
                    let matches = query.is_empty()
                        || contains_ignore_case(name, &query)
                        || detail.is_some_and(|p| contains_ignore_case(&p.kind, &query));
                    matches
                        && (!filter.available_only
                            || self.is_tailnet_only(name)
                            || (!self.delay_errors.contains_key(name) && delay != Some(0)))
                        && (!filter.udp_only || detail.is_some_and(|p| p.udp == Some(true)))
                });
                if filter.sort != 0 {
                    let delay_key = |name: &String| {
                        if self.is_tailnet_only(name) {
                            return u32::MAX;
                        }
                        self.delays
                            .get(name)
                            .copied()
                            .or_else(|| self.snapshot.proxies.get(name).and_then(|p| p.delay))
                            .filter(|ms| *ms > 0 && !self.delay_errors.contains_key(name))
                            .unwrap_or(u32::MAX)
                    };
                    members.sort_by(|&a, &b| {
                        let name_a = &entry.members[a];
                        let name_b = &entry.members[b];
                        let delay_ord = if filter.sort == 2 {
                            delay_key(name_a).cmp(&delay_key(name_b))
                        } else {
                            std::cmp::Ordering::Equal
                        };
                        delay_ord.then_with(|| cmp_ignore_case(name_a, name_b))
                    });
                }
            }
            output.extend(members.chunks(self.columns).map(|members| Row::Nodes {
                group,
                members: members.to_vec(),
            }));
        }
        output
    }

    pub(super) fn test_all(&mut self, group: usize, cx: &mut Context<Self>) {
        if self.tests_blocked() {
            return;
        }
        self.prune_finished_batch();
        for name in &self.snapshot.groups[group].members {
            if self.is_delay_testable(name)
                && !self.pending.contains(name)
                && self.test_queued.insert(name.clone())
            {
                self.test_queue.push_back(name.clone());
                self.batch_targets.insert(name.clone());
            }
        }
        self.pump_tests(cx);
        cx.notify();
    }

    pub(super) fn pump_tests(&mut self, cx: &mut Context<Self>) {
        if self.tests_blocked() {
            self.test_queue.clear();
            self.test_queued.clear();
            self.batch_targets.clear();
            return;
        }
        for _ in 0..4_usize.saturating_sub(self.pending.len()) {
            let Some(proxy) = self.test_queue.pop_front() else {
                break;
            };
            self.test_queued.remove(&proxy);
            if !self.is_delay_testable(&proxy) {
                self.batch_targets.remove(&proxy);
                continue;
            }
            self.pending.insert(proxy.clone());
            self.test_reserved.insert(proxy.clone());
            let actions = self.actions.clone();
            let page = cx.entity().downgrade();
            cx.defer(move |cx| {
                let accepted = actions
                    .update(cx, |view, cx| {
                        if view.state.connection_notice.is_some()
                            || view.state.core_status == crate::ui::CoreStatus::Offline
                        {
                            return false;
                        }
                        view.dispatch_sheet_request(
                            UiAction::TestDelay {
                                proxy: proxy.clone(),
                                url: "https://www.gstatic.com/generate_204".into(),
                                timeout_ms: 5_000,
                            },
                            cx,
                        )
                        .is_some()
                    })
                    .unwrap_or(false);
                let _ = page.update(cx, |this, cx| {
                    this.test_reserved.remove(&proxy);
                    if !accepted {
                        this.pending.remove(&proxy);
                        this.test_queue.clear();
                        this.test_queued.clear();
                        this.batch_targets.clear();
                    }
                    cx.notify();
                });
            });
        }
    }
}

pub(super) fn render(group: usize, page: &ProxyPage, cx: &mut Context<ProxyPage>) -> AnyElement {
    let global = page.mode == Some(crate::domain::RunMode::Global);
    let entry = &page.snapshot.groups[group];
    let name = entry.name.clone();
    let lang = page.lang;
    let stats = page.group_stats(group);
    let can_cancel = stats.queued > 0;
    let global_batch = global.then(|| page.batch_progress()).flatten();
    let queued_total = page.queued_test_count();
    let filter = page.group_filters.get(&name);
    let sort = filter.map_or(0, |f| f.sort);
    let available = filter.is_some_and(|f| f.available_only);
    let udp_only = filter.is_some_and(|f| f.udp_only);
    let is_selector = entry.kind == "Selector";
    let fastest_target = stats.fastest.as_ref();
    let fastest_actionable = is_selector
        && fastest_target.is_some_and(|(node, _)| entry.selected.as_deref() != Some(node.as_str()));
    let fastest_tooltip = match fastest_target {
        Some((node, ms)) if entry.selected.as_deref() != Some(node.as_str()) => fmt(
            lang,
            "proxies.pick_fastest_tooltip",
            &[("name", node), ("ms", &ms.to_string())],
        ),
        Some(_) => tr(lang, "proxies.pick_fastest_already").to_owned(),
        None => tr(lang, "proxies.pick_fastest_empty").to_owned(),
    };
    let shown_count: usize = page
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Nodes {
                group: row_group,
                members,
            } if *row_group == group => Some(members.len()),
            _ => None,
        })
        .sum();
    let total_count = entry.members.len();
    let entity = cx.entity().downgrade();
    let sort_name = name.clone();
    let udp_name = name.clone();
    let avail_name = name.clone();
    let dark = cx.theme().is_dark();
    h_flex()
        .relative()
        .h(px(if global {
            metrics::PROXY_TOOLBAR - metrics::ITEM_GAP
        } else {
            metrics::PROXY_TOOLBAR
        }))
        .when(!global, |row| {
            row.pb_2().pl(px(metrics::PROXY_GROUP_INSET)).child(
                div()
                    .absolute()
                    .left(px(14.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .w(px(1.))
                    .bg(cx.theme().border.opacity(0.5)),
            )
        })
        .debug_selector(move || format!("proxy-tools-{group}"))
        .child(
            h_flex()
                .size_full()
                .px_2()
                .gap_1p5()
                .items_center()
                .rounded(px(8.))
                .bg(appearance::well_background(cx))
                .border_1()
                .border_color(cx.theme().border.opacity(0.8))
                .child(if let Some((done, total)) = global_batch {
                    if queued_total > 0 {
                        crate::kubai_icons::attach_kubai_button_icon(
                            Button::new("stop-all-tests")
                                .debug_selector(|| "stop-all-tests".into())
                                .small()
                                .h(px(metrics::COMPACT_CONTROL))
                                .rounded(px(6.))
                                .danger()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_all_tests(cx);
                                })),
                            page.kubai_icons.clone(),
                            crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                                group,
                                crate::kubai_icons::ProxyGroupActionSlot::ToolbarTestOrStop,
                            ),
                            crate::kubai_icons::KubaiLineIcon::CircleStop,
                            px(14.),
                            Some(
                                fmt(
                                    lang,
                                    "proxies.testing_progress",
                                    &[("done", &done.to_string()), ("total", &total.to_string())],
                                )
                                .into(),
                            ),
                            false,
                            false,
                        )
                    } else {
                        crate::kubai_icons::attach_kubai_button_icon(
                            Button::new("batch-finishing")
                                .debug_selector(|| "batch-finishing".into())
                                .small()
                                .h(px(metrics::COMPACT_CONTROL))
                                .rounded(px(6.))
                                .outline(),
                            page.kubai_icons.clone(),
                            crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                                group,
                                crate::kubai_icons::ProxyGroupActionSlot::ToolbarTestOrStop,
                            ),
                            crate::kubai_icons::KubaiLineIcon::Gauge,
                            px(14.),
                            Some(format!("{done}/{total}").into()),
                            true,
                            false,
                        )
                    }
                } else if can_cancel {
                    crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(("test-all", group))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .rounded(px(6.))
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_group_tests(group, cx);
                            })),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::ToolbarTestOrStop,
                        ),
                        crate::kubai_icons::KubaiLineIcon::CircleStop,
                        px(14.),
                        Some(tr(lang, "proxies.stop_testing").into()),
                        false,
                        false,
                    )
                } else {
                    crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(("test-all", group))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .rounded(px(6.))
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| this.test_all(group, cx))),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::ToolbarTestOrStop,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Gauge,
                        px(14.),
                        Some(tr(lang, "proxies.test_all").into()),
                        page.tests_blocked(),
                        false,
                    )
                })
                .when(is_selector, |bar| {
                    bar.child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(("pick-fastest", group))
                            .debug_selector(move || format!("pick-fastest-{group}"))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .rounded(px(6.))
                            .ghost()
                            .tooltip(fastest_tooltip)
                            .when(fastest_actionable, |button| {
                                button
                                    .bg(cx.theme().accent)
                                    .text_color(cx.theme().accent_foreground)
                                    .border_1()
                                    .border_color(cx.theme().list_active_border.opacity(if dark {
                                        0.65
                                    } else {
                                        0.8
                                    }))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_fastest(group, cx);
                            })),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::PickFastest,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Zap,
                        px(14.),
                        Some(tr(lang, "proxies.pick_fastest").into()),
                        !fastest_actionable,
                        false,
                    ))
                })
                .when(global, |bar| {
                    bar.child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(("locate-selected", group))
                            .small()
                            .w(px(metrics::COMPACT_CONTROL))
                            .h(px(metrics::COMPACT_CONTROL))
                            .rounded(px(6.))
                            .ghost()
                            .accessibility_label(tr(lang, "proxies.locate"))
                            .tooltip(tr(lang, "proxies.locate"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.locate(group, window, cx);
                            })),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::ToolbarLocate,
                        ),
                        crate::kubai_icons::KubaiLineIcon::LocateFixed,
                        px(14.),
                        None,
                        entry.selected.is_none(),
                        false,
                    ))
                })
                .child(
                    div()
                        .w(px(1.))
                        .h(px(16.))
                        .bg(cx.theme().border.opacity(0.75)),
                )
                .child(
                    // A new snapshot can render before the input preparation task runs.
                    // Keep the slot's width; preparation will notify when the input exists.
                    div().flex_1().min_w(px(90.)).when_some(
                        if global {
                            Some(&page.search)
                        } else {
                            page.group_searches.get(&name)
                        },
                        |slot, search| {
                            slot.child(
                                Input::new(search)
                                    .small()
                                    .cleanable(true)
                                    .prefix(Icon::new(IconName::Search).size(px(13.))),
                            )
                        },
                    ),
                )
                .when(shown_count != total_count, |bar| {
                    bar.child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(cx.theme().accent)
                            .border_1()
                            .border_color(cx.theme().list_active_border.opacity(0.6))
                            .text_size(px(11.))
                            .font_semibold()
                            .font_features(appearance::tabular_nums())
                            .text_color(cx.theme().accent_foreground)
                            .child(format!("{shown_count}/{total_count}")),
                    )
                })
                .child(crate::kubai_icons::kubai_hover_wrap(
                    crate::kubai_icons::kubai_button_content(
                        Button::new(("node-sort", group))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .rounded(px(6.))
                            .outline(),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::Sort,
                        ),
                        crate::kubai_icons::KubaiLineIcon::ArrowUpDown,
                        px(14.),
                        Some(
                            tr(
                                lang,
                                [
                                    "proxies.sort_default",
                                    "proxies.sort_name",
                                    "proxies.sort_delay",
                                ][sort as usize],
                            )
                            .into(),
                        ),
                        false,
                        false,
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        for (value, key) in [
                            "proxies.sort_default",
                            "proxies.sort_name",
                            "proxies.sort_delay",
                        ]
                        .iter()
                        .enumerate()
                        {
                            let entity = entity.clone();
                            let name = sort_name.clone();
                            menu = menu.item(
                                PopupMenuItem::new(tr(lang, key))
                                    .checked(sort as usize == value)
                                    .on_click(move |_, _, cx| {
                                        let _ = entity.update(cx, |this, cx| {
                                            this.group_filters
                                                .entry(name.clone())
                                                .or_default()
                                                .sort = value as u8;
                                            this.rebuild();
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
                    page.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                        group,
                        crate::kubai_icons::ProxyGroupActionSlot::Sort,
                    ),
                    crate::kubai_icons::KubaiLineIcon::ArrowUpDown,
                    true,
                ))
                .child(
                    Button::new(("udp-only", group))
                        .debug_selector(move || format!("udp-only-{group}"))
                        .small()
                        .h(px(metrics::COMPACT_CONTROL))
                        .rounded(px(6.))
                        .ghost()
                        .selected(udp_only)
                        .label(tr(lang, "proxies.udp_only"))
                        .tooltip(tr(lang, "proxies.udp_only_tooltip"))
                        .when(udp_only, |button| {
                            button
                                .bg(cx.theme().accent)
                                .text_color(cx.theme().accent_foreground)
                                .border_1()
                                .border_color(cx.theme().list_active_border.opacity(0.75))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let filter = this.group_filters.entry(udp_name.clone()).or_default();
                            filter.udp_only = !filter.udp_only;
                            this.rebuild();
                            cx.notify();
                        })),
                )
                .child(crate::kubai_icons::attach_kubai_button_icon(
                    Button::new(("hide-unavailable", group))
                        .small()
                        .h(px(metrics::COMPACT_CONTROL))
                        .rounded(px(6.))
                        .ghost()
                        .selected(available)
                        .when(available, |button| {
                            button
                                .bg(cx.theme().accent)
                                .text_color(cx.theme().accent_foreground)
                                .border_1()
                                .border_color(cx.theme().list_active_border.opacity(0.75))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let filter = this.group_filters.entry(avail_name.clone()).or_default();
                            filter.available_only = !filter.available_only;
                            this.rebuild();
                            cx.notify();
                        })),
                    page.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                        group,
                        crate::kubai_icons::ProxyGroupActionSlot::HideUnavailable,
                    ),
                    crate::kubai_icons::KubaiLineIcon::EyeOff,
                    px(14.),
                    Some(tr(lang, "proxies.hide_unavailable").into()),
                    false,
                    false,
                )),
        )
        .into_any_element()
}
