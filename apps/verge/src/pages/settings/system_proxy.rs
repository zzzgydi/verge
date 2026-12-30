use super::{
    components::{SettingRow, field, v_form},
    *,
};
use crate::domain::SystemProxySettings;
use gpui_kit::component::{
    IconName, WindowExt as _,
    input::{InputState, Textarea, TextareaState},
    notification::Notification,
    scroll::ScrollableElement as _,
};

struct ProxyDialog {
    settings: SystemProxySettings,
    host: Entity<InputState>,
    interval: Entity<InputState>,
    bypass: Entity<TextareaState>,
    pac: Entity<TextareaState>,
}

pub(crate) fn unsupported_desktop_summary(
    capabilities: &crate::domain::DesktopCapabilities,
    lang: Lang,
) -> String {
    match capabilities
        .detected_desktop
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(desktop) => {
            crate::i18n::fmt(lang, "proxy.unsupported_desktop.summary_named", &[("desktop", desktop)])
        }
        None => tr(lang, "proxy.unsupported_desktop.summary").into(),
    }
}

pub(crate) fn resolve_proxy_address(
    runtime: Option<&crate::domain::RuntimeSettings>,
) -> Option<String> {
    let settings = runtime?;
    if settings.system_proxy_endpoint.port > 0 {
        return format_proxy_endpoint(
            &settings.system_proxy_endpoint.host,
            settings.system_proxy_endpoint.port,
        );
    }
    settings
        .system_proxy_socks_endpoint
        .as_ref()
        .filter(|ep| ep.port > 0)
        .and_then(|ep| format_proxy_endpoint(&ep.host, ep.port))
}

pub(super) fn render_row(view: &MainView, cx: &mut Context<MainView>) -> SettingRow {
    let lang = view.lang();
    let runtime = view.state.runtime_settings.clone();
    let enabled = view.state.system_proxy_enabled();
    let desktop_supported = view.state.desktop_capabilities.system_proxy_supported;
    let busy = crate::identity::AppChannel::current().is_dev()
        || view.state.system_proxy_switching()
        || view.is_pending(&["system_proxy", "application_settings_write"]);
    let options_disabled = busy || !desktop_supported;
    let description = if desktop_supported {
        status_text(view, lang)
    } else {
        unsupported_desktop_summary(&view.state.desktop_capabilities, lang)
    };
    field()
        .debug_id("settings-system-proxy")
        .label(tr(lang, "proxy.master"))
        .description(description)
        .keywords(&[
            "system proxy",
            "proxy",
            "pac",
            "bypass",
            "guard",
            "toggle",
            "系统代理",
            "绕过",
            "守卫",
        ])
        .child(
            h_flex()
                .justify_end()
                .items_center()
                .gap_3()
                .when(view.state.system_proxy_switching(), |row| {
                    row.child(crate::pages::components::proxy_switch_progress(cx))
                })
                .child(
                    Button::new("system-proxy-options")
                        .accessibility_label(tr(lang, "proxy.title"))
                        .tooltip(tr(lang, "proxy.title"))
                        .icon(IconName::Settings)
                        .ghost()
                        .small()
                        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                        .disabled(options_disabled)
                        .when(!options_disabled, |b| b.cursor_pointer())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_system_proxy_dialog(window, cx)
                        })),
                )
                .child({
                    let toggle_disabled = busy
                        || !desktop_supported
                        || (!enabled
                            && !runtime.as_ref().is_some_and(
                                crate::domain::RuntimeSettings::supports_system_proxy,
                            ));
                    Switch::new("settings-system-proxy-toggle")
                        .accessibility_label(tr(lang, "home.system_proxy"))
                        .checked(desktop_supported && enabled)
                        .disabled(toggle_disabled)
                        .when(!toggle_disabled, |s| s.cursor_pointer())
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.dispatch(UiAction::SetSystemProxy { enabled: *checked }, cx);
                        }))
                }),
        )
}

pub(super) fn render_unsupported_desktop_card(
    view: &MainView,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let summary = unsupported_desktop_summary(&view.state.desktop_capabilities, lang);
    let address = resolve_proxy_address(view.state.runtime_settings.as_ref());
    let proxy_env = super::network::resolve_proxy_env_command(view.state.runtime_settings.as_ref());
    let mono = cx.theme().mono_font_family.clone();
    let control_height = px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT);
    let dev = crate::identity::AppChannel::current().is_dev();
    let helper_busy = view.is_pending(&["helper_write"]);
    let tun_busy = view.is_pending(&["core_network_write", "network_settings_write"]);
    let tun_enabled = view
        .state
        .network_settings
        .as_ref()
        .is_some_and(|n| n.tun_enabled);

    let tun_action = if tun_enabled {
        Button::new("settings-unsupported-tun-action")
            .debug_selector(|| "settings-unsupported-tun-action".into())
            .label(tr(lang, "proxy.unsupported_desktop.tun_active"))
            .small()
            .h(control_height)
            .outline()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.open_tun_settings_dialog(window, cx)))
    } else if matches!(
        view.state.helper_status,
        Some(HelperStatus::NotInstalled | HelperStatus::Incompatible { .. })
    ) {
        let label_key = match view.state.helper_status {
            Some(HelperStatus::Incompatible { .. }) => "settings.network.tun.repair_helper",
            _ => "settings.network.tun.install_helper",
        };
        Button::new("settings-unsupported-tun-action")
            .debug_selector(|| "settings-unsupported-tun-action".into())
            .label(tr(lang, label_key))
            .small()
            .h(control_height)
            .outline()
            .loading(helper_busy)
            .disabled(dev || helper_busy)
            .when(!dev && !helper_busy, |b| b.cursor_pointer())
            .on_click(cx.listener(|this, _, _, cx| {
                this.dispatch(UiAction::InstallHelper, cx);
            }))
    } else if view.state.network_settings.is_some() && !dev {
        Button::new("settings-unsupported-tun-action")
            .debug_selector(|| "settings-unsupported-tun-action".into())
            .label(tr(lang, "proxy.unsupported_desktop.enable_tun"))
            .small()
            .h(control_height)
            .outline()
            .loading(tun_busy)
            .disabled(tun_busy)
            .when(!tun_busy, |b| b.cursor_pointer())
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(mut settings) = this.state.network_settings.clone() {
                    settings.tun_enabled = true;
                    this.dispatch(UiAction::UpdateNetworkSettings(settings), cx);
                }
            }))
    } else {
        Button::new("settings-unsupported-tun-action")
            .debug_selector(|| "settings-unsupported-tun-action".into())
            .label(tr(lang, "settings.network.tun.settings.title"))
            .small()
            .h(control_height)
            .outline()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.open_tun_settings_dialog(window, cx)))
    };

    v_flex()
        .debug_selector(|| "settings-system-proxy-unsupported".into())
        .w_full()
        .px(px(24.))
        .pr(px(38.))
        .py(px(12.))
        .border_b_1()
        .border_color(cx.theme().border.opacity(0.65))
        .bg(cx.theme().background)
        .child(
            v_flex()
                .w_full()
                .gap_3()
                .p_3()
                .rounded_lg()
                .bg(cx.theme().warning.opacity(if dark { 0.10 } else { 0.08 }))
                .border_1()
                .border_color(cx.theme().warning.opacity(if dark { 0.32 } else { 0.28 }))
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(summary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .line_height(px(17.))
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "proxy.unsupported_desktop.hint")),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "proxy.unsupported_desktop.address_label")),
                        )
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(cx.theme().muted)
                                        .border_1()
                                        .border_color(cx.theme().border.opacity(0.8))
                                        .child(
                                            crate::pages::selectable_text(
                                                "settings-unsupported-address-text",
                                                address.clone().unwrap_or_else(|| "—".into()),
                                            )
                                            .font_family(mono.clone())
                                            .text_xs()
                                            .text_color(if address.is_some() {
                                                cx.theme().foreground
                                            } else {
                                                cx.theme().muted_foreground
                                            }),
                                        ),
                                )
                                .child({
                                    let copy_value = address.clone();
                                    let disabled = copy_value.is_none();
                                    Button::new("settings-unsupported-copy-address")
                                        .debug_selector(|| {
                                            "settings-unsupported-copy-address".into()
                                        })
                                        .label(tr(lang, "proxy.copy_address"))
                                        .icon(IconName::Copy)
                                        .small()
                                        .h(control_height)
                                        .outline()
                                        .disabled(disabled)
                                        .when(!disabled, |b| b.cursor_pointer())
                                        .on_click(move |_, window, cx| {
                                            if let Some(addr) = copy_value.clone() {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    addr,
                                                ));
                                                window.push_notification(
                                                    Notification::success(tr(
                                                        lang,
                                                        "proxy.address_copied",
                                                    )),
                                                    cx,
                                                );
                                            }
                                        })
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "proxy.unsupported_desktop.command_label")),
                        )
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .justify_end()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w(px(360.))
                                        .truncate()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(cx.theme().muted)
                                        .border_1()
                                        .border_color(cx.theme().border.opacity(0.8))
                                        .child(
                                            crate::pages::selectable_text(
                                                "settings-unsupported-command-text",
                                                proxy_env.clone().unwrap_or_else(|| {
                                                    tr(lang, "proxy_env.unavailable").into()
                                                }),
                                            )
                                            .font_family(mono)
                                            .text_xs()
                                            .text_color(if proxy_env.is_some() {
                                                cx.theme().foreground
                                            } else {
                                                cx.theme().muted_foreground
                                            }),
                                        ),
                                )
                                .child({
                                    let copy_cmd = proxy_env.clone();
                                    let disabled = copy_cmd.is_none();
                                    Button::new("settings-unsupported-copy-env")
                                        .debug_selector(|| "settings-unsupported-copy-env".into())
                                        .label(tr(lang, "proxy.unsupported_desktop.copy_command"))
                                        .icon(IconName::Copy)
                                        .small()
                                        .h(control_height)
                                        .outline()
                                        .disabled(disabled)
                                        .when(!disabled, |b| b.cursor_pointer())
                                        .on_click(move |_, window, cx| {
                                            if let Some(cmd) = copy_cmd.clone() {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    cmd,
                                                ));
                                                window.push_notification(
                                                    Notification::success(tr(
                                                        lang,
                                                        "proxy_env.copied",
                                                    )),
                                                    cx,
                                                );
                                            }
                                        })
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .pt_1()
                        .border_t_1()
                        .border_color(cx.theme().border.opacity(0.5))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .line_height(px(17.))
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "proxy.unsupported_desktop.tun_guidance")),
                        )
                        .child(tun_action),
                ),
        )
        .into_any_element()
}

fn format_proxy_endpoint(host: &str, port: u16) -> Option<String> {
    let host = host.trim();
    if host.is_empty() || port == 0 {
        return None;
    }
    let unbracketed = host
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = unbracketed.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) if v4.is_unspecified() => Some(format!("127.0.0.1:{port}")),
            std::net::IpAddr::V4(v4) => Some(format!("{v4}:{port}")),
            std::net::IpAddr::V6(v6) if v6.is_unspecified() => Some(format!("[::1]:{port}")),
            std::net::IpAddr::V6(v6) => Some(format!("[{v6}]:{port}")),
        };
    }
    if unbracketed.contains(':') {
        Some(format!("[{unbracketed}]:{port}"))
    } else {
        Some(format!("{unbracketed}:{port}"))
    }
}

fn status_banner_from_state(
    is_dev: bool,
    switching: bool,
    state: Option<&crate::domain::SystemProxyState>,
    lang: Lang,
) -> (String, Option<String>) {
    if is_dev {
        return (tr(lang, "dev.system_read_only").into(), None);
    }
    let Some(state) = state else {
        return (tr(lang, "settings.proxy.not_loaded").into(), None);
    };
    let Some(service) = state.services.first() else {
        return (tr(lang, "settings.proxy.not_set").into(), None);
    };
    if state.unified_enabled() {
        if service.auto_proxy.enabled {
            let pac_url = service
                .auto_proxy
                .url
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(str::to_owned);
            let text = match pac_url.as_deref() {
                Some(url) => format!("PAC · {url}"),
                None => "PAC".into(),
            };
            (text, pac_url.filter(|_| !switching))
        } else {
            let endpoint =
                format_proxy_endpoint(&service.web.endpoint.host, service.web.endpoint.port);
            let text = match endpoint.as_deref() {
                Some(address) => format!("{} · {address}", tr(lang, "proxy.enabled")),
                None => tr(lang, "proxy.enabled").into(),
            };
            (text, endpoint.filter(|_| !switching))
        }
    } else if state
        .services
        .iter()
        .any(|s| s.web.enabled || s.secure_web.enabled || s.socks.enabled || s.auto_proxy.enabled)
    {
        (tr(lang, "proxy.partial").into(), None)
    } else {
        (tr(lang, "proxy.disabled").into(), None)
    }
}

fn status_banner_info(view: &MainView, lang: Lang) -> (String, Option<String>) {
    status_banner_from_state(
        crate::identity::AppChannel::current().is_dev(),
        view.state.system_proxy_switching(),
        view.state.system_proxy.as_ref(),
        lang,
    )
}

fn status_text(view: &MainView, lang: Lang) -> String {
    status_banner_info(view, lang).0
}

impl MainView {
    pub(crate) fn open_system_proxy_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.state.application_settings else {
            return;
        };
        self.pending_proxy_settings = None;
        let settings = snapshot.settings.system_proxy.as_ref().clone();
        let lang = self.lang();
        let (status, copy_address) = status_banner_info(self, lang);
        let host = cx.new(|cx| InputState::new(window, cx).default_value(settings.host.clone()));
        let interval = cx.new(|cx| {
            InputState::new(window, cx).default_value(settings.guard_interval_secs.to_string())
        });
        let bypass =
            cx.new(|cx| TextareaState::new(window, cx).default_value(settings.bypass.join("\n")));
        let pac =
            cx.new(|cx| TextareaState::new(window, cx).default_value(settings.pac_script.clone()));
        let draft = cx.new(|_| ProxyDialog {
            settings,
            host,
            interval,
            bypass,
            pac,
        });
        let owner = cx.entity();
        let observation = std::rc::Rc::new(cx.observe(&draft, |_, _, cx| cx.notify()));
        window.open_dialog(cx, move |dialog, _, cx| {
            let _observation = &observation;
            let state = draft.read(cx);
            let mut content = v_form()
                .pl(px(4.))
                .pr(px(18.))
                .pt(px(2.))
                .pb(px(6.))
                .child(
                    h_flex()
                        .debug_selector(|| "proxy-status-banner".into())
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .min_h(px(44.))
                        .mb_2()
                        .rounded_lg()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(status.clone()),
                        )
                        .when_some(copy_address.clone(), |row, address| {
                            row.child(
                                Button::new("proxy-copy-status-address")
                                    .debug_selector(|| "proxy-copy-status-address".into())
                                    .ghost()
                                    .small()
                                    .cursor_pointer()
                                    .w(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                                    .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                                    .icon(IconName::Copy)
                                    .accessibility_label(tr(lang, "proxy.copy_address"))
                                    .tooltip(tr(lang, "proxy.copy_address"))
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            address.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(lang, "proxy.address_copied")),
                                            cx,
                                        );
                                    }),
                            )
                        }),
                )
                .child(
                    field()
                        .label(tr(lang, "proxy.host"))
                        .child(Input::new(&state.host)),
                );
            for (id, key, value) in [
                ("proxy-pac-mode", "proxy.pac_mode", state.settings.pac_mode),
                ("proxy-guard", "proxy.guard", state.settings.guard_enabled),
            ] {
                let draft = draft.clone();
                content = content.child(
                    field().label(tr(lang, key)).child(
                        h_flex().justify_end().child(
                            div().debug_selector(move || id.into()).child(
                                Switch::new(id)
                                    .accessibility_label(tr(lang, key))
                                    .checked(value)
                                    .cursor_pointer()
                                    .on_click(move |checked, _, cx| {
                                        draft.update(cx, |draft, cx| {
                                            if id == "proxy-pac-mode" {
                                                draft.settings.pac_mode = *checked;
                                            } else {
                                                draft.settings.guard_enabled = *checked;
                                            }
                                            cx.notify();
                                        })
                                    }),
                            ),
                        ),
                    ),
                );
            }
            content = content.child(
                field()
                    .label(tr(lang, "proxy.guard_interval"))
                    .description(tr(lang, "proxy.guard.desc"))
                    .child(
                        h_flex()
                            .justify_end()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(96.)).child(
                                Input::new(&state.interval).disabled(!state.settings.guard_enabled),
                            ))
                            .child(tr(lang, "proxy.seconds")),
                    ),
            );
            if !state.settings.pac_mode {
                let default_bypass_draft = draft.clone();
                content = content.child(
                    field().label(tr(lang, "proxy.default_bypass")).child(
                        h_flex().justify_end().child(
                            div()
                                .debug_selector(|| "proxy-default-bypass".into())
                                .child(
                                    Switch::new("proxy-default-bypass")
                                        .accessibility_label(tr(lang, "proxy.default_bypass"))
                                        .checked(state.settings.use_default_bypass)
                                        .cursor_pointer()
                                        .on_click(move |checked, _, cx| {
                                            default_bypass_draft.update(cx, |draft, cx| {
                                                draft.settings.use_default_bypass = *checked;
                                                cx.notify();
                                            });
                                        }),
                                ),
                        ),
                    ),
                );
                if state.settings.use_default_bypass {
                    content = content.child(
                        v_flex()
                            .debug_selector(|| "proxy-default-bypass-preview".into())
                            .gap_2()
                            .px_3()
                            .py(px(10.))
                            .mb_1()
                            .rounded_lg()
                            .bg(cx.theme().muted)
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "proxy.default_bypass.caption")),
                            )
                            .child(h_flex().gap_1p5().flex_wrap().children(
                                crate::domain::DEFAULT_PROXY_BYPASS.iter().map(|domain| {
                                    div()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_md()
                                        .text_xs()
                                        .bg(cx.theme().background)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .text_color(cx.theme().foreground)
                                        .child(*domain)
                                }),
                            )),
                    );
                }
                let validate_bypass_draft = draft.clone();
                content = content.child(
                    field().label(tr(lang, "proxy.validate_bypass")).child(
                        h_flex().justify_end().child(
                            div()
                                .debug_selector(|| "proxy-validate-bypass".into())
                                .child(
                                    Switch::new("proxy-validate-bypass")
                                        .accessibility_label(tr(lang, "proxy.validate_bypass"))
                                        .checked(state.settings.validate_bypass)
                                        .cursor_pointer()
                                        .on_click(move |checked, _, cx| {
                                            validate_bypass_draft.update(cx, |draft, cx| {
                                                draft.settings.validate_bypass = *checked;
                                                cx.notify();
                                            });
                                        }),
                                ),
                        ),
                    ),
                );
                content = content
                    .child(div().py_2().text_sm().child(tr(lang, "proxy.bypass")))
                    .child(
                        div()
                            .debug_selector(|| "proxy-bypass-editor".into())
                            .child(Textarea::new(&state.bypass).h(px(100.))),
                    )
                    .child(
                        div()
                            .pt_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "proxy.bypass.help")),
                    );
            } else {
                content = content
                    .child(div().py_2().text_sm().child(tr(lang, "proxy.pac_script")))
                    .child(Textarea::new(&state.pac).h(px(160.)))
                    .child(
                        div()
                            .pt_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "proxy.pac.help")),
                    );
            }
            let save = draft.clone();
            let owner = owner.clone();
            let cancel_owner = owner.clone();
            let close_owner = owner.clone();
            dialog
                .on_close(move |_, _, cx| {
                    close_owner.update(cx, |this, _| this.pending_proxy_settings = None);
                })
                .title(tr(lang, "proxy.title"))
                .width(px(640.))
                .child(
                    div()
                        .id("system-proxy-dialog-scroll")
                        .debug_selector(|| "system-proxy-dialog-scroll".into())
                        .h(px(420.))
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(content),
                )
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("proxy-dialog-cancel")
                                .label(tr(lang, "common.cancel"))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    cancel_owner
                                        .update(cx, |this, _| this.pending_proxy_settings = None);
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("proxy-dialog-save")
                                .debug_selector(|| "proxy-dialog-save".into())
                                .label(tr(lang, "common.save"))
                                .primary()
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    let draft = save.read(cx);
                                    let mut settings = draft.settings.clone();
                                    settings.host = draft
                                        .host
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .trim_start_matches('[')
                                        .trim_end_matches(']')
                                        .to_owned();
                                    let Ok(interval) =
                                        draft.interval.read(cx).value().trim().parse::<u64>()
                                    else {
                                        window.push_notification(
                                            Notification::error(tr(lang, "proxy.interval.invalid")),
                                            cx,
                                        );
                                        return;
                                    };
                                    settings.guard_interval_secs = interval;
                                    settings.bypass = draft
                                        .bypass
                                        .read(cx)
                                        .value()
                                        .split([',', ';', '\n', '\r'])
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_owned)
                                        .collect();
                                    settings.pac_script = draft.pac.read(cx).value().to_string();
                                    if let Err(error) = settings.validate() {
                                        window.push_notification(
                                            Notification::error(error.message),
                                            cx,
                                        );
                                        return;
                                    }
                                    owner.update(cx, |this, cx| {
                                        if this.is_pending(&[
                                            "application_settings_write",
                                            "system_proxy",
                                        ]) {
                                            return;
                                        }
                                        let Some(latest) = this
                                            .state
                                            .application_settings
                                            .as_ref()
                                            .map(|s| s.settings.clone())
                                        else {
                                            return;
                                        };
                                        if *latest.system_proxy == settings {
                                            window.close_dialog(cx);
                                            return;
                                        }
                                        let focus = window.focused(cx);
                                        this.pending_proxy_settings = this
                                            .dispatch_sheet_request(
                                                UiAction::UpdateSystemProxySettings(Box::new(
                                                    settings,
                                                )),
                                                cx,
                                            )
                                            .zip(focus);
                                    });
                                }),
                        ),
                )
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::status_banner_from_state;
    use crate::domain::{
        AutoProxyState, ProxyEndpoint, ProxyProtocolState, SystemProxyServiceState,
        SystemProxyState,
    };
    use crate::i18n::Lang;

    fn enabled_manual_state(host: &str, port: u16) -> SystemProxyState {
        let endpoint = ProxyEndpoint {
            host: host.into(),
            port,
        };
        let enabled_proto = ProxyProtocolState {
            enabled: true,
            endpoint,
        };
        SystemProxyState {
            services: vec![SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: enabled_proto.clone(),
                secure_web: enabled_proto.clone(),
                socks: enabled_proto,
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: Vec::new(),
            }],
            recovery_pending: false,
        }
    }

    fn enabled_pac_state(url: Option<&str>) -> SystemProxyState {
        let disabled_proto = ProxyProtocolState {
            enabled: false,
            endpoint: ProxyEndpoint {
                host: String::new(),
                port: 0,
            },
        };
        SystemProxyState {
            services: vec![SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: disabled_proto.clone(),
                secure_web: disabled_proto.clone(),
                socks: disabled_proto,
                auto_proxy: AutoProxyState {
                    enabled: true,
                    url: url.map(str::to_owned),
                },
                bypass: Vec::new(),
            }],
            recovery_pending: false,
        }
    }

    #[test]
    fn status_banner_extracts_copyable_address_for_enabled_manual_and_pac_modes() {
        let manual = enabled_manual_state("127.0.0.1", 7897);
        let (text, copy) = status_banner_from_state(false, false, Some(&manual), Lang::ZhCn);
        assert_eq!(text, "已启用 · 127.0.0.1:7897");
        assert_eq!(copy.as_deref(), Some("127.0.0.1:7897"));

        let ipv6 = enabled_manual_state("::1", 7897);
        let (text, copy) = status_banner_from_state(false, false, Some(&ipv6), Lang::En);
        assert_eq!(text, "Enabled · [::1]:7897");
        assert_eq!(copy.as_deref(), Some("[::1]:7897"));

        let pac = enabled_pac_state(Some("http://127.0.0.1:17897/proxy.pac"));
        let (text, copy) = status_banner_from_state(false, false, Some(&pac), Lang::ZhCn);
        assert_eq!(text, "PAC · http://127.0.0.1:17897/proxy.pac");
        assert_eq!(copy.as_deref(), Some("http://127.0.0.1:17897/proxy.pac"));
    }

    #[test]
    fn status_banner_hides_copy_address_when_disabled_partial_or_invalid() {
        let mut disabled = enabled_manual_state("127.0.0.1", 7897);
        disabled.services[0].web.enabled = false;
        disabled.services[0].secure_web.enabled = false;
        disabled.services[0].socks.enabled = false;
        let (_, copy) = status_banner_from_state(false, false, Some(&disabled), Lang::En);
        assert_eq!(copy, None);

        let mut partial = enabled_manual_state("127.0.0.1", 7897);
        partial.services[0].socks.enabled = false;
        let (_, copy) = status_banner_from_state(false, false, Some(&partial), Lang::En);
        assert_eq!(copy, None);

        let (_, copy) = status_banner_from_state(false, false, None, Lang::En);
        assert_eq!(copy, None);

        let (text, copy) = status_banner_from_state(
            false,
            true,
            Some(&enabled_manual_state("127.0.0.1", 7897)),
            Lang::En,
        );
        assert_eq!(text, "Enabled · 127.0.0.1:7897");
        assert_eq!(copy, None);

        let empty_pac = enabled_pac_state(Some("   "));
        let (_, copy) = status_banner_from_state(false, false, Some(&empty_pac), Lang::En);
        assert_eq!(copy, None);
    }

    #[test]
    fn unsupported_desktop_summary_and_proxy_address_resolution_cover_bilingual_and_endpoints() {
        use super::{resolve_proxy_address, unsupported_desktop_summary};
        use crate::domain::{DesktopCapabilities, DesktopEnvironmentKind, RuntimeSettings};

        let named = DesktopCapabilities {
            system_proxy_supported: false,
            desktop_kind: DesktopEnvironmentKind::Unknown,
            detected_desktop: Some("Hyprland".into()),
            global_hotkey_uses_portal: true,
        };
        assert!(unsupported_desktop_summary(&named, Lang::En).contains("Hyprland"));
        assert!(unsupported_desktop_summary(&named, Lang::ZhCn).contains("Hyprland"));

        let unnamed = DesktopCapabilities {
            system_proxy_supported: false,
            desktop_kind: DesktopEnvironmentKind::Unknown,
            detected_desktop: None,
            global_hotkey_uses_portal: false,
        };
        assert!(unsupported_desktop_summary(&unnamed, Lang::En).contains("GNOME"));
        assert!(unsupported_desktop_summary(&unnamed, Lang::ZhCn).contains("KDE"));

        let wildcard_v4 = RuntimeSettings {
            system_proxy_services: vec![],
            system_proxy_endpoint: ProxyEndpoint {
                host: "0.0.0.0".into(),
                port: 7897,
            },
            system_proxy_socks_endpoint: None,
            system_proxy_unified: true,
        };
        assert_eq!(
            resolve_proxy_address(Some(&wildcard_v4)).as_deref(),
            Some("127.0.0.1:7897")
        );

        let socks_v6 = RuntimeSettings {
            system_proxy_services: vec![],
            system_proxy_endpoint: ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 0,
            },
            system_proxy_socks_endpoint: Some(ProxyEndpoint {
                host: "::".into(),
                port: 7891,
            }),
            system_proxy_unified: false,
        };
        assert_eq!(
            resolve_proxy_address(Some(&socks_v6)).as_deref(),
            Some("[::1]:7891")
        );
        assert_eq!(resolve_proxy_address(None), None);
    }
}
