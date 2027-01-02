mod flows;
mod reads;
pub(crate) mod routing;
mod rules;
#[cfg(test)]
mod tests;
mod timing;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha, is_dark};
use cell_ui::tokens::{icon as I, radius, space, style};
use cell_ui::typeface;
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Icon as CellIcon,
    SegmentItem, Segmented, SurfaceExt, TwExt, TwSurfaceExt,
};
use futures::StreamExt as _;
use gpui_kit::component::{
    ActiveTheme as _,
    WindowExt as _,
    alert::Alert,
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    notification::Notification,
    scroll::Scrollbar,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::components::{PageHeader, full_bleed_topbar};
use crate::appearance::metrics;
use crate::cell_bridge;
use crate::domain::{MitmUiPrefs, TapCaptureConfig, TapScopeMode, TapSessionStatus};
use crate::i18n::{self, Lang, tr};
use crate::tap::{
    self, TapBodyChunk, TapCertificateInfo, TapCommand, TapCommandOutput, TapFlowDetail,
    TapFlowFilter, TapFlowSummary, TapPendingBreakpoint, TapRuleset, TapSettingsPatch,
    TapStatusResponse, TapStreamEvent, TapUpstreamMode, TapWsFrame, client::TapClient,
};
use crate::ui::{CoreStatus, UiAction, UiResponse, UiResponseEnvelope};
use crate::view::MainView;

pub(super) const MAX_FLOWS: usize = 500;
pub(super) const BODY_CHUNK_LIMIT: usize = 65_536;
pub(super) const WS_FRAMES_PAGE_LIMIT: usize = 100;
const MAX_LIVE_SSE_EVENTS: usize = 2_000;
const STREAM_REDRAW_INTERVAL: Duration = Duration::from_millis(8);
const IDLE_CONTENT_BOTTOM_PAD: f32 = 56.0;
pub(crate) const MIN_STORAGE_MB: u32 = 16;
pub(crate) const MAX_STORAGE_MB: u32 = 10_240;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MitmTab {
    Routing,
    #[default]
    Flows,
    Rules,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FlowKindFilter {
    #[default]
    All,
    Api,
    Sse,
    Ws,
    Error,
    Matched,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InspectorTab {
    #[default]
    Overview,
    Timing,
    RequestHeaders,
    RequestBody,
    ResponseHeaders,
    ResponseBody,
    Sse,
    Ws,
}

impl InspectorTab {
    pub(crate) const BASE_TABS: [Self; 6] = [
        Self::Overview,
        Self::Timing,
        Self::RequestHeaders,
        Self::RequestBody,
        Self::ResponseHeaders,
        Self::ResponseBody,
    ];

    pub(crate) fn visible_tabs(is_sse: bool, is_ws: bool) -> Vec<Self> {
        let mut tabs = Self::BASE_TABS.to_vec();
        if is_sse {
            tabs.push(Self::Sse);
        }
        if is_ws {
            tabs.push(Self::Ws);
        }
        tabs
    }
}

enum StreamMessage {
    Bootstrap {
        status: Option<TapStatusResponse>,
        flows: Vec<TapFlowSummary>,
        commit_seq: i64,
        breakpoints: Vec<TapPendingBreakpoint>,
        rules: Option<TapRuleset>,
        cert: Option<TapCertificateInfo>,
    },
    Event(TapStreamEvent),
    Connected,
    Disconnected(String),
}

pub struct MitmPageState {
    pub active_tab: MitmTab,
    active_session: Option<(String, String)>,
    active_instance_id: Option<String>,
    session_gen: u64,
    stream_stop: Option<Arc<AtomicBool>>,
    stream_task: Option<Task<()>>,
    stream_redraw_task: Option<Task<()>>,
    next_stream_redraw: Option<Instant>,
    pub stream_connected: bool,
    pub stream_error: Option<String>,
    pub last_commit_seq: i64,
    flow_activity_seq: u64,
    pub paused_override: Option<bool>,
    pub capture_count: i64,

    pub flows: Vec<TapFlowSummary>,
    flow_pos_by_id: HashMap<i64, usize>,
    routing_times: std::cell::RefCell<routing::FlowTimestamps>,
    flows_ui: flows::FlowsUiState,
    pub(super) idle_scroll: ScrollHandle,
    pub(super) routing_scroll: ScrollHandle,
    pub(super) rules_rail_scroll: ScrollHandle,
    pub flow_kind: FlowKindFilter,
    pub flow_search: Entity<InputState>,
    pub selected_flow_id: Option<i64>,
    pending_locate_flow_id: Option<i64>,
    pub(super) pending_scroll_flow_id: Option<i64>,
    pub inspector_tab: InspectorTab,
    pub selected_detail: Option<TapFlowDetail>,
    pub detail_loading: bool,
    detail_dirty: bool,
    pub detail_error: Option<String>,
    detail_gen: u64,
    detail_task: Option<Task<()>>,

    pub req_body_text: String,
    pub req_body_next_offset: i64,
    pub req_body_has_more: bool,
    pub req_body_truncated: bool,
    pub req_body_loading: bool,
    pub req_body_decode_error: Option<String>,
    pub res_body_text: String,
    pub res_body_next_offset: i64,
    pub res_body_has_more: bool,
    pub res_body_truncated: bool,
    pub res_body_loading: bool,
    pub res_body_decode_error: Option<String>,
    body_load_task: Option<Task<()>>,

    pub ws_frames: Vec<TapWsFrame>,
    pub ws_next_after_seq: Option<i64>,
    pub ws_loading: bool,
    ws_load_task: Option<Task<()>>,

    pub pending_breakpoints: Vec<TapPendingBreakpoint>,
    pub pending_bp_count: usize,
    pub show_breakpoints_panel: bool,
    pub active_bp_id: Option<String>,
    pub bp_edit_method: Entity<InputState>,
    pub bp_edit_url: Entity<InputState>,
    pub bp_edit_status: Entity<InputState>,
    pub bp_edit_body: Entity<TextareaState>,
    pub bp_busy: bool,
    pending_bp_sync: Option<TapPendingBreakpoint>,

    pub show_compose_panel: bool,
    pub compose_method: Entity<InputState>,
    pub compose_url: Entity<InputState>,
    pub compose_headers: Entity<TextareaState>,
    pub compose_body: Entity<TextareaState>,
    pub compose_busy: bool,

    pub ruleset: TapRuleset,
    pub saved_ruleset: TapRuleset,
    pub rules_loaded: bool,
    pub rules_busy: bool,
    pub rules_error: Option<String>,
    pub selected_group_id: Option<String>,
    pub rule_editor: Entity<TextareaState>,
    pub new_group_name: Entity<InputState>,
    pub new_bp_pattern: Entity<InputState>,
    pub new_bp_stage: String,
    pending_rule_editor_text: Option<String>,
    pub pending_rules_request_id: Option<u64>,
    rules_task: Option<Task<()>>,

    pub scope_mode: TapScopeMode,
    pub scope_upstream_mode: TapUpstreamMode,
    pub scope_domains: Entity<TextareaState>,
    pub scope_processes: Entity<TextareaState>,
    pub scope_bypass: Entity<TextareaState>,
    pub scope_block_quic: bool,
    pub scope_clear_on_start: bool,
    pub scope_storage_mb: Entity<InputState>,
    pub routing_quick_target: Entity<InputState>,
    pub(super) pending_routing_quick_add: bool,
    _routing_quick_target_sub: Subscription,
    pub cert_info: Option<TapCertificateInfo>,
    scope_synced_config: Option<TapCaptureConfig>,
    last_notified_status_error: Option<String>,

    bp_refresh_task: Option<Task<()>>,
    pub(super) aux_task: Option<Task<()>>,
}

impl Drop for MitmPageState {
    fn drop(&mut self) {
        if let Some(flag) = self.stream_stop.take() {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

impl MitmPageState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = Lang::En;
        let flow_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "mitm.flows.search_placeholder"))
        });
        let bp_edit_method = cx.new(|cx| InputState::new(window, cx).placeholder("GET / POST"));
        let bp_edit_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.example.com/path"));
        let bp_edit_status = cx.new(|cx| InputState::new(window, cx).placeholder("200"));
        let bp_edit_body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.bp.body_placeholder"))
                .rows(4)
        });
        let compose_method = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("GET")
                .placeholder("GET")
        });
        let compose_url = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "mitm.compose.url_placeholder"))
        });
        let compose_headers = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.compose.headers_placeholder"))
                .rows(3)
        });
        let compose_body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.compose.body_placeholder"))
                .rows(4)
        });
        let rule_editor = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.rules.editor_placeholder"))
                .rows(14)
        });
        let new_group_name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "mitm.rules.new_group_placeholder"))
        });
        let new_bp_pattern = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "mitm.rules.bp_pattern_placeholder"))
        });
        let scope_domains = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.scope.domains_placeholder"))
                .rows(4)
        });
        let scope_processes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.scope.processes_placeholder"))
                .rows(3)
        });
        let scope_bypass = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "mitm.scope.bypass_placeholder"))
                .rows(3)
        });
        let scope_storage_mb = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("256")
                .placeholder("16 – 10240")
        });
        let routing_quick_target = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "mitm.routing.quick_add_placeholder"))
        });
        let routing_quick_target_sub = cx.subscribe_in(
            &routing_quick_target,
            window,
            |state, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    state.pending_routing_quick_add = true;
                    cx.notify();
                }
            },
        );

        Self {
            active_tab: MitmTab::Flows,
            active_session: None,
            active_instance_id: None,
            session_gen: 0,
            stream_stop: None,
            stream_task: None,
            stream_redraw_task: None,
            next_stream_redraw: None,
            stream_connected: false,
            stream_error: None,
            last_commit_seq: 0,
            flow_activity_seq: 0,
            paused_override: None,
            capture_count: 0,

            flows: Vec::new(),
            flow_pos_by_id: HashMap::new(),
            routing_times: Default::default(),
            flows_ui: flows::FlowsUiState::default(),
            idle_scroll: ScrollHandle::new(),
            routing_scroll: ScrollHandle::new(),
            rules_rail_scroll: ScrollHandle::new(),
            flow_kind: FlowKindFilter::All,
            flow_search,
            selected_flow_id: None,
            pending_locate_flow_id: None,
            pending_scroll_flow_id: None,
            inspector_tab: InspectorTab::Overview,
            selected_detail: None,
            detail_loading: false,
            detail_dirty: false,
            detail_error: None,
            detail_gen: 0,
            detail_task: None,

            req_body_text: String::new(),
            req_body_next_offset: 0,
            req_body_has_more: false,
            req_body_truncated: false,
            req_body_loading: false,
            req_body_decode_error: None,
            res_body_text: String::new(),
            res_body_next_offset: 0,
            res_body_has_more: false,
            res_body_truncated: false,
            res_body_loading: false,
            res_body_decode_error: None,
            body_load_task: None,

            ws_frames: Vec::new(),
            ws_next_after_seq: None,
            ws_loading: false,
            ws_load_task: None,

            pending_breakpoints: Vec::new(),
            pending_bp_count: 0,
            show_breakpoints_panel: false,
            active_bp_id: None,
            bp_edit_method,
            bp_edit_url,
            bp_edit_status,
            bp_edit_body,
            bp_busy: false,
            pending_bp_sync: None,

            show_compose_panel: false,
            compose_method,
            compose_url,
            compose_headers,
            compose_body,
            compose_busy: false,

            ruleset: TapRuleset::default(),
            saved_ruleset: TapRuleset::default(),
            rules_loaded: false,
            rules_busy: false,
            rules_error: None,
            selected_group_id: None,
            rule_editor,
            new_group_name,
            new_bp_pattern,
            new_bp_stage: "request".to_owned(),
            pending_rule_editor_text: None,
            pending_rules_request_id: None,
            rules_task: None,

            scope_mode: TapScopeMode::Targeted,
            scope_upstream_mode: TapUpstreamMode::default(),
            scope_domains,
            scope_processes,
            scope_bypass,
            scope_block_quic: true,
            scope_clear_on_start: true,
            scope_storage_mb,
            routing_quick_target,
            pending_routing_quick_add: false,
            _routing_quick_target_sub: routing_quick_target_sub,
            cert_info: None,
            scope_synced_config: None,
            last_notified_status_error: None,

            bp_refresh_task: None,
            aux_task: None,
        }
    }

    pub(crate) fn sync_ui_prefs(&mut self, prefs: Option<MitmUiPrefs>) {
        self.flows_ui.sync_ui_prefs(prefs);
    }

    pub fn sync_placeholders(&self, lang: Lang, window: &mut Window, cx: &mut App) {
        let single_inputs: [(Entity<InputState>, &'static str); 5] = [
            (self.flow_search.clone(), "mitm.flows.search_placeholder"),
            (self.compose_url.clone(), "mitm.compose.url_placeholder"),
            (
                self.new_group_name.clone(),
                "mitm.rules.new_group_placeholder",
            ),
            (
                self.new_bp_pattern.clone(),
                "mitm.rules.bp_pattern_placeholder",
            ),
            (
                self.routing_quick_target.clone(),
                "mitm.routing.quick_add_placeholder",
            ),
        ];
        for (input, key) in single_inputs {
            input.update(cx, |state, cx| {
                state.set_placeholder(tr(lang, key), window, cx)
            });
        }
        let textareas: [(Entity<TextareaState>, &'static str); 7] = [
            (self.bp_edit_body.clone(), "mitm.bp.body_placeholder"),
            (
                self.compose_headers.clone(),
                "mitm.compose.headers_placeholder",
            ),
            (self.compose_body.clone(), "mitm.compose.body_placeholder"),
            (self.rule_editor.clone(), "mitm.rules.editor_placeholder"),
            (self.scope_domains.clone(), "mitm.scope.domains_placeholder"),
            (
                self.scope_processes.clone(),
                "mitm.scope.processes_placeholder",
            ),
            (self.scope_bypass.clone(), "mitm.scope.bypass_placeholder"),
        ];
        for (textarea, key) in textareas {
            textarea.update(cx, |state, cx| {
                state.set_placeholder(tr(lang, key), window, cx)
            });
        }
    }

    pub fn flush_pending_editor_syncs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(source) = self.pending_rule_editor_text.take() {
            self.rule_editor.update(cx, |editor, cx| {
                editor.set_value(source, window, cx);
            });
        }
        if let Some(bp) = self.pending_bp_sync.take() {
            self.bp_edit_method.update(cx, |input, cx| {
                input.set_value(bp.method.clone(), window, cx);
            });
            self.bp_edit_url.update(cx, |input, cx| {
                input.set_value(bp.url.clone(), window, cx);
            });
            self.bp_edit_status.update(cx, |input, cx| {
                let status = if bp.status > 0 {
                    bp.status.to_string()
                } else {
                    String::new()
                };
                input.set_value(status, window, cx);
            });
            self.bp_edit_body.update(cx, |input, cx| {
                input.set_value(bp.body.unwrap_or_default(), window, cx);
            });
        }
    }

    pub fn sync_with_status(
        &mut self,
        status: &TapSessionStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if status.diagnosis.is_none() {
            self.sync_scope_form(&status.config, window, cx);
        }

        let next_session = if status.running {
            status
                .api_addr
                .as_ref()
                .zip(status.ui_token.as_ref())
                .filter(|(addr, token)| !addr.is_empty() && !token.is_empty())
                .map(|(addr, token)| (addr.clone(), token.clone()))
        } else {
            None
        };
        let next_instance = next_session
            .as_ref()
            .and_then(|_| status.instance_id.clone());

        let session_changed =
            self.active_session != next_session || self.active_instance_id != next_instance;
        if session_changed {
            match next_session {
                Some((api_addr, ui_token)) => {
                    self.paused_override = Some(status.paused);
                    self.start_stream(api_addr, ui_token, cx);
                    self.active_instance_id = next_instance;
                }
                None => {
                    self.stop_stream(cx);
                    self.paused_override = None;
                    self.cert_info = None;
                }
            }
        }
        session_changed
    }

    pub fn sync_scope_form(
        &mut self,
        config: &TapCaptureConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scope_synced_config.as_ref() == Some(config) {
            return;
        }
        let any_focused = self
            .scope_domains
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            || self
                .scope_processes
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .scope_bypass
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .scope_storage_mb
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        if any_focused {
            return;
        }
        self.apply_config_to_scope_form(config, window, cx);
    }

    pub fn apply_config_to_scope_form(
        &mut self,
        config: &TapCaptureConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scope_mode = config.scope_mode;
        self.scope_upstream_mode = config.upstream_mode;
        self.scope_block_quic = config.block_quic;
        self.scope_clear_on_start = config.clear_on_start;
        let domains = format_line_list(&config.domains);
        let processes = format_line_list(&config.processes);
        let bypass = format_line_list(&config.bypass_hosts);
        let storage = config.storage_mb.to_string();
        self.scope_domains
            .update(cx, |input, cx| input.set_value(domains, window, cx));
        self.scope_processes
            .update(cx, |input, cx| input.set_value(processes, window, cx));
        self.scope_bypass
            .update(cx, |input, cx| input.set_value(bypass, window, cx));
        self.scope_storage_mb
            .update(cx, |input, cx| input.set_value(storage, window, cx));
        self.scope_synced_config = Some(config.clone());
    }

    pub fn build_scope_config(&self, cx: &App) -> Result<TapCaptureConfig, &'static str> {
        let storage_raw = self.scope_storage_mb.read(cx).value();
        let Some(storage_mb) = validate_storage_mb(&storage_raw) else {
            return Err("mitm.scope.storage_invalid");
        };
        let config = TapCaptureConfig {
            scope_mode: self.scope_mode,
            upstream_mode: self.scope_upstream_mode,
            domains: parse_line_list(&self.scope_domains.read(cx).value()),
            processes: parse_line_list(&self.scope_processes.read(cx).value()),
            bypass_hosts: parse_line_list(&self.scope_bypass.read(cx).value()),
            block_quic: self.scope_block_quic,
            clear_on_start: self.scope_clear_on_start,
            storage_mb,
        };
        Ok(config.normalized())
    }

    pub fn is_paused(&self, status: &TapSessionStatus) -> bool {
        self.paused_override.unwrap_or(status.paused)
    }

    pub(super) fn session_gen(&self) -> u64 {
        self.session_gen
    }

    pub fn current_client(&self) -> Option<Result<TapClient, crate::domain::AppError>> {
        self.active_session
            .as_ref()
            .map(|(addr, token)| TapClient::new(addr.clone(), token.clone()))
    }

    fn reset_session_state(&mut self) {
        self.stream_redraw_task = None;
        self.next_stream_redraw = None;
        self.session_gen = self.session_gen.wrapping_add(1);
        self.detail_gen = self.detail_gen.wrapping_add(1);
        self.detail_task = None;
        self.body_load_task = None;
        self.ws_load_task = None;
        self.bp_refresh_task = None;
        self.rules_task = None;
        if self.pending_rules_request_id.is_none() {
            self.rules_busy = false;
        }
        self.aux_task = None;
        self.last_commit_seq = 0;
        self.flow_activity_seq = 0;
        self.capture_count = 0;
        self.flows.clear();
        self.flow_pos_by_id.clear();
        self.routing_times.get_mut().clear();
        self.selected_flow_id = None;
        self.pending_locate_flow_id = None;
        self.pending_scroll_flow_id = None;
        self.selected_detail = None;
        self.detail_loading = false;
        self.detail_error = None;
        self.reset_body_buffers();
        self.flows_ui.reset_for_clear();
        self.ws_frames.clear();
        self.ws_next_after_seq = None;
        self.ws_loading = false;
        self.pending_breakpoints.clear();
        self.pending_bp_count = 0;
        self.active_bp_id = None;
        self.pending_bp_sync = None;
        self.bp_busy = false;
        self.compose_busy = false;
        self.cert_info = None;
    }

    pub fn stop_stream(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.stream_stop.take() {
            flag.store(true, Ordering::SeqCst);
        }
        self.stream_task = None;
        self.active_session = None;
        self.active_instance_id = None;
        self.stream_connected = false;
        self.stream_error = None;
        self.reset_session_state();
        cx.notify();
    }

    fn start_stream(&mut self, api_addr: String, ui_token: String, cx: &mut Context<Self>) {
        if let Some(flag) = self.stream_stop.take() {
            flag.store(true, Ordering::SeqCst);
        }
        self.stream_task = None;
        self.reset_session_state();
        let expected_session = self.session_gen;
        let stop = Arc::new(AtomicBool::new(false));
        self.stream_stop = Some(Arc::clone(&stop));
        self.active_session = Some((api_addr.clone(), ui_token.clone()));
        self.stream_connected = false;
        self.stream_error = None;

        let (sender, mut receiver) = futures::channel::mpsc::unbounded::<StreamMessage>();
        let thread_stop = Arc::clone(&stop);
        let _ = std::thread::Builder::new()
            .name("verge-tap-sse".into())
            .spawn(move || {
                let client = match TapClient::new(api_addr, ui_token) {
                    Ok(client) => client,
                    Err(error) => {
                        let _ = sender.unbounded_send(StreamMessage::Disconnected(error.message));
                        return;
                    }
                };
                let initial_filter = TapFlowFilter {
                    limit: Some(200),
                    ..TapFlowFilter::default()
                };
                let backoff = || {
                    for _ in 0..8 {
                        if thread_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                };
                'snapshot: while !thread_stop.load(Ordering::Relaxed) {
                    let status = client.status().ok();
                    let (flows, mut after_seq) = match client.list_flows(&initial_filter) {
                        Ok(page) => (page.flows, page.commit_seq),
                        Err(error) => {
                            if sender
                                .unbounded_send(StreamMessage::Disconnected(error.message))
                                .is_err()
                            {
                                return;
                            }
                            backoff();
                            continue;
                        }
                    };
                    let breakpoints = client.list_pending_breakpoints().unwrap_or_default();
                    let rules = client.get_rules().ok();
                    let cert = client.get_certificate().ok();
                    if sender
                        .unbounded_send(StreamMessage::Bootstrap {
                            status,
                            flows,
                            commit_seq: after_seq,
                            breakpoints,
                            rules,
                            cert,
                        })
                        .is_err()
                    {
                        return;
                    }

                    let stream_filter = TapFlowFilter::default();
                    while !thread_stop.load(Ordering::Relaxed) {
                        let _ = sender.unbounded_send(StreamMessage::Connected);
                        let mut reset = false;
                        let result = client.stream_events(
                            after_seq,
                            &stream_filter,
                            true,
                            Arc::clone(&thread_stop),
                            |event| {
                                match &event {
                                    TapStreamEvent::Flow(flow) => {
                                        after_seq = after_seq.max(flow.commit_seq);
                                    }
                                    TapStreamEvent::Sse(update) | TapStreamEvent::Ws(update) => {
                                        after_seq = after_seq.max(update.commit_seq);
                                    }
                                    TapStreamEvent::Reset { .. } => {
                                        reset = true;
                                        let _ = sender.unbounded_send(StreamMessage::Event(event));
                                        return false;
                                    }
                                    TapStreamEvent::Cursor { commit_seq } => {
                                        after_seq = *commit_seq;
                                    }
                                    TapStreamEvent::Breakpoints { .. } => {}
                                }
                                sender.unbounded_send(StreamMessage::Event(event)).is_ok()
                                    && !thread_stop.load(Ordering::Relaxed)
                            },
                        );
                        if thread_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        if let Err(error) = result {
                            let _ =
                                sender.unbounded_send(StreamMessage::Disconnected(error.message));
                        }
                        backoff();
                        if reset {
                            continue 'snapshot;
                        }
                    }
                }
            });

        let ui_stop = Arc::clone(&stop);
        self.stream_task = Some(cx.spawn(async move |this, cx| {
            while let Some(message) = receiver.next().await {
                if ui_stop.load(Ordering::Relaxed) {
                    break;
                }
                let ok = this.update(cx, |state, cx| {
                    if state.session_gen == expected_session {
                        state.handle_stream_message(message, cx);
                    }
                });
                if ok.is_err() {
                    ui_stop.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }));
    }

    fn rebuild_flow_pos_index(&mut self) {
        self.flow_pos_by_id.clear();
        self.flow_pos_by_id.reserve(self.flows.len());
        for (idx, flow) in self.flows.iter().enumerate() {
            self.flow_pos_by_id.insert(flow.id, idx);
        }
    }

    fn ensure_flow_pos_index(&mut self) {
        if self.flow_pos_by_id.len() != self.flows.len() {
            self.rebuild_flow_pos_index();
        }
    }

    fn flow_pos(&mut self, flow_id: i64) -> Option<usize> {
        self.ensure_flow_pos_index();
        if let Some(&idx) = self.flow_pos_by_id.get(&flow_id)
            && self.flows.get(idx).is_some_and(|flow| flow.id == flow_id)
        {
            return Some(idx);
        }
        None
    }

    pub(super) fn flow_by_id(&self, flow_id: i64) -> Option<&TapFlowSummary> {
        if let Some(&idx) = self.flow_pos_by_id.get(&flow_id)
            && let Some(flow) = self.flows.get(idx)
            && flow.id == flow_id
        {
            return Some(flow);
        }
        self.flows.iter().find(|flow| flow.id == flow_id)
    }

    fn flush_stream_redraw(&mut self, cx: &mut Context<Self>) {
        self.stream_redraw_task = None;
        self.next_stream_redraw = Some(cx.background_executor().now() + STREAM_REDRAW_INTERVAL);
        cx.notify();
    }

    // Apply messages immediately. One trailing timer publishes the last change
    // even if the stream goes quiet before the next redraw.
    fn request_stream_redraw(&mut self, cx: &mut Context<Self>) {
        if self.stream_redraw_task.is_some() {
            return;
        }
        let now = cx.background_executor().now();
        if let Some(deadline) = self.next_stream_redraw
            && deadline > now
        {
            let timer = cx.background_executor().timer(deadline - now);
            self.stream_redraw_task = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |state, cx| state.flush_stream_redraw(cx));
            }));
        } else {
            self.flush_stream_redraw(cx);
        }
    }

    fn handle_stream_message(&mut self, message: StreamMessage, cx: &mut Context<Self>) {
        match message {
            StreamMessage::Bootstrap {
                status,
                flows,
                commit_seq,
                breakpoints,
                rules,
                cert,
            } => {
                self.stream_connected = true;
                self.stream_error = None;
                self.last_commit_seq = commit_seq;
                self.flow_activity_seq = 0;
                if let Some(status) = status {
                    self.paused_override = Some(status.paused);
                    self.capture_count = status.capture_count;
                }
                self.flows.clear();
                tap::merge_flows(&mut self.flows, flows, MAX_FLOWS);
                self.rebuild_flow_pos_index();
                self.flows_ui.on_bootstrap_flows();
                if let Some(id) = self.selected_flow_id {
                    if self.flow_by_id(id).is_some()
                        || self.pending_locate_flow_id == Some(id)
                    {
                        self.fetch_flow_detail(id, cx);
                    } else {
                        self.selected_flow_id = None;
                        self.selected_detail = None;
                        self.ws_frames.clear();
                        self.ws_next_after_seq = None;
                        self.reset_body_buffers();
                        self.flows_ui.reset_for_clear();
                    }
                }
                self.pending_bp_count = breakpoints.len();
                self.pending_breakpoints = breakpoints;
                if let Some(ruleset) = rules
                    && !self.is_rules_dirty(cx)
                    && !self.has_pending_rules_request()
                {
                    self.apply_loaded_ruleset(ruleset);
                }
                if let Some(cert) = cert {
                    self.cert_info = Some(cert);
                }
                self.flush_stream_redraw(cx);
            }
            StreamMessage::Connected => {
                self.stream_connected = true;
                self.stream_error = None;
                self.flush_stream_redraw(cx);
            }
            StreamMessage::Disconnected(error) => {
                self.stream_connected = false;
                self.stream_error = Some(error);
                self.flush_stream_redraw(cx);
            }
            StreamMessage::Event(event) => {
                self.apply_stream_event(event, cx);
            }
        }
    }

    fn apply_stream_event(&mut self, event: TapStreamEvent, cx: &mut Context<Self>) {
        match event {
            TapStreamEvent::Flow(summary) => {
                let flow_id = summary.id;
                let active = summary.diagnostics.capture_active == Some(true);
                if let Some(idx) = self.flow_pos(flow_id) {
                    if self.flows[idx].commit_seq >= summary.commit_seq {
                        return;
                    }
                    self.last_commit_seq = self.last_commit_seq.max(summary.commit_seq);
                    self.flow_activity_seq = self.flow_activity_seq.wrapping_add(1);
                    self.flows[idx] = summary;
                } else {
                    self.last_commit_seq = self.last_commit_seq.max(summary.commit_seq);
                    self.flow_activity_seq = self.flow_activity_seq.wrapping_add(1);
                    if self.flows.first().is_none_or(|first| flow_id > first.id) {
                        self.flows.insert(0, summary);
                        if self.flows.len() > MAX_FLOWS {
                            self.flows.truncate(MAX_FLOWS);
                        }
                    } else {
                        tap::merge_flows(&mut self.flows, std::iter::once(summary), MAX_FLOWS);
                    }
                    self.rebuild_flow_pos_index();
                    if self.flow_pos_by_id.contains_key(&flow_id) {
                        self.flows_ui.record_arrival(flow_id);
                    }
                }
                self.capture_count = self.capture_count.max(self.flows.len() as i64);
                if self.selected_flow_id == Some(flow_id) {
                    if self.detail_loading {
                        self.detail_dirty = true;
                    } else if !active || self.selected_detail.is_none() {
                        self.fetch_flow_detail(flow_id, cx);
                    }
                }
                self.request_stream_redraw(cx);
            }
            TapStreamEvent::Sse(update) => {
                self.last_commit_seq = self.last_commit_seq.max(update.commit_seq);
                self.flow_activity_seq = self.flow_activity_seq.wrapping_add(1);
                if let Some(idx) = self.flow_pos(update.flow_id) {
                    self.flows[idx].apply_live_update(&update, false);
                }
                if self.selected_flow_id == Some(update.flow_id) && self.detail_loading {
                    self.detail_dirty = true;
                }
                if self.selected_flow_id == Some(update.flow_id)
                    && let Some(detail) = self.selected_detail.as_mut()
                    && detail.summary.commit_seq < update.commit_seq
                {
                    detail.summary.apply_live_update(&update, false);
                    self.flows_ui.append_sse_events(detail, update.events);
                }
                self.request_stream_redraw(cx);
            }
            TapStreamEvent::Ws(update) => {
                self.last_commit_seq = self.last_commit_seq.max(update.commit_seq);
                self.flow_activity_seq = self.flow_activity_seq.wrapping_add(1);
                if let Some(idx) = self.flow_pos(update.flow_id) {
                    self.flows[idx].apply_live_update(&update, true);
                }
                if self.selected_flow_id == Some(update.flow_id) {
                    self.detail_dirty |= self.detail_loading;
                    if let Some(detail) = self.selected_detail.as_mut() {
                        detail.summary.apply_live_update(&update, true);
                    }
                }
                if self.selected_flow_id == Some(update.flow_id)
                    && self.inspector_tab == InspectorTab::Ws
                    && !self.ws_loading
                {
                    self.fetch_ws_frames(true, cx);
                }
                self.request_stream_redraw(cx);
            }
            TapStreamEvent::Cursor { commit_seq } => {
                self.last_commit_seq = self.last_commit_seq.max(commit_seq);
            }
            // The worker reloads the snapshot. Flush the preceding batch now.
            TapStreamEvent::Reset { .. } => self.flush_stream_redraw(cx),
            TapStreamEvent::Breakpoints { pending_count } => {
                self.pending_bp_count = pending_count;
                if pending_count == 0 {
                    self.pending_breakpoints.clear();
                    self.active_bp_id = None;
                } else {
                    self.refresh_pending_breakpoints(cx);
                }
                self.flush_stream_redraw(cx);
            }
        }
    }

    fn reset_body_buffers(&mut self) {
        self.req_body_text.clear();
        self.req_body_next_offset = 0;
        self.req_body_has_more = false;
        self.req_body_truncated = false;
        self.req_body_loading = false;
        self.req_body_decode_error = None;
        self.res_body_text.clear();
        self.res_body_next_offset = 0;
        self.res_body_has_more = false;
        self.res_body_truncated = false;
        self.res_body_loading = false;
        self.res_body_decode_error = None;
        self.flows_ui.reset_body_caches();
    }

    pub fn locate_flow(&mut self, flow_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if flow_id <= 0 {
            return;
        }
        self.active_tab = MitmTab::Flows;
        self.flow_kind = FlowKindFilter::All;
        self.flows_ui.reset_filters_and_sort();
        if !self.flow_search.read(cx).value().is_empty() {
            self.flow_search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.pending_locate_flow_id = Some(flow_id);
        self.pending_scroll_flow_id = Some(flow_id);
        self.select_flow(flow_id, cx);
    }

    pub fn select_flow(&mut self, flow_id: i64, cx: &mut Context<Self>) {
        if self.selected_flow_id == Some(flow_id) && self.selected_detail.is_some() {
            return;
        }
        self.selected_flow_id = Some(flow_id);
        let is_sse = self
            .flow_by_id(flow_id)
            .is_some_and(|flow| flow.is_sse || flow.sse_event_count > 0);
        let is_ws = self
            .flow_by_id(flow_id)
            .is_some_and(|flow| flow.is_websocket || flow.ws_frame_count > 0);
        if (self.inspector_tab == InspectorTab::Sse && !is_sse)
            || (self.inspector_tab == InspectorTab::Ws && !is_ws)
        {
            self.inspector_tab = InspectorTab::Overview;
        }
        self.selected_detail = None;
        self.detail_error = None;
        self.ws_frames.clear();
        self.ws_next_after_seq = None;
        self.reset_body_buffers();
        self.fetch_flow_detail(flow_id, cx);
        cx.notify();
    }

    fn fetch_flow_detail(&mut self, flow_id: i64, cx: &mut Context<Self>) {
        let Some(Ok(client)) = self.current_client() else {
            return;
        };
        let is_ws = self
            .flow_by_id(flow_id)
            .is_some_and(|flow| flow.is_websocket || flow.ws_frame_count > 0);
        self.detail_gen = self.detail_gen.wrapping_add(1);
        let expected_gen = self.detail_gen;
        self.detail_loading = true;
        self.detail_dirty = false;
        self.req_body_loading = true;
        self.res_body_loading = true;
        self.ws_loading = is_ws;

        self.detail_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let detail = client.get_flow(flow_id)?;
                    let req_chunk = if detail.request_body.captured_size > 0 {
                        Some(client.get_body(flow_id, "request", 0, BODY_CHUNK_LIMIT, true)?)
                    } else {
                        None
                    };
                    let res_chunk = if detail.response_body.captured_size > 0 {
                        Some(client.get_body(flow_id, "response", 0, BODY_CHUNK_LIMIT, true)?)
                    } else {
                        None
                    };
                    let load_ws =
                        is_ws || detail.summary.is_websocket || detail.summary.ws_frame_count > 0;
                    let ws_page = if load_ws {
                        Some(client.get_ws_frames(flow_id, 0, WS_FRAMES_PAGE_LIMIT)?)
                    } else {
                        None
                    };
                    Ok::<_, crate::domain::AppError>((detail, req_chunk, res_chunk, ws_page))
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                if state.detail_gen != expected_gen || state.selected_flow_id != Some(flow_id) {
                    return;
                }
                if state.pending_locate_flow_id == Some(flow_id) {
                    state.pending_locate_flow_id = None;
                }
                state.detail_loading = false;
                state.req_body_loading = false;
                state.res_body_loading = false;
                state.ws_loading = false;
                match outcome {
                    Ok((detail, req_chunk, res_chunk, ws_page)) => {
                        state.detail_error = None;
                        state.flows_ui.clear_sse_previews();
                        state.selected_detail = Some(detail);
                        if let Some(chunk) = req_chunk {
                            state.apply_body_chunk("request", chunk, true);
                        }
                        if let Some(chunk) = res_chunk {
                            state.apply_body_chunk("response", chunk, true);
                        }
                        if let Some(page) = ws_page {
                            state.ws_frames = page.frames;
                            state.ws_next_after_seq = page.next_after_seq;
                        }
                    }
                    Err(error) => {
                        state.detail_error = Some(error.message);
                    }
                }
                if state.detail_dirty {
                    state.fetch_flow_detail(flow_id, cx);
                }
                cx.notify();
            });
        }));
    }

    fn apply_body_chunk(&mut self, side: &str, chunk: TapBodyChunk, replace: bool) {
        if side == "request" {
            if replace {
                self.req_body_text = chunk.data;
            } else {
                self.req_body_text.push_str(&chunk.data);
            }
            self.req_body_next_offset = chunk.next_offset;
            self.req_body_has_more = chunk.has_more;
            self.req_body_truncated = chunk.truncated;
            self.req_body_decode_error = chunk.decode_error;
        } else {
            if replace {
                self.res_body_text = chunk.data;
            } else {
                self.res_body_text.push_str(&chunk.data);
            }
            self.res_body_next_offset = chunk.next_offset;
            self.res_body_has_more = chunk.has_more;
            self.res_body_truncated = chunk.truncated;
            self.res_body_decode_error = chunk.decode_error;
        }
    }

    pub fn load_more_body(&mut self, side: &'static str, cx: &mut Context<Self>) {
        let Some(flow_id) = self.selected_flow_id else {
            return;
        };
        let (offset, loading) = if side == "request" {
            (self.req_body_next_offset, self.req_body_loading)
        } else {
            (self.res_body_next_offset, self.res_body_loading)
        };
        if loading {
            return;
        }
        let Some(Ok(client)) = self.current_client() else {
            return;
        };
        if side == "request" {
            self.req_body_loading = true;
        } else {
            self.res_body_loading = true;
        }
        let expected_gen = self.detail_gen;
        cx.notify();

        self.body_load_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(
                    async move { client.get_body(flow_id, side, offset, BODY_CHUNK_LIMIT, true) },
                )
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.detail_gen != expected_gen || state.selected_flow_id != Some(flow_id) {
                    return;
                }
                if side == "request" {
                    state.req_body_loading = false;
                } else {
                    state.res_body_loading = false;
                }
                match result {
                    Ok(chunk) => state.apply_body_chunk(side, chunk, false),
                    Err(error) => state.detail_error = Some(error.message),
                }
                cx.notify();
            });
        }));
    }

    pub fn load_more_ws_frames(&mut self, cx: &mut Context<Self>) {
        self.fetch_ws_frames(false, cx);
    }

    fn fetch_ws_frames(&mut self, from_stream: bool, cx: &mut Context<Self>) {
        let Some(flow_id) = self.selected_flow_id else {
            return;
        };
        if self.ws_loading {
            return;
        }
        let Some(Ok(client)) = self.current_client() else {
            return;
        };
        let after_seq = self
            .ws_next_after_seq
            .or_else(|| self.ws_frames.last().map(|frame| frame.seq))
            .unwrap_or(0);
        let expected_gen = self.detail_gen;
        self.ws_loading = true;
        if !from_stream {
            cx.notify();
        }

        self.ws_load_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(
                    async move { client.get_ws_frames(flow_id, after_seq, WS_FRAMES_PAGE_LIMIT) },
                )
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.detail_gen != expected_gen || state.selected_flow_id != Some(flow_id) {
                    return;
                }
                state.ws_loading = false;
                match result {
                    Err(error) => state.detail_error = Some(error.message),
                    Ok(page) => {
                        for frame in page.frames {
                            if state
                                .ws_frames
                                .last()
                                .is_none_or(|last| frame.seq > last.seq)
                            {
                                state.ws_frames.push(frame);
                            }
                        }
                        state.ws_next_after_seq = page.next_after_seq;
                    }
                }
                if from_stream && state.detail_error.is_none() {
                    state.request_stream_redraw(cx);
                } else {
                    cx.notify();
                }
            });
        }));
    }

    pub fn refresh_pending_breakpoints(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(client)) = self.current_client() else {
            return;
        };
        let expected_session = self.session_gen;
        self.bp_refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { client.list_pending_breakpoints() })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.session_gen != expected_session {
                    return;
                }
                if let Ok(list) = result {
                    state.pending_bp_count = list.len();
                    state.pending_breakpoints = list;
                    if let Some(active_id) = state.active_bp_id.clone() {
                        if !state
                            .pending_breakpoints
                            .iter()
                            .any(|bp| bp.id == active_id)
                        {
                            state.active_bp_id =
                                state.pending_breakpoints.first().map(|bp| bp.id.clone());
                            if let Some(first) = state.pending_breakpoints.first().cloned() {
                                state.pending_bp_sync = Some(first);
                            }
                        }
                    } else if let Some(first) = state.pending_breakpoints.first().cloned() {
                        state.active_bp_id = Some(first.id.clone());
                        state.pending_bp_sync = Some(first);
                    }
                    cx.notify();
                }
            });
        }));
    }

    pub fn toggle_pause(&mut self, target_paused: bool, cx: &mut Context<Self>) {
        let Some(Ok(client)) = self.current_client() else {
            return;
        };
        let expected_session = self.session_gen;
        self.paused_override = Some(target_paused);
        cx.notify();
        self.aux_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    client.patch_settings(&TapSettingsPatch {
                        paused: Some(target_paused),
                        ..TapSettingsPatch::default()
                    })
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.session_gen != expected_session {
                    return;
                }
                if result.is_err() {
                    state.paused_override = Some(!target_paused);
                }
                cx.notify();
            });
        }));
    }

    pub fn clear_flows(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(client)) = self.current_client() else {
            return;
        };
        let expected_session = self.session_gen;
        self.aux_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { client.clear_flows() })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.session_gen != expected_session {
                    return;
                }
                if result.is_ok() {
                    state.flow_activity_seq = 0;
                    state.flows.clear();
                    state.flow_pos_by_id.clear();
                    state.routing_times.get_mut().clear();
                    state.capture_count = 0;
                    state.selected_flow_id = None;
                    state.selected_detail = None;
                    state.ws_frames.clear();
                    state.ws_next_after_seq = None;
                    state.reset_body_buffers();
                    state.flows_ui.reset_for_clear();
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn apply_loaded_ruleset(&mut self, ruleset: TapRuleset) {
        let previous_id = self.selected_group_id.clone();
        self.saved_ruleset = ruleset.clone();
        self.ruleset = ruleset;
        self.rules_loaded = true;
        self.rules_error = None;
        let next_group = previous_id
            .and_then(|id| self.ruleset.groups.iter().find(|group| group.id == id))
            .or_else(|| self.ruleset.groups.first())
            .cloned();
        if let Some(group) = next_group {
            self.selected_group_id = Some(group.id);
            self.pending_rule_editor_text = Some(group.source);
        } else {
            self.selected_group_id = None;
            self.pending_rule_editor_text = Some(String::new());
        }
    }

    pub(super) fn commit_active_rule_editor_to_ruleset(&mut self, cx: &App) {
        let Some(selected_id) = self.selected_group_id.as_deref() else {
            return;
        };
        let source = self.rule_editor.read(cx).value().to_string();
        if let Some(group) = self
            .ruleset
            .groups
            .iter_mut()
            .find(|group| group.id == selected_id)
        {
            group.source = source;
        }
    }

    pub fn effective_ruleset(&self, cx: &App) -> TapRuleset {
        let mut current = self.ruleset.clone();
        if self.pending_rule_editor_text.is_none()
            && let Some(selected_id) = self.selected_group_id.as_deref()
            && let Some(group) = current.groups.iter_mut().find(|g| g.id == selected_id)
        {
            group.source = self.rule_editor.read(cx).value().to_string();
        }
        current
    }

    pub fn is_rules_dirty(&self, cx: &App) -> bool {
        if !self.rules_loaded {
            return self.effective_ruleset(cx) != TapRuleset::default();
        }
        self.effective_ruleset(cx) != self.saved_ruleset
    }

    pub fn has_pending_rules_request(&self) -> bool {
        self.pending_rules_request_id.is_some() || self.rules_task.is_some()
    }

    pub fn cancel_pending_rules_request(&mut self) {
        self.pending_rules_request_id = None;
        self.rules_task = None;
        self.rules_busy = false;
    }
}

impl MainView {
    pub(crate) fn sync_mitm_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let status = self.state.tap_status.clone();
        let mitm_ui_prefs = self
            .state
            .application_settings
            .as_ref()
            .map(|snapshot| snapshot.settings.mitm_ui_prefs);
        let last_command_error = self
            .state
            .last_error
            .as_ref()
            .map(|error| error.message.clone());
        let mut status_error_toast = None;
        let session_changed = self.mitm_page.update(cx, |page, cx| {
            page.sync_ui_prefs(mitm_ui_prefs);
            status_error_toast = resolve_status_error_toast(
                &mut page.last_notified_status_error,
                status.running,
                status.last_error.as_deref(),
                last_command_error.as_deref(),
            );
            page.sync_with_status(&status, window, cx)
        });
        if let Some(err) = status_error_toast {
            window.push_notification(Notification::error(err).autohide(false), cx);
        }
        if session_changed && !status.running {
            let should_load = {
                let page = self.mitm_page.read(cx);
                page.active_tab == MitmTab::Rules
                    && !page.is_rules_dirty(cx)
                    && !page.has_pending_rules_request()
            };
            if should_load {
                self.load_mitm_rules(cx);
            }
        }
    }

    pub(crate) fn persist_mitm_ui_prefs(&mut self, prefs: MitmUiPrefs, cx: &mut Context<Self>) {
        let normalized = prefs.normalized();
        let Some(snapshot) = self.state.application_settings.as_mut() else {
            return;
        };
        if snapshot.settings.mitm_ui_prefs == normalized {
            return;
        }
        snapshot.settings.mitm_ui_prefs = normalized;
        let settings = snapshot.settings.clone();
        self.dispatch(UiAction::UpdateSettings(settings), cx);
    }

    pub(crate) fn load_mitm_rules(&mut self, cx: &mut Context<Self>) {
        self.mitm_page.update(cx, |page, cx| {
            page.rules_task = None;
            page.rules_busy = true;
            page.rules_error = None;
            cx.notify();
        });
        let request_id = self.dispatch_sheet_request(UiAction::LoadTapRules, cx);
        self.mitm_page.update(cx, |page, cx| {
            page.pending_rules_request_id = request_id;
            if request_id.is_none() {
                page.rules_busy = false;
            }
            cx.notify();
        });
    }

    pub(crate) fn save_mitm_rules(&mut self, cx: &mut Context<Self>) {
        if !self.mitm_page.read(cx).rules_loaded {
            return;
        }
        let ruleset = self.mitm_page.update(cx, |page, cx| {
            page.rules_task = None;
            page.commit_active_rule_editor_to_ruleset(cx);
            page.rules_busy = true;
            page.rules_error = None;
            cx.notify();
            page.ruleset.clone()
        });
        let request_id = self.dispatch_sheet_request(UiAction::UpdateTapRules { ruleset }, cx);
        self.mitm_page.update(cx, |page, cx| {
            page.pending_rules_request_id = request_id;
            if request_id.is_none() {
                page.rules_busy = false;
            }
            cx.notify();
        });
    }

    pub(crate) fn mitm_rules_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let UiResponse::Tap { request, result } = &envelope.response else {
            return;
        };
        let is_save = match request {
            TapCommand::GetRules => false,
            TapCommand::UpdateRules { .. } => true,
            _ => return,
        };
        let pending_id = self.mitm_page.read(cx).pending_rules_request_id;
        match (pending_id, envelope.request_id) {
            (Some(expected), actual) if actual != Some(expected) => return,
            (None, Some(_)) => return,
            _ => {}
        }
        let lang = self.lang();
        let running = self.state.tap_status.running;
        self.mitm_page.update(cx, |page, cx| {
            page.pending_rules_request_id = None;
            page.rules_busy = false;
            match result {
                Ok(TapCommandOutput::Rules(ruleset)) => {
                    page.apply_loaded_ruleset(ruleset.clone());
                    page.flush_pending_editor_syncs(window, cx);
                }
                Ok(_) => {}
                Err(error) => {
                    page.rules_error = Some(error.message.clone());
                }
            }
            cx.notify();
        });
        match result {
            Ok(TapCommandOutput::Rules(_)) if is_save => {
                let key = if running {
                    "mitm.rules.saved"
                } else {
                    "mitm.rules.saved_offline"
                };
                window.push_notification(Notification::success(tr(lang, key)), cx);
            }
            Ok(_) => {}
            Err(error) => {
                window.push_notification(
                    Notification::error(error.message.clone()).autohide(false),
                    cx,
                );
            }
        }
    }

    pub(crate) fn sync_mitm_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        self.mitm_page.update(cx, |page, cx| {
            page.sync_placeholders(lang, window, cx);
        });
    }

    pub(crate) fn start_mitm_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        match self.mitm_page.read(cx).build_scope_config(cx) {
            Ok(config) => self.dispatch(UiAction::StartTap { config }, cx),
            Err(key) => {
                window.push_notification(Notification::error(tr(lang, key)), cx);
            }
        }
    }
}

pub fn render(view: &MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let mitm_ui_prefs = view
        .state
        .application_settings
        .as_ref()
        .map(|snapshot| snapshot.settings.mitm_ui_prefs);
    let trigger_quick_add = view.mitm_page.update(cx, |page, cx| {
        page.sync_ui_prefs(mitm_ui_prefs);
        page.flush_pending_editor_syncs(window, cx);
        std::mem::take(&mut page.pending_routing_quick_add)
    });
    if trigger_quick_add {
        let entity = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = entity.update(cx, |this, cx| {
                routing::quick_add_target_domain(this, window, cx);
            });
        });
    }

    let hairline = ink(c::HAIRLINE, cx);
    let running = view.state.tap_status.running;
    let active_tab = view.mitm_page.read(cx).active_tab;

    let body = match active_tab {
        MitmTab::Routing => routing::render(view, cx),
        MitmTab::Flows => {
            if running {
                flows::render(view, window, cx)
            } else {
                render_stopped_flows(view, cx)
            }
        }
        MitmTab::Rules => rules::render(view, cx),
    };

    v_flex()
        .id("mitm-page")
        .debug_selector(|| "mitm-page".into())
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .child(render_topbar(view, hairline, cx))
        .when_some(
            render_diagnosis_banner(view, hairline, cx),
            |col, banner| col.child(banner),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(body),
        )
        .into_any_element()
}

fn render_topbar(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    const TABS: [MitmTab; 3] = [MitmTab::Routing, MitmTab::Flows, MitmTab::Rules];
    let lang = view.lang();
    let tap_status = &view.state.tap_status;
    let running = tap_status.running;
    let busy = view.state.tap_busy;
    let page_state = view.mitm_page.read(cx);
    let current_tab = page_state.active_tab;
    let paused = page_state.is_paused(tap_status);

    let (status_variant, status_label) = if running {
        if paused {
            (BadgeVariant::Outline, tr(lang, "mitm.status.paused"))
        } else {
            (BadgeVariant::Primary, tr(lang, "mitm.status.running"))
        }
    } else {
        (BadgeVariant::Secondary, tr(lang, "mitm.status.stopped"))
    };
    let status_badge = div()
        .debug_selector(|| "mitm-status-badge".into())
        .flex_shrink_0()
        .child(
            Badge::new(status_label)
                .variant(status_variant)
                .dot(running && !paused),
        );

    let tab_key = |tab: MitmTab| -> &'static str {
        match tab {
            MitmTab::Routing => "routing",
            MitmTab::Flows => "flows",
            MitmTab::Rules => "rules",
        }
    };
    let tab_items: Vec<SegmentItem> = TABS
        .into_iter()
        .map(|tab| {
            let label = match tab {
                MitmTab::Routing => tr(lang, "mitm.tab.routing"),
                MitmTab::Flows => tr(lang, "mitm.tab.flows"),
                MitmTab::Rules => tr(lang, "mitm.tab.rules"),
            };
            SegmentItem::new(tab_key(tab), label)
        })
        .collect();
    let tab_entity = cx.entity();
    let tabs = div()
        .id("mitm-tab-group")
        .debug_selector(|| "mitm-tab-group".into())
        .relative()
        .flex_shrink_0()
        .w(px(240.))
        .child(
            Segmented::new("mitm-tab-segmented", tab_items, tab_key(current_tab))
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let tab = match value.as_ref() {
                        "flows" => MitmTab::Flows,
                        "rules" => MitmTab::Rules,
                        _ => MitmTab::Routing,
                    };
                    tab_entity.update(cx, |this, cx| {
                        let mut switched_to_routing = false;
                        let mut should_load_rules = false;
                        this.mitm_page.update(cx, |page, cx| {
                            if page.active_tab != tab {
                                page.active_tab = tab;
                                switched_to_routing = tab == MitmTab::Routing;
                                should_load_rules = tab == MitmTab::Rules
                                    && (!page.rules_loaded || !page.is_rules_dirty(cx))
                                    && !page.has_pending_rules_request();
                                cx.notify();
                            }
                        });
                        if should_load_rules {
                            this.load_mitm_rules(cx);
                        }
                        if switched_to_routing
                            && this.state.rules.is_empty()
                            && this.state.core_status == CoreStatus::Running
                        {
                            this.dispatch(UiAction::RefreshRules, cx);
                        }
                    });
                }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_row()
                .children(TABS.map(|tab| {
                    let id = match tab {
                        MitmTab::Routing => "mitm-tab-routing",
                        MitmTab::Flows => "mitm-tab-flows",
                        MitmTab::Rules => "mitm-tab-rules",
                    };
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || id.into())
                })),
        );

    let power_entity = cx.entity();
    let power_btn = if running {
        div()
            .debug_selector(|| "mitm-stop-btn".into())
            .flex_shrink_0()
            .child(
                CellButton::new("mitm-stop-btn")
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Small)
                    .disabled(busy)
                    .leading(if busy {
                        CellIcon::Spinner
                    } else {
                        CellIcon::ToolKill
                    })
                    .label(tr(lang, "mitm.action.stop_short"))
                    .on_click(move |_, _, cx| {
                        power_entity.update(cx, |this, cx| {
                            this.dispatch(UiAction::StopTap, cx);
                        });
                    }),
            )
            .into_any_element()
    } else {
        div()
            .debug_selector(|| "mitm-start-btn".into())
            .flex_shrink_0()
            .child(
                CellButton::new("mitm-start-btn")
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Small)
                    .disabled(busy || !tap_status.binary_available)
                    .leading(if busy {
                        CellIcon::Spinner
                    } else {
                        CellIcon::Play
                    })
                    .label(tr(lang, "mitm.action.start"))
                    .on_click(move |_, window, cx| {
                        power_entity.update(cx, |this, cx| {
                            this.start_mitm_capture(window, cx);
                        });
                    }),
            )
            .into_any_element()
    };

    let title_suffix = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_n(space::_10)
        .child(tabs)
        .child(status_badge);

    let settings_entity = cx.entity();
    let mut header = PageHeader::new(tr(lang, "mitm.title"))
        .title_suffix(title_suffix)
        .child(
            div()
                .debug_selector(|| "mitm-open-settings".into())
                .flex_shrink_0()
                .child(
                    CellButton::new("mitm-open-settings")
                        .variant(ButtonVariant::Icon)
                        .icon(CellIcon::Sliders)
                        .on_click(move |_, _, cx| {
                            settings_entity.update(cx, |this, cx| {
                                this.open_mitm_settings(cx);
                            });
                        }),
                ),
        );
    if running {
        let pause_entity = cx.entity();
        header = header.child(
            div()
                .debug_selector(|| "mitm-pause-toggle".into())
                .flex_shrink_0()
                .child(
                    CellButton::new("mitm-pause-toggle")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .leading(if paused {
                            CellIcon::Play
                        } else {
                            CellIcon::Pause
                        })
                        .label(tr(
                            lang,
                            if paused {
                                "mitm.action.resume"
                            } else {
                                "mitm.action.pause"
                            },
                        ))
                        .on_click(move |_, _, cx| {
                            pause_entity.update(cx, |this, cx| {
                                this.mitm_page.update(cx, |page, cx| {
                                    page.toggle_pause(!paused, cx);
                                });
                            });
                        }),
                ),
        );
    }
    header = header.child(power_btn);

    full_bleed_topbar("mitm-topbar", hairline)
        .child(header)
        .into_any_element()
}

pub(crate) fn format_lease_duration(secs: u64) -> String {
    if secs >= 3600 {
        let hours = secs / 3600;
        let minutes = (secs % 3600) / 60;
        if minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {minutes}m")
        }
    } else if secs >= 60 {
        let minutes = secs / 60;
        let seconds = secs % 60;
        if seconds == 0 {
            format!("{minutes}m")
        } else {
            format!("{minutes}m {seconds:02}s")
        }
    } else {
        format!("{secs}s")
    }
}

pub(crate) fn short_instance_id(instance_id: &str) -> &str {
    let end = instance_id
        .char_indices()
        .nth(8)
        .map_or(instance_id.len(), |(idx, _)| idx);
    &instance_id[..end]
}

fn format_target_list(entries: &[String]) -> String {
    const MAX_SHOWN: usize = 3;
    let shown: Vec<&str> = entries.iter().take(MAX_SHOWN).map(String::as_str).collect();
    if entries.len() > MAX_SHOWN {
        format!("{} +{}", shown.join(", "), entries.len() - MAX_SHOWN)
    } else {
        shown.join(", ")
    }
}

pub(crate) fn format_diagnosis_scope_summary(
    lang: Lang,
    config: &TapCaptureConfig,
    temporary: bool,
) -> String {
    match config.scope_mode {
        TapScopeMode::AllHttp => tr(lang, "mitm.diagnosis.scope_all").to_owned(),
        TapScopeMode::Targeted => {
            let has_domains = !config.domains.is_empty();
            let has_processes = !config.processes.is_empty();
            match (has_domains, has_processes) {
                (true, true) => {
                    let domains = format_target_list(&config.domains);
                    let processes = format_target_list(&config.processes);
                    if temporary {
                        i18n::fmt(
                            lang,
                            "mitm.diagnosis.scope_intersection",
                            &[("domains", &domains), ("processes", &processes)],
                        )
                    } else {
                        format!("{domains} · {processes}")
                    }
                }
                (true, false) => format_target_list(&config.domains),
                (false, true) => format_target_list(&config.processes),
                (false, false) => tr(lang, "mitm.idle.scope_empty").to_owned(),
            }
        }
    }
}

fn render_diagnosis_banner(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> Option<AnyElement> {
    let tap_status = &view.state.tap_status;
    if !tap_status.running {
        return None;
    }
    let diagnosis = tap_status.diagnosis.as_ref()?;
    let instance_id = tap_status.instance_id.clone()?;
    let takeover_id = instance_id.clone();
    let lang = view.lang();
    let dark = is_dark(cx);
    let busy = view.state.tap_busy;

    let owner = if diagnosis.owner.trim().is_empty() {
        tr(lang, "common.unknown")
    } else {
        diagnosis.owner.as_str()
    };
    let accent_tone = if diagnosis.taken_over {
        c::INFO
    } else {
        c::WARNING
    };
    let badge_variant = if diagnosis.taken_over {
        BadgeVariant::Info
    } else {
        BadgeVariant::Warning
    };
    let badge_label = tr(
        lang,
        if diagnosis.taken_over {
            "mitm.diagnosis.taken_over_badge"
        } else {
            "mitm.diagnosis.badge"
        },
    );
    let meta_text = if diagnosis.taken_over {
        i18n::fmt(lang, "mitm.diagnosis.taken_over_meta", &[("owner", owner)])
    } else {
        let remaining = format_lease_duration(diagnosis.remaining_secs);
        let max_remaining = format_lease_duration(diagnosis.max_remaining_secs);
        i18n::fmt(
            lang,
            "mitm.diagnosis.active_meta",
            &[
                ("owner", owner),
                ("remaining", &remaining),
                ("max", &max_remaining),
            ],
        )
    };
    let scope_summary = format_diagnosis_scope_summary(
        lang,
        tap_status.active_config(),
        tap_status.diagnosis.is_some(),
    );
    let instance_tag = tap_status
        .instance_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(|id| format!("[{}]", short_instance_id(id)));
    let take_over_entity = cx.entity();
    let stop_entity = cx.entity();

    Some(
        h_flex()
            .id("mitm-diagnosis-banner")
            .debug_selector(|| "mitm-diagnosis-banner".into())
            .w_full()
            .flex_shrink_0()
            .px(px(metrics::PAGE_INSET))
            .py_n(space::_8)
            .gap_n(space::_12)
            .items_center()
            .justify_between()
            .bg(ink_alpha(accent_tone, if dark { 0.14 } else { 0.08 }, cx))
            .border_b_1()
            .border_color(hairline)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .flex_wrap()
                    .gap_n(space::_8)
                    .child(
                        div()
                            .debug_selector(|| "mitm-diagnosis-badge".into())
                            .flex_shrink_0()
                            .child(Badge::new(badge_label).variant(badge_variant)),
                    )
                    .when_some(instance_tag, |row, tag| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .child(Badge::new(tag).variant(BadgeVariant::Secondary)),
                        )
                    })
                    .child(cell_bridge::fade_text(
                        meta_text,
                        style::LABEL,
                        false,
                        ink(c::FOREGROUND, cx),
                        cx,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .px_n(space::_6)
                            .py_n(space::_2)
                            .rounded(px(radius::SM))
                            .bg_muted(cx)
                            .child(cell_bridge::fade_text(
                                scope_summary,
                                style::CAPTION,
                                true,
                                ink(c::MUTED_FOREGROUND, cx),
                                cx,
                            )),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_n(space::_6)
                    .when(!diagnosis.taken_over, |actions| {
                        actions.child(
                            div()
                                .debug_selector(|| "mitm-diagnosis-take-over".into())
                                .child(
                                    CellButton::new("mitm-diagnosis-take-over")
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .disabled(busy)
                                        .label(tr(lang, "mitm.diagnosis.take_over"))
                                        .on_click(move |_, _, cx| {
                                            let id = takeover_id.clone();
                                            take_over_entity.update(cx, |this, cx| {
                                                this.dispatch(UiAction::TakeOverTap(id), cx);
                                            });
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "mitm-diagnosis-stop".into())
                            .child(
                                CellButton::new("mitm-diagnosis-stop")
                                    .variant(ButtonVariant::Danger)
                                    .size(ControlSize::Small)
                                    .disabled(busy)
                                    .leading(CellIcon::ToolKill)
                                    .label(tr(lang, "mitm.action.stop_short"))
                                    .on_click(move |_, _, cx| {
                                        let id = instance_id.clone();
                                        stop_entity.update(cx, |this, cx| {
                                            this.dispatch(UiAction::StopTapInstance(id), cx);
                                        });
                                    }),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn render_stopped_flows(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let tap_status = &view.state.tap_status;
    let busy = view.state.tap_busy;
    let config = tap_status.active_config();

    let scope_summary = match config.scope_mode {
        TapScopeMode::Targeted => {
            let domain_count = config.domains.len();
            let proc_count = config.processes.len();
            if domain_count == 0 && proc_count == 0 {
                tr(lang, "mitm.idle.scope_empty").to_owned()
            } else {
                i18n::fmt(
                    lang,
                    "mitm.idle.scope_targeted_summary",
                    &[
                        ("domains", &domain_count.to_string()),
                        ("processes", &proc_count.to_string()),
                    ],
                )
            }
        }
        TapScopeMode::AllHttp => tr(lang, "mitm.scope.mode_all").to_owned(),
    };

    let (ca_label, ca_variant) =
        ca_trust_badge(lang, tap_status.ca_trusted, tap_status.ca_cert_path.as_deref());

    let mut target_chips: Vec<String> = config.domains.iter().take(4).cloned().collect();
    if target_chips.len() < 4 {
        target_chips.extend(
            config
                .processes
                .iter()
                .take(4 - target_chips.len())
                .cloned(),
        );
    }

    let idle_scroll = view.mitm_page.read(cx).idle_scroll.clone();
    let idle_bg = cx.theme().background;
    let idle_start_entity = cx.entity();
    let idle_settings_entity = cx.entity();

    let mut summary_rows: Vec<AnyElement> = Vec::with_capacity(3);
    summary_rows.push(
        h_flex()
            .w_full()
            .px_n(space::_20)
            .py_n(space::_12)
            .items_center()
            .justify_between()
            .gap_n(space::_12)
            .child(
                div()
                    .flex_shrink_0()
                    .type_style(style::LABEL)
                    .muted_fg(cx)
                    .child(tr(lang, "mitm.scope.mode_label")),
            )
            .child(cell_bridge::fade_text(
                scope_summary,
                style::LABEL,
                false,
                ink(c::FOREGROUND, cx),
                cx,
            ))
            .into_any_element(),
    );
    if !target_chips.is_empty() {
        summary_rows.push(
            h_flex()
                .w_full()
                .px_n(space::_20)
                .py_n(space::_12)
                .items_center()
                .justify_between()
                .gap_n(space::_12)
                .child(
                    div()
                        .flex_shrink_0()
                        .type_style(style::LABEL)
                        .muted_fg(cx)
                        .child(tr(lang, "mitm.idle.targets_label")),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_wrap()
                        .justify_end()
                        .gap_n(space::_4)
                        .children(target_chips.into_iter().map(|chip| {
                            div()
                                .max_w(px(220.))
                                .px_n(space::_6)
                                .py_n(space::_2)
                                .squircle_look(
                                    radius::SM,
                                    cell_ui::Look::new().fill(ink(c::MUTED, cx)).clip(),
                                )
                                .child(cell_bridge::fade_text(
                                    chip,
                                    style::CAPTION,
                                    true,
                                    ink(c::FOREGROUND, cx),
                                    cx,
                                ))
                        })),
                )
                .into_any_element(),
        );
    }
    summary_rows.push(
        h_flex()
            .w_full()
            .px_n(space::_20)
            .py_n(space::_12)
            .items_center()
            .justify_between()
            .gap_n(space::_12)
            .child(
                div()
                    .flex_shrink_0()
                    .type_style(style::LABEL)
                    .muted_fg(cx)
                    .child(tr(lang, "mitm.cert.title")),
            )
            .child(Badge::new(ca_label).variant(ca_variant))
            .into_any_element(),
    );

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .size_full()
        .overflow_hidden()
        .child(ScrollRims::vertical(
            div()
                .id("mitm-idle-scroll")
                .debug_selector(|| "mitm-idle-scroll".into())
                .size_full()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&idle_scroll)
                .child(
                    v_flex()
                        .debug_selector(|| "mitm-idle-center".into())
                        .w_full()
                        .min_h_full()
                        .items_center()
                        .justify_center()
                        .px(px(metrics::PAGE_INSET))
                        .pt_n(space::_24)
                        .pb_n(IDLE_CONTENT_BOTTOM_PAD)
                        .child(
                            v_flex()
                                .debug_selector(|| "mitm-idle-content".into())
                                .w_full()
                                .items_center()
                                .gap_n(space::_16)
                                .child(
                                    div()
                                        .sq(52.)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hairline_card(radius::CARD, c::CARD, cx)
                                        .child(CellIcon::Inspect.el(I::_2XL, ink(c::FOREGROUND, cx))),
                                )
                                .child(
                                    v_flex()
                                        .items_center()
                                        .gap_n(space::_6)
                                        .child(
                                            div()
                                                .type_style(style::HEAD)
                                                .fg(cx)
                                                .child(tr(lang, "mitm.idle.title")),
                                        )
                                        .child(
                                            div()
                                                .max_w(px(480.))
                                                .type_style(style::CHAT)
                                                .text_center()
                                                .muted_fg(cx)
                                                .child(tr(lang, "mitm.idle.desc")),
                                        ),
                                )
                                .when(!tap_status.binary_available, |col| {
                                    col.child(
                                        div().w_full().max_w(px(480.)).child(
                                            Alert::warning(
                                                "mitm-binary-missing",
                                                tr(lang, "mitm.idle.binary_missing_desc"),
                                            )
                                            .title(tr(lang, "mitm.idle.binary_missing_title")),
                                        ),
                                    )
                                })
                                .child(
                                    div().w_full().max_w(px(480.)).child(
                                        cell_bridge::cell_list_group(None, None, summary_rows, cx),
                                    ),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_n(space::_10)
                                        .child(
                                            div()
                                                .debug_selector(|| "mitm-idle-start".into())
                                                .child(
                                                    CellButton::new("mitm-idle-start")
                                                        .variant(ButtonVariant::Primary)
                                                        .size(ControlSize::Medium)
                                                        .disabled(busy || !tap_status.binary_available)
                                                        .leading(if busy {
                                                            CellIcon::Spinner
                                                        } else {
                                                            CellIcon::Play
                                                        })
                                                        .label(tr(lang, "mitm.action.start"))
                                                        .on_click(move |_, window, cx| {
                                                            idle_start_entity.update(cx, |this, cx| {
                                                                this.start_mitm_capture(window, cx);
                                                            });
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .debug_selector(|| "mitm-idle-settings".into())
                                                .child(
                                                    CellButton::new("mitm-idle-settings")
                                                        .variant(ButtonVariant::Secondary)
                                                        .size(ControlSize::Medium)
                                                        .leading(CellIcon::Sliders)
                                                        .label(tr(lang, "mitm.action.settings"))
                                                        .on_click(move |_, _, cx| {
                                                            idle_settings_entity.update(cx, |this, cx| {
                                                                this.open_mitm_settings(cx);
                                                            });
                                                        }),
                                                ),
                                        ),
                                ),
                        ),
                ),
            idle_scroll.clone(),
            idle_bg,
        ))
        .child(Scrollbar::vertical(&idle_scroll))
        .into_any_element()
}

/// Outer-viewport progressive blur rim wrapper tracking live `ScrollHandle` offsets post-prepaint
/// in the same frame (zero per-row blur passes, zero idle frame burn).
pub(super) struct ScrollRims {
    child: AnyElement,
    handle: ScrollHandle,
    tone: Hsla,
    page_frost: bool,
}

impl ScrollRims {
    pub(super) fn vertical(child: impl IntoElement, handle: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            handle,
            tone,
            page_frost: false,
        }
    }

    pub(super) fn page_frost(child: impl IntoElement, handle: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            handle,
            tone,
            page_frost: true,
        }
    }
}

impl IntoElement for ScrollRims {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ScrollRims {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.child.prepaint(window, cx);
        let scrolled = (-f32::from(self.handle.offset().y)).max(0.);
        let max = f32::from(self.handle.max_offset().y).max(0.);
        let rest = (max - scrolled).max(0.);
        if scrolled <= 0.5 && rest <= 0.5 {
            return None;
        }
        let edge = if self.page_frost {
            div()
                .absolute()
                .inset_0()
                .when(scrolled > 0.5, |d| {
                    d.child(cell_bridge::top_frost(self.tone, scrolled, cx))
                })
                .when(rest > 0.5, |d| {
                    d.child(cell_bridge::list_rims(self.tone, 0., rest, cx))
                })
        } else {
            cell_bridge::list_rims(self.tone, scrolled, rest, cx)
        };
        let mut overlay = div().size_full().child(edge).into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        Some(overlay)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if let Some(overlay) = overlay {
            overlay.paint(window, cx);
        }
    }
}

pub(super) fn section_bar(cx: &App) -> Div {
    h_flex()
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .py_n(space::_6)
        .bg_muted(cx)
        .border_b_1()
        .border_color(ink(c::HAIRLINE, cx))
        .items_center()
        .justify_between()
        .gap_n(space::_8)
        .type_style(style::LABEL)
        .fg(cx)
}

pub(super) fn method_badge_variant(method: &str) -> BadgeVariant {
    match method.to_ascii_uppercase().as_str() {
        "GET" | "HEAD" => BadgeVariant::Info,
        "POST" => BadgeVariant::Tinted,
        "PUT" | "PATCH" => BadgeVariant::Warning,
        "DELETE" => BadgeVariant::Danger,
        _ => BadgeVariant::Secondary,
    }
}

pub(super) fn status_color(status: i32, cx: &App) -> Hsla {
    match status {
        101 => ink(c::INFO, cx),
        200..=299 => ink(c::SUCCESS, cx),
        300..=399 => ink(c::INFO, cx),
        400..=599 | 0 => ink(c::DESTRUCTIVE, cx),
        _ => ink(c::MUTED_FOREGROUND, cx),
    }
}

pub(crate) fn parse_line_list(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            result.push(trimmed.to_owned());
        }
    }
    result
}

pub(crate) fn format_line_list(entries: &[String]) -> String {
    entries.join("\n")
}

pub(super) fn ca_trust_badge_key(
    ca_trusted: Option<bool>,
    ca_cert_path: Option<&str>,
) -> &'static str {
    let ca_exists = ca_cert_path.is_some_and(|path| std::path::Path::new(path).is_file());
    match ca_trusted {
        Some(true) => "mitm.cert.trusted",
        Some(false) => "mitm.cert.untrusted",
        None if !ca_exists => "mitm.ca.auto_generate",
        None => "mitm.cert.unknown",
    }
}

pub(crate) fn ca_trust_badge(
    lang: Lang,
    ca_trusted: Option<bool>,
    ca_cert_path: Option<&str>,
) -> (&'static str, BadgeVariant) {
    let label = tr(lang, ca_trust_badge_key(ca_trusted, ca_cert_path));
    let variant = match ca_trusted {
        Some(true) => BadgeVariant::Success,
        Some(false) => BadgeVariant::Warning,
        None => BadgeVariant::Secondary,
    };
    (label, variant)
}

pub(crate) fn validate_storage_mb(raw: &str) -> Option<u32> {
    raw.trim()
        .parse::<u32>()
        .ok()
        .filter(|value| (MIN_STORAGE_MB..=MAX_STORAGE_MB).contains(value))
}

pub(crate) fn flow_matches_kind(flow: &TapFlowSummary, kind: FlowKindFilter) -> bool {
    match kind {
        FlowKindFilter::All => true,
        FlowKindFilter::Api => {
            let ct = flow.content_type.to_ascii_lowercase();
            let path = flow.path.to_ascii_lowercase();
            ct.contains("json")
                || ct.contains("xml")
                || ct.contains("graphql")
                || ct.contains("grpc")
                || ct.contains("x-www-form-urlencoded")
                || path.starts_with("/api")
                || path.starts_with("/v1/")
                || path.starts_with("/v2/")
        }
        FlowKindFilter::Sse => flow.is_sse || flow.sse_event_count > 0,
        FlowKindFilter::Ws => flow.is_websocket || flow.ws_frame_count > 0,
        FlowKindFilter::Error => flow.status >= 400 || flow.status == 0,
        FlowKindFilter::Matched => !flow.matched_rules.is_empty(),
    }
}

pub(crate) fn flow_matches_query(flow: &TapFlowSummary, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    flow.host.to_ascii_lowercase().contains(query_lower)
        || flow.path.to_ascii_lowercase().contains(query_lower)
        || flow.method.to_ascii_lowercase().contains(query_lower)
        || flow.content_type.to_ascii_lowercase().contains(query_lower)
        || flow.status.to_string().contains(query_lower)
        || flow.matched_rules.iter().any(|hit| {
            hit.group.to_ascii_lowercase().contains(query_lower)
                || hit.action.to_ascii_lowercase().contains(query_lower)
        })
}

#[cfg(test)]
pub(crate) fn filter_flows<'a>(
    flows: &'a [TapFlowSummary],
    kind: FlowKindFilter,
    query: &str,
) -> Vec<&'a TapFlowSummary> {
    let query_lower = query.trim().to_ascii_lowercase();
    flows
        .iter()
        .filter(|flow| flow_matches_kind(flow, kind) && flow_matches_query(flow, &query_lower))
        .collect()
}

#[cfg(test)]
pub(crate) fn format_body_for_display(raw: &str, content_type: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let looks_json = content_type.to_ascii_lowercase().contains("json")
        || trimmed.starts_with('{')
        || trimmed.starts_with('[');
    if looks_json
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Ok(pretty) = serde_json::to_string_pretty(&value)
    {
        return pretty;
    }
    raw.to_owned()
}

pub(crate) fn parse_header_lines(raw: &str) -> BTreeMap<String, Vec<String>> {
    let mut headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name, value)) = trimmed.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if !name.is_empty() {
            headers
                .entry(name.to_owned())
                .or_default()
                .push(value.to_owned());
        }
    }
    headers
}

pub(crate) fn format_headers_for_edit(headers: &BTreeMap<String, Vec<String>>) -> String {
    let mut lines = Vec::new();
    for (name, values) in headers {
        for value in values {
            lines.push(format!("{name}: {value}"));
        }
    }
    lines.join("\n")
}

pub(crate) fn format_duration_ms(ms: i64) -> String {
    if ms <= 0 {
        "<1 ms".into()
    } else if ms >= 1_000 {
        format!("{:.2} s", ms as f64 / 1_000.0)
    } else {
        format!("{ms} ms")
    }
}

fn resolve_status_error_toast(
    last_notified: &mut Option<String>,
    running: bool,
    status_last_error: Option<&str>,
    last_command_error: Option<&str>,
) -> Option<String> {
    match status_last_error {
        Some(err) if !err.trim().is_empty() => {
            if last_notified.as_deref() != Some(err) {
                *last_notified = Some(err.to_owned());
                // Command failures already toast via gui.rs::toast_for; only surface
                // async daemon status errors (e.g. unexpected verge-tapd exit) here.
                if last_command_error != Some(err) {
                    return Some(err.to_owned());
                }
            }
            None
        }
        // Only reset dedup when capture is actually running again; transient client-side
        // clears (e.g. after exporting CA) must not cause the same daemon startup error
        // to re-toast on the next GetStatus snapshot.
        _ if running => {
            *last_notified = None;
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod stream_redraw_tests {
    use std::time::Duration;

    use gpui_kit::AppContext as _;

    use super::{MitmPageState, STREAM_REDRAW_INTERVAL, TapStreamEvent, tap};

    #[gpui_kit::test]
    fn stream_redraw_flushes_the_tail_and_critical_transitions(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let cx = cx.add_empty_window();
        let page = cx.update(|window, app| app.new(|cx| MitmPageState::new(window, cx)));
        cx.update(|_, app| {
            page.update(app, |state, cx| {
                for commit_seq in 1..=10 {
                    state.apply_stream_event(
                        TapStreamEvent::Sse(tap::TapLiveUpdate {
                            commit_seq,
                            ..Default::default()
                        }),
                        cx,
                    );
                }
                assert_eq!(state.last_commit_seq, 10);
                assert!(state.stream_redraw_task.is_some());
            });
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(STREAM_REDRAW_INTERVAL + Duration::from_millis(1));
        cx.run_until_parked();
        cx.update(|_, app| {
            page.update(app, |state, cx| {
                assert!(state.stream_redraw_task.is_none());
                state.request_stream_redraw(cx);
                assert!(state.stream_redraw_task.is_some());
                state.apply_stream_event(TapStreamEvent::Breakpoints { pending_count: 0 }, cx);
                assert!(state.stream_redraw_task.is_none());
            });
        });
    }
}

#[cfg(test)]
mod status_error_tests {
    use super::resolve_status_error_toast;

    #[test]
    fn transient_clear_while_stopped_does_not_retoast_same_startup_error() {
        let mut dedup = None;
        // 1. Start Err(A): gui.rs toasts A; page records dedup key without double-toasting.
        assert_eq!(
            resolve_status_error_toast(&mut dedup, false, Some("port in use"), Some("port in use")),
            None
        );
        assert_eq!(dedup.as_deref(), Some("port in use"));

        // 2. Export CA while stopped: UiState transiently clears tap_status.last_error to None.
        assert_eq!(
            resolve_status_error_toast(&mut dedup, false, None, None),
            None
        );
        assert_eq!(dedup.as_deref(), Some("port in use"));

        // 3. Subsequent GetStatus snapshot still carries daemon's same error A -> must not re-toast.
        assert_eq!(
            resolve_status_error_toast(&mut dedup, false, Some("port in use"), None),
            None
        );

        // 4. A genuinely different error while stopped surfaces once.
        assert_eq!(
            resolve_status_error_toast(&mut dedup, false, Some("permission denied"), None),
            Some("permission denied".to_owned())
        );
        assert_eq!(
            resolve_status_error_toast(&mut dedup, false, Some("permission denied"), None),
            None
        );
    }

    #[test]
    fn async_unexpected_exit_toasts_once_and_rearms_after_running() {
        let mut dedup = None;
        // Running cleanly resets dedup.
        assert_eq!(
            resolve_status_error_toast(&mut dedup, true, None, None),
            None
        );
        // Unexpected verge-tapd exit arrives via GetStatus (no command error) -> toast once.
        assert_eq!(
            resolve_status_error_toast(
                &mut dedup,
                false,
                Some("verge-tapd exited unexpectedly"),
                None,
            ),
            Some("verge-tapd exited unexpectedly".to_owned())
        );
        // Repeated polls with same status do not re-toast.
        assert_eq!(
            resolve_status_error_toast(
                &mut dedup,
                false,
                Some("verge-tapd exited unexpectedly"),
                None,
            ),
            None
        );
        // Once capture starts running again, a future unexpected exit will toast once again.
        assert_eq!(
            resolve_status_error_toast(&mut dedup, true, None, None),
            None
        );
        assert_eq!(
            resolve_status_error_toast(
                &mut dedup,
                false,
                Some("verge-tapd exited unexpectedly"),
                None,
            ),
            Some("verge-tapd exited unexpectedly".to_owned())
        );
    }
}
