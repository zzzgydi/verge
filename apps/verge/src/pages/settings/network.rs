mod dialogs;
use super::components::{
    SettingRow, SettingsSection, field, segmented_group, segmented_option, v_form,
};
use crate::{
    domain::{CoreNetworkSettings, HelperStatus, QuicPolicy, RuntimeSettings},
    format,
    i18n::{self, Lang, tr},
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState, NumberInput},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    switch::Switch,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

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

pub(crate) fn proxy_env_copy_hint(lang: Lang) -> &'static str {
    if cfg!(windows) {
        tr(lang, "proxy_env.copy_windows")
    } else {
        tr(lang, "proxy_env.copy")
    }
}

pub(crate) fn copy_proxy_env(
    view: &mut MainView,
    event: &ClickEvent,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let Some(runtime) = view.state.runtime_settings.as_ref() else {
        return;
    };
    if let Some(command) = format::proxy_env_command_for_click(runtime, event.modifiers().shift) {
        cx.write_to_clipboard(ClipboardItem::new_string(command));
        window.push_notification(
            Notification::success(tr(view.lang(), "proxy_env.copied")),
            cx,
        );
    }
}

fn is_benchmarking_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 198 && (b == 18 || b == 19)
}

fn is_usable_lan_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !is_benchmarking_ipv4(ip)
}

fn probe_local_ipv4(target: &str) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

fn detect_local_lan_ipv4() -> Option<Ipv4Addr> {
    let mut fallback = None;
    for target in [
        "8.8.8.8:80",
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
    ] {
        if let Some(ip) = probe_local_ipv4(target)
            && is_usable_lan_ipv4(ip)
        {
            if ip.is_private() {
                return Some(ip);
            }
            if fallback.is_none() {
                fallback = Some(ip);
            }
        }
    }
    fallback
}

fn format_lan_proxy_address(ip: Option<Ipv4Addr>, port: u16) -> String {
    let host = ip
        .filter(|ip| is_usable_lan_ipv4(*ip))
        .unwrap_or(Ipv4Addr::UNSPECIFIED);
    format!("{host}:{port}")
}

fn render_quic_policy_row(
    policy: QuicPolicy,
    busy: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingRow {
    let options = [QuicPolicy::Off, QuicPolicy::Smart, QuicPolicy::Always];
    let buttons = options.map(|value| {
        let (id, label, hint) = match value {
            QuicPolicy::Off => ("quic-off", "network.quic.off", "network.quic.off.desc"),
            QuicPolicy::Smart => (
                "quic-smart",
                "network.quic.smart",
                "network.quic.smart.desc",
            ),
            QuicPolicy::Always => (
                "quic-always",
                "network.quic.always",
                "network.quic.always.desc",
            ),
        };
        segmented_option(id, tr(lang, label), value == policy, cx)
            .debug_selector(move || id.into())
            .tooltip(tr(lang, hint))
            .disabled(busy)
            .when(!busy, |b| b.cursor_pointer())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(mut next) = this.state.core_network_settings.clone()
                    && next.quic_policy != value
                    && !this.is_pending(&["core_network_write"])
                {
                    next.quic_policy = value;
                    this.dispatch(UiAction::UpdateCoreNetworkSettings(next), cx);
                }
            }))
    });
    field()
        .debug_id("settings-network-quic")
        .label(tr(lang, "network.quic"))
        .description(tr(lang, "network.quic.desc"))
        .keywords(&["quic", "http/3", "http3", "udp", "443", "拦截"])
        .child(segmented_group(cx).flex_shrink_0().children(buttons))
}

fn render_log_limit_row(view: &MainView, lang: Lang) -> SettingRow {
    field()
        .debug_id("settings-network-log-limit")
        .label(tr(lang, "settings.log_limit"))
        .description(tr(lang, "settings.log_limit.desc"))
        .keywords(&["log", "buffer", "limit", "日志", "缓冲"])
        .child(
            h_flex()
                .w(px(112.))
                .flex_shrink_0()
                .debug_selector(|| "settings-log-limit".into())
                .child(gpui_kit::Styled::h(
                    NumberInput::new(&view.log_limit).small(),
                    px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT),
                )),
        )
}

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> SettingsSection {
    let lang = view.lang();
    let mut section = SettingsSection::new()
        .id("settings-network")
        .category(tr(lang, "settings.group.network"))
        .title(tr(lang, "settings.group.network"))
        .subtitle(tr(lang, "settings.group.network.desc"));
    let Some(settings) = view.state.core_network_settings.clone() else {
        section = section.row(super::system_proxy::render_row(view, cx));
        if !view.state.desktop_capabilities.system_proxy_supported {
            section = section.notice(super::system_proxy::render_unsupported_desktop_card(view, cx));
        }
        return section
            .row(render_log_limit_row(view, lang))
            .notice(super::super::skeleton_rows(4));
    };
    let busy = view.is_pending(&["core_network_write"]);
    let proxy_env = resolve_proxy_env_command(view.state.runtime_settings.as_ref());
    let proxy_env_tooltip = if proxy_env.is_some() {
        proxy_env_copy_hint(lang)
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
                            .accessibility_label(proxy_env_copy_hint(lang))
                            .tooltip(proxy_env_tooltip)
                            .outline()
                            .disabled(copy_env_disabled)
                            .when(!copy_env_disabled, |b| b.cursor_pointer())
                            .on_click(cx.listener(copy_proxy_env)),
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
                            .when(!busy, |b| b.cursor_pointer())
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
    if !view.state.desktop_capabilities.system_proxy_supported {
        section = section.notice(super::system_proxy::render_unsupported_desktop_card(view, cx));
    }
    if let Some(network) = &view.state.network_settings {
        let dev = crate::identity::AppChannel::current().is_dev();
        let helper_status = view.state.helper_status.as_ref();
        let helper_busy = view.is_pending(&["helper_write"]);
        let tun_busy = busy || view.is_pending(&["network_settings_write"]);
        let system_proxy_enabled = view.state.system_proxy_enabled();
        let (description, helper_action, blocks_tun): (
            String,
            Option<(&'static str, &'static str)>,
            bool,
        ) = if dev {
            (tr(lang, "dev.system_read_only").to_owned(), None, false)
        } else {
            match helper_status {
                Some(HelperStatus::NotInstalled) => (
                    tr(lang, "settings.network.tun.helper_not_installed").to_owned(),
                    Some((
                        "network-install-helper",
                        "settings.network.tun.install_helper",
                    )),
                    true,
                ),
                Some(HelperStatus::Incompatible {
                    reason, message, ..
                }) => (
                    i18n::fmt_tun_helper_incompatible(lang, *reason, message),
                    Some((
                        "network-repair-helper",
                        "settings.network.tun.repair_helper",
                    )),
                    true,
                ),
                Some(HelperStatus::Ready {
                    upgrade_available: true,
                    helper_version,
                    bundled_version,
                    ..
                }) => (
                    if network.tun_enabled && system_proxy_enabled {
                        tr(lang, "settings.network.tun.system_proxy_overlap").to_owned()
                    } else {
                        i18n::fmt_tun_helper_upgrade(
                            lang,
                            helper_version.as_deref(),
                            bundled_version.as_deref(),
                        )
                    },
                    Some((
                        "network-upgrade-helper",
                        "settings.network.tun.upgrade_helper",
                    )),
                    false,
                ),
                _ if network.tun_enabled && system_proxy_enabled => (
                    tr(lang, "settings.network.tun.system_proxy_overlap").to_owned(),
                    None,
                    false,
                ),
                _ => (
                    tr(lang, "settings.network.tun.desc").to_owned(),
                    None,
                    false,
                ),
            }
        };
        let mut control = h_flex().justify_end().items_center().gap_3().child(
            Button::new("settings-tun-configure")
                .debug_selector(|| "settings-tun-configure".into())
                .accessibility_label(tr(lang, "settings.network.tun.settings.title"))
                .tooltip(tr(lang, "settings.network.tun.settings.title"))
                .icon(IconName::Settings)
                .ghost()
                .small()
                .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
                .disabled(busy)
                .when(!busy, |b| b.cursor_pointer())
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_tun_settings_dialog(window, cx)),
                ),
        );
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
                    .when(!busy && !helper_busy, |b| b.cursor_pointer())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dispatch(UiAction::InstallHelper, cx);
                    })),
            );
        }
        if !blocks_tun || network.tun_enabled {
            control = control.child(
                div().debug_selector(|| "switch-tun".into()).child(
                    Switch::new("switch-tun")
                        .accessibility_label(tr(lang, "settings.network.tun"))
                        .checked(network.tun_enabled)
                        .disabled(dev || tun_busy)
                        .when(!dev && !tun_busy, |s| s.cursor_pointer())
                        .on_click(cx.listener(|this, checked: &bool, window, cx| {
                            this.request_tun_toggle(*checked, window, cx);
                        })),
                ),
            );
        }
        section = section.row(
            field()
                .debug_id("settings-network-tun")
                .label(tr(lang, "settings.network.tun"))
                .description(description)
                .keywords(&[
                    "tun",
                    "helper",
                    "vpn",
                    "stack",
                    "mtu",
                    "gso",
                    "dns-hijack",
                    "虚拟网卡",
                    "协议栈",
                    "路由",
                ])
                .child(control),
        );
    }
    if let Some(snapshot) = &view.state.application_settings
        && view
            .state
            .daemon_capabilities
            .iter()
            .any(|c| c == crate::ipc::protocol::TUN_STARTUP)
    {
        section = section.row(
            field()
                .label(tr(lang, "settings.network.tun.restore"))
                .description(tr(lang, "settings.network.tun.restore.desc"))
                .keywords(&["tun", "startup", "restore", "启动", "恢复"])
                .child(
                    Switch::new("restore-tun-on-startup")
                        .accessibility_label(tr(lang, "settings.network.tun.restore"))
                        .checked(snapshot.settings.restore_tun_on_startup)
                        .disabled(
                            crate::identity::AppChannel::current().is_dev()
                                || view.is_pending(&["application_settings_write"]),
                        )
                        .on_click(cx.listener(|this, enabled: &bool, _, cx| {
                            if let Some(snapshot) = &this.state.application_settings {
                                let mut settings = snapshot.settings.clone();
                                settings.restore_tun_on_startup = *enabled;
                                this.dispatch(UiAction::UpdateSettings(settings), cx);
                            }
                        })),
                ),
        );
    }
    if let Some(warning) = view.tun_dns_notice() {
        section = section.persistent_notice(
            div()
                .debug_selector(|| "tun-dns-warning".into())
                .p_3()
                .rounded_md()
                .bg(cx.theme().warning.opacity(0.1))
                .text_sm()
                .text_color(cx.theme().foreground)
                .child(warning),
        );
    }
    let mut lan_controls = h_flex().justify_end().items_center().gap_2();
    if settings.allow_lan {
        let lan_address = format_lan_proxy_address(detect_local_lan_ipv4(), settings.mixed_port);
        let copy_lan_address = lan_address.clone();
        let control_height = px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT);
        let mono = cx.theme().mono_font_family.clone();
        let pill_bg = cx.theme().muted;
        let pill_border = cx.theme().border.opacity(0.8);
        let pill_fg = cx.theme().foreground;
        lan_controls = lan_controls
            .child(
                div()
                    .debug_selector(|| "network-lan-address".into())
                    .min_w_0()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(pill_bg)
                    .border_1()
                    .border_color(pill_border)
                    .font_features(crate::appearance::tabular_nums())
                    .child(
                        crate::pages::selectable_text("network-lan-address-text", lan_address)
                            .font_family(mono)
                            .text_xs()
                            .text_color(pill_fg),
                    ),
            )
            .child(
                Button::new("copy-lan-address")
                    .debug_selector(|| "copy-lan-address".into())
                    .small()
                    .w(control_height)
                    .h(control_height)
                    .outline()
                    .cursor_pointer()
                    .icon(IconName::Copy)
                    .accessibility_label(tr(lang, "common.copy"))
                    .tooltip(tr(lang, "common.copy"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_lan_address.clone()));
                        window.push_notification(
                            Notification::success(tr(this.lang(), "common.copied")),
                            cx,
                        );
                    })),
            );
    }
    lan_controls = lan_controls.child(
        Switch::new("allow-lan")
            .accessibility_label(tr(lang, "network.lan"))
            .checked(settings.allow_lan)
            .disabled(busy)
            .when(!busy, |s| s.cursor_pointer())
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                if let Some(mut settings) = this.state.core_network_settings.clone() {
                    settings.allow_lan = *checked;
                    this.dispatch(UiAction::UpdateCoreNetworkSettings(settings), cx);
                }
            })),
    );
    section = section.row(
        field()
            .debug_id("settings-network-allow-lan")
            .label(tr(lang, "network.lan"))
            .description(tr(lang, "network.lan.desc"))
            .keywords(&["lan", "allow-lan", "ip", "局域网"])
            .child(lan_controls),
    );
    for (id, title, description, keywords, value) in [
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
                            .when(!busy, |s| s.cursor_pointer())
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(mut settings) = this.state.core_network_settings.clone()
                                {
                                    match id {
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
    section = section.row(render_quic_policy_row(settings.quic_policy, busy, lang, cx));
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
                            .when(!busy, |b| b.cursor_pointer())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_core_network_dialog(true, window, cx)
                            })),
                    )
                    .child(
                        Switch::new("dns-override")
                            .accessibility_label(tr(lang, "network.dns"))
                            .checked(settings.dns_override)
                            .disabled(busy)
                            .when(!busy, |s| s.cursor_pointer())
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
            .debug_id("settings-network-log-level")
            .label(tr(lang, "network.log"))
            .description(tr(lang, log_level_desc_key(&current_log_level)))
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
                        .when(!busy, |b| b.cursor_pointer())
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
    section = section.row(render_log_limit_row(view, lang));
    let controller = settings.external_controller;
    let controller_label = if controller.enabled {
        controller.address
    } else {
        tr(lang, "network.disabled").to_owned()
    };
    section = section.row(
        field()
            .debug_id("settings-network-controller")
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
                        .when(!busy, |b| b.cursor_pointer())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_core_network_dialog(false, window, cx)
                        })),
                ),
            ),
    );
    section
}

mod tun_dialog {
    use super::super::components::{field, segmented_group, segmented_option, v_form};
    use crate::{
        appearance::metrics,
        domain::{CoreNetworkSettings, HelperStatus},
        i18n::{self, Lang, tr},
        pages::components::status_pill,
        ui::UiAction,
        view::MainView,
    };
    use gpui_kit::component::{
        ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputState, Textarea, TextareaState},
        notification::Notification,
        scroll::ScrollableElement as _,
        switch::Switch,
        v_flex,
    };
    use gpui_kit::{prelude::FluentBuilder as _, *};

    struct TunSettingsDialog {
        settings: CoreNetworkSettings,
        mtu: Entity<InputState>,
        udp_timeout: Entity<InputState>,
        dns_hijack: Entity<TextareaState>,
    }

    pub(super) fn parse_dns_hijack_input(raw: &str) -> Vec<String> {
        raw.split([',', ';', '\n', '\r'])
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn helper_status_badge(status: Option<&HelperStatus>, lang: Lang, cx: &App) -> (Hsla, String) {
        match status {
            Some(HelperStatus::Ready {
                protocol_version,
                helper_version,
                bundled_version,
                upgrade_available,
            }) => (
                if *upgrade_available {
                    cx.theme().info
                } else {
                    cx.theme().success
                },
                i18n::fmt_helper_ready_status(
                    lang,
                    *protocol_version,
                    helper_version.as_deref(),
                    bundled_version.as_deref(),
                    *upgrade_available,
                ),
            ),
            Some(HelperStatus::Incompatible {
                reason, message, ..
            }) => (
                cx.theme().warning,
                i18n::fmt_helper_incompatible(lang, *reason, message),
            ),
            Some(HelperStatus::NotInstalled) => (
                cx.theme().muted_foreground,
                tr(lang, "settings.helper.not_installed").into(),
            ),
            None => (
                cx.theme().muted_foreground,
                tr(lang, "common.unknown").into(),
            ),
        }
    }

    impl MainView {
        pub(crate) fn open_tun_settings_dialog(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let Some(settings) = self.state.core_network_settings.clone() else {
                return;
            };
            self.network_form.pending_dialog = None;
            let lang = self.lang();
            let mtu = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(settings.tun.mtu.to_string())
                    .placeholder("9000")
            });
            let udp_timeout = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(settings.tun.udp_timeout.to_string())
                    .placeholder("300")
            });
            let dns_hijack = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(settings.tun.dns_hijack.join("\n"))
                    .placeholder("any:53\ntcp://any:53")
            });
            let draft = cx.new(|_| TunSettingsDialog {
                settings,
                mtu,
                udp_timeout,
                dns_hijack,
            });
            let owner = cx.entity();
            let observation = std::rc::Rc::new(cx.observe(&draft, |_, _, cx| cx.notify()));
            window.open_dialog(cx, move |dialog, _, cx| {
                let _observation = &observation;
                let (dev, helper_platform_supported, helper_status, helper_busy, save_busy) = {
                    let view = owner.read(cx);
                    (
                        crate::identity::AppChannel::current().is_dev(),
                        cfg!(any(
                            target_os = "macos",
                            target_os = "windows",
                            target_os = "linux"
                        )),
                        view.state.helper_status.clone(),
                        view.is_pending(&["helper_write"]),
                        view.is_pending(&["core_network_write"]),
                    )
                };
                let helper_installed = matches!(
                    helper_status,
                    Some(HelperStatus::Ready { .. } | HelperStatus::Incompatible { .. })
                );
                let helper_primary_action = match &helper_status {
                    Some(HelperStatus::NotInstalled) => Some("settings.network.tun.install_helper"),
                    Some(HelperStatus::Incompatible { .. }) => {
                        Some("settings.network.tun.repair_helper")
                    }
                    Some(HelperStatus::Ready {
                        upgrade_available: true,
                        ..
                    }) => Some("settings.network.tun.upgrade_helper"),
                    None => Some("settings.network.tun.helper.reinstall"),
                    Some(HelperStatus::Ready {
                        upgrade_available: false,
                        ..
                    }) => None,
                };
                let (badge_color, badge_label) =
                    helper_status_badge(helper_status.as_ref(), lang, cx);
                let helper_note = if dev {
                    tr(lang, "dev.system_read_only").to_owned()
                } else if !helper_platform_supported {
                    tr(lang, "settings.network.tun.helper.unsupported_platform").to_owned()
                } else {
                    match &helper_status {
                        Some(HelperStatus::Incompatible {
                            reason, message, ..
                        }) => i18n::fmt_tun_helper_incompatible(lang, *reason, message),
                        Some(HelperStatus::Ready {
                            upgrade_available: true,
                            bundled_version,
                            ..
                        }) => i18n::fmt_system_helper_upgrade_desc(
                            lang,
                            bundled_version.as_deref(),
                        ),
                        Some(HelperStatus::Ready { .. }) if cfg!(target_os = "macos") => {
                            tr(lang, "settings.network.tun.helper.macos_routes").to_owned()
                        }
                        _ => i18n::helper_platform_desc(lang).to_owned(),
                    }
                };

                let (
                    current_stack,
                    strict_route,
                    auto_detect_interface,
                    endpoint_independent_nat,
                    gso,
                    mtu_input,
                    udp_timeout_input,
                    dns_hijack_input,
                ) = {
                    let state = draft.read(cx);
                    (
                        state.settings.tun.stack_name(),
                        state.settings.tun.strict_route,
                        state.settings.tun.auto_detect_interface,
                        state.settings.tun.endpoint_independent_nat,
                        state.settings.tun.gso,
                        state.mtu.clone(),
                        state.udp_timeout.clone(),
                        state.dns_hijack.clone(),
                    )
                };

                let install_owner = owner.clone();
                let uninstall_owner = owner.clone();
                let helper_card = v_flex()
                    .debug_selector(|| "tun-dialog-helper-section".into())
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py(px(10.))
                    .mb_2()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .text_color(cx.theme().foreground)
                                            .child(tr(lang, "settings.system.helper")),
                                    )
                                    .child(status_pill(badge_color, badge_label, cx)),
                            )
                            .when(helper_platform_supported, |row| {
                                row.child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .when_some(helper_primary_action, |actions, label_key| {
                                            actions.child(
                                                Button::new("tun-dialog-install-helper")
                                                    .debug_selector(|| {
                                                        "tun-dialog-install-helper".into()
                                                    })
                                                    .label(tr(lang, label_key))
                                                    .small()
                                                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                                    .outline()
                                                    .loading(helper_busy)
                                                    .disabled(dev || helper_busy)
                                                    .when(!dev && !helper_busy, |b| {
                                                        b.cursor_pointer()
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        install_owner.update(cx, |this, cx| {
                                                            this.dispatch(
                                                                UiAction::InstallHelper,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                        })
                                        .when(!dev && helper_installed, |actions| {
                                            actions.child(
                                                Button::new("tun-dialog-uninstall-helper")
                                                    .debug_selector(|| {
                                                        "tun-dialog-uninstall-helper".into()
                                                    })
                                                    .label(tr(
                                                        lang,
                                                        "settings.network.tun.helper.uninstall",
                                                    ))
                                                    .small()
                                                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                                    .outline()
                                                    .danger()
                                                    .loading(helper_busy)
                                                    .disabled(helper_busy)
                                                    .when(!helper_busy, |b| b.cursor_pointer())
                                                    .on_click(move |_, window, cx| {
                                                        uninstall_owner.update(cx, |this, cx| {
                                                            this.confirm_uninstall_helper(
                                                                window, cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(helper_note),
                    );

                let stack_control = segmented_group(cx)
                    .id("tun-stack-group")
                    .debug_selector(|| "tun-stack-group".into())
                    .flex_shrink_0()
                    .children(
                        [
                            (
                                "tun-stack-mixed",
                                "mixed",
                                "settings.network.tun.stack.mixed",
                            ),
                            (
                                "tun-stack-system",
                                "system",
                                "settings.network.tun.stack.system",
                            ),
                            (
                                "tun-stack-gvisor",
                                "gvisor",
                                "settings.network.tun.stack.gvisor",
                            ),
                        ]
                        .map(|(id, stack_name, label_key)| {
                            let stack_draft = draft.clone();
                            let active = current_stack == stack_name;
                            segmented_option(id, tr(lang, label_key), active, cx)
                                .debug_selector(move || id.into())
                                .disabled(save_busy)
                                .when(!save_busy, |b| b.cursor_pointer())
                                .on_click(move |_, _, cx| {
                                    stack_draft.update(cx, |draft, cx| {
                                        draft.settings.tun.set_stack_name(stack_name);
                                        cx.notify();
                                    });
                                })
                        }),
                    );

                let mut content = v_form()
                    .pl(px(4.))
                    .pr(px(18.))
                    .pt(px(2.))
                    .pb(px(28.))
                    .child(helper_card)
                    .child(
                        field()
                            .label(tr(lang, "settings.network.tun.stack"))
                            .description(tr(lang, "settings.network.tun.stack.desc"))
                            .child(h_flex().justify_end().child(stack_control)),
                    )
                    .child(
                        field()
                            .label(tr(lang, "settings.network.tun.mtu"))
                            .description(tr(lang, "settings.network.tun.mtu.desc"))
                            .child(
                                h_flex().justify_end().items_center().child(
                                    div()
                                        .w(px(110.))
                                        .child(Input::new(&mtu_input).small().disabled(save_busy)),
                                ),
                            ),
                    );

                for (id, label_key, desc_key, checked) in [
                    (
                        "tun-dialog-strict-route",
                        "settings.network.tun.strict_route",
                        "settings.network.tun.strict_route.desc",
                        strict_route,
                    ),
                    (
                        "tun-dialog-auto-detect-interface",
                        "settings.network.tun.auto_detect_interface",
                        "settings.network.tun.auto_detect_interface.desc",
                        auto_detect_interface,
                    ),
                    (
                        "tun-dialog-endpoint-independent-nat",
                        "settings.network.tun.endpoint_independent_nat",
                        "settings.network.tun.endpoint_independent_nat.desc",
                        endpoint_independent_nat,
                    ),
                    (
                        "tun-dialog-gso",
                        "settings.network.tun.gso",
                        "settings.network.tun.gso.desc",
                        gso,
                    ),
                ] {
                    let toggle_draft = draft.clone();
                    content = content.child(
                        field()
                            .label(tr(lang, label_key))
                            .description(tr(lang, desc_key))
                            .child(
                                h_flex().justify_end().child(
                                    div().debug_selector(move || id.into()).child(
                                        Switch::new(id)
                                            .accessibility_label(tr(lang, label_key))
                                            .checked(checked)
                                            .disabled(save_busy)
                                            .when(!save_busy, |s| s.cursor_pointer())
                                            .on_click(move |value: &bool, _, cx| {
                                                toggle_draft.update(cx, |draft, cx| {
                                                    match id {
                                                        "tun-dialog-strict-route" => {
                                                            draft.settings.tun.strict_route =
                                                                *value;
                                                        }
                                                        "tun-dialog-auto-detect-interface" => {
                                                            draft
                                                                .settings
                                                                .tun
                                                                .auto_detect_interface = *value;
                                                        }
                                                        "tun-dialog-endpoint-independent-nat" => {
                                                            draft
                                                                .settings
                                                                .tun
                                                                .endpoint_independent_nat = *value;
                                                        }
                                                        _ => {
                                                            draft.settings.tun.gso = *value;
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                                ),
                            ),
                    );
                }

                content = content
                    .child(
                        field()
                            .label(tr(lang, "settings.network.tun.udp_timeout"))
                            .description(tr(lang, "settings.network.tun.udp_timeout.desc"))
                            .child(
                                h_flex()
                                    .justify_end()
                                    .items_center()
                                    .gap_2()
                                    .child(div().w(px(96.)).child(
                                        Input::new(&udp_timeout_input).small().disabled(save_busy),
                                    ))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(lang, "proxy.seconds")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .pt_2()
                            .pb_1()
                            .text_sm()
                            .font_medium()
                            .text_color(cx.theme().foreground)
                            .child(tr(lang, "settings.network.tun.dns_hijack")),
                    )
                    .child(
                        div()
                            .debug_selector(|| "tun-dns-hijack-editor".into())
                            .child(Textarea::new(&dns_hijack_input).h(px(96.))),
                    )
                    .child(
                        div()
                            .pt_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "settings.network.tun.dns_hijack.desc")),
                    );

                let save = draft.clone();
                let save_owner = owner.clone();
                let cancel_owner = owner.clone();
                let close_owner = owner.clone();
                dialog
                    .on_close(move |_, _, cx| {
                        close_owner.update(cx, |this, _| this.network_form.pending_dialog = None);
                    })
                    .title(tr(lang, "settings.network.tun.settings.title"))
                    .width(px(640.))
                    .child(
                        div()
                            .id("tun-settings-dialog-scroll")
                            .debug_selector(|| "tun-settings-dialog-scroll".into())
                            .h(px(480.))
                            .min_h_0()
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .id("tun-settings-dialog-scroll-body")
                                    .child(content),
                            ),
                    )
                    .footer(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("tun-dialog-cancel")
                                    .label(tr(lang, "common.cancel"))
                                    .cursor_pointer()
                                    .on_click(move |_, window, cx| {
                                        cancel_owner.update(cx, |this, _| {
                                            this.network_form.pending_dialog = None
                                        });
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("tun-dialog-save")
                                    .debug_selector(|| "tun-dialog-save".into())
                                    .label(tr(lang, "common.save"))
                                    .primary()
                                    .loading(save_busy)
                                    .disabled(save_busy)
                                    .when(!save_busy, |b| b.cursor_pointer())
                                    .on_click(move |_, window, cx| {
                                        let draft = save.read(cx);
                                        let mut tun = draft.settings.tun.clone();
                                        let Ok(mtu) =
                                            draft.mtu.read(cx).value().trim().parse::<u16>()
                                        else {
                                            window.push_notification(
                                                Notification::error(tr(
                                                    lang,
                                                    "settings.network.tun.mtu.invalid",
                                                )),
                                                cx,
                                            );
                                            return;
                                        };
                                        let Ok(udp_timeout) = draft
                                            .udp_timeout
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u32>()
                                        else {
                                            window.push_notification(
                                                Notification::error(tr(
                                                    lang,
                                                    "settings.network.tun.udp_timeout.invalid",
                                                )),
                                                cx,
                                            );
                                            return;
                                        };
                                        tun.mtu = mtu;
                                        tun.udp_timeout = udp_timeout;
                                        tun.dns_hijack = parse_dns_hijack_input(
                                            &draft.dns_hijack.read(cx).value(),
                                        );
                                        if let Err(error) = tun.validate() {
                                            window.push_notification(
                                                Notification::error(error.message),
                                                cx,
                                            );
                                            return;
                                        }
                                        save_owner.update(cx, |this, cx| {
                                            if this.is_pending(&["core_network_write"]) {
                                                return;
                                            }
                                            let Some(mut latest) =
                                                this.state.core_network_settings.clone()
                                            else {
                                                return;
                                            };
                                            if latest.tun == tun {
                                                window.close_dialog(cx);
                                                return;
                                            }
                                            latest.tun = tun;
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
            cx.notify();
        }
    }
}

fn log_level_desc_key(level: &str) -> &'static str {
    match level.trim().to_ascii_lowercase().as_str() {
        "silent" => "network.log_level.desc.silent",
        "error" => "network.log_level.desc.error",
        "warning" | "warn" => "network.log_level.desc.warning",
        "info" => "network.log_level.desc.info",
        "debug" => "network.log_level.desc.debug",
        _ => "network.log.desc",
    }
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
            Some(if cfg!(windows) {
                "$env:https_proxy='http://127.0.0.1:7890'; $env:http_proxy='http://127.0.0.1:7890'; $env:all_proxy='socks5://127.0.0.1:7891'"
            } else {
                "export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890 all_proxy=socks5://127.0.0.1:7891"
            })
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
            Some(if cfg!(windows) {
                "$env:all_proxy='socks5://[::1]:7891'"
            } else {
                "export all_proxy=socks5://[::1]:7891"
            })
        );
        assert_eq!(resolve_proxy_env_command(None), None);
    }

    #[test]
    fn parses_dns_hijack_entries_from_multiline_and_comma_input() {
        assert_eq!(
            super::tun_dialog::parse_dns_hijack_input(
                "any:53, tcp://any:53\n ; 198.18.0.2:53 \r\n"
            ),
            vec![
                "any:53".to_string(),
                "tcp://any:53".to_string(),
                "198.18.0.2:53".to_string(),
            ]
        );
        assert!(super::tun_dialog::parse_dns_hijack_input("  , ; \n ").is_empty());
    }

    #[test]
    fn lan_ipv4_helper_filters_non_lan_and_formats_address_with_fallback() {
        use std::net::Ipv4Addr;

        assert!(super::is_usable_lan_ipv4(Ipv4Addr::new(192, 168, 1, 24)));
        assert!(super::is_usable_lan_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(super::is_usable_lan_ipv4(Ipv4Addr::new(172, 16, 4, 9)));
        assert!(!super::is_usable_lan_ipv4(Ipv4Addr::LOCALHOST));
        assert!(!super::is_usable_lan_ipv4(Ipv4Addr::UNSPECIFIED));
        assert!(!super::is_usable_lan_ipv4(Ipv4Addr::new(169, 254, 1, 2)));
        assert!(!super::is_usable_lan_ipv4(Ipv4Addr::new(224, 0, 0, 1)));
        assert!(!super::is_usable_lan_ipv4(Ipv4Addr::new(198, 18, 0, 1)));

        assert_eq!(
            super::format_lan_proxy_address(Some(Ipv4Addr::new(192, 168, 1, 24)), 7897),
            "192.168.1.24:7897"
        );
        assert_eq!(
            super::format_lan_proxy_address(Some(Ipv4Addr::LOCALHOST), 7897),
            "0.0.0.0:7897"
        );
        assert_eq!(super::format_lan_proxy_address(None, 7897), "0.0.0.0:7897");

        if let Some(detected) = super::detect_local_lan_ipv4() {
            assert!(super::is_usable_lan_ipv4(detected));
            assert_eq!(
                super::format_lan_proxy_address(Some(detected), 7897),
                format!("{detected}:7897")
            );
        }
    }

    #[test]
    fn log_level_desc_key_maps_known_levels_and_falls_back() {
        assert_eq!(
            super::log_level_desc_key("silent"),
            "network.log_level.desc.silent"
        );
        assert_eq!(
            super::log_level_desc_key("error"),
            "network.log_level.desc.error"
        );
        assert_eq!(
            super::log_level_desc_key("warning"),
            "network.log_level.desc.warning"
        );
        assert_eq!(
            super::log_level_desc_key("warn"),
            "network.log_level.desc.warning"
        );
        assert_eq!(
            super::log_level_desc_key("info"),
            "network.log_level.desc.info"
        );
        assert_eq!(
            super::log_level_desc_key("debug"),
            "network.log_level.desc.debug"
        );
        assert_eq!(
            super::log_level_desc_key(" INFO "),
            "network.log_level.desc.info"
        );
        assert_eq!(super::log_level_desc_key("unknown"), "network.log.desc");
    }
}
