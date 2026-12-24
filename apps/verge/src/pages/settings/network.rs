mod dialogs;
use super::components::{SettingsSection, field, v_form};
use crate::{
    domain::{CoreNetworkSettings, HelperStatus, RuntimeSettings},
    format,
    i18n::tr,
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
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

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> SettingsSection {
    let lang = view.lang();
    let mut section = SettingsSection::new()
        .id("settings-network")
        .category(tr(lang, "settings.group.network"))
        .title(tr(lang, "settings.group.network"))
        .subtitle(tr(lang, "settings.group.network.desc"));
    let Some(settings) = view.state.core_network_settings.clone() else {
        return section
            .row(super::system_proxy::render_row(view, cx))
            .notice(super::super::skeleton_rows(4));
    };
    let busy = view.is_pending(&["core_network_write"]);
    let proxy_env = resolve_proxy_env_command(view.state.runtime_settings.as_ref());
    let proxy_env_tooltip = if proxy_env.is_some() {
        tr(lang, "proxy_env.copy")
    } else {
        tr(lang, "proxy_env.unavailable")
    };
    let copy_env_disabled = busy || proxy_env.is_none();
    section = section.row(
        field()
            .debug_id("settings-network-port")
            .label(tr(lang, "network.port"))
            .description(tr(lang, "network.port.desc"))
            .keywords(&[
                "port",
                "mixed-port",
                "http",
                "socks",
                "env",
                "端口",
                "环境变量",
            ])
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("copy-proxy-env")
                            .debug_selector(|| "copy-proxy-env".to_string())
                            .small()
                            .w(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                            .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                            .icon(IconName::Copy)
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
                    )
                    .child(div().w(px(84.)).flex_shrink_0().child(gpui_kit::Styled::h(
                        Input::new(&view.network_form.port).small().disabled(busy),
                        px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT),
                    )))
                    .child(
                        Button::new("save-core-port")
                            .small()
                            .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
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
                    ),
            ),
    );
    section = section.row(super::system_proxy::render_row(view, cx));
    if let Some(network) = &view.state.network_settings {
        let dev = crate::identity::AppChannel::current().is_dev();
        let helper_status = view.state.helper_status.as_ref();
        let helper_busy = view.is_pending(&["helper_write"]);
        let tun_busy = busy || view.is_pending(&["network_settings_write"]);
        let system_proxy_enabled = view.state.system_proxy_enabled();
        let (description, helper_action): (&'static str, Option<(&'static str, &'static str)>) =
            if dev {
                (tr(lang, "dev.system_read_only"), None)
            } else {
                match helper_status {
                    Some(HelperStatus::NotInstalled) => (
                        tr(lang, "settings.network.tun.helper_not_installed"),
                        Some((
                            "network-install-helper",
                            "settings.network.tun.install_helper",
                        )),
                    ),
                    Some(HelperStatus::Incompatible { .. }) => (
                        tr(lang, "settings.network.tun.helper_incompatible"),
                        Some((
                            "network-repair-helper",
                            "settings.network.tun.repair_helper",
                        )),
                    ),
                    _ if network.tun_enabled && system_proxy_enabled => {
                        (tr(lang, "settings.network.tun.system_proxy_overlap"), None)
                    }
                    _ => (tr(lang, "settings.network.tun.desc"), None),
                }
            };
        let mut control = h_flex().justify_end().items_center().gap_2();
        if let Some((button_id, label_key)) = helper_action {
            control = control.child(
                Button::new(button_id)
                    .debug_selector(move || button_id.to_owned())
                    .label(tr(lang, label_key))
                    .small()
                    .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                    .outline()
                    .loading(helper_busy)
                    .disabled(busy || helper_busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dispatch(UiAction::InstallHelper, cx);
                    })),
            );
        }
        if helper_action.is_none() || network.tun_enabled {
            control = control.child(
                div().debug_selector(|| "switch-tun".into()).child(
                    Switch::new("switch-tun")
                        .accessibility_label(tr(lang, "settings.network.tun"))
                        .checked(network.tun_enabled)
                        .disabled(dev || tun_busy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            if let Some(mut settings) = this.state.network_settings.clone() {
                                settings.tun_enabled = *checked;
                                this.dispatch(UiAction::UpdateNetworkSettings(settings), cx);
                            }
                        })),
                ),
            );
        }
        section = section.row(
            field()
                .debug_id("settings-network-tun")
                .label(tr(lang, "settings.network.tun"))
                .description(description)
                .keywords(&["tun", "helper", "vpn", "虚拟网卡"])
                .child(control),
        );
    }
    for (id, title, description, keywords, value) in [
        (
            "allow-lan",
            "network.lan",
            "network.lan.desc",
            &["lan", "allow-lan", "局域网"][..],
            settings.allow_lan,
        ),
        (
            "ipv6",
            "IPv6",
            "network.ipv6.desc",
            &["ipv6"][..],
            settings.ipv6,
        ),
        (
            "unified-delay",
            "network.delay",
            "network.delay.desc",
            &["delay", "latency", "延迟"][..],
            settings.unified_delay,
        ),
    ] {
        section = section.row(
            field()
                .label(if title == "IPv6" {
                    title
                } else {
                    tr(lang, title)
                })
                .description(tr(lang, description))
                .keywords(keywords)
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
    section = section.row(
        field()
            .debug_id("settings-network-dns")
            .label(tr(lang, "network.dns"))
            .description(tr(lang, "network.dns.desc"))
            .keywords(&["dns", "override", "解析"])
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("dns-options")
                            .accessibility_label(tr(lang, "network.dns.title"))
                            .tooltip(tr(lang, "network.dns.title"))
                            .icon(IconName::Settings)
                            .ghost()
                            .small()
                            .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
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
    let current_log_level = settings.log_level.clone();
    section = section.row(
        field()
            .label(tr(lang, "network.log"))
            .keywords(&["log", "level", "日志"])
            .child(
                h_flex().justify_end().child(
                    Button::new("core-log-level")
                        .small()
                        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .dropdown_caret(true)
                        .label(settings.log_level.clone())
                        .disabled(busy)
                        .dropdown_menu(move |menu, _, _| {
                            let mut menu = menu;
                            for level in ["silent", "error", "warning", "info", "debug"] {
                                let owner = owner.clone();
                                let checked = current_log_level == level;
                                menu =
                                    menu.item(PopupMenuItem::new(level).checked(checked).on_click(
                                        move |_, _, cx| {
                                            owner.update(cx, |this, cx| {
                                                if let Some(mut settings) =
                                                    this.state.core_network_settings.clone()
                                                {
                                                    settings.log_level = level.into();
                                                    this.dispatch(
                                                        UiAction::UpdateCoreNetworkSettings(
                                                            settings,
                                                        ),
                                                        cx,
                                                    );
                                                }
                                            });
                                        },
                                    ));
                            }
                            menu
                        }),
                ),
            ),
    );
    let controller = settings.external_controller;
    let controller_label = if controller.enabled {
        controller.address
    } else {
        tr(lang, "network.disabled").to_owned()
    };
    section = section.row(
        field()
            .label(tr(lang, "network.controller"))
            .description(tr(lang, "network.controller.desc"))
            .keywords(&["controller", "api", "secret", "控制器"])
            .child(
                h_flex().justify_end().child(
                    Button::new("external-controller-options")
                        .small()
                        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                        .accessibility_label(controller_label.clone())
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(controller_label)
                                .child(Icon::new(IconName::ChevronRight).xsmall()),
                        )
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_core_network_dialog(false, window, cx)
                        })),
                ),
            ),
    );
    section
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
