use super::*;
use cell_ui::{Align, Menu, MenuItem, Placement, Side};

fn format_probe_summary(
    lang: Lang,
    samples: [Option<&crate::optimization::Measurement>; 2],
) -> String {
    let fmt_one =
        |prefix: &str, sample: Option<&crate::optimization::Measurement>| -> Option<String> {
            let m = sample?;
            match m.delay_ms {
                Some(ms) if ms > 0 => Some(format!("{prefix} {ms} ms")),
                _ => Some(format!("{prefix} {}", tr(lang, "health.unreachable"))),
            }
        };
    let parts: Vec<String> = [fmt_one("Google", samples[0]), fmt_one("CF", samples[1])]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        tr(lang, "health.untested").into()
    } else {
        parts.join(" / ")
    }
}

fn history_detail_summary(lang: Lang, report: &Report) -> String {
    let (alerts, passed) = partition_local_checks(report);
    let stats = probe_stats(report);
    if stats.passed > 0 && stats.failed == 0 {
        let ok_s = stats.passed.to_string();
        let min_s = stats.min_ms.unwrap_or(0).to_string();
        let max_s = stats.max_ms.unwrap_or(0).to_string();
        return i18n::fmt(
            lang,
            "health.history_probes_ok",
            &[
                ("passed", ok_s.as_str()),
                ("min", min_s.as_str()),
                ("max", max_s.as_str()),
            ],
        );
    }
    if stats.failed > 0 {
        let ok_s = stats.passed.to_string();
        let fail_s = stats.failed.to_string();
        return i18n::fmt(
            lang,
            "health.history_probes_fail",
            &[("passed", ok_s.as_str()), ("failed", fail_s.as_str())],
        );
    }
    if !alerts.is_empty() {
        let count = alerts.len().to_string();
        return i18n::fmt(
            lang,
            "health.history_local_alerts",
            &[("count", count.as_str())],
        );
    }
    let count = passed.len().to_string();
    i18n::fmt(
        lang,
        "health.local_passed_count",
        &[("count", count.as_str())],
    )
}

pub(super) fn allow_manual_replacement(verdict: &Verdict) -> bool {
    verdict.state != VisualState::Healthy
}

impl Panel {
    pub(super) fn plan_card(
        &self,
        report: &Report,
        plan: &Plan,
        cx: &mut Context<Self>,
    ) -> cell_ui::Surface<Div> {
        let lang = self.lang;
        let id = plan.id.clone();
        let dismiss_id = plan.id.clone();
        let expired = plan.expires_at <= crate::optimization::now();
        let prev_summary = format_probe_summary(lang, node_samples(report, &plan.previous));
        let next_summary = format_probe_summary(lang, node_samples(report, &plan.proposed));
        let weak = cx.entity().downgrade();
        let apply_weak = weak.clone();
        let discard_weak = weak;
        let apply_disabled = self.disabled() || !self.snapshot.active_probes || expired;

        let fg_ink = ink(c::FOREGROUND, cx);
        let muted_fg = ink(c::MUTED_FOREGROUND, cx);
        v_flex()
            .debug_selector(|| "health-plan-card".into())
            .gap_n(space::_10)
            .p_n(space::_12)
            .squircle_look(
                radius::CARD,
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                    .clip(),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_n(space::_8)
                    .child(cell_bridge::fade_text(
                        tr(lang, "health.change_proposal"),
                        style::LABEL,
                        false,
                        muted_fg,
                        cx,
                    ))
                    .child(Badge::new(plan.group.clone()).variant(BadgeVariant::Secondary)),
            )
            .child(
                v_flex()
                    .gap_n(space::_6)
                    .child(
                        h_flex()
                            .gap_n(space::_8)
                            .items_center()
                            .min_w_0()
                            .child(
                                cell_bridge::fade_text(
                                    plan.previous.clone(),
                                    style::LABEL,
                                    false,
                                    muted_fg,
                                    cx,
                                )
                                .flex_1(),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .type_style(style::LABEL.tabular())
                                    .mono()
                                    .tone_fg(c::DESTRUCTIVE, cx)
                                    .child(prev_summary),
                            ),
                    )
                    .child(cell_bridge::cell_list_divider(cx))
                    .child(
                        h_flex()
                            .gap_n(space::_8)
                            .items_center()
                            .min_w_0()
                            .child(Icon::ArrowRight.el(I::XS, ink(c::GLYPH, cx)))
                            .child(
                                cell_bridge::fade_text(
                                    plan.proposed.clone(),
                                    style::LABEL,
                                    false,
                                    fg_ink,
                                    cx,
                                )
                                .flex_1(),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .type_style(style::LABEL.tabular())
                                    .mono()
                                    .tone_fg(c::SUCCESS, cx)
                                    .child(next_summary),
                            ),
                    ),
            )
            .child(if expired {
                div()
                    .type_style(style::LABEL.in_line(18.))
                    .tone_fg(c::DESTRUCTIVE, cx)
                    .whitespace_normal()
                    .child(tr(lang, "optimization.expired"))
            } else {
                note(tr(lang, "health.switch_consent_short"), cx)
            })
            .child(
                h_flex()
                    .gap_n(space::_8)
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .debug_selector(|| "health-apply".into())
                            .child(
                                Button::new("health-apply")
                                    .variant(ButtonVariant::Primary)
                                    .size(ControlSize::Small)
                                    .label(tr(lang, "optimization.confirm"))
                                    .disabled(apply_disabled)
                                    .on_click(move |_, _, cx| {
                                        if let Some(panel) = apply_weak.upgrade() {
                                            panel.update(cx, |this, cx| {
                                                this.send(Command::Apply { id: id.clone() }, cx);
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "health-discard-plan".into())
                            .child(
                                Button::new("health-discard-plan")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .label(tr(lang, "health.discard_plan"))
                                    .on_click(move |_, window, cx| {
                                        if let Some(panel) = discard_weak.upgrade() {
                                            panel.update(cx, |this, cx| {
                                                this.dismissed_plan = Some(dismiss_id.clone());
                                                this.optimize = false;
                                                this.focus_overlay(window, cx);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    ),
            )
    }

    pub(super) fn inline_compare_bar(
        &self,
        report: &Report,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let weak = cx.entity().downgrade();
        let disabled = self.disabled();
        if report.groups.is_empty() {
            let action_text = tr(lang, "health.open_proxies");
            let run_weak = weak;
            let nav_fg = ink(c::PRIMARY_FOREGROUND, cx);
            return v_flex()
                .gap_n(space::_8)
                .child(note(tr(lang, "health.no_manual_groups"), cx))
                .child(
                    h_flex()
                        .gap_n(space::_8)
                        .items_center()
                        .child(
                            click_row("health-primary", space::_6)
                                .debug_selector(|| "health-primary".into())
                                .h_n(36.)
                                .px_n(space::_20)
                                .type_style(style::LABEL)
                                .text_color(nav_fg)
                                .aria_label(action_text)
                                .child(
                                    div()
                                        .debug_selector(|| "health-primary-label".into())
                                        .min_w_0()
                                        .whitespace_nowrap()
                                        .child(action_text),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "health-primary-icon".into())
                                        .flex()
                                        .items_center()
                                        .flex_shrink_0()
                                        .child(Icon::ChevronRight.el(I::XS, nav_fg)),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.navigate(Page::Proxies, window, cx)
                                }))
                                .capsule_look(skin::primary_button(cx)),
                        )
                        .child(
                            Button::new("health-run")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "health.check_again"))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(panel) = run_weak.upgrade() {
                                        panel.update(cx, |this, cx| this.request_check(cx));
                                    }
                                }),
                        ),
                );
        }
        if !self.snapshot.active_probes {
            let probe_weak = weak.clone();
            let run_weak = weak;
            return v_flex()
                .gap_n(space::_8)
                .child(note(tr(lang, "health.compare_needs_probe"), cx))
                .child(
                    h_flex()
                        .gap_n(space::_8)
                        .items_center()
                        .child(
                            div()
                                .debug_selector(|| "health-primary".into())
                                .child(
                                    Button::new("health-primary")
                                        .variant(ButtonVariant::Primary)
                                        .size(ControlSize::Small)
                                        .label(tr(lang, "health.enable_and_probe"))
                                        .disabled(disabled)
                                        .on_click(move |_, _, cx| {
                                            if let Some(panel) = probe_weak.upgrade() {
                                                panel.update(cx, |this, cx| {
                                                    this.send(Command::AllowProbesAndCheck, cx);
                                                });
                                            }
                                        }),
                                ),
                        )
                        .child(
                            Button::new("health-run")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "health.check_again"))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(panel) = run_weak.upgrade() {
                                        panel.update(cx, |this, cx| this.request_check(cx));
                                    }
                                }),
                        ),
                );
        }
        let groups = report.groups.clone();
        let owner = weak.clone();
        let opt_weak = weak.clone();
        let run_weak = weak;
        let group = self.selected_group.clone();
        let group_valid = group.as_ref().is_some_and(|g| report.groups.contains(g));
        let group_label: String = self
            .selected_group
            .clone()
            .unwrap_or_else(|| tr(lang, "health.choose_group").into());
        let chevron_fg = ink(c::MUTED_FOREGROUND, cx);
        let label_fg = ink(c::FOREGROUND, cx);
        let look_idle = skin::secondary(cx);
        let look_open = skin::secondary(cx).border(1., ink(c::RING, cx));
        let selected_for_menu = self.selected_group.clone();
        let group_picker: AnyElement = if disabled {
            click_row("health-group-picker", space::_6)
                .debug_selector(|| "health-group-picker".into())
                .h_n(cell_ui::tokens::role::control::SMALL)
                .max_w_full()
                .px_n(space::_12)
                .type_style(style::LABEL)
                .text_color(label_fg)
                .opacity(0.45)
                .cursor_not_allowed()
                .aria_label(group_label.clone())
                .child(
                    cell_bridge::fade_text(group_label.clone(), style::LABEL, false, label_fg, cx)
                        .debug_selector(|| "health-group-picker-label".into()),
                )
                .child(
                    div()
                        .debug_selector(|| "health-group-picker-icon".into())
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .child(Icon::ChevronDown.el(I::XS, chevron_fg)),
                )
                .squircle_look(radius::CONTROL, look_idle)
                .into_any_element()
        } else {
            let picker_label_el =
                cell_bridge::fade_text(group_label.clone(), style::LABEL, false, label_fg, cx)
                    .debug_selector(|| "health-group-picker-label".into());
            cell_bridge::cell_dropdown(
                "health-group-picker-dropdown",
                Placement::new(Side::Below, Align::Start).gap(space::_6),
                window,
                cx,
                move |is_open, toggle| {
                    click_row("health-group-picker", space::_6)
                        .debug_selector(|| "health-group-picker".into())
                        .h_n(cell_ui::tokens::role::control::SMALL)
                        .max_w_full()
                        .px_n(space::_12)
                        .type_style(style::LABEL)
                        .text_color(label_fg)
                        .aria_label(group_label.clone())
                        .child(picker_label_el)
                        .child(
                            div()
                                .debug_selector(|| "health-group-picker-icon".into())
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .child(Icon::ChevronDown.el(I::XS, chevron_fg)),
                        )
                        .on_click(move |ev, window, cx| toggle(ev, window, cx))
                        .squircle_look(
                            radius::CONTROL,
                            if is_open { look_open } else { look_idle },
                        )
                        .into_any_element()
                },
                move |dismiss| {
                    let mut menu = Menu::new("health-group-picker-menu").width(220.);
                    for (ix, group) in groups.iter().enumerate() {
                        let is_selected = selected_for_menu.as_deref() == Some(group.as_str());
                        let group_val = group.clone();
                        let owner = owner.clone();
                        let dismiss = dismiss.clone();
                        menu = menu.child(
                            div()
                                .id(("health-group-item-wrap", ix))
                                .w_full()
                                .role(Role::MenuItem)
                                .aria_label(group.clone())
                                .child(
                                    MenuItem::new(("health-group-item", ix), group.clone())
                                        .active(is_selected)
                                        .trailing(is_selected.then_some(Icon::Check))
                                        .on_click(move |_, window, cx| {
                                            let _ = owner.update(cx, |panel, cx| {
                                                panel.selected_group = Some(group_val.clone());
                                                cx.notify();
                                            });
                                            dismiss(window, cx);
                                        }),
                                ),
                        );
                    }
                    menu
                },
            )
        };
        v_flex()
            .gap_n(space::_8)
            .child(note(tr(lang, "health.compare_scope_short"), cx))
            .child(
                h_flex()
                    .gap_n(space::_8)
                    .items_center()
                    .flex_wrap()
                    .child(group_picker)
                    .child(
                        div()
                            .debug_selector(|| "health-optimize".into())
                            .child(
                                Button::new("health-optimize")
                                    .variant(ButtonVariant::Primary)
                                    .size(ControlSize::Small)
                                    .label(tr(lang, "health.find_replacement"))
                                    .disabled(disabled || !group_valid)
                                    .on_click(move |_, _, cx| {
                                        if let Some(group) = &group
                                            && let Some(panel) = opt_weak.upgrade()
                                        {
                                            panel.update(cx, |this, cx| {
                                                this.send(
                                                    Command::Optimize {
                                                        group: group.clone(),
                                                    },
                                                    cx,
                                                );
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "health-run".into())
                            .child(
                                Button::new("health-run")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .label(tr(lang, "health.check_again"))
                                    .disabled(disabled)
                                    .on_click(move |_, _, cx| {
                                        if let Some(panel) = run_weak.upgrade() {
                                            panel.update(cx, |this, cx| this.request_check(cx));
                                        }
                                    }),
                            ),
                    ),
            )
    }

    pub(super) fn alerts_section(
        &self,
        alerts: &[LocalCheckItem],
        cx: &mut Context<Self>,
    ) -> cell_ui::Surface<Div> {
        let lang = self.lang;
        let has_warning = alerts.iter().any(|item| item.severity == Severity::Warning);
        let count = alerts.len().to_string();
        let mut card = card_shell(cx)
            .debug_selector(|| "health-alerts-card".into())
            .child(
                h_flex()
                    .px_n(space::_14)
                    .py_n(space::_10)
                    .items_center()
                    .justify_between()
                    .gap_n(space::_8)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_n(space::_8)
                            .child(
                                div()
                                    .type_style(style::LABEL)
                                    .fg(cx)
                                    .child(tr(
                                        lang,
                                        if has_warning {
                                            "health.state_fault"
                                        } else {
                                            "health.state_attention"
                                        },
                                    )),
                            )
                            .child(Badge::new(count).variant(if has_warning {
                                BadgeVariant::Danger
                            } else {
                                BadgeVariant::Outline
                            })),
                    ),
            );
        for (index, item) in alerts.iter().enumerate() {
            card = card.child(cell_bridge::cell_list_divider(cx));
            card = card.child(self.local_alert_row(index, item, true, cx));
        }
        card
    }

    pub(super) fn details_card(
        &self,
        report: &Report,
        passed: &[LocalCheckItem],
        cx: &mut Context<Self>,
    ) -> cell_ui::Surface<Div> {
        let lang = self.lang;
        let mut card = card_shell(cx).debug_selector(|| "health-details-card".into());
        let has_passed = !passed.is_empty();
        let hover_bg = ink(c::ACCENT, cx);
        let press_bg = ink(c::ACCENT_PRESSED, cx);
        let glyph_fg = ink(c::GLYPH, cx);
        let fg_ink = ink(c::FOREGROUND, cx);
        let muted_fg = ink(c::MUTED_FOREGROUND, cx);

        if has_passed {
            let count = passed.len().to_string();
            let summary_label = i18n::fmt(
                lang,
                "health.local_passed_count",
                &[("count", count.as_str())],
            );
            let open = self.local_passed_open;
            card = card.child(
                click_row("health-local-passed", space::_8)
                    .debug_selector(|| "health-local-passed".into())
                    .w_full()
                    .h_n(38.)
                    .px_n(space::_14)
                    .justify_between()
                    .rounded_t(px(CARD_SHELL_INNER_RADIUS_PX))
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(press_bg))
                    .aria_label(summary_label.clone())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.local_passed_open = !this.local_passed_open;
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .debug_selector(|| "health-local-passed-label".into())
                            .items_center()
                            .gap_n(space::_8)
                            .min_w_0()
                            .child(
                                div()
                                    .size(px(6.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg_tone(c::SUCCESS, cx),
                            )
                            .child(cell_bridge::fade_text(
                                summary_label,
                                style::LABEL,
                                false,
                                fg_ink,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "health-local-passed-icon".into())
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                (if open {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                })
                                .el(I::XS, glyph_fg),
                            ),
                    ),
            );
            if open {
                let mut list = v_flex().py_n(space::_4).bg_muted(cx);
                for (idx, item) in passed.iter().enumerate() {
                    if idx > 0 {
                        list = list.child(cell_bridge::cell_list_divider(cx));
                    }
                    list = list.child(self.local_passed_row(item, cx).px_n(space::_14));
                }
                card = card.child(cell_bridge::cell_list_divider(cx)).child(list);
            }
        }

        let total = (report.findings.len() + report.measurements.len()).to_string();
        let evidence_label = i18n::fmt(lang, "health.evidence_count", &[("count", total.as_str())]);
        let details_open = self.details;
        let mut evidence_row = v_flex().w_full().min_w_0();
        if has_passed {
            evidence_row = evidence_row.child(cell_bridge::cell_list_divider(cx));
        }
        evidence_row = evidence_row.child(
            click_row("health-details", space::_8)
                .debug_selector(|| "health-details".into())
                .w_full()
                .h_n(38.)
                .px_n(space::_14)
                .justify_between()
                .when(!has_passed, |b| b.rounded_t(px(CARD_SHELL_INNER_RADIUS_PX)))
                .when(!details_open, |b| {
                    b.rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                })
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(press_bg))
                .aria_label(evidence_label.clone())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.details = !this.details;
                    cx.notify();
                }))
                .child(
                    cell_bridge::fade_text(evidence_label, style::LABEL, false, muted_fg, cx)
                        .debug_selector(|| "health-details-label".into()),
                )
                .child(
                    div()
                        .debug_selector(|| "health-details-icon".into())
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            (if details_open {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            })
                            .el(I::XS, glyph_fg),
                        ),
                ),
        );
        if details_open {
            evidence_row = evidence_row
                .child(cell_bridge::cell_list_divider(cx))
                .child(
                    div()
                        .px_n(space::_14)
                        .py_n(space::_10)
                        .rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                        .bg_muted(cx)
                        .child(self.evidence(report, cx)),
                );
        }
        card.child(evidence_row)
    }

    fn history_local_checks(&self, report: &Report, nested: bool, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let (alerts, passed) = partition_local_checks(report);
        let mut section = v_flex().w_full().min_w_0().gap_n(space::_8);
        if alerts.is_empty() && passed.is_empty() {
            return section.child(
                note(tr(lang, "health.waiting"), cx).when(nested, |el| el.px_n(space::_14)),
            );
        }
        if !alerts.is_empty() {
            let mut inner = v_flex().w_full().min_w_0();
            for (index, item) in alerts.iter().enumerate() {
                if index > 0 {
                    inner = inner.child(cell_bridge::cell_list_divider(cx));
                }
                inner = inner.child(self.local_alert_row(index, item, false, cx));
            }
            let list = if nested {
                inner.into_any_element()
            } else {
                card_shell(cx).child(inner).into_any_element()
            };
            section = section.child(list);
        }
        if !passed.is_empty() {
            let count = passed.len().to_string();
            let summary_label = i18n::fmt(
                lang,
                "health.local_passed_count",
                &[("count", count.as_str())],
            );
            section = section.child(
                h_flex()
                    .when(nested, |el| el.px_n(space::_14))
                    .items_center()
                    .gap_n(space::_8)
                    .child(
                        div()
                            .size(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg_tone(c::SUCCESS, cx),
                    )
                    .child(note(summary_label, cx)),
            );
        }
        section
    }

    fn local_alert_row(
        &self,
        index: usize,
        item: &LocalCheckItem,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let fg_ink = ink(c::FOREGROUND, cx);
        let status_text = if item.detail.is_empty() {
            tr(lang, item.status_key).to_owned()
        } else if item.code == "logs" {
            i18n::fmt(lang, item.status_key, &[("count", item.detail.as_str())])
        } else if item.code == "config_audit" {
            let formatted = format_config_audit_detail(lang, &item.detail);
            if formatted.is_empty() {
                tr(lang, item.status_key).to_owned()
            } else {
                formatted
            }
        } else {
            format!("{} ({})", tr(lang, item.status_key), item.detail)
        };
        let mut row = h_flex()
            .debug_selector(move || format!("health-local-alert-{index}"))
            .px_n(space::_14)
            .py_n(space::_10)
            .gap_n(space::_8)
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_n(space::_8)
                    .items_start()
                    .child(
                        div()
                            .mt_n(space::_4)
                            .size(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(severity_color(item.severity, cx)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_n(space::_2)
                            .child(
                                cell_bridge::fade_text(
                                    tr(lang, item.label_key),
                                    style::LABEL,
                                    false,
                                    fg_ink,
                                    cx,
                                )
                                .w_full(),
                            )
                            .child(note(status_text, cx)),
                    ),
            );
        if interactive && let Some(action) = item.action {
            let action_label = tr(lang, action.label_key());
            let glyph_fg = ink(c::GLYPH, cx);
            let muted_fg = ink(c::MUTED_FOREGROUND, cx);
            row = row.child(
                click_row(("health-local-fix", index), space::_4)
                    .debug_selector(move || format!("health-local-fix-{index}"))
                    .flex_shrink_0()
                    .h_n(24.)
                    .px_n(space::_8)
                    .type_style(style::LABEL)
                    .muted_fg(cx)
                    .aria_label(action_label)
                    .child(
                        cell_bridge::fade_text(action_label, style::LABEL, false, muted_fg, cx)
                            .debug_selector(move || format!("health-local-fix-label-{index}")),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("health-local-fix-icon-{index}"))
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .child(Icon::ChevronRight.el(I::XS, glyph_fg)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(action.page(), window, cx);
                    }))
                    .capsule_look(
                        Look::new()
                            .hover(ink(c::ACCENT, cx))
                            .press(ink(c::ACCENT_PRESSED, cx)),
                    ),
            );
        }
        row
    }

    fn local_passed_row(&self, item: &LocalCheckItem, cx: &App) -> Div {
        let lang = self.lang;
        let fg_ink = ink(c::FOREGROUND, cx);
        h_flex()
            .gap_n(space::_8)
            .items_center()
            .justify_between()
            .py_n(7.)
            .child(
                cell_bridge::fade_text(tr(lang, item.label_key), style::LABEL, false, fg_ink, cx)
                    .flex_1(),
            )
            .child(note(tr(lang, item.status_key), cx))
    }

    fn evidence(&self, report: &Report, cx: &App) -> Div {
        let muted_fg = ink(c::MUTED_FOREGROUND, cx);
        let mut body = v_flex().gap_1p5();
        for f in &report.findings {
            let label = match f.code.as_str() {
                "profile" => "optimization.profile",
                "core" => "optimization.core",
                "system_proxy" => "optimization.system_proxy",
                "tun" => "optimization.tun",
                "helper" => "optimization.helper",
                "dns" => "optimization.dns",
                "config_audit" => "optimization.config_audit",
                "logs" => "optimization.logs",
                "connections" => "optimization.connections",
                "routes" => "optimization.routes",
                "probes_disabled" => "health.untested",
                "direct_mode" => "health.direct",
                "check_failed" => "health.incomplete",
                "stale" => "health.stale",
                _ => "health.evidence",
            };
            let status = match f.severity {
                Severity::Pass => "optimization.pass",
                Severity::Notice => "optimization.notice",
                Severity::Warning => "optimization.warning",
                Severity::Unknown => "health.untested",
            };
            let value = if f.detail.is_empty() {
                tr(self.lang, status).to_owned()
            } else {
                format!("{} · {}", tr(self.lang, status), f.detail)
            };
            body = body.child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .items_start()
                    .child(cell_bridge::fade_text(
                        tr(self.lang, label),
                        style::LABEL.in_line(18.),
                        false,
                        muted_fg,
                        cx,
                    ))
                    .child(
                        div()
                            .type_style(style::LABEL)
                            .text_right()
                            .text_color(severity_color(f.severity, cx))
                            .whitespace_normal()
                            .child(value),
                    ),
            );
        }
        body = body.child(
            div()
                .pt_1()
                .child(note(tr(self.lang, "health.evidence_scope"), cx)),
        );
        for (idx, url) in crate::optimization::PROBES.iter().enumerate() {
            body = body.child(
                cell_bridge::fade_text_tail(
                    *url,
                    style::LABEL.in_line(18.),
                    true,
                    muted_fg,
                    cx,
                )
                .id(("health-probe-url", idx))
                .w_full()
                .tooltip(tip(*url)),
            );
        }
        for (idx, m) in report.measurements.iter().enumerate() {
            let target = if m.target == 0 {
                "Google"
            } else {
                "Cloudflare"
            };
            let delay = m
                .delay_ms
                .filter(|d| *d > 0)
                .map(|d| format!("{d} ms"))
                .unwrap_or_else(|| tr(self.lang, "health.unreachable").into());
            body = body.child(
                h_flex()
                    .gap_n(space::_8)
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .child(
                        cell_bridge::fade_text(
                            m.node.clone(),
                            style::LABEL.in_line(18.),
                            true,
                            muted_fg,
                            cx,
                        )
                        .id(("health-evidence-node", idx))
                        .flex_1()
                        .tooltip(tip(m.node.clone())),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .type_style(style::LABEL.tabular().in_line(18.))
                            .mono()
                            .muted_fg(cx)
                            .child(format!("{target} · {delay}")),
                    ),
            );
        }
        body
    }

    pub(super) fn history(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .px_n(space::_16)
            .pt_n(space::_16)
            .pb_n(space::_4)
            .gap_n(space::_12);
        body = body.child(
            note(tr(lang, "health.retention"), cx)
                .debug_selector(|| "health-retention".into()),
        );
        if self.snapshot.history.is_empty() {
            body = body.child(
                card_shell(cx)
                    .px_n(space::_14)
                    .py_n(space::_16)
                    .child(note(tr(lang, "health.no_history"), cx)),
            );
        } else {
            let total = self.snapshot.history.len();
            let hover_bg = ink(c::ACCENT, cx);
            let press_bg = ink(c::ACCENT_PRESSED, cx);
            let glyph_fg = ink(c::GLYPH, cx);
            let fg_ink = ink(c::FOREGROUND, cx);
            let muted_fg = ink(c::MUTED_FOREGROUND, cx);
            let mut list = card_shell(cx);
            for (index, r) in self.snapshot.history.iter().enumerate() {
                if index > 0 {
                    list = list.child(cell_bridge::cell_list_divider(cx));
                }
                let verdict = summarize(&Snapshot {
                    report: Some(r.clone()),
                    ..Default::default()
                });
                let id = r.id;
                let open = self.selected_history == Some(id);
                let dot = state_color(verdict.state, cx);
                let time = time_label(r.captured_at);
                let title = tr(lang, verdict.title);
                let summary = history_detail_summary(lang, r);
                list = list.child(
                    v_flex()
                        .w_full()
                        .child(
                            click_row(("health-history-row", index), space::_8)
                                .w_full()
                                .h_n(54.)
                                .px_n(space::_14)
                                .justify_between()
                                .when(index == 0, |b| b.rounded_t(px(CARD_SHELL_INNER_RADIUS_PX)))
                                .when(index + 1 == total && !open, |b| {
                                    b.rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                                })
                                .hover(move |s| s.bg(hover_bg))
                                .active(move |s| s.bg(press_bg))
                                .aria_label(format!("{time} {title}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_history = if open { None } else { Some(id) };
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start()
                                        .gap_n(space::_8)
                                        .child(
                                            div()
                                                .mt_n(space::_4)
                                                .size(px(6.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(dot),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_n(space::_2)
                                                .child(
                                                    cell_bridge::fade_text(
                                                        title,
                                                        style::LABEL,
                                                        false,
                                                        fg_ink,
                                                        cx,
                                                    )
                                                    .w_full(),
                                                )
                                                .child(
                                                    cell_bridge::fade_text(
                                                        summary,
                                                        style::LABEL,
                                                        false,
                                                        muted_fg,
                                                        cx,
                                                    )
                                                    .w_full(),
                                                ),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_n(space::_6)
                                        .child(
                                            div()
                                                .type_style(style::LABEL.tabular())
                                                .muted_fg(cx)
                                                .child(time),
                                        )
                                        .child(
                                            (if open {
                                                Icon::ChevronDown
                                            } else {
                                                Icon::ChevronRight
                                            })
                                            .el(I::XS, glyph_fg),
                                        ),
                                ),
                        )
                        .when(open, |row| {
                            let mut detail = v_flex()
                                .gap_n(space::_8)
                                .py_n(space::_12)
                                .when(index + 1 == total, |d| {
                                    d.rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                                })
                                .bg_muted(cx)
                                .child(
                                    div()
                                        .px_n(space::_14)
                                        .child(note(tr(lang, "health.historical"), cx)),
                                )
                                .child(self.history_local_checks(r, true, cx));
                            if !r.measurements.is_empty() {
                                detail = detail
                                    .child(cell_bridge::cell_list_divider(cx))
                                    .child(self.node_results(r, cx));
                            }
                            row.child(cell_bridge::cell_list_divider(cx)).child(detail)
                        }),
                );
            }
            body = body.child(list);
        }
        body
    }
}
