// [INPUT]: 依赖 gpui-kit（Element、IntoElement、Window、App、HighlightStyle、Hitbox、CursorStyle、MouseDownEvent、MouseUpEvent、DispatchPhase、combine_highlights），chat::markdown（Mark、OnLink、Prose、push_stamp），同级 bands::partition_prose 与 cache::{ShapedBand, ShapedBandCache, ShapedBandKey, compute_runs, hash_style}
// [OUTPUT]: 提供 StripedBandElement 与 paint_striped_prose 入口
// [POS]: chat::striped_prose 的视口裁剪 GPUI 元素层，request_layout 命中整形缓存、prepaint/paint 按 content_mask 跳过离屏分带与离屏行并接管链接点击
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;

use super::super::markdown::{Mark, OnLink, Prose, push_stamp};
use super::bands::partition_prose;
use super::cache::{ShapedBand, ShapedBandCache, ShapedBandKey, compute_runs, hash_style};

#[derive(Default)]
struct BandClickState {
    mouse_down_index: Rc<Cell<Option<usize>>>,
}

pub(super) struct StripedBandElement {
    id: ElementId,
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    font_overrides: Vec<(Range<usize>, SharedString)>,
    links: Vec<(Range<usize>, SharedString)>,
    on_link: Option<OnLink>,
    shaped: Rc<RefCell<Option<Rc<ShapedBand>>>>,
}

impl IntoElement for StripedBandElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for StripedBandElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(
            text_style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        let text = self.text.clone();
        let highlights = std::mem::take(&mut self.highlights);
        let font_overrides = std::mem::take(&mut self.font_overrides);
        let style_hash = hash_style(&text_style, &highlights, &font_overrides);
        let shaped_slot = self.shaped.clone();

        let layout_id = window.request_measured_layout(
            Default::default(),
            move |known_dimensions, available_space, window, cx| {
                let wrap_width = if text_style.white_space == WhiteSpace::Normal {
                    known_dimensions.width.or(match available_space.width {
                        AvailableSpace::Definite(x) => Some(x),
                        _ => None,
                    })
                } else {
                    None
                };

                let key = ShapedBandKey {
                    text: text.clone(),
                    style_hash,
                    wrap_width_q: wrap_width.map(|w| (f32::from(w) * 4.0).round() as i32),
                    font_size_q: (f32::from(font_size) * 4.0).round() as i32,
                    line_height_q: (f32::from(line_height) * 4.0).round() as i32,
                };

                if let Some(hit) = cx.default_global::<ShapedBandCache>().get(&key) {
                    let size = hit.size;
                    shaped_slot.borrow_mut().replace(hit);
                    return size;
                }

                let runs = compute_runs(&text, &text_style, &highlights, &font_overrides);
                let Ok(wrapped) = window.text_system().shape_text(
                    text.clone(),
                    font_size,
                    &runs,
                    wrap_width,
                    text_style.line_clamp,
                ) else {
                    return Size::default();
                };

                let mut size: Size<Pixels> = Size::default();
                for line in &wrapped {
                    let line_size = line.size(line_height);
                    size.height += line_size.height;
                    size.width = size.width.max(line_size.width).ceil();
                }

                let band = Rc::new(ShapedBand {
                    lines: wrapped.into_vec(),
                    size,
                    line_height,
                });
                cx.default_global::<ShapedBandCache>()
                    .insert_hot(key, band.clone());
                shaped_slot.borrow_mut().replace(band);
                size
            },
        );

        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        if self.links.is_empty() || self.on_link.is_none() {
            return None;
        }
        let mask = window.content_mask().bounds;
        if bounds.bottom() <= mask.top() || bounds.top() >= mask.bottom() {
            return None;
        }
        Some(window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // O(1) 视口裁剪：完全在可视区外的 512px 分带直接返回，零字形绘制
        let mask = window.content_mask().bounds;
        if bounds.bottom() <= mask.top() || bounds.top() >= mask.bottom() {
            return;
        }
        let Some(band) = self.shaped.borrow().clone() else {
            return;
        };

        // 可点击链接交互（仅对屏内带且含链接的分带注册）
        if let (Some(hitbox), Some(on_link), Some(global_id)) =
            (hitbox.as_ref(), self.on_link.clone(), global_id)
            && !self.links.is_empty()
        {
            let mouse_pos = window.mouse_position();
            if let Ok(ix) = band.index_for_position(bounds, mouse_pos)
                && self.links.iter().any(|(r, _)| r.contains(&ix))
            {
                window.set_cursor_style(CursorStyle::PointingHand, hitbox);
            }

            let links = std::mem::take(&mut self.links);
            let band_for_click = band.clone();
            let hitbox = hitbox.clone();
            window.with_element_state::<BandClickState, _>(global_id, |state, window| {
                let state = state.unwrap_or_default();
                let mouse_down = state.mouse_down_index.clone();
                if let Some(down_ix) = mouse_down.get() {
                    let band_up = band_for_click.clone();
                    let hitbox_up = hitbox.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && hitbox_up.is_hovered(window) {
                            if let Ok(up_ix) = band_up.index_for_position(bounds, event.position) {
                                for (range, url) in &links {
                                    if range.contains(&down_ix) && range.contains(&up_ix) {
                                        on_link(url, window, cx);
                                        break;
                                    }
                                }
                            }
                            mouse_down.take();
                            window.refresh();
                        }
                    });
                } else {
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                        if phase == DispatchPhase::Bubble
                            && hitbox.is_hovered(window)
                            && let Ok(ix) = band_for_click.index_for_position(bounds, event.position)
                        {
                            mouse_down.set(Some(ix));
                            window.refresh();
                        }
                    });
                }
                ((), state)
            });
        }

        let align = window.text_style().text_align;
        let mut line_origin = bounds.origin;
        for line in &band.lines {
            let line_h = line.size(band.line_height).height;
            if line_origin.y + line_h > mask.top() && line_origin.y < mask.bottom() {
                let _ = line.paint_background(
                    line_origin,
                    band.line_height,
                    align,
                    Some(bounds),
                    window,
                    cx,
                );
                let _ = line.paint(
                    line_origin,
                    band.line_height,
                    align,
                    Some(bounds),
                    window,
                    cx,
                );
            }
            line_origin.y += line_h;
        }
    }
}

/// 把一条超长 Prose 按 512px 分带绘制成一列 StripedBandElement（末带贴上可选 stamp）
#[allow(clippy::too_many_arguments)]
pub(in crate::chat) fn paint_striped_prose(
    piece_ix: usize,
    prose: &Prose,
    marks: &[Range<usize>],
    mark_style: HighlightStyle,
    stamp: Option<&(SharedString, HighlightStyle)>,
    on_link: Option<OnLink>,
    mono: &SharedString,
    line_height: f32,
    style: &impl Fn(&Mark) -> HighlightStyle,
) -> Vec<AnyElement> {
    let bands = partition_prose(&prose.text, &prose.runs, &prose.links, marks, line_height);
    let last_band = bands.len().saturating_sub(1);
    bands
        .into_iter()
        .enumerate()
        .map(|(band_ix, band)| {
            let mut text = band.text;
            let mut tail: Vec<(Range<usize>, HighlightStyle)> = band
                .marks
                .into_iter()
                .map(|r| (r, mark_style))
                .collect();
            let mut pad = None;
            if band_ix == last_band
                && let Some((t, placeholder)) = stamp
            {
                let (spans, family) = push_stamp(&mut text, t, *placeholder);
                tail.extend(spans);
                pad = family;
            }
            let runs: Vec<(Range<usize>, HighlightStyle)> = band
                .runs
                .iter()
                .map(|(r, m)| (r.clone(), style(m)))
                .collect();
            let font_overrides: Vec<(Range<usize>, SharedString)> = band
                .runs
                .iter()
                .filter(|(_, m)| m.code)
                .map(|(r, _)| (r.clone(), mono.clone()))
                .chain(pad)
                .collect();
            let highlights: Vec<(Range<usize>, HighlightStyle)> =
                combine_highlights(runs, tail).collect();
            StripedBandElement {
                id: ElementId::from((SharedString::from("md-band"), piece_ix * 1024 + band_ix)),
                text: SharedString::from(text),
                highlights,
                font_overrides,
                links: band.links,
                on_link: on_link.clone(),
                shaped: Rc::new(RefCell::new(None)),
            }
            .into_any_element()
        })
        .collect()
}
