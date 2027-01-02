// [INPUT]: 依赖 std::rc::Rc，std::time::Instant，gpui-kit（div、Anchor、MouseDownEvent、MouseMoveEvent、MouseUpEvent、MouseButton、SharedString、AnyElement、Window、App），components::tip::floating_card_layer，foundation::motion::{self, tier}，foundation::palette（FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · EXCITE · POPOVER），foundation::theme::{ink, ink_alpha}，foundation::tokens::{self, role::maker as MK}，primitives::{dsl, skin::{hairline_strong, popover}, surface::Look}。
// [OUTPUT]: 提供 TurnNavItem（单轮导航项：索引与预览文案）与 TurnNavRail（左缘细线轮次导轨：≥2 轮才显示、2pt 刻线、6/9.5/22pt 悬停波峰含 ±1..3 邻项衰减 0.7/0.4/0.2、2s 静置淡至 0.42、悬停预览浮卡经 components::tip::floating_card_layer、点击与拖拽直达对应轮次）。
// [POS]: maker/ 的左缘轮次缩略导轨，照 CellCode agent/nav_rail.rs 1:1 移植。不直接使用 deferred/anchored，浮卡经 components::tip 统一进 layer::OVERLAY（严格遵守 desktop-layer-only-cell）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use crate::components::tip::floating_card_layer;
use crate::foundation::{
    motion::{self, tier},
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, role::maker as MK},
};
use crate::primitives::{dsl::*, skin, surface::Look};

/// 轮次选中回调：交出轮次下标
pub type OnSelectTurn = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// 单轮导航数据
#[derive(Clone, Debug)]
pub struct TurnNavItem {
    pub index: usize,
    pub preview: SharedString,
}

impl TurnNavItem {
    pub fn new(index: usize, preview: impl Into<SharedString>) -> Self {
        Self {
            index,
            preview: preview.into(),
        }
    }
}

#[derive(Clone, Copy)]
struct RailState {
    hovered: Option<usize>,
    dragging: bool,
    last_active: Instant,
}

impl Default for RailState {
    fn default() -> Self {
        Self {
            hovered: None,
            dragging: false,
            last_active: Instant::now(),
        }
    }
}

/// 悬停波峰的邻项衰减权重（±0: 1.0, ±1: 0.7, ±2: 0.4, ±3: 0.2）
fn neighbor_decay(dist: usize) -> f32 {
    match dist {
        0 => 1.0,
        1 => 0.7,
        2 => 0.4,
        3 => 0.2,
        _ => 0.0,
    }
}

/// 左缘轮次导轨（≥ 2 轮时浮于时间线左侧，点击与拖拽直达对应轮次）
#[derive(IntoElement)]
pub struct TurnNavRail {
    id: ElementId,
    items: Vec<TurnNavItem>,
    active_index: usize,
    on_select: Option<OnSelectTurn>,
}

impl TurnNavRail {
    pub fn new(id: impl Into<ElementId>, items: Vec<TurnNavItem>, active_index: usize) -> Self {
        Self {
            id: id.into(),
            items,
            active_index,
            on_select: None,
        }
    }

    pub fn on_select(
        mut self,
        f: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for TurnNavRail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // 少于 2 轮不占画面（照 CellCode nav_rail_shown）
        if self.items.len() < 2 {
            return div().into_any_element();
        }

        let state = window.use_keyed_state((self.id.clone(), "nav-rail"), cx, |_, _| {
            RailState::default()
        });
        let snap = *state.read(cx);
        let idle_elapsed = snap.last_active.elapsed().as_secs_f32();
        let is_awake = snap.hovered.is_some() || snap.dragging || idle_elapsed < MK::RAIL_IDLE_DELAY;

        let rail_opacity = motion::spring_value(
            ElementId::from((self.id.clone(), "rail-alpha")),
            if is_awake { 1.0 } else { MK::RAIL_IDLE_ALPHA },
            tier::QUICK,
            window,
            cx,
        )
        .clamp(MK::RAIL_IDLE_ALPHA, 1.0);

        let active_col = ink(c::EXCITE, cx);
        let rest_col = ink_alpha(c::MUTED_FOREGROUND, 0.55, cx);
        let hover_col = ink(c::FOREGROUND, cx);

        let mut rows: Vec<AnyElement> = Vec::with_capacity(self.items.len());
        for (i, item) in self.items.iter().enumerate() {
            let is_active = i == self.active_index;
            let wave = snap
                .hovered
                .map_or(0.0, |h| neighbor_decay(h.abs_diff(i)));
            let base_w = if is_active {
                MK::RAIL_TICK_ACTIVE
            } else {
                MK::RAIL_TICK_REST
            };
            let target_w = base_w + (MK::RAIL_TICK_PEAK - base_w) * wave;
            let cur_w = motion::spring_value(
                ElementId::from((self.id.clone(), format!("tick-w-{i}"))),
                target_w,
                tier::CONTROL,
                window,
                cx,
            )
            .max(MK::RAIL_TICK_REST);

            let tick_color = if is_active {
                active_col
            } else if wave > 0.5 {
                hover_col
            } else {
                rest_col
            };

            let show_preview = snap.hovered == Some(i) && !item.preview.is_empty();
            let preview_overlay = show_preview.then(|| {
                let card = hstack(tokens::space::_6)
                    .ml_n(tokens::space::_8)
                    .max_w_n(tokens::width::_240)
                    .pxy(tokens::space::_10, tokens::space::_6)
                    .type_style(style::LABEL)
                    .child(
                        div()
                            .fixed_box()
                            .type_style(style::LABEL_MEDIUM.tabular())
                            .faint_fg(cx)
                            .child(format!("{:02}", item.index + 1)),
                    )
                    .child(div().grow().truncate().fg(cx).child(item.preview.clone()))
                    .squircle_look(
                        tokens::radius::MD,
                        Look::new()
                            .fill(ink(c::POPOVER, cx))
                            .border(tokens::role::line::HAIRLINE, skin::hairline_strong(cx))
                            .shadows(skin::popover(cx)),
                    );
                floating_card_layer(Anchor::LeftCenter, card)
            });

            let st_hover = state.clone();
            let st_down = state.clone();
            let st_move = state.clone();
            let st_up = state.clone();
            let on_select_down = self.on_select.clone();
            let on_select_move = self.on_select.clone();
            let target_idx = item.index;

            let item_row = row()
                .id(ElementId::from((self.id.clone(), format!("rail-item-{i}"))))
                .relative()
                .w_n(MK::RAIL_WIDTH)
                .py_n(tokens::space::_4)
                .pl_n(tokens::space::_4)
                .cursor_pointer()
                .on_hover(move |hovered, _, cx| {
                    st_hover.update(cx, |s, cx| {
                        if *hovered {
                            s.hovered = Some(i);
                            s.last_active = Instant::now();
                        } else if s.hovered == Some(i) {
                            s.hovered = None;
                            s.last_active = Instant::now();
                        }
                        cx.notify();
                    });
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    st_down.update(cx, |s, cx| {
                        s.dragging = true;
                        s.hovered = Some(i);
                        s.last_active = Instant::now();
                        cx.notify();
                    });
                    if let Some(cb) = &on_select_down {
                        cb(target_idx, window, cx);
                    }
                })
                .on_mouse_move(move |_, window, cx| {
                    let is_drag = st_move.read(cx).dragging;
                    if is_drag {
                        st_move.update(cx, |s, cx| {
                            s.hovered = Some(i);
                            s.last_active = Instant::now();
                            cx.notify();
                        });
                        if let Some(cb) = &on_select_move {
                            cb(target_idx, window, cx);
                        }
                    }
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    st_up.update(cx, |s, cx| {
                        s.dragging = false;
                        s.last_active = Instant::now();
                        cx.notify();
                    });
                })
                .child(div().wh(cur_w, MK::RAIL_TICK).round_full().bg(tick_color))
                .children(preview_overlay);
            rows.push(item_row.into_any_element());
        }

        col()
            .id(self.id)
            .items_start()
            .justify_center()
            .py_n(tokens::space::_8)
            .opacity(rail_opacity)
            .children(rows)
            .into_any_element()
    }
}
