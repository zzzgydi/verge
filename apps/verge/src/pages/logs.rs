mod layout;
pub use layout::LogLayout;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    notification::Notification,
    scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
    v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::{self, metrics},
    domain::LogEvent,
    i18n::{self, Lang, tr},
    ui::{Page, UiAction, UiState},
    view::MainView,
};

use super::components::{PageHeader, full_bleed_topbar};
use super::filters::{LogFilter, PreparedLogFilter, normalized_level};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogSource {
    #[default]
    Mihomo,
    Tap,
}

/// 日志行高。虚拟列表要求渲染行高与 item_sizes 逐像素一致。
const LOG_ROW_HEIGHT: f32 = 24.;
const LOG_FONT_SIZE: f32 = 12.;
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
    match source {
        LogSource::Mihomo => {
            for log in &state.logs {
                accumulate_level_count(&mut counts, log, &prepared);
            }
        }
        LogSource::Tap => {
            for entry in &state.tap_logs {
                let log = LogEvent {
                    level: entry.level.clone(),
                    payload: entry.payload.clone(),
                };
                accumulate_level_count(&mut counts, &log, &prepared);
            }
        }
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

fn level_color(level: &str, cx: &App) -> Hsla {
    match normalized_level(level).as_ref() {
        "error" | "fatal" | "panic" => cx.theme().danger,
        "warning" => cx.theme().warning,
        "info" => cx.theme().chart_2,
        "debug" | "trace" => cx.theme().muted_foreground,
        _ => cx.theme().muted_foreground,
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

fn render_level_badge(level: &str, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    let color = level_color(level, cx);
    div()
        .flex_shrink_0()
        .h(px(17.))
        .px(px(5.))
        .rounded(px(4.))
        .bg(color.opacity(if dark { 0.14 } else { 0.08 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.30 } else { 0.22 }))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .line_height(px(12.))
        .font_medium()
        .text_color(color)
        .child(level_badge_label(level))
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
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border.opacity(if dark { 0.55 } else { 0.7 });
    let selected =
        selected_log.is_some_and(|item| item.matches_row(source_index, row, first, epoch));
    let norm_level = normalized_level(&row.level);
    let is_error = matches!(norm_level.as_ref(), "error" | "fatal" | "panic");
    let is_warning = norm_level.as_ref() == "warning";

    let left_bar = if is_error {
        Some(cx.theme().danger)
    } else if is_warning {
        Some(cx.theme().warning)
    } else if selected {
        Some(cx.theme().primary)
    } else {
        None
    };

    let row_bg = if selected {
        Some(cx.theme().list_active)
    } else if is_error {
        Some(cx.theme().danger.opacity(if dark { 0.06 } else { 0.035 }))
    } else if is_warning {
        Some(cx.theme().warning.opacity(if dark { 0.05 } else { 0.03 }))
    } else {
        None
    };

    let hover_bg = cx.theme().list_hover;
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
                    .w(px(2.5))
                    .bg(bar_color),
            )
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right(px(0.))
                .bottom_0()
                .h(px(1.))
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
                        .pr(px(6.))
                        .flex()
                        .items_center()
                        .justify_start()
                        .text_left()
                        .font_family(cx.theme().mono_font_family.clone())
                        .font_features(appearance::tabular_nums())
                        .text_size(px(11.))
                        .text_color(if selected {
                            cx.theme().accent_foreground
                        } else {
                            cx.theme().muted_foreground.opacity(0.75)
                        })
                        .child(line_number.to_string()),
                )
                .child(
                    div()
                        .w(px(LOG_LEVEL_BADGE_WIDTH))
                        .h(px(LOG_ROW_HEIGHT))
                        .flex_shrink_0()
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .child(render_level_badge(&row.level, cx)),
                )
                .child(
                    div()
                        .debug_selector(move || format!("log-text-{source_index}"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .line_height(px(LOG_ROW_HEIGHT))
                        .text_size(px(LOG_FONT_SIZE))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(cx.theme().foreground)
                        .child(display_payload(row)),
                ),
        )
        .into_any_element()
}

pub fn render(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let source = view.log_source;
    view.log_layout.sync(source, &view.state, window, cx);
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border.opacity(if dark { 0.85 } else { 0.9 });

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
    let (rows, item_sizes) = view
        .log_layout
        .filtered(source, &view.state, &view.filters.logs);
    let total_count = match source {
        LogSource::Mihomo => view.state.logs.len(),
        LogSource::Tap => view.state.tap_logs.len(),
    };
    let level_counts = compute_level_counts(
        source,
        &view.state,
        &view.filters.logs,
        view.log_layout.extra_levels(source),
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

    let search_width = if narrow { 152. } else { 188. };
    let exclude_width = if narrow { 148. } else { 184. };
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);

    const SOURCES: [LogSource; 2] = [LogSource::Mihomo, LogSource::Tap];
    let source_switcher = h_flex()
        .id("logs-source-group")
        .debug_selector(|| "logs-source-group".into())
        .h(control_height)
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(SOURCES.map(|item| {
            let active = source == item;
            let (id, label) = match item {
                LogSource::Mihomo => ("logs-source-mihomo", tr(lang, "logs.source.mihomo")),
                LogSource::Tap => ("logs-source-tap", tr(lang, "logs.source.tap")),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .cursor_pointer()
                .xsmall()
                .label(label)
                .h_full()
                .px_2p5()
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .selected(active)
                .when(active, |button| {
                    button
                        .bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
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
                }))
        }));

    let clear_logs_btn = Button::new("logs-clear-entries")
        .debug_selector(|| "logs-clear-entries".into())
        .outline()
        .small()
        .h(control_height)
        .label(tr(lang, "logs.clear_short"))
        .tooltip(tr(lang, "logs.clear_logs"))
        .accessibility_label(tr(lang, "logs.clear_logs"))
        .disabled(total_count == 0)
        .when(total_count > 0, |button| button.cursor_pointer())
        .on_click(cx.listener(move |this, _, _, cx| {
            match source {
                LogSource::Mihomo => {
                    this.state.clear_mihomo_logs();
                }
                LogSource::Tap => {
                    this.state.clear_tap_logs();
                    this.dispatch(UiAction::ClearTapLogs, cx);
                }
            }
            this.log_drawer.reset_closed();
            this.log_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }));

    let topbar = full_bleed_topbar("logs-topbar", hairline).child(
        PageHeader::new(tr(lang, "logs.title"))
            .title_suffix(source_switcher)
            .child(
                div()
                    .debug_selector(|| "logs-search".into())
                    .w(px(search_width))
                    .h(control_height)
                    .flex_shrink_0()
                    .child(gpui_kit::Styled::h(
                        Input::new(&view.filters.log_search).small().cleanable(true),
                        control_height,
                    )),
            )
            .child(
                div()
                    .debug_selector(|| "logs-exclude".into())
                    .w(px(exclude_width))
                    .h(control_height)
                    .flex_shrink_0()
                    .child(gpui_kit::Styled::h(
                        Input::new(&view.filters.log_exclude)
                            .small()
                            .cleanable(true),
                        control_height,
                    )),
            )
            .child(clear_logs_btn),
    );

    let level_band = level_filter_band(view, source, &level_counts, hairline, cx);

    let stream_area: AnyElement = if rows.is_empty() {
        let empty_state = if view.filters.active(Page::Logs) {
            super::EmptyState::new(
                IconName::SquareTerminal,
                tr(lang, "filters.empty"),
                tr(lang, "filters.empty.desc"),
            )
        } else if source == LogSource::Tap && !view.state.tap_status.running && total_count == 0 {
            super::EmptyState::new(
                IconName::SquareTerminal,
                tr(lang, "logs.tap.empty.stopped.title"),
                tr(lang, "logs.tap.empty.stopped.desc"),
            )
            .action(
                Button::new("logs-open-mitm")
                    .debug_selector(|| "logs-open-mitm".into())
                    .small()
                    .outline()
                    .cursor_pointer()
                    .label(tr(lang, "logs.tap.empty.open_mitm"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Page::Mitm, cx);
                    })),
            )
        } else if source == LogSource::Tap {
            super::EmptyState::new(
                IconName::SquareTerminal,
                tr(lang, "logs.empty.title"),
                tr(lang, "logs.tap.empty.running"),
            )
        } else {
            super::EmptyState::new(
                IconName::SquareTerminal,
                tr(lang, "logs.empty.title"),
                tr(lang, "logs.empty.unfiltered"),
            )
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
        div()
            .debug_selector(|| "log-viewport".into())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(
                v_virtual_list(
                    view_entity,
                    "log-list",
                    item_sizes,
                    move |this, range, _, cx| {
                        let selected = this.log_drawer.selected().cloned();
                        match source {
                            LogSource::Mihomo => {
                                let first = this
                                    .state
                                    .log_revision
                                    .saturating_sub(this.state.logs.len() as u64);
                                let epoch = this.state.log_layout_epoch;
                                range
                                    .filter_map(|ix| {
                                        rows.get(ix).and_then(|&source_ix| {
                                            this.state
                                                .logs
                                                .get(source_ix)
                                                .map(|log| (source_ix, log, row_sizes[ix]))
                                        })
                                    })
                                    .map(|(source_ix, log, dimensions)| {
                                        render_log_row(
                                            source_ix,
                                            log,
                                            dimensions,
                                            first,
                                            epoch,
                                            selected.as_ref(),
                                            cx,
                                        )
                                    })
                                    .collect()
                            }
                            LogSource::Tap => {
                                let epoch = this.state.tap_log_revision;
                                range
                                    .filter_map(|ix| {
                                        rows.get(ix).and_then(|&source_ix| {
                                            this.state.tap_logs.get(source_ix).map(|entry| {
                                                (
                                                    source_ix,
                                                    LogEvent {
                                                        level: entry.level.clone(),
                                                        payload: entry.payload.clone(),
                                                    },
                                                    row_sizes[ix],
                                                )
                                            })
                                        })
                                    })
                                    .map(|(source_ix, log, dimensions)| {
                                        render_log_row(
                                            source_ix,
                                            &log,
                                            dimensions,
                                            0,
                                            epoch,
                                            selected.as_ref(),
                                            cx,
                                        )
                                    })
                                    .collect()
                            }
                        }
                    },
                )
                .track_scroll(&view.log_scroll)
                .pb(px(LOG_LIST_BOTTOM_PAD))
                .pr(px(LOG_LIST_RIGHT_PAD)),
            )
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
        let (first, epoch) = match source {
            LogSource::Mihomo => (
                view.state
                    .log_revision
                    .saturating_sub(view.state.logs.len() as u64),
                view.state.log_layout_epoch,
            ),
            LogSource::Tap => (0, view.state.tap_log_revision),
        };
        item.line_number = item.current_line_number(first, epoch);
        let drawer = render_detail_drawer(
            lang,
            item,
            drawer_copied,
            drawer_target_width,
            drawer_visible_width,
            drawer_frame.progress,
            narrow,
            hairline,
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
    source: LogSource,
    counts: &LevelCounts,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> Div {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let current = view.filters.logs.level.as_deref();

    struct PillSpec {
        key: String,
        value: Option<String>,
        label: String,
        tooltip: String,
        count: usize,
        dot: Hsla,
        accent: Option<Hsla>,
    }

    let problem_dot = if counts.error > 0 || counts.warning == 0 {
        cx.theme().danger
    } else {
        cx.theme().warning
    };

    let mut pills = vec![
        PillSpec {
            key: "all".into(),
            value: None,
            label: tr(lang, "logs.level.all").into(),
            tooltip: tr(lang, "logs.level.all").into(),
            count: counts.all,
            dot: cx.theme().primary,
            accent: None,
        },
        PillSpec {
            key: "problems".into(),
            value: Some("problems".into()),
            label: tr(lang, "logs.level.problems_short").into(),
            tooltip: tr(lang, "logs.level.problems").into(),
            count: counts.problems,
            dot: problem_dot,
            accent: Some(problem_dot),
        },
        PillSpec {
            key: "error".into(),
            value: Some("error".into()),
            label: "ERROR".into(),
            tooltip: tr(lang, "logs.level.error").into(),
            count: counts.error,
            dot: cx.theme().danger,
            accent: Some(cx.theme().danger),
        },
        PillSpec {
            key: "warning".into(),
            value: Some("warning".into()),
            label: "WARNING".into(),
            tooltip: tr(lang, "logs.level.warning").into(),
            count: counts.warning,
            dot: cx.theme().warning,
            accent: Some(cx.theme().warning),
        },
        PillSpec {
            key: "info".into(),
            value: Some("info".into()),
            label: "INFO".into(),
            tooltip: tr(lang, "logs.level.info").into(),
            count: counts.info,
            dot: cx.theme().chart_2,
            accent: Some(cx.theme().chart_2),
        },
        PillSpec {
            key: "debug".into(),
            value: Some("debug".into()),
            label: "DEBUG".into(),
            tooltip: tr(lang, "logs.level.debug").into(),
            count: counts.debug,
            dot: cx.theme().muted_foreground,
            accent: Some(cx.theme().muted_foreground),
        },
    ];

    for extra in view.log_layout.extra_levels(source) {
        let color = level_color(extra, cx);
        pills.push(PillSpec {
            key: extra.clone(),
            value: Some(extra.clone()),
            label: extra.to_ascii_uppercase(),
            tooltip: extra.clone(),
            count: counts.extras.get(extra).copied().unwrap_or(0),
            dot: color,
            accent: Some(color),
        });
    }

    // Keep a vanished custom level visible until cleared.
    if let Some(selected_level) = current
        && !pills
            .iter()
            .any(|pill| pill.value.as_deref() == Some(selected_level))
    {
        let color = level_color(selected_level, cx);
        pills.push(PillSpec {
            key: selected_level.to_owned(),
            value: Some(selected_level.to_owned()),
            label: selected_level.to_ascii_uppercase(),
            tooltip: selected_level.to_owned(),
            count: 0,
            dot: color,
            accent: Some(color),
        });
    }

    div()
        .debug_selector(|| "logs-filters".into())
        .w_full()
        .flex_shrink_0()
        .px(px(20.))
        .py(px(8.))
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .debug_selector(|| "log-level-filter".into())
                .gap_1p5()
                .flex_wrap()
                .children(pills.into_iter().map(|pill| {
                    let selected = current == pill.value.as_deref();
                    let (pill_bg, pill_border, text_color) = if selected {
                        match pill.accent {
                            Some(color) => (
                                color.opacity(if dark { 0.14 } else { 0.08 }),
                                color.opacity(if dark { 0.36 } else { 0.28 }),
                                color,
                            ),
                            None => (
                                cx.theme().accent,
                                cx.theme().list_active_border.opacity(if dark {
                                    0.55
                                } else {
                                    0.75
                                }),
                                cx.theme().accent_foreground,
                            ),
                        }
                    } else {
                        (
                            cx.theme().muted.opacity(if dark { 0.5 } else { 0.65 }),
                            cx.theme().border.opacity(0.75),
                            cx.theme().muted_foreground,
                        )
                    };
                    let next_level = if selected && pill.value.is_some() {
                        None
                    } else {
                        pill.value.clone()
                    };
                    let debug_key = pill.key.clone();
                    let accessible = format!("{} ({})", pill.tooltip, pill.count);

                    Button::new(format!("log-level-pill-{}", pill.key))
                        .debug_selector(move || format!("log-level-pill-{debug_key}"))
                        .ghost()
                        .cursor_pointer()
                        .xsmall()
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border)
                        .accessibility_label(accessible)
                        .tooltip(pill.tooltip)
                        .child(
                            h_flex()
                                .gap(px(5.))
                                .items_center()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .child(
                                    div()
                                        .size(px(6.))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(pill.dot),
                                )
                                .child(
                                    div()
                                        .when(selected, |el| el.font_medium())
                                        .text_color(text_color)
                                        .child(pill.label),
                                )
                                .child(
                                    div()
                                        .font_features(appearance::tabular_nums())
                                        .text_color(if selected {
                                            text_color
                                        } else {
                                            cx.theme().muted_foreground.opacity(0.85)
                                        })
                                        .child(pill.count.to_string()),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.filters.logs.level = next_level.clone();
                            this.log_scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        }))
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
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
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
    let mono = cx.theme().mono_font_family.clone();

    let raw_content: AnyElement = if raw_payload.len() <= SELECTABLE_RAW_LIMIT_BYTES {
        super::selectable_text(
            SharedString::from(format!("log-detail-raw-{}-{}", item.epoch, item.seq_id)),
            raw_payload,
        )
        .font_family(mono.clone())
        .text_xs()
        .into_any_element()
    } else {
        v_flex()
            .w_full()
            .font_family(mono.clone())
            .text_size(px(12.))
            .line_height(px(19.))
            .text_color(cx.theme().foreground)
            .children(raw_payload.split('\n').map(|line| {
                div()
                    .w_full()
                    .min_h(px(19.))
                    .whitespace_normal()
                    .child(line.to_owned())
            }))
            .into_any_element()
    };

    let inner = v_flex()
        .debug_selector(|| "log-detail-drawer".into())
        .w(px(target_width))
        .h_full()
        .rounded_br(px(metrics::CONTENT_RADIUS))
        .when(overlay, |panel| panel.bg(cx.theme().background))
        .opacity(progress.clamp(0.0, 1.0))
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(14.))
                .py(px(10.))
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(hairline)
                .child(render_level_badge(&item.event.level, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono.clone())
                        .font_features(appearance::tabular_nums())
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(line_label),
                )
                .child(
                    Button::new("log-detail-close")
                        .debug_selector(|| "log-detail-close".into())
                        .ghost()
                        .cursor_pointer()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label(tr(lang, "logs.detail.close"))
                        .tooltip(tr(lang, "logs.detail.close"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.log_drawer.close(window, cx);
                            cx.notify();
                        })),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .id("log-detail-body")
                .child(
                    v_flex()
                        .w_full()
                        .p(px(14.))
                        .gap_3()
                        .when(!meta_rows.is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .w_full()
                                    .rounded(px(8.))
                                    .bg(cx.theme().group_box)
                                    .border_1()
                                    .border_color(hairline)
                                    .children(meta_rows.into_iter().enumerate().map(
                                        |(ix, (label_key, value))| {
                                            v_flex()
                                                .w_full()
                                                .px(px(10.))
                                                .py(px(8.))
                                                .gap(px(2.))
                                                .when(ix > 0, |row| {
                                                    row.border_t_1().border_color(hairline)
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(tr(lang, label_key)),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .whitespace_normal()
                                                        .font_family(mono.clone())
                                                        .text_xs()
                                                        .text_color(cx.theme().foreground)
                                                        .child(value),
                                                )
                                        },
                                    )),
                            )
                        })
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "logs.detail.raw")),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "log-detail-raw".into())
                                        .w_full()
                                        .p(px(12.))
                                        .rounded(px(8.))
                                        .bg(cx.theme().group_box)
                                        .border_1()
                                        .border_color(hairline)
                                        .font_family(mono)
                                        .text_size(px(12.))
                                        .line_height(px(19.))
                                        .text_color(cx.theme().foreground)
                                        .child(raw_content),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(14.))
                .py(px(12.))
                .border_t_1()
                .border_color(hairline)
                .child(
                    Button::new("log-detail-copy")
                        .debug_selector(|| "log-detail-copy".into())
                        .primary()
                        .cursor_pointer()
                        .small()
                        .w_full()
                        .icon(if is_copied {
                            IconName::Check
                        } else {
                            IconName::Copy
                        })
                        .label(tr(
                            lang,
                            if is_copied {
                                "logs.detail.copied"
                            } else {
                                "logs.detail.copy_full"
                            },
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "common.copied")),
                                cx,
                            );
                            this.log_drawer.mark_copied(copy_seq, copy_epoch);
                            cx.notify();
                        })),
                ),
        );

    let wrapper = div()
        .w(px(visible_width))
        .h_full()
        .overflow_hidden()
        .rounded_br(px(metrics::CONTENT_RADIUS))
        .border_l_1()
        .border_color(hairline)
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
