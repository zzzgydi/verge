mod presentation;
mod sections;
#[cfg(test)]
mod tests;
use crate::{
    appearance,
    i18n::{self, Lang, tr},
    optimization::{Command, Phase, Plan, Report, Severity, Snapshot},
    ui::{Page, UiAction},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, Size as ComponentSize,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use presentation::{
    LocalCheckItem, Next, VisualState, node_samples, nodes, partition_local_checks, summarize,
};

#[derive(Clone, Copy, Default, PartialEq)]
enum SubView {
    #[default]
    Main,
    History,
    Settings,
}

pub struct Panel {
    snapshot: Snapshot,
    lang: Lang,
    disconnected: bool,
    pending: bool,
    pub view: Option<WeakEntity<MainView>>,
    pub optimize: bool,
    selected_group: Option<String>,
    subview: SubView,
    local_passed_open: bool,
    details: bool,
    dismissed_error: Option<String>,
    dismissed_plan: Option<String>,
    selected_history: Option<u64>,
    main_scroll: ScrollHandle,
    history_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            lang: Lang::En,
            disconnected: false,
            pending: false,
            view: None,
            optimize: false,
            selected_group: None,
            subview: SubView::Main,
            local_passed_open: false,
            details: false,
            dismissed_error: None,
            dismissed_plan: None,
            selected_history: None,
            main_scroll: ScrollHandle::new(),
            history_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
        }
    }
}

impl Panel {
    pub fn sync(
        &mut self,
        snapshot: Snapshot,
        lang: Lang,
        disconnected: bool,
        pending: bool,
        cx: &mut Context<Self>,
    ) {
        if self.snapshot == snapshot
            && self.lang == lang
            && self.disconnected == disconnected
            && self.pending == pending
        {
            return;
        }
        if self.snapshot.report.as_ref().map(|r| r.id) != snapshot.report.as_ref().map(|r| r.id) {
            self.details = false;
            self.local_passed_open = false;
            self.selected_group = None;
            self.dismissed_plan = None;
        }
        if self.snapshot.error != snapshot.error {
            self.dismissed_error = None;
        }
        if let Some(report) = &snapshot.report
            && self
                .selected_group
                .as_ref()
                .is_none_or(|name| !report.groups.contains(name))
        {
            self.selected_group = None;
        }
        self.snapshot = snapshot;
        self.lang = lang;
        self.disconnected = disconnected;
        self.pending = pending;
        cx.notify();
    }

    fn disabled(&self) -> bool {
        self.pending || self.snapshot.busy() || self.disconnected
    }

    fn active_error(&self) -> Option<&str> {
        let error = self.snapshot.error.as_deref()?;
        if self.dismissed_error.as_deref() == Some(error) {
            None
        } else {
            Some(error)
        }
    }

    fn active_plan<'a>(&self, report: &'a Report) -> Option<&'a Plan> {
        let plan = report.plan.as_ref()?;
        if self.dismissed_plan.as_deref() == Some(plan.id.as_str()) {
            None
        } else {
            Some(plan)
        }
    }

    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.disconnected || self.pending {
            return;
        }
        if !matches!(command, Command::Cancel) && self.snapshot.busy() {
            return;
        }
        if let Some(view) = self.view.clone() {
            self.pending = true;
            // Dispatch after this entity update so MainView can safely sync the panel.
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| {
                    view.dispatch(UiAction::Optimization(command), cx);
                    let pending = view.is_pending(&["optimization_write"]);
                    view.optimization_panel.update(cx, |panel, cx| {
                        panel.pending = pending;
                        panel.disconnected = view.state.connection_notice.is_some();
                        cx.notify();
                    });
                });
            });
            cx.notify();
        }
    }

    fn request_check(&mut self, cx: &mut Context<Self>) {
        self.subview = SubView::Main;
        self.optimize = false;
        self.main_scroll.set_offset(point(px(0.), px(0.)));
        self.send(Command::Check, cx);
    }

    fn navigate(&self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        window.close_sheet(cx);
        if let Some(view) = self.view.clone() {
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| {
                    if page == Page::Settings {
                        view.navigate_to_settings_category(
                            crate::pages::settings::SettingsCategory::Network,
                            cx,
                        );
                    } else {
                        view.navigate(page, cx);
                    }
                });
            });
        }
    }
}

pub fn status(snapshot: &Snapshot) -> &'static str {
    summarize(snapshot).title
}

pub fn status_detail(snapshot: &Snapshot) -> &'static str {
    summarize(snapshot).detail
}

pub fn status_severity(snapshot: &Snapshot) -> Severity {
    summarize(snapshot).severity
}

impl MainView {
    pub(crate) fn open_optimization(
        &mut self,
        optimize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.home_overlay.dismiss_all();
        let panel = self.optimization_panel.clone();
        let view = cx.entity().downgrade();
        let lang = self.lang();
        let pending = self.is_pending(&["optimization_write"]);
        panel.update(cx, |panel, cx| {
            panel.view = Some(view);
            panel.optimize = optimize;
            panel.selected_group = None;
            panel.subview = SubView::Main;
            panel.dismissed_plan = None;
            panel.main_scroll.set_offset(point(px(0.), px(0.)));
            panel.sync(
                self.state.optimization.clone(),
                lang,
                self.state.connection_notice.is_some(),
                pending,
                cx,
            );
        });
        window.open_sheet(cx, move |sheet, _, _| {
            sheet
                .title(tr(lang, "health.title"))
                .size(px(450.))
                .p_0()
                .child(panel.clone())
        });
    }
}

fn state_color(state: VisualState, cx: &App) -> Hsla {
    match state {
        VisualState::Running => cx.theme().primary,
        VisualState::Healthy => cx.theme().success,
        VisualState::Attention => cx.theme().warning,
        VisualState::Fault => cx.theme().danger,
        VisualState::Ready => cx.theme().muted_foreground,
    }
}

fn severity_color(severity: Severity, cx: &App) -> Hsla {
    match severity {
        Severity::Pass => cx.theme().success,
        Severity::Warning => cx.theme().danger,
        Severity::Notice => cx.theme().warning,
        Severity::Unknown => cx.theme().muted_foreground,
    }
}

fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .line_height(px(18.))
        .text_color(cx.theme().muted_foreground)
        .whitespace_normal()
        .child(text.into())
}

fn time_label(timestamp: u64) -> String {
    chrono::DateTime::from_timestamp(timestamp as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = v_flex()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(self.topbar(cx));

        if self.subview != SubView::Main
            && let Some(banner) = self.status_notice_strip(cx)
        {
            root = root.child(
                div()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(banner),
            );
        }

        let body = match self.subview {
            SubView::Main => self.main_view(cx),
            SubView::History => self.history(cx),
            SubView::Settings => self.settings(cx),
        };
        let scroll = match self.subview {
            SubView::Main => &self.main_scroll,
            SubView::History => &self.history_scroll,
            SubView::Settings => &self.settings_scroll,
        };
        root.child(
            v_flex()
                .flex_1()
                .min_h_0()
                .id(match self.subview {
                    SubView::Main => "health-results",
                    SubView::Settings => "health-settings",
                    SubView::History => "health-history",
                })
                .overflow_y_scroll()
                .track_scroll(scroll)
                .vertical_scrollbar(scroll)
                .child(body),
        )
    }
}

impl Panel {
    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let bar = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border);

        match self.subview {
            SubView::Main => {
                let timestamp = self
                    .snapshot
                    .report
                    .as_ref()
                    .map(|report| {
                        let time = time_label(report.captured_at);
                        if time.is_empty() {
                            tr(lang, "health.last_check_unknown").to_owned()
                        } else {
                            i18n::fmt(lang, "health.last_check_at", &[("time", time.as_str())])
                        }
                    })
                    .unwrap_or_else(|| tr(lang, "health.not_checked_short").to_owned());
                let history_count = self.snapshot.history.len().to_string();
                let history_label = i18n::fmt(
                    lang,
                    "health.history_count",
                    &[("count", history_count.as_str())],
                );
                bar.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .font_features(appearance::tabular_nums())
                        .truncate()
                        .child(timestamp),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .flex_shrink_0()
                        .items_center()
                        .child(
                            Button::new("health-subview-history")
                                .debug_selector(|| "health-subview-history".into())
                                .label(history_label)
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.subview = SubView::History;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("health-subview-settings")
                                .debug_selector(|| "health-subview-settings".into())
                                .label(tr(lang, "health.settings_btn"))
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.subview = SubView::Settings;
                                    cx.notify();
                                })),
                        ),
                )
            }
            SubView::History | SubView::Settings => {
                let subview_title = match self.subview {
                    SubView::History => tr(lang, "health.tab_history"),
                    SubView::Settings => tr(lang, "health.tab_settings"),
                    SubView::Main => "",
                };
                bar.child(
                    Button::new("health-subview-back")
                        .debug_selector(|| "health-subview-back".into())
                        .icon(IconName::ArrowLeft)
                        .label(tr(lang, "health.back_to_main"))
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.subview = SubView::Main;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(subview_title),
                )
            }
        }
    }

    fn status_notice_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let lang = self.lang;
        if !self.disconnected && self.active_error().is_none() {
            return None;
        }
        let mut stack = v_flex().gap_1p5();
        if self.disconnected {
            stack = stack.child(
                div()
                    .px_2p5()
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.35))
                    .text_xs()
                    .whitespace_normal()
                    .text_color(cx.theme().danger)
                    .child(tr(lang, "health.disconnected")),
            );
        }
        if let Some(error) = self.active_error() {
            let error_owned = error.to_owned();
            stack = stack.child(
                h_flex()
                    .debug_selector(|| "health-operation-error".into())
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.35))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .whitespace_normal()
                            .text_color(cx.theme().danger)
                            .child(message(lang, error)),
                    )
                    .child(
                        Button::new("health-dismiss-error")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .accessibility_label(tr(lang, "common.close"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dismissed_error = Some(error_owned.clone());
                                cx.notify();
                            })),
                    ),
            );
        }
        Some(stack)
    }

    fn main_view(&self, cx: &mut Context<Self>) -> Div {
        let mut body = v_flex().w_full().min_w_0().child(self.hero_band(cx));
        let Some(report) = &self.snapshot.report else {
            return body.child(
                div()
                    .px_4()
                    .py_4()
                    .child(note(tr(self.lang, "health.awaiting"), cx)),
            );
        };

        body = body.child(self.results_overview(report, cx));
        body.child(self.evidence_section(report, cx))
    }

    fn hero_band(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let verdict = summarize(&self.snapshot);
        let pending_start = self.pending && !self.snapshot.busy();
        let busy = self.snapshot.busy() || self.pending;
        let visual_state = if pending_start {
            VisualState::Running
        } else {
            verdict.state
        };
        let accent = state_color(visual_state, cx);

        let mut hero = v_flex()
            .gap_3()
            .p_4()
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(cx.theme().border);

        if let Some(strip) = self.status_notice_strip(cx) {
            hero = hero.child(strip);
        }

        hero = hero.child(
            h_flex()
                .items_center()
                .gap_2()
                .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(accent))
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(accent)
                        .child(tr(lang, visual_state.label_key())),
                ),
        );

        hero = hero.child(
            v_flex()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(16.))
                        .line_height(px(22.))
                        .font_semibold()
                        .whitespace_normal()
                        .text_color(cx.theme().foreground)
                        .child(tr(
                            lang,
                            if pending_start {
                                "health.starting"
                            } else {
                                verdict.title
                            },
                        )),
                )
                .child(note(
                    tr(
                        lang,
                        if pending_start {
                            "health.starting_detail"
                        } else {
                            verdict.detail
                        },
                    ),
                    cx,
                )),
        );

        if busy {
            if self.snapshot.busy()
                && let Some(report) = &self.snapshot.report
                && self.snapshot.phase != Phase::Verifying
            {
                let local = report
                    .findings
                    .iter()
                    .filter(|f| ["profile", "core", "system_proxy"].contains(&f.code.as_str()))
                    .count()
                    .to_string();
                let probes = report.measurements.len().to_string();
                hero = hero.child(note(
                    i18n::fmt(
                        lang,
                        "health.progress",
                        &[("local", &local), ("probes", &probes)],
                    ),
                    cx,
                ));
            }
            let mut actions = h_flex().gap_2().items_center().flex_wrap();
            actions = actions.child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(Spinner::new().with_size(ComponentSize::Size(px(14.))))
                    .child(note(
                        tr(
                            lang,
                            if self.snapshot.phase == Phase::Verifying {
                                "health.verifying_lock"
                            } else {
                                "health.working"
                            },
                        ),
                        cx,
                    )),
            );
            if self.snapshot.phase != Phase::Verifying {
                actions = actions.child(
                    Button::new("health-cancel")
                        .debug_selector(|| "health-cancel".into())
                        .label(tr(lang, "common.cancel"))
                        .small()
                        .outline()
                        .disabled(self.pending || self.disconnected)
                        .on_click(cx.listener(|this, _, _, cx| this.send(Command::Cancel, cx))),
                );
            }
            return hero.child(actions);
        }

        if let Some(report) = &self.snapshot.report
            && let Some(plan) = self.active_plan(report)
        {
            return hero.child(self.plan_card(report, plan, cx));
        }

        if let Some(report) = &self.snapshot.report
            && (verdict.next == Next::Compare || self.optimize)
        {
            return hero.child(self.inline_compare_bar(report, cx));
        }

        let mut actions = h_flex().gap_2().items_center().flex_wrap();
        match verdict.next {
            Next::None => {
                actions = actions.child(
                    Button::new("health-run")
                        .debug_selector(|| "health-primary".into())
                        .label(tr(lang, "health.check_again"))
                        .small()
                        .outline()
                        .disabled(self.disabled())
                        .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                );
                if self
                    .snapshot
                    .report
                    .as_ref()
                    .is_some_and(|report| !report.groups.is_empty())
                {
                    actions = actions.child(
                        Button::new("health-open-compare")
                            .debug_selector(|| "health-open-compare".into())
                            .label(tr(lang, "health.compare"))
                            .small()
                            .ghost()
                            .disabled(self.disabled())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.optimize = true;
                                cx.notify();
                            })),
                    );
                }
            }
            Next::Check | Next::Review => {
                let label = if self.snapshot.report.is_none() {
                    "health.start_diagnostics"
                } else {
                    "health.check_again"
                };
                actions = actions.child(
                    Button::new("health-primary")
                        .debug_selector(|| "health-primary".into())
                        .label(tr(lang, label))
                        .small()
                        .primary()
                        .disabled(self.disabled())
                        .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                );
            }
            Next::Probe => {
                actions = actions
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
                    );
            }
            Next::Profiles | Next::Network | Next::Proxies | Next::Logs => {
                let (label, page) = match verdict.next {
                    Next::Profiles => ("health.open_profiles", Page::Profiles),
                    Next::Network => ("health.open_network", Page::Settings),
                    Next::Proxies => ("health.open_proxies", Page::Proxies),
                    Next::Logs => ("health.open_logs", Page::Logs),
                    _ => unreachable!(),
                };
                actions = actions
                    .child(
                        Button::new("health-primary")
                            .debug_selector(|| "health-primary".into())
                            .label(tr(lang, label))
                            .small()
                            .primary()
                            .disabled(self.disabled())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.navigate(page, window, cx)
                            })),
                    )
                    .child(
                        Button::new("health-run")
                            .label(tr(lang, "health.check_again"))
                            .small()
                            .ghost()
                            .disabled(self.disabled())
                            .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                    );
            }
            Next::Compare => {
                actions = actions.child(
                    Button::new("health-primary")
                        .debug_selector(|| "health-primary".into())
                        .label(tr(lang, "health.check_again"))
                        .small()
                        .primary()
                        .disabled(self.disabled())
                        .on_click(cx.listener(|this, _, _, cx| this.request_check(cx))),
                );
            }
        }
        hero.child(actions)
    }

    fn results_overview(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let mut section = v_flex()
            .w_full()
            .min_w_0()
            .border_b_1()
            .border_color(cx.theme().border);

        if !report.measurements.is_empty() {
            section = section.child(
                div()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.node_results(report, cx)),
            );
        }

        section.child(self.local_checks_section(report, true, cx))
    }

    fn evidence_section(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let total = (report.findings.len() + report.measurements.len()).to_string();
        let label = i18n::fmt(
            self.lang,
            "health.evidence_count",
            &[("count", total.as_str())],
        );
        let mut wrapper = v_flex().w_full().min_w_0().px_4().py_2().child(
            Button::new("health-details")
                .debug_selector(|| "health-details".into())
                .label(label)
                .icon(if self.details {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .xsmall()
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.details = !this.details;
                    cx.notify();
                })),
        );
        if self.details {
            wrapper = wrapper.child(div().pt_2().pb_3().child(self.evidence(report, cx)));
        }
        wrapper
    }

    fn node_results(&self, report: &Report, cx: &App) -> Div {
        let rows = nodes(report);
        let count = rows.len().to_string();
        let mut body = v_flex().gap_1p5().min_w_0().child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::fmt(
                            self.lang,
                            "health.nodes_count",
                            &[("count", &count)],
                        )),
                )
                .child(note(tr(self.lang, "health.latest_probe"), cx)),
        );
        body = body.child(
            h_flex()
                .gap_2()
                .py(px(4.))
                .border_b_1()
                .border_color(cx.theme().border.opacity(0.6))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(note(tr(self.lang, "health.col_node"), cx)),
                )
                .child(div().w(px(76.)).text_right().child(note("Google", cx)))
                .child(div().w(px(84.)).text_right().child(note("Cloudflare", cx))),
        );
        for (index, (name, samples)) in rows.into_iter().enumerate() {
            let full_name = name.to_owned();
            let mut row = h_flex()
                .gap_2()
                .items_center()
                .py(px(7.))
                .border_b_1()
                .border_color(cx.theme().border.opacity(0.5))
                .child(
                    div()
                        .id(("health-node-name", index))
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .truncate()
                        .tooltip(move |window, cx| {
                            Tooltip::new(full_name.clone()).build(window, cx)
                        })
                        .child(name.to_owned()),
                );
            for (target_idx, sample) in samples.into_iter().enumerate() {
                let col_w = if target_idx == 0 { px(76.) } else { px(84.) };
                let (label, text_color) = match sample {
                    Some(m) => match m.delay_ms {
                        Some(ms) if ms > 0 => (format!("{ms} ms"), appearance::delay_color(ms, cx)),
                        _ => (
                            tr(self.lang, "health.unreachable").into(),
                            cx.theme().danger,
                        ),
                    },
                    None => ("—".into(), cx.theme().muted_foreground),
                };
                row = row.child(
                    div()
                        .w(col_w)
                        .flex_shrink_0()
                        .text_right()
                        .text_xs()
                        .font_medium()
                        .font_features(appearance::tabular_nums())
                        .text_color(text_color)
                        .child(label),
                );
            }
            body = body.child(row);
        }
        body.child(div().pt_1().child(note(
            tr(
                self.lang,
                if report.partial {
                    "health.node_partial"
                } else {
                    "health.node_scope"
                },
            ),
            cx,
        )))
    }
}
pub(crate) fn message(lang: Lang, code: &str) -> String {
    let key = match code {
        "optimization.already_reverted" => "settings.automation.failover.reverted",
        "optimization.probes_required" => "optimization.probes_required",
        "optimization.no_change" => "optimization.no_change",
        "optimization.no_candidate" => "optimization.no_candidate",
        "optimization.inconclusive" => "optimization.inconclusive",
        "optimization.not_applied" => "optimization.not_applied",
        "optimization.applied" => "optimization.applied",
        "optimization.restored" => "optimization.restored",
        "optimization.expired" => "optimization.expired",
        "optimization.stale" => "optimization.stale",
        "optimization.verifying" => "optimization.verifying",
        "optimization.busy" => "optimization.busy",
        "optimization.group_unavailable" => "optimization.group_unavailable",
        "optimization.storage_failed" => "optimization.storage_failed",
        "optimization.network_unknown" => "optimization.network_unknown",
        "optimization.apply_unknown" => "optimization.apply_unknown",
        "optimization.recovery_failed" => "optimization.recovery_failed",
        _ => "optimization.failed",
    };
    tr(lang, key).into()
}
