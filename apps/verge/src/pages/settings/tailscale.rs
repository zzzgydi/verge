use super::components::{SettingsSearch, SettingsSection, field};
use crate::{
    appearance::metrics,
    domain::{
        AppCommand, AppCommandOutput, RunMode, TailRemoteTarget, TailscaleSettings, TailscaleStatus,
    },
    i18n::tr,
    ui::{UiAction, UiResponse, UiResponseEnvelope},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    form::{field as form_field, v_form as dialog_v_form},
    h_flex,
    input::{Input, InputState},
    notification::Notification,
    switch::Switch,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(crate) struct Form {
    name: Entity<InputState>,
    target: Entity<InputState>,
    subnets: Entity<InputState>,
    exit: Entity<InputState>,
    advanced: bool,
    route_ips: bool,
    magic_dns: bool,
    saved: Option<TailscaleSettings>,
    pub(crate) pending: Option<u64>,
    recheck_on_return: bool,
}

impl Form {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("verge")),
            target: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://mac.example.ts.net:7443")
            }),
            exit: cx.new(|cx| InputState::new(window, cx).placeholder("100.x.y.z")),
            subnets: cx.new(|cx| InputState::new(window, cx).placeholder("192.168.1.0/24")),
            advanced: false,
            route_ips: true,
            magic_dns: true,
            saved: None,
            pending: None,
            recheck_on_return: false,
        }
    }

    pub(crate) fn sync(&mut self, settings: &TailscaleSettings, window: &mut Window, cx: &mut App) {
        if self.saved.as_ref() == Some(settings) {
            return;
        }
        for (field, value) in [
            (&self.name, settings.hostname.clone()),
            (
                &self.subnets,
                settings
                    .subnets
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            (
                &self.exit,
                settings
                    .exit_node
                    .map(|ip| ip.to_string())
                    .unwrap_or_default(),
            ),
        ] {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.route_ips = settings.route_ips;
        self.magic_dns = settings.magic_dns;
        self.saved = Some(settings.clone());
    }

    fn read(&self, cx: &App) -> Result<TailscaleSettings, &'static str> {
        let mut ts = TailscaleSettings::from_inputs(
            &self.name.read(cx).value(),
            &self.subnets.read(cx).value(),
            &self.exit.read(cx).value(),
        )?;
        ts.route_ips = self.route_ips;
        ts.magic_dns = self.magic_dns;
        Ok(ts)
    }
}

impl MainView {
    pub(crate) fn resume_tailscale_login(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.tailscale_form.recheck_on_return)
            && matches!(self.state.tailscale_status, TailscaleStatus::SignIn(_))
            && !self.is_pending(&["tailscale_check", "core_network_write"])
        {
            // No pending interactive request: never reopen the browser on focus.
            self.dispatch(UiAction::CheckTailscale, cx);
        }
    }

    fn connect_tailscale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut settings) = self.state.core_network_settings.clone() else {
            return;
        };
        let ts = match self.tailscale_form.read(cx) {
            Ok(ts) => ts,
            Err(key) => {
                window.push_notification(Notification::error(tr(self.lang(), key)), cx);
                return;
            }
        };
        let action = if *settings.tailscale == ts {
            UiAction::CheckTailscale
        } else {
            *settings.tailscale = ts;
            UiAction::UpdateCoreNetworkSettings(settings)
        };
        self.tailscale_form.pending = self.dispatch_sheet_request(action, cx);
    }

    /// Only a user-initiated connection may open the browser. Ignore refreshes and old saves.
    pub(crate) fn tailscale_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        cx: &mut Context<Self>,
    ) {
        if self.tailscale_form.pending.is_none()
            || self.tailscale_form.pending != envelope.request_id
        {
            return;
        }
        self.tailscale_form.pending = None;
        let UiResponse::Profile {
            result: Ok(result),
            request,
        } = &envelope.response
        else {
            return;
        };
        match (request, &result.output) {
            (
                AppCommand::UpdateCoreNetworkSettings { .. },
                AppCommandOutput::CoreNetworkSettings(settings),
            ) if settings.tailscale.enabled => {
                self.tailscale_form.pending =
                    self.dispatch_sheet_request(UiAction::CheckTailscale, cx);
            }
            (
                AppCommand::CheckTailscale,
                AppCommandOutput::Tailscale(TailscaleStatus::SignIn(url)),
            ) => {
                self.tailscale_form.recheck_on_return = true;
                cx.open_url(url.as_str());
            }
            _ => {}
        }
    }
}

pub(super) fn render(
    view: &MainView,
    search: &SettingsSearch,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    let lang = view.lang();
    let category_label = tr(lang, "ts.title");
    let section_title = "Tailscale";
    let section_subtitle = tr(lang, "settings.group.tailscale.desc");
    let mut section = SettingsSection::new()
        .id("settings-tailscale")
        .category(category_label)
        .title(section_title)
        .subtitle(section_subtitle);
    let Some(settings) = &view.state.core_network_settings else {
        return vec![section.notice(super::super::skeleton_rows(4))];
    };
    let ts = &settings.tailscale;
    let form = &view.tailscale_form;
    let checking = view.is_pending(&["tailscale_check"]);
    let busy = checking || view.is_pending(&["core_network_write"]);
    let no_profile = view.state.selected_profile.is_none();
    let status = &view.state.tailscale_status;
    let label = if no_profile {
        "ts.no_profile"
    } else if checking {
        "ts.checking"
    } else if !ts.enabled {
        "ts.off"
    } else {
        match status {
            TailscaleStatus::Unchecked => "ts.enabled",
            TailscaleStatus::SignIn(_) => "ts.pending",
            TailscaleStatus::Authorized { .. } => "ts.authorized",
            TailscaleStatus::AwaitingApproval => "ts.approval",
            TailscaleStatus::Unconfirmed => "ts.failed",
        }
    };
    let rule_mode = view.state.mode == Some(RunMode::Rule);
    let tun = view
        .state
        .network_settings
        .as_ref()
        .is_some_and(|s| s.tun_enabled);
    let proxied = tun || view.state.system_proxy_enabled();
    let mut connection = tr(lang, label).to_string();
    if ts.enabled && !checking && !no_profile {
        if let TailscaleStatus::Authorized { ipv4: Some(ip) } = status {
            connection.push_str(&format!(" · {ip}"));
        }
        if !rule_mode || !proxied {
            connection.push(' ');
            connection.push_str(tr(lang, if !rule_mode { "ts.rule" } else { "ts.proxy" }));
        }
    }
    let name_row = field()
        .label(tr(lang, "ts.name"))
        .description(tr(lang, "ts.name_hint"))
        .keywords(&["tailscale", "hostname", "device", "主机名"])
        .child(div().w(px(166.)).flex_shrink_0().child(gpui_kit::Styled::h(
            Input::new(&form.name).small().disabled(busy),
            px(metrics::TOOLBAR_CONTROL_HEIGHT),
        )));
    let advanced_rows = if form.advanced || search.is_active() {
        let mut rows = Vec::with_capacity(4);
        for (key, hint, keywords, value) in [
            (
                "ts.route_ips",
                "ts.route_ips_hint",
                &["tailscale", "route", "ip", "100.64"][..],
                form.route_ips,
            ),
            (
                "ts.magic",
                "ts.magic_hint",
                &["tailscale", "magicdns", "dns", "ts.net"][..],
                form.magic_dns,
            ),
        ] {
            rows.push(
                field()
                    .label(tr(lang, key))
                    .description(tr(lang, hint))
                    .keywords(keywords)
                    .child(
                        h_flex().justify_end().child(
                            Switch::new(key)
                                .accessibility_label(tr(lang, key))
                                .checked(value)
                                .disabled(busy)
                                .when(!busy, |s| s.cursor_pointer())
                                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                    if key == "ts.route_ips" {
                                        this.tailscale_form.route_ips = *checked;
                                    } else {
                                        this.tailscale_form.magic_dns = *checked;
                                    }
                                    cx.notify();
                                })),
                        ),
                    ),
            );
        }
        rows.push(
            field()
                .label(tr(lang, "ts.subnets"))
                .description(tr(lang, "ts.subnets_hint"))
                .keywords(&["tailscale", "subnet", "cidr", "子网"])
                .child(gpui_kit::Styled::h(
                    Input::new(&form.subnets).small().disabled(busy),
                    px(metrics::TOOLBAR_CONTROL_HEIGHT),
                )),
        );
        rows.push(
            field()
                .label(tr(lang, "ts.exit"))
                .description(tr(lang, "ts.exit_hint"))
                .keywords(&["tailscale", "exit node", "出口节点"])
                .child(gpui_kit::Styled::h(
                    Input::new(&form.exit).small().disabled(busy),
                    px(metrics::TOOLBAR_CONTROL_HEIGHT),
                )),
        );
        rows
    } else {
        Vec::new()
    };
    let keep_save_row = search.is_active()
        && std::iter::once(&name_row)
            .chain(advanced_rows.iter())
            .any(|row| row.matches_search(search, category_label, section_title));
    section = section
        .row(name_row)
        .row(
            field()
                .label(tr(lang, "ts.connection"))
                .description(connection)
                .keywords(&["tailscale", "login", "auth", "connect", "登录", "授权"])
                .keep_when_filtered(keep_save_row)
                .when(ts.enabled, |row| {
                    row.child(
                        Button::new("ts-disable")
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .disabled(busy)
                            .when(!busy, |b| b.cursor_pointer())
                            .label(tr(lang, "common.disable"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(mut settings) = this.state.core_network_settings.clone()
                                {
                                    settings.tailscale.enabled = false;
                                    this.dispatch(
                                        UiAction::UpdateCoreNetworkSettings(settings),
                                        cx,
                                    );
                                }
                            })),
                    )
                })
                .child(
                    Button::new("ts-connect")
                        .debug_selector(|| "ts-connect".to_string())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .primary()
                        .disabled(busy || no_profile)
                        .loading(checking)
                        .when(!busy && !no_profile, |b| b.cursor_pointer())
                        .label(tr(
                            lang,
                            if ts.enabled {
                                "ts.recheck"
                            } else {
                                "ts.connect"
                            },
                        ))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.connect_tailscale(window, cx)),
                        ),
                ),
        )
        .row(
            field()
                .label(tr(lang, "ts.permissions"))
                .description(tr(lang, "ts.permissions_hint"))
                .keywords(&["tailscale", "admin", "machines", "权限"])
                .child(
                    Button::new("ts-admin")
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "ts.manage"))
                        .on_click(|_, _, cx| {
                            cx.open_url("https://login.tailscale.com/admin/machines")
                        }),
                ),
        )
        .row(
            field()
                .label(tr(lang, "ts.routing"))
                .description(tr(lang, "ts.routing_hint"))
                .keywords(&["tailscale", "routing", "advanced", "分流", "高级"])
                .child(
                    Button::new("ts-advanced")
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .cursor_pointer()
                        .debug_selector(|| "ts-advanced".to_string())
                        .label(tr(
                            lang,
                            if form.advanced {
                                "ts.collapse"
                            } else {
                                "ts.advanced"
                            },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tailscale_form.advanced = !this.tailscale_form.advanced;
                            cx.notify();
                        })),
                ),
        )
        .rows(advanced_rows);

    let hint = if !ts.enabled || !ts.magic_dns {
        "ts.remote_requirements"
    } else if !rule_mode {
        "ts.rule"
    } else if !proxied {
        "ts.proxy"
    } else if !ts.route_ips || !tun {
        "ts.tun"
    } else {
        "ts.udp"
    };
    let can_open_remote = !busy && ts.enabled && ts.magic_dns && rule_mode && proxied;
    let remote_busy = view.is_pending(&["application_settings_write"]);
    let targets = view
        .state
        .application_settings
        .as_ref()
        .map(|snap| snap.settings.tailremote_targets.clone())
        .unwrap_or_default();

    let mut remote = SettingsSection::new()
        .id("settings-tailremote")
        .category(tr(lang, "ts.title"))
        .title(tr(lang, "ts.remote"))
        .subtitle(tr(lang, "settings.group.tailremote.desc"))
        .row(
            field()
                .label(tr(lang, "ts.remote.devices"))
                .description(tr(lang, hint))
                .keywords(&["tailremote", "remote", "desktop", "远程桌面"])
                .child(
                    Button::new("ts-remote-add")
                        .debug_selector(|| "ts-remote-add".to_string())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .disabled(remote_busy)
                        .when(!remote_busy, |b| b.cursor_pointer())
                        .label(tr(lang, "ts.remote.add"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_tailremote_dialog(None, window, cx);
                        })),
                ),
        );
    if targets.is_empty() {
        remote = remote.notice(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "ts.remote.empty")),
        );
    }

    for (ix, target) in targets.iter().enumerate() {
        let open_url = target.address.clone();
        let edit_target = target.clone();
        let mut removed = targets.clone();
        removed.remove(ix);
        let display_addr = crate::domain::tailremote_display(&target.address).to_owned();
        remote = remote.row(
            field()
                .label(target.name.clone())
                .description(display_addr)
                .keywords(&["tailremote", "device", "remote"])
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(
                            Button::new(SharedString::from(format!(
                                "ts-remote-open-{}",
                                target.id
                            )))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .disabled(!can_open_remote)
                            .when(can_open_remote, |b| b.cursor_pointer())
                            .label(tr(lang, "ts.remote.open_short"))
                            .on_click(move |_, window, cx| {
                                match crate::domain::tailremote_url(&open_url) {
                                    Ok(url) => cx.open_url(&url),
                                    Err(key) => window
                                        .push_notification(Notification::error(tr(lang, key)), cx),
                                }
                            }),
                        )
                        .child(
                            Button::new(SharedString::from(format!(
                                "ts-remote-edit-{}",
                                target.id
                            )))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .ghost()
                            .disabled(remote_busy)
                            .when(!remote_busy, |b| b.cursor_pointer())
                            .label(tr(lang, "ts.remote.edit"))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_tailremote_dialog(
                                        Some(edit_target.clone()),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            Button::new(SharedString::from(format!(
                                "ts-remote-delete-{}",
                                target.id
                            )))
                            .icon(IconName::Close)
                            .accessibility_label(tr(lang, "ts.remote.delete"))
                            .tooltip(tr(lang, "ts.remote.delete"))
                            .small()
                            .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .ghost()
                            .disabled(remote_busy)
                            .when(!remote_busy, |b| b.cursor_pointer())
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.dispatch(
                                        UiAction::UpdateTailRemoteTargets(removed.clone()),
                                        cx,
                                    );
                                },
                            )),
                        ),
                ),
        );
    }

    remote = remote.row(
        field()
            .label(tr(lang, "ts.remote.quick_open"))
            .description(tr(lang, "ts.target_hint"))
            .keywords(&["tailremote", "quick", "desktop", "远程"])
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w(px(180.)).child(gpui_kit::Styled::h(
                        Input::new(&form.target).small(),
                        px(metrics::TOOLBAR_CONTROL_HEIGHT),
                    )))
                    .child(
                        Button::new("ts-open")
                            .debug_selector(|| "ts-open".to_string())
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .label(tr(lang, "ts.remote.open_short"))
                            .disabled(!can_open_remote)
                            .when(can_open_remote, |b| b.cursor_pointer())
                            .on_click(cx.listener(|this, _, window, cx| {
                                match crate::domain::tailremote_url(
                                    &this.tailscale_form.target.read(cx).value(),
                                ) {
                                    Ok(url) => cx.open_url(&url),
                                    Err(key) => window.push_notification(
                                        Notification::error(tr(this.lang(), key)),
                                        cx,
                                    ),
                                }
                            })),
                    ),
            ),
    );

    vec![section, remote]
}

impl MainView {
    pub(crate) fn open_tailremote_dialog(
        &mut self,
        editing: Option<TailRemoteTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let initial_name = editing
            .as_ref()
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let initial_addr = editing
            .as_ref()
            .map(|item| crate::domain::tailremote_display(&item.address).to_owned())
            .unwrap_or_default();
        let editing_id = editing.map(|item| item.id);
        let title = tr(
            lang,
            if editing_id.is_some() {
                "ts.remote.dialog.edit_title"
            } else {
                "ts.remote.dialog.add_title"
            },
        );
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "ts.remote.dialog.name_placeholder"))
                .default_value(initial_name)
        });
        let addr_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://mac.example.ts.net:7443")
                .default_value(initial_addr)
        });
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let name_input = name_input.clone();
            let addr_input = addr_input.clone();
            let view = view.clone();
            let editing_id = editing_id.clone();
            let save = {
                let name_input = name_input.clone();
                let addr_input = addr_input.clone();
                let view = view.clone();
                let editing_id = editing_id.clone();
                std::rc::Rc::new(move |window: &mut Window, cx: &mut App| -> bool {
                    let name = name_input.read(cx).value().trim().to_owned();
                    if name.is_empty() || name.chars().count() > 80 {
                        window.push_notification(
                            Notification::error(tr(lang, "ts.remote.invalid_name")),
                            cx,
                        );
                        return false;
                    }
                    let address = match crate::domain::tailremote_url(&addr_input.read(cx).value())
                    {
                        Ok(url) => url,
                        Err(key) => {
                            window.push_notification(Notification::error(tr(lang, key)), cx);
                            return false;
                        }
                    };
                    view.update(cx, |this, cx| {
                        let mut next = this
                            .state
                            .application_settings
                            .as_ref()
                            .map(|snap| snap.settings.tailremote_targets.clone())
                            .unwrap_or_default();
                        if let Some(id) = editing_id.as_ref() {
                            if let Some(item) = next.iter_mut().find(|item| &item.id == id) {
                                item.name = name;
                                item.address = address;
                            }
                        } else {
                            let id = next_tailremote_id(&next);
                            next.push(TailRemoteTarget { id, name, address });
                        }
                        this.dispatch(UiAction::UpdateTailRemoteTargets(next), cx);
                    });
                    true
                })
            };
            let save_click = save.clone();
            dialog
                .title(title)
                .width(rems(30.).to_pixels(window.rem_size()))
                .child(
                    div().px(px(4.)).py(px(2.)).child(
                        dialog_v_form()
                            .child(
                                form_field()
                                    .label(tr(lang, "ts.remote.dialog.name"))
                                    .required(true)
                                    .child(Input::new(&name_input)),
                            )
                            .child(
                                form_field()
                                    .label(tr(lang, "ts.target"))
                                    .required(true)
                                    .description(tr(lang, "ts.target_hint"))
                                    .child(Input::new(&addr_input)),
                            ),
                    ),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("ts-remote-cancel")
                                .label(tr(lang, "common.cancel"))
                                .cursor_pointer()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("ts-remote-save")
                                .debug_selector(|| "ts-remote-save".to_string())
                                .label(tr(lang, "common.save"))
                                .primary()
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    if save_click(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.save"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| save(window, cx))
        });
    }
}

fn next_tailremote_id(existing: &[TailRemoteTarget]) -> String {
    let base = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut candidate = format!("tr-{base}");
    let mut suffix = 1u32;
    while existing.iter().any(|item| item.id == candidate) {
        candidate = format!("tr-{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use crate::view::MainView;
    use crate::{
        domain::*,
        ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
    };
    use gpui_kit::component::{
        Root,
        theme::{Theme, ThemeMode},
    };
    use gpui_kit::{AppContext as _, Modifiers, TestAppContext, px, size};
    use std::{cell::RefCell, rc::Rc, sync::mpsc};

    #[gpui_kit::test]
    fn tailscale_connect_saves_then_probes_and_opens_only_its_own_login(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, rx) = mpsc::sync_channel(32);
        let slot = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            view.update(cx, |v, cx| {
                v.state.page = Page::Settings;
                v.state.selected_profile = Some(ProfileId::parse("demo").unwrap());
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings::default(),
                    data_directory: "/tmp/test".into(),
                    app_version: None,
                    network_scene_status: Default::default(),
                });
                v.state.core_network_settings = Some(CoreNetworkSettings::default());
                v.sync_form_inputs(window, cx);
            });
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = slot.borrow().clone().unwrap();
        cx.simulate_resize(size(px(960.), px(640.)));
        cx.run_until_parked();
        let tab = cx.debug_bounds("settings-category-ts.title").unwrap();
        cx.simulate_click(tab.center(), Modifiers::default());
        cx.run_until_parked();
        for (mode, width, height) in [
            (ThemeMode::Dark, 1280., 800.),
            (ThemeMode::Light, 960., 640.),
        ] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.update(|window, cx| Theme::change(mode, Some(window), cx));
            cx.run_until_parked();
            assert!(
                cx.debug_bounds("settings-category-settings.group.system")
                    .unwrap()
                    .right()
                    <= px(width)
            );
            let connect = cx.debug_bounds("ts-connect").unwrap();
            assert!(connect.right() <= px(width) && connect.bottom() < px(height));
        }
        let center = cx.debug_bounds("ts-connect").unwrap().center();
        cx.simulate_click(center, Modifiers::default());
        cx.run_until_parked();
        let save = rx.try_recv().unwrap();
        let UiRequest::Profile(command @ AppCommand::UpdateCoreNetworkSettings { .. }) =
            save.request.clone()
        else {
            panic!("expected save")
        };
        let AppCommand::UpdateCoreNetworkSettings { settings } = &command else {
            unreachable!()
        };
        assert!(settings.tailscale.route_ips && settings.tailscale.magic_dns);
        assert!(settings.tailscale.subnets.is_empty() && settings.tailscale.exit_node.is_none());
        assert!(settings.tailscale.enabled);
        assert!(view.read_with(&cx.cx, |v, _| {
            !v.state
                .core_network_settings
                .as_ref()
                .unwrap()
                .tailscale
                .enabled
        }));
        let response = UiResponseEnvelope::for_request(
            &save,
            UiResponse::Profile {
                request: command.clone(),
                result: Ok(AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(settings.clone()),
                    summary: String::new(),
                }),
            },
        );
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.settings_dialog_response(&response, window, cx);
                v.state.apply_response_envelope(response);
                v.sync_form_inputs(window, cx);
            })
        });
        let probe = rx
            .try_iter()
            .find(|msg| msg.request == UiRequest::Profile(AppCommand::CheckTailscale))
            .unwrap();
        let url = "https://login.tailscale.com/a/example";
        let mut response = UiResponseEnvelope::for_request(
            &probe,
            UiResponse::Profile {
                request: AppCommand::CheckTailscale,
                result: Ok(AppCommandResult {
                    output: AppCommandOutput::Tailscale(TailscaleStatus::SignIn(
                        LoginUrl::parse(url).unwrap(),
                    )),
                    summary: String::new(),
                }),
            },
        );
        response.request_id = Some(save.request_id);
        cx.update(|_, cx| view.update(cx, |v, cx| v.tailscale_response(&response, cx)));
        assert!(cx.opened_url().is_none());
        response.request_id = Some(probe.request_id);
        cx.update(|_, cx| view.update(cx, |v, cx| v.tailscale_response(&response, cx)));
        assert_eq!(cx.opened_url().as_deref(), Some(url));
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.apply_response_envelope(response);
                v.resume_tailscale_login(cx);
                v.resume_tailscale_login(cx);
                assert!(v.tailscale_form.pending.is_none());
            })
        });
        assert_eq!(
            rx.try_recv().unwrap().request,
            UiRequest::Profile(AppCommand::CheckTailscale)
        );
        assert!(rx.try_recv().is_err());

        // The desktop shortcut reads only the optional input and never submits settings.
        cx.simulate_resize(size(px(1280.), px(1000.)));
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.state.apply_profile(
                    &AppCommand::CheckTailscale,
                    AppCommandResult {
                        output: AppCommandOutput::Tailscale(TailscaleStatus::Authorized {
                            ipv4: None,
                        }),
                        summary: String::new(),
                    },
                );
                v.state.mode = Some(RunMode::Rule);
                v.state.network_settings = Some(NetworkSettings {
                    tun_enabled: true,
                    dns_enabled: true,
                    ipv6_enabled: false,
                });
                v.tailscale_form.target.update(cx, |input, cx| {
                    input.set_value("mac.example.ts.net", window, cx)
                });
                cx.notify();
            });
        });
        cx.run_until_parked();
        let open = cx.debug_bounds("ts-open").unwrap();
        assert!(open.top() > cx.debug_bounds("ts-advanced").unwrap().bottom());
        cx.simulate_click(open.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://mac.example.ts.net:7443/")
        );
        assert!(rx.try_recv().is_err());
    }
}
