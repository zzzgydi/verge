use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    notification::Notification,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{MitmTab, section_bar, semantic_pill};
use crate::appearance::{self, metrics};
use crate::domain::{AppError, RuleEntry, RunMode, TapCaptureConfig, TapScopeMode};
use crate::i18n::{self, Lang, tr};
use crate::tap::{TAP_PROXY_NAME, TAP_RETURN_LISTENER_NAME, TapUpstreamMode};
use crate::ui::UiAction;
use crate::view::MainView;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TapDslRuleKind {
    ReturnDirect,
    QuicReject,
    Domain,
    DomainSuffix,
    Process,
    AllTlsPorts,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TapDslRule {
    pub kind: TapDslRuleKind,
    pub matcher: String,
    pub target: String,
    pub guards: Vec<String>,
    pub raw_entry: Option<String>,
}

impl TapDslRule {
    pub(crate) fn display_line(&self) -> String {
        if self.guards.is_empty() {
            format!("{}  ->  {}", self.matcher, self.target)
        } else {
            format!(
                "{}  ->  {}  [{}]",
                self.matcher,
                self.target,
                self.guards.join(", ")
            )
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RuleOverride {
    pub kind: String,
    pub payload: String,
    pub proxy: String,
}

impl RuleOverride {
    pub(crate) fn display_summary(&self) -> String {
        format!("{} {} -> {}", self.kind, self.payload, self.proxy)
    }
}

pub(crate) fn format_tap_dsl_rules(config: &TapCaptureConfig) -> Vec<TapDslRule> {
    let config = config.normalized();
    let mut rules = Vec::new();

    let return_guard = format!("!IN-NAME({TAP_RETURN_LISTENER_NAME})");

    match config.scope_mode {
        TapScopeMode::Targeted => {
            if config.block_quic && (!config.domains.is_empty() || !config.processes.is_empty()) {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::QuicReject,
                    matcher: "UDP :443".to_owned(),
                    target: "REJECT".to_owned(),
                    guards: vec!["QUIC fallback".to_owned()],
                    raw_entry: None,
                });
            }
            for domain in &config.domains {
                let (kind, matcher) = if let Some(suffix) = domain
                    .strip_prefix("*.")
                    .or_else(|| domain.strip_prefix('.'))
                {
                    (
                        TapDslRuleKind::DomainSuffix,
                        format!("DOMAIN-SUFFIX {suffix}"),
                    )
                } else {
                    (TapDslRuleKind::Domain, format!("DOMAIN {domain}"))
                };
                rules.push(TapDslRule {
                    kind,
                    matcher,
                    target: TAP_PROXY_NAME.to_owned(),
                    guards: vec![return_guard.clone()],
                    raw_entry: Some(domain.clone()),
                });
            }
            for process in &config.processes {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::Process,
                    matcher: format!("PROCESS {process}"),
                    target: TAP_PROXY_NAME.to_owned(),
                    guards: vec![return_guard.clone()],
                    raw_entry: Some(process.clone()),
                });
            }
        }
        TapScopeMode::AllHttp => {
            if config.block_quic {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::QuicReject,
                    matcher: "UDP :443".to_owned(),
                    target: "REJECT".to_owned(),
                    guards: vec!["QUIC fallback".to_owned()],
                    raw_entry: None,
                });
            }
            let mut guards = vec![return_guard, "!loopback".to_owned()];
            if !config.bypass_hosts.is_empty() {
                guards.push("!bypass".to_owned());
            }
            rules.push(TapDslRule {
                kind: TapDslRuleKind::AllTlsPorts,
                matcher: "TCP :443,:8443".to_owned(),
                target: TAP_PROXY_NAME.to_owned(),
                guards,
                raw_entry: None,
            });
        }
    }

    if config.upstream_mode == TapUpstreamMode::Direct && !rules.is_empty() {
        rules.insert(
            0,
            TapDslRule {
                kind: TapDslRuleKind::ReturnDirect,
                matcher: format!("IN-NAME {TAP_RETURN_LISTENER_NAME}"),
                target: "DIRECT".to_owned(),
                guards: vec!["loop-safe direct".to_owned()],
                raw_entry: None,
            },
        );
    }

    rules
}

pub(crate) fn find_overridden_rule(
    rule: &TapDslRule,
    existing_rules: &[RuleEntry],
) -> Option<RuleOverride> {
    let raw_entry = rule.raw_entry.as_deref()?;
    match rule.kind {
        TapDslRuleKind::Domain | TapDslRuleKind::DomainSuffix => {
            find_overridden_domain_rule(raw_entry, existing_rules)
        }
        TapDslRuleKind::Process => find_overridden_process_rule(raw_entry, existing_rules),
        TapDslRuleKind::ReturnDirect | TapDslRuleKind::QuicReject | TapDslRuleKind::AllTlsPorts => {
            None
        }
    }
}

fn is_mitm_injected_rule(entry: &RuleEntry) -> bool {
    entry.proxy == TAP_PROXY_NAME
        || entry.payload.contains(TAP_RETURN_LISTENER_NAME)
        || entry.payload.contains(TAP_PROXY_NAME)
}

fn find_overridden_domain_rule(
    domain_pattern: &str,
    existing_rules: &[RuleEntry],
) -> Option<RuleOverride> {
    let trimmed = domain_pattern.trim();
    let is_wildcard_target = trimmed.starts_with("*.") || trimmed.starts_with('.');
    let target_host = trimmed
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if target_host.is_empty() {
        return None;
    }

    for entry in existing_rules {
        if is_mitm_injected_rule(entry) {
            continue;
        }
        let kind_upper = entry.kind.trim().to_ascii_uppercase();
        let payload_clean = entry.payload.trim();
        let payload_lower = payload_clean.to_ascii_lowercase();
        let matched = match kind_upper.as_str() {
            "DOMAIN" => {
                payload_lower == target_host
                    || (is_wildcard_target && payload_lower.ends_with(&format!(".{target_host}")))
            }
            "DOMAIN-SUFFIX" => {
                let suffix = payload_lower.trim_start_matches('.');
                !suffix.is_empty()
                    && (target_host == suffix || target_host.ends_with(&format!(".{suffix}")))
            }
            "DOMAIN-KEYWORD" => !payload_lower.is_empty() && target_host.contains(&payload_lower),
            "DOMAIN-WILDCARD" => {
                let suffix = payload_lower
                    .trim_start_matches("*.")
                    .trim_start_matches('.');
                !suffix.is_empty()
                    && (target_host == suffix || target_host.ends_with(&format!(".{suffix}")))
            }
            _ => false,
        };
        if matched {
            return Some(RuleOverride {
                kind: kind_upper,
                payload: payload_clean.to_owned(),
                proxy: entry.proxy.clone(),
            });
        }
    }
    None
}

fn find_overridden_process_rule(
    process_name: &str,
    existing_rules: &[RuleEntry],
) -> Option<RuleOverride> {
    let trimmed = process_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    for entry in existing_rules {
        if is_mitm_injected_rule(entry) {
            continue;
        }
        let kind_upper = entry.kind.trim().to_ascii_uppercase();
        if matches!(kind_upper.as_str(), "PROCESS-NAME" | "PROCESS-PATH")
            && entry.payload.trim().eq_ignore_ascii_case(trimmed)
        {
            return Some(RuleOverride {
                kind: kind_upper,
                payload: entry.payload.trim().to_owned(),
                proxy: entry.proxy.clone(),
            });
        }
    }
    None
}

pub(crate) fn append_target_domain(
    config: &TapCaptureConfig,
    raw_input: &str,
) -> Result<Option<TapCaptureConfig>, AppError> {
    let domain = raw_input.trim();
    if domain.is_empty() {
        return Ok(None);
    }
    let mut next = config.normalized();
    if next.domains.iter().any(|existing| existing == domain) {
        return Ok(None);
    }
    next.domains.push(domain.to_owned());
    next.validate()?;
    Ok(Some(next.normalized()))
}

pub(crate) fn remove_target_entry(
    config: &TapCaptureConfig,
    kind: TapDslRuleKind,
    raw_entry: &str,
) -> TapCaptureConfig {
    let mut next = config.normalized();
    match kind {
        TapDslRuleKind::Domain | TapDslRuleKind::DomainSuffix => {
            next.domains.retain(|item| item != raw_entry);
        }
        TapDslRuleKind::Process => {
            next.processes.retain(|item| item != raw_entry);
        }
        TapDslRuleKind::ReturnDirect | TapDslRuleKind::QuicReject | TapDslRuleKind::AllTlsPorts => {
        }
    }
    next.normalized()
}

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
    let tap_status = &view.state.tap_status;
    let running = tap_status.running;
    let busy = view.state.tap_busy;
    let config = tap_status.config.normalized();
    let upstream_mode = config.upstream_mode;
    let run_mode = view.state.mode;
    let dsl_rules = format_tap_dsl_rules(&config);
    let quick_input = view.mitm_page.read(cx).routing_quick_target.clone();

    let mixed_port = view
        .state
        .core_network_settings
        .as_ref()
        .map(|settings| settings.mixed_port)
        .filter(|port| *port > 0)
        .or_else(|| {
            view.state
                .runtime_settings
                .as_ref()
                .map(|settings| settings.system_proxy_endpoint.port)
                .filter(|port| *port > 0)
        });
    let mixed_port_label = mixed_port
        .map(|port| format!(":{port}"))
        .unwrap_or_else(|| ":mixed-port".to_owned());
    let proxy_port_label = tap_status
        .proxy_addr
        .as_deref()
        .and_then(|addr| addr.rsplit(':').next())
        .filter(|port| !port.is_empty())
        .map(|port| format!(":{port}"))
        .unwrap_or_else(|| ":auto".to_owned());
    let return_port_label = tap_status
        .return_port
        .map(|port| format!(":{port}"))
        .unwrap_or_else(|| ":auto".to_owned());

    let live_pill = if running {
        semantic_pill(tr(lang, "mitm.routing.status_live"), cx.theme().success, cx)
    } else {
        semantic_pill(
            tr(lang, "mitm.routing.status_preview"),
            cx.theme().muted_foreground,
            cx,
        )
    };
    let guard_pill = match upstream_mode {
        TapUpstreamMode::MihomoLoopback => semantic_pill(
            format!("!IN-NAME({TAP_RETURN_LISTENER_NAME})"),
            if running {
                cx.theme().success
            } else {
                cx.theme().chart_2
            },
            cx,
        ),
        TapUpstreamMode::Direct => semantic_pill(
            format!("IN-NAME({TAP_RETURN_LISTENER_NAME}) -> DIRECT"),
            cx.theme().chart_2,
            cx,
        ),
    };
    let mode_pill = match run_mode {
        Some(RunMode::Rule) => Some(semantic_pill(
            tr(lang, "mitm.routing.mode_rule_ok"),
            cx.theme().success,
            cx,
        )),
        Some(RunMode::Global) => Some(semantic_pill(
            tr(lang, "mitm.routing.mode_global_warn"),
            cx.theme().warning,
            cx,
        )),
        Some(RunMode::Direct) => Some(semantic_pill(
            tr(lang, "mitm.routing.mode_direct_warn"),
            cx.theme().warning,
            cx,
        )),
        None => None,
    };

    let mode_warning_alert = match run_mode {
        Some(RunMode::Global) => Some(
            Alert::warning(
                "mitm-routing-global-warning",
                tr(lang, "mitm.routing.mode_global_alert_desc"),
            )
            .title(tr(lang, "mitm.routing.mode_global_alert_title")),
        ),
        Some(RunMode::Direct) => Some(
            Alert::warning(
                "mitm-routing-direct-warning",
                tr(lang, "mitm.routing.mode_direct_alert_desc"),
            )
            .title(tr(lang, "mitm.routing.mode_direct_alert_title")),
        ),
        _ => None,
    };

    let scope_pill_label = match config.scope_mode {
        TapScopeMode::Targeted => tr(lang, "mitm.scope.mode_targeted"),
        TapScopeMode::AllHttp => tr(lang, "mitm.scope.mode_all"),
    };

    div()
        .id("mitm-routing-scroll")
        .debug_selector(|| "mitm-routing-scroll".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .pb(px(28.))
                .child(
                    section_bar(cx)
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(div().child(tr(lang, "mitm.routing.pipeline_title")))
                                .child(live_pill)
                                .child(guard_pill)
                                .when_some(mode_pill, |row, pill| row.child(pill)),
                        )
                        .child(render_upstream_quick_toggle(upstream_mode, busy, lang, cx)),
                )
                .child(
                    v_flex()
                        .debug_selector(|| "mitm-routing-diagram".into())
                        .w_full()
                        .px(px(18.))
                        .py(px(14.))
                        .gap_3()
                        .border_b_1()
                        .border_color(hairline)
                        .child(render_pipeline_boxes(
                            upstream_mode,
                            running,
                            &mixed_port_label,
                            &proxy_port_label,
                            &return_port_label,
                            lang,
                            &mono,
                            cx,
                        ))
                        .when_some(mode_warning_alert, |col, alert| col.child(alert)),
                )
                .child(
                    section_bar(cx)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(div().child(tr(lang, "mitm.routing.targets_title")))
                                .child(semantic_pill(scope_pill_label, cx.theme().primary, cx)),
                        )
                        .child(
                            Button::new("mitm-routing-open-scope")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Settings2)
                                .label(tr(lang, "mitm.tab.scope"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.active_tab = MitmTab::Scope;
                                        cx.notify();
                                    });
                                })),
                        ),
                )
                .child(render_quick_target_section(
                    &config,
                    quick_input,
                    busy,
                    hairline,
                    lang,
                    &mono,
                    cx,
                ))
                .child(
                    section_bar(cx)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(semantic_pill("#1 TOP", cx.theme().primary, cx))
                                .child(div().child(tr(lang, "mitm.routing.dsl_title")))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.routing.dsl_priority_desc")),
                                ),
                        )
                        .child(semantic_pill(
                            i18n::fmt(
                                lang,
                                "mitm.routing.rule_count",
                                &[("count", &dsl_rules.len().to_string())],
                            ),
                            cx.theme().muted_foreground,
                            cx,
                        )),
                )
                .child(render_dsl_rules_list(
                    &dsl_rules,
                    &view.state.rules,
                    busy,
                    hairline,
                    lang,
                    &mono,
                    cx,
                )),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_pipeline_boxes(
    upstream_mode: TapUpstreamMode,
    running: bool,
    mixed_port_label: &str,
    proxy_port_label: &str,
    return_port_label: &str,
    lang: Lang,
    mono: &SharedString,
    cx: &App,
) -> impl IntoElement {
    let arrow = || {
        Icon::new(IconName::ArrowRight)
            .size(px(13.))
            .flex_shrink_0()
            .text_color(cx.theme().muted_foreground.opacity(0.8))
    };

    let mut row = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(pipeline_box(
            "Apps / System Proxy / TUN".to_owned(),
            tr(lang, "mitm.routing.step_apps_sub").to_owned(),
            None,
            mono,
            cx,
        ))
        .child(arrow())
        .child(pipeline_box(
            format!("Mihomo ({mixed_port_label})"),
            tr(lang, "mitm.routing.step_mihomo_sub").to_owned(),
            Some(cx.theme().chart_2),
            mono,
            cx,
        ))
        .child(arrow())
        .child(pipeline_box(
            format!("verge-tapd ({proxy_port_label})"),
            tr(lang, "mitm.routing.step_tapd_sub").to_owned(),
            Some(if running {
                cx.theme().primary
            } else {
                cx.theme().muted_foreground
            }),
            mono,
            cx,
        ))
        .child(arrow());

    match upstream_mode {
        TapUpstreamMode::MihomoLoopback => {
            row = row
                .child(pipeline_box(
                    format!("{TAP_RETURN_LISTENER_NAME} ({return_port_label})"),
                    tr(lang, "mitm.routing.step_return_sub").to_owned(),
                    Some(if running {
                        cx.theme().success
                    } else {
                        cx.theme().chart_2
                    }),
                    mono,
                    cx,
                ))
                .child(arrow())
                .child(pipeline_box(
                    tr(lang, "mitm.routing.step_outbound_title").to_owned(),
                    tr(lang, "mitm.routing.step_outbound_sub").to_owned(),
                    None,
                    mono,
                    cx,
                ));
        }
        TapUpstreamMode::Direct => {
            row = row.child(pipeline_box(
                "DIRECT".to_owned(),
                tr(lang, "mitm.routing.step_direct_sub").to_owned(),
                Some(cx.theme().warning),
                mono,
                cx,
            ));
        }
    }

    row
}

fn pipeline_box(
    title: String,
    subtitle: String,
    accent: Option<Hsla>,
    mono: &SharedString,
    cx: &App,
) -> impl IntoElement {
    let border_color = accent
        .map(|color| color.opacity(0.55))
        .unwrap_or(cx.theme().border);
    v_flex()
        .flex_shrink_0()
        .px(px(11.))
        .py(px(8.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(border_color)
        .child(
            div()
                .font_family(mono.clone())
                .text_xs()
                .font_semibold()
                .text_color(accent.unwrap_or(cx.theme().foreground))
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(cx.theme().muted_foreground)
                .child(subtitle),
        )
}

fn render_upstream_quick_toggle(
    current: TapUpstreamMode,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const MODES: [TapUpstreamMode; 2] = [TapUpstreamMode::MihomoLoopback, TapUpstreamMode::Direct];
    h_flex()
        .id("mitm-routing-upstream-toggle")
        .debug_selector(|| "mitm-routing-upstream-toggle".into())
        .flex_shrink_0()
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .children(MODES.map(|mode| {
            let active = current == mode;
            let (id, label_key) = match mode {
                TapUpstreamMode::MihomoLoopback => (
                    "mitm-routing-upstream-loopback",
                    "mitm.routing.upstream_loopback_short",
                ),
                TapUpstreamMode::Direct => (
                    "mitm-routing-upstream-direct",
                    "mitm.routing.upstream_direct_short",
                ),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .h_full()
                .px_2p5()
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .disabled(disabled)
                .selected(active)
                .label(tr(lang, label_key))
                .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                .when(active, |btn| {
                    btn.bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    switch_upstream_mode(this, mode, window, cx);
                }))
        }))
}

fn render_quick_target_section(
    config: &TapCaptureConfig,
    quick_input: Entity<gpui_kit::component::input::InputState>,
    busy: bool,
    hairline: Hsla,
    lang: Lang,
    mono: &SharedString,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let has_chips = !config.domains.is_empty()
        || !config.processes.is_empty()
        || (config.scope_mode == TapScopeMode::AllHttp && !config.bypass_hosts.is_empty());

    v_flex()
        .debug_selector(|| "mitm-routing-quick-add".into())
        .w_full()
        .px(px(18.))
        .py(px(12.))
        .gap_2p5()
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&quick_input).small().disabled(busy)),
                )
                .child(
                    Button::new("mitm-routing-quick-add-btn")
                        .debug_selector(|| "mitm-routing-quick-add-btn".into())
                        .primary()
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .disabled(busy)
                        .icon(IconName::Plus)
                        .label(tr(lang, "mitm.routing.add_domain"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            quick_add_target_domain(this, window, cx);
                        })),
                ),
        )
        .when(config.scope_mode == TapScopeMode::AllHttp, |col| {
            col.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "mitm.routing.all_http_hint")),
            )
        })
        .when(has_chips, |col| {
            let mut chips = h_flex().w_full().items_center().gap_1p5().flex_wrap();
            for (idx, domain) in config.domains.iter().enumerate() {
                let entry = domain.clone();
                let btn_id = format!("mitm-routing-chip-domain-{idx}");
                chips = chips.child(target_chip(
                    btn_id,
                    domain.clone(),
                    false,
                    busy,
                    mono,
                    cx.listener(move |this, _, window, cx| {
                        remove_target_and_dispatch(
                            this,
                            TapDslRuleKind::Domain,
                            &entry,
                            window,
                            cx,
                        );
                    }),
                    cx,
                ));
            }
            for (idx, process) in config.processes.iter().enumerate() {
                let entry = process.clone();
                let btn_id = format!("mitm-routing-chip-proc-{idx}");
                chips = chips.child(target_chip(
                    btn_id,
                    format!("proc:{process}"),
                    true,
                    busy,
                    mono,
                    cx.listener(move |this, _, window, cx| {
                        remove_target_and_dispatch(
                            this,
                            TapDslRuleKind::Process,
                            &entry,
                            window,
                            cx,
                        );
                    }),
                    cx,
                ));
            }
            if config.scope_mode == TapScopeMode::AllHttp {
                for bypass in &config.bypass_hosts {
                    chips = chips.child(
                        div()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(cx.theme().muted)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(mono.clone())
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("!{bypass}")),
                    );
                }
            }
            col.child(chips)
        })
}

#[allow(clippy::too_many_arguments)]
fn target_chip(
    id: String,
    label: String,
    is_process: bool,
    disabled: bool,
    mono: &SharedString,
    on_remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let accent = if is_process {
        cx.theme().chart_2
    } else {
        cx.theme().primary
    };
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .pl(px(8.))
        .pr(px(3.))
        .py(px(2.))
        .rounded(px(6.))
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(accent.opacity(0.4))
        .child(
            div()
                .font_family(mono.clone())
                .text_size(px(11.5))
                .text_color(cx.theme().foreground)
                .child(label),
        )
        .child(
            Button::new(SharedString::from(id))
                .ghost()
                .xsmall()
                .h(px(18.))
                .w(px(18.))
                .disabled(disabled)
                .icon(IconName::Close)
                .on_click(on_remove),
        )
}

fn render_dsl_rules_list(
    dsl_rules: &[TapDslRule],
    existing_rules: &[RuleEntry],
    busy: bool,
    hairline: Hsla,
    lang: Lang,
    mono: &SharedString,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    if dsl_rules.is_empty() {
        return v_flex()
            .debug_selector(|| "mitm-routing-rules-list".into())
            .w_full()
            .px(px(18.))
            .py(px(20.))
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_medium()
                    .child(tr(lang, "mitm.routing.empty_rules_title")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "mitm.routing.empty_rules_desc")),
            );
    }

    let mut list = v_flex()
        .debug_selector(|| "mitm-routing-rules-list".into())
        .w_full();

    for (idx, rule) in dsl_rules.iter().enumerate() {
        let priority_pill = match rule.kind {
            TapDslRuleKind::QuicReject => semantic_pill("QUIC", cx.theme().warning, cx),
            TapDslRuleKind::ReturnDirect => semantic_pill("DIRECT", cx.theme().chart_2, cx),
            _ => semantic_pill("#1", cx.theme().primary, cx),
        };
        let target_color = if rule.target == "REJECT" {
            cx.theme().danger
        } else if rule.target == "DIRECT" {
            cx.theme().chart_2
        } else {
            cx.theme().primary
        };
        let override_hit = find_overridden_rule(rule, existing_rules);
        let guards_text = if rule.guards.is_empty() {
            None
        } else {
            Some(format!("[{}]", rule.guards.join(", ")))
        };
        let removable = rule.raw_entry.clone().map(|entry| (rule.kind, entry));

        list = list.child(
            h_flex()
                .w_full()
                .px(px(18.))
                .py(px(9.))
                .gap_2p5()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(hairline.opacity(0.65))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(priority_pill)
                        .child(
                            div()
                                .font_family(mono.clone())
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(rule.matcher.clone()),
                        )
                        .child(
                            div()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("->"),
                        )
                        .child(
                            div()
                                .font_family(mono.clone())
                                .text_xs()
                                .font_semibold()
                                .text_color(target_color)
                                .child(rule.target.clone()),
                        )
                        .when_some(guards_text, |row, guards| {
                            row.child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(guards),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .when_some(override_hit, |row, ov| {
                            let summary = ov.display_summary();
                            row.child(semantic_pill(
                                i18n::fmt(
                                    lang,
                                    "mitm.routing.overrides_rule",
                                    &[("rule", &summary)],
                                ),
                                cx.theme().warning,
                                cx,
                            ))
                        })
                        .when_some(removable, |row, (kind, entry)| {
                            let btn_id = format!("mitm-routing-remove-rule-{idx}");
                            row.child(
                                Button::new(SharedString::from(btn_id))
                                    .ghost()
                                    .xsmall()
                                    .h(px(22.))
                                    .w(px(22.))
                                    .disabled(busy)
                                    .icon(IconName::Close)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        remove_target_and_dispatch(this, kind, &entry, window, cx);
                                    })),
                            )
                        }),
                ),
        );
    }

    list
}

pub(super) fn quick_add_target_domain(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let raw = view
        .mitm_page
        .read(cx)
        .routing_quick_target
        .read(cx)
        .value()
        .to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let current = view.state.tap_status.config.clone();
    match append_target_domain(&current, trimmed) {
        Ok(Some(config)) => {
            view.mitm_page.update(cx, |page, cx| {
                page.routing_quick_target
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            });
            view.dispatch(UiAction::UpdateTapConfig { config }, cx);
        }
        Ok(None) => {
            view.mitm_page.update(cx, |page, cx| {
                page.routing_quick_target
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            });
            window.push_notification(
                Notification::info(tr(lang, "mitm.routing.target_exists")),
                cx,
            );
        }
        Err(error) => {
            window.push_notification(Notification::error(error.message), cx);
        }
    }
}

fn remove_target_and_dispatch(
    view: &mut MainView,
    kind: TapDslRuleKind,
    raw_entry: &str,
    _window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let config = remove_target_entry(&view.state.tap_status.config, kind, raw_entry);
    view.dispatch(UiAction::UpdateTapConfig { config }, cx);
}

fn switch_upstream_mode(
    view: &mut MainView,
    mode: TapUpstreamMode,
    _window: &mut Window,
    cx: &mut Context<MainView>,
) {
    if view.state.tap_status.config.upstream_mode == mode {
        return;
    }
    let mut config = view.state.tap_status.config.normalized();
    config.upstream_mode = mode;
    view.dispatch(UiAction::UpdateTapConfig { config }, cx);
}
