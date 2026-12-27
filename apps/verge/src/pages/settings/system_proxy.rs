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

pub(super) fn render_row(view: &MainView, cx: &mut Context<MainView>) -> SettingRow {
    let lang = view.lang();
    let runtime = view.state.runtime_settings.clone();
    let enabled = view.state.system_proxy_enabled();
    let busy = crate::identity::AppChannel::current().is_dev()
        || view.state.system_proxy_switching()
        || view.is_pending(&["system_proxy", "application_settings_write"]);
    field()
        .debug_id("settings-system-proxy")
        .label(tr(lang, "proxy.master"))
        .description(status_text(view, lang))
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
                        .disabled(busy)
                        .when(!busy, |b| b.cursor_pointer())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_system_proxy_dialog(window, cx)
                        })),
                )
                .child({
                    let toggle_disabled = busy
                        || (!enabled
                            && !runtime.as_ref().is_some_and(
                                crate::domain::RuntimeSettings::supports_system_proxy,
                            ));
                    Switch::new("settings-system-proxy-toggle")
                        .accessibility_label(tr(lang, "home.system_proxy"))
                        .checked(enabled)
                        .disabled(toggle_disabled)
                        .when(!toggle_disabled, |s| s.cursor_pointer())
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.dispatch(UiAction::SetSystemProxy { enabled: *checked }, cx);
                        }))
                }),
        )
}
fn format_proxy_endpoint(host: &str, port: u16) -> Option<String> {
    let host = host.trim();
    if host.is_empty() || port == 0 {
        return None;
    }
    if host.contains(':') && !host.starts_with('[') {
        Some(format!("[{host}]:{port}"))
    } else {
        Some(format!("{host}:{port}"))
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
}
