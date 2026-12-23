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
    let measured = nodes(report);
    let mut ok = 0usize;
    let mut fail = 0usize;
    let mut min_ms: Option<u32> = None;
    let mut max_ms: Option<u32> = None;
    for (_, samples) in measured {
        for sample in samples.into_iter().flatten() {
            if let Some(ms) = sample.delay_ms.filter(|ms| *ms > 0) {
                ok += 1;
                min_ms = Some(min_ms.map_or(ms, |prev| prev.min(ms)));
                max_ms = Some(max_ms.map_or(ms, |prev| prev.max(ms)));
            } else {
                fail += 1;
            }
        }
    }
    if ok > 0 && fail == 0 {
        let ok_s = ok.to_string();
        let min_s = min_ms.unwrap_or(0).to_string();
        let max_s = max_ms.unwrap_or(0).to_string();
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
    if fail > 0 {
        let ok_s = ok.to_string();
        let fail_s = fail.to_string();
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
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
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
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().foreground)
                            .truncate()
                            .child(plan.group.clone()),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .py(px(4.))
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border.opacity(0.6))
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
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dismissed_plan = Some(dismiss_id.clone());
                                this.optimize = false;
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn inline_compare_bar(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        if report.groups.is_empty() {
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
                                .label(tr(lang, "health.open_proxies"))
                                .small()
                                .primary()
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
                            .label(
                                self.selected_group
                                    .clone()
                                    .unwrap_or_else(|| tr(lang, "health.choose_group").into()),
                            )
                            .icon(IconName::ChevronDown)
                            .small()
                            .outline()
                            .disabled(self.disabled())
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

    pub(super) fn local_checks_section(
        &self,
        report: &Report,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.lang;
        let (alerts, passed) = partition_local_checks(report);
        let mut section = v_flex().w_full().min_w_0();

        if alerts.is_empty() && passed.is_empty() {
            return section
                .px_4()
                .py_3()
                .child(note(tr(lang, "health.waiting"), cx));
        }

        for (index, item) in alerts.iter().enumerate() {
            section = section.child(self.local_alert_row(index, item, interactive, cx));
        }

        if !passed.is_empty() {
            let count = passed.len().to_string();
            let summary_label = i18n::fmt(
                lang,
                "health.local_passed_count",
                &[("count", count.as_str())],
            );
            if interactive {
                let open = self.local_passed_open;
                section = section.child(
                    Button::new("health-local-passed")
                        .debug_selector(|| "health-local-passed".into())
                        .ghost()
                        .w_full()
                        .h(px(36.))
                        .px_4()
                        .rounded(px(0.))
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
                                                .child(summary_label),
                                        ),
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
                );
                if open {
                    let mut list = v_flex()
                        .px_4()
                        .pb_2()
                        .border_t_1()
                        .border_color(cx.theme().border.opacity(0.5));
                    for item in &passed {
                        list = list.child(self.local_passed_row(item, cx));
                    }
                    section = section.child(list);
                }
            } else {
                section = section.child(
                    h_flex()
                        .px_4()
                        .py_2()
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
        let status_text = if item.detail.is_empty() {
            tr(lang, item.status_key).to_owned()
        } else if item.code == "logs" {
            i18n::fmt(lang, item.status_key, &[("count", item.detail.as_str())])
        } else {
            format!("{} ({})", tr(lang, item.status_key), item.detail)
        };
        let mut row = h_flex()
            .debug_selector(move || format!("health-local-alert-{index}"))
            .px_4()
            .py(px(10.))
            .gap_2()
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(cx.theme().border.opacity(0.7))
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
            row = row.child(
                Button::new(("health-local-fix", index))
                    .label(tr(lang, action.label_key()))
                    .icon(IconName::ChevronRight)
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(action.page(), window, cx);
                    })),
            );
        }
        row
    }

    fn local_passed_row(&self, item: &LocalCheckItem, cx: &App) -> Div {
        let lang = self.lang;
        h_flex()
            .gap_2()
            .items_center()
            .justify_between()
            .py(px(6.))
            .border_b_1()
            .border_color(cx.theme().border.opacity(0.4))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(tr(lang, item.label_key)),
            )
            .child(note(tr(lang, item.status_key), cx))
    }

    pub(super) fn evidence(&self, report: &Report, cx: &App) -> Div {
        let mut body = v_flex()
            .gap_1p5()
            .pl_3()
            .border_l_2()
            .border_color(cx.theme().border);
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
            .child(
                h_flex()
                    .px_4()
                    .py_3()
                    .gap_3()
                    .items_start()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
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
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.send(
                                            Command::SetActiveProbes { enabled: *checked },
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .px_4()
                    .py_3()
                    .gap_3()
                    .items_start()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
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
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.send(Command::Configure { observe: *checked }, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .px_4()
                    .py_3()
                    .child(note(tr(lang, "health.retention"), cx)),
            )
    }

    pub(super) fn history(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let mut body = v_flex().w_full().min_w_0();
        if self.snapshot.history.is_empty() {
            body = body.child(
                div()
                    .px_4()
                    .py_4()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(note(tr(lang, "health.no_history"), cx)),
            );
        }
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
            body = body.child(
                v_flex()
                    .w_full()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new(("health-history-row", index))
                            .ghost()
                            .w_full()
                            .h(px(52.))
                            .px_4()
                            .rounded(px(0.))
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
                                                            .text_color(cx.theme().muted_foreground)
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
                            .bg(cx.theme().group_box)
                            .border_t_1()
                            .border_color(cx.theme().border.opacity(0.6))
                            .child(
                                div()
                                    .px_4()
                                    .pt_2()
                                    .child(note(tr(lang, "health.historical"), cx)),
                            )
                            .child(self.local_checks_section(r, false, cx));
                        if !r.measurements.is_empty() {
                            detail = detail.child(
                                div()
                                    .px_4()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(cx.theme().border.opacity(0.5))
                                    .child(self.node_results(r, cx)),
                            );
                        }
                        row.child(detail)
                    }),
            );
        }
        let mut footer = v_flex()
            .gap_2()
            .px_4()
            .py_3()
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
