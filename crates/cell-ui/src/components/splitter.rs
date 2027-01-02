// [INPUT]: 依赖 gpui-kit（gpui 的 div、on_drag 起拖、EmptyView 作空拖影、on_drag_move、mouse_up 与 mouse_up_out、CursorStyle）。
// [OUTPUT]: 提供 ResizeSide（热区骑在 board 的左缘或右缘）、grip（一条透明拖拽热区，不定位）与纯函数 drag_width（由固定的对边与指针算宽）。
// [POS]: components 层的拖宽原语，CellCode ui/float.rs 的 grip 同形。热区透明、悬停与拖拽中光标变形；on_drag 起拖、拖影是 EmptyView，拖动中经 on_move 回调，松手在 mouse_up 与 mouse_up_out 两处都收（落在热区内外都算）。
//        载荷类型由宿主定：Lucy 停靠 board 与工作台页的 AI 面板各一种，类型不同的拖动互不触发。宽度状态、上下限与落盘全归宿主；件只给几何：宿主量好 board 不动的那条边（停靠区的槽框、应用页右沿），拖动中把它与指针交 drag_width。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 拖宽热区：透明、骑缝、载荷泛型，宽度归宿主。

use std::rc::Rc;

use gpui_kit::*;

/// 拖宽热区骑在 board 的哪一侧：不是最右的一块放右缘，是最右一块且左边有邻块放左缘（CellCode ResizeSide）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeSide {
    /// 热区在 board 左缘：往左拖变宽，右缘不动
    Left,
    /// 热区在 board 右缘：往右拖变宽，左缘不动
    Right,
}

/// 一条透明的拖拽热区（CellCode float::grip）：悬停与拖拽中光标都是 cursor；按下即以 value 起拖（拖影是 EmptyView），
/// 拖动中每次移动调 on_move（事件的 bounds 是热区自己的框），松手（热区内外都算）调 end。定位与大小由调用方给
pub fn grip<T: 'static>(
    id: impl Into<ElementId>,
    value: T,
    cursor: CursorStyle,
    on_move: impl Fn(&DragMoveEvent<T>, &mut Window, &mut App) + 'static,
    end: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let end = Rc::new(end);
    let out = end.clone();
    div()
        .id(id)
        .cursor(cursor)
        .on_drag(value, |_, _, _, cx| cx.new(|_| EmptyView))
        .on_drag_move(on_move)
        .on_mouse_up(MouseButton::Left, move |_, window, cx| end(window, cx))
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| out(window, cx))
}

/// 拖宽的唯一算式：anchor 是 board 不动的那条边的窗坐标（热区在右缘即左缘，在左缘即右缘），pointer 是指针横坐标；
/// 宽夹在 min 与 max 之间（max 小过 min 即取 min）。纯函数
pub fn drag_width(side: ResizeSide, anchor: Pixels, pointer: Pixels, min: f32, max: f32) -> f32 {
    let raw = match side {
        ResizeSide::Right => f32::from(pointer - anchor),
        ResizeSide::Left => f32::from(anchor - pointer),
    };
    raw.clamp(min, max.max(min))
}
