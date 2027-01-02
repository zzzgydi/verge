use super::super::components::{segmented_group, segmented_option};
use super::*;
use crate::domain::{
    DnsPolicyEntry, DnsSourceLayer, DnsSourcedEntry, DomainDnsExplanation, EffectiveDnsSnapshot,
    FakeIpVerdict, explain_dns_for_domain,
};
use gpui_kit::component::{
    StyledExt as _,
    input::{Textarea, TextareaState},
    scroll::ScrollableElement as _,
    v_flex,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum DnsDialogTab {
    #[default]
    Override,
    Effective,
}

struct NetworkDialog {
    settings: CoreNetworkSettings,
    address: Entity<InputState>,
    secret: Entity<InputState>,
    dns: Entity<TextareaState>,
    dns_tab: DnsDialogTab,
    dns_lookup: Entity<InputState>,
    show_effective_yaml: bool,
}

pub(crate) fn dns_source_label(lang: Lang, source: DnsSourceLayer) -> &'static str {
    let key = match source {
        DnsSourceLayer::Profile => "network.dns.source.profile",
        DnsSourceLayer::GlobalPipeline => "network.dns.source.global_pipeline",
        DnsSourceLayer::ProfilePipeline => "network.dns.source.profile_pipeline",
        DnsSourceLayer::GlobalScript => "network.dns.source.global_script",
        DnsSourceLayer::ProfileScript => "network.dns.source.profile_script",
        DnsSourceLayer::GlobalDnsOverride => "network.dns.source.global_dns_override",
        DnsSourceLayer::TailscaleMagicDns => "network.dns.source.tailscale_magic_dns",
        DnsSourceLayer::Default => "network.dns.source.default",
    };
    tr(lang, key)
}

pub(crate) fn fake_ip_verdict_label(lang: Lang, verdict: FakeIpVerdict) -> &'static str {
    let key = match verdict {
        FakeIpVerdict::DnsDisabled => "network.dns.lookup.verdict.dns_disabled",
        FakeIpVerdict::NotFakeIpMode => "network.dns.lookup.verdict.not_fake_ip_mode",
        FakeIpVerdict::RawIpNoDns => "network.dns.lookup.verdict.raw_ip",
        FakeIpVerdict::FakeIp => "network.dns.lookup.verdict.fake_ip",
        FakeIpVerdict::RealIp => "network.dns.lookup.verdict.real_ip",
        FakeIpVerdict::FakeIpUnlessDynamicFilter => {
            "network.dns.lookup.verdict.fake_ip_unless_dynamic"
        }
        FakeIpVerdict::RealIpUnlessDynamicFilter => {
            "network.dns.lookup.verdict.real_ip_unless_dynamic"
        }
        FakeIpVerdict::RuleModeDynamic => "network.dns.lookup.verdict.rule_mode",
    };
    tr(lang, key)
}

fn source_badge_color(source: DnsSourceLayer, cx: &App) -> Hsla {
    match source {
        DnsSourceLayer::GlobalDnsOverride => cx.theme().primary,
        DnsSourceLayer::TailscaleMagicDns => cx.theme().info,
        DnsSourceLayer::GlobalPipeline
        | DnsSourceLayer::ProfilePipeline
        | DnsSourceLayer::GlobalScript
        | DnsSourceLayer::ProfileScript => cx.theme().warning,
        DnsSourceLayer::Profile | DnsSourceLayer::Default => cx.theme().muted_foreground,
    }
}

fn compact_badge(label: impl Into<SharedString>, color: Hsla, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .flex_shrink_0()
        .px(px(6.))
        .py(px(1.5))
        .rounded(px(4.))
        .bg(color.opacity(if dark { 0.18 } else { 0.11 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.34 } else { 0.24 }))
        .text_size(px(11.))
        .line_height(px(14.))
        .font_medium()
        .text_color(color)
        .child(label.into())
}

fn source_badge(lang: Lang, source: DnsSourceLayer, cx: &App) -> Div {
    compact_badge(
        dns_source_label(lang, source),
        source_badge_color(source, cx),
        cx,
    )
}

fn render_sourced_list_section(
    lang: Lang,
    title: &'static str,
    entries: &[DnsSourcedEntry],
    extra_badge: Option<String>,
    cx: &App,
) -> Div {
    let mono = cx.theme().mono_font_family.clone();
    let hairline = cx.theme().border.opacity(0.5);
    v_flex()
        .w_full()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(hairline)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, title)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .font_features(crate::appearance::tabular_nums())
                                .child(format!("({})", entries.len())),
                        ),
                )
                .when_some(extra_badge, |row, badge| {
                    row.child(compact_badge(badge, cx.theme().muted_foreground, cx))
                }),
        )
        .child(
            v_flex()
                .w_full()
                .children(entries.iter().enumerate().map(|(index, entry)| {
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .py(px(3.))
                        .when(index > 0, |row| row.border_t_1().border_color(hairline))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_x_hidden()
                                .truncate()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(entry.value.clone()),
                        )
                        .child(source_badge(lang, entry.source, cx))
                })),
        )
}

fn render_policy_section(lang: Lang, entries: &[DnsPolicyEntry], cx: &App) -> Div {
    let mono = cx.theme().mono_font_family.clone();
    let hairline = cx.theme().border.opacity(0.5);
    v_flex()
        .w_full()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(hairline)
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "network.dns.effective.nameserver_policy")),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .font_features(crate::appearance::tabular_nums())
                        .child(format!("({})", entries.len())),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .children(entries.iter().enumerate().map(|(index, entry)| {
                    h_flex()
                        .w_full()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .py(px(4.))
                        .when(index > 0, |row| row.border_t_1().border_color(hairline))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .text_xs()
                                        .font_medium()
                                        .text_color(cx.theme().foreground)
                                        .child(entry.pattern.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .text_size(px(11.5))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(entry.servers.join(", ")),
                                ),
                        )
                        .child(source_badge(lang, entry.source, cx))
                })),
        )
}

fn render_lookup_result(lang: Lang, exp: &DomainDnsExplanation, cx: &App) -> Div {
    let mono = cx.theme().mono_font_family.clone();
    let verdict_color = match exp.fake_ip_verdict {
        FakeIpVerdict::FakeIp | FakeIpVerdict::FakeIpUnlessDynamicFilter => cx.theme().primary,
        FakeIpVerdict::RealIp | FakeIpVerdict::RealIpUnlessDynamicFilter => cx.theme().warning,
        FakeIpVerdict::DnsDisabled
        | FakeIpVerdict::NotFakeIpMode
        | FakeIpVerdict::RawIpNoDns
        | FakeIpVerdict::RuleModeDynamic => cx.theme().muted_foreground,
    };

    let mut box_div = v_flex()
        .debug_selector(|| "dns-domain-lookup-result".into())
        .w_full()
        .gap_2()
        .p_2p5()
        .rounded_md()
        .bg(cx.theme().muted.opacity(0.65))
        .border_1()
        .border_color(cx.theme().border.opacity(0.75))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "network.dns.lookup.fake_ip_label")),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .flex_wrap()
                        .child(compact_badge(
                            fake_ip_verdict_label(lang, exp.fake_ip_verdict),
                            verdict_color,
                            cx,
                        ))
                        .when_some(exp.matched_fake_ip_filter.as_ref(), |row, hit| {
                            row.child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(i18n::fmt(
                                        lang,
                                        "network.dns.lookup.matched_filter",
                                        &[("pattern", &hit.pattern)],
                                    )),
                            )
                            .child(source_badge(lang, hit.source, cx))
                        }),
                ),
        );

    if exp.dns_enabled && (!exp.upstream_servers.is_empty() || exp.matched_policy.is_some()) {
        let upstream_detail = if let Some(policy) = &exp.matched_policy {
            h_flex()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(policy.servers.join(", ")),
                )
                .child(
                    div()
                        .font_family(mono)
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::fmt(
                            lang,
                            "network.dns.lookup.matched_policy",
                            &[("pattern", &policy.matched_clause)],
                        )),
                )
                .child(source_badge(lang, policy.source, cx))
        } else {
            let servers = exp
                .upstream_servers
                .iter()
                .map(|entry| entry.value.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            h_flex()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(
                    div()
                        .font_family(mono)
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(servers),
                )
                .child(compact_badge(
                    tr(lang, "network.dns.lookup.upstream_default"),
                    cx.theme().muted_foreground,
                    cx,
                ))
        };
        box_div = box_div.child(
            h_flex()
                .w_full()
                .items_start()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "network.dns.lookup.upstream_label")),
                )
                .child(upstream_detail),
        );
    }

    if !exp.skipped_dynamic_filters.is_empty() {
        let rules = exp.skipped_dynamic_filters.join(", ");
        box_div = box_div.child(
            div()
                .text_size(px(11.))
                .text_color(cx.theme().muted_foreground)
                .child(i18n::fmt(
                    lang,
                    "network.dns.lookup.dynamic_filters",
                    &[("rules", &rules)],
                )),
        );
    }

    if !exp.skipped_dynamic_policies.is_empty() {
        let rules = exp.skipped_dynamic_policies.join(", ");
        box_div = box_div.child(
            div()
                .text_size(px(11.))
                .text_color(cx.theme().muted_foreground)
                .child(i18n::fmt(
                    lang,
                    "network.dns.lookup.dynamic_policies",
                    &[("rules", &rules)],
                )),
        );
    }

    box_div
}

#[allow(clippy::too_many_arguments)]
fn render_effective_dns_tab(
    lang: Lang,
    snapshot: Option<&EffectiveDnsSnapshot>,
    error: Option<&str>,
    loading: bool,
    dirty: bool,
    dns_lookup: &Entity<InputState>,
    show_yaml: bool,
    draft: Entity<NetworkDialog>,
    owner: Entity<MainView>,
    cx: &App,
) -> AnyElement {
    let mut body = v_flex()
        .id("dns-effective-scroll")
        .debug_selector(|| "dns-effective-view".into())
        .w_full()
        .max_h(px(420.))
        .overflow_y_scrollbar()
        .gap_3()
        .pr(px(4.));

    if dirty {
        body = body.child(
            div()
                .text_xs()
                .text_color(cx.theme().warning)
                .child(tr(lang, "network.dns.effective.unsaved_hint")),
        );
    }

    if let Some(err) = error {
        let retry_owner = owner;
        return body
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(cx.theme().danger.opacity(0.08))
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.28))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(err.to_owned()),
                    )
                    .child(
                        Button::new("dns-effective-retry")
                            .small()
                            .outline()
                            .label(tr(lang, "common.retry"))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                retry_owner.update(cx, |this, cx| {
                                    this.dispatch(UiAction::LoadEffectiveDns, cx);
                                });
                            }),
                    ),
            )
            .into_any_element();
    }

    let Some(snap) = snapshot else {
        let text = if loading {
            tr(lang, "network.dns.effective.loading")
        } else {
            tr(lang, "network.dns.effective.empty")
        };
        return body
            .child(
                div()
                    .py_6()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            )
            .into_any_element();
    };

    // 1. Summary badges strip.
    let status_color = if snap.dns_enabled {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    let mode_label = snap
        .enhanced_mode
        .as_deref()
        .unwrap_or_else(|| tr(lang, "network.dns.source.default"));
    let mut badges = h_flex()
        .w_full()
        .items_center()
        .gap_1p5()
        .flex_wrap()
        .child(compact_badge(
            tr(
                lang,
                if snap.dns_enabled {
                    "network.dns.effective.status_on"
                } else {
                    "network.dns.effective.status_off"
                },
            ),
            status_color,
            cx,
        ))
        .child(source_badge(lang, snap.effective_source, cx))
        .child(compact_badge(
            i18n::fmt(lang, "network.dns.effective.mode", &[("mode", mode_label)]),
            cx.theme().muted_foreground,
            cx,
        ));
    if let Some(ref range) = snap.fake_ip_range {
        badges = badges.child(compact_badge(
            i18n::fmt(lang, "network.dns.effective.range", &[("range", range)]),
            cx.theme().muted_foreground,
            cx,
        ));
    }
    if let Some(ref profile_name) = snap.profile_name {
        badges = badges.child(compact_badge(
            profile_name.clone(),
            cx.theme().muted_foreground,
            cx,
        ));
    }
    if snap.credentials_redacted {
        badges = badges.child(compact_badge(
            tr(lang, "network.dns.effective.redacted"),
            cx.theme().info,
            cx,
        ));
    }
    body = body.child(badges);

    // 2. Interactive Domain Lookup bar.
    let query = dns_lookup.read(cx).value().trim().to_owned();
    let mut lookup_section = v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(tr(lang, "network.dns.lookup.label")),
        )
        .child(
            div()
                .debug_selector(|| "dns-domain-lookup".into())
                .w_full()
                .child(Input::new(dns_lookup).small().cleanable(true)),
        );
    if !query.is_empty() {
        match explain_dns_for_domain(snap, &query) {
            Ok(exp) => {
                lookup_section = lookup_section.child(render_lookup_result(lang, &exp, cx));
            }
            Err(err) => {
                lookup_section = lookup_section.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(err.message),
                );
            }
        }
    }
    body = body.child(lookup_section);

    // 3. Structured upstream, policy, and filter sections.
    let has_any_entries = !snap.nameserver.is_empty()
        || !snap.fallback.is_empty()
        || !snap.default_nameserver.is_empty()
        || !snap.proxy_server_nameserver.is_empty()
        || !snap.direct_nameserver.is_empty()
        || !snap.nameserver_policy.is_empty()
        || !snap.fake_ip_filter.is_empty();

    if !has_any_entries && snap.effective_yaml.trim().is_empty() {
        body = body.child(
            div()
                .py_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "network.dns.effective.empty")),
        );
    } else {
        for (title, entries) in [
            ("network.dns.effective.nameserver", &snap.nameserver),
            ("network.dns.effective.fallback", &snap.fallback),
            (
                "network.dns.effective.default_nameserver",
                &snap.default_nameserver,
            ),
            (
                "network.dns.effective.proxy_server_nameserver",
                &snap.proxy_server_nameserver,
            ),
            (
                "network.dns.effective.direct_nameserver",
                &snap.direct_nameserver,
            ),
        ] {
            if !entries.is_empty() {
                body = body.child(render_sourced_list_section(lang, title, entries, None, cx));
            }
        }
        if !snap.nameserver_policy.is_empty() {
            body = body.child(render_policy_section(lang, &snap.nameserver_policy, cx));
        }
        if !snap.fake_ip_filter.is_empty() {
            let mode_badge = i18n::fmt(
                lang,
                "network.dns.effective.filter_mode",
                &[("mode", snap.fake_ip_filter_mode.as_str())],
            );
            body = body.child(render_sourced_list_section(
                lang,
                "network.dns.effective.fake_ip_filter",
                &snap.fake_ip_filter,
                Some(mode_badge),
                cx,
            ));
        }
        if !snap.effective_yaml.trim().is_empty() {
            let toggle_draft = draft;
            let yaml_to_copy = snap.effective_yaml.clone();
            let mono = cx.theme().mono_font_family.clone();
            body = body.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.5))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("dns-effective-toggle-yaml")
                                    .debug_selector(|| "dns-effective-toggle-yaml".into())
                                    .ghost()
                                    .xsmall()
                                    .label(tr(
                                        lang,
                                        if show_yaml {
                                            "network.dns.effective.hide_yaml"
                                        } else {
                                            "network.dns.effective.show_yaml"
                                        },
                                    ))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        toggle_draft.update(cx, |draft, cx| {
                                            draft.show_effective_yaml = !draft.show_effective_yaml;
                                            cx.notify();
                                        });
                                    }),
                            )
                            .child(
                                Button::new("dns-effective-copy-yaml")
                                    .debug_selector(|| "dns-effective-copy-yaml".into())
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Copy)
                                    .label(tr(lang, "network.dns.effective.copy_yaml"))
                                    .cursor_pointer()
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            yaml_to_copy.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(lang, "common.copied")),
                                            cx,
                                        );
                                    }),
                            ),
                    )
                    .when(show_yaml, |section| {
                        section.child(
                            div()
                                .debug_selector(|| "dns-effective-yaml-block".into())
                                .w_full()
                                .p_2p5()
                                .rounded_md()
                                .bg(cx.theme().muted)
                                .border_1()
                                .border_color(cx.theme().border.opacity(0.75))
                                .child(
                                    crate::pages::selectable_text(
                                        "dns-effective-yaml-text",
                                        snap.effective_yaml.clone(),
                                    )
                                    .font_family(mono)
                                    .text_xs()
                                    .text_color(cx.theme().foreground),
                                ),
                        )
                    }),
            );
        }
    }

    body.into_any_element()
}

impl MainView {
    pub(crate) fn open_core_network_dialog(
        &mut self,
        dns: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.state.core_network_settings.clone() else {
            return;
        };
        self.network_form.pending_dialog = None;
        let lang = self.lang();
        let dns_inspect_supported = dns
            && self
                .state
                .daemon_capabilities
                .iter()
                .any(|cap| cap == crate::ipc::protocol::DNS_INSPECT_V1);
        if dns_inspect_supported {
            self.dispatch(UiAction::LoadEffectiveDns, cx);
        }
        let address = cx.new(|cx| {
            InputState::new(window, cx).default_value(settings.external_controller.address.clone())
        });
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(settings.external_controller.secret.clone())
                .masked(true)
        });
        let dns_input =
            cx.new(|cx| TextareaState::new(window, cx).default_value(settings.dns_yaml.clone()));
        let dns_lookup = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "network.dns.lookup.placeholder"))
        });
        let draft = cx.new(|_| NetworkDialog {
            settings,
            address,
            secret,
            dns: dns_input,
            dns_tab: DnsDialogTab::Override,
            dns_lookup: dns_lookup.clone(),
            show_effective_yaml: false,
        });
        let owner = cx.entity();
        let observation = std::rc::Rc::new((
            cx.observe(&draft, |_, _, cx| cx.notify()),
            cx.observe(&dns_lookup, |_, _, cx| cx.notify()),
        ));
        window.open_dialog(cx, move |dialog, _, cx| {
            let _observation = &observation;
            let state = draft.read(cx);
            let toggle = draft.clone();
            let content =
                if dns {
                    let dns_tab = state.dns_tab;
                    let dns_override_checked = state.settings.dns_override;
                    let dns_textarea = state.dns.clone();
                    let dns_lookup_entity = state.dns_lookup.clone();
                    let show_yaml = state.show_effective_yaml;
                    let (effective_snapshot, effective_error, effective_loading, draft_dirty) =
                        {
                            let view = owner.read(cx);
                            let dirty = view.state.core_network_settings.as_ref().is_some_and(
                                |committed| {
                                    committed.dns_override != dns_override_checked
                                        || committed.dns_yaml
                                            != dns_textarea.read(cx).value().as_str()
                                },
                            );
                            (
                                view.state.effective_dns.clone(),
                                view.state.effective_dns_error.clone(),
                                view.is_pending(&["effective_dns"]),
                                dirty,
                            )
                        };
                    let mut form = v_form().px(px(4.)).py(px(4.)).gap_3();
                    if dns_inspect_supported {
                        let tab_override_draft = draft.clone();
                        let tab_effective_draft = draft.clone();
                        let refresh_owner = owner.clone();
                        form =
                            form.child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        segmented_group(cx)
                                            .debug_selector(|| "dns-dialog-tabs".into())
                                            .child(
                                                segmented_option(
                                                    "dns-tab-override",
                                                    tr(lang, "network.dns.tab.override"),
                                                    dns_tab == DnsDialogTab::Override,
                                                    cx,
                                                )
                                                .debug_selector(|| "dns-tab-override".into())
                                                .cursor_pointer()
                                                .on_click(move |_, _, cx| {
                                                    tab_override_draft.update(cx, |draft, cx| {
                                                        draft.dns_tab = DnsDialogTab::Override;
                                                        cx.notify();
                                                    });
                                                }),
                                            )
                                            .child(
                                                segmented_option(
                                                    "dns-tab-effective",
                                                    tr(lang, "network.dns.tab.effective"),
                                                    dns_tab == DnsDialogTab::Effective,
                                                    cx,
                                                )
                                                .debug_selector(|| "dns-tab-effective".into())
                                                .cursor_pointer()
                                                .on_click(move |_, _, cx| {
                                                    tab_effective_draft.update(cx, |draft, cx| {
                                                        draft.dns_tab = DnsDialogTab::Effective;
                                                        cx.notify();
                                                    });
                                                }),
                                            ),
                                    )
                                    .when(dns_tab == DnsDialogTab::Effective, |bar| {
                                        bar.child(
                                    Button::new("dns-effective-refresh")
                                        .debug_selector(|| "dns-effective-refresh".into())
                                        .ghost()
                                        .small()
                                        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                                        .icon(IconName::RefreshCw)
                                        .accessibility_label(tr(
                                            lang,
                                            "network.dns.effective.refresh",
                                        ))
                                        .tooltip(tr(lang, "network.dns.effective.refresh"))
                                        .loading(effective_loading)
                                        .disabled(effective_loading)
                                        .when(!effective_loading, |b| b.cursor_pointer())
                                        .on_click(move |_, _, cx| {
                                            refresh_owner.update(cx, |this, cx| {
                                                this.dispatch(UiAction::LoadEffectiveDns, cx);
                                            });
                                        }),
                                )
                                    }),
                            );
                    }
                    match dns_tab {
                        DnsDialogTab::Override => form
                            .child(
                                field().label(tr(lang, "network.dns")).child(
                                    div()
                                        .id("dns-toggle-wrapper")
                                        .debug_selector(|| "dialog-dns-enabled".into())
                                        .child(
                                            Switch::new("dialog-dns-enabled")
                                                .accessibility_label(tr(lang, "network.dns"))
                                                .checked(dns_override_checked)
                                                .cursor_pointer()
                                                .on_click(move |checked, _, cx| {
                                                    toggle.update(cx, |draft, cx| {
                                                        draft.settings.dns_override = *checked;
                                                        cx.notify();
                                                    })
                                                }),
                                        ),
                                ),
                            )
                            .child(Textarea::new(&dns_textarea).h(px(240.))),
                        DnsDialogTab::Effective => form.child(render_effective_dns_tab(
                            lang,
                            effective_snapshot.as_ref(),
                            effective_error.as_deref(),
                            effective_loading,
                            draft_dirty,
                            &dns_lookup_entity,
                            show_yaml,
                            draft.clone(),
                            owner.clone(),
                            cx,
                        )),
                    }
                } else {
                    v_form()
                        .px(px(4.))
                        .py(px(4.))
                        .child(
                            field().label(tr(lang, "network.controller.enable")).child(
                                Switch::new("dialog-controller-enabled")
                                    .accessibility_label(tr(lang, "network.controller.enable"))
                                    .checked(state.settings.external_controller.enabled)
                                    .cursor_pointer()
                                    .on_click(move |checked, _, cx| {
                                        toggle.update(cx, |draft, cx| {
                                            draft.settings.external_controller.enabled = *checked;
                                            cx.notify();
                                        })
                                    }),
                            ),
                        )
                        .child(field().label(tr(lang, "network.controller.address")).child(
                            copy_input(
                                "copy-controller-address",
                                &state.address,
                                !state.settings.external_controller.enabled,
                                lang,
                            ),
                        ))
                        .child(field().label(tr(lang, "network.controller.secret")).child(
                            copy_input(
                                "copy-controller-secret",
                                &state.secret,
                                !state.settings.external_controller.enabled,
                                lang,
                            ),
                        ))
                };
            let save = draft.clone();
            let owner = owner.clone();
            let cancel_owner = owner.clone();
            let close_owner = owner.clone();
            dialog
                .on_close(move |_, _, cx| {
                    close_owner.update(cx, |this, _| this.network_form.pending_dialog = None);
                })
                .title(tr(
                    lang,
                    if dns {
                        "network.dns.title"
                    } else {
                        "network.controller"
                    },
                ))
                .width(px(if dns { 660. } else { 640. }))
                .child(content)
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("network-dialog-cancel")
                                .label(tr(lang, "common.cancel"))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    cancel_owner.update(cx, |this, _| {
                                        this.network_form.pending_dialog = None;
                                    });
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("network-dialog-save")
                                .debug_selector(|| "network-dialog-save".into())
                                .label(tr(lang, "common.save"))
                                .primary()
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    let draft = save.read(cx);
                                    let mut settings = draft.settings.clone();
                                    if dns {
                                        settings.dns_yaml = draft.dns.read(cx).value().to_string();
                                    } else {
                                        draft
                                            .address
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .clone_into(&mut settings.external_controller.address);
                                        settings.external_controller.secret =
                                            draft.secret.read(cx).value().to_string();
                                    }
                                    if let Err(error) = settings.validate() {
                                        window.push_notification(
                                            Notification::error(error.message),
                                            cx,
                                        );
                                        return;
                                    }
                                    owner.update(cx, |this, cx| {
                                        if this.is_pending(&["core_network_write"]) {
                                            return;
                                        }
                                        // Merge only the edited section into the latest committed snapshot.
                                        let Some(mut latest) =
                                            this.state.core_network_settings.clone()
                                        else {
                                            return;
                                        };
                                        if dns {
                                            latest.dns_yaml = settings.dns_yaml;
                                            latest.dns_override = settings.dns_override;
                                        } else {
                                            latest.external_controller =
                                                settings.external_controller;
                                        }
                                        if let Err(error) = latest.validate() {
                                            window.push_notification(
                                                Notification::error(error.message),
                                                cx,
                                            );
                                            return;
                                        }
                                        let focus = window.focused(cx);
                                        this.network_form.pending_dialog = this
                                            .dispatch_sheet_request(
                                                UiAction::UpdateCoreNetworkSettings(latest),
                                                cx,
                                            )
                                            .zip(focus);
                                    });
                                }),
                        ),
                )
        });
    }
}
fn copy_input(
    id: &'static str,
    input: &Entity<InputState>,
    disabled: bool,
    lang: crate::i18n::Lang,
) -> impl IntoElement {
    let copy = input.clone();
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .child(Input::new(input).disabled(disabled))
        .child(
            Button::new(id)
                .accessibility_label(tr(lang, "common.copy"))
                .tooltip(tr(lang, "common.copy"))
                .icon(IconName::Copy)
                .ghost()
                .disabled(disabled)
                .when(!disabled, |b| b.cursor_pointer())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        copy.read(cx).value().to_string(),
                    ))
                }),
        )
}
