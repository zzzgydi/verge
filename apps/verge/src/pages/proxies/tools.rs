use super::{MIDDLE_PANE_LEFT_INSET, MIDDLE_PANE_RIGHT_INSET, ProxyPage, TOOLBAR_ICON_SIZE};
use crate::{
    cell_bridge,
    i18n::{Lang, fmt, tr},
    pages::filters::{cmp_ignore_case, contains_ignore_case},
    ui::UiAction,
};
use cell_ui::palette as c;
use cell_ui::prelude::{
    Align, Badge, BadgeVariant, Button as CellButton, ButtonVariant, Icon as CellIcon, Look,
    Menu as CellMenu, MenuItem, Placement, SearchField, Side, TwExt as _, TwSurfaceExt as _,
    click_row, ink,
};
use cell_ui::theme::is_dark;
use cell_ui::tokens::{
    icon as I,
    role::{control, line},
    space, style,
};
use cell_ui::{skin, tip};
use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::rc::Rc;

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

    pub(super) fn delay_action(&self, proxy: &str) -> UiAction {
        UiAction::TestDelay {
            provider: self
                .snapshot
                .proxies
                .get(proxy)
                .and_then(|p| p.provider.clone()),
            proxy: proxy.to_owned(),
            url: "https://www.gstatic.com/generate_204".into(),
            timeout_ms: 5_000,
        }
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
            let action = self.delay_action(&proxy);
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
                        view.dispatch_sheet_request(action, cx).is_some()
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

#[derive(IntoElement)]
struct PillTrigger {
    id: ElementId,
    btn_id: ElementId,
    debug_id: SharedString,
    tooltip_text: SharedString,
    label: SharedString,
    icon: CellIcon,
    active: bool,
    is_open: bool,
    on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
}

impl RenderOnce for PillTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = is_dark(cx);
        let primary = cx.theme().primary;
        let (fg, glyph, look) = if self.is_open {
            (
                ink(c::FOREGROUND, cx),
                if self.active { primary } else { ink(c::GLYPH, cx) },
                Look::new()
                    .fill(ink(c::SIDEBAR_SELECTED, cx))
                    .shadows(skin::selected(cx)),
            )
        } else if self.active {
            (
                primary,
                primary,
                Look::new()
                    .fill(primary.opacity(if dark { 0.16 } else { 0.10 }))
                    .hover(primary.opacity(if dark { 0.22 } else { 0.15 }))
                    .press(primary.opacity(if dark { 0.26 } else { 0.18 })),
            )
        } else {
            (
                ink(c::MUTED_FOREGROUND, cx),
                ink(c::GLYPH, cx),
                Look::new()
                    .fill(ink(c::MUTED, cx))
                    .hover(ink(c::ACCENT_PRESSED, cx))
                    .press(ink(c::ACCENT_PRESSED, cx)),
            )
        };
        let on_click = self.on_click;
        div()
            .id(self.id)
            .debug_selector(move || self.debug_id.to_string())
            .flex_shrink_0()
            .tooltip(tip(self.tooltip_text))
            .child(
                click_row(self.btn_id, space::_6)
                    .h_n(control::SMALL)
                    .px_n(space::_12)
                    .cursor_pointer()
                    .type_style(style::LABEL)
                    .text_color(fg)
                    .child(self.icon.el(I::SM, glyph))
                    .child(cell_bridge::fade_text(
                        self.label,
                        style::LABEL,
                        false,
                        fg,
                        cx,
                    ))
                    .child(CellIcon::ChevronDown.el(I::XS, ink(c::MUTED_FOREGROUND, cx)))
                    .on_click(move |ev, window, cx| on_click(ev, window, cx))
                    .capsule_look(look),
            )
    }
}

pub(super) fn render(
    group: usize,
    page: &mut ProxyPage,
    _hairline: Hsla,
    window: &mut Window,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let entry = &page.snapshot.groups[group];
    let name = entry.name.clone();
    let lang = page.lang;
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
    let has_filters = page.group_filters.get(&name).is_some_and(|f| {
        !f.query.trim().is_empty() || f.sort != 0 || f.available_only || f.udp_only
    });
    let toggle_label = tr(
        lang,
        if page.filters_expanded {
            "proxies.collapse_filters"
        } else if has_filters {
            "proxies.active_filters"
        } else {
            "proxies.filter_nodes"
        },
    );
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
    let title_tip = name.clone();
    let test_label = tr(
        lang,
        if can_cancel {
            "proxies.stop_testing"
        } else {
            "proxies.test_group"
        },
    );
    let test_disabled = !can_cancel && page.tests_blocked();
    let identity_row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_n(space::_8)
        .child(
            div()
                .id(SharedString::from(format!("proxy-group-title-{group}")))
                .debug_selector(move || format!("proxy-group-title-{group}"))
                .grow()
                .mr_n(space::_6)
                .tooltip(tip(title_tip))
                .child(
                    cell_bridge::fade_text(name, style::BASE, false, ink(c::FOREGROUND, cx), cx)
                        .w_full(),
                ),
        )
        .child(super::rail::render_inline(
            group,
            page,
            summary,
            px(108.),
            cx,
        ))
        .child(
            div()
                .id(("toggle-group-filters-wrap", group))
                .debug_selector(move || format!("toggle-group-filters-{group}"))
                .flex_shrink_0()
                .tooltip(tip(toggle_label))
                .child(
                    CellButton::new(("toggle-group-filters", group))
                        .variant(if page.filters_expanded || has_filters {
                            ButtonVariant::Selected
                        } else {
                            ButtonVariant::Icon
                        })
                        .square()
                        .icon(CellIcon::Sliders)
                        .icon_size(I::MD)
                        .pressed(page.filters_expanded)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filters_expanded = !this.filters_expanded;
                            if !this.filters_expanded {
                                this.node_focus.focus(window, cx);
                            }
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .id(("locate-wrap", group))
                .debug_selector(move || format!("locate-{group}"))
                .flex_shrink_0()
                .tooltip(tip(tr(lang, "proxies.locate")))
                .child(
                    CellButton::new(("locate", group))
                        .variant(ButtonVariant::Icon)
                        .icon(CellIcon::Locate)
                        .icon_size(I::MD)
                        .disabled(entry.selected.is_none())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.locate(group, window, cx);
                        })),
                ),
        )
        .when(is_selector, |row| {
            row.child(
                div()
                    .id(("pick-fastest-wrap", group))
                    .debug_selector(move || format!("pick-fastest-{group}"))
                    .flex_shrink_0()
                    .tooltip(tip(fastest_tooltip))
                    .child(
                        CellButton::new(("pick-fastest", group))
                            .variant(if fastest_actionable {
                                ButtonVariant::Selected
                            } else {
                                ButtonVariant::Icon
                            })
                            .square()
                            .icon(CellIcon::Bolt)
                            .icon_size(I::MD)
                            .disabled(!fastest_actionable)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_fastest(group, cx);
                            })),
                    ),
            )
        })
        .child(
            div()
                .id(("test-group-wrap", group))
                .debug_selector(move || format!("test-group-{group}"))
                .flex_shrink_0()
                .tooltip(tip(test_label))
                .child(
                    CellButton::new(("test-group", group))
                        .variant(if can_cancel {
                            ButtonVariant::Danger
                        } else {
                            ButtonVariant::Icon
                        })
                        .square()
                        .icon(if can_cancel {
                            CellIcon::ToolKill
                        } else {
                            CellIcon::Bolt
                        })
                        .icon_size(I::MD)
                        .disabled(test_disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_cancel {
                                this.cancel_group_tests(group, cx);
                            } else {
                                this.test_all(group, cx);
                            }
                        })),
                ),
        );

    v_flex()
        .debug_selector(move || format!("proxy-tools-{group}"))
        .flex_shrink_0()
        .w_full()
        .pl_n(MIDDLE_PANE_LEFT_INSET)
        .pr_n(MIDDLE_PANE_RIGHT_INSET)
        .py_n(space::_12)
        .gap_n(space::_10)
        .bg_canvas(cx)
        .border_b_1()
        .border_color(ink(c::HAIRLINE_SUBTLE, cx))
        .child(identity_row)
        .when(page.filters_expanded, |band| {
            band.child(render_filters(group, page, window, cx))
        })
        .into_any_element()
}

fn render_filters(
    group: usize,
    page: &ProxyPage,
    window: &mut Window,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement {
    let entry = &page.snapshot.groups[group];
    let name = entry.name.clone();
    let lang = page.lang;
    let filter = page.group_filters.get(&name);
    let sort = filter.map_or(0, |f| f.sort);
    let available = filter.is_some_and(|f| f.available_only);
    let udp_only = filter.is_some_and(|f| f.udp_only);
    let shown_count: usize = page
        .rows
        .iter()
        .filter(|row| row.group == group)
        .map(|row| row.members.len())
        .sum();
    let total_count = entry.members.len();

    let sort_entity = cx.entity().downgrade();
    let filter_entity = cx.entity().downgrade();
    let sort_name = name.clone();
    let filter_name = name.clone();
    let active_filters = usize::from(udp_only) + usize::from(available);
    let sort_short_key = match sort {
        2 => "proxies.sort_delay_short",
        1 => "proxies.sort_name_short",
        _ => "proxies.sort_default_short",
    };
    let sort_label: SharedString = fmt(
        lang,
        "proxies.sort_trigger",
        &[("value", tr(lang, sort_short_key))],
    )
    .into();
    let filter_value = match (udp_only, available) {
        (false, false) => tr(lang, "proxies.filter_all").to_owned(),
        (true, false) => tr(lang, "proxies.filter_udp_only").to_owned(),
        (false, true) => tr(lang, "proxies.hide_unavailable").to_owned(),
        (true, true) => fmt(lang, "proxies.filter_count", &[("count", "2")]),
    };
    let filter_label: SharedString =
        fmt(lang, "proxies.filter_trigger", &[("value", &filter_value)]).into();
    let divider_color = ink(c::HAIRLINE_SUBTLE, cx);

    let sort_dropdown = {
        let sort_label_tip = sort_label.clone();
        let sort_label_btn = sort_label.clone();
        cell_bridge::cell_dropdown(
            ("node-sort-dd", group),
            Placement::new(Side::Below, Align::End),
            window,
            cx,
            move |is_open, toggle| {
                PillTrigger {
                    id: ("node-sort", group).into(),
                    btn_id: ("node-sort-trigger", group).into(),
                    debug_id: format!("node-sort-{group}").into(),
                    tooltip_text: sort_label_tip,
                    label: sort_label_btn,
                    icon: CellIcon::ArrowUpDown,
                    active: sort != 0,
                    is_open,
                    on_click: toggle,
                }
                .into_any_element()
            },
            move |dismiss| {
                let mut menu = CellMenu::new(("node-sort-menu", group)).width(184.);
                for (value, key) in [
                    (0u8, "proxies.sort_default_short"),
                    (2u8, "proxies.sort_delay_asc"),
                    (1u8, "proxies.sort_name_asc"),
                ] {
                    let entity = sort_entity.clone();
                    let name = sort_name.clone();
                    let dismiss_item = dismiss.clone();
                    let checked = sort == value;
                    menu = menu.item(
                        MenuItem::new(
                            SharedString::from(format!("node-sort-item-{group}-{value}")),
                            tr(lang, key),
                        )
                        .active(checked)
                        .trailing(checked.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            dismiss_item(window, cx);
                            let _ = entity.update(cx, |this, cx| {
                                this.set_group_sort(&name, value, cx);
                            });
                        }),
                    );
                }
                menu
            },
        )
    };

    let filter_dropdown = {
        let filter_label_tip = filter_label.clone();
        let filter_label_btn = filter_label.clone();
        cell_bridge::cell_dropdown(
            ("node-filter-dd", group),
            Placement::new(Side::Below, Align::End),
            window,
            cx,
            move |is_open, toggle| {
                PillTrigger {
                    id: ("node-filter", group).into(),
                    btn_id: ("node-filter-trigger", group).into(),
                    debug_id: format!("node-filter-{group}").into(),
                    tooltip_text: filter_label_tip,
                    label: filter_label_btn,
                    icon: CellIcon::Filter,
                    active: active_filters > 0,
                    is_open,
                    on_click: toggle,
                }
                .into_any_element()
            },
            move |dismiss| {
                let udp_entity = filter_entity.clone();
                let udp_name = filter_name.clone();
                let udp_dismiss = dismiss.clone();
                let avail_entity = filter_entity.clone();
                let avail_name = filter_name.clone();
                let avail_dismiss = dismiss.clone();
                let reset_entity = filter_entity.clone();
                let reset_name = filter_name.clone();
                let reset_dismiss = dismiss.clone();
                CellMenu::new(("node-filter-menu", group))
                    .width(208.)
                    .item(
                        MenuItem::new(
                            ("node-filter-udp", group),
                            tr(lang, "proxies.filter_udp_only"),
                        )
                        .active(udp_only)
                        .trailing(udp_only.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            udp_dismiss(window, cx);
                            let _ = udp_entity.update(cx, |this, cx| {
                                this.toggle_group_udp_only(&udp_name, cx);
                            });
                        }),
                    )
                    .item(
                        MenuItem::new(
                            ("node-filter-avail", group),
                            tr(lang, "proxies.hide_unavailable"),
                        )
                        .active(available)
                        .trailing(available.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            avail_dismiss(window, cx);
                            let _ = avail_entity.update(cx, |this, cx| {
                                this.toggle_group_available_only(&avail_name, cx);
                            });
                        }),
                    )
                    .child(
                        div()
                            .my_n(space::_4)
                            .mx_n(space::_8)
                            .h(px(line::HAIRLINE))
                            .bg(divider_color),
                    )
                    .item(
                        MenuItem::new(
                            ("node-filter-reset", group),
                            tr(lang, "proxies.filter_reset"),
                        )
                        .icon(CellIcon::Undo)
                        .disabled(active_filters == 0)
                        .on_click(move |_, window, cx| {
                            reset_dismiss(window, cx);
                            let _ = reset_entity.update(cx, |this, cx| {
                                this.reset_group_filter_flags(&reset_name, cx);
                            });
                        }),
                    )
            },
        )
    };

    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_n(space::_8)
        .child(
            div()
                .debug_selector(move || format!("group-search-{group}"))
                .flex_1()
                .min_w_n(96.)
                .when_some(page.group_searches.get(&name), |slot, search| {
                    slot.child(SearchField::new(search))
                }),
        )
        .when(shown_count != total_count, |bar| {
            bar.child(
                div()
                    .flex_shrink_0()
                    .child(
                        Badge::new(format!("{shown_count}/{total_count}"))
                            .variant(BadgeVariant::Tinted),
                    ),
            )
        })
        .child(sort_dropdown)
        .child(filter_dropdown)
}
