use super::components::{
    ScrollEdgeMode, ScrollEdgeOverlay, SettingRow, cell_button_box, cell_button_tip,
    cell_mono_chip, cell_mono_path_chip, cell_switch_box, field, v_form,
};
use crate::{
    domain::{HelperStatus, SystemProxySettings},
    i18n::{Lang, tr},
    ui::UiAction,
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha, is_dark};
use cell_ui::tokens::{radius, role::line, space, style as ts};
use cell_ui::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Icon, Input as CellInput, Look,
    Switch, SwitchSize, TwExt as _, TwSurfaceExt as _,
};
use gpui_kit::component::{
    WindowExt as _, h_flex,
    input::{InputState, Textarea, TextareaState},
    notification::Notification,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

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
        Some(desktop) => crate::i18n::fmt(
            lang,
            "proxy.unsupported_desktop.summary_named",
            &[("desktop", desktop)],
        ),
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
    let toggle_disabled = busy
        || !desktop_supported
        || (!enabled
            && !runtime
                .as_ref()
                .is_some_and(crate::domain::RuntimeSettings::supports_system_proxy));
    let toggle_owner = cx.entity();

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
                .gap_n(space::_8)
                .when(view.state.system_proxy_switching(), |row| {
                    row.child(crate::pages::components::proxy_switch_progress(cx))
                })
                .child(cell_button_tip(
                    "system-proxy-options-tip",
                    None,
                    tr(lang, "proxy.title"),
                    Button::new("system-proxy-options")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Settings)
                        .disabled(options_disabled)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_system_proxy_dialog(window, cx)
                        })),
                ))
                .child(
                    Switch::new("settings-system-proxy-toggle", desktop_supported && enabled)
                        .size(SwitchSize::Medium)
                        .disabled(toggle_disabled)
                        .on_change(move |checked, _, cx| {
                            toggle_owner.update(cx, |this, cx| {
                                this.dispatch(UiAction::SetSystemProxy { enabled: checked }, cx);
                            });
                        }),
                ),
        )
}

pub(super) fn render_unsupported_desktop_card(
    view: &MainView,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let dark = is_dark(cx);
    let summary = unsupported_desktop_summary(&view.state.desktop_capabilities, lang);
    let address = resolve_proxy_address(view.state.runtime_settings.as_ref());
    let proxy_env = super::network::resolve_proxy_env_command(view.state.runtime_settings.as_ref());
    let dev = crate::identity::AppChannel::current().is_dev();
    let helper_busy = view.is_pending(&["helper_write"]);
    let tun_busy = view.is_pending(&["core_network_write", "network_settings_write"]);
    let tun_enabled = view
        .state
        .network_settings
        .as_ref()
        .is_some_and(|n| n.tun_enabled);

    let tun_action = if tun_enabled {
        cell_button_box(
            "settings-unsupported-tun-action",
            Button::new("settings-unsupported-tun-action")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .label(tr(lang, "proxy.unsupported_desktop.tun_active"))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_tun_settings_dialog(window, cx)),
                ),
        )
    } else if matches!(
        view.state.helper_status,
        Some(HelperStatus::NotInstalled | HelperStatus::Incompatible { .. })
    ) {
        let label_key = match view.state.helper_status {
            Some(HelperStatus::Incompatible { .. }) => "settings.network.tun.repair_helper",
            _ => "settings.network.tun.install_helper",
        };
        cell_button_box(
            "settings-unsupported-tun-action",
            Button::new("settings-unsupported-tun-action")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .label(tr(lang, label_key))
                .disabled(dev || helper_busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dispatch(UiAction::InstallHelper, cx);
                })),
        )
    } else if view.state.network_settings.is_some() && !dev {
        cell_button_box(
            "settings-unsupported-tun-action",
            Button::new("settings-unsupported-tun-action")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .label(tr(lang, "proxy.unsupported_desktop.enable_tun"))
                .disabled(tun_busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(mut settings) = this.state.network_settings.clone() {
                        settings.tun_enabled = true;
                        this.dispatch(UiAction::UpdateNetworkSettings(settings), cx);
                    }
                })),
        )
    } else {
        cell_button_box(
            "settings-unsupported-tun-action",
            Button::new("settings-unsupported-tun-action")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .label(tr(lang, "settings.network.tun.settings.title"))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_tun_settings_dialog(window, cx)),
                ),
        )
    };

    let address_disabled = address.is_none();
    let env_disabled = proxy_env.is_none();

    v_flex()
        .debug_selector(|| "settings-system-proxy-unsupported".into())
        .w_full()
        .gap_n(space::_12)
        .p_n(space::_14)
        .child(
            v_flex()
                .gap_n(space::_4)
                .child(div().type_style(ts::LABEL).fg(cx).child(summary))
                .child(
                    div()
                        .type_style(ts::NOTE)
                        .muted_fg(cx)
                        .child(tr(lang, "proxy.unsupported_desktop.hint")),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_n(space::_8)
                .child(
                    div()
                        .flex_shrink_0()
                        .type_style(ts::LABEL)
                        .muted_fg(cx)
                        .child(tr(lang, "proxy.unsupported_desktop.address_label")),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .max_w_full()
                        .flex_wrap()
                        .justify_end()
                        .items_center()
                        .gap_n(space::_8)
                        .child(cell_mono_chip(
                            None,
                            "settings-unsupported-address-text",
                            address.clone().unwrap_or_else(|| "—".into()),
                            address.is_none(),
                            cx,
                        ))
                        .child(cell_button_box(
                            "settings-unsupported-copy-address",
                            Button::new("settings-unsupported-copy-address")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(Icon::Copy)
                                .label(tr(lang, "proxy.copy_address"))
                                .disabled(address_disabled)
                                .on_click(move |_, window, cx| {
                                    if let Some(addr) = address.clone() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(addr));
                                        window.push_notification(
                                            Notification::success(tr(
                                                lang,
                                                "proxy.address_copied",
                                            )),
                                            cx,
                                        );
                                    }
                                }),
                        )),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_n(space::_8)
                .child(
                    div()
                        .flex_shrink_0()
                        .type_style(ts::LABEL)
                        .muted_fg(cx)
                        .child(tr(lang, "proxy.unsupported_desktop.command_label")),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .max_w_full()
                        .flex_wrap()
                        .justify_end()
                        .items_center()
                        .gap_n(space::_8)
                        .child(cell_mono_path_chip(
                            None,
                            "settings-unsupported-command-text",
                            proxy_env
                                .clone()
                                .unwrap_or_else(|| tr(lang, "proxy_env.unavailable").into()),
                            proxy_env.is_none(),
                            360.,
                            cx,
                        ))
                        .child(cell_button_box(
                            "settings-unsupported-copy-env",
                            Button::new("settings-unsupported-copy-env")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(Icon::Copy)
                                .label(tr(lang, "proxy.unsupported_desktop.copy_command"))
                                .disabled(env_disabled)
                                .on_click(move |_, window, cx| {
                                    if let Some(cmd) = proxy_env.clone() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                                        window.push_notification(
                                            Notification::success(tr(lang, "proxy_env.copied")),
                                            cx,
                                        );
                                    }
                                }),
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(line::HAIRLINE))
                .bg(ink_alpha(c::WARNING, if dark { 0.22 } else { 0.16 }, cx))
                .flex_shrink_0(),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_n(space::_8)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_style(ts::NOTE)
                        .muted_fg(cx)
                        .child(tr(lang, "proxy.unsupported_desktop.tun_guidance")),
                )
                .child(tun_action),
        )
        .squircle_look(
            radius::CARD,
            Look::new().fill(ink_alpha(c::WARNING, if dark { 0.12 } else { 0.08 }, cx)),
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
        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            let scroll_handle = window
                .use_keyed_state("system-proxy-dialog-scroll-handle", cx, |_, _| {
                    ScrollHandle::new()
                })
                .read(cx)
                .clone();
            let popover_bg = ink(c::POPOVER, cx);
            let muted_bg = ink(c::MUTED, cx);
            let status_fg = ink(c::FOREGROUND, cx);
            let status_text = if status.starts_with("PAC") {
                crate::cell_bridge::fade_text_tail(status.clone(), ts::BASE, false, status_fg, cx)
            } else {
                crate::cell_bridge::fade_text(status.clone(), ts::BASE, false, status_fg, cx)
            };
            let state = draft.read(cx);
            let mut content = v_form()
                .pl_n(space::_4)
                .pr_n(space::_20)
                .pt_n(space::_2)
                .pb_n(space::_6)
                .child(
                    h_flex()
                        .debug_selector(|| "proxy-status-banner".into())
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .pxy(space::_12, space::_8)
                        .min_h(px(44.))
                        .mb_n(space::_8)
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(status_text)
                                .when(copy_address.is_some(), |slot| {
                                    slot.child(crate::cell_bridge::fade_end(muted_bg))
                                }),
                        )
                        .when_some(copy_address.clone(), |row, address| {
                            row.child(cell_button_tip(
                                "proxy-copy-status-address-tip",
                                Some("proxy-copy-status-address"),
                                tr(lang, "proxy.copy_address"),
                                Button::new("proxy-copy-status-address")
                                    .variant(ButtonVariant::Icon)
                                    .icon(Icon::Copy)
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            address.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(lang, "proxy.address_copied")),
                                            cx,
                                        );
                                    }),
                            ))
                        })
                        .squircle_look(radius::CARD, Look::new().fill(muted_bg)),
                )
                .child(
                    field()
                        .label(tr(lang, "proxy.host"))
                        .child(CellInput::new(&state.host).size(ControlSize::Small)),
                );
            for (id, key, value) in [
                ("proxy-pac-mode", "proxy.pac_mode", state.settings.pac_mode),
                ("proxy-guard", "proxy.guard", state.settings.guard_enabled),
            ] {
                let draft = draft.clone();
                content = content.child(
                    field().label(tr(lang, key)).child(
                        h_flex().justify_end().child(cell_switch_box(
                            id,
                            Switch::new(id, value)
                                .size(SwitchSize::Small)
                                .on_change(move |checked, _, cx| {
                                    draft.update(cx, |draft, cx| {
                                        if id == "proxy-pac-mode" {
                                            draft.settings.pac_mode = checked;
                                        } else {
                                            draft.settings.guard_enabled = checked;
                                        }
                                        cx.notify();
                                    })
                                }),
                        )),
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
                            .gap_n(space::_8)
                            .child(div().w(px(96.)).child(
                                CellInput::new(&state.interval)
                                    .size(ControlSize::Small)
                                    .disabled(!state.settings.guard_enabled),
                            ))
                            .child(
                                div()
                                    .type_style(ts::BASE)
                                    .muted_fg(cx)
                                    .child(tr(lang, "proxy.seconds")),
                            ),
                    ),
            );
            if !state.settings.pac_mode {
                let default_bypass_draft = draft.clone();
                content = content.child(
                    field().label(tr(lang, "proxy.default_bypass")).child(
                        h_flex().justify_end().child(cell_switch_box(
                            "proxy-default-bypass",
                            Switch::new("proxy-default-bypass", state.settings.use_default_bypass)
                                .size(SwitchSize::Small)
                                .on_change(move |checked, _, cx| {
                                    default_bypass_draft.update(cx, |draft, cx| {
                                        draft.settings.use_default_bypass = checked;
                                        cx.notify();
                                    });
                                }),
                        )),
                    ),
                );
                if state.settings.use_default_bypass {
                    content = content.child(
                        v_flex()
                            .debug_selector(|| "proxy-default-bypass-preview".into())
                            .gap_n(space::_8)
                            .pxy(space::_12, space::_10)
                            .mb_n(space::_4)
                            .child(
                                div()
                                    .type_style(ts::LABEL)
                                    .muted_fg(cx)
                                    .child(tr(lang, "proxy.default_bypass.caption")),
                            )
                            .child(h_flex().gap_n(space::_6).flex_wrap().children(
                                crate::domain::DEFAULT_PROXY_BYPASS.iter().map(|domain| {
                                    Badge::new(*domain).variant(BadgeVariant::Secondary)
                                }),
                            ))
                            .squircle_look(radius::CARD, Look::new().fill(ink(c::MUTED, cx))),
                    );
                }
                let validate_bypass_draft = draft.clone();
                content = content.child(
                    field().label(tr(lang, "proxy.validate_bypass")).child(
                        h_flex().justify_end().child(cell_switch_box(
                            "proxy-validate-bypass",
                            Switch::new("proxy-validate-bypass", state.settings.validate_bypass)
                                .size(SwitchSize::Small)
                                .on_change(move |checked, _, cx| {
                                    validate_bypass_draft.update(cx, |draft, cx| {
                                        draft.settings.validate_bypass = checked;
                                        cx.notify();
                                    });
                                }),
                        )),
                    ),
                );
                content = content
                    .child(
                        div()
                            .py_n(space::_8)
                            .type_style(ts::BASE)
                            .fg(cx)
                            .child(tr(lang, "proxy.bypass")),
                    )
                    .child(
                        div()
                            .debug_selector(|| "proxy-bypass-editor".into())
                            .child(Textarea::new(&state.bypass).h(px(100.))),
                    )
                    .child(
                        div()
                            .pt_n(space::_8)
                            .type_style(ts::NOTE)
                            .muted_fg(cx)
                            .child(tr(lang, "proxy.bypass.help")),
                    );
            } else {
                content = content
                    .child(
                        div()
                            .py_n(space::_8)
                            .type_style(ts::BASE)
                            .fg(cx)
                            .child(tr(lang, "proxy.pac_script")),
                    )
                    .child(Textarea::new(&state.pac).h(px(160.)))
                    .child(
                        div()
                            .pt_n(space::_8)
                            .type_style(ts::NOTE)
                            .muted_fg(cx)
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
                .child(ScrollEdgeOverlay::new(
                    div()
                        .relative()
                        .w_full()
                        .h(px(420.))
                        .min_h_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("system-proxy-dialog-scroll")
                                .debug_selector(|| "system-proxy-dialog-scroll".into())
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&scroll_handle)
                                .child(content),
                        )
                        .vertical_scrollbar(&scroll_handle),
                    scroll_handle,
                    ScrollEdgeMode::ListRims(popover_bg),
                ))
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_n(space::_8)
                        .child(
                            Button::new("proxy-dialog-cancel")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "common.cancel"))
                                .on_click(move |_, window, cx| {
                                    cancel_owner
                                        .update(cx, |this, _| this.pending_proxy_settings = None);
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(cell_button_box(
                            "proxy-dialog-save",
                            Button::new("proxy-dialog-save")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "common.save"))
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
                        )),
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
