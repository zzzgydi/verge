use std::path::{Path, PathBuf};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    notification::Notification,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{ca_trust_badge, section_bar, semantic_pill};
use crate::appearance::{self, metrics};
use crate::domain::TapScopeMode;
use crate::i18n::{self, Lang, tr};
use crate::pages::selectable_text;
use crate::tap::TapUpstreamMode;
use crate::ui::UiAction;
use crate::view::MainView;

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
    let tap_status = &view.state.tap_status;
    let busy = view.state.tap_busy;
    let exported_path = view.state.tap_last_exported_path.clone();

    let state = view.mitm_page.read(cx);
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

    let running_route_info = if tap_status.running {
        let proxy = tap_status.proxy_addr.as_deref().unwrap_or("127.0.0.1");
        let return_suffix = tap_status
            .return_port
            .map(|port| format!(" (:{port})"))
            .unwrap_or_default();
        match tap_status.config.upstream_mode {
            TapUpstreamMode::MihomoLoopback => Some(format!(
                "Mihomo → Verge-Tap ({proxy}) → verge-tap-return{return_suffix}"
            )),
            TapUpstreamMode::Direct => Some(format!(
                "Mihomo → Verge-Tap ({proxy}) → verge-tap-return{return_suffix} → DIRECT"
            )),
        }
    } else {
        None
    };

    div()
        .id("mitm-scope-scroll")
        .debug_selector(|| "mitm-scope-scroll".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .pb(px(28.))
                .when_some(running_route_info, |col, route_info| {
                    col.child(
                        section_bar(cx)
                            .child(div().child(tr(lang, "mitm.scope.routing_bar")))
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .font_medium()
                                    .text_color(cx.theme().success)
                                    .child(route_info),
                            ),
                    )
                })
                .child(
                    section_bar(cx)
                        .child(div().child(tr(lang, "mitm.cert.section_title")))
                        .child(semantic_pill(trust_label, trust_color, cx)),
                )
                .child(
                    setting_row(hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.cert.title")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.cert.desc")),
                                )
                                .child(
                                    div()
                                        .pt_1()
                                        .font_family(mono.clone())
                                        .text_size(px(11.5))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(selectable_text("mitm-ca-path-text", ca_path)),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("mitm-trust-ca-btn")
                                        .debug_selector(|| "mitm-trust-ca-btn".into())
                                        .primary()
                                        .small()
                                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                        .loading(busy)
                                        .disabled(busy || !has_ca_file)
                                        .icon(IconName::Check)
                                        .label(tr(lang, "mitm.cert.trust_action"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.dispatch(UiAction::InstallTapCaCert, cx);
                                        })),
                                )
                                .child(
                                    Button::new("mitm-export-ca-btn")
                                        .debug_selector(|| "mitm-export-ca-btn".into())
                                        .outline()
                                        .small()
                                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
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
                                            .ghost()
                                            .small()
                                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                            .icon(IconName::Copy)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_ca_path.clone(),
                                                ));
                                                window.push_notification(
                                                    Notification::success(tr(
                                                        this.lang(),
                                                        "common.copied",
                                                    )),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        ),
                )
                .when_some(exported_path, |col, path| {
                    let reveal_path = path.clone();
                    let copy_path = path.clone();
                    col.child(
                        h_flex()
                            .w_full()
                            .px(px(18.))
                            .py(px(9.))
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .bg(appearance::well_background(cx))
                            .border_b_1()
                            .border_color(hairline.opacity(0.75))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(cx.theme().success)
                                    .child(i18n::fmt(
                                        lang,
                                        "mitm.cert.exported",
                                        &[("path", &path)],
                                    )),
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
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_path.clone(),
                                                ));
                                                window.push_notification(
                                                    Notification::success(tr(
                                                        this.lang(),
                                                        "common.copied",
                                                    )),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                })
                .child(
                    setting_row(hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.cert.mobile_title")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.cert.mobile_desc")),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(cx.theme().muted)
                                        .border_1()
                                        .border_color(hairline.opacity(0.8))
                                        .font_family(mono.clone())
                                        .text_xs()
                                        .child(cert_download_url),
                                )
                                .child(
                                    Button::new("mitm-copy-cert-url")
                                        .outline()
                                        .small()
                                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                        .icon(IconName::Copy)
                                        .label(tr(lang, "mitm.action.copy"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_cert_url.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success(tr(
                                                    this.lang(),
                                                    "common.copied",
                                                )),
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .child(section_bar(cx).child(div().child(tr(lang, "mitm.scope.section_title"))))
                .child(
                    setting_row(hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.scope.mode_label")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.scope.mode_desc")),
                                ),
                        )
                        .child(render_mode_toggle(scope_mode, busy, lang, cx)),
                )
                .child(
                    setting_row(hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.scope.upstream_label")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.scope.upstream_desc")),
                                ),
                        )
                        .child(render_upstream_toggle(upstream_mode, busy, lang, cx)),
                )
                .child(
                    setting_block_row(hairline).child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(tr(lang, "mitm.scope.domains_label")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "mitm.scope.domains_desc")),
                            )
                            .child(
                                div().pt_1().child(
                                    Textarea::new(&domains_input)
                                        .font_family(mono.clone())
                                        .disabled(busy)
                                        .h(px(92.)),
                                ),
                            ),
                    ),
                )
                .child(
                    setting_block_row(hairline).child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(tr(lang, "mitm.scope.processes_label")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "mitm.scope.processes_desc")),
                            )
                            .child(
                                div().pt_1().child(
                                    Textarea::new(&processes_input)
                                        .font_family(mono.clone())
                                        .disabled(busy)
                                        .h(px(76.)),
                                ),
                            ),
                    ),
                )
                .child(
                    setting_block_row(hairline).child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(tr(lang, "mitm.scope.bypass_label")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "mitm.scope.bypass_desc")),
                            )
                            .child(
                                div().pt_1().child(
                                    Textarea::new(&bypass_input)
                                        .font_family(mono)
                                        .disabled(busy)
                                        .h(px(76.)),
                                ),
                            ),
                    ),
                )
                .child(
                    setting_row(hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.scope.block_quic_label")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.scope.block_quic_desc")),
                                ),
                        )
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
                .child(
                    setting_row(hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.scope.storage_label")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.scope.storage_desc")),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .w(px(110.))
                                        .child(Input::new(&storage_input).small().disabled(busy)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("MB"),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .px(px(18.))
                        .py(px(14.))
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("mitm-scope-reset")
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
                ),
        )
        .into_any_element()
}

fn render_mode_toggle(
    current: TapScopeMode,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const MODES: [TapScopeMode; 2] = [TapScopeMode::Targeted, TapScopeMode::AllHttp];
    h_flex()
        .id("mitm-scope-mode-group")
        .flex_shrink_0()
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(MODES.map(|mode| {
            let active = current == mode;
            let (id, label_key) = match mode {
                TapScopeMode::Targeted => ("mitm-mode-targeted", "mitm.scope.mode_targeted"),
                TapScopeMode::AllHttp => ("mitm-mode-all", "mitm.scope.mode_all"),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .h_full()
                .px_2p5()
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .disabled(disabled)
                .selected(active)
                .label(tr(lang, label_key))
                .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                .when(active, |btn| {
                    btn.bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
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
) -> impl IntoElement {
    const MODES: [TapUpstreamMode; 2] = [TapUpstreamMode::MihomoLoopback, TapUpstreamMode::Direct];
    h_flex()
        .id("mitm-scope-upstream-group")
        .debug_selector(|| "mitm-scope-upstream-group".into())
        .flex_shrink_0()
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(MODES.map(|mode| {
            let active = current == mode;
            let (id, label_key) = match mode {
                TapUpstreamMode::MihomoLoopback => {
                    ("mitm-upstream-loopback", "mitm.scope.upstream_loopback")
                }
                TapUpstreamMode::Direct => ("mitm-upstream-direct", "mitm.scope.upstream_direct"),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .h_full()
                .px_2p5()
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .disabled(disabled)
                .selected(active)
                .label(tr(lang, label_key))
                .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                .when(active, |btn| {
                    btn.bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mitm_page.update(cx, |page, cx| {
                        page.scope_upstream_mode = mode;
                        cx.notify();
                    });
                }))
        }))
}

fn setting_row(hairline: Hsla) -> Div {
    h_flex()
        .w_full()
        .px(px(18.))
        .py(px(12.))
        .gap_4()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(hairline.opacity(0.7))
}

fn setting_block_row(hairline: Hsla) -> Div {
    v_flex()
        .w_full()
        .px(px(18.))
        .py(px(12.))
        .border_b_1()
        .border_color(hairline.opacity(0.7))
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
