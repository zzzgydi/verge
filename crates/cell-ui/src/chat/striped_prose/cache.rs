// [INPUT]: 依赖 gpui-kit（Bounds、Global、HighlightStyle、Hsla、Pixels、Point、SharedString、Size、TextRun、TextStyle、WrappedLine）
// [OUTPUT]: 提供模块内 ShapedBandKey、ShapedBand、ShapedBandCache、hash_style 与 compute_runs
// [POS]: chat::striped_prose 的两代全局整形缓存与样式指纹层，按正文与样式键复用 WrappedLine 并支撑命中测试
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;

/// ShapedBandCache 热表容量（两代轮换，覆盖多屏长文分带）
const SHAPED_HOT_CAP: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ShapedBandKey {
    pub text: SharedString,
    pub style_hash: u64,
    pub wrap_width_q: Option<i32>,
    pub font_size_q: i32,
    pub line_height_q: i32,
}

pub(super) struct ShapedBand {
    pub lines: Vec<WrappedLine>,
    pub size: Size<Pixels>,
    pub line_height: Pixels,
}

impl ShapedBand {
    pub(super) fn index_for_position(
        &self,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
    ) -> Result<usize, usize> {
        if position.y < bounds.top() {
            return Err(0);
        }
        let mut line_origin = bounds.origin;
        let mut line_start_ix = 0;
        for line in &self.lines {
            let line_bottom = line_origin.y + line.size(self.line_height).height;
            if position.y > line_bottom {
                line_origin.y = line_bottom;
                line_start_ix += line.len() + 1;
            } else {
                let local = position - line_origin;
                return match line.index_for_position(local, self.line_height) {
                    Ok(ix) => Ok(line_start_ix + ix),
                    Err(ix) => Err(line_start_ix + ix),
                };
            }
        }
        Err(line_start_ix.saturating_sub(1))
    }
}

#[derive(Default)]
pub(super) struct ShapedBandCache {
    hot: HashMap<ShapedBandKey, Rc<ShapedBand>>,
    cold: HashMap<ShapedBandKey, Rc<ShapedBand>>,
}

impl Global for ShapedBandCache {}

impl ShapedBandCache {
    pub(super) fn get(&mut self, key: &ShapedBandKey) -> Option<Rc<ShapedBand>> {
        if let Some(hit) = self.hot.get(key) {
            return Some(hit.clone());
        }
        if let Some(hit) = self.cold.remove(key) {
            self.insert_hot(key.clone(), hit.clone());
            return Some(hit);
        }
        None
    }

    pub(super) fn insert_hot(&mut self, key: ShapedBandKey, band: Rc<ShapedBand>) {
        if self.hot.len() >= SHAPED_HOT_CAP {
            self.cold = std::mem::take(&mut self.hot);
        }
        self.hot.insert(key, band);
    }
}

fn hash_color<H: Hasher>(c: Hsla, h: &mut H) {
    c.h.to_bits().hash(h);
    c.s.to_bits().hash(h);
    c.l.to_bits().hash(h);
    c.a.to_bits().hash(h);
}

pub(super) fn hash_style(
    default_style: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_overrides: &[(Range<usize>, SharedString)],
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    default_style.font_family.hash(&mut h);
    default_style.font_weight.0.to_bits().hash(&mut h);
    std::mem::discriminant(&default_style.font_style).hash(&mut h);
    hash_color(default_style.color, &mut h);
    highlights.len().hash(&mut h);
    for (r, hl) in highlights {
        r.start.hash(&mut h);
        r.end.hash(&mut h);
        hl.color.map(|c| hash_color(c, &mut h));
        hl.font_weight.map(|w| w.0.to_bits().hash(&mut h));
        hl.font_style
            .map(|s| std::mem::discriminant(&s).hash(&mut h));
        hl.background_color.map(|c| hash_color(c, &mut h));
        hl.underline.as_ref().map(|u| {
            f32::from(u.thickness).to_bits().hash(&mut h);
            u.wavy.hash(&mut h);
            u.color.map(|c| hash_color(c, &mut h));
        });
        hl.strikethrough.as_ref().map(|s| {
            f32::from(s.thickness).to_bits().hash(&mut h);
            s.color.map(|c| hash_color(c, &mut h));
        });
        hl.fade_out.map(|f| f.to_bits().hash(&mut h));
    }
    font_overrides.len().hash(&mut h);
    for (r, fam) in font_overrides {
        r.start.hash(&mut h);
        r.end.hash(&mut h);
        fam.hash(&mut h);
    }
    h.finish()
}

pub(super) fn compute_runs(
    text: &str,
    default_style: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
    font_overrides: &[(Range<usize>, SharedString)],
) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut ix = 0;
    for (range, highlight) in highlights {
        if ix < range.start {
            runs.push(default_style.clone().to_run(range.start - ix));
        }
        runs.push(
            default_style
                .clone()
                .highlight(*highlight)
                .to_run(range.len()),
        );
        ix = range.end;
    }
    if ix < text.len() {
        runs.push(default_style.to_run(text.len() - ix));
    }
    if !font_overrides.is_empty() {
        let mut byte_offset = 0;
        let mut override_idx = 0;
        for run in &mut runs {
            let run_end = byte_offset + run.len;
            while override_idx < font_overrides.len()
                && font_overrides[override_idx].0.end <= byte_offset
            {
                override_idx += 1;
            }
            if override_idx < font_overrides.len() {
                let (ref range, ref family) = font_overrides[override_idx];
                if byte_offset >= range.start && run_end <= range.end {
                    run.font.family = family.clone();
                }
            }
            byte_offset = run_end;
        }
    }
    runs
}
