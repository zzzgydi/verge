use super::{
    MIDDLE_PANE_LEFT_INSET, MIDDLE_PANE_RIGHT_INSET, ProxyPage, TOOLBAR_CONTROL_RADIUS,
    TOOLBAR_ICON_SIZE,
};
use crate::{
    appearance::{self, metrics},
    i18n::{Lang, fmt, tr},
    pages::filters::{cmp_ignore_case, contains_ignore_case},
    ui::UiAction,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, StyledExt as _,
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

    fn prune_empty_group_filter(&mut self, group_name: &str) {
        if self
            .group_filters
            .get(group_name)
            .is_some_and(|f| f.query.is_empty() && f.sort == 0 && !f.available_only && !f.udp_only)
        {
            self.group_filters.remove(group_name);
        }
    }

    pub(super) fn set_group_sort(&mut self, group_name: &str, sort: u8, cx: &mut Context<Self>) {
        self.group_filters
            .entry(group_name.to_owned())
            .or_default()
            .sort = sort;
        self.prune_empty_group_filter(group_name);
        self.rebuild();
        cx.notify();
    }

    pub(super) fn toggle_group_udp_only(&mut self, group_name: &str, cx: &mut Context<Self>) {
        let filter = self.group_filters.entry(group_name.to_owned()).or_default();
        filter.udp_only = !filter.udp_only;
        self.prune_empty_group_filter(group_name);
        self.rebuild();
        cx.notify();
    }

    pub(super) fn toggle_group_available_only(&mut self, group_name: &str, cx: &mut Context<Self>) {
        let filter = self.group_filters.entry(group_name.to_owned()).or_default();
        filter.available_only = !filter.available_only;
        self.prune_empty_group_filter(group_name);
        self.rebuild();
        cx.notify();
    }

    pub(super) fn reset_group_filter_flags(&mut self, group_name: &str, cx: &mut Context<Self>) {
        if let Some(filter) = self.group_filters.get_mut(group_name) {
            filter.udp_only = false;
            filter.available_only = false;
        }
        self.prune_empty_group_filter(group_name);
        self.rebuild();
        cx.notify();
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
        self.group_summary = None;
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
                        this.group_summary = None;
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

pub(super) fn trailing_action_width(lang: Lang, window: &Window) -> Pixels {
    let rem = window.rem_size();
    let font_size = rems(0.875).to_pixels(rem);
    let font = window.text_style().font();
    let max_label_width = [
        tr(lang, "proxies.test_all_groups"),
        tr(lang, "proxies.test_group"),
        tr(lang, "proxies.stop_testing"),
    ]
    .into_iter()
    .fold(px(0.), |width, label| {
        let run = TextRun {
            len: label.len(),
            font: font.clone(),
            ..Default::default()
        };
        width.max(
            window
                .text_system()
                .shape_line(label.into(), font_size, &[run], None)
                .width()
                .ceil(),
        )
    });
    let chrome = rems(1.25).to_pixels(rem) + px(TOOLBAR_ICON_SIZE + 2. + 4.);
    max_label_width + chrome
}

fn active_dropdown_style(button: Button, dark: bool, cx: &App) -> Button {
    button
        .bg(cx.theme().accent)
        .text_color(cx.theme().accent_foreground)
        .border_1()
        .border_color(
            cx.theme()
                .list_active_border
                .opacity(if dark { 0.65 } else { 0.8 }),
        )
}

pub(super) fn render(
    group: usize,
    page: &mut ProxyPage,
    hairline: Hsla,
    window: &Window,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let entry = &page.snapshot.groups[group];
    let name = entry.name.clone();
    let lang = page.lang;
    let trailing_action_width = trailing_action_width(lang, window);
    let fallback_width = f32::from(trailing_action_width);
    let spectrum_width = page
        .measured_test_group_width
        .filter(|(measured_lang, _)| *measured_lang == lang)
        .map(|(_, width)| px(width))
        .unwrap_or(trailing_action_width);
    let current_spectrum_width = f32::from(spectrum_width);
    if page
        .group_summary
        .as_ref()
        .is_none_or(|(index, _, _)| *index != group)
    {
        page.group_summary = Some((
            group,
            page.group_stats(group),
            super::rail::GroupSpectrumSummary::from_group(
                &page.snapshot,
                group,
                &page.delays,
                &page.delay_errors,
                page.tailscale_settings.as_ref(),
            ),
        ));
    }
    let (_, stats, summary) = page.group_summary.as_ref().unwrap();
    let can_cancel = stats.queued > 0;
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
        .filter(|row| row.group == group)
        .map(|row| row.members.len())
        .sum();
    let total_count = entry.members.len();

    let sort_entity = cx.entity().downgrade();
    let filter_entity = cx.entity().downgrade();
    let title_tip = name.clone();
    let sort_name = name.clone();
    let filter_name = name.clone();
    let dark = cx.theme().is_dark();
    let active_filters = usize::from(udp_only) + usize::from(available);
    let sort_short_key = match sort {
        2 => "proxies.sort_delay_short",
        1 => "proxies.sort_name_short",
        _ => "proxies.sort_default_short",
    };
    let sort_label = fmt(
        lang,
        "proxies.sort_trigger",
        &[("value", tr(lang, sort_short_key))],
    );
    let filter_value = match (udp_only, available) {
        (false, false) => tr(lang, "proxies.filter_all").to_owned(),
        (true, false) => tr(lang, "proxies.filter_udp_only").to_owned(),
        (false, true) => tr(lang, "proxies.hide_unavailable").to_owned(),
        (true, true) => fmt(lang, "proxies.filter_count", &[("count", "2")]),
    };
    let filter_label = fmt(lang, "proxies.filter_trigger", &[("value", &filter_value)]);

    let identity_row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .id(SharedString::from(format!("proxy-group-title-{group}")))
                .debug_selector(move || format!("proxy-group-title-{group}"))
                .flex_1()
                .min_w_0()
                .mr(px(4.))
                .truncate()
                .text_size(px(14.))
                .line_height(px(20.))
                .font_semibold()
                .text_color(cx.theme().foreground)
                .tooltip(move |window, cx| Tooltip::new(title_tip.clone()).build(window, cx))
                .child(name.clone()),
        )
        .child(crate::kubai_icons::attach_kubai_button_icon(
            Button::new(SharedString::from(format!("locate-{group}")))
                .debug_selector(move || format!("locate-{group}"))
                .small()
                .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .flex_shrink_0()
                .rounded(px(TOOLBAR_CONTROL_RADIUS))
                .outline()
                .when(entry.selected.is_some(), |button| button.cursor_pointer())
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
            px(TOOLBAR_ICON_SIZE),
            None,
            entry.selected.is_none(),
            false,
        ))
        .when(is_selector, |row| {
            row.child(crate::kubai_icons::attach_kubai_button_icon(
                Button::new(("pick-fastest", group))
                    .debug_selector(move || format!("pick-fastest-{group}"))
                    .small()
                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                    .flex_shrink_0()
                    .rounded(px(TOOLBAR_CONTROL_RADIUS))
                    .outline()
                    .tooltip(fastest_tooltip)
                    .when(fastest_actionable, |button| {
                        active_dropdown_style(button, dark, cx).cursor_pointer()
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
                px(TOOLBAR_ICON_SIZE),
                Some(tr(lang, "proxies.pick_fastest").into()),
                !fastest_actionable,
                false,
            ))
        })
        .child({
            let test_group_button = if can_cancel {
                crate::kubai_icons::attach_kubai_button_icon(
                    Button::new(SharedString::from(format!("test-group-{group}")))
                        .debug_selector(move || format!("test-group-{group}"))
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .w(trailing_action_width)
                        .justify_center()
                        .flex_shrink_0()
                        .rounded(px(TOOLBAR_CONTROL_RADIUS))
                        .danger()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cancel_group_tests(group, cx);
                        })),
                    page.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                        group,
                        crate::kubai_icons::ProxyGroupActionSlot::HeaderTestOrStop,
                    ),
                    crate::kubai_icons::KubaiLineIcon::CircleStop,
                    px(TOOLBAR_ICON_SIZE),
                    Some(tr(lang, "proxies.stop_testing").into()),
                    false,
                    false,
                )
            } else {
                let tests_blocked = page.tests_blocked();
                crate::kubai_icons::attach_kubai_button_icon(
                    Button::new(SharedString::from(format!("test-group-{group}")))
                        .debug_selector(move || format!("test-group-{group}"))
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .w(trailing_action_width)
                        .justify_center()
                        .flex_shrink_0()
                        .rounded(px(TOOLBAR_CONTROL_RADIUS))
                        .outline()
                        .when(!tests_blocked, |button| button.cursor_pointer())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.test_all(group, cx);
                        })),
                    page.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                        group,
                        crate::kubai_icons::ProxyGroupActionSlot::HeaderTestOrStop,
                    ),
                    crate::kubai_icons::KubaiLineIcon::Gauge,
                    px(TOOLBAR_ICON_SIZE),
                    Some(tr(lang, "proxies.test_group").into()),
                    tests_blocked,
                    false,
                )
            };
            let entity_for_test_group = cx.entity().downgrade();
            let measure_test_group = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let width = f32::from(bounds.size.width);
                    if width <= 1.0 || (width - current_spectrum_width).abs() <= 0.5 {
                        return;
                    }
                    let entity = entity_for_test_group.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = entity.update(cx, |page, cx| {
                            let prev = page
                                .measured_test_group_width
                                .filter(|(measured_lang, _)| *measured_lang == lang)
                                .map(|(_, measured)| measured)
                                .unwrap_or(fallback_width);
                            if (prev - width).abs() > 0.5 {
                                page.measured_test_group_width = Some((lang, width));
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_full();
            div()
                .relative()
                .flex()
                .flex_shrink_0()
                .items_center()
                .child(measure_test_group)
                .child(test_group_button)
        });

    let filter_row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .debug_selector(move || format!("group-search-{group}"))
                .flex_1()
                .min_w(px(96.))
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .when_some(page.group_searches.get(&name), |slot, search| {
                    slot.child(Styled::h(
                        Input::new(search)
                            .small()
                            .rounded(px(TOOLBAR_CONTROL_RADIUS))
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Settings2).size(px(TOOLBAR_ICON_SIZE))),
                        px(metrics::TOOLBAR_CONTROL_HEIGHT),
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
        .child(
            Button::new(("node-sort", group))
                .debug_selector(move || format!("node-sort-{group}"))
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .flex_shrink_0()
                .rounded(px(TOOLBAR_CONTROL_RADIUS))
                .outline()
                .cursor_pointer()
                .dropdown_caret(true)
                .selected(sort != 0)
                .tooltip(sort_label.clone())
                .label(sort_label)
                .when(sort != 0, |button| active_dropdown_style(button, dark, cx))
                .dropdown_menu(move |mut menu, _, _| {
                    for (value, key) in [
                        (0u8, "proxies.sort_default_short"),
                        (2u8, "proxies.sort_delay_asc"),
                        (1u8, "proxies.sort_name_asc"),
                    ] {
                        let entity = sort_entity.clone();
                        let name = sort_name.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr(lang, key))
                                .checked(sort == value)
                                .on_click(move |_, _, cx| {
                                    let _ = entity.update(cx, |this, cx| {
                                        this.set_group_sort(&name, value, cx);
                                    });
                                }),
                        );
                    }
                    menu
                }),
        )
        .child(
            Button::new(("node-filter", group))
                .debug_selector(move || format!("node-filter-{group}"))
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .flex_shrink_0()
                .rounded(px(TOOLBAR_CONTROL_RADIUS))
                .outline()
                .cursor_pointer()
                .dropdown_caret(true)
                .selected(active_filters > 0)
                .tooltip(filter_label.clone())
                .label(filter_label)
                .when(active_filters > 0, |button| {
                    active_dropdown_style(button, dark, cx)
                })
                .dropdown_menu(move |menu, _, _| {
                    let udp_entity = filter_entity.clone();
                    let udp_name = filter_name.clone();
                    let avail_entity = filter_entity.clone();
                    let avail_name = filter_name.clone();
                    let reset_entity = filter_entity.clone();
                    let reset_name = filter_name.clone();
                    menu.item(
                        PopupMenuItem::new(tr(lang, "proxies.filter_udp_only"))
                            .checked(udp_only)
                            .on_click(move |_, _, cx| {
                                let _ = udp_entity.update(cx, |this, cx| {
                                    this.toggle_group_udp_only(&udp_name, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(tr(lang, "proxies.hide_unavailable"))
                            .checked(available)
                            .on_click(move |_, _, cx| {
                                let _ = avail_entity.update(cx, |this, cx| {
                                    this.toggle_group_available_only(&avail_name, cx);
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr(lang, "proxies.filter_reset"))
                            .disabled(active_filters == 0)
                            .on_click(move |_, _, cx| {
                                let _ = reset_entity.update(cx, |this, cx| {
                                    this.reset_group_filter_flags(&reset_name, cx);
                                });
                            }),
                    )
                }),
        )
        .child(super::rail::render_inline(
            group,
            page,
            summary,
            spectrum_width,
            cx,
        ));

    v_flex()
        .debug_selector(move || format!("proxy-tools-{group}"))
        .flex_shrink_0()
        .w_full()
        .pl(px(MIDDLE_PANE_LEFT_INSET))
        .pr(px(MIDDLE_PANE_RIGHT_INSET))
        .py(px(10.))
        .gap(px(8.))
        .border_b_1()
        .border_color(hairline)
        .child(identity_row)
        .child(filter_row)
        .into_any_element()
}
