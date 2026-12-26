use std::path::{Path, PathBuf};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea, TextareaState},
    notification::Notification,
    scroll::ScrollableElement as _,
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
use crate::pages::mitm::{
    ca_trust_badge, format_line_list, parse_line_list, semantic_pill, validate_storage_mb,
};
use crate::pages::selectable_text;
use crate::tap::{TapCaptureConfig, TapUpstreamMode};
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
    let clear_on_start = state.scope_clear_on_start;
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

    cert_section = cert_section.row(super::about::tap_version_row(view, lang, false, cx));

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
                                .cursor_pointer()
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
                                .when(!busy && has_ca_file, |b| b.cursor_pointer())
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
                                .when(!busy && has_ca_file, |b| b.cursor_pointer())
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
                                    .cursor_pointer()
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
                                .cursor_pointer()
                                .label(tr(lang, "mitm.cert.reveal"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.reveal_path(Path::new(&reveal_path));
                                })),
                        )
                        .child(
                            Button::new("mitm-copy-exported-ca")
                                .ghost()
                                .xsmall()
                                .cursor_pointer()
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
                            .cursor_pointer()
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
                            .cursor_pointer()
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
    let normalized_config = tap_status.config.normalized();
    let domains_count = normalized_config.domains.len().to_string();
    let processes_count = normalized_config.processes.len().to_string();
    let bypass_count = normalized_config.bypass_hosts.len().to_string();
    let rules_summary = i18n::fmt(
        lang,
        "mitm.scope.rules_summary",
        &[
            ("domains", domains_count.as_str()),
            ("processes", processes_count.as_str()),
            ("bypass", bypass_count.as_str()),
        ],
    );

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
                .debug_id("settings-mitm-rules")
                .label(tr(lang, "mitm.scope.rules_label"))
                .description(rules_summary)
                .keywords(&[
                    "mitm", "domain", "host", "target", "process", "app", "bypass", "ignore",
                    "pinning", "tls", "rules", "域名", "目标", "进程", "应用", "直通", "忽略",
                    "绕过", "规则",
                ])
                .child(
                    Button::new("mitm-scope-rules-configure")
                        .debug_selector(|| "mitm-scope-rules-configure".into())
                        .outline()
                        .small()
                        .h(control_height)
                        .disabled(busy)
                        .when(!busy, |b| b.cursor_pointer())
                        .label(tr(lang, "mitm.scope.rules_configure"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            open_scope_rules_dialog(this, window, cx);
                        })),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-block-quic")
                .label(tr(lang, "mitm.scope.block_quic_label"))
                .description(tr(lang, "mitm.scope.block_quic_desc"))
                .keywords(&[
                    "mitm", "quic", "udp", "443", "http3", "auto", "自动", "拦截", "回退",
                ])
                .child(
                    Switch::new("mitm-block-quic-switch")
                        .accessibility_label(tr(lang, "mitm.scope.block_quic_label"))
                        .checked(block_quic)
                        .disabled(busy)
                        .when(!busy, |s| s.cursor_pointer())
                        .on_click(cx.listener(|this, checked: &bool, window, cx| {
                            let checked = *checked;
                            this.mitm_page.update(cx, |page, cx| {
                                page.scope_block_quic = checked;
                                cx.notify();
                            });
                            let mut config = this.state.tap_status.config.normalized();
                            config.block_quic = checked;
                            dispatch_scope_config(this, config, false, window, cx);
                        })),
                ),
        )
        .row(
            field()
                .debug_id("settings-mitm-clear-on-start")
                .label(tr(lang, "mitm.scope.clear_on_start_label"))
                .description(tr(lang, "mitm.scope.clear_on_start_desc"))
                .keywords(&[
                    "mitm", "clear", "history", "start", "reset", "flows", "auto", "自动", "清空",
                    "历史", "开启", "抓包", "重置",
                ])
                .child(
                    Switch::new("mitm-clear-on-start-switch")
                        .accessibility_label(tr(lang, "mitm.scope.clear_on_start_label"))
                        .checked(clear_on_start)
                        .disabled(busy)
                        .when(!busy, |s| s.cursor_pointer())
                        .on_click(cx.listener(|this, checked: &bool, window, cx| {
                            let checked = *checked;
                            this.mitm_page.update(cx, |page, cx| {
                                page.scope_clear_on_start = checked;
                                cx.notify();
                            });
                            let mut config = this.state.tap_status.config.normalized();
                            config.clear_on_start = checked;
                            dispatch_scope_config(this, config, false, window, cx);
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
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .w(px(88.))
                                        .h(control_height)
                                        .flex_shrink_0()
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
                        )
                        .child(
                            Button::new("mitm-storage-save")
                                .debug_selector(|| "mitm-storage-save".into())
                                .small()
                                .h(control_height)
                                .outline()
                                .disabled(busy)
                                .when(!busy, |b| b.cursor_pointer())
                                .label(tr(lang, "common.save"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    save_storage_limit(this, window, cx);
                                })),
                        ),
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
                .when(!disabled, |b| b.cursor_pointer())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.state.tap_status.config.scope_mode == mode
                        && this.mitm_page.read(cx).scope_mode == mode
                    {
                        return;
                    }
                    this.mitm_page.update(cx, |page, cx| {
                        page.scope_mode = mode;
                        cx.notify();
                    });
                    let mut config = this.state.tap_status.config.normalized();
                    config.scope_mode = mode;
                    dispatch_scope_config(this, config, false, window, cx);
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
                .when(!disabled, |b| b.cursor_pointer())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.state.tap_status.config.upstream_mode == mode
                        && this.mitm_page.read(cx).scope_upstream_mode == mode
                    {
                        return;
                    }
                    this.mitm_page.update(cx, |page, cx| {
                        page.scope_upstream_mode = mode;
                        cx.notify();
                    });
                    let mut config = this.state.tap_status.config.normalized();
                    config.upstream_mode = mode;
                    dispatch_scope_config(this, config, false, window, cx);
                }))
        }))
}

fn dispatch_scope_config(
    view: &mut MainView,
    config: TapCaptureConfig,
    notify_saved: bool,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let config = config.normalized();
    if let Err(error) = config.validate() {
        window.push_notification(Notification::error(error.message), cx);
        return;
    }
    view.dispatch(UiAction::UpdateTapConfig { config }, cx);
    if notify_saved {
        window.push_notification(Notification::success(tr(lang, "mitm.scope.saved")), cx);
    }
}

fn save_storage_limit(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let raw = view.mitm_page.read(cx).scope_storage_mb.read(cx).value();
    let Some(storage_mb) = validate_storage_mb(&raw) else {
        window.push_notification(
            Notification::error(tr(lang, "mitm.scope.storage_invalid")),
            cx,
        );
        return;
    };
    let mut config = view.state.tap_status.config.normalized();
    config.storage_mb = storage_mb;
    dispatch_scope_config(view, config, true, window, cx);
}

fn open_scope_rules_dialog(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let current = view.state.tap_status.config.normalized();
    let domains_text = format_line_list(&current.domains);
    let processes_text = format_line_list(&current.processes);
    let bypass_text = format_line_list(&current.bypass_hosts);

    let domains_input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder(tr(lang, "mitm.scope.domains_placeholder"))
            .rows(4)
            .default_value(domains_text)
    });
    let processes_input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder(tr(lang, "mitm.scope.processes_placeholder"))
            .rows(3)
            .default_value(processes_text)
    });
    let bypass_input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder(tr(lang, "mitm.scope.bypass_placeholder"))
            .rows(3)
            .default_value(bypass_text)
    });

    let owner = cx.entity();
    window.open_dialog(cx, move |dialog, _, cx| {
        let mono = cx.theme().mono_font_family.clone();
        let fg = cx.theme().foreground;
        let secondary = secondary_text_color(cx);
        let busy = owner.read(cx).state.tap_busy;

        let rule_field = |debug_id: &'static str,
                          label_key: &'static str,
                          desc_key: &'static str,
                          textarea: &Entity<TextareaState>,
                          height: Pixels| {
            v_flex()
                .debug_selector(move || debug_id.into())
                .w_full()
                .gap(px(6.))
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .line_height(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(tr(lang, label_key)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .line_height(px(17.))
                                .text_color(secondary)
                                .child(tr(lang, desc_key)),
                        ),
                )
                .child(
                    Textarea::new(textarea)
                        .font_family(mono.clone())
                        .disabled(busy)
                        .h(height),
                )
        };

        let body = div()
            .id("mitm-scope-rules-dialog-scroll")
            .debug_selector(|| "mitm-scope-rules-dialog-scroll".into())
            .w_full()
            .max_h(px(440.))
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .px(px(2.))
                    .py(px(2.))
                    .child(rule_field(
                        "settings-mitm-domains",
                        "mitm.scope.domains_label",
                        "mitm.scope.domains_desc",
                        &domains_input,
                        px(96.),
                    ))
                    .child(rule_field(
                        "settings-mitm-processes",
                        "mitm.scope.processes_label",
                        "mitm.scope.processes_desc",
                        &processes_input,
                        px(80.),
                    ))
                    .child(rule_field(
                        "settings-mitm-bypass",
                        "mitm.scope.bypass_label",
                        "mitm.scope.bypass_desc",
                        &bypass_input,
                        px(80.),
                    )),
            );

        let reset_owner = owner.clone();
        let reset_domains = domains_input.clone();
        let reset_processes = processes_input.clone();
        let reset_bypass = bypass_input.clone();

        let save_owner = owner.clone();
        let save_domains = domains_input.clone();
        let save_processes = processes_input.clone();
        let save_bypass = bypass_input.clone();

        dialog
            .title(tr(lang, "mitm.scope.rules_dialog_title"))
            .width(px(560.))
            .child(body)
            .footer(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        Button::new("mitm-scope-reset")
                            .debug_selector(|| "mitm-scope-reset".into())
                            .outline()
                            .disabled(busy)
                            .when(!busy, |b| b.cursor_pointer())
                            .label(tr(lang, "mitm.scope.reset"))
                            .on_click(move |_, window, cx| {
                                let saved =
                                    reset_owner.read(cx).state.tap_status.config.normalized();
                                let domains = format_line_list(&saved.domains);
                                let processes = format_line_list(&saved.processes);
                                let bypass = format_line_list(&saved.bypass_hosts);
                                reset_domains
                                    .update(cx, |input, cx| input.set_value(domains, window, cx));
                                reset_processes
                                    .update(cx, |input, cx| input.set_value(processes, window, cx));
                                reset_bypass
                                    .update(cx, |input, cx| input.set_value(bypass, window, cx));
                            }),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("mitm-scope-rules-cancel")
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, "common.cancel"))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("mitm-scope-save")
                                    .debug_selector(|| "mitm-scope-save".into())
                                    .primary()
                                    .loading(busy)
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .icon(IconName::Check)
                                    .label(tr(lang, "mitm.scope.save_apply"))
                                    .on_click(move |_, window, cx| {
                                        let domains =
                                            parse_line_list(&save_domains.read(cx).value());
                                        let processes =
                                            parse_line_list(&save_processes.read(cx).value());
                                        let bypass_hosts =
                                            parse_line_list(&save_bypass.read(cx).value());
                                        let mut config = save_owner
                                            .read(cx)
                                            .state
                                            .tap_status
                                            .config
                                            .normalized();
                                        config.domains = domains;
                                        config.processes = processes;
                                        config.bypass_hosts = bypass_hosts;
                                        let config = config.normalized();
                                        if let Err(error) = config.validate() {
                                            window.push_notification(
                                                Notification::error(error.message),
                                                cx,
                                            );
                                            return;
                                        }
                                        save_owner.update(cx, |this, cx| {
                                            this.mitm_page.update(cx, |page, cx| {
                                                page.apply_config_to_scope_form(
                                                    &config, window, cx,
                                                );
                                                cx.notify();
                                            });
                                            this.dispatch(UiAction::UpdateTapConfig { config }, cx);
                                        });
                                        window.push_notification(
                                            Notification::success(tr(lang, "mitm.scope.saved")),
                                            cx,
                                        );
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
    });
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
                            .cursor_pointer()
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
                            .cursor_pointer()
                            .label(tr(lang, "mitm.cert.qr_dialog.close"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
