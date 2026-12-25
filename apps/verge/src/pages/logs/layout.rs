//! Cache dimensions only: unchanged messages are not shaped again on every frame.
use std::{collections::VecDeque, rc::Rc};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::{
    LOG_FONT_SIZE, LOG_ROW_HEIGHT, LOG_ROW_HORIZONTAL_CHROME, LOG_ROW_RIGHT_SLACK, LogSource,
    display_payload_str,
};
use crate::{domain::LogEvent, ui::UiState};

#[derive(Default)]
pub struct LogLayout {
    font: Option<Font>,
    revision: u64,
    epoch: u64,
    levels_key: Option<(u64, u64)>,
    extra_levels: Vec<String>,
    filter_key: Option<(u64, u64, crate::pages::filters::LogFilter)>,
    filtered: Rc<Vec<usize>>,
    filtered_sizes: Rc<Vec<Size<Pixels>>>,
    entries: VecDeque<(u64, Size<Pixels>)>,
    tap_font: Option<Font>,
    tap_revision: Option<u64>,
    tap_extra_levels: Vec<String>,
    tap_filter_key: Option<(u64, crate::pages::filters::LogFilter)>,
    tap_filtered: Rc<Vec<usize>>,
    tap_filtered_sizes: Rc<Vec<Size<Pixels>>>,
    tap_entries: Vec<Size<Pixels>>,
}

fn measure_payload(payload: &str, font: &Font, window: &Window) -> Size<Pixels> {
    let text = display_payload_str(payload);
    let mut width = px(0.);
    let mut lines = 0;
    for line in text.split('\n') {
        let run = TextRun {
            len: line.len(),
            font: font.clone(),
            ..Default::default()
        };
        width = width.max(
            window
                .text_system()
                .shape_line(line.to_owned().into(), px(LOG_FONT_SIZE), &[run], None)
                .width(),
        );
        lines += 1;
    }
    size(
        width.ceil() + px(LOG_ROW_HORIZONTAL_CHROME + LOG_ROW_RIGHT_SLACK),
        px(LOG_ROW_HEIGHT * lines as f32),
    )
}

fn collect_extra_levels<'a>(levels: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut extra = std::collections::BTreeSet::new();
    for raw in levels {
        let level = crate::pages::filters::normalized_level(raw);
        if !matches!(
            level.as_ref(),
            "problems" | "error" | "warning" | "info" | "debug"
        ) {
            extra.insert(level);
        }
    }
    extra
        .into_iter()
        .map(std::borrow::Cow::into_owned)
        .collect()
}

impl LogLayout {
    pub fn sync(&mut self, source: LogSource, state: &UiState, window: &Window, cx: &App) {
        let font = font(cx.theme().mono_font_family.clone());
        match source {
            LogSource::Mihomo => self.sync_mihomo(state, &font, window),
            LogSource::Tap => self.sync_tap(state, &font, window),
        }
    }

    fn sync_mihomo(&mut self, state: &UiState, font: &Font, window: &Window) {
        if self.font.as_ref() != Some(font)
            || state.log_revision < self.revision
            || state.log_layout_epoch != self.epoch
        {
            self.entries.clear();
            self.font = Some(font.clone());
        }
        let first = state.log_revision.saturating_sub(state.logs.len() as u64);
        while self.entries.front().is_some_and(|(id, _)| *id < first) {
            self.entries.pop_front();
        }
        let start = self.entries.back().map_or(first, |(id, _)| id + 1);
        for (ix, log) in state.logs.iter().enumerate().skip((start - first) as usize) {
            self.entries.push_back((
                first + ix as u64,
                measure_payload(&log.payload, font, window),
            ));
        }
        self.revision = state.log_revision;
        self.epoch = state.log_layout_epoch;
        let levels_key = (state.log_revision, state.log_layout_epoch);
        if self.levels_key != Some(levels_key) {
            self.extra_levels =
                collect_extra_levels(state.logs.iter().map(|log| log.level.as_str()));
            self.levels_key = Some(levels_key);
        }
    }

    fn sync_tap(&mut self, state: &UiState, font: &Font, window: &Window) {
        if self.tap_font.as_ref() == Some(font)
            && self.tap_revision == Some(state.tap_log_revision)
            && self.tap_entries.len() == state.tap_logs.len()
        {
            return;
        }
        self.tap_entries.clear();
        self.tap_entries.reserve(state.tap_logs.len());
        for entry in &state.tap_logs {
            self.tap_entries
                .push(measure_payload(&entry.payload, font, window));
        }
        self.tap_extra_levels =
            collect_extra_levels(state.tap_logs.iter().map(|entry| entry.level.as_str()));
        self.tap_font = Some(font.clone());
        self.tap_revision = Some(state.tap_log_revision);
    }

    pub fn filtered(
        &mut self,
        source: LogSource,
        state: &UiState,
        filter: &crate::pages::filters::LogFilter,
    ) -> (Rc<Vec<usize>>, Rc<Vec<Size<Pixels>>>) {
        match source {
            LogSource::Mihomo => self.filtered_mihomo(state, filter),
            LogSource::Tap => self.filtered_tap(state, filter),
        }
    }

    fn filtered_mihomo(
        &mut self,
        state: &UiState,
        filter: &crate::pages::filters::LogFilter,
    ) -> (Rc<Vec<usize>>, Rc<Vec<Size<Pixels>>>) {
        let key = (state.log_revision, state.log_layout_epoch, filter.clone());
        if self.filter_key.as_ref() != Some(&key) {
            let prepared = filter.prepare();
            let rows: Vec<usize> = state
                .logs
                .iter()
                .enumerate()
                .filter(|(_, log)| prepared.matches(log))
                .map(|(ix, _)| ix)
                .collect();
            let width = rows
                .iter()
                .map(|&ix| self.entries[ix].1.width)
                .max()
                .unwrap_or_default();
            let sizes = rows
                .iter()
                .map(|&ix| size(width, self.entries[ix].1.height))
                .collect();
            self.filtered = Rc::new(rows);
            self.filtered_sizes = Rc::new(sizes);
            self.filter_key = Some(key);
        }
        (self.filtered.clone(), self.filtered_sizes.clone())
    }

    fn filtered_tap(
        &mut self,
        state: &UiState,
        filter: &crate::pages::filters::LogFilter,
    ) -> (Rc<Vec<usize>>, Rc<Vec<Size<Pixels>>>) {
        let key = (state.tap_log_revision, filter.clone());
        if self.tap_filter_key.as_ref() != Some(&key) {
            let prepared = filter.prepare();
            let rows: Vec<usize> = state
                .tap_logs
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    prepared.matches(&LogEvent {
                        level: entry.level.clone(),
                        payload: entry.payload.clone(),
                    })
                })
                .map(|(ix, _)| ix)
                .collect();
            let width = rows
                .iter()
                .map(|&ix| self.tap_entries[ix].width)
                .max()
                .unwrap_or_default();
            let sizes = rows
                .iter()
                .map(|&ix| size(width, self.tap_entries[ix].height))
                .collect();
            self.tap_filtered = Rc::new(rows);
            self.tap_filtered_sizes = Rc::new(sizes);
            self.tap_filter_key = Some(key);
        }
        (self.tap_filtered.clone(), self.tap_filtered_sizes.clone())
    }

    pub fn extra_levels(&self, source: LogSource) -> &[String] {
        match source {
            LogSource::Mihomo => &self.extra_levels,
            LogSource::Tap => &self.tap_extra_levels,
        }
    }
}
