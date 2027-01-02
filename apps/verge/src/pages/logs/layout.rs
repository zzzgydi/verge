//! Cache dimensions only: unchanged messages are not shaped again on every frame.
use std::{collections::VecDeque, rc::Rc};

use cell_ui::{tokens::style, typeface};
use gpui_kit::*;

use super::{
    LOG_FONT_SIZE, LOG_ROW_HEIGHT, LOG_ROW_HORIZONTAL_CHROME, LOG_ROW_RIGHT_SLACK, LogSource,
    display_payload_str,
};
use crate::ui::LogBuffer;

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
    source: LogSource,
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
    pub fn sync(&mut self, source: LogSource, buffer: &LogBuffer, window: &Window, _cx: &App) {
        let font = Font {
            family: SharedString::new_static(typeface::MONO),
            features: typeface::features(style::LABEL.small, style::LABEL.digits),
            weight: FontWeight(style::LABEL.weight),
            ..Default::default()
        };
        if self.source != source {
            *self = Self {
                source,
                ..Default::default()
            };
        }
        if self.font.as_ref() != Some(&font)
            || buffer.revision < self.revision
            || buffer.epoch != self.epoch
        {
            self.entries.clear();
            self.filter_key = None;
            self.font = Some(font.clone());
        }
        let first = buffer.first_id();
        while self.entries.front().is_some_and(|(id, _)| *id < first) {
            self.entries.pop_front();
        }
        let start = self.entries.back().map_or(first, |(id, _)| id + 1);
        for (ix, log) in buffer
            .entries
            .iter()
            .enumerate()
            .skip((start - first) as usize)
        {
            self.entries.push_back((
                first + ix as u64,
                measure_payload(&log.payload, &font, window),
            ));
        }
        self.revision = buffer.revision;
        self.epoch = buffer.epoch;
        let levels_key = (buffer.revision, buffer.epoch);
        if self.levels_key != Some(levels_key) {
            self.extra_levels =
                collect_extra_levels(buffer.entries.iter().map(|log| log.level.as_str()));
            self.levels_key = Some(levels_key);
        }
    }

    pub fn filtered(
        &mut self,
        buffer: &LogBuffer,
        filter: &crate::pages::filters::LogFilter,
    ) -> (Rc<Vec<usize>>, Rc<Vec<Size<Pixels>>>) {
        let key = (buffer.revision, buffer.epoch, filter.clone());
        if self.filter_key.as_ref() != Some(&key) {
            let prepared = filter.prepare();
            let rows: Vec<usize> = buffer
                .entries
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
