mod layout;
pub use layout::LogLayout;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha, is_dark};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Empty, EmptySize,
    Icon as CellIcon, Look, Rounding, SearchField, SegmentItem, Segmented, SurfaceExt, TwExt,
    TwSurfaceExt,
};
use gpui_kit::component::{
    VirtualListScrollHandle, WindowExt as _, h_flex,
    notification::Notification,
    scroll::{Scrollbar, ScrollbarHandle as _, ScrollbarMode},
    v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::{self, metrics},
    cell_bridge::{cell_list_group, fade_text, fade_text_tail, icon_rims_x, list_rims},
    domain::LogEvent,
    i18n::{self, Lang, tr},
    ui::{Page, UiAction, UiState},
    view::MainView,
};

use super::components::{PageHeader, full_bleed_topbar};
use super::filters::{LogFilter, PreparedLogFilter, normalized_level};

pub use crate::domain::LogSource;

/// 日志行高。虚拟列表要求渲染行高与 item_sizes 逐像素一致。
const LOG_ROW_HEIGHT: f32 = 24.;
const LOG_FONT_SIZE: f32 = style::LABEL.size;
const LOG_ROW_PAD_X: f32 = metrics::PAGE_INSET;
const LOG_LINE_NUM_WIDTH: f32 = 34.;
const LOG_LEVEL_BADGE_WIDTH: f32 = 54.;
/// 行内除日志正文外的固定水平占用：左右内边距 + 行号列 + 级别胶囊列（20*2 + 34 + 54 = 128px）。
const LOG_ROW_HORIZONTAL_CHROME: f32 =
    LOG_ROW_PAD_X * 2. + LOG_LINE_NUM_WIDTH + LOG_LEVEL_BADGE_WIDTH;
/// 供 layout.rs 预留右侧文字余量，避免长行或无级别前缀的续行贴边。
const LOG_ROW_RIGHT_SLACK: f32 = 12.;
/// 滚动内容内部的底部与右侧安全留白（大于默认 16px 滚动条轨道尺寸，避免遮挡末行和行尾文字）。
const LOG_LIST_BOTTOM_PAD: f32 = 20.;
const LOG_LIST_RIGHT_PAD: f32 = 20.;
const DRAWER_ENTER_DURATION_MS: f64 = 180.0;
const DRAWER_EXIT_DURATION_MS: f64 = 140.0;
const DRAWER_WIDTH_WIDE: f32 = 312.0;
const DRAWER_WIDTH_NARROW: f32 = 240.0;
const LOGS_NARROW_BREAKPOINT: f32 = 760.0;
const SELECTABLE_RAW_LIMIT_BYTES: usize = 8192;

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_out_quad(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedLog {
    pub seq_id: u64,
    pub epoch: u64,
    pub line_number: usize,
    pub event: LogEvent,
}

impl SelectedLog {
    fn matches_row(&self, source_index: usize, log: &LogEvent, first: u64, epoch: u64) -> bool {
        self.epoch == epoch && self.seq_id == first + source_index as u64 && &self.event == log
    }

    pub(crate) fn current_line_number(&self, first: u64, epoch: u64) -> usize {
        if self.epoch == epoch && self.seq_id >= first {
            (self.seq_id - first) as usize + 1
        } else {
            self.line_number
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct DrawerFrame {
    mounted: bool,
    progress: f32,
}

pub struct LogDrawerState {
    level_counts: Option<CachedLevelCounts>,
    clock_origin: Instant,
    selected: Option<SelectedLog>,
    presented: Option<SelectedLog>,
    progress: f32,
    from_progress: f32,
    target_open: bool,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
    copied_key: Option<(u64, u64)>,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl Default for LogDrawerState {
    fn default() -> Self {
        Self {
            level_counts: None,
            clock_origin: Instant::now(),
            selected: None,
            presented: None,
            progress: 0.0,
            from_progress: 0.0,
            target_open: false,
            started_at_ms: 0.0,
            duration_ms: 0.0,
            animating: false,
            copied_key: None,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }
}

impl LogDrawerState {
    fn level_counts(
        &mut self,
        source: LogSource,
        state: &UiState,
        filter: &LogFilter,
        extra_levels: &[String],
    ) -> Rc<LevelCounts> {
        let buffer = state.logs_for(source);
        // The level pills count all levels matching the text filters.
        if let Some(cache) = &self.level_counts
            && cache.source == source
            && cache.revision == buffer.revision
            && cache.epoch == buffer.epoch
            && cache.query == filter.query
            && cache.exclude == filter.exclude
        {
            return Rc::clone(&cache.counts);
        }
        let counts = Rc::new(compute_level_counts(source, state, filter, extra_levels));
        self.level_counts = Some(CachedLevelCounts {
            source,
            revision: buffer.revision,
            epoch: buffer.epoch,
            query: filter.query.clone(),
            exclude: filter.exclude.clone(),
            counts: Rc::clone(&counts),
        });
        counts
    }

    fn now_ms(&self) -> f64 {
        #[cfg(test)]
        {
            self.clock_origin.elapsed().as_secs_f64() * 1000.0 + self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            self.clock_origin.elapsed().as_secs_f64() * 1000.0
        }
    }

    #[cfg(test)]
    pub fn is_animating(&self) -> bool {
        self.animating
    }

    #[cfg(test)]
    pub fn progress(&self) -> f32 {
        self.progress.clamp(0.0, 1.0)
    }

    #[cfg(test)]
    pub fn advance_test_time_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub fn frames_requested(&self) -> usize {
        self.frames_requested
    }

    #[cfg(test)]
    pub fn reset_frames_requested(&mut self) {
        self.frames_requested = 0;
    }

    fn frame(&self) -> DrawerFrame {
        DrawerFrame {
            mounted: self.presented.is_some() && (self.target_open || self.progress > 0.001),
            progress: self.progress.clamp(0.0, 1.0),
        }
    }

    fn selected(&self) -> Option<&SelectedLog> {
        self.selected.as_ref()
    }

    fn presented(&self) -> Option<&SelectedLog> {
        self.presented.as_ref()
    }

    fn is_copied(&self, seq_id: u64, epoch: u64) -> bool {
        self.copied_key == Some((epoch, seq_id))
    }

    fn mark_copied(&mut self, seq_id: u64, epoch: u64) {
        self.copied_key = Some((epoch, seq_id));
    }

    fn apply_target(&mut self, open: bool, now_ms: f64, reduce_motion: bool, window_active: bool) {
        if reduce_motion || !window_active {
            self.target_open = open;
            self.progress = if open { 1.0 } else { 0.0 };
            self.from_progress = self.progress;
            self.duration_ms = 0.0;
            self.animating = false;
            if !open {
                self.presented = None;
            }
            return;
        }
        if self.target_open == open {
            return;
        }
        self.target_open = open;
        if open {
            let remaining = (1.0 - self.progress).clamp(0.0, 1.0) as f64;
            if remaining <= 0.001 {
                self.progress = 1.0;
                self.from_progress = 1.0;
                self.duration_ms = 0.0;
                self.animating = false;
            } else {
                self.from_progress = self.progress;
                self.duration_ms = (DRAWER_ENTER_DURATION_MS * remaining).max(16.0);
                self.started_at_ms = now_ms;
                self.animating = true;
            }
        } else {
            let remaining = self.progress.clamp(0.0, 1.0) as f64;
            if remaining <= 0.001 {
                self.progress = 0.0;
                self.from_progress = 0.0;
                self.duration_ms = 0.0;
                self.animating = false;
                self.presented = None;
            } else {
                self.from_progress = self.progress;
                self.duration_ms = (DRAWER_EXIT_DURATION_MS * remaining).max(16.0);
                self.started_at_ms = now_ms;
                self.animating = true;
            }
        }
    }

    fn sample(&mut self, now_ms: f64, reduce_motion: bool, window_active: bool) -> bool {
        if reduce_motion || !window_active {
            self.progress = if self.target_open { 1.0 } else { 0.0 };
            self.from_progress = self.progress;
            self.animating = false;
            if !self.target_open {
                self.presented = None;
            }
            return false;
        }
        if !self.animating {
            return false;
        }
        let elapsed = (now_ms - self.started_at_ms).max(0.0);
        let t = if self.duration_ms <= 0.0 {
            1.0
        } else {
            (elapsed / self.duration_ms).clamp(0.0, 1.0) as f32
        };
        if t >= 1.0 {
            self.progress = if self.target_open { 1.0 } else { 0.0 };
            self.from_progress = self.progress;
            self.animating = false;
            if !self.target_open {
                self.presented = None;
            }
            return false;
        }
        let eased = if self.target_open {
            ease_out_cubic(t)
        } else {
            ease_out_quad(t)
        };
        let target = if self.target_open { 1.0 } else { 0.0 };
        self.progress = self.from_progress + (target - self.from_progress) * eased;
        true
    }

    pub fn begin_frame(&mut self, window: &Window, cx: &App) {
        let now_ms = self.now_ms();
        let active = self.sample(now_ms, cx.reduce_motion(), window.is_window_active());
        if active {
            #[cfg(test)]
            {
                self.frames_requested += 1;
            }
            window.request_animation_frame();
        }
    }

    fn toggle_row(&mut self, row: SelectedLog, window: &Window, cx: &App) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let window_active = window.is_window_active();
        self.sample(now_ms, reduce_motion, window_active);
        let same_row = self.selected.as_ref().is_some_and(|current| {
            current.epoch == row.epoch && current.seq_id == row.seq_id && current.event == row.event
        });
        self.copied_key = None;
        if same_row {
            self.selected = None;
            self.apply_target(false, now_ms, reduce_motion, window_active);
        } else {
            self.selected = Some(row.clone());
            self.presented = Some(row);
            self.apply_target(true, now_ms, reduce_motion, window_active);
        }
    }

    fn close(&mut self, window: &Window, cx: &App) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        let window_active = window.is_window_active();
        self.sample(now_ms, reduce_motion, window_active);
        self.selected = None;
        self.copied_key = None;
        self.apply_target(false, now_ms, reduce_motion, window_active);
    }

    pub fn settle_inactive(&mut self) -> bool {
        if !self.animating {
            return false;
        }
        self.progress = if self.target_open { 1.0 } else { 0.0 };
        self.from_progress = self.progress;
        self.animating = false;
        if !self.target_open {
            self.presented = None;
        }
        true
    }

    pub fn reset_closed(&mut self) -> bool {
        let had = self.selected.is_some()
            || self.presented.is_some()
            || self.target_open
            || self.progress > 0.001
            || self.animating
            || self.copied_key.is_some();
        self.selected = None;
        self.presented = None;
        self.progress = 0.0;
        self.from_progress = 0.0;
        self.target_open = false;
        self.duration_ms = 0.0;
        self.animating = false;
        self.copied_key = None;
        had
    }
}

struct CachedLevelCounts {
    source: LogSource,
    revision: u64,
    epoch: u64,
    query: String,
    exclude: String,
    counts: Rc<LevelCounts>,
}

struct LevelCounts {
    all: usize,
    problems: usize,
    error: usize,
    warning: usize,
    info: usize,
    debug: usize,
    extras: HashMap<String, usize>,
}

fn accumulate_level_count(
    counts: &mut LevelCounts,
    log: &LogEvent,
    prepared: &PreparedLogFilter<'_>,
) {
    if !prepared.matches(log) {
        return;
    }
    counts.all += 1;
    let level = normalized_level(&log.level);
    match level.as_ref() {
        "error" => {
            counts.error += 1;
            counts.problems += 1;
        }
        "warning" => {
            counts.warning += 1;
            counts.problems += 1;
        }
        "info" => counts.info += 1,
        "debug" => counts.debug += 1,
        "fatal" | "panic" => {
            counts.problems += 1;
            *counts.extras.entry(level.into_owned()).or_insert(0) += 1;
        }
        _ => {
            *counts.extras.entry(level.into_owned()).or_insert(0) += 1;
        }
    }
}

fn compute_level_counts(
    source: LogSource,
    state: &UiState,
    filter: &LogFilter,
    extra_levels: &[String],
) -> LevelCounts {
    let mut counts = LevelCounts {
        all: 0,
        problems: 0,
        error: 0,
        warning: 0,
        info: 0,
        debug: 0,
        extras: HashMap::with_capacity(extra_levels.len()),
    };
    let text_filter = LogFilter {
        query: filter.query.clone(),
        exclude: filter.exclude.clone(),
        level: None,
    };
    let prepared = text_filter.prepare();
    for log in &state.logs_for(source).entries {
        accumulate_level_count(&mut counts, log, &prepared);
    }
    counts
}

#[derive(Default)]
struct LogMetadata {
    module: Option<String>,
    target: Option<String>,
    route: Option<String>,
}

fn extract_log_metadata(payload: &str) -> LogMetadata {
    let first_line = payload.lines().next().unwrap_or("").trim();
    if first_line.is_empty() {
        return LogMetadata::default();
    }
    let module = extract_leading_module_tag(first_line);
    let target = extract_target_address(first_line);
    let route = extract_route_target(first_line);
    LogMetadata {
        module,
        target,
        route,
    }
}

fn extract_leading_module_tag(line: &str) -> Option<String> {
    let rest = line.strip_prefix('[')?;
    let end = rest.find(']')?;
    let tag = &rest[..end];
    if tag.is_empty() || tag.len() > 24 {
        return None;
    }
    if tag
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/'))
    {
        Some(tag.to_owned())
    } else {
        None
    }
}

fn extract_target_address(line: &str) -> Option<String> {
    if let Some((_, after_arrow)) = line.split_once(" --> ") {
        let candidate = after_arrow
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches([',', ';', ')', ']']);
        if (3..=255).contains(&candidate.len())
            && (candidate.contains('.') || candidate.contains(':'))
            && !candidate.chars().any(char::is_control)
        {
            return Some(candidate.to_owned());
        }
    }
    for scheme in ["https://", "http://", "wss://", "ws://"] {
        if let Some(pos) = line.find(scheme) {
            let tail = &line[pos..];
            let end = tail
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | ')' | ']' | ','))
                .unwrap_or(tail.len());
            let url = &tail[..end];
            if url.len() > scheme.len() && url.len() <= 255 {
                return Some(url.to_owned());
            }
        }
    }
    None
}

fn extract_route_target(line: &str) -> Option<String> {
    let (_, after_using) = line.split_once(" using ")?;
    let route = after_using.trim().trim_end_matches([',', ';']);
    if !route.is_empty() && route.len() <= 80 && !route.contains('\n') {
        Some(route.to_owned())
    } else {
        None
    }
}

fn display_text(row: &LogEvent) -> String {
    // Preserve physical lines, with identical text for measuring and copying.
    let payload = &row.payload;
    if !payload.contains(['\r', '\t']) && !row.level.contains(['\r', '\t']) {
        return format!("[{}] {payload}", row.level);
    }
    let mut out = String::with_capacity(row.level.len() + payload.len() + 3);
    out.push('[');
    append_normalized(&mut out, &row.level);
    out.push_str("] ");
    append_normalized(&mut out, payload);
    out
}

fn display_payload(row: &LogEvent) -> String {
    display_payload_str(&row.payload)
}

pub(super) fn display_payload_str(payload: &str) -> String {
    if !payload.contains(['\r', '\t']) {
        return payload.to_owned();
    }
    let mut out = String::with_capacity(payload.len());
    append_normalized(&mut out, payload);
    out
}

fn append_normalized(out: &mut String, text: &str) {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\t' => out.push_str("    "),
            _ => out.push(ch),
        }
    }
}

fn level_badge_variant(level: &str) -> BadgeVariant {
    match normalized_level(level).as_ref() {
        "error" | "fatal" | "panic" => BadgeVariant::Danger,
        "warning" => BadgeVariant::Warning,
        "info" => BadgeVariant::Info,
        _ => BadgeVariant::Secondary,
    }
}

fn level_badge_label(level: &str) -> String {
    match normalized_level(level).as_ref() {
        "error" => "ERROR".into(),
        "warning" => "WARN".into(),
        "info" => "INFO".into(),
        "debug" => "DEBUG".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn render_level_badge(level: &str) -> impl IntoElement {
    Badge::new(level_badge_label(level)).variant(level_badge_variant(level))
}

/// Outer progressive blur overlay for the virtualized log stream: mounted ONCE so 10,000-line
/// scrolling keeps zero per-row blur allocations.
struct LogViewportEdges {
    child: AnyElement,
    handle: VirtualListScrollHandle,
    tone: Hsla,
}

impl IntoElement for LogViewportEdges {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LogViewportEdges {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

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
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        let offset = self.handle.offset();
        let content = self.handle.content_size();
        let view_size = self.handle.bounds().size;
        let scrolled_y = (-f32::from(offset.y)).max(0.0);
        let rest_y =
            (f32::from(content.height) - f32::from(view_size.height) - scrolled_y).max(0.0);
        let scrolled_x = (-f32::from(offset.x)).max(0.0);
        let rest_x =
            (f32::from(content.width) - f32::from(view_size.width) - scrolled_x).max(0.0);
        let mut overlay = div()
            .size_full()
            .child(list_rims(self.tone, scrolled_y, rest_y, cx))
            .child(icon_rims_x(self.tone, scrolled_x, rest_x, cx))
            .into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}

/// Live-prepaint progressive blur overlay for the log detail drawer scroll area.
struct LogDetailScrollEdges {
    child: AnyElement,
    handle: ScrollHandle,
    tone: Hsla,
}

impl IntoElement for LogDetailScrollEdges {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LogDetailScrollEdges {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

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
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        let above = (-f32::from(self.handle.offset().y)).max(0.0);
        let max = f32::from(self.handle.max_offset().y).max(0.0);
        let rest = (max - above).max(0.0);
        let mut overlay = div()
            .size_full()
            .child(list_rims(self.tone, above, rest, cx))
            .into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}

fn render_log_row(
    source_index: usize,
    row: &LogEvent,
    dimensions: Size<Pixels>,
    first: u64,
    epoch: u64,
    selected_log: Option<&SelectedLog>,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let dark = is_dark(cx);
    let hairline = ink(c::HAIRLINE_SUBTLE, cx);
    let selected =
        selected_log.is_some_and(|item| item.matches_row(source_index, row, first, epoch));
    let norm_level = normalized_level(&row.level);
    let is_error = matches!(norm_level.as_ref(), "error" | "fatal" | "panic");
    let is_warning = norm_level.as_ref() == "warning";

    let left_bar = if is_error {
        Some(ink(c::DESTRUCTIVE, cx))
    } else if is_warning {
        Some(ink(c::WARNING, cx))
    } else if selected {
        Some(ink(c::PRIMARY, cx))
    } else {
        None
    };

    let row_bg = if selected {
        Some(ink(c::SIDEBAR_SELECTED, cx))
    } else if is_error {
        Some(ink_alpha(c::DESTRUCTIVE, if dark { 0.08 } else { 0.04 }, cx))
    } else if is_warning {
        Some(ink_alpha(c::WARNING, if dark { 0.06 } else { 0.035 }, cx))
    } else {
        None
    };

    let hover_bg = ink(c::HOVER, cx);
    let line_number = source_index + 1;
    let click_snapshot = SelectedLog {
        seq_id: first + source_index as u64,
        epoch,
        line_number,
        event: row.clone(),
    };

    div()
        .id(SharedString::from(format!("log-row-{}", source_index)))
        .debug_selector(move || format!("log-row-{source_index}"))
        .relative()
        .h(dimensions.height)
        .w(dimensions.width)
        .min_w_full()
        .flex_shrink_0()
        .cursor_pointer()
        .when_some(row_bg, |el, bg| el.bg(bg))
        .when(!selected, |el| el.hover(move |s| s.bg(hover_bg)))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.log_drawer
                .toggle_row(click_snapshot.clone(), window, cx);
            cx.notify();
        }))
        .when_some(left_bar, |el, bar_color| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(bar_color),
            )
        })
        .child(
            div()
                .absolute()
                .left(px(LOG_ROW_PAD_X))
                .right(px(LOG_ROW_PAD_X))
                .bottom_0()
                .h(px(line::HAIRLINE))
                .bg(hairline),
        )
        .child(
            h_flex()
                .items_start()
                .h_full()
                .px(px(LOG_ROW_PAD_X))
                .child(
                    div()
                        .w(px(LOG_LINE_NUM_WIDTH))
                        .h(px(LOG_ROW_HEIGHT))
                        .flex_shrink_0()
                        .pr_n(space::_6)
                        .flex()
                        .items_center()
                        .justify_start()
                        .text_left()
                        .type_style(style::CAPTION.tabular())
                        .mono()
                        .text_color(if selected {
                            ink(c::FOREGROUND, cx)
                        } else {
                            ink(c::FAINT_FOREGROUND, cx)
                        })
                        .child(line_number.to_string()),
                )
                .child(
                    div()
                        .w(px(LOG_LEVEL_BADGE_WIDTH))
                        .h(px(LOG_ROW_HEIGHT))
                        .flex_shrink_0()
                        .pr_n(space::_8)
                        .flex()
                        .items_center()
                        .child(render_level_badge(&row.level)),
                )
                .child(
                    div()
                        .debug_selector(move || format!("log-text-{source_index}"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .type_style(style::LABEL.in_line(LOG_ROW_HEIGHT))
                        .mono()
                        .text_color(ink(c::FOREGROUND, cx))
                        .child(display_payload(row)),
                ),
        )
        .into_any_element()
}

pub fn render(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let source = view.log_source;
    let buffer = view.state.logs_for(source);
    view.log_layout.sync(source, buffer, window, cx);
    let lang = view.lang();
    let hairline = ink(c::HAIRLINE, cx);

    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width =
        (f32::from(window.bounds().size.width) - sidebar_width - chrome_inset).max(0.);
    let narrow = content_width < LOGS_NARROW_BREAKPOINT;

    // Retain only indices; clone/format payloads only for the visible range.
    let (rows, item_sizes) = view.log_layout.filtered(buffer, &view.filters.logs);
    let total_count = buffer.entries.len();
    let level_counts = view.log_drawer.level_counts(
        source,
        &view.state,
        &view.filters.logs,
        view.log_layout.extra_levels(),
    );

    let drawer_frame = view.log_drawer.frame();
    let drawer_target_width = if narrow {
        DRAWER_WIDTH_NARROW
    } else {
        DRAWER_WIDTH_WIDE
    };
    let drawer_visible_width = drawer_target_width * drawer_frame.progress;
    let drawer_snapshot = view.log_drawer.presented().cloned();
    let drawer_copied = drawer_snapshot
        .as_ref()
        .is_some_and(|item| view.log_drawer.is_copied(item.seq_id, item.epoch));

    let search_width = if narrow { 140. } else { 200. };
    let exclude_width = if narrow { 136. } else { 196. };

    const SOURCES: [LogSource; 3] = [LogSource::App, LogSource::Mihomo, LogSource::Tap];
    let source_key = |item: LogSource| -> &'static str {
        match item {
            LogSource::App => "app",
            LogSource::Mihomo => "mihomo",
            LogSource::Tap => "tap",
        }
    };
    let source_items: Vec<SegmentItem> = SOURCES
        .into_iter()
        .map(|item| {
            let label = match item {
                LogSource::Mihomo => tr(lang, "logs.source.mihomo"),
                LogSource::App => tr(lang, "logs.source.app"),
                LogSource::Tap => tr(lang, "logs.source.tap"),
            };
            SegmentItem::new(source_key(item), label)
        })
        .collect();
    let source_entity = cx.entity();
    let segmented_width = if narrow { 216. } else { 252. };
    let source_switcher = div()
        .id("logs-source-group")
        .debug_selector(|| "logs-source-group".into())
        .relative()
        .flex_shrink_0()
        .w(px(segmented_width))
        .child(
            Segmented::new("logs-source-segmented", source_items, source_key(source))
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let item = match value.as_ref() {
                        "app" => LogSource::App,
                        "tap" => LogSource::Tap,
                        _ => LogSource::Mihomo,
                    };
                    source_entity.update(cx, |this, cx| {
                        if this.log_source != item {
                            this.log_source = item;
                            this.log_drawer.reset_closed();
                            this.log_scroll.set_offset(point(px(0.), px(0.)));
                            if item == LogSource::Tap {
                                this.dispatch(UiAction::RefreshTapStatus, cx);
                                this.dispatch(UiAction::RefreshTapLogs, cx);
                            }
                            cx.notify();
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
                .children(SOURCES.map(|item| {
                    let id = match item {
                        LogSource::Mihomo => "logs-source-mihomo",
                        LogSource::App => "logs-source-app",
                        LogSource::Tap => "logs-source-tap",
                    };
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || id.into())
                })),
        );

    let clear_entity = cx.entity();
    let clear_logs_btn = div()
        .debug_selector(|| "logs-clear-entries".into())
        .flex_shrink_0()
        .child(
            CellButton::new("logs-clear-entries")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .leading(CellIcon::Trash)
                .label(tr(lang, "logs.clear_short"))
                .disabled(total_count == 0)
                .on_click(move |_, _, cx| {
                    clear_entity.update(cx, |this, cx| {
                        this.state.clear_logs(source);
                        if source == LogSource::Tap {
                            this.dispatch(UiAction::ClearTapLogs, cx);
                        }
                        this.log_drawer.reset_closed();
                        this.log_scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    });
                }),
        );

    let topbar = full_bleed_topbar("logs-topbar", hairline).child(
        PageHeader::new(tr(lang, "logs.title"))
            .title_suffix(source_switcher)
            .child(
                div()
                    .debug_selector(|| "logs-search".into())
                    .w(px(search_width))
                    .flex_shrink_0()
                    .child(SearchField::new(&view.filters.log_search)),
            )
            .child(
                div()
                    .debug_selector(|| "logs-exclude".into())
                    .w(px(exclude_width))
                    .flex_shrink_0()
                    .child(SearchField::new(&view.filters.log_exclude)),
            )
            .child(clear_logs_btn),
    );

    let level_band = level_filter_band(view, &level_counts, ink(c::HAIRLINE_SUBTLE, cx), cx);

    let stream_area: AnyElement = if rows.is_empty() {
        let empty_state: AnyElement = if view.filters.active(Page::Logs) {
            Empty::new(tr(lang, "filters.empty"))
                .size(EmptySize::Medium)
                .icon(CellIcon::SquareTerminal)
                .description(tr(lang, "filters.empty.desc"))
                .into_any_element()
        } else if source == LogSource::Tap && !view.state.tap_status.running && total_count == 0 {
            let nav_entity = cx.entity();
            v_flex()
                .items_center()
                .gap_n(space::_8)
                .child(
                    Empty::new(tr(lang, "logs.tap.empty.stopped.title"))
                        .size(EmptySize::Medium)
                        .icon(CellIcon::SquareTerminal)
                        .description(tr(lang, "logs.tap.empty.stopped.desc")),
                )
                .child(
                    div()
                        .debug_selector(|| "logs-open-mitm".into())
                        .child(
                            CellButton::new("logs-open-mitm")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(CellIcon::ArrowUpRight)
                                .label(tr(lang, "logs.tap.empty.open_mitm"))
                                .on_click(move |_, _, cx| {
                                    nav_entity.update(cx, |this, cx| {
                                        this.navigate(Page::Mitm, cx);
                                    });
                                }),
                        ),
                )
                .into_any_element()
        } else if source == LogSource::Tap {
            Empty::new(tr(lang, "logs.empty.title"))
                .size(EmptySize::Medium)
                .icon(CellIcon::SquareTerminal)
                .description(tr(lang, "logs.tap.empty.running"))
                .into_any_element()
        } else {
            Empty::new(tr(lang, "logs.empty.title"))
                .size(EmptySize::Medium)
                .icon(CellIcon::SquareTerminal)
                .description(if source == LogSource::App {
                    tr(lang, "logs.app.empty")
                } else {
                    tr(lang, "logs.empty.unfiltered")
                })
                .into_any_element()
        };
        div()
            .debug_selector(|| "log-viewport".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .child(empty_state)
            .into_any_element()
    } else {
        let view_entity = cx.entity();
        let row_sizes = item_sizes.clone();
        let canvas_tone = ink(c::BACKGROUND, cx);
        div()
            .debug_selector(|| "log-viewport".into())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(LogViewportEdges {
                child: v_virtual_list(
                    view_entity,
                    "log-list",
                    item_sizes,
                    move |this, range, _, cx| {
                        let selected = this.log_drawer.selected().cloned();
                        let buffer = this.state.logs_for(source);
                        let first = buffer.first_id();
                        range
                            .filter_map(|ix| {
                                let source_ix = *rows.get(ix)?;
                                let log = buffer.entries.get(source_ix)?;
                                Some(render_log_row(
                                    source_ix,
                                    log,
                                    row_sizes[ix],
                                    first,
                                    buffer.epoch,
                                    selected.as_ref(),
                                    cx,
                                ))
                            })
                            .collect()
                    },
                )
                .track_scroll(&view.log_scroll)
                .pb(px(LOG_LIST_BOTTOM_PAD))
                .pr(px(LOG_LIST_RIGHT_PAD))
                .into_any_element(),
                handle: view.log_scroll.clone(),
                tone: canvas_tone,
            })
            .child(Scrollbar::new(&view.log_scroll).mode(ScrollbarMode::Always))
            .into_any_element()
    };

    let mut body = h_flex()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(stream_area);

    if drawer_frame.mounted
        && let Some(mut item) = drawer_snapshot
    {
        item.line_number = item.current_line_number(buffer.first_id(), buffer.epoch);
        let drawer = render_detail_drawer(
            lang,
            item,
            drawer_copied,
            drawer_target_width,
            drawer_visible_width,
            drawer_frame.progress,
            narrow,
            window,
            cx,
        );
        body = body.child(drawer);
    }

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(topbar)
        .child(level_band)
        .child(body)
        .into_any_element()
}

fn level_filter_band(
    view: &MainView,
    counts: &LevelCounts,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> Div {
    let lang = view.lang();
    let current = view.filters.logs.level.as_deref();

    struct PillSpec {
        key: String,
        value: Option<String>,
        label: String,
        count: usize,
        active_variant: BadgeVariant,
        dot: bool,
    }

    let problem_variant = if counts.error > 0 || counts.warning == 0 {
        BadgeVariant::Danger
    } else {
        BadgeVariant::Warning
    };

    let mut pills = vec![
        PillSpec {
            key: "all".into(),
            value: None,
            label: tr(lang, "logs.level.all").into(),
            count: counts.all,
            active_variant: BadgeVariant::Tinted,
            dot: false,
        },
        PillSpec {
            key: "problems".into(),
            value: Some("problems".into()),
            label: tr(lang, "logs.level.problems_short").into(),
            count: counts.problems,
            active_variant: problem_variant,
            dot: true,
        },
        PillSpec {
            key: "error".into(),
            value: Some("error".into()),
            label: "ERROR".into(),
            count: counts.error,
            active_variant: BadgeVariant::Danger,
            dot: true,
        },
        PillSpec {
            key: "warning".into(),
            value: Some("warning".into()),
            label: "WARNING".into(),
            count: counts.warning,
            active_variant: BadgeVariant::Warning,
            dot: true,
        },
        PillSpec {
            key: "info".into(),
            value: Some("info".into()),
            label: "INFO".into(),
            count: counts.info,
            active_variant: BadgeVariant::Info,
            dot: true,
        },
        PillSpec {
            key: "debug".into(),
            value: Some("debug".into()),
            label: "DEBUG".into(),
            count: counts.debug,
            active_variant: BadgeVariant::Outline,
            dot: true,
        },
    ];

    for extra in view.log_layout.extra_levels() {
        pills.push(PillSpec {
            key: extra.clone(),
            value: Some(extra.clone()),
            label: extra.to_ascii_uppercase(),
            count: counts.extras.get(extra).copied().unwrap_or(0),
            active_variant: level_badge_variant(extra),
            dot: true,
        });
    }

    // Keep a vanished custom level visible until cleared.
    if let Some(selected_level) = current
        && !pills
            .iter()
            .any(|pill| pill.value.as_deref() == Some(selected_level))
    {
        pills.push(PillSpec {
            key: selected_level.to_owned(),
            value: Some(selected_level.to_owned()),
            label: selected_level.to_ascii_uppercase(),
            count: 0,
            active_variant: level_badge_variant(selected_level),
            dot: true,
        });
    }

    div()
        .debug_selector(|| "logs-filters".into())
        .w_full()
        .flex_shrink_0()
        .px_n(metrics::PAGE_INSET)
        .py_n(space::_8)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .debug_selector(|| "log-level-filter".into())
                .gap_n(space::_6)
                .flex_wrap()
                .children(pills.into_iter().map(|pill| {
                    let selected = current == pill.value.as_deref();
                    let variant = if selected {
                        pill.active_variant
                    } else {
                        BadgeVariant::Secondary
                    };
                    let next_level = if selected && pill.value.is_some() {
                        None
                    } else {
                        pill.value.clone()
                    };
                    let debug_key = pill.key.clone();
                    let badge_label = format!("{}  {}", pill.label, pill.count);

                    div()
                        .id(SharedString::from(format!("log-level-pill-{}", pill.key)))
                        .debug_selector(move || format!("log-level-pill-{debug_key}"))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.filters.logs.level = next_level.clone();
                            this.log_scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        }))
                        .child(Badge::new(badge_label).variant(variant).dot(pill.dot))
                })),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_detail_drawer(
    lang: Lang,
    item: SelectedLog,
    is_copied: bool,
    target_width: f32,
    visible_width: f32,
    progress: f32,
    overlay: bool,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let subtle_hairline = ink(c::HAIRLINE_SUBTLE, cx);
    let canvas_tone = ink(c::BACKGROUND, cx);
    let detail_scroll = window
        .use_keyed_state("log-detail-scroll", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let metadata = extract_log_metadata(&item.event.payload);
    let mut meta_rows: Vec<(&'static str, String)> = Vec::new();
    if let Some(module) = metadata.module {
        meta_rows.push(("logs.detail.module", module));
    }
    if let Some(target) = metadata.target {
        meta_rows.push(("logs.detail.target", target));
    }
    if let Some(route) = metadata.route {
        meta_rows.push(("logs.detail.route", route));
    }

    let line_label = i18n::fmt(
        lang,
        "logs.detail.line",
        &[("line", &item.line_number.to_string())],
    );
    let raw_payload = display_payload(&item.event);
    let copy_text = display_text(&item.event);
    let copy_seq = item.seq_id;
    let copy_epoch = item.epoch;

    let raw_content: AnyElement = if raw_payload.len() <= SELECTABLE_RAW_LIMIT_BYTES {
        super::selectable_text(
            SharedString::from(format!("log-detail-raw-{}-{}", item.epoch, item.seq_id)),
            raw_payload,
        )
        .type_style(style::NOTE)
        .mono()
        .into_any_element()
    } else {
        v_flex()
            .w_full()
            .type_style(style::NOTE)
            .mono()
            .text_color(ink(c::FOREGROUND, cx))
            .children(raw_payload.split('\n').map(|line| {
                div()
                    .w_full()
                    .min_h(px(19.))
                    .whitespace_normal()
                    .child(line.to_owned())
            }))
            .into_any_element()
    };

    let meta_group: Option<Div> = (!meta_rows.is_empty()).then(|| {
        let fg_ink = ink(c::FOREGROUND, cx);
        let row_els: Vec<AnyElement> = meta_rows
            .into_iter()
            .map(|(label_key, value)| {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .px_n(space::_20)
                    .py_n(space::_12)
                    .gap_n(space::_4)
                    .child(
                        div()
                            .type_style(style::CAPTION)
                            .muted_fg(cx)
                            .child(tr(lang, label_key)),
                    )
                    .child(
                        fade_text_tail(value, style::LABEL, true, fg_ink, cx).w_full(),
                    )
                    .into_any_element()
            })
            .collect();
        cell_list_group(None, None, row_els, cx)
    });

    let raw_group = cell_list_group(
        Some(SharedString::from(tr(lang, "logs.detail.raw"))),
        None,
        vec![
            div()
                .debug_selector(|| "log-detail-raw".into())
                .w_full()
                .px_n(space::_20)
                .py_n(space::_14)
                .type_style(style::NOTE)
                .mono()
                .fg(cx)
                .child(raw_content)
                .into_any_element(),
        ],
        cx,
    );

    let close_entity = cx.entity();
    let copy_entity = cx.entity();

    let inner = v_flex()
        .debug_selector(|| "log-detail-drawer".into())
        .w(px(target_width))
        .h_full()
        .bg_canvas(cx)
        .opacity(progress.clamp(0.0, 1.0))
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px_n(space::_20)
                .py_n(space::_12)
                .gap_n(space::_8)
                .items_center()
                .border_b_1()
                .border_color(subtle_hairline)
                .child(render_level_badge(&item.event.level))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .max_w_full()
                                .min_w_0()
                                .h(px(20.))
                                .px_n(space::_8)
                                .flex()
                                .items_center()
                                .pill_surface(c::MUTED, cx)
                                .child(fade_text(
                                    line_label,
                                    style::CAPTION,
                                    true,
                                    ink(c::MUTED_FOREGROUND, cx),
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "log-detail-close".into())
                        .flex_shrink_0()
                        .child(
                            CellButton::new("log-detail-close")
                                .variant(ButtonVariant::Icon)
                                .icon(CellIcon::Close)
                                .icon_size(I::SM)
                                .on_click(move |_, window, cx| {
                                    close_entity.update(cx, |this, cx| {
                                        this.log_drawer.close(window, cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(LogDetailScrollEdges {
                    child: v_flex()
                        .id("log-detail-body")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&detail_scroll)
                        .child(
                            v_flex()
                                .w_full()
                                .p_n(space::_16)
                                .gap_n(space::_16)
                                .children(meta_group)
                                .child(raw_group),
                        )
                        .into_any_element(),
                    handle: detail_scroll.clone(),
                    tone: canvas_tone,
                })
                .child(Scrollbar::vertical(&detail_scroll)),
        )
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .px_n(space::_20)
                .py_n(space::_12)
                .border_t_1()
                .border_color(subtle_hairline)
                .child(
                    div()
                        .debug_selector(|| "log-detail-copy".into())
                        .w_full()
                        .child(
                            CellButton::new("log-detail-copy")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .full_width()
                                .leading(if is_copied {
                                    CellIcon::Check
                                } else {
                                    CellIcon::Copy
                                })
                                .label(tr(
                                    lang,
                                    if is_copied {
                                        "logs.detail.copied"
                                    } else {
                                        "logs.detail.copy_full"
                                    },
                                ))
                                .on_click(move |_, window, cx| {
                                    let copy_text = copy_text.clone();
                                    copy_entity.update(cx, |this, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text));
                                        window.push_notification(
                                            Notification::success(tr(lang, "common.copied")),
                                            cx,
                                        );
                                        this.log_drawer.mark_copied(copy_seq, copy_epoch);
                                        cx.notify();
                                    });
                                }),
                        ),
                ),
        );

    let wrapper = div()
        .w(px(visible_width))
        .h_full()
        .overflow_hidden()
        .border_l_1()
        .border_color(subtle_hairline)
        .surface(Rounding::squircle(radius::CARD), Look::new().clip())
        .child(inner);

    if overlay {
        wrapper
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(0.))
            .shadow(appearance::panel_shadows(cx))
            .into_any_element()
    } else {
        wrapper.flex_shrink_0().into_any_element()
    }
}

#[cfg(test)]
mod cache_tests {
    use super::{LogDrawerState, LogEvent, LogFilter, LogSource, Rc, UiState};

    #[test]
    fn level_counts_reuse_text_matches_across_level_changes() {
        let mut state = UiState::default();
        let mut drawer = LogDrawerState::default();
        let mut filter = LogFilter::default();
        let source = LogSource::App;
        state.seed_recent_logs(vec![LogEvent {
            source,
            level: "info".into(),
            payload: "connected".into(),
        }]);
        let initial = drawer.level_counts(source, &state, &filter, &[]);
        assert_eq!(initial.info, 1);
        filter.level = Some("error".into());
        let hit = drawer.level_counts(source, &state, &filter, &[]);
        assert!(Rc::ptr_eq(&initial, &hit));
        filter.query = "missing".into();
        assert_eq!(drawer.level_counts(source, &state, &filter, &[]).all, 0);
        filter.query.clear();
        filter.exclude = "connected".into();
        assert_eq!(drawer.level_counts(source, &state, &filter, &[]).all, 0);
        filter.exclude.clear();
        assert_eq!(drawer.level_counts(source, &state, &filter, &[]).all, 1);
        state.clear_logs(source);
        assert_eq!(drawer.level_counts(source, &state, &filter, &[]).all, 0);
    }
}
