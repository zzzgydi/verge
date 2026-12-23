use super::{ProxyPage, resolve_chain_in, rows};
use crate::{
    appearance::{self, metrics},
    domain::TailscaleOutboundMode,
    i18n::{fmt, tr},
    pages::components::tag_pill,
    pages::filters::{cmp_ignore_case, contains_ignore_case},
    ui::UiAction,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct GroupFilter {
    pub(super) query: String,
    pub(super) sort: u8,
    pub(super) available_only: bool,
    pub(super) udp_only: bool,
}

impl GroupFilter {
    pub(super) fn is_active(&self) -> bool {
        !self.query.trim().is_empty() || self.sort != 0 || self.available_only || self.udp_only
    }
}

impl ProxyPage {
    pub(super) fn ensure_group_searches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_lang != self.lang {
            for input in self.group_searches.values() {
                input.update(cx, |input, cx| {
                    input.set_placeholder(tr(self.lang, "proxies.filter_this_group"), window, cx)
                });
            }
            self.search_lang = self.lang;
        }
        for group in &self.snapshot.groups {
            if self.group_searches.contains_key(&group.name) {
                continue;
            }
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr(self.lang, "proxies.filter_this_group"))
            });
            let name = group.name.clone();
            self.group_subscriptions.insert(
                group.name.clone(),
                cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.group_filters.entry(name.clone()).or_default().query =
                            input.read(cx).value().to_string();
                        this.rebuild();
                        this.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }
                }),
            );
            self.group_searches.insert(group.name.clone(), input);
        }
    }

    pub(super) fn clear_group_filter(
        &mut self,
        group_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group_filters.remove(group_name);
        if let Some(input) = self.group_searches.get(group_name) {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.rebuild();
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn filter_members_for_group(
        &self,
        group: usize,
        mut members: Vec<usize>,
    ) -> Vec<usize> {
        let Some(entry) = self.snapshot.groups.get(group) else {
            return Vec::new();
        };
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
        members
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

pub(super) fn render(
    group: usize,
    page: &ProxyPage,
    hairline: Hsla,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let entry = &page.snapshot.groups[group];
    let name = entry.name.clone();
    let lang = page.lang;
    let stats = page.group_stats(group);
    let can_cancel = stats.queued > 0;
    let filter = page.group_filters.get(&name);
    let has_group_filter = filter.is_some_and(GroupFilter::is_active);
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
        .filter(|row| row.group == group)
        .map(|row| row.members.len())
        .sum();
    let total_count = entry.members.len();

    let chain = resolve_chain_in(&page.snapshot, &entry.name);
    let chain_hops: Vec<String> = chain.iter().skip(1).map(|s| (*s).to_owned()).collect();
    let route = entry
        .selected
        .as_deref()
        .map(|selected| page.resolve_route(selected));
    let leaf_detail = route
        .as_ref()
        .and_then(|r| page.snapshot.proxies.get(&r.leaf));
    let leaf_protocol = leaf_detail.map(|d| d.kind.clone());
    let leaf_udp = leaf_detail.is_some_and(|d| d.udp == Some(true));
    let chain_full = chain.join(" → ");
    let chain_tooltip = match (&leaf_protocol, leaf_udp) {
        (Some(proto), true) => format!(
            "{} ({proto} · UDP)",
            fmt(lang, "proxies.chain_tooltip", &[("chain", &chain_full)])
        ),
        (Some(proto), false) => format!(
            "{} ({proto})",
            fmt(lang, "proxies.chain_tooltip", &[("chain", &chain_full)])
        ),
        (None, _) => fmt(lang, "proxies.chain_tooltip", &[("chain", &chain_full)]),
    };

    let active_route_chip = route.as_ref().map(|route| {
        if route.tailscale_mode == TailscaleOutboundMode::TailnetOnly {
            let status =
                rows::tailnet_status_presentation(&route.leaf, &page.tailscale_status, lang, cx);
            return rows::render_tailnet_status_badge(
                format!("group-active-tailnet-{group}"),
                format!("group-active-tailnet-{group}"),
                status,
                cx,
            );
        }
        let delay_view =
            rows::DelayPresentation::new(route.pending, route.delay, route.error, lang, cx);
        let failure_tooltip =
            rows::delay_failure_tooltip(route.tailscale_mode, route.error, route.delay, lang);
        let target = page
            .is_delay_testable(&route.leaf)
            .then(|| route.leaf.clone());
        let color = delay_view.color;
        let pending = route.pending;
        let disabled = target.is_none() || pending;
        Button::new(SharedString::from(format!("group-active-delay-{group}")))
            .debug_selector(move || format!("group-active-delay-{group}"))
            .accessibility_label(format!("{}: {}", route.leaf, delay_view.label))
            .small()
            .w(px(82.))
            .h(px(metrics::COMPACT_CONTROL))
            .flex_shrink_0()
            .rounded(px(6.))
            .border_1()
            .border_color(color.opacity(0.24))
            .custom(delay_view.button_style(cx))
            .child(delay_view.content(pending))
            .disabled(disabled)
            .loading(pending)
            .when_some(failure_tooltip, |btn, tip| btn.tooltip(tip))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(leaf) = &target
                    && !this.pending.contains(leaf)
                {
                    this.dispatch(
                        UiAction::TestDelay {
                            proxy: leaf.clone(),
                            url: "https://www.gstatic.com/generate_204".into(),
                            timeout_ms: 5_000,
                        },
                        cx,
                    );
                }
            }))
            .into_any_element()
    });

    let entity = cx.entity().downgrade();
    let sort_name = name.clone();
    let udp_name = name.clone();
    let avail_name = name.clone();
    let clear_name = name.clone();
    let dark = cx.theme().is_dark();

    let identity_row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap_2p5()
        .child(
            h_flex()
                .id(SharedString::from(format!("proxy-chain-{group}")))
                .debug_selector(move || format!("proxy-chain-{group}"))
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .overflow_hidden()
                .tooltip(move |window, cx| Tooltip::new(chain_tooltip.clone()).build(window, cx))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(164.))
                        .truncate()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(entry.name.clone()),
                )
                .child(tag_pill(
                    rows::group_type_label(&entry.kind, lang),
                    is_selector,
                    cx,
                ))
                .children(chain_hops.iter().enumerate().map(|(hop_idx, hop)| {
                    let is_leaf = hop_idx + 1 == chain_hops.len();
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_1()
                        .when(!is_leaf, |el| el.flex_shrink_0().max_w(px(108.)))
                        .when(is_leaf, |el| el.flex_1().min_w(px(36.)))
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(11.))
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .when(is_leaf, |t| {
                                    t.font_medium().text_color(cx.theme().foreground)
                                })
                                .when(!is_leaf, |t| t.text_color(cx.theme().muted_foreground))
                                .child(hop.clone()),
                        )
                }))
                .when_some(leaf_protocol, |row, proto| {
                    row.child(tag_pill(proto, false, cx))
                })
                .when(leaf_udp, |row| row.child(tag_pill("UDP", false, cx))),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .when_some(active_route_chip, |row, chip| row.child(chip))
                .when(is_selector, |row| {
                    row.child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(("pick-fastest", group))
                            .debug_selector(move || format!("pick-fastest-{group}"))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .outline()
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
                .child(crate::kubai_icons::attach_kubai_button_icon(
                    Button::new(SharedString::from(format!("locate-{group}")))
                        .debug_selector(move || format!("locate-{group}"))
                        .small()
                        .w(px(metrics::COMPACT_CONTROL))
                        .h(px(metrics::COMPACT_CONTROL))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .outline()
                        .accessibility_label(tr(lang, "proxies.locate"))
                        .tooltip(tr(lang, "proxies.locate"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.locate(group, window, cx);
                        })),
                    page.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                        group,
                        crate::kubai_icons::ProxyGroupActionSlot::HeaderLocate,
                    ),
                    crate::kubai_icons::KubaiLineIcon::LocateFixed,
                    px(14.),
                    None,
                    entry.selected.is_none(),
                    false,
                ))
                .child(if can_cancel {
                    crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(SharedString::from(format!("test-group-{group}")))
                            .debug_selector(move || format!("test-group-{group}"))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .w(px(108.))
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_group_tests(group, cx);
                            })),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::HeaderTestOrStop,
                        ),
                        crate::kubai_icons::KubaiLineIcon::CircleStop,
                        px(14.),
                        Some(tr(lang, "proxies.stop_testing").into()),
                        false,
                        false,
                    )
                } else {
                    crate::kubai_icons::attach_kubai_button_icon(
                        Button::new(SharedString::from(format!("test-group-{group}")))
                            .debug_selector(move || format!("test-group-{group}"))
                            .small()
                            .h(px(metrics::COMPACT_CONTROL))
                            .w(px(108.))
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.test_all(group, cx);
                            })),
                        page.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                            group,
                            crate::kubai_icons::ProxyGroupActionSlot::HeaderTestOrStop,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Gauge,
                        px(14.),
                        Some(tr(lang, "proxies.test_group").into()),
                        page.tests_blocked(),
                        false,
                    )
                }),
        );

    let filter_row = h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .debug_selector(move || format!("group-search-{group}"))
                .flex_1()
                .min_w(px(150.))
                .max_w(px(280.))
                .h(px(metrics::COMPACT_CONTROL))
                .when_some(page.group_searches.get(&name), |slot, search| {
                    slot.child(Styled::h(
                        Input::new(search)
                            .small()
                            .rounded(px(6.))
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Settings2).size(px(13.))),
                        px(metrics::COMPACT_CONTROL),
                    ))
                }),
        )
        .when(shown_count != total_count, |bar| {
            bar.child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(22.))
                    .px_1p5()
                    .items_center()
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
                    .debug_selector(move || format!("node-sort-{group}"))
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .flex_shrink_0()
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
                                    this.group_filters.entry(name.clone()).or_default().sort =
                                        value as u8;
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
                .flex_shrink_0()
                .rounded(px(6.))
                .outline()
                .selected(udp_only)
                .label(tr(lang, "proxies.udp_only"))
                .tooltip(tr(lang, "proxies.udp_only_tooltip"))
                .when(udp_only, |button| {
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
                    let filter = this.group_filters.entry(udp_name.clone()).or_default();
                    filter.udp_only = !filter.udp_only;
                    this.rebuild();
                    cx.notify();
                })),
        )
        .child(crate::kubai_icons::attach_kubai_button_icon(
            Button::new(("hide-unavailable", group))
                .debug_selector(move || format!("hide-unavailable-{group}"))
                .small()
                .h(px(metrics::COMPACT_CONTROL))
                .flex_shrink_0()
                .rounded(px(6.))
                .outline()
                .selected(available)
                .when(available, |button| {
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
        ))
        .when(has_group_filter, |bar| {
            bar.child(
                Button::new(("clear-group-filter", group))
                    .debug_selector(move || format!("clear-group-filter-{group}"))
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .ghost()
                    .label(tr(lang, "proxies.clear_filters"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.clear_group_filter(&clear_name, window, cx);
                    })),
            )
        });

    v_flex()
        .debug_selector(move || format!("proxy-tools-{group}"))
        .flex_shrink_0()
        .w_full()
        .px(px(14.))
        .py(px(10.))
        .gap(px(8.))
        .border_b_1()
        .border_color(hairline)
        .child(identity_row)
        .child(filter_row)
        .into_any_element()
}
