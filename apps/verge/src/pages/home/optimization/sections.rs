use super::*;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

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

impl Panel {
    pub(super) fn plan_card(&self, report: &Report, plan: &Plan, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let id = plan.id.clone();
        let dismiss_id = plan.id.clone();
        let expired = plan.expires_at <= crate::optimization::now();
        let prev_summary = format_probe_summary(lang, node_samples(report, &plan.previous));
        let next_summary = format_probe_summary(lang, node_samples(report, &plan.proposed));

        v_flex()
            .debug_selector(|| "health-plan-card".into())
            .gap(px(10.))
            .p_3()
            .rounded(px(10.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border.opacity(0.9))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "health.change_proposal")),
                    )
                    .child(
                        div()
                            .px(px(7.))
                            .py(px(1.5))
                            .rounded(px(5.))
                            .bg(cx.theme().muted)
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(cx.theme().foreground)
                            .truncate()
                            .child(plan.group.clone()),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .px_3()
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(appearance::well_background(cx))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(plan.previous.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().danger)
                                    .child(prev_summary),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .child(
                                Icon::new(IconName::ArrowRight)
                                    .size(px(12.))
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(plan.proposed.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_medium()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().success)
                                    .child(next_summary),
                            ),
                    ),
            )
            .child(if expired {
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(cx.theme().danger)
                    .whitespace_normal()
                    .child(tr(lang, "optimization.expired"))
            } else {
                note(tr(lang, "health.switch_consent_short"), cx)
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("health-apply")
                            .debug_selector(|| "health-apply".into())
                            .label(tr(lang, "optimization.confirm"))
                            .small()
                            .primary()
                            .disabled(self.disabled() || !self.snapshot.active_probes || expired)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(Command::Apply { id: id.clone() }, cx)
                            })),
                    )
                    .child(
                        Button::new("health-discard-plan")
                            .debug_selector(|| "health-discard-plan".into())
                            .label(tr(lang, "health.discard_plan"))
                            .small()
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.dismissed_plan = Some(dismiss_id.clone());
                                this.optimize = false;
                                this.focus_overlay(window, cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn inline_compare_bar(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        if report.groups.is_empty() {
            let action_text = tr(lang, "health.open_proxies");
            return v_flex()
                .gap_2()
                .child(note(tr(lang, "health.no_manual_groups"), cx))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new("health-primary")
                                .debug_selector(|| "health-primary".into())
                                .small()
                                .primary()
                                .accessibility_label(action_text)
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
                                        .child(Icon::new(IconName::ChevronRight).size(px(12.))),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.navigate(Page::Proxies, window, cx)
                                })),
                        )
                        .child(
                            Button::new("health-run")
                                .label(tr(lang, "health.check_again"))
                                .small()
                                .ghost()
                                .disabled(self.disabled())
                                .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                        ),
                );
        }
        if !self.snapshot.active_probes {
            return v_flex()
                .gap_2()
                .child(note(tr(lang, "health.compare_needs_probe"), cx))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new("health-primary")
                                .debug_selector(|| "health-primary".into())
                                .label(tr(lang, "health.enable_and_probe"))
                                .small()
                                .primary()
                                .disabled(self.disabled())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.send(Command::AllowProbesAndCheck, cx);
                                })),
                        )
                        .child(
                            Button::new("health-run")
                                .label(tr(lang, "health.check_again"))
                                .small()
                                .ghost()
                                .disabled(self.disabled())
                                .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                        ),
                );
        }
        let groups = report.groups.clone();
        let owner = cx.entity().downgrade();
        let group = self.selected_group.clone();
        let group_valid = group.as_ref().is_some_and(|g| report.groups.contains(g));
        let group_label: String = self
            .selected_group
            .clone()
            .unwrap_or_else(|| tr(lang, "health.choose_group").into());
        v_flex()
            .gap_2()
            .child(note(tr(lang, "health.compare_scope_short"), cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("health-group-picker")
                            .debug_selector(|| "health-group-picker".into())
                            .small()
                            .outline()
                            .disabled(self.disabled())
                            .accessibility_label(group_label.clone())
                            .child(
                                div()
                                    .debug_selector(|| "health-group-picker-label".into())
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .child(group_label),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "health-group-picker-icon".into())
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(12.))
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                            .dropdown_menu(move |mut menu, _, _| {
                                for group in &groups {
                                    let group = group.clone();
                                    let owner = owner.clone();
                                    menu = menu.item(PopupMenuItem::new(group.clone()).on_click(
                                        move |_, _, cx| {
                                            let _ = owner.update(cx, |panel, cx| {
                                                panel.selected_group = Some(group.clone());
                                                cx.notify();
                                            });
                                        },
                                    ));
                                }
                                menu
                            }),
                    )
                    .child(
                        Button::new("health-optimize")
                            .debug_selector(|| "health-optimize".into())
                            .label(tr(lang, "health.find_replacement"))
                            .small()
                            .primary()
                            .disabled(self.disabled() || !group_valid)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(group) = &group {
                                    this.send(
                                        Command::Optimize {
                                            group: group.clone(),
                                        },
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new("health-run")
                            .label(tr(lang, "health.check_again"))
                            .small()
                            .ghost()
                            .disabled(self.disabled())
                            .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                    ),
            )
    }

    pub(super) fn alerts_section(&self, alerts: &[LocalCheckItem], cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let dark = cx.theme().is_dark();
        let has_warning = alerts.iter().any(|item| item.severity == Severity::Warning);
        let accent = if has_warning {
            cx.theme().danger
        } else {
            cx.theme().warning
        };
        let count = alerts.len().to_string();
        let mut card = card_shell(cx)
            .debug_selector(|| "health-alerts-card".into())
            .child(
                h_flex()
                    .px(px(14.))
                    .py(px(10.))
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .rounded_t(px(CARD_SHELL_INNER_RADIUS_PX))
                    .bg(cx.theme().table_head)
                    .border_b_1()
                    .border_color(cx.theme().border.opacity(0.7))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(tr(
                                        lang,
                                        if has_warning {
                                            "health.state_fault"
                                        } else {
                                            "health.state_attention"
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(accent.opacity(if dark { 0.18 } else { 0.11 }))
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .font_semibold()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(accent)
                                    .child(count),
                            ),
                    ),
            );
        let total = alerts.len();
        for (index, item) in alerts.iter().enumerate() {
            card = card.child(self.local_alert_row(index, item, true, index + 1 < total, cx));
        }
        card
    }

    pub(super) fn details_card(
        &self,
        report: &Report,
        passed: &[LocalCheckItem],
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let mut card = card_shell(cx).debug_selector(|| "health-details-card".into());
        let has_passed = !passed.is_empty();

        if has_passed {
            let count = passed.len().to_string();
            let summary_label = i18n::fmt(
                lang,
                "health.local_passed_count",
                &[("count", count.as_str())],
            );
            let open = self.local_passed_open;
            card = card.child(
                Button::new("health-local-passed")
                    .debug_selector(|| "health-local-passed".into())
                    .ghost()
                    .w_full()
                    .h(px(38.))
                    .px(px(14.))
                    .rounded(px(0.))
                    .rounded_t(px(CARD_SHELL_INNER_RADIUS_PX))
                    .accessibility_label(summary_label.clone())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.local_passed_open = !this.local_passed_open;
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .debug_selector(|| "health-local-passed-label".into())
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .size(px(6.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(cx.theme().success),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(summary_label),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "health-local-passed-icon".into())
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .child(
                                        Icon::new(if open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .size(px(12.))
                                        .text_color(cx.theme().muted_foreground),
                                    ),
                            ),
                    ),
            );
            if open {
                let total_passed = passed.len();
                let mut list = v_flex()
                    .px(px(14.))
                    .py(px(4.))
                    .bg(appearance::well_background(cx))
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.5));
                for (idx, item) in passed.iter().enumerate() {
                    list = list.child(self.local_passed_row(item, idx + 1 < total_passed, cx));
                }
                card = card.child(list);
            }
        }

        let total = (report.findings.len() + report.measurements.len()).to_string();
        let evidence_label = i18n::fmt(lang, "health.evidence_count", &[("count", total.as_str())]);
        let details_open = self.details;
        let mut evidence_row = v_flex().w_full().min_w_0().when(has_passed, |wrap| {
            wrap.border_t_1()
                .border_color(cx.theme().border.opacity(0.6))
        });
        evidence_row = evidence_row.child(
            Button::new("health-details")
                .debug_selector(|| "health-details".into())
                .ghost()
                .w_full()
                .h(px(38.))
                .px(px(14.))
                .rounded(px(0.))
                .when(!has_passed, |b| b.rounded_t(px(CARD_SHELL_INNER_RADIUS_PX)))
                .when(!details_open, |b| {
                    b.rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                })
                .accessibility_label(evidence_label.clone())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.details = !this.details;
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .debug_selector(|| "health-details-label".into())
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(evidence_label),
                        )
                        .child(
                            div()
                                .debug_selector(|| "health-details-icon".into())
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .child(
                                    Icon::new(if details_open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .size(px(12.))
                                    .text_color(cx.theme().muted_foreground),
                                ),
                        ),
                ),
        );
        if details_open {
            evidence_row = evidence_row.child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                    .bg(appearance::well_background(cx))
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.5))
                    .child(self.evidence(report, cx)),
            );
        }
        card.child(evidence_row)
    }

    fn history_local_checks(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let (alerts, passed) = partition_local_checks(report);
        let mut section = v_flex().w_full().min_w_0().gap_2();
        if alerts.is_empty() && passed.is_empty() {
            return section.child(note(tr(lang, "health.waiting"), cx));
        }
        if !alerts.is_empty() {
            let total = alerts.len();
            let mut card = card_shell(cx);
            for (index, item) in alerts.iter().enumerate() {
                card = card.child(self.local_alert_row(index, item, false, index + 1 < total, cx));
            }
            section = section.child(card);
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
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(cx.theme().success),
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
        has_divider: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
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
            .px(px(14.))
            .py(px(10.))
            .gap_2()
            .items_center()
            .justify_between()
            .when(has_divider, |r| {
                r.border_b_1().border_color(cx.theme().border.opacity(0.5))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .mt(px(5.))
                            .size(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(severity_color(item.severity, cx)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(tr(lang, item.label_key)),
                            )
                            .child(note(status_text, cx)),
                    ),
            );
        if interactive && let Some(action) = item.action {
            let action_label = tr(lang, action.label_key());
            row = row.child(
                Button::new(("health-local-fix", index))
                    .debug_selector(move || format!("health-local-fix-{index}"))
                    .xsmall()
                    .ghost()
                    .flex_shrink_0()
                    .accessibility_label(action_label)
                    .child(
                        div()
                            .debug_selector(move || format!("health-local-fix-label-{index}"))
                            .min_w_0()
                            .whitespace_nowrap()
                            .child(action_label),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("health-local-fix-icon-{index}"))
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                Icon::new(IconName::ChevronRight)
                                    .size(px(12.))
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(action.page(), window, cx);
                    })),
            );
        }
        row
    }

    fn local_passed_row(&self, item: &LocalCheckItem, has_divider: bool, cx: &App) -> Div {
        let lang = self.lang;
        h_flex()
            .gap_2()
            .items_center()
            .justify_between()
            .py(px(7.))
            .when(has_divider, |r| {
                r.border_b_1().border_color(cx.theme().border.opacity(0.4))
            })
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(tr(lang, item.label_key)),
            )
            .child(note(tr(lang, item.status_key), cx))
    }

    fn evidence(&self, report: &Report, cx: &App) -> Div {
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
                    .child(note(tr(self.lang, label), cx))
                    .child(
                        div()
                            .text_xs()
                            .text_right()
                            .text_color(severity_color(f.severity, cx))
                            .whitespace_normal()
                            .child(value),
                    ),
            );
        }
        body = body
            .child(
                div()
                    .pt_1()
                    .child(note(tr(self.lang, "health.evidence_scope"), cx)),
            )
            .child(
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_normal()
                    .child(crate::optimization::PROBES.join("\n")),
            );
        for m in &report.measurements {
            body = body.child(
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .font_features(appearance::tabular_nums())
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_normal()
                    .child(format!(
                        "{} · {} · {}",
                        m.node,
                        if m.target == 0 {
                            "Google"
                        } else {
                            "Cloudflare"
                        },
                        m.delay_ms
                            .filter(|d| *d > 0)
                            .map(|d| format!("{d} ms"))
                            .unwrap_or_else(|| tr(self.lang, "health.unreachable").into())
                    )),
            );
        }
        body
    }

    pub(super) fn settings(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let active = self.snapshot.active_probes;
        let observe = self.snapshot.observe;

        v_flex()
            .w_full()
            .min_w_0()
            .px_4()
            .pt_4()
            .pb(px(3.))
            .gap_3()
            .child(
                card_shell(cx)
                    .child(
                        h_flex()
                            .px(px(14.))
                            .py_3()
                            .gap_3()
                            .items_start()
                            .justify_between()
                            .border_b_1()
                            .border_color(cx.theme().border.opacity(0.6))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .text_color(cx.theme().foreground)
                                            .child(tr(lang, "health.active_probes")),
                                    )
                                    .child(note(tr(lang, "health.probe_setting_detail"), cx)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "health-probe-setting".into())
                                    .flex_shrink_0()
                                    .pt(px(2.))
                                    .child(
                                        Switch::new("health-probe-setting")
                                            .accessibility_label(tr(lang, "health.active_probes"))
                                            .checked(active)
                                            .disabled(self.disabled())
                                            .on_click(cx.listener(
                                                |this, checked: &bool, _, cx| {
                                                    this.send(
                                                        Command::SetActiveProbes {
                                                            enabled: *checked,
                                                        },
                                                        cx,
                                                    );
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .px(px(14.))
                            .py_3()
                            .gap_3()
                            .items_start()
                            .justify_between()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .text_color(cx.theme().foreground)
                                            .child(tr(lang, "health.observation")),
                                    )
                                    .child(note(tr(lang, "health.observation_detail"), cx)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "health-observe".into())
                                    .flex_shrink_0()
                                    .pt(px(2.))
                                    .child(
                                        Switch::new("health-observe")
                                            .accessibility_label(tr(lang, "health.observation"))
                                            .checked(observe)
                                            .disabled(self.disabled())
                                            .on_click(cx.listener(
                                                |this, checked: &bool, _, cx| {
                                                    this.send(
                                                        Command::Configure { observe: *checked },
                                                        cx,
                                                    );
                                                },
                                            )),
                                    ),
                            ),
                    ),
            )
            .child(div().px_1().child(note(tr(lang, "health.retention"), cx)))
    }

    pub(super) fn history(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let mut body = v_flex().w_full().min_w_0().px_4().pt_4().pb(px(3.)).gap_3();
        if self.snapshot.history.is_empty() {
            body = body.child(
                card_shell(cx)
                    .px(px(14.))
                    .py_4()
                    .child(note(tr(lang, "health.no_history"), cx)),
            );
        } else {
            let total = self.snapshot.history.len();
            let mut list = card_shell(cx);
            for (index, r) in self.snapshot.history.iter().enumerate() {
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
                        .when(index + 1 < total, |row| {
                            row.border_b_1()
                                .border_color(cx.theme().border.opacity(0.6))
                        })
                        .child(
                            Button::new(("health-history-row", index))
                                .ghost()
                                .w_full()
                                .h(px(54.))
                                .px(px(14.))
                                .rounded(px(0.))
                                .when(index == 0, |b| b.rounded_t(px(CARD_SHELL_INNER_RADIUS_PX)))
                                .when(index + 1 == total && !open, |b| {
                                    b.rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                                })
                                .accessibility_label(format!("{time} {title}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_history = if open { None } else { Some(id) };
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_start()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .mt(px(5.))
                                                        .size(px(6.))
                                                        .flex_shrink_0()
                                                        .rounded_full()
                                                        .bg(dot),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(2.))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_medium()
                                                                .text_color(cx.theme().foreground)
                                                                .truncate()
                                                                .child(title),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .truncate()
                                                                .child(summary),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_features(appearance::tabular_nums())
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(time),
                                                )
                                                .child(
                                                    Icon::new(if open {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    })
                                                    .size(px(12.))
                                                    .text_color(cx.theme().muted_foreground),
                                                ),
                                        ),
                                ),
                        )
                        .when(open, |row| {
                            let mut detail = v_flex()
                                .gap_2()
                                .px(px(14.))
                                .py_3()
                                .when(index + 1 == total, |d| {
                                    d.rounded_b(px(CARD_SHELL_INNER_RADIUS_PX))
                                })
                                .bg(appearance::well_background(cx))
                                .border_t_1()
                                .border_color(cx.theme().border.opacity(0.6))
                                .child(note(tr(lang, "health.historical"), cx))
                                .child(self.history_local_checks(r, cx));
                            if !r.measurements.is_empty() {
                                detail =
                                    detail.child(card_shell(cx).child(self.node_results(r, cx)));
                            }
                            row.child(detail)
                        }),
                );
            }
            body = body.child(list);
        }
        let mut footer = v_flex()
            .gap_2()
            .px_1()
            .child(note(tr(lang, "health.retention"), cx));
        if self.snapshot.report.is_some() || !self.snapshot.history.is_empty() {
            footer = footer.child(
                h_flex().child(
                    Button::new("health-clear")
                        .debug_selector(|| "health-clear".into())
                        .label(tr(lang, "health.clear_history"))
                        .small()
                        .outline()
                        .disabled(self.disabled())
                        .on_click(
                            cx.listener(|this, _, _, cx| this.send(Command::ClearHistory, cx)),
                        ),
                ),
            );
        }
        body.child(footer)
    }
}
