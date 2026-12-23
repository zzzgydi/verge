mod dialogs;
use super::components::{SettingsSection, field, v_form};
use crate::{
    domain::{CoreNetworkSettings, RuntimeSettings},
    format,
    i18n::tr,
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    switch::Switch,
};
use gpui_kit::*;

pub(crate) struct NetworkForm {
    port: Entity<InputState>,
    applied_port: Option<u16>,
    pub(crate) pending_dialog: Option<(u64, FocusHandle)>,
}
impl NetworkForm {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            port: cx.new(|cx| InputState::new(window, cx).placeholder("7897")),
            applied_port: None,
            pending_dialog: None,
        }
    }
    pub fn cancel_pending(&mut self) {
        self.pending_dialog = None;
    }

    pub fn sync(
        &mut self,
        settings: Option<&CoreNetworkSettings>,
        _revision: u64,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(settings) = settings
            && self.applied_port != Some(settings.mixed_port)
        {
            let clean = self
                .applied_port
                .is_none_or(|port| self.port.read(cx).value().as_str() == port.to_string());
            if clean {
                self.port.update(cx, |input, cx| {
                    input.set_value(settings.mixed_port.to_string(), window, cx)
                });
            }
            self.applied_port = Some(settings.mixed_port);
        }
    }
}

pub(crate) fn resolve_proxy_env_command(
    runtime_settings: Option<&RuntimeSettings>,
) -> Option<String> {
    runtime_settings.and_then(format::proxy_env_command_for_runtime)
}

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let mut section = SettingsSection::new()
        .id("settings-network")
        .title(tr(lang, "settings.group.network"));
    let Some(settings) = view.state.core_network_settings.clone() else {
        return section
            .child(super::super::skeleton_rows(4))
            .into_any_element();
    };
    let busy = view.is_pending(&["core_network_write"]);
    let mut rows = v_form();
    for (id, title, description, value) in [
        (
            "allow-lan",
            "network.lan",
            "network.lan.desc",
            settings.allow_lan,
        ),
        ("ipv6", "IPv6", "network.ipv6.desc", settings.ipv6),
        (
            "unified-delay",
            "network.delay",
            "network.delay.desc",
            settings.unified_delay,
        ),
    ] {
        rows = rows.child(
            field()
                .label(if title == "IPv6" {
                    title
                } else {
                    tr(lang, title)
                })
                .description(tr(lang, description))
                .child(
                    h_flex().justify_end().child(
                        Switch::new(id)
                            .accessibility_label(if title == "IPv6" {
                                title
                            } else {
                                tr(lang, title)
                            })
                            .checked(value)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(mut settings) = this.state.core_network_settings.clone()
                                {
                                    match id {
                                        "allow-lan" => settings.allow_lan = *checked,
                                        "ipv6" => settings.ipv6 = *checked,
                                        _ => settings.unified_delay = *checked,
                                    }
                                    this.dispatch(
                                        UiAction::UpdateCoreNetworkSettings(settings),
                                        cx,
                                    );
                                }
                            })),
                    ),
                ),
        );
    }
    rows = rows.child(
        field()
            .label(tr(lang, "network.dns"))
            .description(tr(lang, "network.dns.desc"))
            .child(
                h_flex()
                    .justify_end()
                    .gap_3()
                    .child(
                        Button::new("dns-options")
                            .accessibility_label(tr(lang, "network.dns.title"))
                            .tooltip(tr(lang, "network.dns.title"))
                            .icon(IconName::Settings)
                            .ghost()
                            .small()
                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_core_network_dialog(true, window, cx)
                            })),
                    )
                    .child(
                        Switch::new("dns-override")
                            .accessibility_label(tr(lang, "network.dns"))
                            .checked(settings.dns_override)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(mut settings) = this.state.core_network_settings.clone()
                                {
                                    settings.dns_override = *checked;
                                    this.dispatch(
                                        UiAction::UpdateCoreNetworkSettings(settings),
                                        cx,
                                    );
                                }
                            })),
                    ),
            ),
    );
    let owner = cx.entity();
    rows = rows.child(
        field().label(tr(lang, "network.log")).child(
            h_flex().justify_end().child(
                Button::new("core-log-level")
                    .small()
                    .h(px(crate::appearance::metrics::CONTROL))
                    .label(settings.log_level.clone())
                    .icon(IconName::ChevronDown)
                    .outline()
                    .disabled(busy)
                    .dropdown_menu(move |menu, _, _| {
                        let mut menu = menu;
                        for level in ["silent", "error", "warning", "info", "debug"] {
                            let owner = owner.clone();
                            menu =
                                menu.item(PopupMenuItem::new(level).on_click(move |_, _, cx| {
                                    owner.update(cx, |this, cx| {
                                        if let Some(mut settings) =
                                            this.state.core_network_settings.clone()
                                        {
                                            settings.log_level = level.into();
                                            this.dispatch(
                                                UiAction::UpdateCoreNetworkSettings(settings),
                                                cx,
                                            );
                                        }
                                    });
                                }));
                        }
                        menu
                    }),
            ),
        ),
    );
    let proxy_env = resolve_proxy_env_command(view.state.runtime_settings.as_ref());
    let proxy_env_tooltip = proxy_env
        .clone()
        .unwrap_or_else(|| tr(lang, "proxy_env.unavailable").to_owned());
    let copy_env_disabled = busy || proxy_env.is_none();
    rows = rows.child(
        field()
            .label(tr(lang, "network.port"))
            .description(tr(lang, "network.port.desc"))
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(84.))
                            .flex_shrink_0()
                            .child(Input::new(&view.network_form.port).disabled(busy)),
                    )
                    .child(
                        Button::new("save-core-port")
                            .small()
                            .h(px(crate::appearance::metrics::CONTROL))
                            .label(tr(lang, "common.save"))
                            .outline()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let value = this.network_form.port.read(cx).value();
                                match value.trim().parse::<u16>().ok().filter(|p| *p > 0) {
                                    Some(port) => {
                                        if let Some(mut settings) =
                                            this.state.core_network_settings.clone()
                                        {
                                            settings.mixed_port = port;
                                            match settings.validate() {
                                                Ok(()) => this.dispatch(
                                                    UiAction::UpdateCoreNetworkSettings(settings),
                                                    cx,
                                                ),
                                                Err(error) => window.push_notification(
                                                    Notification::error(error.message),
                                                    cx,
                                                ),
                                            }
                                        }
                                    }
                                    None => window.push_notification(
                                        Notification::error(tr(
                                            this.lang(),
                                            "network.port.invalid",
                                        )),
                                        cx,
                                    ),
                                }
                            })),
                    )
                    .child(
                        Button::new("copy-proxy-env")
                            .debug_selector(|| "copy-proxy-env".to_string())
                            .small()
                            .h(px(crate::appearance::metrics::CONTROL))
                            .icon(IconName::Copy)
                            .label(tr(lang, "proxy_env.copy"))
                            .accessibility_label(tr(lang, "proxy_env.copy"))
                            .tooltip(proxy_env_tooltip)
                            .outline()
                            .disabled(copy_env_disabled)
                            .on_click(move |_, window, cx| {
                                if let Some(command) = proxy_env.clone() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(command));
                                    window.push_notification(
                                        Notification::success(tr(lang, "proxy_env.copied")),
                                        cx,
                                    );
                                }
                            }),
                    ),
            ),
    );
    let controller = settings.external_controller;
    rows = rows.child(
        field()
            .label(tr(lang, "network.controller"))
            .description(tr(lang, "network.controller.desc"))
            .child(
                h_flex().justify_end().child(
                    Button::new("external-controller-options")
                        .small()
                        .h(px(crate::appearance::metrics::CONTROL))
                        .label(if controller.enabled {
                            controller.address
                        } else {
                            tr(lang, "network.disabled").into()
                        })
                        .icon(IconName::ChevronRight)
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_core_network_dialog(false, window, cx)
                        })),
                ),
            ),
    );
    if let Some(network) = &view.state.network_settings {
        rows = rows.child(
            field()
                .label(tr(lang, "settings.network.tun"))
                .description(tr(lang, "settings.network.tun.desc"))
                .child(
                    h_flex().justify_end().child(
                        Switch::new("switch-tun")
                            .accessibility_label(tr(lang, "settings.network.tun"))
                            .checked(network.tun_enabled)
                            .disabled(
                                crate::identity::AppChannel::current().is_dev()
                                    || busy
                                    || view.is_pending(&["network_settings_write"]),
                            )
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(mut settings) = this.state.network_settings.clone() {
                                    settings.tun_enabled = *checked;
                                    this.dispatch(UiAction::UpdateNetworkSettings(settings), cx);
                                }
                            })),
                    ),
                ),
        );
    }
    section = section.child(rows);
    section.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::resolve_proxy_env_command;
    use crate::domain::{ProxyEndpoint, RuntimeSettings};

    #[test]
    fn resolves_split_http_and_socks_endpoints_without_mixed_port() {
        let runtime = RuntimeSettings {
            system_proxy_services: vec!["Wi-Fi".into()],
            system_proxy_endpoint: ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 7890,
            },
            system_proxy_socks_endpoint: Some(ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 7891,
            }),
            system_proxy_unified: false,
        };
        assert!(!runtime.supports_system_proxy());
        assert_eq!(
            resolve_proxy_env_command(Some(&runtime)).as_deref(),
            Some(
                "export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890 all_proxy=socks5://127.0.0.1:7891"
            )
        );
    }

    #[test]
    fn resolves_socks_only_and_disables_when_runtime_endpoints_missing() {
        let socks_only = RuntimeSettings {
            system_proxy_services: vec!["Wi-Fi".into()],
            system_proxy_endpoint: ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 0,
            },
            system_proxy_socks_endpoint: Some(ProxyEndpoint {
                host: "::1".into(),
                port: 7891,
            }),
            system_proxy_unified: false,
        };
        assert!(!socks_only.supports_system_proxy());
        assert_eq!(
            resolve_proxy_env_command(Some(&socks_only)).as_deref(),
            Some("export all_proxy=socks5://[::1]:7891")
        );
        assert_eq!(resolve_proxy_env_command(None), None);
    }
}
