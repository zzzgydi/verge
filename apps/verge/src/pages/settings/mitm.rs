use std::path::{Path, PathBuf};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    notification::Notification,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::components::{
    SettingsSearch, SettingsSection, field, secondary_text_color, segmented_group, segmented_option,
};
use super::qr::{QrCode, render_qr_canvas};
use crate::appearance::{self, metrics};
use crate::domain::TapScopeMode;
use crate::i18n::{self, Lang, tr};
use crate::pages::components::status_pill;
use crate::pages::mitm::{ca_trust_badge, semantic_pill};
use crate::pages::selectable_text;
use crate::tap::TapUpstreamMode;
use crate::ui::UiAction;
use crate::view::MainView;

pub(super) fn render(
    view: &MainView,
    _search: &SettingsSearch,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    let lang = view.lang();
    let category_label = tr(lang, "settings.nav.mitm");
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let mono = cx.theme().mono_font_family.clone();
    let hairline = cx.theme().border;

    let tap_status = &view.state.tap_status;
    let running = tap_status.running;
    let busy = view.state.tap_busy;
    let exported_path = view.state.tap_last_exported_path.clone();

    let state = view.mitm_page.read(cx);
    let paused = state.is_paused(tap_status);
    let scope_mode = state.scope_mode;
    let upstream_mode = state.scope_upstream_mode;
    let block_quic = state.scope_block_quic;
    let domains_input = state.scope_domains.clone();
    let processes_input = state.scope_processes.clone();
    let bypass_input = state.scope_bypass.clone();
    let storage_input = state.scope_storage_mb.clone();
    let cert_info = state.cert_info.clone();

    let ca_path = tap_status
        .ca_cert_path
        .clone()
        .or_else(|| cert_info.as_ref().map(|info| info.path.clone()))
        .unwrap_or_else(|| tr(lang, "mitm.cert.path_pending").to_owned());
    let has_ca_file = tap_status.ca_cert_path.is_some()
        || cert_info.as_ref().is_some_and(|info| !info.path.is_empty());
    let copy_ca_path = ca_path.clone();

    let cert_download_url = tap_status
        .cert_download_url
        .clone()
        .or_else(|| {
            cert_info
                .as_ref()
                .filter(|info| !info.cert_download_url.is_empty())
                .map(|info| info.cert_download_url.clone())
        })
        .unwrap_or_else(|| "http://tap.local/ca.crt".to_owned());
    let copy_cert_url = cert_download_url.clone();

    let effective_ca_path = tap_status.ca_cert_path.as_deref().or_else(|| {
        cert_info
            .as_ref()
            .map(|info| info.path.as_str())
            .filter(|path| !path.is_empty())
    });
    let (trust_label, trust_color) =
        ca_trust_badge(lang, tap_status.ca_trusted, effective_ca_path, cx);

    let active_proxy_addr = running.then(|| {
        tap_status
            .proxy_addr
            .as_deref()
            .unwrap_or("127.0.0.1")
            .to_owned()
    });
    let qr_proxy_addr = active_proxy_addr.clone();

    let mut cert_section = SettingsSection::new()
        .id("settings-mitm-cert")
        .category(category_label)
        .title(tr(lang, "mitm.cert.section_title"))
        .subtitle(tr(lang, "settings.mitm.cert.subtitle"));

    if let Some(proxy_addr) = active_proxy_addr {
        let copy_proxy_addr = proxy_addr.clone();
        let (status_color, status_label) = if paused {
            (cx.theme().warning, tr(lang, "mitm.status.paused"))
        } else {
            (cx.theme().success, tr(lang, "mitm.status.running"))
        };
        cert_section = cert_section.row(
            field()
                .debug_id("settings-mitm-active-port")
                .label(tr(lang, "mitm.settings.active_port_label"))
                .description(tr(lang, "mitm.settings.active_port_desc"))
                .keywords(&[
                    "mitm", "tap", "port", "proxy", "listen", "status", "端口", "监听", "转发",
                    "抓包",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(status_pill(status_color, status_label, cx))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(cx.theme().muted)
                                .border_1()
                                .border_color(hairline.opacity(0.8))
                                .font_features(appearance::tabular_nums())
                                .child(
                                    selectable_text("mitm-active-port-addr", proxy_addr)
                                        .font_family(mono.clone())
                                        .text_xs()
                                        .text_color(cx.theme().foreground),
                                ),
                        )
                        .child(
                            Button::new("mitm-copy-active-port")
                                .debug_selector(|| "mitm-copy-active-port".into())
                                .outline()
                                .small()
                                .w(control_height)
                                .h(control_height)
                                .icon(IconName::Copy)
                                .accessibility_label(tr(lang, "mitm.action.copy"))
                                .tooltip(tr(lang, "mitm.action.copy"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_proxy_addr.clone(),
                                    ));
                                    window.push_notification(
                                        Notification::success(tr(this.lang(), "common.copied")),
                                        cx,
                                    );
                                })),
                        ),
                ),
        );
    }

    cert_section = cert_section
        .row(
            field()
                .debug_id("settings-mitm-ca-trust")
                .label(tr(lang, "mitm.cert.title"))
                .description(tr(lang, "mitm.cert.desc"))
                .keywords(&[
                    "mitm",
                    "ca",
                    "cert",
                    "certificate",
                    "https",
                    "tls",
                    "trust",
                    "根证书",
                    "证书",
                    "信任",
                    "解密",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(semantic_pill(trust_label, trust_color, cx))
                        .child(
                            Button::new("mitm-trust-ca-btn")
                                .debug_selector(|| "mitm-trust-ca-btn".into())
                                .primary()
                                .small()
                                .h(control_height)
                                .loading(busy)
                                .disabled(busy || !has_ca_file)
                                .icon(IconName::Check)
                                .label(tr(lang, "mitm.cert.trust_action"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::InstallTapCaCert, cx);
                                })),
                        ),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-ca-file")
                .label(tr(lang, "mitm.cert.file_label"))
                .description(ca_path)
                .description_mono(true)
                .keywords(&[
                    "mitm", "ca", "pem", "export", "path", "file", "证书", "导出", "路径",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("mitm-export-ca-btn")
                                .debug_selector(|| "mitm-export-ca-btn".into())
                                .outline()
                                .small()
                                .h(control_height)
                                .disabled(busy || !has_ca_file)
                                .icon(IconName::ExternalLink)
                                .label(tr(lang, "mitm.cert.export_action"))
                                .on_click(cx.listener(|_, _, _, cx| {
                                    prompt_and_export_ca(cx);
                                })),
                        )
                        .when(has_ca_file, |row| {
                            row.child(
                                Button::new("mitm-copy-ca-path")
                                    .debug_selector(|| "mitm-copy-ca-path".into())
                                    .outline()
                                    .small()
                                    .w(control_height)
                                    .h(control_height)
                                    .icon(IconName::Copy)
                                    .accessibility_label(tr(lang, "mitm.action.copy"))
                                    .tooltip(tr(lang, "mitm.action.copy"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_ca_path.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(this.lang(), "common.copied")),
                                            cx,
                                        );
                                    })),
                            )
                        }),
                ),
        );

    if let Some(path) = exported_path {
        let reveal_path = path.clone();
        let copy_path = path.clone();
        cert_section = cert_section.persistent_notice(
            h_flex()
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .gap_2()
                .items_center()
                .justify_between()
                .bg(appearance::well_background(cx))
                .border_1()
                .border_color(hairline.opacity(0.75))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(cx.theme().success)
                        .child(i18n::fmt(lang, "mitm.cert.exported", &[("path", &path)])),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1p5()
                        .child(
                            Button::new("mitm-reveal-exported-ca")
                                .outline()
                                .xsmall()
                                .label(tr(lang, "mitm.cert.reveal"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.reveal_path(Path::new(&reveal_path));
                                })),
                        )
                        .child(
                            Button::new("mitm-copy-exported-ca")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .accessibility_label(tr(lang, "mitm.action.copy"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_path.clone(),
                                    ));
                                    window.push_notification(
                                        Notification::success(tr(this.lang(), "common.copied")),
                                        cx,
                                    );
                                })),
                        ),
                ),
        );
    }

    let qr_cert_url = cert_download_url.clone();
    cert_section = cert_section.row(
        field()
            .debug_id("settings-mitm-mobile-ca")
            .label(tr(lang, "mitm.cert.mobile_title"))
            .description(tr(lang, "mitm.cert.mobile_desc"))
            .keywords(&[
                "mitm",
                "mobile",
                "ios",
                "android",
                "lan",
                "qr",
                "qrcode",
                "tap.local",
                "ca.crt",
                "手机",
                "移动",
                "局域网",
                "二维码",
                "扫码",
                "证书",
            ])
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .min_w_0()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(cx.theme().muted)
                            .border_1()
                            .border_color(hairline.opacity(0.8))
                            .font_features(appearance::tabular_nums())
                            .child(
                                selectable_text("mitm-mobile-cert-url", cert_download_url)
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(cx.theme().foreground),
                            ),
                    )
                    .child(
                        Button::new("mitm-show-cert-qr")
                            .debug_selector(|| "mitm-show-cert-qr".into())
                            .outline()
                            .small()
                            .h(control_height)
                            .icon(IconName::LayoutDashboard)
                            .label(tr(lang, "mitm.cert.qr_button"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                open_cert_qr_dialog(
                                    this.lang(),
                                    qr_cert_url.clone(),
                                    qr_proxy_addr.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("mitm-copy-cert-url")
                            .debug_selector(|| "mitm-copy-cert-url".into())
                            .outline()
                            .small()
                            .w(control_height)
                            .h(control_height)
                            .icon(IconName::Copy)
                            .accessibility_label(tr(lang, "mitm.action.copy"))
                            .tooltip(tr(lang, "mitm.action.copy"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_cert_url.clone(),
                                ));
                                window.push_notification(
                                    Notification::success(tr(this.lang(), "common.copied")),
                                    cx,
                                );
                            })),
                    ),
            ),
    );

    let mode_toggle = render_mode_toggle(scope_mode, busy, lang, cx);
    let upstream_toggle = render_upstream_toggle(upstream_mode, busy, lang, cx);

    let scope_section = SettingsSection::new()
        .id("settings-mitm-scope")
        .category(category_label)
        .title(tr(lang, "mitm.scope.section_title"))
        .subtitle(tr(lang, "settings.mitm.scope.subtitle"))
        .row(
            field()
                .debug_id("settings-mitm-scope-mode")
                .label(tr(lang, "mitm.scope.mode_label"))
                .description(tr(lang, "mitm.scope.mode_desc"))
                .keywords(&[
                    "mitm", "scope", "mode", "targeted", "https", "抓包", "范围", "模式", "目标",
                ])
                .child(mode_toggle),
        )
        .row(
            field()
                .debug_id("settings-mitm-upstream-mode")
                .label(tr(lang, "mitm.scope.upstream_label"))
                .description(tr(lang, "mitm.scope.upstream_desc"))
                .keywords(&[
                    "mitm", "egress", "upstream", "mihomo", "loopback", "direct", "出站", "出口",
                    "回环", "直连",
                ])
                .child(upstream_toggle),
        )
        .row(
            field()
                .debug_id("settings-mitm-domains")
                .label(tr(lang, "mitm.scope.domains_label"))
                .description(tr(lang, "mitm.scope.domains_desc"))
                .keywords(&["mitm", "domain", "host", "target", "域名", "目标"])
                .child(
                    div().w(px(320.)).child(
                        Textarea::new(&domains_input)
                            .font_family(mono.clone())
                            .disabled(busy)
                            .h(px(92.)),
                    ),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-processes")
                .label(tr(lang, "mitm.scope.processes_label"))
                .description(tr(lang, "mitm.scope.processes_desc"))
                .keywords(&["mitm", "process", "app", "target", "进程", "应用", "目标"])
                .child(
                    div().w(px(320.)).child(
                        Textarea::new(&processes_input)
                            .font_family(mono.clone())
                            .disabled(busy)
                            .h(px(76.)),
                    ),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-bypass")
                .label(tr(lang, "mitm.scope.bypass_label"))
                .description(tr(lang, "mitm.scope.bypass_desc"))
                .keywords(&[
                    "mitm", "bypass", "ignore", "pinning", "tls", "直通", "忽略", "绕过",
                ])
                .child(
                    div().w(px(320.)).child(
                        Textarea::new(&bypass_input)
                            .font_family(mono)
                            .disabled(busy)
                            .h(px(76.)),
                    ),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-block-quic")
                .label(tr(lang, "mitm.scope.block_quic_label"))
                .description(tr(lang, "mitm.scope.block_quic_desc"))
                .keywords(&["mitm", "quic", "udp", "443", "http3", "拦截", "回退"])
                .child(
                    Switch::new("mitm-block-quic-switch")
                        .accessibility_label(tr(lang, "mitm.scope.block_quic_label"))
                        .checked(block_quic)
                        .disabled(busy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let checked = *checked;
                            this.mitm_page.update(cx, |page, cx| {
                                page.scope_block_quic = checked;
                                cx.notify();
                            });
                        })),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-storage")
                .label(tr(lang, "mitm.scope.storage_label"))
                .description(tr(lang, "mitm.scope.storage_desc"))
                .keywords(&[
                    "mitm", "storage", "limit", "disk", "mb", "存储", "容量", "上限",
                ])
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .w(px(110.))
                                .h(control_height)
                                .font_features(appearance::tabular_nums())
                                .child(gpui_kit::Styled::h(
                                    Input::new(&storage_input).small().disabled(busy),
                                    control_height,
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("MB"),
                        ),
                ),
        )
        .persistent_notice(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("mitm-scope-reset")
                        .debug_selector(|| "mitm-scope-reset".into())
                        .outline()
                        .small()
                        .h(px(metrics::CONTROL))
                        .disabled(busy)
                        .label(tr(lang, "mitm.scope.reset"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let current = this.state.tap_status.config.clone();
                            this.mitm_page.update(cx, |page, cx| {
                                page.apply_config_to_scope_form(&current, window, cx);
                                cx.notify();
                            });
                        })),
                )
                .child(
                    Button::new("mitm-scope-save")
                        .debug_selector(|| "mitm-scope-save".into())
                        .primary()
                        .small()
                        .h(px(metrics::CONTROL))
                        .px_4()
                        .loading(busy)
                        .disabled(busy)
                        .icon(IconName::Check)
                        .label(tr(lang, "mitm.scope.save_apply"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            save_scope_config(this, window, cx);
                        })),
                ),
        );

    vec![cert_section, scope_section]
}

fn render_mode_toggle(
    current: TapScopeMode,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement + use<> {
    const MODES: [TapScopeMode; 2] = [TapScopeMode::Targeted, TapScopeMode::AllHttp];
    segmented_group(cx)
        .id("mitm-scope-mode-group")
        .debug_selector(|| "mitm-scope-mode-group".into())
        .flex_shrink_0()
        .children(MODES.map(|mode| {
            let active = current == mode;
            let (id, label_key) = match mode {
                TapScopeMode::Targeted => ("mitm-mode-targeted", "mitm.scope.mode_targeted"),
                TapScopeMode::AllHttp => ("mitm-mode-all", "mitm.scope.mode_all"),
            };
            segmented_option(id, tr(lang, label_key), active, cx)
                .debug_selector(move || id.into())
                .disabled(disabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mitm_page.update(cx, |page, cx| {
                        page.scope_mode = mode;
                        cx.notify();
                    });
                }))
        }))
}

fn render_upstream_toggle(
    current: TapUpstreamMode,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement + use<> {
    const MODES: [TapUpstreamMode; 2] = [TapUpstreamMode::MihomoLoopback, TapUpstreamMode::Direct];
    segmented_group(cx)
        .id("mitm-scope-upstream-group")
        .debug_selector(|| "mitm-scope-upstream-group".into())
        .flex_shrink_0()
        .children(MODES.map(|mode| {
            let active = current == mode;
            let (id, label_key) = match mode {
                TapUpstreamMode::MihomoLoopback => {
                    ("mitm-upstream-loopback", "mitm.scope.upstream_loopback")
                }
                TapUpstreamMode::Direct => ("mitm-upstream-direct", "mitm.scope.upstream_direct"),
            };
            segmented_option(id, tr(lang, label_key), active, cx)
                .debug_selector(move || id.into())
                .disabled(disabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mitm_page.update(cx, |page, cx| {
                        page.scope_upstream_mode = mode;
                        cx.notify();
                    });
                }))
        }))
}

fn save_scope_config(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let config = match view.mitm_page.read(cx).build_scope_config(cx) {
        Ok(config) => config,
        Err(key) => {
            window.push_notification(Notification::error(tr(lang, key)), cx);
            return;
        }
    };
    if let Err(error) = config.validate() {
        window.push_notification(Notification::error(error.message), cx);
        return;
    }
    view.dispatch(UiAction::UpdateTapConfig { config }, cx);
    window.push_notification(Notification::success(tr(lang, "mitm.scope.saved")), cx);
}

fn prompt_and_export_ca(cx: &mut Context<MainView>) {
    let default_dir = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .map(|home| {
            let downloads = home.join("Downloads");
            if downloads.is_dir() { downloads } else { home }
        })
        .unwrap_or_else(|| PathBuf::from("."));
    let receiver = cx.prompt_for_new_path(&default_dir, Some("ca-cert.pem"));
    cx.spawn(async move |view, cx| match receiver.await {
        Ok(Ok(Some(path))) => {
            let destination = path.to_string_lossy().into_owned();
            let _ = view.update(cx, |this, cx| {
                this.dispatch(UiAction::ExportTapCaCert { destination }, cx);
            });
        }
        Ok(Err(error)) => {
            let message = error.to_string();
            let _ = view.update_in(cx, |_, window, cx| {
                window.push_notification(Notification::error(message), cx);
            });
        }
        Ok(Ok(None)) | Err(_) => {}
    })
    .detach();
}

fn open_cert_qr_dialog(
    lang: Lang,
    cert_url: String,
    proxy_addr: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let encoded_qr = QrCode::encode_str(&cert_url);
    window.open_dialog(cx, move |dialog, _, cx| {
        let mono = cx.theme().mono_font_family.clone();
        let copy_url = cert_url.clone();
        let url_display = cert_url.clone();
        let secondary = secondary_text_color(cx);

        let mut body = v_flex().w_full().items_center().gap_3();
        if let Some(qr) = encoded_qr.clone() {
            body = body.child(
                div()
                    .debug_selector(|| "mitm-cert-qr-canvas".into())
                    .p(px(8.))
                    .rounded(px(12.))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(render_qr_canvas(qr, px(216.))),
            );
        }
        body = body.child(
            div()
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(cx.theme().muted)
                .border_1()
                .border_color(cx.theme().border.opacity(0.8))
                .flex()
                .justify_center()
                .child(
                    selectable_text("mitm-qr-dialog-url", url_display)
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(cx.theme().foreground),
                ),
        );
        if let Some(addr) = proxy_addr.as_deref() {
            body = body.child(
                div()
                    .font_family(mono)
                    .font_features(appearance::tabular_nums())
                    .text_xs()
                    .text_color(secondary)
                    .child(i18n::fmt(
                        lang,
                        "mitm.cert.qr_dialog.proxy_hint",
                        &[("addr", addr)],
                    )),
            );
        }
        body = body.child(
            div()
                .text_xs()
                .line_height(px(17.))
                .text_color(secondary)
                .text_center()
                .child(tr(lang, "mitm.cert.qr_dialog.hint")),
        );

        dialog
            .title(tr(lang, "mitm.cert.qr_dialog.title"))
            .width(px(360.))
            .child(body)
            .footer(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("mitm-qr-dialog-copy")
                            .debug_selector(|| "mitm-qr-dialog-copy".into())
                            .outline()
                            .icon(IconName::Copy)
                            .label(tr(lang, "mitm.action.copy"))
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                                window.push_notification(
                                    Notification::success(tr(lang, "common.copied")),
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new("mitm-qr-dialog-close")
                            .debug_selector(|| "mitm-qr-dialog-close".into())
                            .primary()
                            .label(tr(lang, "mitm.cert.qr_dialog.close"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
