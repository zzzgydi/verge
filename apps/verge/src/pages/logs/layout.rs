//! Cache dimensions only: unchanged messages are not shaped again on every frame.
use std::{collections::VecDeque, rc::Rc};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::{
    LOG_FONT_SIZE, LOG_ROW_HEIGHT, LOG_ROW_HORIZONTAL_CHROME, LOG_ROW_RIGHT_SLACK, display_payload,
};
use crate::ui::UiState;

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
}

impl LogLayout {
    pub fn sync(&mut self, state: &UiState, window: &Window, cx: &App) {
        let font = font(cx.theme().mono_font_family.clone());
        if self.font.as_ref() != Some(&font)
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
            let text = display_payload(log);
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
            self.entries.push_back((
                first + ix as u64,
                size(
                    width.ceil() + px(LOG_ROW_HORIZONTAL_CHROME + LOG_ROW_RIGHT_SLACK),
                    px(LOG_ROW_HEIGHT * lines as f32),
                ),
            ));
        }
        self.revision = state.log_revision;
        self.epoch = state.log_layout_epoch;
        let levels_key = (state.log_revision, state.log_layout_epoch);
        if self.levels_key != Some(levels_key) {
            let mut extra = std::collections::BTreeSet::new();
            for log in &state.logs {
                let level = crate::pages::filters::normalized_level(&log.level);
                if !matches!(
                    level.as_ref(),
                    "problems" | "error" | "warning" | "info" | "debug"
                ) {
                    extra.insert(level);
                }
            }
            self.extra_levels = extra
                .into_iter()
                .map(std::borrow::Cow::into_owned)
                .collect();
            self.levels_key = Some(levels_key);
        }
    }

    pub fn filtered(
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

    pub fn extra_levels(&self) -> &[String] {
        &self.extra_levels
    }
}
