// [INPUT]: 依赖 std::collections::hash_map::DefaultHasher、std::hash::{Hash, Hasher}、std::ops::Range，gpui-kit（App、Bounds、ClipboardItem、Corners、CursorStyle、Element、ElementId、Global、GlobalElementId、Hitbox、HitboxBehavior、InspectorElementId、IntoElement、LayoutId、MouseButton、MouseDownEvent、MouseMoveEvent、MouseUpEvent、Pixels、Point、SharedString、StyledText、TextLayout、Window、fill、point、px、size），chat::markdown::OnLink，foundation::{palette as c, theme::ink}。
// [OUTPUT]: 提供 SelectableText（供 markdown::paint 承载气泡与群聊正文）以及全局选区接口 copy_chat_selection、clear_chat_selection、has_chat_selection。
// [POS]: chat/ 的桌面原生鼠标划词与快捷键复制原语：支持单/多行拖拽部分选中、双击选词、三击全选、圆角 SELECTION 选区高亮、未拖拽单击照常触发链接，以及 ⌘C / Ctrl+C 复制选中子串。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use gpui_kit::*;

use super::markdown::OnLink;
use crate::foundation::{palette as c, theme::ink};

/// 全局唯一聊天文本选区（同一时刻至多一只气泡持有选区，新拖拽自动清空旧选区）
#[derive(Default)]
struct ChatTextSelection {
    owner: u64,
    anchor: usize,
    head: usize,
    dragging: bool,
    text: SharedString,
}

impl Global for ChatTextSelection {}

impl ChatTextSelection {
    fn range(&self) -> Range<usize> {
        let lo = self.anchor.min(self.head).min(self.text.len());
        let hi = self.anchor.max(self.head).min(self.text.len());
        lo..hi
    }

    fn selected_str(&self) -> Option<&str> {
        let r = self.range();
        if r.is_empty()
            || !self.text.is_char_boundary(r.start)
            || !self.text.is_char_boundary(r.end)
        {
            return None;
        }
        Some(&self.text[r])
    }

    fn clear(&mut self) -> bool {
        let had = self.anchor != self.head || self.dragging;
        self.owner = 0;
        self.anchor = 0;
        self.head = 0;
        self.dragging = false;
        self.text = SharedString::default();
        had
    }
}

/// 当前是否有非空聊天文字选区
pub fn has_chat_selection(cx: &App) -> bool {
    cx.try_global::<ChatTextSelection>()
        .and_then(ChatTextSelection::selected_str)
        .is_some()
}

/// 复制当前聊天气泡选中的部分文字到剪贴板；有选区返回 true
pub fn copy_chat_selection(cx: &mut App) -> bool {
    let picked = cx
        .try_global::<ChatTextSelection>()
        .and_then(ChatTextSelection::selected_str)
        .map(str::to_owned);
    let Some(s) = picked else {
        return false;
    };
    cx.write_to_clipboard(ClipboardItem::new_string(s));
    true
}

/// 清空当前聊天文字选区；原本有选区返回 true
pub fn clear_chat_selection(cx: &mut App) -> bool {
    cx.try_global::<ChatTextSelection>().is_some()
        && cx.global_mut::<ChatTextSelection>().clear()
}

/// 生成文本段稳定的所有者指纹（同内容不同片索引不冲突）
pub(super) fn owner_id(piece_ix: usize, text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    piece_ix.hash(&mut h);
    text.hash(&mut h);
    h.finish().max(1)
}

/// 将任意屏幕坐标映射到合法的 UTF-8 字符边界字节下标（绝不超过 selectable_len，排除隐形时间戳占位）
fn index_clamped(layout: &TextLayout, pos: Point<Pixels>, text: &str, max_len: usize) -> usize {
    let raw = match layout.index_for_position(pos) {
        Ok(i) | Err(i) => i,
    };
    let mut idx = raw.min(max_len).min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

#[inline]
fn char_class(ch: char) -> u8 {
    if ch.is_whitespace() {
        0
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        1
    } else if ('\u{4E00}'..='\u{9FFF}').contains(&ch)
        || ('\u{3400}'..='\u{4DBF}').contains(&ch)
        || ('\u{3040}'..='\u{30FF}').contains(&ch)
        || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
    {
        2
    } else {
        3
    }
}

/// 双击划词边界（中英文与数字连续同类聚合）
fn word_bounds(text: &str, at: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let idx = at.min(text.len());
    let target = text[idx..]
        .chars()
        .next()
        .or_else(|| text[..idx].chars().next_back());
    let Some(ch) = target else {
        return idx..idx;
    };
    let cls = char_class(ch);
    let mut start = idx;
    for (i, c) in text[..idx].char_indices().rev() {
        if char_class(c) == cls {
            start = i;
        } else {
            break;
        }
    }
    let mut end = idx;
    for (i, c) in text[idx..].char_indices() {
        if char_class(c) == cls {
            end = idx + i + c.len_utf8();
        } else {
            break;
        }
    }
    start..end
}

/// 绘制单行或多行折行选区圆角高亮（对齐 Telegram 柔色选区底）
fn paint_selection_quads(
    layout: &TextLayout,
    range: Range<usize>,
    bg: Hsla,
    window: &mut Window,
) {
    let bounds = layout.bounds();
    let lh = layout.line_height();
    let Some(p0) = layout.position_for_index(range.start) else {
        return;
    };
    let Some(p1) = layout.position_for_index(range.end) else {
        return;
    };
    let radii = Corners::all(px(4.));
    let paint_band = |window: &mut Window, x0: Pixels, x1: Pixels, y: Pixels| {
        let w = x1 - x0;
        if w > px(0.5) && lh > px(0.5) {
            window.paint_quad(
                fill(Bounds::new(point(x0, y), size(w, lh)), bg).corner_radii(radii),
            );
        }
    };
    let same_line = (p1.y - p0.y).abs() < lh * 0.5;
    if same_line {
        paint_band(window, p0.x.min(p1.x), p0.x.max(p1.x), p0.y);
        return;
    }
    let (top, bot) = if p0.y < p1.y { (p0, p1) } else { (p1, p0) };
    // 首行：起点至右沿
    paint_band(window, top.x, bounds.right(), top.y);
    // 中间整行
    let mut y = top.y + lh;
    while y + lh * 0.5 < bot.y {
        paint_band(window, bounds.left(), bounds.right(), y);
        y += lh;
    }
    // 末行：左沿至终点
    paint_band(window, bounds.left(), bot.x, bot.y);
}

/// 可鼠标划词选中的聊天气泡文本元素（保留链接点击、零布局侵入）
pub(super) struct SelectableText {
    owner: u64,
    styled: StyledText,
    raw: SharedString,
    selectable_len: usize,
    links: Vec<(Range<usize>, SharedString)>,
    on_link: Option<OnLink>,
}

impl SelectableText {
    pub(super) fn new(
        owner: u64,
        styled: StyledText,
        raw: SharedString,
        selectable_len: usize,
        links: Vec<(Range<usize>, SharedString)>,
        on_link: Option<OnLink>,
    ) -> Self {
        Self {
            owner,
            styled,
            raw,
            selectable_len,
            links,
            on_link,
        }
    }
}

impl IntoElement for SelectableText {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (layout_id, ()) = self.styled.request_layout(id, inspector_id, window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(id, inspector_id, bounds, &mut (), window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);

        let layout = self.styled.layout().clone();
        let owner = self.owner;
        let active_range = cx
            .try_global::<ChatTextSelection>()
            .filter(|s| s.owner == owner)
            .map(ChatTextSelection::range)
            .filter(|r| !r.is_empty());

        if let Some(range) = active_range {
            let sel_bg = ink(c::SELECTION, cx);
            paint_selection_quads(&layout, range, sel_bg, window);
        }

        self.styled
            .paint(id, inspector_id, bounds, &mut (), &mut (), window, cx);

        // 鼠标按下：单选拖拽、双击选词、三击全选；点在本元素外则清空本元素选区
        let hb_down = hitbox.clone();
        let lay_down = layout.clone();
        let raw_down = self.raw.clone();
        let max_down = self.selectable_len;
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            if hb_down.is_hovered(window) {
                let idx = index_clamped(&lay_down, ev.position, &raw_down, max_down);
                let sel = cx.default_global::<ChatTextSelection>();
                sel.owner = owner;
                sel.text = raw_down.clone();
                if ev.click_count >= 3 {
                    sel.anchor = 0;
                    sel.head = max_down.min(raw_down.len());
                    sel.dragging = false;
                } else if ev.click_count == 2 {
                    let word = word_bounds(&raw_down[..max_down.min(raw_down.len())], idx);
                    sel.anchor = word.start;
                    sel.head = word.end;
                    sel.dragging = false;
                } else {
                    sel.anchor = idx;
                    sel.head = idx;
                    sel.dragging = true;
                }
                // 移开输入框焦点，确保用户松手后直接按 ⌘C / Ctrl+C 命中选区复制
                window.blur(cx);
                cx.stop_propagation();
                window.refresh();
            } else if cx
                .try_global::<ChatTextSelection>()
                .is_some_and(|s| s.owner == owner)
            {
                cx.global_mut::<ChatTextSelection>().clear();
                window.refresh();
            }
        });

        // 鼠标拖动：实时更新选区终点并刷新绘制
        let lay_move = layout.clone();
        let raw_move = self.raw.clone();
        let max_move = self.selectable_len;
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let is_dragging = cx
                .try_global::<ChatTextSelection>()
                .is_some_and(|s| s.owner == owner && s.dragging);
            if !is_dragging {
                return;
            }
            let idx = index_clamped(&lay_move, ev.position, &raw_move, max_move);
            let sel = cx.global_mut::<ChatTextSelection>();
            if sel.head != idx {
                sel.head = idx;
                window.refresh();
            }
        });

        // 鼠标松开：结束拖拽；若零位移单击落在链接区间内则照常打开链接
        let hb_up = hitbox.clone();
        let lay_up = layout;
        let raw_up = self.raw.clone();
        let max_up = self.selectable_len;
        let links_up = self.links.clone();
        let on_link_up = self.on_link.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            let was_dragging = cx
                .try_global::<ChatTextSelection>()
                .is_some_and(|s| s.owner == owner && s.dragging);
            if !was_dragging {
                return;
            }
            let empty_click = {
                let sel = cx.global_mut::<ChatTextSelection>();
                sel.dragging = false;
                sel.anchor == sel.head
            };
            if empty_click
                && hb_up.is_hovered(window)
                && let Some(ref on_link) = on_link_up
            {
                let idx = index_clamped(&lay_up, ev.position, &raw_up, max_up);
                if let Some((_, url)) = links_up.iter().find(|(r, _)| r.contains(&idx)) {
                    on_link(url, window, cx);
                }
            }
            window.refresh();
        });
    }
}
