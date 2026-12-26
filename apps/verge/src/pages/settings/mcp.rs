use super::components::{
    SettingsSearch, SettingsSection, field, secondary_text_color, segmented_group, segmented_option,
};
use crate::{
    appearance::{self, metrics},
    domain::{
        DEFAULT_MCP_PORT, MAX_MCP_PORT, MCP_SCOPE_WRITE, MIN_MCP_PORT, McpAccessMode,
        McpAuditEntry, McpAuthKind, McpSettings, McpSnapshot, PendingMcpAuthRequest,
    },
    i18n::{self, Lang, tr},
    pages::components::{status_pill, tag_pill},
    ui::UiAction,
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::json;

const MAX_VISIBLE_AUDIT_ENTRIES: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum McpClientSnippetKind {
    OAuthUrl,
    Cursor,
    Claude,
    Codex,
    OpenCode,
    DeepSeekHarness,
    KimiCode,
    MiniMaxCode,
    GrokBuild,
    Antigravity,
    Pi,
}

pub(crate) const MCP_CLIENTS: [McpClientSnippetKind; 10] = [
    McpClientSnippetKind::Cursor,
    McpClientSnippetKind::Claude,
    McpClientSnippetKind::Codex,
    McpClientSnippetKind::OpenCode,
    McpClientSnippetKind::DeepSeekHarness,
    McpClientSnippetKind::KimiCode,
    McpClientSnippetKind::MiniMaxCode,
    McpClientSnippetKind::GrokBuild,
    McpClientSnippetKind::Antigravity,
    McpClientSnippetKind::Pi,
];

impl McpClientSnippetKind {
    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::OAuthUrl => "OAuth URL",
            Self::Cursor => "Cursor",
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::DeepSeekHarness => "DeepSeek Harness",
            Self::KimiCode => "Kimi Code",
            Self::MiniMaxCode => "MiniMax Code",
            Self::GrokBuild => "Grok Build",
            Self::Antigravity => "Antigravity",
            Self::Pi => "Pi",
        }
    }

    pub(crate) fn config_hint(self) -> &'static str {
        match self {
            Self::OAuthUrl => "Streamable HTTP URL",
            Self::Cursor => ".cursor/mcp.json (JSON)",
            Self::Claude => ".mcp.json / ~/.claude.json (JSON)",
            Self::Codex => "~/.codex/config.toml (TOML)",
            Self::OpenCode => "opencode.json (JSON)",
            Self::DeepSeekHarness => "mcp.json (JSON)",
            Self::KimiCode => "~/.kimi/mcp.json (JSON)",
            Self::MiniMaxCode => "mcp.json (JSON)",
            Self::GrokBuild => "~/.grok/mcp.json (JSON)",
            Self::Antigravity => "mcp_config.json (JSON)",
            Self::Pi => "~/.pi/agent/mcp.json (JSON)",
        }
    }
}

pub(crate) struct McpForm {
    pub(crate) port: Entity<InputState>,
    applied_port: Option<u16>,
    pub(crate) reveal_static_token: bool,
    pub(crate) selected_client: McpClientSnippetKind,
}

impl McpForm {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        let default_port = DEFAULT_MCP_PORT.to_string();
        Self {
            port: cx.new(|cx| InputState::new(window, cx).placeholder(default_port)),
            applied_port: None,
            reveal_static_token: false,
            selected_client: McpClientSnippetKind::Cursor,
        }
    }

    pub(crate) fn sync(
        &mut self,
        settings: Option<&McpSettings>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(settings) = settings else {
            return;
        };
        if self.applied_port != Some(settings.port) {
            let clean = self
                .applied_port
                .is_none_or(|port| self.port.read(cx).value().as_str() == port.to_string());
            if clean {
                self.port.update(cx, |input, cx| {
                    input.set_value(settings.port.to_string(), window, cx)
                });
            }
            self.applied_port = Some(settings.port);
        }
        if !settings.static_token_enabled {
            self.reveal_static_token = false;
        }
    }
}

pub(crate) fn mask_static_token(token: &str) -> String {
    if token.starts_with("vrg_") {
        "vrg_••••••".into()
    } else {
        "••••••".into()
    }
}

pub(crate) fn effective_endpoint_url(snapshot: &McpSnapshot) -> String {
    snapshot
        .bound_url
        .clone()
        .unwrap_or_else(|| format!("http://127.0.0.1:{}/mcp", snapshot.settings.port))
}

pub(crate) fn active_static_token(snapshot: &McpSnapshot) -> Option<&str> {
    snapshot
        .settings
        .static_token_enabled
        .then_some(snapshot.static_token.as_deref())
        .flatten()
        .filter(|token| !token.is_empty())
}

fn escape_toml_basic_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn build_http_mcp_servers_json(url: &str, static_token: Option<&str>) -> String {
    let server = match static_token {
        Some(token) => json!({
            "type": "http",
            "url": url,
            "headers": {
                "Authorization": format!("Bearer {token}")
            }
        }),
        None => json!({
            "type": "http",
            "url": url
        }),
    };
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "verge": server
        }
    }))
    .unwrap_or_else(|_| url.to_owned())
}

pub(crate) fn build_client_snippet(
    kind: McpClientSnippetKind,
    url: &str,
    static_token: Option<&str>,
) -> String {
    match kind {
        McpClientSnippetKind::OAuthUrl => url.to_owned(),
        McpClientSnippetKind::Cursor => {
            let server = match static_token {
                Some(token) => json!({
                    "url": url,
                    "headers": {
                        "Authorization": format!("Bearer {token}")
                    }
                }),
                None => json!({ "url": url }),
            };
            serde_json::to_string_pretty(&json!({
                "mcpServers": {
                    "verge": server
                }
            }))
            .unwrap_or_else(|_| url.to_owned())
        }
        McpClientSnippetKind::Claude
        | McpClientSnippetKind::DeepSeekHarness
        | McpClientSnippetKind::KimiCode
        | McpClientSnippetKind::MiniMaxCode
        | McpClientSnippetKind::GrokBuild
        | McpClientSnippetKind::Pi => build_http_mcp_servers_json(url, static_token),
        McpClientSnippetKind::Codex => {
            let escaped_url = escape_toml_basic_string(url);
            match static_token {
                Some(token) => {
                    let escaped_token = escape_toml_basic_string(token);
                    format!(
                        "[mcp_servers.verge]\nurl = \"{escaped_url}\"\nhttp_headers = {{ Authorization = \"Bearer {escaped_token}\" }}\n"
                    )
                }
                None => format!("[mcp_servers.verge]\nurl = \"{escaped_url}\"\n"),
            }
        }
        McpClientSnippetKind::OpenCode => {
            let server = match static_token {
                Some(token) => json!({
                    "type": "remote",
                    "url": url,
                    "enabled": true,
                    "headers": {
                        "Authorization": format!("Bearer {token}")
                    }
                }),
                None => json!({
                    "type": "remote",
                    "url": url,
                    "enabled": true
                }),
            };
            serde_json::to_string_pretty(&json!({
                "mcp": {
                    "verge": server
                }
            }))
            .unwrap_or_else(|_| url.to_owned())
        }
        McpClientSnippetKind::Antigravity => {
            let server = match static_token {
                Some(token) => json!({
                    "serverUrl": url,
                    "headers": {
                        "Authorization": format!("Bearer {token}")
                    }
                }),
                None => json!({ "serverUrl": url }),
            };
            serde_json::to_string_pretty(&json!({
                "mcpServers": {
                    "verge": server
                }
            }))
            .unwrap_or_else(|_| url.to_owned())
        }
    }
}

pub(crate) fn display_client_name(lang: Lang, entry: &McpAuditEntry) -> String {
    if entry.auth_kind == McpAuthKind::StaticToken {
        tr(lang, "mcp.audit.static_token").to_owned()
    } else if entry.client_name.trim().is_empty() {
        tr(lang, "common.unknown").to_owned()
    } else {
        entry.client_name.clone()
    }
}

pub(crate) fn format_mcp_activity_toast(lang: Lang, entry: &McpAuditEntry) -> String {
    let client = display_client_name(lang, entry);
    let summary = if entry.summary.trim().is_empty() {
        entry.target.as_str()
    } else {
        entry.summary.trim()
    };
    i18n::fmt_mcp_activity_toast(lang, &client, summary)
}

fn format_grant_time(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "-".into())
}

fn format_audit_time(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|dt| {
            let local = dt.with_timezone(&chrono::Local);
            let today = chrono::Local::now().date_naive();
            if local.date_naive() == today {
                local.format("%H:%M:%S").to_string()
            } else {
                local.format("%m-%d %H:%M").to_string()
            }
        })
        .unwrap_or_else(|| "-".into())
}

impl MainView {
    pub(crate) fn submit_mcp_port(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.mcp_form.port.read(cx).value();
        let parsed = raw
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| (MIN_MCP_PORT..=MAX_MCP_PORT).contains(port));
        let Some(port) = parsed else {
            window.push_notification(Notification::error(tr(self.lang(), "mcp.port.invalid")), cx);
            return;
        };
        let Some(mut settings) = self
            .state
            .mcp_snapshot
            .as_ref()
            .map(|snapshot| snapshot.settings.clone())
        else {
            return;
        };
        settings.port = port;
        match settings.validate() {
            Ok(()) => self.dispatch(UiAction::UpdateMcpSettings(settings), cx),
            Err(error) => window.push_notification(Notification::error(error.message), cx),
        }
    }

    pub fn confirm_rotate_mcp_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(tr(lang, "mcp.rotate_dialog.title"))
                .description(tr(lang, "mcp.rotate_dialog.desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "mcp.static_token.rotate"))
                        .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch(UiAction::RotateMcpStaticToken, cx);
                    });
                    true
                })
        });
    }

    pub fn open_mcp_auth_dialog(
        &mut self,
        request: PendingMcpAuthRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let global_read_write = self
            .state
            .mcp_snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.settings.access_mode == McpAccessMode::ReadWrite);
        let wants_write = request
            .requested_scopes
            .iter()
            .any(|scope| scope == MCP_SCOPE_WRITE);
        let grant_write_state = cx.new(|_| global_read_write && wants_write);
        let observation = std::rc::Rc::new(cx.observe(&grant_write_state, |_, _, cx| cx.notify()));
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let _observation = &observation;
            let grant_write = *grant_write_state.read(cx) && global_read_write;
            let mono = cx.theme().mono_font_family.clone();
            let request_id_approve = request.request_id.clone();
            let request_id_deny = request.request_id.clone();
            let approve_owner = owner.clone();
            let deny_owner = owner.clone();
            let draft_ro = grant_write_state.clone();
            let draft_rw = grant_write_state.clone();

            let mut body = v_flex()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().foreground)
                        .child(i18n::fmt_mcp_auth_dialog_desc(lang, &request.client_name)),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "mcp.auth_dialog.callback")),
                        )
                        .child(
                            div()
                                .font_family(mono)
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(request.redirect_uri.clone()),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "mcp.auth_dialog.scope")),
                        )
                        .child(
                            segmented_group(cx)
                                .child(
                                    segmented_option(
                                        "mcp-auth-scope-ro",
                                        tr(lang, "mcp.access_mode.readonly"),
                                        !grant_write,
                                        cx,
                                    )
                                    .debug_selector(|| "mcp-auth-scope-ro".into())
                                    .cursor_pointer()
                                    .on_click(
                                        move |_, _, cx| {
                                            draft_ro.update(cx, |value, cx| {
                                                *value = false;
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                                .child(
                                    segmented_option(
                                        "mcp-auth-scope-rw",
                                        tr(lang, "mcp.access_mode.readwrite"),
                                        grant_write,
                                        cx,
                                    )
                                    .debug_selector(|| "mcp-auth-scope-rw".into())
                                    .disabled(!global_read_write)
                                    .when(global_read_write, |b| b.cursor_pointer())
                                    .on_click(
                                        move |_, _, cx| {
                                            if !global_read_write {
                                                return;
                                            }
                                            draft_rw.update(cx, |value, cx| {
                                                *value = true;
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                        ),
                );

            if !global_read_write {
                body = body.child(
                    div()
                        .p_2p5()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "mcp.auth_dialog.readonly_locked")),
                );
            }

            dialog
                .title(tr(lang, "mcp.auth_dialog.title"))
                .width(px(480.))
                .child(body)
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("mcp-auth-dialog-deny")
                                .debug_selector(|| "mcp-auth-dialog-deny".into())
                                .outline()
                                .cursor_pointer()
                                .label(tr(lang, "mcp.auth_dialog.deny"))
                                .on_click(move |_, window, cx| {
                                    deny_owner.update(cx, |this, cx| {
                                        this.dispatch(
                                            UiAction::ResolveMcpAuthRequest {
                                                request_id: request_id_deny.clone(),
                                                approved: false,
                                                grant_write: false,
                                            },
                                            cx,
                                        );
                                    });
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("mcp-auth-dialog-approve")
                                .debug_selector(|| "mcp-auth-dialog-approve".into())
                                .primary()
                                .cursor_pointer()
                                .label(tr(lang, "mcp.auth_dialog.approve"))
                                .on_click(move |_, window, cx| {
                                    approve_owner.update(cx, |this, cx| {
                                        this.dispatch(
                                            UiAction::ResolveMcpAuthRequest {
                                                request_id: request_id_approve.clone(),
                                                approved: true,
                                                grant_write,
                                            },
                                            cx,
                                        );
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    pub(crate) fn open_mcp_clients_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (lang, busy, active_clients) = {
                let view = owner.read(cx);
                let lang = view.lang();
                let busy = view.is_pending(&["mcp_write"]);
                let clients: Vec<_> = view
                    .state
                    .mcp_snapshot
                    .as_ref()
                    .map(|snapshot| {
                        snapshot
                            .clients
                            .iter()
                            .filter(|client| !client.revoked)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                (lang, busy, clients)
            };
            let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
            let secondary = secondary_text_color(cx);
            let border = cx.theme().border.opacity(0.6);

            let body: AnyElement = if active_clients.is_empty() {
                div()
                    .debug_selector(|| "mcp-clients-empty".into())
                    .w_full()
                    .py_6()
                    .px_2()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(secondary)
                    .text_center()
                    .child(tr(lang, "mcp.clients.empty"))
                    .into_any_element()
            } else {
                let total = active_clients.len();
                div()
                    .id("mcp-clients-dialog-scroll")
                    .debug_selector(|| "mcp-clients-dialog-scroll".into())
                    .w_full()
                    .max_h(px(400.))
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex().w_full().children(
                            active_clients.into_iter().enumerate().map(|(ix, client)| {
                                let has_write =
                                    client.scopes.iter().any(|scope| scope == MCP_SCOPE_WRITE);
                                let scope_label = tr(
                                    lang,
                                    if has_write {
                                        "mcp.clients.scope_readwrite"
                                    } else {
                                        "mcp.clients.scope_readonly"
                                    },
                                );
                                let time_desc = match client.last_used_at {
                                    Some(ts) => {
                                        i18n::fmt_mcp_client_last_used(lang, &format_grant_time(ts))
                                    }
                                    None => i18n::fmt_mcp_client_authorized(
                                        lang,
                                        &format_grant_time(client.created_at),
                                    ),
                                };
                                let client_id = client.client_id.clone();
                                let selector: SharedString =
                                    format!("mcp-revoke-client-{client_id}").into();
                                let debug_selector = selector.clone();
                                let revoke_owner = owner.clone();
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .py(px(10.))
                                    .when(ix + 1 < total, |row| {
                                        row.border_b_1().border_color(border)
                                    })
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .line_height(px(20.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().foreground)
                                                    .child(client.client_name),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .line_height(px(17.))
                                                    .text_color(secondary)
                                                    .child(time_desc),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap_2()
                                            .child(tag_pill(scope_label, has_write, cx))
                                            .child(
                                                Button::new(selector)
                                                    .debug_selector(move || {
                                                        debug_selector.to_string()
                                                    })
                                                    .small()
                                                    .h(control_height)
                                                    .outline()
                                                    .danger()
                                                    .disabled(busy)
                                                    .when(!busy, |b| b.cursor_pointer())
                                                    .label(tr(lang, "mcp.clients.revoke"))
                                                    .on_click(move |_, _, cx| {
                                                        revoke_owner.update(cx, |this, cx| {
                                                            this.dispatch(
                                                                UiAction::RevokeMcpClient(
                                                                    client_id.clone(),
                                                                ),
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            ),
                                    )
                            }),
                        ),
                    )
                    .into_any_element()
            };

            dialog
                .title(tr(lang, "mcp.clients.row_label"))
                .width(px(520.))
                .child(body)
                .footer(
                    h_flex().justify_end().child(
                        Button::new("mcp-clients-dialog-close")
                            .debug_selector(|| "mcp-clients-dialog-close".into())
                            .outline()
                            .cursor_pointer()
                            .label(tr(lang, "common.close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    pub(crate) fn open_mcp_audit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (lang, busy, recent_calls) = {
                let view = owner.read(cx);
                let lang = view.lang();
                let busy = view.is_pending(&["mcp_write"]);
                let calls = view
                    .state
                    .mcp_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.recent_calls.clone())
                    .unwrap_or_default();
                (lang, busy, calls)
            };
            let total_calls = recent_calls.len();
            let mono = cx.theme().mono_font_family.clone();
            let secondary = secondary_text_color(cx);
            let border = cx.theme().border.opacity(0.6);

            let body: AnyElement = if recent_calls.is_empty() {
                div()
                    .debug_selector(|| "mcp-audit-empty".into())
                    .w_full()
                    .py_6()
                    .px_2()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(secondary)
                    .text_center()
                    .child(tr(lang, "mcp.audit.empty_hint"))
                    .into_any_element()
            } else {
                let visible_count = total_calls.min(MAX_VISIBLE_AUDIT_ENTRIES);
                let mut container = v_flex().w_full().gap_2();
                if total_calls > MAX_VISIBLE_AUDIT_ENTRIES {
                    container = container.child(
                        div()
                            .text_xs()
                            .text_color(secondary)
                            .child(i18n::fmt_mcp_audit_showing(
                                lang,
                                MAX_VISIBLE_AUDIT_ENTRIES,
                                total_calls,
                            )),
                    );
                }
                container = container.child(
                    div()
                        .id("mcp-audit-dialog-scroll")
                        .debug_selector(|| "mcp-audit-dialog-scroll".into())
                        .w_full()
                        .max_h(px(420.))
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(
                            v_flex().w_full().children(
                                recent_calls
                                    .iter()
                                    .take(MAX_VISIBLE_AUDIT_ENTRIES)
                                    .enumerate()
                                    .map(|(ix, entry)| {
                                        let client_label = display_client_name(lang, entry);
                                        let title = format!("{client_label} · {}", entry.target);
                                        let status_color = if entry.ok {
                                            cx.theme().success
                                        } else {
                                            cx.theme().danger
                                        };
                                        let status_text = tr(
                                            lang,
                                            if entry.ok {
                                                "mcp.audit.ok"
                                            } else {
                                                "mcp.audit.failed"
                                            },
                                        );
                                        let time_text = format_audit_time(entry.timestamp);
                                        let mono_time = mono.clone();
                                        let row_debug = format!("mcp-audit-entry-{}", entry.id);
                                        h_flex()
                                            .debug_selector(move || row_debug.clone())
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .py(px(10.))
                                            .when(ix + 1 < visible_count, |row| {
                                                row.border_b_1().border_color(border)
                                            })
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .line_height(px(20.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(cx.theme().foreground)
                                                            .child(title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .line_height(px(17.))
                                                            .text_color(secondary)
                                                            .child(entry.summary.clone()),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap_2()
                                                    .when(entry.write_action, |row| {
                                                        row.child(tag_pill(
                                                            tr(lang, "mcp.audit.write"),
                                                            true,
                                                            cx,
                                                        ))
                                                    })
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .size(px(6.))
                                                                    .rounded_full()
                                                                    .bg(status_color),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(status_color)
                                                                    .child(status_text),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(mono_time)
                                                            .font_features(
                                                                appearance::tabular_nums(),
                                                            )
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(time_text),
                                                    ),
                                            )
                                    }),
                            ),
                        ),
                );
                container.into_any_element()
            };

            let clear_owner = owner.clone();
            let can_clear = total_calls > 0 && !busy;
            dialog
                .title(tr(lang, "mcp.audit.summary_label"))
                .width(px(560.))
                .child(body)
                .footer(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Button::new("mcp-clear-audit")
                                .debug_selector(|| "mcp-clear-audit".into())
                                .outline()
                                .disabled(!can_clear)
                                .when(can_clear, |b| b.cursor_pointer())
                                .label(tr(lang, "mcp.audit.clear"))
                                .on_click(move |_, _, cx| {
                                    clear_owner.update(cx, |this, cx| {
                                        this.dispatch(UiAction::ClearMcpAuditLog, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("mcp-audit-dialog-close")
                                .debug_selector(|| "mcp-audit-dialog-close".into())
                                .outline()
                                .cursor_pointer()
                                .label(tr(lang, "common.close"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }
}

pub(super) fn render(
    view: &MainView,
    _search: &SettingsSearch,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    let lang = view.lang();
    let category_label = tr(lang, "settings.nav.mcp");
    let Some(snapshot) = view.state.mcp_snapshot.clone() else {
        let section = SettingsSection::new()
            .id("settings-mcp-service")
            .category(category_label)
            .title(tr(lang, "mcp.section.service"))
            .subtitle(tr(lang, "mcp.section.service.desc"))
            .notice(super::super::skeleton_rows(4));
        return vec![section];
    };

    let busy = view.is_pending(&["mcp_write"]);
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let mono = cx.theme().mono_font_family.clone();
    let endpoint_url = effective_endpoint_url(&snapshot);
    let active_token = active_static_token(&snapshot).map(str::to_owned);

    let status_badge = if snapshot.running {
        status_pill(cx.theme().success, tr(lang, "mcp.status.running"), cx)
    } else if snapshot.settings.enabled && snapshot.last_error.is_some() {
        status_pill(cx.theme().danger, tr(lang, "mcp.status.error"), cx)
    } else {
        status_pill(
            cx.theme().muted_foreground,
            tr(lang, "mcp.status.stopped"),
            cx,
        )
    };

    let access_desc = match snapshot.settings.access_mode {
        McpAccessMode::ReadOnly => tr(lang, "mcp.access_mode.readonly.desc"),
        McpAccessMode::ReadWrite => tr(lang, "mcp.access_mode.readwrite.desc"),
    };

    let settings_for_switch = snapshot.settings.clone();
    let endpoint_for_copy = endpoint_url.clone();
    let mono_endpoint = mono.clone();

    let mut service_section =
        SettingsSection::new()
            .id("settings-mcp-service")
            .category(category_label)
            .title(tr(lang, "mcp.section.service"))
            .subtitle(tr(lang, "mcp.section.service.desc"))
            .row(
                field()
                    .label(tr(lang, "mcp.service.label"))
                    .description(tr(lang, "mcp.service.desc"))
                    .keywords(&[
                        "mcp",
                        "ai",
                        "server",
                        "http",
                        "streamable",
                        "local",
                        "服务",
                        "开关",
                        "本地",
                    ])
                    .child(
                        h_flex().items_center().gap_2p5().child(status_badge).child(
                            div().debug_selector(|| "mcp-enabled-switch".into()).child(
                                Switch::new("mcp-enabled-switch")
                                    .accessibility_label(tr(lang, "mcp.service.label"))
                                    .checked(snapshot.settings.enabled)
                                    .disabled(busy)
                                    .when(!busy, |s| s.cursor_pointer())
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        let mut updated = settings_for_switch.clone();
                                        updated.enabled = *checked;
                                        this.dispatch(UiAction::UpdateMcpSettings(updated), cx);
                                    })),
                            ),
                        ),
                    ),
            )
            .when_row(snapshot.running, || {
                let copy_url = endpoint_for_copy.clone();
                field()
                    .label(tr(lang, "mcp.endpoint.label"))
                    .description(tr(lang, "mcp.endpoint.desc"))
                    .keywords(&[
                        "mcp",
                        "url",
                        "endpoint",
                        "http",
                        "localhost",
                        "127.0.0.1",
                        "地址",
                        "复制",
                    ])
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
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
                                    .font_features(appearance::tabular_nums())
                                    .child(
                                        crate::pages::selectable_text(
                                            "mcp-endpoint-url",
                                            endpoint_for_copy,
                                        )
                                        .font_family(mono_endpoint)
                                        .text_xs()
                                        .text_color(cx.theme().foreground),
                                    ),
                            )
                            .child(
                                Button::new("mcp-copy-endpoint")
                                    .debug_selector(|| "mcp-copy-endpoint".into())
                                    .small()
                                    .w(control_height)
                                    .h(control_height)
                                    .outline()
                                    .cursor_pointer()
                                    .icon(IconName::Copy)
                                    .accessibility_label(tr(lang, "common.copy"))
                                    .tooltip(tr(lang, "common.copy"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_url.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(
                                                this.lang(),
                                                "mcp.toast.endpoint_copied",
                                            )),
                                            cx,
                                        );
                                    })),
                            ),
                    )
            })
            .row(
                field()
                    .label(tr(lang, "mcp.port.label"))
                    .description(tr(lang, "mcp.port.desc"))
                    .keywords(&["mcp", "port", "listen", "127.0.0.1", "端口", "监听"])
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .debug_selector(|| "mcp-port-input".into())
                                    .w(px(100.))
                                    .h(control_height)
                                    .flex_shrink_0()
                                    .font_features(appearance::tabular_nums())
                                    .child(gpui_kit::Styled::h(
                                        Input::new(&view.mcp_form.port).small().disabled(busy),
                                        control_height,
                                    )),
                            )
                            .child(
                                Button::new("mcp-save-port")
                                    .debug_selector(|| "mcp-save-port".into())
                                    .small()
                                    .h(control_height)
                                    .outline()
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .label(tr(lang, "common.save"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_mcp_port(window, cx);
                                    })),
                            ),
                    ),
            )
            .row(
                field()
                    .label(tr(lang, "mcp.access_mode.label"))
                    .description(access_desc)
                    .keywords(&[
                        "mcp",
                        "permission",
                        "access",
                        "read",
                        "write",
                        "mode",
                        "权限",
                        "只读",
                        "读写",
                        "诊断",
                        "控制",
                    ])
                    .child(
                        segmented_group(cx)
                            .debug_selector(|| "mcp-access-mode-group".into())
                            .children(
                                [
                                    (
                                        McpAccessMode::ReadOnly,
                                        tr(lang, "mcp.access_mode.readonly"),
                                    ),
                                    (
                                        McpAccessMode::ReadWrite,
                                        tr(lang, "mcp.access_mode.readwrite"),
                                    ),
                                ]
                                .map(|(mode, label)| {
                                    let mut updated = snapshot.settings.clone();
                                    updated.access_mode = mode;
                                    let selector = match mode {
                                        McpAccessMode::ReadOnly => "mcp-access-readonly",
                                        McpAccessMode::ReadWrite => "mcp-access-readwrite",
                                    };
                                    segmented_option(
                                        selector,
                                        label,
                                        snapshot.settings.access_mode == mode,
                                        cx,
                                    )
                                    .debug_selector(move || selector.into())
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if this.state.mcp_snapshot.as_ref().is_some_and(
                                                |snap| snap.settings.access_mode == mode,
                                            ) {
                                                return;
                                            }
                                            this.dispatch(
                                                UiAction::UpdateMcpSettings(updated.clone()),
                                                cx,
                                            );
                                        },
                                    ))
                                }),
                            ),
                    ),
            );

    if let Some(error_text) = snapshot.last_error.clone() {
        let dark = cx.theme().is_dark();
        service_section = service_section.persistent_notice(
            h_flex()
                .debug_selector(|| "settings-mcp-error".into())
                .w_full()
                .items_center()
                .gap_2()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(6.))
                .bg(cx.theme().danger.opacity(if dark { 0.14 } else { 0.08 }))
                .border_1()
                .border_color(cx.theme().danger.opacity(if dark { 0.35 } else { 0.25 }))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(14.))
                        .text_color(cx.theme().danger),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .whitespace_normal()
                        .child(error_text),
                ),
        );
    }

    let settings_for_token = snapshot.settings.clone();
    let token_display = match active_token.as_deref() {
        Some(token) if view.mcp_form.reveal_static_token => token.to_owned(),
        Some(token) => mask_static_token(token),
        None => tr(lang, "mcp.static_token.pending").to_owned(),
    };
    let token_for_copy = active_token.clone();
    let has_token = token_for_copy.is_some();
    let revealed = view.mcp_form.reveal_static_token;
    let selected_client = view.mcp_form.selected_client;
    let snippet_auth_desc = if has_token {
        tr(lang, "mcp.quick_copy.snippets.desc_token")
    } else {
        tr(lang, "mcp.quick_copy.snippets.desc_oauth")
    };
    let snippet_row_desc = format!("{snippet_auth_desc} · {}", selected_client.config_hint());
    let oauth_copy_url = endpoint_url.clone();
    let client_picker_owner = cx.entity();
    let copy_client_url = endpoint_url.clone();
    let copy_client_token = active_token.clone();

    let connect_section = SettingsSection::new()
        .id("settings-mcp-connect")
        .category(category_label)
        .title(tr(lang, "mcp.section.connect"))
        .subtitle(tr(lang, "mcp.section.connect.desc"))
        .row(
            field()
                .label(tr(lang, "mcp.static_token.label"))
                .description(tr(lang, "mcp.static_token.desc"))
                .keywords(&[
                    "mcp", "token", "static", "bearer", "oauth", "auth", "令牌", "密钥", "授权",
                ])
                .child(
                    div()
                        .debug_selector(|| "mcp-static-token-switch".into())
                        .child(
                            Switch::new("mcp-static-token-switch")
                                .accessibility_label(tr(lang, "mcp.static_token.label"))
                                .checked(snapshot.settings.static_token_enabled)
                                .disabled(busy)
                                .when(!busy, |s| s.cursor_pointer())
                                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                    let mut updated = settings_for_token.clone();
                                    updated.static_token_enabled = *checked;
                                    this.dispatch(UiAction::UpdateMcpSettings(updated), cx);
                                })),
                        ),
                ),
        )
        .when_row(snapshot.settings.static_token_enabled, || {
            field()
                .label(tr(lang, "mcp.static_token.current"))
                .description(token_display)
                .keywords(&[
                    "mcp",
                    "token",
                    "static",
                    "bearer",
                    "copy",
                    "rotate",
                    "令牌",
                    "复制",
                    "重新生成",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new("mcp-toggle-token")
                                .debug_selector(|| "mcp-toggle-token".into())
                                .small()
                                .h(control_height)
                                .w(control_height)
                                .outline()
                                .disabled(!has_token)
                                .when(has_token, |b| b.cursor_pointer())
                                .accessibility_label(tr(
                                    lang,
                                    if revealed {
                                        "mcp.static_token.hide"
                                    } else {
                                        "mcp.static_token.show"
                                    },
                                ))
                                .icon(if revealed {
                                    IconName::EyeOff
                                } else {
                                    IconName::Eye
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mcp_form.reveal_static_token =
                                        !this.mcp_form.reveal_static_token;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("mcp-copy-token")
                                .debug_selector(|| "mcp-copy-token".into())
                                .small()
                                .h(control_height)
                                .outline()
                                .disabled(!has_token)
                                .when(has_token, |b| b.cursor_pointer())
                                .label(tr(lang, "mcp.static_token.copy"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(token) = token_for_copy.as_ref() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            token.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(
                                                this.lang(),
                                                "mcp.toast.token_copied",
                                            )),
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(
                            Button::new("mcp-rotate-token")
                                .debug_selector(|| "mcp-rotate-token".into())
                                .small()
                                .h(control_height)
                                .outline()
                                .disabled(busy)
                                .when(!busy, |b| b.cursor_pointer())
                                .label(tr(lang, "mcp.static_token.rotate"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_rotate_mcp_token(window, cx);
                                })),
                        ),
                )
        })
        .row(
            field()
                .label(tr(lang, "mcp.quick_copy.oauth_url.label"))
                .description(tr(lang, "mcp.quick_copy.oauth_url.desc"))
                .keywords(&[
                    "mcp",
                    "oauth",
                    "url",
                    "endpoint",
                    "discovery",
                    "免配",
                    "地址",
                    "授权",
                ])
                .child(
                    Button::new("mcp-copy-oauth-url")
                        .debug_selector(|| "mcp-copy-oauth-url".into())
                        .small()
                        .h(control_height)
                        .outline()
                        .cursor_pointer()
                        .icon(IconName::Copy)
                        .label(tr(lang, "mcp.quick_copy.oauth_url.button"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let text = build_client_snippet(
                                McpClientSnippetKind::OAuthUrl,
                                &oauth_copy_url,
                                None,
                            );
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            window.push_notification(
                                Notification::success(tr(this.lang(), "mcp.toast.endpoint_copied")),
                                cx,
                            );
                        })),
                ),
        )
        .row(
            field()
                .label(tr(lang, "mcp.quick_copy.snippets.label"))
                .description(snippet_row_desc)
                .keywords(&[
                    "mcp",
                    "oauth",
                    "cursor",
                    "claude",
                    "claude code",
                    "codex",
                    "opencode",
                    "deepseek",
                    "kimi",
                    "minimax",
                    "grok",
                    "antigravity",
                    "pi",
                    "client",
                    "config",
                    "snippet",
                    "配置",
                    "客户端",
                    "复制",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("mcp-client-select")
                                .debug_selector(|| "mcp-client-select".into())
                                .small()
                                .h(control_height)
                                .outline()
                                .cursor_pointer()
                                .dropdown_caret(true)
                                .label(selected_client.display_name())
                                .tooltip(selected_client.config_hint())
                                .dropdown_menu(move |mut menu, _, _| {
                                    for client in MCP_CLIENTS {
                                        let owner = client_picker_owner.clone();
                                        let checked = selected_client == client;
                                        menu = menu.item(
                                            PopupMenuItem::new(client.display_name())
                                                .checked(checked)
                                                .on_click(move |_, _, cx| {
                                                    owner.update(cx, |this, cx| {
                                                        this.mcp_form.selected_client = client;
                                                        cx.notify();
                                                    });
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        )
                        .child(
                            Button::new("mcp-copy-client-config")
                                .debug_selector(|| "mcp-copy-client-config".into())
                                .small()
                                .h(control_height)
                                .primary()
                                .cursor_pointer()
                                .icon(IconName::Copy)
                                .label(tr(lang, "mcp.quick_copy.copy_config"))
                                .tooltip(selected_client.config_hint())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let kind = this.mcp_form.selected_client;
                                    let snippet = build_client_snippet(
                                        kind,
                                        &copy_client_url,
                                        copy_client_token.as_deref(),
                                    );
                                    cx.write_to_clipboard(ClipboardItem::new_string(snippet));
                                    let mode_label = tr(
                                        this.lang(),
                                        if copy_client_token.is_some() {
                                            "mcp.quick_copy.mode_token"
                                        } else {
                                            "mcp.quick_copy.mode_oauth"
                                        },
                                    );
                                    window.push_notification(
                                        Notification::success(i18n::fmt_mcp_copied_client(
                                            this.lang(),
                                            kind.display_name(),
                                            mode_label,
                                        )),
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
        .row(
            field()
                .debug_id("settings-mcp-clients-row")
                .label(tr(lang, "mcp.clients.row_label"))
                .description({
                    let active_count = snapshot
                        .clients
                        .iter()
                        .filter(|client| !client.revoked)
                        .count();
                    if active_count == 0 {
                        tr(lang, "mcp.clients.row_empty").to_owned()
                    } else {
                        let count_str = active_count.to_string();
                        i18n::fmt(lang, "mcp.clients.row_count", &[("count", count_str.as_str())])
                    }
                })
                .keywords(&[
                    "mcp",
                    "oauth",
                    "client",
                    "authorized",
                    "grant",
                    "revoke",
                    "客户端",
                    "已授权",
                    "已授权客户端",
                    "授权",
                    "吊销",
                ])
                .child(
                    Button::new("mcp-open-clients")
                        .debug_selector(|| "mcp-open-clients".into())
                        .small()
                        .h(control_height)
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "mcp.clients.view"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_mcp_clients_dialog(window, cx);
                        })),
                ),
        )
        .row(
            field()
                .debug_id("settings-mcp-audit-row")
                .label(tr(lang, "mcp.audit.summary_label"))
                .description({
                    let total_calls = snapshot.recent_calls.len();
                    if total_calls == 0 {
                        tr(lang, "mcp.audit.empty").to_owned()
                    } else if total_calls > MAX_VISIBLE_AUDIT_ENTRIES {
                        i18n::fmt_mcp_audit_showing(lang, MAX_VISIBLE_AUDIT_ENTRIES, total_calls)
                    } else {
                        i18n::fmt_mcp_audit_count(lang, total_calls)
                    }
                })
                .keywords(&[
                    "mcp",
                    "audit",
                    "log",
                    "history",
                    "records",
                    "clear",
                    "调用",
                    "调用记录",
                    "记录",
                    "审计",
                    "清空",
                ])
                .child(
                    Button::new("mcp-open-audit")
                        .debug_selector(|| "mcp-open-audit".into())
                        .small()
                        .h(control_height)
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "mcp.audit.view"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_mcp_audit_dialog(window, cx);
                        })),
                ),
        );

    let mut sections = Vec::with_capacity(3);
    if !snapshot.pending_auth_requests.is_empty() {
        let global_read_write = snapshot.settings.access_mode == McpAccessMode::ReadWrite;
        let pending_section = SettingsSection::new()
            .id("settings-mcp-pending")
            .category(category_label)
            .title(tr(lang, "mcp.section.pending"))
            .subtitle(tr(lang, "mcp.section.pending.desc"))
            .rows(snapshot.pending_auth_requests.into_iter().map(|req| {
                let req_for_dialog = req.clone();
                let req_id_ro = req.request_id.clone();
                let req_id_rw = req.request_id.clone();
                let req_id_deny = req.request_id.clone();
                let review_selector: SharedString =
                    format!("mcp-pending-review-{}", req.request_id).into();
                let ro_selector: SharedString =
                    format!("mcp-pending-approve-ro-{}", req.request_id).into();
                let rw_selector: SharedString =
                    format!("mcp-pending-approve-rw-{}", req.request_id).into();
                let deny_selector: SharedString =
                    format!("mcp-pending-deny-{}", req.request_id).into();
                let review_dbg = review_selector.clone();
                let ro_dbg = ro_selector.clone();
                let rw_dbg = rw_selector.clone();
                let deny_dbg = deny_selector.clone();
                let desc = i18n::fmt_mcp_pending_row_desc(lang, &req.redirect_uri);
                field()
                    .label(req.client_name)
                    .description(desc)
                    .keywords(&[
                        "mcp",
                        "oauth",
                        "pending",
                        "approve",
                        "deny",
                        "授权",
                        "待处理",
                        "批准",
                        "拒绝",
                    ])
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(review_selector)
                                    .debug_selector(move || review_dbg.to_string())
                                    .small()
                                    .h(control_height)
                                    .outline()
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .label(tr(lang, "mcp.pending.review"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_mcp_auth_dialog(
                                            req_for_dialog.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(ro_selector)
                                    .debug_selector(move || ro_dbg.to_string())
                                    .small()
                                    .h(control_height)
                                    .outline()
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .label(tr(lang, "mcp.pending.approve_ro"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::ResolveMcpAuthRequest {
                                                request_id: req_id_ro.clone(),
                                                approved: true,
                                                grant_write: false,
                                            },
                                            cx,
                                        );
                                    })),
                            )
                            .when(global_read_write, |row| {
                                row.child(
                                    Button::new(rw_selector)
                                        .debug_selector(move || rw_dbg.to_string())
                                        .small()
                                        .h(control_height)
                                        .primary()
                                        .disabled(busy)
                                        .when(!busy, |b| b.cursor_pointer())
                                        .label(tr(lang, "mcp.pending.approve_rw"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dispatch(
                                                UiAction::ResolveMcpAuthRequest {
                                                    request_id: req_id_rw.clone(),
                                                    approved: true,
                                                    grant_write: true,
                                                },
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(
                                Button::new(deny_selector)
                                    .debug_selector(move || deny_dbg.to_string())
                                    .small()
                                    .h(control_height)
                                    .outline()
                                    .danger()
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .label(tr(lang, "mcp.auth_dialog.deny"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::ResolveMcpAuthRequest {
                                                request_id: req_id_deny.clone(),
                                                approved: false,
                                                grant_write: false,
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    )
            }));
        sections.push(pending_section);
    }
    sections.extend([service_section, connect_section]);
    sections
}

#[cfg(test)]
mod tests {
    use super::{
        MCP_CLIENTS, McpClientSnippetKind, build_client_snippet, format_mcp_activity_toast,
        mask_static_token,
    };
    use crate::{
        domain::{McpAuditEntry, McpAuthKind, McpCallKind},
        i18n::Lang,
    };

    #[test]
    fn mask_static_token_preserves_prefix() {
        assert_eq!(mask_static_token("vrg_abcdef123456"), "vrg_••••••");
        assert_eq!(mask_static_token("other_secret"), "••••••");
    }

    #[test]
    fn client_snippets_render_oauth_and_static_token_variants() {
        let url = "http://127.0.0.1:31415/mcp";

        let cursor_oauth: serde_json::Value = serde_json::from_str(&build_client_snippet(
            McpClientSnippetKind::Cursor,
            url,
            None,
        ))
        .unwrap();
        assert_eq!(cursor_oauth["mcpServers"]["verge"]["url"], url);
        assert!(cursor_oauth["mcpServers"]["verge"].get("headers").is_none());

        let cursor_tok: serde_json::Value = serde_json::from_str(&build_client_snippet(
            McpClientSnippetKind::Cursor,
            url,
            Some("vrg_secret"),
        ))
        .unwrap();
        assert_eq!(
            cursor_tok["mcpServers"]["verge"]["headers"]["Authorization"],
            "Bearer vrg_secret"
        );

        let claude_oauth: serde_json::Value = serde_json::from_str(&build_client_snippet(
            McpClientSnippetKind::Claude,
            url,
            None,
        ))
        .unwrap();
        assert_eq!(claude_oauth["mcpServers"]["verge"]["type"], "http");
        assert_eq!(claude_oauth["mcpServers"]["verge"]["url"], url);

        let claude_tok: serde_json::Value = serde_json::from_str(&build_client_snippet(
            McpClientSnippetKind::Claude,
            url,
            Some("vrg_secret"),
        ))
        .unwrap();
        assert_eq!(
            claude_tok["mcpServers"]["verge"]["headers"]["Authorization"],
            "Bearer vrg_secret"
        );

        let codex_oauth = build_client_snippet(McpClientSnippetKind::Codex, url, None);
        assert!(codex_oauth.contains("[mcp_servers.verge]"));
        assert!(codex_oauth.contains("url = \"http://127.0.0.1:31415/mcp\""));
        assert!(!codex_oauth.contains("Authorization"));

        let codex_tok = build_client_snippet(McpClientSnippetKind::Codex, url, Some("vrg_secret"));
        assert!(codex_tok.contains("Authorization = \"Bearer vrg_secret\""));
    }

    #[test]
    fn all_ten_clients_generate_valid_oauth_and_static_token_snippets() {
        let url = "http://127.0.0.1:31415/mcp";
        let token = "vrg_secret";
        let expected_names = [
            "Cursor",
            "Claude Code",
            "Codex",
            "OpenCode",
            "DeepSeek Harness",
            "Kimi Code",
            "MiniMax Code",
            "Grok Build",
            "Antigravity",
            "Pi",
        ];
        let actual_names: Vec<&str> = MCP_CLIENTS.iter().map(|c| c.display_name()).collect();
        assert_eq!(actual_names, expected_names);

        for client in MCP_CLIENTS {
            assert!(!client.config_hint().is_empty());
            let oauth_snippet = build_client_snippet(client, url, None);
            let token_snippet = build_client_snippet(client, url, Some(token));

            assert!(
                oauth_snippet.contains(url),
                "{} OAuth snippet missing URL",
                client.display_name()
            );
            assert!(
                !oauth_snippet.contains("Authorization"),
                "{} OAuth snippet must omit Authorization header",
                client.display_name()
            );
            assert!(
                token_snippet.contains(url),
                "{} static-token snippet missing URL",
                client.display_name()
            );
            assert!(
                token_snippet.contains("Bearer vrg_secret"),
                "{} static-token snippet missing Bearer token",
                client.display_name()
            );

            match client {
                McpClientSnippetKind::Codex => {
                    assert!(oauth_snippet.contains("[mcp_servers.verge]"));
                    assert!(token_snippet.contains("http_headers"));
                }
                McpClientSnippetKind::OpenCode => {
                    let oauth: serde_json::Value = serde_json::from_str(&oauth_snippet).unwrap();
                    assert_eq!(oauth["mcp"]["verge"]["type"], "remote");
                    assert_eq!(oauth["mcp"]["verge"]["url"], url);
                    assert_eq!(oauth["mcp"]["verge"]["enabled"], true);
                    let tok: serde_json::Value = serde_json::from_str(&token_snippet).unwrap();
                    assert_eq!(
                        tok["mcp"]["verge"]["headers"]["Authorization"],
                        "Bearer vrg_secret"
                    );
                }
                McpClientSnippetKind::Antigravity => {
                    let oauth: serde_json::Value = serde_json::from_str(&oauth_snippet).unwrap();
                    assert_eq!(oauth["mcpServers"]["verge"]["serverUrl"], url);
                    let tok: serde_json::Value = serde_json::from_str(&token_snippet).unwrap();
                    assert_eq!(
                        tok["mcpServers"]["verge"]["headers"]["Authorization"],
                        "Bearer vrg_secret"
                    );
                }
                McpClientSnippetKind::Cursor => {
                    let oauth: serde_json::Value = serde_json::from_str(&oauth_snippet).unwrap();
                    assert_eq!(oauth["mcpServers"]["verge"]["url"], url);
                }
                McpClientSnippetKind::Claude
                | McpClientSnippetKind::DeepSeekHarness
                | McpClientSnippetKind::KimiCode
                | McpClientSnippetKind::MiniMaxCode
                | McpClientSnippetKind::GrokBuild
                | McpClientSnippetKind::Pi => {
                    let oauth: serde_json::Value = serde_json::from_str(&oauth_snippet).unwrap();
                    assert_eq!(oauth["mcpServers"]["verge"]["type"], "http");
                    assert_eq!(oauth["mcpServers"]["verge"]["url"], url);
                    let tok: serde_json::Value = serde_json::from_str(&token_snippet).unwrap();
                    assert_eq!(
                        tok["mcpServers"]["verge"]["headers"]["Authorization"],
                        "Bearer vrg_secret"
                    );
                }
                McpClientSnippetKind::OAuthUrl => unreachable!(),
            }
        }
    }

    #[test]
    fn format_mcp_activity_toast_localizes_client_and_summary() {
        let oauth_entry = McpAuditEntry {
            id: 1,
            timestamp: 1_700_000_000,
            client_name: "Cursor".into(),
            auth_kind: McpAuthKind::OAuth,
            kind: McpCallKind::Tool,
            target: "verge_select_proxy".into(),
            write_action: true,
            ok: true,
            summary: "Switched Proxy to HK-01".into(),
        };
        assert_eq!(
            format_mcp_activity_toast(Lang::ZhCn, &oauth_entry),
            "AI（Cursor）已执行：Switched Proxy to HK-01"
        );
        assert_eq!(
            format_mcp_activity_toast(Lang::En, &oauth_entry),
            "AI (Cursor) applied: Switched Proxy to HK-01"
        );

        let static_entry = McpAuditEntry {
            auth_kind: McpAuthKind::StaticToken,
            client_name: "Static Bearer Token".into(),
            summary: String::new(),
            ..oauth_entry
        };
        assert_eq!(
            format_mcp_activity_toast(Lang::ZhCn, &static_entry),
            "AI（静态令牌）已执行：verge_select_proxy"
        );
    }
}
