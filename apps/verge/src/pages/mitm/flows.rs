use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha, is_dark};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::typeface;
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Empty, EmptySize,
    Icon as CellIcon, Look, SegmentItem, Segmented, TwExt, TwSurfaceExt,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    notification::Notification,
    scroll::{ScrollableElement as _, Scrollbar},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{
    FlowKindFilter, InspectorTab, MitmPageState, flow_matches_kind, flow_matches_query,
    format_duration_ms, format_headers_for_edit, method_color, parse_header_lines, section_bar,
    semantic_pill, status_color,
};
use crate::appearance::{self, metrics};
use crate::i18n::{self, Lang, tr};
use crate::pages::selectable_text;
use crate::tap::{
    TapBreakpointEdit, TapComposeRequest, TapFlowDetail, TapFlowSummary, TapSseEvent,
};
use crate::view::MainView;

pub(crate) use crate::domain::{MitmFlowColumnVisibility as FlowColumnVisibility, MitmUiPrefs};

pub(super) const SPLIT_RATIO_DEFAULT: f32 = crate::domain::MITM_SPLIT_RATIO_DEFAULT;
#[cfg(test)]
pub(super) const SPLIT_RATIO_MIN: f32 = crate::domain::MITM_SPLIT_RATIO_MIN;
#[cfg(test)]
pub(super) const SPLIT_RATIO_MAX: f32 = crate::domain::MITM_SPLIT_RATIO_MAX;

pub(super) const BODY_PREVIEW_BYTES: usize = 8 * 1024;
pub(super) const BODY_PREVIEW_MAX_LINES: usize = 120;
pub(super) const BODY_PRETTY_PRINT_MAX_BYTES: usize = 64 * 1024;
pub(super) const BODY_PAGE_BYTES: usize = 32 * 1024;

const BODY_INLINE_STEP_BYTES: usize = 16 * 1024;
const BODY_INLINE_STEP_LINES: usize = 200;
const BODY_PAGE_NEWLINE_LOOKBACK: usize = 512;
const FLOW_ROW_HEIGHT: f32 = 48.0;
const FLOW_LIST_PAD_LEFT: f32 = 14.0;
const FLOW_LIST_PAD_RIGHT: f32 = 28.0;

const FLOW_KINDS: [FlowKindFilter; 6] = [
    FlowKindFilter::All,
    FlowKindFilter::Api,
    FlowKindFilter::Sse,
    FlowKindFilter::Ws,
    FlowKindFilter::Error,
    FlowKindFilter::Matched,
];

fn flow_kind_label_key(kind: FlowKindFilter) -> &'static str {
    match kind {
        FlowKindFilter::All => "mitm.kind.all",
        FlowKindFilter::Api => "mitm.kind.api",
        FlowKindFilter::Sse => "mitm.kind.sse",
        FlowKindFilter::Ws => "mitm.kind.ws",
        FlowKindFilter::Error => "mitm.kind.error",
        FlowKindFilter::Matched => "mitm.kind.matched",
    }
}

#[derive(Clone)]
struct FlowsSplitDrag;

impl Render for FlowsSplitDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FlowMethodFilter {
    #[default]
    All,
    Get,
    Post,
    Put,
    Delete,
    Patch,
    Ws,
}

impl FlowMethodFilter {
    pub(super) const ALL: [Self; 7] = [
        Self::All,
        Self::Get,
        Self::Post,
        Self::Put,
        Self::Delete,
        Self::Patch,
        Self::Ws,
    ];

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn next(self) -> Self {
        match self {
            Self::All => Self::Get,
            Self::Get => Self::Post,
            Self::Post => Self::Put,
            Self::Put => Self::Delete,
            Self::Delete => Self::Patch,
            Self::Patch => Self::Ws,
            Self::Ws => Self::All,
        }
    }

    pub(super) fn matches(self, flow: &TapFlowSummary) -> bool {
        match self {
            Self::All => true,
            Self::Get => flow.method.eq_ignore_ascii_case("GET"),
            Self::Post => flow.method.eq_ignore_ascii_case("POST"),
            Self::Put => flow.method.eq_ignore_ascii_case("PUT"),
            Self::Delete => flow.method.eq_ignore_ascii_case("DELETE"),
            Self::Patch => flow.method.eq_ignore_ascii_case("PATCH"),
            Self::Ws => {
                flow.is_websocket
                    || flow.ws_frame_count > 0
                    || flow.method.eq_ignore_ascii_case("WS")
            }
        }
    }

    fn short_label(self, lang: Lang) -> &'static str {
        match self {
            Self::All => tr(lang, "mitm.kind.all"),
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Patch => "PATCH",
            Self::Ws => "WS",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FlowStatusFilter {
    #[default]
    All,
    S2xx,
    S3xx,
    S4xx,
    S5xx,
    Pending,
}

impl FlowStatusFilter {
    pub(super) const ALL: [Self; 6] = [
        Self::All,
        Self::S2xx,
        Self::S3xx,
        Self::S4xx,
        Self::S5xx,
        Self::Pending,
    ];

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn next(self) -> Self {
        match self {
            Self::All => Self::S2xx,
            Self::S2xx => Self::S3xx,
            Self::S3xx => Self::S4xx,
            Self::S4xx => Self::S5xx,
            Self::S5xx => Self::Pending,
            Self::Pending => Self::All,
        }
    }

    pub(super) fn matches(self, flow: &TapFlowSummary) -> bool {
        match self {
            Self::All => true,
            Self::S2xx => (200..=299).contains(&flow.status),
            Self::S3xx => (300..=399).contains(&flow.status),
            Self::S4xx => (400..=499).contains(&flow.status),
            Self::S5xx => (500..=599).contains(&flow.status),
            Self::Pending => flow.status <= 0,
        }
    }

    fn short_label(self, lang: Lang) -> &'static str {
        match self {
            Self::All => tr(lang, "mitm.kind.all"),
            Self::S2xx => "2xx",
            Self::S3xx => "3xx",
            Self::S4xx => "4xx",
            Self::S5xx => "5xx",
            Self::Pending => tr(lang, "mitm.flows.status_pending"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FlowSortColumn {
    Status,
    Duration,
    Size,
    StartedAt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FlowColumn {
    Method,
    Status,
    Address,
    Protocol,
    ContentType,
    Rules,
    Duration,
    Size,
    StartedAt,
}

impl FlowColumn {
    /// All toggleable columns in popup menu order (default-visible first, then optional).
    pub(crate) const TOGGLEABLE: [Self; 8] = [
        Self::Method,
        Self::Status,
        Self::Duration,
        Self::Size,
        Self::Protocol,
        Self::ContentType,
        Self::StartedAt,
        Self::Rules,
    ];

    /// All columns in table display order (left-to-right).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const TABLE_ORDER: [Self; 9] = [
        Self::Method,
        Self::Status,
        Self::Address,
        Self::Protocol,
        Self::ContentType,
        Self::Rules,
        Self::Duration,
        Self::Size,
        Self::StartedAt,
    ];

    pub(crate) const fn is_core(self) -> bool {
        matches!(self, Self::Address)
    }

    pub(crate) const fn label_key(self) -> &'static str {
        match self {
            Self::Method => "mitm.col.method",
            Self::Status => "mitm.col.status",
            Self::Address => "mitm.col.request",
            Self::Protocol => "mitm.col.protocol",
            Self::ContentType => "mitm.col.content_type",
            Self::Rules => "mitm.col.rules",
            Self::Duration => "mitm.col.duration",
            Self::Size => "mitm.col.size",
            Self::StartedAt => "mitm.col.started_at",
        }
    }

    pub(crate) const fn fixed_width(self) -> Option<f32> {
        match self {
            Self::Method => Some(48.0),
            Self::Status => Some(44.0),
            Self::Address => None,
            Self::Protocol => Some(58.0),
            Self::ContentType => Some(58.0),
            Self::Rules => Some(84.0),
            Self::Duration => Some(64.0),
            Self::Size => Some(64.0),
            Self::StartedAt => Some(68.0),
        }
    }
}

impl FlowColumnVisibility {
    pub(crate) const fn is_visible(self, column: FlowColumn) -> bool {
        match column {
            FlowColumn::Method => self.method,
            FlowColumn::Status => self.status,
            FlowColumn::Address => true,
            FlowColumn::Protocol => self.protocol,
            FlowColumn::ContentType => self.content_type,
            FlowColumn::Rules => self.rules,
            FlowColumn::Duration => self.duration,
            FlowColumn::Size => self.size,
            FlowColumn::StartedAt => self.started_at,
        }
    }

    pub(crate) fn set_visible(&mut self, column: FlowColumn, visible: bool) {
        match column {
            FlowColumn::Method => self.method = visible,
            FlowColumn::Status => self.status = visible,
            FlowColumn::Address => {}
            FlowColumn::Protocol => self.protocol = visible,
            FlowColumn::ContentType => self.content_type = visible,
            FlowColumn::Rules => self.rules = visible,
            FlowColumn::Duration => self.duration = visible,
            FlowColumn::Size => self.size = visible,
            FlowColumn::StartedAt => self.started_at = visible,
        }
    }

    pub(crate) fn toggle(&mut self, column: FlowColumn) {
        if column.is_core() {
            return;
        }
        let next = !self.is_visible(column);
        self.set_visible(column, next);
    }

    pub(crate) fn reset_default(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_default(self) -> bool {
        self == Self::default()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn visible_count(self) -> usize {
        FlowColumn::TABLE_ORDER
            .into_iter()
            .filter(|&col| self.is_visible(col))
            .count()
    }
}

fn col_width(column: FlowColumn) -> Pixels {
    px(column.fixed_width().unwrap_or(0.0))
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

pub(crate) fn format_protocol_short(protocol: &str, is_ws: bool, is_sse: bool) -> &'static str {
    if is_ws {
        return "WS";
    }
    if is_sse {
        return "SSE";
    }
    let trimmed = protocol.trim();
    if trimmed.is_empty() {
        return "—";
    }
    if trimmed.eq_ignore_ascii_case("HTTP/2.0")
        || trimmed.eq_ignore_ascii_case("HTTP/2")
        || trimmed.eq_ignore_ascii_case("h2")
        || trimmed.eq_ignore_ascii_case("h2c")
    {
        return "HTTP/2";
    }
    if trimmed.eq_ignore_ascii_case("HTTP/3.0")
        || trimmed.eq_ignore_ascii_case("HTTP/3")
        || trimmed.eq_ignore_ascii_case("h3")
    {
        return "HTTP/3";
    }
    if trimmed.eq_ignore_ascii_case("HTTP/1.1") {
        return "HTTP/1.1";
    }
    if trimmed.eq_ignore_ascii_case("HTTP/1.0") {
        return "HTTP/1.0";
    }
    if trimmed.eq_ignore_ascii_case("WS")
        || trimmed.eq_ignore_ascii_case("WSS")
        || trimmed.eq_ignore_ascii_case("websocket")
    {
        return "WS";
    }
    if trimmed.eq_ignore_ascii_case("SSE") {
        return "SSE";
    }
    if trimmed.eq_ignore_ascii_case("gRPC") {
        return "gRPC";
    }
    "—"
}

pub(crate) fn format_content_type_short(content_type: &str) -> &'static str {
    let mime = content_type.split(';').next().unwrap_or("").trim();
    if mime.is_empty() {
        return "—";
    }
    let Some((kind, sub)) = mime.split_once('/') else {
        return if mime.eq_ignore_ascii_case("json") {
            "json"
        } else if mime.eq_ignore_ascii_case("html") {
            "html"
        } else if mime.eq_ignore_ascii_case("text") {
            "text"
        } else {
            "—"
        };
    };
    let kind = kind.trim();
    let sub = sub.trim();
    if kind.is_empty() || sub.is_empty() {
        return "—";
    }

    if kind.eq_ignore_ascii_case("text") {
        if sub.eq_ignore_ascii_case("event-stream") {
            return "sse";
        }
        if sub.eq_ignore_ascii_case("html") {
            return "html";
        }
        if sub.eq_ignore_ascii_case("css") {
            return "css";
        }
        if sub.eq_ignore_ascii_case("javascript") || sub.eq_ignore_ascii_case("ecmascript") {
            return "js";
        }
        if sub.eq_ignore_ascii_case("xml") {
            return "xml";
        }
        if sub.eq_ignore_ascii_case("csv") {
            return "csv";
        }
        return "text";
    }

    if kind.eq_ignore_ascii_case("application") {
        if sub.eq_ignore_ascii_case("json")
            || sub.eq_ignore_ascii_case("ndjson")
            || sub.eq_ignore_ascii_case("x-ndjson")
            || contains_ascii_ci(sub, "+json")
            || contains_ascii_ci(sub, "json")
        {
            return "json";
        }
        if sub.eq_ignore_ascii_case("javascript")
            || sub.eq_ignore_ascii_case("x-javascript")
            || sub.eq_ignore_ascii_case("ecmascript")
        {
            return "js";
        }
        if sub.eq_ignore_ascii_case("xml") || contains_ascii_ci(sub, "+xml") {
            return "xml";
        }
        if sub.eq_ignore_ascii_case("x-www-form-urlencoded") {
            return "form";
        }
        if sub.eq_ignore_ascii_case("grpc") || contains_ascii_ci(sub, "grpc") {
            return "grpc";
        }
        if contains_ascii_ci(sub, "protobuf") {
            return "proto";
        }
        if sub.eq_ignore_ascii_case("wasm") {
            return "wasm";
        }
        if sub.eq_ignore_ascii_case("pdf") {
            return "pdf";
        }
        if sub.eq_ignore_ascii_case("octet-stream") {
            return "bin";
        }
        if contains_ascii_ci(sub, "zip") || contains_ascii_ci(sub, "gzip") {
            return "zip";
        }
        return "bin";
    }

    if kind.eq_ignore_ascii_case("image") {
        return "img";
    }
    if kind.eq_ignore_ascii_case("font") {
        return "font";
    }
    if kind.eq_ignore_ascii_case("audio") {
        return "audio";
    }
    if kind.eq_ignore_ascii_case("video") {
        return "video";
    }
    if kind.eq_ignore_ascii_case("multipart") {
        return "form";
    }

    "—"
}

pub(crate) fn format_started_at(created_at: &str) -> String {
    let trimmed = created_at.trim();
    if trimmed.is_empty() {
        return "—".to_owned();
    }
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return parsed
            .with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string();
    }
    format_started_at_fallback(trimmed).to_owned()
}

fn format_started_at_fallback(trimmed: &str) -> &str {
    if trimmed.len() < 8 {
        return "—";
    }
    let bytes = trimmed.as_bytes();
    let mut start = bytes
        .iter()
        .position(|&b| b == b'T' || b == b't' || b == b' ')
        .map_or(0, |idx| idx + 1);
    while start < bytes.len() && bytes[start] == b' ' {
        start += 1;
    }
    if start + 8 > bytes.len() {
        return "—";
    }
    let candidate = &bytes[start..start + 8];
    let is_hhmmss = candidate[0].is_ascii_digit()
        && candidate[1].is_ascii_digit()
        && candidate[2] == b':'
        && candidate[3].is_ascii_digit()
        && candidate[4].is_ascii_digit()
        && candidate[5] == b':'
        && candidate[6].is_ascii_digit()
        && candidate[7].is_ascii_digit();
    if !is_hhmmss {
        return "—";
    }
    if bytes.get(start + 8).is_some_and(u8::is_ascii_digit) {
        return "—";
    }
    let hh = (candidate[0] - b'0') * 10 + (candidate[1] - b'0');
    let mm = (candidate[3] - b'0') * 10 + (candidate[4] - b'0');
    let ss = (candidate[6] - b'0') * 10 + (candidate[7] - b'0');
    if hh > 23 || mm > 59 || ss > 60 {
        return "—";
    }
    &trimmed[start..start + 8]
}

pub(crate) fn format_created_at_local(created_at: &str) -> String {
    let trimmed = created_at.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return parsed
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
    }
    trimmed.to_owned()
}

pub(crate) fn format_rules_badge(first_group: Option<&str>, count: usize) -> Option<String> {
    if count == 0 {
        return None;
    }
    let group = first_group.map(str::trim).filter(|g| !g.is_empty());
    match (group, count) {
        (Some(name), 1) => Some(name.to_owned()),
        (Some(name), n) => Some(format!("{name} +{}", n - 1)),
        (None, n) => Some(n.to_string()),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FlowSortDirection {
    Desc,
    Asc,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FlowSort {
    #[default]
    Default,
    By {
        column: FlowSortColumn,
        direction: FlowSortDirection,
    },
}

impl FlowSort {
    pub(super) fn toggle(self, column: FlowSortColumn) -> Self {
        match self {
            Self::By {
                column: current,
                direction: FlowSortDirection::Desc,
            } if current == column => Self::By {
                column,
                direction: FlowSortDirection::Asc,
            },
            Self::By {
                column: current,
                direction: FlowSortDirection::Asc,
            } if current == column => Self::Default,
            _ => Self::By {
                column,
                direction: FlowSortDirection::Desc,
            },
        }
    }

    fn indicator_for(self, column: FlowSortColumn) -> Option<&'static str> {
        match self {
            Self::By {
                column: current,
                direction: FlowSortDirection::Desc,
            } if current == column => Some("↓"),
            Self::By {
                column: current,
                direction: FlowSortDirection::Asc,
            } if current == column => Some("↑"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct FlowsRevision {
    pub(super) last_commit_seq: i64,
    pub(super) flow_count: usize,
    pub(super) first_id: Option<i64>,
    pub(super) last_id: Option<i64>,
    pub(super) session_gen: u64,
}

impl FlowsRevision {
    fn from_state(state: &MitmPageState) -> Self {
        Self {
            last_commit_seq: state.last_commit_seq,
            flow_count: state.flows.len(),
            first_id: state.flows.first().map(|flow| flow.id),
            last_id: state.flows.last().map(|flow| flow.id),
            session_gen: state.session_gen(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct FlowListCacheKey {
    revision: FlowsRevision,
    kind: FlowKindFilter,
    method: FlowMethodFilter,
    status: FlowStatusFilter,
    sort: FlowSort,
    query: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct BodyPreviewResult {
    pub(super) formatted: String,
    pub(super) preview: String,
    pub(super) preview_bytes: usize,
    pub(super) total_bytes: usize,
    pub(super) truncated: bool,
    #[allow(dead_code)]
    pub(super) truncated_by_lines: bool,
    #[allow(dead_code)]
    pub(super) pretty_printed: bool,
    pub(super) pretty_print_skipped: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct BodyFingerprint {
    flow_id: i64,
    raw_len: usize,
    next_offset: i64,
    head: [u8; 16],
    head_len: usize,
    tail: [u8; 16],
    tail_len: usize,
    content_type: String,
    inline_extra_steps: usize,
}

impl BodyFingerprint {
    fn capture(
        flow_id: i64,
        raw: &str,
        next_offset: i64,
        content_type: &str,
        inline_extra_steps: usize,
    ) -> Self {
        let bytes = raw.as_bytes();
        let head_len = bytes.len().min(16);
        let mut head = [0u8; 16];
        head[..head_len].copy_from_slice(&bytes[..head_len]);
        let tail_len = bytes.len().min(16);
        let mut tail = [0u8; 16];
        tail[..tail_len].copy_from_slice(&bytes[bytes.len() - tail_len..]);
        Self {
            flow_id,
            raw_len: bytes.len(),
            next_offset,
            head,
            head_len,
            tail,
            tail_len,
            content_type: content_type.to_owned(),
            inline_extra_steps,
        }
    }

    fn matches(
        &self,
        flow_id: i64,
        raw: &str,
        next_offset: i64,
        content_type: &str,
        inline_extra_steps: usize,
    ) -> bool {
        let bytes = raw.as_bytes();
        if self.flow_id != flow_id
            || self.raw_len != bytes.len()
            || self.next_offset != next_offset
            || self.inline_extra_steps != inline_extra_steps
            || self.content_type != content_type
        {
            return false;
        }
        let head_len = bytes.len().min(16);
        if self.head_len != head_len || self.head[..head_len] != bytes[..head_len] {
            return false;
        }
        let tail_len = bytes.len().min(16);
        self.tail_len == tail_len && self.tail[..tail_len] == bytes[bytes.len() - tail_len..]
    }
}

#[derive(Clone, Debug, Default)]
struct CachedBody {
    fingerprint: BodyFingerprint,
    valid: bool,
    formatted: SharedString,
    preview: SharedString,
    preview_bytes: usize,
    total_formatted_bytes: usize,
    preview_truncated: bool,
    pretty_print_skipped: bool,
    page_ranges: Vec<Range<usize>>,
    current_page: usize,
    current_page_text: SharedString,
    current_page_bytes: usize,
    inline_extra_steps: usize,
}

impl CachedBody {
    fn sync(&mut self, flow_id: i64, raw: &str, next_offset: i64, content_type: &str) {
        if self.valid && self.fingerprint.flow_id != flow_id {
            self.inline_extra_steps = 0;
            self.current_page = 0;
        }
        if self.valid
            && self.fingerprint.matches(
                flow_id,
                raw,
                next_offset,
                content_type,
                self.inline_extra_steps,
            )
        {
            return;
        }

        let max_bytes =
            BODY_PREVIEW_BYTES.saturating_add(self.inline_extra_steps * BODY_INLINE_STEP_BYTES);
        let max_lines =
            BODY_PREVIEW_MAX_LINES.saturating_add(self.inline_extra_steps * BODY_INLINE_STEP_LINES);
        let built = build_body_preview_with_limits(raw, content_type, max_bytes, max_lines);
        let page_ranges = compute_body_page_ranges(&built.formatted, BODY_PAGE_BYTES);
        if page_ranges.is_empty() {
            self.current_page = 0;
            self.current_page_text = SharedString::default();
            self.current_page_bytes = 0;
        } else {
            self.current_page = self.current_page.min(page_ranges.len() - 1);
            let range = page_ranges[self.current_page].clone();
            self.current_page_bytes = range.len();
            self.current_page_text = SharedString::from(built.formatted[range].to_owned());
        }

        self.formatted = SharedString::from(built.formatted);
        self.preview = SharedString::from(built.preview);
        self.preview_bytes = built.preview_bytes;
        self.total_formatted_bytes = built.total_bytes;
        self.preview_truncated = built.truncated;
        self.pretty_print_skipped = built.pretty_print_skipped;
        self.page_ranges = page_ranges;
        self.fingerprint = BodyFingerprint::capture(
            flow_id,
            raw,
            next_offset,
            content_type,
            self.inline_extra_steps,
        );
        self.valid = true;
    }

    fn expand_inline_preview(&mut self) {
        if !self.valid || !self.preview_truncated {
            return;
        }
        self.inline_extra_steps = self.inline_extra_steps.saturating_add(1);
        let max_bytes =
            BODY_PREVIEW_BYTES.saturating_add(self.inline_extra_steps * BODY_INLINE_STEP_BYTES);
        let max_lines =
            BODY_PREVIEW_MAX_LINES.saturating_add(self.inline_extra_steps * BODY_INLINE_STEP_LINES);
        let (preview, preview_bytes, truncated, _) =
            truncate_body_preview(self.formatted.as_ref(), max_bytes, max_lines);
        self.preview = SharedString::from(preview);
        self.preview_bytes = preview_bytes;
        self.preview_truncated = truncated;
        self.fingerprint.inline_extra_steps = self.inline_extra_steps;
    }

    fn set_page(&mut self, page: usize) {
        if self.page_ranges.is_empty() {
            self.current_page = 0;
            self.current_page_text = SharedString::default();
            self.current_page_bytes = 0;
            return;
        }
        let target = page.min(self.page_ranges.len() - 1);
        if target == self.current_page && !self.current_page_text.is_empty() {
            return;
        }
        self.current_page = target;
        let range = self.page_ranges[target].clone();
        self.current_page_bytes = range.len();
        self.current_page_text = SharedString::from(self.formatted.as_ref()[range].to_owned());
    }

    fn snapshot(&self) -> BodyRenderSnapshot {
        BodyRenderSnapshot {
            preview: self.preview.clone(),
            preview_bytes: self.preview_bytes,
            total_formatted_bytes: self.total_formatted_bytes,
            preview_truncated: self.preview_truncated,
            pretty_print_skipped: self.pretty_print_skipped,
            current_page: self.current_page,
            page_count: self.page_ranges.len(),
            current_page_text: self.current_page_text.clone(),
            current_page_bytes: self.current_page_bytes,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct BodyRenderSnapshot {
    preview: SharedString,
    preview_bytes: usize,
    total_formatted_bytes: usize,
    preview_truncated: bool,
    pretty_print_skipped: bool,
    current_page: usize,
    page_count: usize,
    current_page_text: SharedString,
    current_page_bytes: usize,
}

#[derive(Clone)]
struct SsePreview {
    text: SharedString,
    truncated: bool,
}

impl SsePreview {
    fn new(data: &str) -> Self {
        let result = build_body_preview(data, "application/json");
        Self {
            text: result.preview.into(),
            truncated: result.truncated,
        }
    }
}

/// Persistent UI state and render caches for the MitM Flows workbench.
///
/// Stored as `pub(super) flows_ui: flows::FlowsUiState` on `MitmPageState`.
pub(super) struct FlowsUiState {
    pub(super) split_ratio: f32,
    pub(super) inspector_expanded: bool,
    pub(super) method_filter: FlowMethodFilter,
    pub(super) status_filter: FlowStatusFilter,
    pub(super) sort: FlowSort,
    pub(crate) columns: FlowColumnVisibility,
    synced_prefs: Option<MitmUiPrefs>,
    prefs_loaded: bool,
    split_ratio_dirty: bool,
    flow_list_scroll: UniformListScrollHandle,
    cached_key: FlowListCacheKey,
    cached_indices: Rc<Vec<usize>>,
    cached_indices_valid: bool,
    req_body_cache: CachedBody,
    res_body_cache: CachedBody,
    // A prefix of the current detail's event queue. Evict both heads together,
    // since SSE ids are optional and may repeat across different messages.
    sse_previews: VecDeque<SsePreview>,
}

impl Default for FlowsUiState {
    fn default() -> Self {
        Self {
            split_ratio: SPLIT_RATIO_DEFAULT,
            inspector_expanded: false,
            method_filter: FlowMethodFilter::All,
            status_filter: FlowStatusFilter::All,
            sort: FlowSort::Default,
            columns: FlowColumnVisibility::default(),
            synced_prefs: None,
            prefs_loaded: false,
            split_ratio_dirty: false,
            flow_list_scroll: UniformListScrollHandle::new(),
            cached_key: FlowListCacheKey::default(),
            cached_indices: Rc::new(Vec::new()),
            cached_indices_valid: false,
            req_body_cache: CachedBody::default(),
            res_body_cache: CachedBody::default(),
            sse_previews: VecDeque::new(),
        }
    }
}

impl FlowsUiState {
    pub(crate) fn sync_ui_prefs(&mut self, prefs: Option<MitmUiPrefs>) {
        let Some(prefs) = prefs.map(MitmUiPrefs::normalized) else {
            return;
        };
        if self.prefs_loaded && self.synced_prefs == Some(prefs) {
            return;
        }
        self.prefs_loaded = true;
        self.synced_prefs = Some(prefs);
        if !self.split_ratio_dirty {
            self.columns = prefs.columns;
            self.split_ratio = clamp_split_ratio(prefs.split_ratio);
        }
    }

    pub(crate) fn snapshot_prefs(&self) -> MitmUiPrefs {
        MitmUiPrefs {
            columns: self.columns,
            split_ratio: clamp_split_ratio(self.split_ratio),
        }
    }

    pub(crate) fn take_dirty_prefs(&mut self) -> Option<MitmUiPrefs> {
        if !self.split_ratio_dirty {
            return None;
        }
        self.split_ratio_dirty = false;
        let next = self.snapshot_prefs();
        if self.synced_prefs == Some(next) {
            return None;
        }
        self.synced_prefs = Some(next);
        Some(next)
    }

    pub(crate) fn commit_ui_prefs(&mut self) -> Option<MitmUiPrefs> {
        self.split_ratio_dirty = false;
        let next = self.snapshot_prefs();
        if self.synced_prefs == Some(next) {
            return None;
        }
        self.synced_prefs = Some(next);
        Some(next)
    }

    pub(super) fn set_split_ratio(&mut self, ratio: f32) {
        let clamped = clamp_split_ratio(ratio);
        if (self.split_ratio - clamped).abs() > f32::EPSILON {
            self.split_ratio = clamped;
            self.split_ratio_dirty = true;
        }
    }

    pub(super) fn reset_split_ratio(&mut self) {
        self.split_ratio = SPLIT_RATIO_DEFAULT;
        self.split_ratio_dirty = false;
    }

    pub(super) fn toggle_inspector_expanded(&mut self) {
        self.inspector_expanded = !self.inspector_expanded;
    }

    pub(super) fn set_inspector_expanded(&mut self, expanded: bool) {
        self.inspector_expanded = expanded;
    }

    pub(super) fn set_method_filter(&mut self, method: FlowMethodFilter) {
        self.method_filter = method;
    }

    pub(super) fn set_status_filter(&mut self, status: FlowStatusFilter) {
        self.status_filter = status;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn cycle_method_filter(&mut self) {
        self.method_filter = self.method_filter.next();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn cycle_status_filter(&mut self) {
        self.status_filter = self.status_filter.next();
    }

    pub(crate) fn toggle_column(&mut self, column: FlowColumn) {
        self.columns.toggle(column);
    }

    pub(crate) fn reset_columns(&mut self) {
        self.columns.reset_default();
    }

    pub(super) fn toggle_sort(&mut self, column: FlowSortColumn) {
        self.sort = self.sort.toggle(column);
    }

    pub(super) fn has_extra_filter_or_sort(&self) -> bool {
        self.method_filter != FlowMethodFilter::All
            || self.status_filter != FlowStatusFilter::All
            || self.sort != FlowSort::Default
    }

    pub(super) fn reset_filters_and_sort(&mut self) {
        self.method_filter = FlowMethodFilter::All;
        self.status_filter = FlowStatusFilter::All;
        self.sort = FlowSort::Default;
    }

    pub(super) fn reset_body_caches(&mut self) {
        self.req_body_cache = CachedBody::default();
        self.res_body_cache = CachedBody::default();
        self.clear_sse_previews();
    }

    pub(super) fn clear_sse_previews(&mut self) {
        self.sse_previews.clear();
    }

    pub(super) fn append_sse_events(
        &mut self,
        detail: &mut TapFlowDetail,
        events: Vec<TapSseEvent>,
    ) {
        if events.is_empty() {
            return;
        }
        detail.sse_events.extend(events);
        let dropped = detail
            .sse_events
            .len()
            .saturating_sub(super::MAX_LIVE_SSE_EVENTS);
        if dropped > 0 {
            detail.sse_events.drain(..dropped);
            self.sse_previews
                .drain(..dropped.min(self.sse_previews.len()));
            detail.summary.diagnostics.sse_truncated = true;
        }
    }

    fn sync_sse_previews(&mut self, detail: &TapFlowDetail) {
        let end = detail.sse_events.len().min(super::MAX_LIVE_SSE_EVENTS);
        let pending = &detail.sse_events[self.sse_previews.len()..end];
        self.sse_previews
            .extend(pending.iter().map(|ev| SsePreview::new(&ev.data)));
    }

    pub(super) fn reset_for_clear(&mut self) {
        self.inspector_expanded = false;
        self.cached_indices = Rc::new(Vec::new());
        self.cached_indices_valid = false;
        self.reset_body_caches();
    }

    pub(super) fn sync_filtered_indices(
        &mut self,
        flows: &[TapFlowSummary],
        revision: FlowsRevision,
        kind: FlowKindFilter,
        query: &str,
    ) -> Rc<Vec<usize>> {
        let cache_hit = self.cached_indices_valid
            && self.cached_key.revision == revision
            && self.cached_key.kind == kind
            && self.cached_key.method == self.method_filter
            && self.cached_key.status == self.status_filter
            && self.cached_key.sort == self.sort
            && self.cached_key.query == query;
        if cache_hit {
            return Rc::clone(&self.cached_indices);
        }

        let indices = filter_and_sort_indices(
            flows,
            kind,
            self.method_filter,
            self.status_filter,
            self.sort,
            query,
        );
        self.cached_key.revision = revision;
        self.cached_key.kind = kind;
        self.cached_key.method = self.method_filter;
        self.cached_key.status = self.status_filter;
        self.cached_key.sort = self.sort;
        self.cached_key.query.clear();
        self.cached_key.query.push_str(query);
        self.cached_indices = Rc::new(indices);
        self.cached_indices_valid = true;
        Rc::clone(&self.cached_indices)
    }

    fn body_cache_mut(&mut self, side: &str) -> &mut CachedBody {
        if side == "request" {
            &mut self.req_body_cache
        } else {
            &mut self.res_body_cache
        }
    }

    fn body_cache(&self, side: &str) -> &CachedBody {
        if side == "request" {
            &self.req_body_cache
        } else {
            &self.res_body_cache
        }
    }

    fn sync_body_cache(
        &mut self,
        side: &str,
        flow_id: i64,
        raw: &str,
        next_offset: i64,
        content_type: &str,
    ) {
        self.body_cache_mut(side)
            .sync(flow_id, raw, next_offset, content_type);
    }

    fn body_snapshot(&self, side: &str) -> BodyRenderSnapshot {
        self.body_cache(side).snapshot()
    }

    fn expand_inline_preview(&mut self, side: &str) {
        self.body_cache_mut(side).expand_inline_preview();
    }

    fn prev_body_page(&mut self, side: &str) {
        let cache = self.body_cache_mut(side);
        let prev = cache.current_page.saturating_sub(1);
        cache.set_page(prev);
    }

    fn next_body_page(&mut self, side: &str) {
        let cache = self.body_cache_mut(side);
        let next = cache.current_page.saturating_add(1);
        cache.set_page(next);
    }

    fn full_body_for_copy(&self, side: &str) -> SharedString {
        self.body_cache(side).formatted.clone()
    }
}

pub(super) fn clamp_split_ratio(ratio: f32) -> f32 {
    crate::domain::clamp_mitm_split_ratio(ratio)
}

pub(super) fn split_ratio_from_pointer(
    pointer_x: f32,
    container_left: f32,
    container_width: f32,
) -> Option<f32> {
    if !container_width.is_finite() || container_width <= 1.0 {
        return None;
    }
    Some(clamp_split_ratio(
        (pointer_x - container_left) / container_width,
    ))
}

pub(super) fn filter_and_sort_indices(
    flows: &[TapFlowSummary],
    kind: FlowKindFilter,
    method: FlowMethodFilter,
    status: FlowStatusFilter,
    sort: FlowSort,
    query: &str,
) -> Vec<usize> {
    let query_lower = query.trim().to_ascii_lowercase();
    let mut indices: Vec<usize> = flows
        .iter()
        .enumerate()
        .filter_map(|(ix, flow)| {
            (flow_matches_kind(flow, kind)
                && method.matches(flow)
                && status.matches(flow)
                && flow_matches_query(flow, &query_lower))
            .then_some(ix)
        })
        .collect();

    match sort {
        FlowSort::Default => {
            indices.sort_unstable_by(|&a, &b| flows[b].id.cmp(&flows[a].id));
        }
        FlowSort::By { column, direction } => {
            indices.sort_unstable_by(|&a, &b| {
                let fa = &flows[a];
                let fb = &flows[b];
                let ord = match column {
                    FlowSortColumn::Status => fa.status.cmp(&fb.status),
                    FlowSortColumn::Duration => fa.duration_ms.cmp(&fb.duration_ms),
                    FlowSortColumn::Size => fa.res_size.cmp(&fb.res_size),
                    FlowSortColumn::StartedAt => fa.created_at.cmp(&fb.created_at),
                };
                let directed = match direction {
                    FlowSortDirection::Asc => ord,
                    FlowSortDirection::Desc => ord.reverse(),
                };
                directed.then_with(|| fb.id.cmp(&fa.id))
            });
        }
    }

    indices
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    let mut end = max_bytes.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

pub(super) fn format_body_fast(raw: &str, content_type: &str) -> (String, bool, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), false, false);
    }
    let looks_json = content_type.to_ascii_lowercase().contains("json")
        || trimmed.starts_with('{')
        || trimmed.starts_with('[');
    if looks_json {
        if raw.len() > BODY_PRETTY_PRINT_MAX_BYTES {
            return (raw.to_owned(), false, true);
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Ok(pretty) = serde_json::to_string_pretty(&value)
        {
            return (pretty, true, false);
        }
    }
    (raw.to_owned(), false, false)
}

pub(super) fn truncate_body_preview(
    text: &str,
    max_bytes: usize,
    max_lines: usize,
) -> (String, usize, bool, bool) {
    if text.is_empty() {
        return (String::new(), 0, false, false);
    }
    if max_lines == 0 {
        return (String::new(), 0, true, true);
    }
    let byte_cap = floor_char_boundary(text, max_bytes);
    let capped = &text[..byte_cap];
    let mut cut_at = byte_cap;
    let mut truncated_by_lines = false;
    let mut line_breaks = 0usize;

    for (idx, b) in capped.bytes().enumerate() {
        if b == b'\n' {
            line_breaks += 1;
            if line_breaks == max_lines {
                if idx + 1 < text.len() {
                    cut_at = if idx > 0 && capped.as_bytes()[idx - 1] == b'\r' {
                        idx - 1
                    } else {
                        idx
                    };
                    truncated_by_lines = true;
                }
                break;
            }
        }
    }

    let truncated = cut_at < text.len();
    (
        text[..cut_at].to_owned(),
        cut_at,
        truncated,
        truncated_by_lines,
    )
}

pub(super) fn build_body_preview(raw: &str, content_type: &str) -> BodyPreviewResult {
    build_body_preview_with_limits(
        raw,
        content_type,
        BODY_PREVIEW_BYTES,
        BODY_PREVIEW_MAX_LINES,
    )
}

fn build_body_preview_with_limits(
    raw: &str,
    content_type: &str,
    max_bytes: usize,
    max_lines: usize,
) -> BodyPreviewResult {
    let (formatted, pretty_printed, pretty_print_skipped) = format_body_fast(raw, content_type);
    let total_bytes = formatted.len();
    let (preview, preview_bytes, truncated, truncated_by_lines) =
        truncate_body_preview(&formatted, max_bytes, max_lines);
    BodyPreviewResult {
        formatted,
        preview,
        preview_bytes,
        total_bytes,
        truncated,
        truncated_by_lines,
        pretty_printed,
        pretty_print_skipped,
    }
}

pub(super) fn compute_body_page_ranges(text: &str, page_bytes: usize) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let step = page_bytes.max(1);
    let mut ranges = Vec::new();
    let mut start = 0usize;
    while start < text.len() {
        let raw_end = start.saturating_add(step).min(text.len());
        let mut end = floor_char_boundary(text, raw_end);
        if end <= start {
            if let Some(ch) = text[start..].chars().next() {
                end = start + ch.len_utf8();
            } else {
                break;
            }
        }
        if end < text.len() {
            let lookback_start = end
                .saturating_sub(BODY_PAGE_NEWLINE_LOOKBACK)
                .max(start + 1);
            if lookback_start < end
                && let Some(nl_rel) = text.as_bytes()[lookback_start..end]
                    .iter()
                    .rposition(|&b| b == b'\n')
            {
                end = lookback_start + nl_rel + 1;
            }
        }
        ranges.push(start..end);
        start = end;
    }
    ranges
}

fn header_content_type<'a>(
    headers: &'a BTreeMap<String, Vec<String>>,
    fallback: &'a str,
) -> &'a str {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, vals)| vals.first())
        .map(String::as_str)
        .unwrap_or(fallback)
}

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    view.mitm_page.update(cx, |page, cx| {
        let query = page.flow_search.read(cx).value();
        let revision = FlowsRevision::from_state(page);
        page.flows_ui
            .sync_filtered_indices(&page.flows, revision, page.flow_kind, &query);
        if let Some(target_id) = page.pending_scroll_flow_id
            && let Some(pos) = page
                .flows_ui
                .cached_indices
                .iter()
                .position(|&ix| page.flows[ix].id == target_id)
        {
            page.flows_ui
                .flow_list_scroll
                .scroll_to_item(pos, ScrollStrategy::Center);
            page.pending_scroll_flow_id = None;
        }

        if let Some(detail) = page.selected_detail.as_ref() {
            match page.inspector_tab {
                InspectorTab::Sse => page.flows_ui.sync_sse_previews(detail),
                InspectorTab::RequestBody => {
                    let ct = header_content_type(
                        &detail.request_headers,
                        detail.summary.content_type.as_str(),
                    );
                    page.flows_ui.sync_body_cache(
                        "request",
                        detail.summary.id,
                        &page.req_body_text,
                        page.req_body_next_offset,
                        ct,
                    );
                }
                InspectorTab::ResponseBody => {
                    let ct = header_content_type(
                        &detail.response_headers,
                        detail.summary.content_type.as_str(),
                    );
                    page.flows_ui.sync_body_cache(
                        "response",
                        detail.summary.id,
                        &page.res_body_text,
                        page.res_body_next_offset,
                        ct,
                    );
                }
                _ => {}
            }
        }
    });

    let (show_bp, show_compose, stream_error, split_ratio, effective_expanded) = {
        let state = view.mitm_page.read(cx);
        (
            state.show_breakpoints_panel,
            state.show_compose_panel,
            state.stream_error.clone(),
            state.flows_ui.split_ratio,
            state.flows_ui.inspector_expanded && state.selected_flow_id.is_some(),
        )
    };
    let hairline = cx.theme().border;

    let main_workspace = if effective_expanded {
        h_flex()
            .id("mitm-flows-split")
            .debug_selector(|| "mitm-flows-split".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(render_inspector(view, hairline, true, cx))
            .into_any_element()
    } else {
        h_flex()
            .id("mitm-flows-split")
            .debug_selector(|| "mitm-flows-split".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .on_drag_move::<FlowsSplitDrag>(cx.listener(
                |this, event: &DragMoveEvent<FlowsSplitDrag>, _, cx| {
                    let width = event.bounds.size.width.as_f32();
                    let left = event.bounds.origin.x.as_f32();
                    let pointer_x = event.event.position.x.as_f32();
                    if let Some(next_ratio) = split_ratio_from_pointer(pointer_x, left, width) {
                        this.mitm_page.update(cx, |page, cx| {
                            if (page.flows_ui.split_ratio - next_ratio).abs() > 0.0005 {
                                page.flows_ui.set_split_ratio(next_ratio);
                                cx.notify();
                            }
                        });
                    }
                },
            ))
            .on_drop::<FlowsSplitDrag>(cx.listener(|this, _: &FlowsSplitDrag, _, cx| {
                let pending = this
                    .mitm_page
                    .update(cx, |page, _| page.flows_ui.take_dirty_prefs());
                if let Some(prefs) = pending {
                    this.persist_mitm_ui_prefs(prefs, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let pending = this
                        .mitm_page
                        .update(cx, |page, _| page.flows_ui.take_dirty_prefs());
                    if let Some(prefs) = pending {
                        this.persist_mitm_ui_prefs(prefs, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let pending = this
                        .mitm_page
                        .update(cx, |page, _| page.flows_ui.take_dirty_prefs());
                    if let Some(prefs) = pending {
                        this.persist_mitm_ui_prefs(prefs, cx);
                    }
                }),
            )
            .child(render_flow_list(view, hairline, split_ratio, cx))
            .child(render_split_divider(hairline, cx))
            .child(render_inspector(view, hairline, false, cx))
            .into_any_element()
    };

    v_flex()
        .id("mitm-flows-view")
        .debug_selector(|| "mitm-flows-view".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(render_filter_strip(view, hairline, cx))
        .when_some(stream_error, |col, error| {
            col.child(
                div()
                    .px(px(16.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(hairline)
                    .child(Alert::warning("mitm-stream-error", error)),
            )
        })
        .when(show_bp, |col| {
            col.child(render_breakpoints_panel(view, hairline, cx))
        })
        .when(show_compose, |col| {
            col.child(render_compose_panel(view, hairline, cx))
        })
        .child(main_workspace)
        .into_any_element()
}

fn render_split_divider(hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    let dark = cx.theme().is_dark();
    let hover_tint = cx.theme().primary.opacity(if dark { 0.14 } else { 0.10 });
    let active_bar = cx.theme().primary.opacity(0.75);

    div()
        .id("mitm-flows-split-divider")
        .debug_selector(|| "mitm-flows-split-divider".into())
        .group("mitm-flows-split-divider")
        .relative()
        .flex_shrink_0()
        .w(px(7.))
        .ml(px(-3.))
        .mr(px(-3.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_col_resize()
        .hover(move |style| style.bg(hover_tint))
        .on_drag(FlowsSplitDrag, |drag, _, _, cx| cx.new(|_| drag.clone()))
        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
            if event.click_count() >= 2 {
                let pending = this.mitm_page.update(cx, |page, cx| {
                    page.flows_ui.reset_split_ratio();
                    let prefs = page.flows_ui.commit_ui_prefs();
                    cx.notify();
                    prefs
                });
                if let Some(prefs) = pending {
                    this.persist_mitm_ui_prefs(prefs, cx);
                }
            }
        }))
        .child(
            div()
                .w(px(1.))
                .h_full()
                .bg(hairline)
                .group_hover("mitm-flows-split-divider", move |style| {
                    style.w(px(2.)).bg(active_bar)
                }),
        )
        .into_any_element()
}

fn build_columns_menu(
    mut menu: PopupMenu,
    columns: FlowColumnVisibility,
    lang: Lang,
    entity: WeakEntity<MainView>,
) -> PopupMenu {
    for col in FlowColumn::TOGGLEABLE {
        let item_entity = entity.clone();
        menu = menu.item(
            PopupMenuItem::new(tr(lang, col.label_key()))
                .checked(columns.is_visible(col))
                .on_click(move |_, _, cx| {
                    let _ = item_entity.update(cx, |this, cx| {
                        let pending = this.mitm_page.update(cx, |page, cx| {
                            page.flows_ui.toggle_column(col);
                            let prefs = page.flows_ui.commit_ui_prefs();
                            cx.notify();
                            prefs
                        });
                        if let Some(prefs) = pending {
                            this.persist_mitm_ui_prefs(prefs, cx);
                        }
                        cx.notify();
                    });
                }),
        );
    }
    let reset_entity = entity;
    menu.separator().item(
        PopupMenuItem::new(tr(lang, "mitm.flows.columns_reset"))
            .disabled(columns.is_default())
            .on_click(move |_, _, cx| {
                let _ = reset_entity.update(cx, |this, cx| {
                    let pending = this.mitm_page.update(cx, |page, cx| {
                        page.flows_ui.reset_columns();
                        let prefs = page.flows_ui.commit_ui_prefs();
                        cx.notify();
                        prefs
                    });
                    if let Some(prefs) = pending {
                        this.persist_mitm_ui_prefs(prefs, cx);
                    }
                    cx.notify();
                });
            }),
    )
}

fn render_filter_strip(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let entity = cx.entity().downgrade();
    let mono = SharedString::new_static(typeface::MONO);
    let dark = cx.theme().is_dark();

    let (
        current_kind,
        method_filter,
        status_filter,
        has_extra_filter_or_sort,
        columns,
        search,
        pending_bp_count,
        show_bp,
        show_compose,
        has_flows,
    ) = {
        let state = view.mitm_page.read(cx);
        (
            state.flow_kind,
            state.flows_ui.method_filter,
            state.flows_ui.status_filter,
            state.flows_ui.has_extra_filter_or_sort(),
            state.flows_ui.columns,
            state.flow_search.clone(),
            state.pending_bp_count.max(state.pending_breakpoints.len()),
            state.show_breakpoints_panel,
            state.show_compose_panel,
            !state.flows.is_empty(),
        )
    };

    let kind_active = current_kind != FlowKindFilter::All;
    let method_active = method_filter != FlowMethodFilter::All;
    let status_active = status_filter != FlowStatusFilter::All;
    let has_active_filter_or_sort = kind_active || has_extra_filter_or_sort;

    let kind_value = tr(lang, flow_kind_label_key(current_kind));
    let kind_full_label = i18n::fmt(lang, "mitm.flows.filter_kind", &[("value", kind_value)]);
    let kind_btn_label = if kind_active {
        kind_value.to_owned()
    } else {
        kind_full_label.clone()
    };

    let method_value = method_filter.short_label(lang);
    let method_full_label = i18n::fmt(lang, "mitm.flows.filter_method", &[("value", method_value)]);
    let method_btn_label = if method_active {
        method_value.to_owned()
    } else {
        method_full_label.clone()
    };

    let status_value = status_filter.short_label(lang);
    let status_full_label = i18n::fmt(lang, "mitm.flows.filter_status", &[("value", status_value)]);
    let status_btn_label = if status_active {
        status_value.to_owned()
    } else {
        status_full_label.clone()
    };

    let kind_tint = match current_kind {
        FlowKindFilter::All => cx.theme().muted_foreground,
        FlowKindFilter::Api | FlowKindFilter::Sse => cx.theme().primary,
        FlowKindFilter::Ws => cx.theme().chart_2,
        FlowKindFilter::Error => cx.theme().danger,
        FlowKindFilter::Matched => cx.theme().warning,
    };
    let method_tint = match method_filter {
        FlowMethodFilter::All => cx.theme().muted_foreground,
        FlowMethodFilter::Ws => cx.theme().chart_2,
        other => method_color(other.short_label(lang), cx),
    };
    let status_tint = match status_filter {
        FlowStatusFilter::All => cx.theme().muted_foreground,
        FlowStatusFilter::S2xx => cx.theme().success,
        FlowStatusFilter::S3xx => cx.theme().chart_2,
        FlowStatusFilter::S4xx | FlowStatusFilter::S5xx => cx.theme().danger,
        FlowStatusFilter::Pending => cx.theme().warning,
    };

    let bp_tooltip = if pending_bp_count > 0 {
        i18n::fmt(
            lang,
            "mitm.flows.breakpoints_count",
            &[("count", &pending_bp_count.to_string())],
        )
    } else {
        tr(lang, "mitm.flows.breakpoints").to_owned()
    };

    let kind_entity = entity.clone();
    let method_entity = entity.clone();
    let status_entity = entity.clone();
    let columns_entity = entity;

    h_flex()
        .id("mitm-filter-bar")
        .debug_selector(|| "mitm-filter-bar".into())
        .w_full()
        .h(px(44.))
        .flex_shrink_0()
        .px(px(16.))
        .gap_2()
        .items_center()
        .flex_nowrap()
        .border_b_1()
        .border_color(hairline)
        .bg(cx.theme().background)
        // Left: flexible search input with inline clear button
        .child(
            div()
                .debug_selector(|| "mitm-flows-search".into())
                .flex_1()
                .min_w(px(160.))
                .h(control_height)
                .child(gpui_kit::Styled::h(
                    Input::new(&search)
                        .small()
                        .cleanable(true)
                        .prefix(CellIcon::Search.el(I::SM, ink(c::GLYPH, cx))),
                    control_height,
                )),
        )
        // Middle: 3 real dropdown selectors + conditional tiny reset icon button
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new("mitm-kind-filter-btn")
                        .debug_selector(|| "mitm-kind-filter-btn".into())
                        .small()
                        .cursor_pointer()
                        .h(control_height)
                        .flex_shrink_0()
                        .outline()
                        .dropdown_caret(true)
                        .tooltip(kind_full_label)
                        .label(kind_btn_label)
                        .when(kind_active, |btn| {
                            btn.bg(kind_tint.opacity(if dark { 0.18 } else { 0.10 }))
                                .border_color(kind_tint.opacity(0.5))
                                .text_color(kind_tint)
                                .font_medium()
                        })
                        .dropdown_menu(move |mut menu, _, _| {
                            for kind in FLOW_KINDS {
                                let item_entity = kind_entity.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(tr(lang, flow_kind_label_key(kind)))
                                        .checked(current_kind == kind)
                                        .on_click(move |_, _, cx| {
                                            let _ = item_entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.flow_kind = kind;
                                                    cx.notify();
                                                });
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
                .child(
                    Button::new("mitm-method-filter-btn")
                        .debug_selector(|| "mitm-method-filter-btn".into())
                        .small()
                        .cursor_pointer()
                        .h(control_height)
                        .flex_shrink_0()
                        .outline()
                        .dropdown_caret(true)
                        .tooltip(method_full_label)
                        .label(method_btn_label)
                        .when(method_active, |btn| {
                            btn.bg(method_tint.opacity(if dark { 0.18 } else { 0.10 }))
                                .border_color(method_tint.opacity(0.5))
                                .text_color(method_tint)
                                .font_medium()
                        })
                        .dropdown_menu(move |mut menu, _, _| {
                            for option in FlowMethodFilter::ALL {
                                let item_entity = method_entity.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(option.short_label(lang))
                                        .checked(method_filter == option)
                                        .on_click(move |_, _, cx| {
                                            let _ = item_entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.flows_ui.set_method_filter(option);
                                                    cx.notify();
                                                });
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
                .child(
                    Button::new("mitm-status-filter-btn")
                        .debug_selector(|| "mitm-status-filter-btn".into())
                        .small()
                        .cursor_pointer()
                        .h(control_height)
                        .flex_shrink_0()
                        .outline()
                        .dropdown_caret(true)
                        .tooltip(status_full_label)
                        .label(status_btn_label)
                        .when(status_active, |btn| {
                            btn.bg(status_tint.opacity(if dark { 0.18 } else { 0.10 }))
                                .border_color(status_tint.opacity(0.5))
                                .text_color(status_tint)
                                .font_medium()
                        })
                        .dropdown_menu(move |mut menu, _, _| {
                            for option in FlowStatusFilter::ALL {
                                let item_entity = status_entity.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(option.short_label(lang))
                                        .checked(status_filter == option)
                                        .on_click(move |_, _, cx| {
                                            let _ = item_entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.flows_ui.set_status_filter(option);
                                                    cx.notify();
                                                });
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
                .when(has_active_filter_or_sort, |row| {
                    let reset_entity = cx.entity();
                    row.child(
                        div()
                            .debug_selector(|| "mitm-filter-reset-btn".into())
                            .flex_shrink_0()
                            .child(
                                CellButton::new("mitm-filter-reset-btn")
                                    .variant(ButtonVariant::Icon)
                                    .icon(CellIcon::Close)
                                    .icon_size(I::SM)
                                    .on_click(move |_, _, cx| {
                                        reset_entity.update(cx, |this, cx| {
                                            this.mitm_page.update(cx, |page, cx| {
                                                page.flow_kind = FlowKindFilter::All;
                                                page.flows_ui.reset_filters_and_sort();
                                                cx.notify();
                                            });
                                        });
                                    }),
                            ),
                    )
                }),
        )
        .child(div().w(px(line::HAIRLINE)).h(px(16.)).flex_shrink_0().bg(hairline))
        // Right: compact icon/action controls (Columns, Breakpoints, Compose, Clear)
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_n(space::_4)
                .child({
                    let col_color = if !columns.is_default() {
                        ink(c::PRIMARY, cx)
                    } else {
                        ink(c::GLYPH, cx)
                    };
                    Button::new("mitm-columns-btn")
                        .debug_selector(|| "mitm-columns-btn".into())
                        .small()
                        .cursor_pointer()
                        .w(control_height)
                        .h(control_height)
                        .flex_shrink_0()
                        .ghost()
                        .child(CellIcon::Table.el(I::SM, col_color))
                        .tooltip(tr(lang, "mitm.flows.columns_tooltip"))
                        .accessibility_label(tr(lang, "mitm.flows.columns_tooltip"))
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            build_columns_menu(menu, columns, lang, columns_entity.clone())
                        })
                })
                .child({
                    let bp_entity = cx.entity();
                    let bp_active = pending_bp_count > 0 || show_bp;
                    div()
                        .debug_selector(|| "mitm-breakpoints-btn".into())
                        .flex_shrink_0()
                        .child(if pending_bp_count > 0 {
                            CellButton::new("mitm-breakpoints-btn")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .pressed(show_bp)
                                .leading(CellIcon::ToolKill)
                                .label(pending_bp_count.to_string())
                                .on_click(move |_, _, cx| {
                                    bp_entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.show_breakpoints_panel =
                                                !page.show_breakpoints_panel;
                                            if page.show_breakpoints_panel {
                                                page.show_compose_panel = false;
                                                page.refresh_pending_breakpoints(cx);
                                            }
                                            cx.notify();
                                        });
                                    });
                                })
                        } else {
                            CellButton::new("mitm-breakpoints-btn")
                                .variant(ButtonVariant::Icon)
                                .pressed(bp_active)
                                .icon(CellIcon::ToolKill)
                                .icon_size(I::SM)
                                .on_click(move |_, _, cx| {
                                    bp_entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.show_breakpoints_panel =
                                                !page.show_breakpoints_panel;
                                            if page.show_breakpoints_panel {
                                                page.show_compose_panel = false;
                                                page.refresh_pending_breakpoints(cx);
                                            }
                                            cx.notify();
                                        });
                                    });
                                })
                        })
                })
                .child({
                    let compose_entity = cx.entity();
                    div()
                        .debug_selector(|| "mitm-compose-btn".into())
                        .flex_shrink_0()
                        .child(
                            CellButton::new("mitm-compose-btn")
                                .variant(if show_compose {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Icon
                                })
                                .icon(CellIcon::Play)
                                .icon_size(I::SM)
                                .on_click(move |_, _, cx| {
                                    compose_entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.show_compose_panel = !page.show_compose_panel;
                                            if page.show_compose_panel {
                                                page.show_breakpoints_panel = false;
                                            }
                                            cx.notify();
                                        });
                                    });
                                }),
                        )
                })
                .child({
                    let clear_entity = cx.entity();
                    div()
                        .debug_selector(|| "mitm-clear-btn".into())
                        .flex_shrink_0()
                        .child(
                            CellButton::new("mitm-clear-btn")
                                .variant(ButtonVariant::Icon)
                                .icon(CellIcon::Trash)
                                .icon_size(I::SM)
                                .disabled(!has_flows)
                                .on_click(move |_, window, cx| {
                                    clear_entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| page.clear_flows(cx));
                                        window.push_notification(
                                            Notification::info(tr(
                                                this.lang(),
                                                "mitm.flows.cleared",
                                            )),
                                            cx,
                                        );
                                    });
                                }),
                        )
                }),
        )
        .into_any_element()
}

fn render_breakpoints_panel(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let pending = state.pending_breakpoints.clone();
    let active_id = state.active_bp_id.clone();
    let busy = state.bp_busy;
    let method_input = state.bp_edit_method.clone();
    let url_input = state.bp_edit_url.clone();
    let status_input = state.bp_edit_status.clone();
    let body_input = state.bp_edit_body.clone();
    let mono = SharedString::new_static(typeface::MONO);

    let active_bp = active_id
        .as_deref()
        .and_then(|id| pending.iter().find(|bp| bp.id == id))
        .or_else(|| pending.first())
        .cloned();

    v_flex()
        .id("mitm-bp-panel")
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(hairline)
        .bg(appearance::well_background(cx))
        .child(
            section_bar(cx)
                .child(div().child(tr(lang, "mitm.bp.panel_title")))
                .child(
                    h_flex()
                        .gap_n(space::_6)
                        .child({
                            let entity = cx.entity();
                            CellButton::new("mitm-bp-refresh")
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Small)
                                .leading(CellIcon::RotateCw)
                                .label(tr(lang, "mitm.action.refresh"))
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.refresh_pending_breakpoints(cx);
                                        });
                                    });
                                })
                        })
                        .child({
                            let entity = cx.entity();
                            CellButton::new("mitm-bp-close")
                                .variant(ButtonVariant::Icon)
                                .icon(CellIcon::Close)
                                .icon_size(I::SM)
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.show_breakpoints_panel = false;
                                            cx.notify();
                                        });
                                    });
                                })
                        }),
                ),
        )
        .child(if pending.is_empty() {
            div()
                .px(px(16.))
                .py(px(14.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "mitm.bp.empty"))
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .max_h(px(230.))
                .overflow_hidden()
                .child(
                    div()
                        .id("mitm-bp-list")
                        .w(px(240.))
                        .h_full()
                        .border_r_1()
                        .border_color(hairline)
                        .overflow_y_scrollbar()
                        .child(v_flex().w_full().children(pending.into_iter().map(|bp| {
                            let is_active = active_bp
                                .as_ref()
                                .is_some_and(|current| current.id == bp.id);
                            let bp_for_click = bp.clone();
                            let stage_color = if bp.stage == "response" {
                                cx.theme().chart_2
                            } else {
                                cx.theme().warning
                            };
                            div()
                                .id(SharedString::from(format!("mitm-bp-item-{}", bp.id)))
                                .px(px(12.))
                                .py(px(8.))
                                .border_b_1()
                                .border_color(hairline.opacity(0.6))
                                .cursor_pointer()
                                .when(is_active, |el| el.bg(cx.theme().list_active))
                                .hover(|el| el.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let bp = bp_for_click.clone();
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.active_bp_id = Some(bp.id.clone());
                                        page.bp_edit_method.update(cx, |i, cx| {
                                            i.set_value(bp.method.clone(), window, cx)
                                        });
                                        page.bp_edit_url.update(cx, |i, cx| {
                                            i.set_value(bp.url.clone(), window, cx)
                                        });
                                        page.bp_edit_status.update(cx, |i, cx| {
                                            let s = if bp.status > 0 {
                                                bp.status.to_string()
                                            } else {
                                                String::new()
                                            };
                                            i.set_value(s, window, cx)
                                        });
                                        page.bp_edit_body.update(cx, |i, cx| {
                                            i.set_value(
                                                bp.body.clone().unwrap_or_default(),
                                                window,
                                                cx,
                                            )
                                        });
                                        cx.notify();
                                    });
                                }))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(semantic_pill(
                                            bp.stage.to_ascii_uppercase(),
                                            stage_color,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .font_semibold()
                                                .child(bp.method),
                                        ),
                                )
                                .child(
                                    div()
                                        .pt_1()
                                        .truncate()
                                        .font_family(mono.clone())
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(bp.url),
                                )
                        }))),
                )
                .when_some(active_bp, |row, bp| {
                    let bp_id_resume = bp.id.clone();
                    let bp_id_abort = bp.id.clone();
                    let is_response = bp.stage == "response";
                    let body_editable = bp.body_editable;
                    row.child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .p(px(12.))
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div().w(px(86.)).child(Input::new(&method_input).small()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&url_input).small()),
                                    )
                                    .when(is_response, |el| {
                                        el.child(
                                            div()
                                                .w(px(74.))
                                                .child(Input::new(&status_input).small()),
                                        )
                                    }),
                            )
                            .child(
                                Textarea::new(&body_input)
                                    .font_family(mono.clone())
                                    .readonly(!body_editable)
                                    .h(px(88.)),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if !bp.deadline.trim().is_empty() {
                                                let deadline_local =
                                                    format_created_at_local(&bp.deadline);
                                                i18n::fmt(
                                                    lang,
                                                    "mitm.bp.deadline",
                                                    &[("time", deadline_local.as_str())],
                                                )
                                            } else {
                                                String::new()
                                            }),
                                    )
                                    .child({
                                        let abort_entity = cx.entity();
                                        let resume_entity = cx.entity();
                                        h_flex()
                                            .gap_n(space::_8)
                                            .child(
                                                CellButton::new("mitm-bp-abort")
                                                    .variant(ButtonVariant::Danger)
                                                    .size(ControlSize::Small)
                                                    .disabled(busy)
                                                    .label(tr(lang, "mitm.bp.abort"))
                                                    .on_click(move |_, _, cx| {
                                                        let id = bp_id_abort.clone();
                                                        abort_entity.update(cx, |this, cx| {
                                                            abort_breakpoint(this, id, cx);
                                                        });
                                                    }),
                                            )
                                            .child(
                                                CellButton::new("mitm-bp-resume")
                                                    .variant(ButtonVariant::Primary)
                                                    .size(ControlSize::Small)
                                                    .disabled(busy)
                                                    .leading(if busy {
                                                        CellIcon::Spinner
                                                    } else {
                                                        CellIcon::Play
                                                    })
                                                    .label(tr(lang, "mitm.bp.resume"))
                                                    .on_click(move |_, _, cx| {
                                                        let id = bp_id_resume.clone();
                                                        resume_entity.update(cx, |this, cx| {
                                                            resume_breakpoint(
                                                                this,
                                                                id,
                                                                is_response,
                                                                body_editable,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                    }),
                            ),
                    )
                })
                .into_any_element()
        })
        .into_any_element()
}

fn render_compose_panel(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let method_input = state.compose_method.clone();
    let url_input = state.compose_url.clone();
    let headers_input = state.compose_headers.clone();
    let body_input = state.compose_body.clone();
    let busy = state.compose_busy;
    let mono = SharedString::new_static(typeface::MONO);

    v_flex()
        .id("mitm-compose-panel")
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(hairline)
        .bg(appearance::well_background(cx))
        .child(
            section_bar(cx)
                .child(div().child(tr(lang, "mitm.compose.title")))
                .child({
                    let entity = cx.entity();
                    CellButton::new("mitm-compose-close")
                        .variant(ButtonVariant::Icon)
                        .icon(CellIcon::Close)
                        .icon_size(I::SM)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.mitm_page.update(cx, |page, cx| {
                                    page.show_compose_panel = false;
                                    cx.notify();
                                });
                            });
                        })
                }),
        )
        .child(
            v_flex()
                .p_n(space::_12)
                .gap_n(space::_8)
                .child(
                    h_flex()
                        .gap_n(space::_8)
                        .items_center()
                        .child(div().w(px(90.)).child(Input::new(&method_input).small()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&url_input).small()),
                        )
                        .child({
                            let entity = cx.entity();
                            CellButton::new("mitm-compose-send")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .disabled(busy)
                                .leading(if busy {
                                    CellIcon::Spinner
                                } else {
                                    CellIcon::Play
                                })
                                .label(tr(lang, "mitm.compose.send"))
                                .on_click(move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        send_compose_request(this, window, cx);
                                    });
                                })
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.compose.headers_label")),
                                )
                                .child(
                                    Textarea::new(&headers_input)
                                        .font_family(mono.clone())
                                        .h(px(76.)),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.compose.body_label")),
                                )
                                .child(Textarea::new(&body_input).font_family(mono).h(px(76.))),
                        ),
                ),
        )
        .into_any_element()
}

struct VisibleFlowRow {
    flow_id: i64,
    active: bool,
    method: String,
    status: i32,
    host: String,
    path: String,
    protocol: String,
    content_type: String,
    created_at: String,
    first_rule_group: Option<String>,
    matched_rule_count: usize,
    duration_ms: Option<i64>,
    capture_active: bool,
    res_size: i64,
    is_sse: bool,
    sse_count: i64,
    is_ws: bool,
    ws_count: i64,
    is_matched: bool,
}

fn render_sort_header(
    id: &'static str,
    label: &'static str,
    column: FlowSortColumn,
    sort: FlowSort,
    width: Pixels,
    align_right: bool,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let indicator = sort.indicator_for(column);
    let active = indicator.is_some();
    let active_color = cx.theme().primary;
    let hover_color = cx.theme().foreground;

    div()
        .id(id)
        .debug_selector(move || id.into())
        .w(width)
        .flex_shrink_0()
        .flex()
        .items_center()
        .when(align_right, |el| el.justify_end())
        .gap(px(2.))
        .whitespace_nowrap()
        .cursor_pointer()
        .when(active, |el| el.text_color(active_color))
        .hover(move |style| style.text_color(hover_color))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.mitm_page.update(cx, |page, cx| {
                page.flows_ui.toggle_sort(column);
                cx.notify();
            });
        }))
        .child(label)
        .when_some(indicator, |el, arrow| {
            el.child(div().text_size(px(10.)).child(arrow))
        })
        .into_any_element()
}

fn render_flow_list(
    view: &MainView,
    hairline: Hsla,
    split_ratio: f32,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let header_cols_entity = cx.entity().downgrade();
    let (indices, item_count, sort, columns, scroll_handle) = {
        let state = view.mitm_page.read(cx);
        (
            Rc::clone(&state.flows_ui.cached_indices),
            state.flows_ui.cached_indices.len(),
            state.flows_ui.sort,
            state.flows_ui.columns,
            state.flows_ui.flow_list_scroll.clone(),
        )
    };

    v_flex()
        .id("mitm-flow-list-pane")
        .debug_selector(|| "mitm-flow-list-pane".into())
        .flex_shrink_0()
        .w(relative(split_ratio))
        .min_w(px(260.))
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .relative()
                .w_full()
                .flex_shrink_0()
                .bg(cx.theme().muted)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .w_full()
                        .pl(px(FLOW_LIST_PAD_LEFT))
                        .pr(px(FLOW_LIST_PAD_RIGHT))
                        .py(px(6.))
                        .gap_2()
                        .items_center()
                        .text_size(px(11.))
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground)
                        .when(columns.method, |row| {
                            row.child(
                                div()
                                    .w(col_width(FlowColumn::Method))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .child(tr(lang, FlowColumn::Method.label_key())),
                            )
                        })
                        .when(columns.status, |row| {
                            row.child(render_sort_header(
                                "mitm-sort-status",
                                tr(lang, FlowColumn::Status.label_key()),
                                FlowSortColumn::Status,
                                sort,
                                col_width(FlowColumn::Status),
                                false,
                                cx,
                            ))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(100.))
                                .truncate()
                                .whitespace_nowrap()
                                .child(tr(lang, FlowColumn::Address.label_key())),
                        )
                        .when(columns.protocol, |row| {
                            row.child(
                                div()
                                    .w(col_width(FlowColumn::Protocol))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .child(tr(lang, FlowColumn::Protocol.label_key())),
                            )
                        })
                        .when(columns.content_type, |row| {
                            row.child(
                                div()
                                    .w(col_width(FlowColumn::ContentType))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .child(tr(lang, FlowColumn::ContentType.label_key())),
                            )
                        })
                        .when(columns.rules, |row| {
                            row.child(
                                div()
                                    .w(col_width(FlowColumn::Rules))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .child(tr(lang, FlowColumn::Rules.label_key())),
                            )
                        })
                        .when(columns.duration, |row| {
                            row.child(render_sort_header(
                                "mitm-sort-duration",
                                tr(lang, FlowColumn::Duration.label_key()),
                                FlowSortColumn::Duration,
                                sort,
                                col_width(FlowColumn::Duration),
                                true,
                                cx,
                            ))
                        })
                        .when(columns.size, |row| {
                            row.child(render_sort_header(
                                "mitm-sort-size",
                                tr(lang, FlowColumn::Size.label_key()),
                                FlowSortColumn::Size,
                                sort,
                                col_width(FlowColumn::Size),
                                true,
                                cx,
                            ))
                        })
                        .when(columns.started_at, |row| {
                            row.child(render_sort_header(
                                "mitm-sort-started-at",
                                tr(lang, FlowColumn::StartedAt.label_key()),
                                FlowSortColumn::StartedAt,
                                sort,
                                col_width(FlowColumn::StartedAt),
                                true,
                                cx,
                            ))
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(6.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child({
                            let col_color = if !columns.is_default() {
                                ink(c::PRIMARY, cx)
                            } else {
                                ink(c::GLYPH, cx)
                            };
                            Button::new("mitm-header-columns-btn")
                                .debug_selector(|| "mitm-header-columns-btn".into())
                                .ghost()
                                .cursor_pointer()
                                .xsmall()
                                .w(px(20.))
                                .h(px(20.))
                                .child(CellIcon::Table.el(I::XS, col_color))
                                .tooltip(tr(lang, "mitm.flows.columns_tooltip"))
                                .accessibility_label(tr(lang, "mitm.flows.columns_tooltip"))
                                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                    build_columns_menu(
                                        menu,
                                        columns,
                                        lang,
                                        header_cols_entity.clone(),
                                    )
                                })
                        }),
                ),
        )
        .child(if item_count == 0 {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .px_3()
                .child(
                    Empty::new(tr(lang, "mitm.flows.empty_title"))
                        .size(EmptySize::Medium)
                        .icon(CellIcon::Inbox)
                        .description(tr(lang, "mitm.flows.empty_desc")),
                )
                .into_any_element()
        } else {
            let list_indices = Rc::clone(&indices);
            let list = uniform_list(
                "mitm-flow-list-scroll",
                item_count,
                cx.processor(move |this, range: Range<usize>, _window, cx| {
                    let lang = this.lang();
                    let mono = SharedString::new_static(typeface::MONO);
                    let dark = cx.theme().is_dark();
                    let list_active = cx.theme().list_active;
                    let list_hover = cx.theme().list_hover;
                    let primary = cx.theme().primary;
                    let chart_2 = cx.theme().chart_2;
                    let warning = cx.theme().warning;
                    let danger = cx.theme().danger;
                    let muted_fg = cx.theme().muted_foreground;

                    let visible_rows: Vec<VisibleFlowRow> = {
                        let state = this.mitm_page.read(cx);
                        let selected_id = state.selected_flow_id;
                        range
                            .filter_map(|ix| {
                                let &flow_idx = list_indices.get(ix)?;
                                let flow = state.flows.get(flow_idx)?;
                                Some(VisibleFlowRow {
                                    flow_id: flow.id,
                                    active: selected_id == Some(flow.id),
                                    method: if columns.method {
                                        flow.method.clone()
                                    } else {
                                        String::new()
                                    },
                                    status: flow.status,
                                    host: flow.host.clone(),
                                    path: flow.path.clone(),
                                    protocol: if columns.protocol {
                                        flow.protocol.clone()
                                    } else {
                                        String::new()
                                    },
                                    content_type: if columns.content_type {
                                        flow.content_type.clone()
                                    } else {
                                        String::new()
                                    },
                                    created_at: if columns.started_at {
                                        flow.created_at.clone()
                                    } else {
                                        String::new()
                                    },
                                    first_rule_group: if columns.rules {
                                        flow.matched_rules.first().map(|r| r.group.clone())
                                    } else {
                                        None
                                    },
                                    matched_rule_count: flow.matched_rules.len(),
                                    duration_ms: super::timing::total_ms(flow),
                                    capture_active: flow.diagnostics.capture_active == Some(true),
                                    res_size: flow.res_size,
                                    is_sse: flow.is_sse || flow.sse_event_count > 0,
                                    sse_count: flow.sse_event_count,
                                    is_ws: flow.is_websocket || flow.ws_frame_count > 0,
                                    ws_count: flow.ws_frame_count,
                                    is_matched: !flow.matched_rules.is_empty(),
                                })
                            })
                            .collect()
                    };

                    visible_rows
                        .into_iter()
                        .map(|row| {
                            let flow_id = row.flow_id;
                            let active = row.active;
                            let is_error = row.status >= 400 || row.status == 0;

                            div()
                                .id(SharedString::from(format!("mitm-flow-row-{flow_id}")))
                                .relative()
                                .w_full()
                                .h(px(FLOW_ROW_HEIGHT))
                                .pl(px(FLOW_LIST_PAD_LEFT))
                                .pr(px(FLOW_LIST_PAD_RIGHT))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .border_b_1()
                                .border_color(hairline.opacity(0.65))
                                .cursor_pointer()
                                .when(active, |el| el.bg(list_active))
                                .when(!active, |el| el.hover(move |h| h.bg(list_hover)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mitm_page
                                        .update(cx, |page, cx| page.select_flow(flow_id, cx));
                                }))
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(px(3.))
                                            .bg(primary),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_2()
                                        .when(columns.method, |r| {
                                            let m_color = method_color(&row.method, cx);
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::Method))
                                                    .flex_shrink_0()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(4.))
                                                            .bg(m_color.opacity(if dark {
                                                                0.18
                                                            } else {
                                                                0.10
                                                            }))
                                                            .font_family(mono.clone())
                                                            .text_size(px(10.5))
                                                            .font_semibold()
                                                            .text_color(m_color)
                                                            .child(row.method),
                                                    ),
                                            )
                                        })
                                        .when(columns.status, |r| {
                                            let s_color = status_color(row.status, cx);
                                            let status_text = if row.status > 0 {
                                                SharedString::from(row.status.to_string())
                                            } else {
                                                SharedString::from("—")
                                            };
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::Status))
                                                    .flex_shrink_0()
                                                    .font_family(mono.clone())
                                                    .font_features(appearance::tabular_nums())
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(s_color)
                                                    .child(status_text),
                                            )
                                        })
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(100.))
                                                .gap(px(2.))
                                                .child(
                                                    h_flex()
                                                        .min_w_0()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_xs()
                                                                .font_semibold()
                                                                .child(row.host),
                                                        )
                                                        .when(row.is_sse, |r| {
                                                            r.child(semantic_pill(
                                                                format!("SSE · {}", row.sse_count),
                                                                primary,
                                                                cx,
                                                            ))
                                                        })
                                                        .when(row.is_ws, |r| {
                                                            r.child(semantic_pill(
                                                                format!("WS · {}", row.ws_count),
                                                                chart_2,
                                                                cx,
                                                            ))
                                                        })
                                                        .when(
                                                            row.is_matched && !columns.rules,
                                                            |r| {
                                                                r.child(semantic_pill(
                                                                    tr(
                                                                        lang,
                                                                        "mitm.badge.rewritten",
                                                                    ),
                                                                    warning,
                                                                    cx,
                                                                ))
                                                            },
                                                        )
                                                        .when(
                                                            is_error && !row.is_sse && !row.is_ws,
                                                            |r| {
                                                                r.child(semantic_pill(
                                                                    tr(lang, "mitm.badge.error"),
                                                                    danger,
                                                                    cx,
                                                                ))
                                                            },
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .font_family(mono.clone())
                                                        .text_size(px(11.))
                                                        .text_color(muted_fg)
                                                        .child(row.path),
                                                ),
                                        )
                                        .when(columns.protocol, |r| {
                                            let proto_text = format_protocol_short(
                                                &row.protocol,
                                                row.is_ws,
                                                row.is_sse,
                                            );
                                            let proto_color = if row.is_ws {
                                                chart_2
                                            } else if row.is_sse {
                                                primary
                                            } else {
                                                muted_fg
                                            };
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::Protocol))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .truncate()
                                                    .font_family(mono.clone())
                                                    .text_size(px(11.))
                                                    .text_color(proto_color)
                                                    .child(proto_text),
                                            )
                                        })
                                        .when(columns.content_type, |r| {
                                            let ct_text =
                                                format_content_type_short(&row.content_type);
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::ContentType))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .truncate()
                                                    .font_family(mono.clone())
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(ct_text),
                                            )
                                        })
                                        .when(columns.rules, |r| {
                                            let badge = format_rules_badge(
                                                row.first_rule_group.as_deref(),
                                                row.matched_rule_count,
                                            );
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::Rules))
                                                    .flex_shrink_0()
                                                    .overflow_hidden()
                                                    .flex()
                                                    .items_center()
                                                    .child(match badge {
                                                        Some(text) => div()
                                                            .max_w_full()
                                                            .truncate()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(4.))
                                                            .bg(warning.opacity(if dark {
                                                                0.18
                                                            } else {
                                                                0.12
                                                            }))
                                                            .text_size(px(10.5))
                                                            .font_medium()
                                                            .text_color(warning)
                                                            .child(text)
                                                            .into_any_element(),
                                                        None => div()
                                                            .text_size(px(11.))
                                                            .text_color(muted_fg)
                                                            .child("—")
                                                            .into_any_element(),
                                                    }),
                                            )
                                        })
                                        .when(columns.duration, |r| {
                                            let duration_text = if row.capture_active {
                                                tr(lang, "mitm.overview.streaming").to_owned()
                                            } else {
                                                row.duration_ms
                                                    .map(format_duration_ms)
                                                    .unwrap_or_else(|| "—".into())
                                            };
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::Duration))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .text_right()
                                                    .font_family(mono.clone())
                                                    .font_features(appearance::tabular_nums())
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(duration_text),
                                            )
                                        })
                                        .when(columns.size, |r| {
                                            let size_text =
                                                crate::format::bytes(row.res_size.max(0) as u64);
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::Size))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .text_right()
                                                    .font_family(mono.clone())
                                                    .font_features(appearance::tabular_nums())
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(size_text),
                                            )
                                        })
                                        .when(columns.started_at, |r| {
                                            let started_text = SharedString::from(
                                                format_started_at(&row.created_at),
                                            );
                                            r.child(
                                                div()
                                                    .w(col_width(FlowColumn::StartedAt))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .text_right()
                                                    .font_family(mono.clone())
                                                    .font_features(appearance::tabular_nums())
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(started_text),
                                            )
                                        }),
                                )
                                .into_any_element()
                        })
                        .collect::<Vec<AnyElement>>()
                }),
            )
            .size_full()
            .track_scroll(&scroll_handle);

            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(list)
                .child(Scrollbar::vertical(&scroll_handle))
                .into_any_element()
        })
        .into_any_element()
}

fn inspected_flow(state: &MitmPageState) -> Option<(&TapFlowSummary, Option<&TapFlowDetail>)> {
    let id = state.selected_flow_id?;
    let detail = state
        .selected_detail
        .as_ref()
        .filter(|d| d.summary.id == id);
    let summary = state
        .flows
        .iter()
        .find(|flow| flow.id == id)
        .map(|flow| super::timing::latest(flow, detail))
        .or_else(|| detail.map(|d| &d.summary))?;
    Some((summary, detail))
}

fn render_inspector(
    view: &MainView,
    hairline: Hsla,
    expanded: bool,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let reads = if state.inspector_tab == InspectorTab::Overview && state.detail_error.is_none() {
        state
            .selected_flow_id
            .and_then(|id| super::reads::render_flow_reads(view, id, cx))
    } else {
        None
    };
    let state = view.mitm_page.read(cx);
    let Some((summary, detail)) = inspected_flow(state) else {
        if state.selected_flow_id.is_some() {
            if state.detail_loading {
                return div()
                    .id("mitm-inspector-loading")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "mitm.inspector.loading")),
                    )
                    .into_any_element();
            }
            if let Some(err) = state.detail_error.clone() {
                return div()
                    .id("mitm-inspector-error")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p(px(14.))
                    .child(Alert::error("mitm-located-flow-error", err))
                    .into_any_element();
            }
        }
        return div()
            .id("mitm-inspector-empty")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .px_6()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "mitm.inspector.empty")),
            )
            .into_any_element();
    };

    let detail_loading = state.detail_loading;
    let detail_error = state.detail_error.clone();
    let active_tab = state.inspector_tab;
    let is_sse = summary.is_sse || summary.sse_event_count > 0;
    let is_ws = summary.is_websocket || summary.ws_frame_count > 0;
    let full_url = format!("{}://{}{}", summary.scheme, summary.host, summary.path);
    let flow_id = summary.id;
    let mono = SharedString::new_static(typeface::MONO);

    let sub_tabs: Vec<(InspectorTab, &'static str, &'static str)> =
        InspectorTab::visible_tabs(is_sse, is_ws)
            .into_iter()
            .map(|tab| match tab {
                InspectorTab::Overview => (tab, "mitm-insp-overview", "mitm.inspector.overview"),
                InspectorTab::Timing => (tab, "mitm-insp-timing", "mitm.inspector.timing"),
                InspectorTab::RequestHeaders => {
                    (tab, "mitm-insp-req-headers", "mitm.inspector.req_headers")
                }
                InspectorTab::RequestBody => {
                    (tab, "mitm-insp-req-body", "mitm.inspector.req_body")
                }
                InspectorTab::ResponseHeaders => {
                    (tab, "mitm-insp-res-headers", "mitm.inspector.res_headers")
                }
                InspectorTab::ResponseBody => {
                    (tab, "mitm-insp-res-body", "mitm.inspector.res_body")
                }
                InspectorTab::Sse => (tab, "mitm-insp-sse", "mitm.inspector.sse"),
                InspectorTab::Ws => (tab, "mitm-insp-ws", "mitm.inspector.ws"),
            })
            .collect();

    // Timing is already present on the live summary, even if a body page fails.
    let needs_detail = active_tab != InspectorTab::Timing;
    let tab_body = if needs_detail && let Some(error) = detail_error {
        div()
            .p(px(16.))
            .child(Alert::error("mitm-detail-error", error))
            .into_any_element()
    } else if needs_detail && detail_loading && detail.is_none() {
        div()
            .p(px(16.))
            .child(crate::pages::skeleton_rows(6))
            .into_any_element()
    } else {
        match active_tab {
            InspectorTab::Overview => render_overview_tab(summary, detail, lang, reads, cx),
            InspectorTab::Timing => super::timing::render(summary, lang, cx),
            InspectorTab::RequestHeaders => {
                render_headers_tab("request", detail, summary, lang, cx)
            }
            InspectorTab::RequestBody => render_body_tab(
                "request",
                detail,
                summary,
                state.flows_ui.body_snapshot("request"),
                state.req_body_has_more,
                state.req_body_truncated,
                state.req_body_loading,
                state.req_body_decode_error.as_deref(),
                expanded,
                lang,
                cx,
            ),
            InspectorTab::ResponseHeaders => {
                render_headers_tab("response", detail, summary, lang, cx)
            }
            InspectorTab::ResponseBody => render_body_tab(
                "response",
                detail,
                summary,
                state.flows_ui.body_snapshot("response"),
                state.res_body_has_more,
                state.res_body_truncated,
                state.res_body_loading,
                state.res_body_decode_error.as_deref(),
                expanded,
                lang,
                cx,
            ),
            InspectorTab::Sse => render_sse_tab(detail, &state.flows_ui.sse_previews, lang, cx),
            InspectorTab::Ws => render_ws_tab(
                &state.ws_frames,
                state.ws_next_after_seq.is_some(),
                state.ws_loading,
                detail.is_some_and(|d| d.summary.diagnostics.ws_truncated),
                lang,
                cx,
            ),
        }
    };

    let (expand_toggle_id, expand_toggle_icon) = if expanded {
        ("mitm-inspector-collapse", CellIcon::Minimize)
    } else {
        ("mitm-inspector-expand", CellIcon::Fullscreen)
    };

    v_flex()
        .id("mitm-inspector-pane")
        .debug_selector(|| "mitm-inspector-pane".into())
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .child(
            v_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(14.))
                .py(px(10.))
                .gap_2()
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_2()
                        .child(semantic_pill(
                            summary.method.clone(),
                            method_color(&summary.method, cx),
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .font_semibold()
                                .child(selectable_text(
                                    SharedString::from(format!("mitm-insp-url-{flow_id}")),
                                    full_url,
                                )),
                        ),
                )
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
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    div()
                                        .font_family(mono)
                                        .font_semibold()
                                        .text_color(status_color(summary.status, cx))
                                        .child(if summary.status > 0 {
                                            summary.status.to_string()
                                        } else {
                                            "—".to_owned()
                                        }),
                                )
                                .child({
                                    let header_duration =
                                        if summary.diagnostics.capture_active == Some(true) {
                                            tr(lang, "mitm.overview.streaming").to_owned()
                                        } else {
                                            super::timing::total_ms(summary)
                                                .map(format_duration_ms)
                                                .unwrap_or_else(|| "—".into())
                                        };
                                    format!(
                                        "{} · {} · {}",
                                        summary.protocol,
                                        header_duration,
                                        crate::format::bytes(summary.res_size.max(0) as u64)
                                    )
                                }),
                        )
                        .child({
                            let expand_entity = cx.entity();
                            let curl_entity = cx.entity();
                            let replay_entity = cx.entity();
                            let edit_entity = cx.entity();
                            h_flex()
                                .items_center()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .debug_selector(move || expand_toggle_id.into())
                                        .child(
                                            CellButton::new(expand_toggle_id)
                                                .variant(ButtonVariant::Icon)
                                                .icon(expand_toggle_icon)
                                                .icon_size(I::SM)
                                                .on_click(move |_, _, cx| {
                                                    expand_entity.update(cx, |this, cx| {
                                                        this.mitm_page.update(cx, |page, cx| {
                                                            page.flows_ui
                                                                .toggle_inspector_expanded();
                                                            cx.notify();
                                                        });
                                                    });
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "mitm-copy-curl".into())
                                        .child(
                                            CellButton::new("mitm-copy-curl")
                                                .variant(ButtonVariant::Secondary)
                                                .size(ControlSize::Small)
                                                .leading(CellIcon::Copy)
                                                .label(tr(lang, "mitm.inspector.copy_curl"))
                                                .on_click(move |_, _, cx| {
                                                    curl_entity.update(cx, |this, cx| {
                                                        copy_flow_curl(this, flow_id, cx);
                                                    });
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "mitm-replay-flow".into())
                                        .child(
                                            CellButton::new("mitm-replay-flow")
                                                .variant(ButtonVariant::Secondary)
                                                .size(ControlSize::Small)
                                                .leading(CellIcon::RotateCw)
                                                .label(tr(lang, "mitm.inspector.replay"))
                                                .on_click(move |_, _, cx| {
                                                    replay_entity.update(cx, |this, cx| {
                                                        replay_flow(this, flow_id, cx);
                                                    });
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "mitm-edit-replay".into())
                                        .child(
                                            CellButton::new("mitm-edit-replay")
                                                .variant(ButtonVariant::Secondary)
                                                .size(ControlSize::Small)
                                                .label(tr(lang, "mitm.inspector.edit_replay"))
                                                .on_click(move |_, window, cx| {
                                                    edit_entity.update(cx, |this, cx| {
                                                        prefill_compose_from_flow(
                                                            this, flow_id, window, cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                )
                        }),
                ),
        )
        .child({
            let seg_entity = cx.entity();
            let seg_value: &'static str = sub_tabs
                .iter()
                .find(|(tab, _, _)| *tab == active_tab)
                .map(|(_, id, _)| *id)
                .unwrap_or("mitm-insp-overview");
            let seg_items: Vec<SegmentItem> = sub_tabs
                .iter()
                .map(|(_, id, label_key)| SegmentItem::new(*id, tr(lang, label_key)))
                .collect();
            let sub_tabs_copy = sub_tabs.clone();
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px_n(space::_12)
                .py_n(space::_6)
                .bg_muted(cx)
                .border_b_1()
                .border_color(hairline)
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(
                            Segmented::new("mitm-inspector-tabs", seg_items, seg_value)
                                .glass(true)
                                .full_width()
                                .on_change(move |value, _, cx| {
                                    if let Some(&(tab, _, _)) = sub_tabs_copy
                                        .iter()
                                        .find(|(_, id, _)| *id == value.as_ref())
                                    {
                                        seg_entity.update(cx, |this, cx| {
                                            this.mitm_page.update(cx, |page, cx| {
                                                page.inspector_tab = tab;
                                                if tab == InspectorTab::Ws
                                                    && page.ws_frames.is_empty()
                                                    && !page.ws_loading
                                                {
                                                    page.load_more_ws_frames(cx);
                                                }
                                                cx.notify();
                                            });
                                        });
                                    }
                                }),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .flex_row()
                                .children(sub_tabs.into_iter().map(|(_, id, _)| {
                                    div()
                                        .flex_1()
                                        .h_full()
                                        .debug_selector(move || id.into())
                                })),
                        ),
                )
        })
        .child(
            div()
                .id("mitm-inspector-body-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(tab_body),
        )
        .into_any_element()
}

fn render_overview_tab(
    summary: &TapFlowSummary,
    detail: Option<&TapFlowDetail>,
    lang: Lang,
    reads: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = SharedString::new_static(typeface::MONO);
    let mut rows: Vec<(String, String)> = vec![
        (
            tr(lang, "mitm.overview.url").to_owned(),
            format!("{}://{}{}", summary.scheme, summary.host, summary.path),
        ),
        (
            tr(lang, "mitm.overview.method").to_owned(),
            summary.method.clone(),
        ),
        (
            tr(lang, "mitm.overview.status").to_owned(),
            if summary.status > 0 {
                summary.status.to_string()
            } else {
                "—".to_owned()
            },
        ),
        (
            tr(lang, "mitm.overview.protocol").to_owned(),
            summary.protocol.clone(),
        ),
    ];
    if let Some(detail) = detail
        && let Some(upstream) = detail.upstream_protocol.as_deref()
        && !upstream.is_empty()
    {
        rows.push((
            tr(lang, "mitm.overview.upstream_protocol").to_owned(),
            upstream.to_owned(),
        ));
    }
    let diagnostics = &summary.diagnostics;
    let timing = diagnostics.timing.as_ref();
    let progress = diagnostics.stream_progress.as_ref();
    for (key, time) in [
        (
            "mitm.overview.upstream_headers",
            timing.and_then(|t| t.upstream_headers_at_ms),
        ),
        ("mitm.overview.headers_timing", diagnostics.headers_ms),
        (
            "mitm.overview.first_byte",
            timing.and_then(|t| t.first_body_byte_ms),
        ),
        (
            "mitm.overview.first_write",
            timing.and_then(|t| t.first_downstream_write_at_ms),
        ),
        (
            "mitm.overview.first_flush",
            timing.and_then(|t| t.first_downstream_flush_at_ms),
        ),
        (
            "mitm.overview.first_comment",
            progress.and_then(|p| p.first_sse_comment_ms),
        ),
        (
            "mitm.overview.first_event",
            progress.and_then(|p| p.first_sse_event_ms),
        ),
        (
            "mitm.overview.last_activity",
            progress.and_then(|p| p.last_activity_ms),
        ),
    ] {
        if let Some(ms) = time {
            rows.push((tr(lang, key).to_owned(), format!("+{ms} ms")));
        }
    }
    if let Some(delay) = timing.and_then(|t| t.rule_delay_ms) {
        rows.push((
            tr(lang, "mitm.overview.rule_delay").to_owned(),
            format!("{delay} ms"),
        ));
    }
    if let Some(progress) = progress
        && (summary.is_sse || progress.sse_comment_count > 0)
    {
        rows.push((
            tr(lang, "mitm.overview.comments").to_owned(),
            progress.sse_comment_count.to_string(),
        ));
    }
    rows.push((
        tr(lang, "mitm.overview.total_duration").to_owned(),
        if diagnostics.capture_active == Some(true) {
            tr(lang, "mitm.overview.streaming").to_owned()
        } else {
            super::timing::total_ms(summary)
                .map(format_duration_ms)
                .unwrap_or_else(|| "—".into())
        },
    ));
    rows.push((
        tr(lang, "mitm.overview.content_type").to_owned(),
        if summary.content_type.is_empty() {
            "—".to_owned()
        } else {
            summary.content_type.clone()
        },
    ));
    rows.push((
        tr(lang, "mitm.overview.sizes").to_owned(),
        format!(
            "↑ {} · ↓ {}",
            crate::format::bytes(summary.req_size.max(0) as u64),
            crate::format::bytes(summary.res_size.max(0) as u64)
        ),
    ));
    if !summary.created_at.trim().is_empty() {
        rows.push((
            tr(lang, "mitm.overview.created_at").to_owned(),
            format_created_at_local(&summary.created_at),
        ));
    }

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_3()
        .when_some(detail.and_then(|d| d.error.clone()), |col, err| {
            col.child(Alert::error("mitm-flow-error", err))
        })
        .when_some(reads, |col, reads| col.child(reads))
        .child(
            v_flex()
                .w_full()
                .children(rows.into_iter().enumerate().map(|(idx, (k, v))| {
                    h_flex()
                        .w_full()
                        .py(px(6.))
                        .gap_3()
                        .items_start()
                        .border_b_1()
                        .border_color(hairline.opacity(0.6))
                        .child(
                            div()
                                .w(px(124.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(k),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .child(selectable_text(
                                    SharedString::from(format!("mitm-ov-{}-{}", summary.id, idx)),
                                    v,
                                )),
                        )
                })),
        )
        .when(!summary.matched_rules.is_empty(), |col| {
            col.child(
                v_flex()
                    .gap_1p5()
                    .pt_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(tr(lang, "mitm.overview.matched_rules")),
                    )
                    .children(summary.matched_rules.iter().map(|hit| {
                        h_flex()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(cx.theme().muted)
                            .border_1()
                            .border_color(hairline.opacity(0.7))
                            .gap_2()
                            .items_center()
                            .child(semantic_pill(hit.group.clone(), cx.theme().warning, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .child(hit.action.clone()),
                            )
                    })),
            )
        })
        .into_any_element()
}

fn copy_cached_body(
    view: &mut MainView,
    side: &'static str,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let text = {
        let page = view.mitm_page.read(cx);
        let cached = page.flows_ui.full_body_for_copy(side);
        if !cached.is_empty() {
            cached.to_string()
        } else if side == "request" {
            page.req_body_text.clone()
        } else {
            page.res_body_text.clone()
        }
    };
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    window.push_notification(Notification::success(tr(view.lang(), "common.copied")), cx);
}

fn render_headers_tab(
    side: &'static str,
    detail: Option<&TapFlowDetail>,
    summary: &TapFlowSummary,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = SharedString::new_static(typeface::MONO);
    let (headers, trailers) = match detail {
        Some(detail) if side == "request" => (&detail.request_headers, &detail.request_trailers),
        Some(detail) => (&detail.response_headers, &detail.response_trailers),
        None => {
            return div()
                .p(px(14.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "mitm.inspector.loading"))
                .into_any_element();
        }
    };

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_3()
        .child(render_headers_table(
            headers,
            &format!("mitm-hdr-{side}-{}", summary.id),
            hairline,
            &mono,
            lang,
            cx,
        ))
        .when(!trailers.is_empty(), |col| {
            col.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(tr(lang, "mitm.inspector.trailers")),
                    )
                    .child(render_headers_table(
                        trailers,
                        &format!("mitm-trl-{side}-{}", summary.id),
                        hairline,
                        &mono,
                        lang,
                        cx,
                    )),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_body_tab(
    side: &'static str,
    detail: Option<&TapFlowDetail>,
    summary: &TapFlowSummary,
    snapshot: BodyRenderSnapshot,
    has_more: bool,
    truncated: bool,
    loading: bool,
    decode_error: Option<&str>,
    expanded: bool,
    lang: Lang,
    cx: &Context<MainView>,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = SharedString::new_static(typeface::MONO);
    let dark = cx.theme().is_dark();
    let (captured_size, body_ref_truncated) = match detail {
        Some(detail) if side == "request" => (
            detail.request_body.captured_size,
            detail.request_body.truncated,
        ),
        Some(detail) => (
            detail.response_body.captured_size,
            detail.response_body.truncated,
        ),
        None => {
            return div()
                .p(px(14.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "mitm.inspector.loading"))
                .into_any_element();
        }
    };

    let has_body = snapshot.total_formatted_bytes > 0;
    let total_bytes = (captured_size.max(0) as usize).max(snapshot.total_formatted_bytes);
    let is_preview_truncated =
        snapshot.preview_truncated || has_more || truncated || body_ref_truncated;
    let preview_truncated_locally = snapshot.preview_truncated;
    let page_count = snapshot.page_count.max(1);
    let current_page = snapshot.current_page;

    let (display_text, display_element_id) = if expanded {
        (
            snapshot.current_page_text.clone(),
            SharedString::from(format!(
                "mitm-body-page-{side}-{}-{}-{}",
                summary.id, current_page, snapshot.current_page_bytes
            )),
        )
    } else {
        (
            snapshot.preview.clone(),
            SharedString::from(format!(
                "mitm-body-prev-{side}-{}-{}",
                summary.id, snapshot.preview_bytes
            )),
        )
    };

    let show_split_truncation_banner = !expanded && has_body && is_preview_truncated;
    let show_full_pagination_bar = expanded
        && has_body
        && (snapshot.page_count > 1 || has_more || snapshot.pretty_print_skipped);
    let show_body_meta = has_body || total_bytes > 0 || is_preview_truncated;

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_2()
        .child(
            v_flex()
                .w_full()
                .gap_1p5()
                .when(show_body_meta, |col| {
                    col.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .when(total_bytes > 0, |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(crate::format::bytes(total_bytes as u64)),
                                        )
                                    })
                                    .when(is_preview_truncated, |row| {
                                        row.child(semantic_pill(
                                            tr(lang, "mitm.inspector.truncated"),
                                            cx.theme().warning,
                                            cx,
                                        ))
                                    })
                                    .when(snapshot.pretty_print_skipped, |row| {
                                        row.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(tr(lang, "mitm.inspector.pretty_skipped")),
                                        )
                                    }),
                            )
                            .when(has_body, |row| {
                                let copy_entity = cx.entity();
                                row.child(
                                    CellButton::new(SharedString::from(format!(
                                        "mitm-copy-body-{side}"
                                    )))
                                    .variant(ButtonVariant::Ghost)
                                    .size(ControlSize::Small)
                                    .leading(CellIcon::Copy)
                                    .label(tr(lang, "mitm.inspector.copy_body"))
                                    .on_click(move |_, window, cx| {
                                        copy_entity.update(cx, |this, cx| {
                                            copy_cached_body(this, side, window, cx);
                                        });
                                    }),
                                )
                            }),
                    )
                })
                .when_some(decode_error, |col, err| {
                    col.child(Alert::warning(
                        SharedString::from(format!("mitm-decode-err-{side}")),
                        err.to_owned(),
                    ))
                })
                .when(show_split_truncation_banner, |col| {
                    let banner_text = i18n::fmt(
                        lang,
                        "mitm.inspector.truncated_banner",
                        &[
                            (
                                "shown",
                                &crate::format::bytes(snapshot.preview_bytes as u64),
                            ),
                            ("total", &crate::format::bytes(total_bytes as u64)),
                        ],
                    );
                    col.child(
                        h_flex()
                            .id(SharedString::from(format!("mitm-trunc-banner-{side}")))
                            .w_full()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(7.))
                            .bg(cx.theme().warning.opacity(if dark { 0.14 } else { 0.10 }))
                            .border_1()
                            .border_color(cx.theme().warning.opacity(0.35))
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(banner_text),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child({
                                        let expand_entity = cx.entity();
                                        CellButton::new(SharedString::from(format!(
                                            "mitm-banner-expand-{side}"
                                        )))
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .leading(CellIcon::Fullscreen)
                                        .label(tr(lang, "mitm.inspector.expand_view_body"))
                                        .on_click(move |_, _, cx| {
                                            expand_entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.flows_ui.set_inspector_expanded(true);
                                                    cx.notify();
                                                });
                                            });
                                        })
                                    })
                                    .when(preview_truncated_locally || has_more, |row| {
                                        row.child(
                                            Button::new(SharedString::from(format!(
                                                "mitm-banner-load-more-{side}"
                                            )))
                                            .outline()
                                            .xsmall()
                                            .loading(loading)
                                            .disabled(loading)
                                            .when(!loading, |btn| btn.cursor_pointer())
                                            .label(tr(lang, "mitm.inspector.load_more"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    if preview_truncated_locally {
                                                        page.flows_ui.expand_inline_preview(side);
                                                        cx.notify();
                                                    } else {
                                                        page.load_more_body(side, cx);
                                                    }
                                                });
                                            })),
                                        )
                                    })
                                    .child({
                                        let copy_entity = cx.entity();
                                        CellButton::new(SharedString::from(format!(
                                            "mitm-banner-copy-{side}"
                                        )))
                                        .variant(ButtonVariant::Ghost)
                                        .size(ControlSize::Small)
                                        .leading(CellIcon::Copy)
                                        .label(tr(lang, "mitm.inspector.copy_body"))
                                        .on_click(move |_, window, cx| {
                                            copy_entity.update(cx, |this, cx| {
                                                copy_cached_body(this, side, window, cx);
                                            });
                                        })
                                    }),
                            ),
                    )
                })
                .when(show_full_pagination_bar, |col| {
                    let status_text = i18n::fmt(
                        lang,
                        "mitm.inspector.page_status",
                        &[
                            ("page", &(current_page + 1).to_string()),
                            ("pages", &page_count.to_string()),
                            (
                                "chunk",
                                &crate::format::bytes(snapshot.current_page_bytes as u64),
                            ),
                            (
                                "loaded",
                                &crate::format::bytes(snapshot.total_formatted_bytes as u64),
                            ),
                            ("total", &crate::format::bytes(total_bytes as u64)),
                        ],
                    );
                    col.child(
                        h_flex()
                            .id(SharedString::from(format!("mitm-body-pager-{side}")))
                            .w_full()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(7.))
                            .bg(cx.theme().group_box)
                            .border_1()
                            .border_color(hairline.opacity(0.8))
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(status_text),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child({
                                        let prev_entity = cx.entity();
                                        CellButton::new(SharedString::from(format!(
                                            "mitm-body-prev-{side}"
                                        )))
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .disabled(current_page == 0)
                                        .leading(CellIcon::Back)
                                        .label(tr(lang, "mitm.inspector.page_prev"))
                                        .on_click(move |_, _, cx| {
                                            prev_entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.flows_ui.prev_body_page(side);
                                                    cx.notify();
                                                });
                                            });
                                        })
                                    })
                                    .child({
                                        let next_entity = cx.entity();
                                        CellButton::new(SharedString::from(format!(
                                            "mitm-body-next-{side}"
                                        )))
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .disabled(current_page + 1 >= page_count)
                                        .leading(CellIcon::ChevronRight)
                                        .label(tr(lang, "mitm.inspector.page_next"))
                                        .on_click(move |_, _, cx| {
                                            next_entity.update(cx, |this, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.flows_ui.next_body_page(side);
                                                    cx.notify();
                                                });
                                            });
                                        })
                                    })
                                    .when(has_more, |row| {
                                        row.child(
                                            Button::new(SharedString::from(format!(
                                                "mitm-body-fetch-more-{side}"
                                            )))
                                            .outline()
                                            .xsmall()
                                            .loading(loading)
                                            .disabled(loading)
                                            .when(!loading, |btn| btn.cursor_pointer())
                                            .label(tr(lang, "mitm.inspector.load_more"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.mitm_page.update(cx, |page, cx| {
                                                    page.load_more_body(side, cx)
                                                });
                                            })),
                                        )
                                    }),
                            ),
                    )
                })
                .child(if !has_body {
                    div()
                        .p(px(10.))
                        .rounded(px(7.))
                        .bg(cx.theme().muted)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "mitm.inspector.no_body"))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .p(px(10.))
                        .rounded(px(7.))
                        .bg(cx.theme().muted)
                        .border_1()
                        .border_color(hairline.opacity(0.65))
                        .font_family(mono)
                        .text_size(px(11.5))
                        .child(selectable_text(display_element_id, display_text))
                        .into_any_element()
                })
                .when(expanded && snapshot.page_count > 1, |col| {
                    col.child(
                        h_flex()
                            .pt_1()
                            .items_center()
                            .justify_end()
                            .gap_1p5()
                            .child({
                                let prev_entity = cx.entity();
                                CellButton::new(SharedString::from(format!(
                                    "mitm-body-prev-bottom-{side}"
                                )))
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .disabled(current_page == 0)
                                .leading(CellIcon::Back)
                                .label(tr(lang, "mitm.inspector.page_prev"))
                                .on_click(move |_, _, cx| {
                                    prev_entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.flows_ui.prev_body_page(side);
                                            cx.notify();
                                        });
                                    });
                                })
                            })
                            .child({
                                let next_entity = cx.entity();
                                CellButton::new(SharedString::from(format!(
                                    "mitm-body-next-bottom-{side}"
                                )))
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .disabled(current_page + 1 >= page_count)
                                .leading(CellIcon::ChevronRight)
                                .label(tr(lang, "mitm.inspector.page_next"))
                                .on_click(move |_, _, cx| {
                                    next_entity.update(cx, |this, cx| {
                                        this.mitm_page.update(cx, |page, cx| {
                                            page.flows_ui.next_body_page(side);
                                            cx.notify();
                                        });
                                    });
                                })
                            }),
                    )
                })
                .when(!expanded && has_more, |col| {
                    col.child(
                        h_flex().pt_1().child(
                            Button::new(SharedString::from(format!("mitm-load-more-{side}")))
                                .outline()
                                .small()
                                .loading(loading)
                                .disabled(loading)
                                .when(!loading, |btn| btn.cursor_pointer())
                                .label(tr(lang, "mitm.inspector.load_more"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mitm_page
                                        .update(cx, |page, cx| page.load_more_body(side, cx));
                                })),
                        ),
                    )
                }),
        )
        .into_any_element()
}

fn render_headers_table(
    headers: &BTreeMap<String, Vec<String>>,
    id_prefix: &str,
    hairline: Hsla,
    mono: &SharedString,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    if headers.is_empty() {
        return div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.inspector.no_headers"))
            .into_any_element();
    }
    let mut rows = Vec::new();
    for (idx, (key, values)) in headers.iter().enumerate() {
        let joined = values.join(", ");
        rows.push(
            h_flex()
                .w_full()
                .py(px(4.))
                .gap_2()
                .items_start()
                .border_b_1()
                .border_color(hairline.opacity(0.55))
                .font_family(mono.clone())
                .text_size(px(11.5))
                .child(
                    div()
                        .w(px(140.))
                        .flex_shrink_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(key.clone()),
                )
                .child(div().flex_1().min_w_0().child(selectable_text(
                    SharedString::from(format!("{id_prefix}-{idx}")),
                    joined,
                ))),
        );
    }
    v_flex().w_full().children(rows).into_any_element()
}

fn render_sse_tab(
    detail: Option<&TapFlowDetail>,
    previews: &VecDeque<SsePreview>,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = SharedString::new_static(typeface::MONO);
    let Some(detail) = detail else {
        return div()
            .p(px(14.))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.inspector.loading"))
            .into_any_element();
    };

    if detail.sse_events.is_empty() {
        return div()
            .p(px(14.))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.sse.empty"))
            .into_any_element();
    }

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_2()
        .when(detail.summary.diagnostics.sse_truncated, |col| {
            col.child(Alert::info(
                "mitm-sse-truncated",
                tr(lang, "mitm.sse.truncated_notice"),
            ))
        })
        .children(detail.sse_events.iter().enumerate().map(|(idx, ev)| {
            // A fetched historical snapshot can exceed the live queue bound.
            let formatted = previews
                .get(idx)
                .cloned()
                .unwrap_or_else(|| SsePreview::new(&ev.data));
            let event_name = if ev.event.is_empty() {
                "message"
            } else {
                ev.event.as_str()
            };
            v_flex()
                .w_full()
                .p(px(10.))
                .rounded(px(7.))
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(hairline.opacity(0.75))
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .child(format!("+{} ms", ev.offset_ms)),
                                )
                                .child(semantic_pill(event_name.to_owned(), cx.theme().primary, cx))
                                .when_some(ev.id.clone(), |row, id| {
                                    row.child(
                                        div().font_family(mono.clone()).child(format!("id: {id}")),
                                    )
                                }),
                        )
                        .when(ev.truncated || formatted.truncated, |row| {
                            row.child(semantic_pill(
                                tr(lang, "mitm.inspector.truncated"),
                                cx.theme().warning,
                                cx,
                            ))
                        }),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(11.5))
                        .child(selectable_text(
                            SharedString::from(format!("mitm-sse-ev-{}-{idx}", detail.summary.id)),
                            formatted.text,
                        )),
                )
        }))
        .into_any_element()
}

fn render_ws_tab(
    frames: &[crate::tap::TapWsFrame],
    has_more: bool,
    loading: bool,
    truncated: bool,
    lang: Lang,
    cx: &Context<MainView>,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = SharedString::new_static(typeface::MONO);

    if frames.is_empty() && !loading {
        return div()
            .p(px(14.))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.ws.empty"))
            .into_any_element();
    }

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_2()
        .when(truncated, |col| {
            col.child(Alert::info(
                "mitm-ws-truncated",
                tr(lang, "mitm.ws.truncated_notice"),
            ))
        })
        .children(frames.iter().map(|frame| {
            let is_send = frame.direction.eq_ignore_ascii_case("send")
                || frame.direction.eq_ignore_ascii_case("outbound")
                || frame.direction.eq_ignore_ascii_case("client");
            let dir_label = if is_send {
                tr(lang, "mitm.ws.dir_send")
            } else {
                tr(lang, "mitm.ws.dir_recv")
            };
            let dir_color = if is_send {
                cx.theme().chart_2
            } else {
                cx.theme().primary
            };
            v_flex()
                .w_full()
                .p(px(9.))
                .rounded(px(7.))
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(hairline.opacity(0.75))
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .child(format!("#{}", frame.seq)),
                                )
                                .child(semantic_pill(dir_label, dir_color, cx))
                                .child(div().font_family(mono.clone()).child(frame.opcode.clone())),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .font_family(mono.clone())
                                .child(format!("+{} ms", frame.offset_ms))
                                .child(crate::format::bytes(frame.size.max(0) as u64)),
                        ),
                )
                .when(!frame.payload_preview.is_empty(), |card| {
                    card.child(div().font_family(mono.clone()).text_size(px(11.5)).child(
                        selectable_text(
                            SharedString::from(format!("mitm-ws-frame-{}", frame.seq)),
                            frame.payload_preview.clone(),
                        ),
                    ))
                })
        }))
        .when(has_more, |col| {
            col.child(
                h_flex().pt_1().child(
                    Button::new("mitm-ws-load-more")
                        .outline()
                        .small()
                        .loading(loading)
                        .disabled(loading)
                        .when(!loading, |btn| btn.cursor_pointer())
                        .label(tr(lang, "mitm.ws.load_more"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mitm_page
                                .update(cx, |page, cx| page.load_more_ws_frames(cx));
                        })),
                ),
            )
        })
        .into_any_element()
}

fn copy_flow_curl(view: &mut MainView, flow_id: i64, cx: &mut Context<MainView>) {
    let Some(Ok(client)) = view.mitm_page.read(cx).current_client() else {
        return;
    };
    let lang = view.lang();
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.get_curl(flow_id) })
            .await;
        let _ = view.update_in(cx, |_, window, cx| match result {
            Ok(curl) => {
                cx.write_to_clipboard(ClipboardItem::new_string(curl));
                window.push_notification(
                    Notification::success(tr(lang, "mitm.toast.curl_copied")),
                    cx,
                );
            }
            Err(error) => {
                window.push_notification(Notification::error(error.message), cx);
            }
        });
    })
    .detach();
}

fn replay_flow(view: &mut MainView, flow_id: i64, cx: &mut Context<MainView>) {
    let page = view.mitm_page.read(cx);
    let Some((summary, detail)) = inspected_flow(page).filter(|(s, _)| s.id == flow_id) else {
        return;
    };
    let Some(Ok(client)) = page.current_client() else {
        return;
    };
    let lang = view.lang();
    let request = TapComposeRequest {
        url: format!("{}://{}{}", summary.scheme, summary.host, summary.path),
        method: Some(summary.method.clone()),
        headers: detail.map(|d| d.request_headers.clone()),
        body: (!page.req_body_text.is_empty()).then(|| page.req_body_text.clone()),
    };
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.compose(&request) })
            .await;
        let _ = view.update_in(cx, |_, window, cx| match result {
            Ok(_) => {
                window
                    .push_notification(Notification::success(tr(lang, "mitm.toast.replayed")), cx);
            }
            Err(error) => {
                window.push_notification(Notification::error(error.message), cx);
            }
        });
    })
    .detach();
}

fn prefill_compose_from_flow(
    view: &mut MainView,
    flow_id: i64,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let page = view.mitm_page.read(cx);
    let Some((summary, detail)) = inspected_flow(page).filter(|(s, _)| s.id == flow_id) else {
        return;
    };
    let url = format!("{}://{}{}", summary.scheme, summary.host, summary.path);
    let headers_text = detail
        .map(|d| format_headers_for_edit(&d.request_headers))
        .unwrap_or_default();
    let method = summary.method.clone();
    let body_text = page.req_body_text.clone();
    view.mitm_page.update(cx, |page, cx| {
        page.show_compose_panel = true;
        page.show_breakpoints_panel = false;
        page.compose_method
            .update(cx, |i, cx| i.set_value(method, window, cx));
        page.compose_url
            .update(cx, |i, cx| i.set_value(url, window, cx));
        page.compose_headers
            .update(cx, |i, cx| i.set_value(headers_text, window, cx));
        page.compose_body
            .update(cx, |i, cx| i.set_value(body_text, window, cx));
        cx.notify();
    });
}

fn send_compose_request(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let (client, request) = {
        let page = view.mitm_page.read(cx);
        let url = page.compose_url.read(cx).value().trim().to_owned();
        if url.is_empty() {
            window.push_notification(
                Notification::error(tr(lang, "mitm.compose.url_required")),
                cx,
            );
            return;
        }
        let Some(Ok(client)) = page.current_client() else {
            return;
        };
        let method_raw = page.compose_method.read(cx).value().trim().to_uppercase();
        let method = if method_raw.is_empty() {
            "GET".to_owned()
        } else {
            method_raw
        };
        let headers = parse_header_lines(&page.compose_headers.read(cx).value());
        let body_raw = page.compose_body.read(cx).value().to_string();
        let request = TapComposeRequest {
            url,
            method: Some(method),
            headers: (!headers.is_empty()).then_some(headers),
            body: (!body_raw.is_empty()).then_some(body_raw),
        };
        (client, request)
    };
    let expected_session = view.mitm_page.read(cx).session_gen();
    view.mitm_page.update(cx, |page, cx| {
        page.compose_busy = true;
        cx.notify();
    });
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.compose(&request) })
            .await;
        let _ = view.update_in(cx, |this, window, cx| {
            if this.mitm_page.read(cx).session_gen() != expected_session {
                return;
            }
            this.mitm_page.update(cx, |page, cx| {
                page.compose_busy = false;
                cx.notify();
            });
            match result {
                Ok(_) => {
                    window.push_notification(
                        Notification::success(tr(lang, "mitm.toast.replayed")),
                        cx,
                    );
                }
                Err(error) => {
                    window.push_notification(Notification::error(error.message), cx);
                }
            }
        });
    })
    .detach();
}

fn resume_breakpoint(
    view: &mut MainView,
    id: String,
    is_response: bool,
    body_editable: bool,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let (client, edit) = {
        let page = view.mitm_page.read(cx);
        let Some(Ok(client)) = page.current_client() else {
            return;
        };
        let method = page.bp_edit_method.read(cx).value().trim().to_owned();
        let url = page.bp_edit_url.read(cx).value().trim().to_owned();
        let status = page
            .bp_edit_status
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .ok();
        let body = body_editable.then(|| page.bp_edit_body.read(cx).value().to_string());
        let edit = TapBreakpointEdit {
            method: (!is_response && !method.is_empty()).then_some(method),
            url: (!is_response && !url.is_empty()).then_some(url),
            headers: None,
            body,
            status: is_response.then_some(status).flatten(),
        };
        (client, edit)
    };
    let expected_session = view.mitm_page.read(cx).session_gen();
    view.mitm_page.update(cx, |page, cx| {
        page.bp_busy = true;
        cx.notify();
    });
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.resume_breakpoint(&id, &edit) })
            .await;
        let _ = view.update_in(cx, |this, window, cx| {
            if this.mitm_page.read(cx).session_gen() != expected_session {
                return;
            }
            this.mitm_page.update(cx, |page, cx| {
                page.bp_busy = false;
                page.refresh_pending_breakpoints(cx);
                cx.notify();
            });
            match result {
                Ok(()) => {
                    window.push_notification(Notification::success(tr(lang, "mitm.bp.resumed")), cx)
                }
                Err(error) => window.push_notification(Notification::error(error.message), cx),
            }
        });
    })
    .detach();
}

fn abort_breakpoint(view: &mut MainView, id: String, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let (client, expected_session) = {
        let page = view.mitm_page.read(cx);
        let Some(Ok(client)) = page.current_client() else {
            return;
        };
        (client, page.session_gen())
    };
    view.mitm_page.update(cx, |page, cx| {
        page.bp_busy = true;
        cx.notify();
    });
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.abort_breakpoint(&id) })
            .await;
        let _ = view.update_in(cx, |this, window, cx| {
            if this.mitm_page.read(cx).session_gen() != expected_session {
                return;
            }
            this.mitm_page.update(cx, |page, cx| {
                page.bp_busy = false;
                page.refresh_pending_breakpoints(cx);
                cx.notify();
            });
            match result {
                Ok(()) => {
                    window.push_notification(Notification::info(tr(lang, "mitm.bp.aborted")), cx)
                }
                Err(error) => window.push_notification(Notification::error(error.message), cx),
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod cache_tests {
    use super::{FlowsUiState, TapFlowDetail, TapSseEvent};

    #[test]
    fn sse_preview_queue_tracks_head_eviction_and_detail_replacement() {
        let mut ui = FlowsUiState::default();
        let event = |data: &str| TapSseEvent {
            data: data.into(),
            id: Some("repeated".into()),
            ..Default::default()
        };
        let mut detail = TapFlowDetail {
            sse_events: vec![event("first"), event("second")],
            ..Default::default()
        };
        ui.sync_sse_previews(&detail);
        ui.append_sse_events(
            &mut detail,
            vec![event("third"); super::super::MAX_LIVE_SSE_EVENTS - 1],
        );
        assert_eq!(ui.sse_previews.len(), 1);
        assert!(detail.summary.diagnostics.sse_truncated);
        ui.sync_sse_previews(&detail);
        assert_eq!(ui.sse_previews[0].text.as_ref(), "second");
        assert_eq!(ui.sse_previews[1].text.as_ref(), "third");
        ui.reset_body_caches();
        detail.sse_events = vec![event("other")];
        ui.sync_sse_previews(&detail);
        assert_eq!(ui.sse_previews.len(), 1);
        assert_eq!(ui.sse_previews[0].text.as_ref(), "other");
    }
}
