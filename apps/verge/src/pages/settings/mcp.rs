use super::components::{
    SettingsSearch, SettingsSection, field, secondary_text_color, segmented_group, segmented_option,
};
use crate::{
    appearance::{self, metrics},
    domain::{
        DEFAULT_MCP_PORT, MAX_MCP_PORT, MCP_SCOPE_WRITE, MIN_MCP_PORT, McpAccessMode,
        McpAuditEntry, McpAuthKind, McpCallKind, McpSettings, McpSnapshot, PendingMcpAuthRequest,
        TapSessionStatus,
    },
    i18n::{self, Lang, tr},
    pages::{
        components::{status_pill, tag_pill},
        mitm::{
            format_diagnosis_scope_summary, format_lease_duration, semantic_pill, short_instance_id,
        },
    },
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
    Codex,
    Claude,
    Cursor,
    OpenCode,
    DeepSeekHarness,
    KimiCode,
    MiniMaxCode,
    GrokBuild,
    Antigravity,
    Pi,
}

pub(crate) const MCP_CLIENTS: [McpClientSnippetKind; 10] = [
    McpClientSnippetKind::Codex,
    McpClientSnippetKind::Claude,
    McpClientSnippetKind::Cursor,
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
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Cursor => "Cursor",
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
            Self::Codex => "~/.codex/config.toml (TOML)",
            Self::Claude => ".mcp.json / ~/.claude.json (JSON)",
            Self::Cursor => ".cursor/mcp.json (JSON)",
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
            selected_client: McpClientSnippetKind::Codex,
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AuditFlowLocator {
    pub instance_id: String,
    pub flow_id: i64,
    pub read_scope: ParsedAuditReadScope,
}

pub(crate) fn is_valid_tap_instance_id(raw: &str) -> bool {
    !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn matches_current_tap_instance(status: &TapSessionStatus, instance_id: &str) -> bool {
    status.running
        && is_valid_tap_instance_id(instance_id)
        && status.instance_id.as_deref() == Some(instance_id)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ParsedAuditReadScope {
    parts: Vec<&'static str>,
    has_unrecognized: bool,
}

impl ParsedAuditReadScope {
    pub(crate) fn display(&self, lang: Lang) -> String {
        if self.parts.is_empty() {
            return tr(lang, "mitm.overview.reads.scope.details").to_owned();
        }
        if self.parts.as_slice() == ["mitm.overview.reads.scope.metadata"] && !self.has_unrecognized
        {
            return tr(lang, "mcp.audit.scope_metadata").to_owned();
        }
        let sep = if lang == Lang::ZhCn { "、" } else { ", " };
        let mut labels: Vec<&'static str> = self.parts.iter().map(|part| tr(lang, part)).collect();
        if self.has_unrecognized {
            labels.push(tr(lang, "mitm.overview.reads.scope.other"));
        }
        labels.join(sep)
    }
}

fn extract_raw_scope_candidate(after_prefix: &str) -> &str {
    let trimmed = after_prefix.trim();
    if let Some(start) = trimmed.find('(')
        && let Some(end) = trimmed[start + 1..].find(')')
    {
        let inside = trimmed[start + 1..start + 1 + end].trim();
        let is_byte_count = inside.to_ascii_lowercase().ends_with(" bytes");
        if !inside.is_empty() && !is_byte_count {
            return inside;
        }
        if is_byte_count {
            let before = trimmed[..start].trim().trim_end_matches(',');
            if !before.is_empty() {
                return before;
            }
        }
    }

    let without_bytes = trimmed
        .rsplit_once(", ")
        .and_then(|(head, tail)| {
            tail.strip_suffix(" bytes")
                .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .map(|_| head.trim())
        })
        .unwrap_or(trimmed);
    without_bytes
        .strip_prefix("Inspected ")
        .or_else(|| without_bytes.strip_prefix("inspected "))
        .unwrap_or(without_bytes)
        .trim()
}

// Only render allowlisted labels. Older audit summaries may contain arbitrary text.
fn extract_read_scope(target: &str, after_prefix: &str) -> ParsedAuditReadScope {
    let raw = if target == "tap_get_flow" {
        "metadata"
    } else {
        extract_raw_scope_candidate(after_prefix)
    };
    let mut scope = ParsedAuditReadScope::default();
    for token in raw.split(',') {
        let key = match token.trim().to_ascii_lowercase().as_str() {
            "metadata" | "summary" | "loaded" => "mitm.overview.reads.scope.metadata",
            "path" => "mitm.overview.reads.scope.path",
            "query" => "mitm.overview.reads.scope.query",
            "request headers" => "mitm.overview.reads.scope.request_headers",
            "response headers" => "mitm.overview.reads.scope.response_headers",
            "request body" => "mitm.overview.reads.scope.request_body",
            "response body" => "mitm.overview.reads.scope.response_body",
            "sse" => "mitm.overview.reads.scope.sse",
            "ws" => "mitm.overview.reads.scope.ws",
            "" => continue,
            _ => {
                scope.has_unrecognized = true;
                continue;
            }
        };
        if !scope.parts.contains(&key) {
            scope.parts.push(key);
        }
    }
    scope
}

pub(crate) fn parse_tap_flow_audit(entry: &McpAuditEntry) -> Option<AuditFlowLocator> {
    if !entry.ok
        || entry.kind != McpCallKind::Tool
        || !matches!(entry.target.as_str(), "tap_inspect_flow" | "tap_get_flow")
    {
        return None;
    }
    let rest = entry.summary.strip_prefix("MitM[")?;
    let (instance_id, rest) = rest.split_once("] flow #")?;
    if !is_valid_tap_instance_id(instance_id) {
        return None;
    }
    let (id_str, after_prefix) = rest.split_once(' ')?;
    if id_str.is_empty()
        || id_str.starts_with('0')
        || !id_str.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let flow_id = id_str.parse::<i64>().ok().filter(|&id| id > 0)?;
    let read_scope = extract_read_scope(&entry.target, after_prefix);
    Some(AuditFlowLocator {
        instance_id: instance_id.to_owned(),
        flow_id,
        read_scope,
    })
}

pub(crate) fn audit_read_scope_display(
    lang: Lang,
    entry: &McpAuditEntry,
    locator: Option<&AuditFlowLocator>,
) -> Option<String> {
    if !entry.ok || entry.kind != McpCallKind::Tool {
        return None;
    }
    if let Some(loc) = locator {
        return Some(loc.read_scope.display(lang));
    }
    if matches!(
        entry.target.as_str(),
        "tap_list_flows" | "tap_search_flows" | "tap_wait_events"
    ) {
        return Some(tr(lang, "mcp.audit.scope_metadata").to_owned());
    }
    None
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

pub(crate) fn format_audit_time(timestamp: i64) -> String {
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

            let body: AnyElement =
                if active_clients.is_empty() {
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
                        .child(v_flex().w_full().children(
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
                        ))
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
        self.dispatch(UiAction::RefreshTapStatus, cx);
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (lang, busy, tap_busy, tap_status, recent_calls) = {
                let view = owner.read(cx);
                let lang = view.lang();
                let busy = view.is_pending(&["mcp_write"]);
                let tap_busy = view.state.tap_busy;
                let tap_status = view.state.tap_status.clone();
                let calls = view
                    .state
                    .mcp_snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.recent_calls.clone())
                    .unwrap_or_default();
                (lang, busy, tap_busy, tap_status, calls)
            };
            let total_calls = recent_calls.len();
            let mono = cx.theme().mono_font_family.clone();
            let secondary = secondary_text_color(cx);
            let border = cx.theme().border.opacity(0.6);
            let dark = cx.theme().is_dark();

            let active_instance = tap_status
                .running
                .then(|| tap_status.instance_id.clone())
                .flatten()
                .filter(|id| is_valid_tap_instance_id(id));

            let session_banner: Option<AnyElement> = active_instance.map(|instance_id| {
                let diagnosis = tap_status.diagnosis.as_ref();
                let is_active_diagnosis = diagnosis.is_some_and(|d| !d.taken_over);
                let accent = if is_active_diagnosis {
                    cx.theme().warning
                } else if diagnosis.is_some() {
                    cx.theme().chart_2
                } else {
                    cx.theme().success
                };
                let badge_label = match diagnosis {
                    Some(d) if !d.taken_over => tr(lang, "mitm.diagnosis.badge"),
                    Some(_) => tr(lang, "mitm.diagnosis.taken_over_badge"),
                    None => tr(lang, "mcp.audit.active_session_regular"),
                };
                let meta_line = match diagnosis {
                    Some(d) => {
                        let owner_name = if d.owner.trim().is_empty() {
                            tr(lang, "common.unknown")
                        } else {
                            d.owner.as_str()
                        };
                        if d.taken_over {
                            i18n::fmt(
                                lang,
                                "mitm.diagnosis.taken_over_meta",
                                &[("owner", owner_name)],
                            )
                        } else {
                            let rem = format_lease_duration(d.remaining_secs);
                            let max = format_lease_duration(d.max_remaining_secs);
                            i18n::fmt(
                                lang,
                                "mitm.diagnosis.active_meta",
                                &[("owner", owner_name), ("remaining", &rem), ("max", &max)],
                            )
                        }
                    }
                    None => format_diagnosis_scope_summary(
                        lang,
                        tap_status.active_config(),
                        tap_status.diagnosis.is_some(),
                    ),
                };
                let scope_chip = diagnosis.map(|_| {
                    format_diagnosis_scope_summary(
                        lang,
                        tap_status.active_config(),
                        tap_status.diagnosis.is_some(),
                    )
                });
                let short_id = format!("[{}]", short_instance_id(&instance_id));
                let take_over_instance_id = instance_id.clone();
                let take_over_owner = owner.clone();
                let stop_owner = owner.clone();
                let stop_instance_id = instance_id.clone();

                h_flex()
                    .debug_selector(|| "mcp-audit-tap-session".into())
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.))
                    .bg(accent.opacity(if dark { 0.12 } else { 0.08 }))
                    .border_1()
                    .border_color(accent.opacity(if dark { 0.35 } else { 0.25 }))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(semantic_pill(badge_label, accent, cx))
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_size(px(10.5))
                                            .text_color(secondary)
                                            .child(short_id),
                                    )
                                    .when_some(scope_chip, |row, chip| {
                                        row.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(cx.theme().muted)
                                                .font_family(mono.clone())
                                                .text_size(px(10.5))
                                                .text_color(secondary)
                                                .child(chip),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(meta_line),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1p5()
                            .when(is_active_diagnosis, |actions| {
                                actions.child(
                                    Button::new("mcp-audit-take-over")
                                        .debug_selector(|| "mcp-audit-take-over".into())
                                        .xsmall()
                                        .outline()
                                        .disabled(tap_busy)
                                        .when(!tap_busy, |b| b.cursor_pointer())
                                        .label(tr(lang, "mitm.diagnosis.take_over"))
                                        .tooltip(tr(lang, "mitm.diagnosis.take_over_tooltip"))
                                        .on_click(move |_, _, cx| {
                                            take_over_owner.update(cx, |this, cx| {
                                                this.dispatch(
                                                    UiAction::TakeOverTap(
                                                        take_over_instance_id.clone(),
                                                    ),
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                            })
                            .child(
                                Button::new("mcp-audit-stop-tap")
                                    .debug_selector(|| "mcp-audit-stop-tap".into())
                                    .xsmall()
                                    .danger()
                                    .disabled(tap_busy)
                                    .when(!tap_busy, |b| b.cursor_pointer())
                                    .label(tr(lang, "mcp.audit.stop_session"))
                                    .tooltip(tr(lang, "mcp.audit.stop_session_tooltip"))
                                    .on_click(move |_, window, cx| {
                                        stop_owner.update(cx, |this, cx| {
                                            this.stop_mitm_for_instance(
                                                &stop_instance_id,
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            ),
                    )
                    .into_any_element()
            });

            let calls_body: AnyElement = if recent_calls.is_empty() {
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
                    container = container.child(div().text_xs().text_color(secondary).child(
                        i18n::fmt_mcp_audit_showing(lang, MAX_VISIBLE_AUDIT_ENTRIES, total_calls),
                    ));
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
                                        let locator = parse_tap_flow_audit(entry);
                                        let scope_text =
                                            audit_read_scope_display(lang, entry, locator.as_ref())
                                                .map(|scope| {
                                                    i18n::fmt(
                                                        lang,
                                                        "mcp.audit.scope_label",
                                                        &[("scope", &scope)],
                                                    )
                                                });
                                        let scope_debug = format!("mcp-audit-scope-{}", entry.id);
                                        let locate_action: Option<AnyElement> =
                                            locator.map(|loc| {
                                                if matches_current_tap_instance(
                                                    &tap_status,
                                                    &loc.instance_id,
                                                ) {
                                                    let btn_id: SharedString =
                                                        format!("mcp-audit-locate-{}", entry.id)
                                                            .into();
                                                    let btn_debug = btn_id.clone();
                                                    let locate_owner = owner.clone();
                                                    let expected_instance = loc.instance_id;
                                                    let flow_id = loc.flow_id;
                                                    let label = i18n::fmt(
                                                        lang,
                                                        "mcp.audit.locate_flow",
                                                        &[("id", &flow_id.to_string())],
                                                    );
                                                    Button::new(btn_id)
                                                        .debug_selector(move || {
                                                            btn_debug.to_string()
                                                        })
                                                        .xsmall()
                                                        .outline()
                                                        .cursor_pointer()
                                                        .label(label)
                                                        .tooltip(tr(
                                                            lang,
                                                            "mcp.audit.locate_tooltip",
                                                        ))
                                                        .on_click(move |_, window, cx| {
                                                            let located = locate_owner.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.locate_mitm_flow(
                                                                        &expected_instance,
                                                                        flow_id,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                },
                                                            );
                                                            if located {
                                                                window.close_dialog(cx);
                                                            }
                                                        })
                                                        .into_any_element()
                                                } else {
                                                    let pill_debug = format!(
                                                        "mcp-audit-other-instance-{}",
                                                        entry.id
                                                    );
                                                    let label = tr(
                                                        lang,
                                                        if tap_status.running {
                                                            "mcp.audit.other_instance"
                                                        } else {
                                                            "mcp.audit.session_ended"
                                                        },
                                                    );
                                                    div()
                                                        .debug_selector(move || pill_debug.clone())
                                                        .flex_shrink_0()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(5.))
                                                        .bg(cx.theme().muted)
                                                        .text_size(px(10.5))
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(label)
                                                        .into_any_element()
                                                }
                                            });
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
                                                    )
                                                    .when_some(scope_text, |col, scope| {
                                                        col.child(
                                                            div()
                                                                .debug_selector(move || {
                                                                    scope_debug.clone()
                                                                })
                                                                .text_size(px(11.))
                                                                .line_height(px(16.))
                                                                .text_color(cx.theme().primary)
                                                                .child(scope),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap_2()
                                                    .when_some(locate_action, |row, action| {
                                                        row.child(action)
                                                    })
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

            let body = v_flex()
                .w_full()
                .gap_3()
                .when_some(session_banner, |col, banner| col.child(banner))
                .child(calls_body);

            let clear_owner = owner.clone();
            let can_clear = total_calls > 0 && !busy;
            dialog
                .title(tr(lang, "mcp.audit.summary_label"))
                .width(px(620.))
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
                                .outline()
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
                        i18n::fmt(
                            lang,
                            "mcp.clients.row_count",
                            &[("count", count_str.as_str())],
                        )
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
        AuditFlowLocator, MCP_CLIENTS, McpClientSnippetKind, audit_read_scope_display,
        build_client_snippet, format_mcp_activity_toast, mask_static_token,
        matches_current_tap_instance, parse_tap_flow_audit,
    };
    use crate::{
        domain::{
            McpAuditEntry, McpAuthKind, McpCallKind, McpSnapshot, TapCaptureConfig, TapCommand,
            TapScopeMode, TapSessionStatus,
        },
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
            "Codex",
            "Claude Code",
            "Cursor",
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
        assert_eq!(MCP_CLIENTS[0], McpClientSnippetKind::Codex);
        assert_eq!(
            McpClientSnippetKind::Codex.config_hint(),
            "~/.codex/config.toml (TOML)"
        );
        assert_eq!(
            McpClientSnippetKind::Claude.config_hint(),
            ".mcp.json / ~/.claude.json (JSON)"
        );
        assert_eq!(
            McpClientSnippetKind::Cursor.config_hint(),
            ".cursor/mcp.json (JSON)"
        );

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

    fn audit_entry(target: &str, ok: bool, summary: &str) -> McpAuditEntry {
        McpAuditEntry {
            id: 1,
            timestamp: 1_700_000_000,
            client_name: "Claude Code".into(),
            auth_kind: McpAuthKind::OAuth,
            kind: McpCallKind::Tool,
            target: target.into(),
            write_action: false,
            ok,
            summary: summary.into(),
        }
    }

    #[test]
    fn parse_tap_flow_audit_strictly_parses_only_successful_flow_tools() {
        let get_ok = audit_entry("tap_get_flow", true, "MitM[a1b2c3d4] flow #42 metadata");
        assert_eq!(
            parse_tap_flow_audit(&get_ok),
            Some(AuditFlowLocator {
                instance_id: "a1b2c3d4".into(),
                flow_id: 42,
                read_scope: super::ParsedAuditReadScope {
                    parts: vec!["mitm.overview.reads.scope.metadata"],
                    has_unrecognized: false
                },
            })
        );

        let inspect_ok = audit_entry(
            "tap_inspect_flow",
            true,
            "MitM[0123456789ABCDEF] flow #7 (metadata, response body), 1234 bytes",
        );
        assert_eq!(
            parse_tap_flow_audit(&inspect_ok),
            Some(AuditFlowLocator {
                instance_id: "0123456789ABCDEF".into(),
                flow_id: 7,
                read_scope: super::ParsedAuditReadScope {
                    parts: vec![
                        "mitm.overview.reads.scope.metadata",
                        "mitm.overview.reads.scope.response_body"
                    ],
                    has_unrecognized: false
                },
            })
        );

        // Must reject failures, non-tool entries, and other tool names.
        assert_eq!(
            parse_tap_flow_audit(&audit_entry(
                "tap_inspect_flow",
                false,
                "MitM[a1b2c3d4] flow #7 (metadata), 100 bytes",
            )),
            None
        );
        let mut resource_entry = get_ok.clone();
        resource_entry.kind = McpCallKind::Resource;
        assert_eq!(parse_tap_flow_audit(&resource_entry), None);
        assert_eq!(
            parse_tap_flow_audit(&audit_entry(
                "tap_list_flows",
                true,
                "MitM[a1b2c3d4] flow #7 metadata",
            )),
            None
        );

        // Must reject malformed prefixes, non-hex instance IDs, non-positive IDs, and missing trailing space.
        for bad_summary in [
            "MitM[] flow #42 metadata",
            "MitM[xyz123] flow #42 metadata",
            "MitM[ab-cd] flow #42 metadata",
            "MitM[ab cd] flow #42 metadata",
            "MitM[abcd] flow #0 metadata",
            "MitM[abcd] flow #-1 metadata",
            "MitM[abcd] flow #07 metadata",
            "MitM[abcd] flow #4a metadata",
            "MitM[abcd] flow #42",
            "Loaded MitM[abcd] flow #42 metadata",
            " MitM[abcd] flow #42 metadata",
        ] {
            assert_eq!(
                parse_tap_flow_audit(&audit_entry("tap_get_flow", true, bad_summary)),
                None,
                "must reject malformed summary: {bad_summary:?}"
            );
        }
    }

    #[test]
    fn matches_current_tap_instance_and_read_scope_display_enforce_boundaries() {
        let running = TapSessionStatus {
            running: true,
            instance_id: Some("a1b2c3d4".into()),
            ..TapSessionStatus::default()
        };
        assert!(matches_current_tap_instance(&running, "a1b2c3d4"));
        assert!(!matches_current_tap_instance(&running, "deadbeef"));
        assert!(!matches_current_tap_instance(&running, ""));
        assert!(!matches_current_tap_instance(&running, "not-hex"));

        let stopped = TapSessionStatus {
            running: false,
            instance_id: Some("a1b2c3d4".into()),
            ..TapSessionStatus::default()
        };
        assert!(!matches_current_tap_instance(&stopped, "a1b2c3d4"));

        let get_ok = audit_entry("tap_get_flow", true, "MitM[a1b2c3d4] flow #42 metadata");
        let get_loc = parse_tap_flow_audit(&get_ok);
        assert_eq!(
            audit_read_scope_display(Lang::En, &get_ok, get_loc.as_ref()).as_deref(),
            Some("metadata only")
        );
        assert_eq!(
            audit_read_scope_display(Lang::ZhCn, &get_ok, get_loc.as_ref()).as_deref(),
            Some("仅元数据")
        );

        let inspect_ok = audit_entry(
            "tap_inspect_flow",
            true,
            "MitM[a1b2c3d4] flow #7 (metadata, request body, SSE), 999 bytes",
        );
        let inspect_loc = parse_tap_flow_audit(&inspect_ok);
        assert_eq!(
            audit_read_scope_display(Lang::En, &inspect_ok, inspect_loc.as_ref()).as_deref(),
            Some("metadata, request body, SSE")
        );

        let list_ok = audit_entry("tap_list_flows", true, "Listed 5 MitM flows");
        assert_eq!(
            audit_read_scope_display(Lang::En, &list_ok, None).as_deref(),
            Some("metadata only")
        );
        let list_err = audit_entry("tap_list_flows", false, "failed");
        assert_eq!(audit_read_scope_display(Lang::En, &list_err, None), None);
    }

    #[gpui_kit::test]
    fn audit_dialog_locate_and_stop_enforce_same_instance_matching(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        use gpui_kit::{AppContext as _, component::Root, px, size};

        use crate::{
            pages::mitm::MitmTab,
            tap::TapDiagnosisStatus,
            ui::{Page, UiRequest},
            view::MainView,
        };

        cx.update(gpui_kit::init);
        let (tx, rx) = mpsc::sync_channel(64);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        cx.simulate_resize(size(px(1100.), px(720.)));

        let mut e1 = audit_entry(
            "tap_inspect_flow",
            true,
            "MitM[aaaa1111] flow #42 (metadata, response body), 512 bytes",
        );
        e1.id = 1;
        let mut e2 = audit_entry("tap_get_flow", true, "MitM[bbbb2222] flow #42 metadata");
        e2.id = 2;
        let mut e3 = audit_entry(
            "tap_inspect_flow",
            false,
            "MitM[aaaa1111] flow #99 (metadata), 64 bytes",
        );
        e3.id = 3;

        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Settings;
                v.state.tap_status = TapSessionStatus {
                    running: true,
                    instance_id: Some("aaaa1111".into()),
                    diagnosis: Some(TapDiagnosisStatus {
                        owner: "Claude Code".into(),
                        remaining_secs: 180,
                        max_remaining_secs: 3600,
                        taken_over: false,
                    }),
                    config: TapCaptureConfig {
                        scope_mode: TapScopeMode::Targeted,
                        domains: vec!["api.example.com".into()],
                        ..TapCaptureConfig::default()
                    },
                    ..TapSessionStatus::default()
                };
                v.state.mcp_snapshot = Some(McpSnapshot {
                    recent_calls: vec![e1, e2, e3],
                    ..McpSnapshot::default()
                });
                v.open_mcp_audit_dialog(window, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(cx.debug_bounds("mcp-audit-tap-session").is_some());
        assert!(cx.debug_bounds("mcp-audit-take-over").is_some());
        assert!(cx.debug_bounds("mcp-audit-stop-tap").is_some());
        assert!(cx.debug_bounds("mcp-audit-scope-1").is_some());
        assert!(cx.debug_bounds("mcp-audit-locate-1").is_some());
        assert!(cx.debug_bounds("mcp-audit-other-instance-2").is_some());
        assert!(cx.debug_bounds("mcp-audit-locate-2").is_none());
        assert!(cx.debug_bounds("mcp-audit-locate-3").is_none());

        // Drain initial RefreshTapStatus sent by opening the dialog.
        while rx.try_recv().is_ok() {}

        // Cross-instance locate and stop MUST be rejected even if called directly.
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert!(!v.locate_mitm_flow("bbbb2222", 42, window, cx));
                assert_eq!(v.state.page, Page::Settings);
                assert_eq!(v.mitm_page.read(cx).selected_flow_id, None);
                assert!(!v.stop_mitm_for_instance("bbbb2222", window, cx));
            });
        });
        cx.run_until_parked();
        while let Ok(env) = rx.try_recv() {
            assert!(
                !matches!(env.request, UiRequest::Tap(TapCommand::StopInstance { .. })),
                "mismatched instance must never dispatch TapCommand::Stop"
            );
        }

        // Same-instance locate navigates to MitM → Flows and selects flow #42.
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert!(v.locate_mitm_flow("aaaa1111", 42, window, cx));
                assert_eq!(v.state.page, Page::Mitm);
                assert_eq!(v.mitm_page.read(cx).active_tab, MitmTab::Flows);
                assert_eq!(v.mitm_page.read(cx).selected_flow_id, Some(42));
                assert!(v.stop_mitm_for_instance("aaaa1111", window, cx));
            });
        });
        cx.run_until_parked();

        let mut sent_stop = false;
        while let Ok(env) = rx.try_recv() {
            if matches!(env.request, UiRequest::Tap(TapCommand::StopInstance { .. })) {
                sent_stop = true;
            }
        }
        assert!(
            sent_stop,
            "same-instance stop must dispatch TapCommand::Stop"
        );

        // Once instance changes or stops, re-verification blocks locate and stop.
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.state.tap_status.instance_id = Some("cccc3333".into());
                assert!(!v.locate_mitm_flow("aaaa1111", 42, window, cx));
                assert!(!v.stop_mitm_for_instance("aaaa1111", window, cx));
                v.state.tap_status.running = false;
                assert!(!v.locate_mitm_flow("cccc3333", 42, window, cx));
                assert!(!v.stop_mitm_for_instance("cccc3333", window, cx));
            });
        });
    }
}
