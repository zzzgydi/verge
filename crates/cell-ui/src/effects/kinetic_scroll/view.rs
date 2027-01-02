// [INPUT]: 依赖 gpui-kit（Element、IntoElement、Hitbox、Bounds、MouseDown/Move/UpEvent、ScrollWheelEvent、DispatchPhase、Window、App、EntityId），foundation::{palette, theme::ink, tokens::{radius, role::scrollbar}}，primitives::surface::{Look, Rounding, paint_look}，同级 physics::{KineticScroll, Target, NESTED_EDGE_EPS, bar_active}
// [OUTPUT]: 提供 KineticSurface（bar 开关与 Element 实现）与 SurfaceFrame
// [POS]: effects::kinetic_scroll 的 GPUI 渲染与交互层，负责嵌套外层栈追踪、滚轮事件接管与浮动滚动条绘制拖拽
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::time::Instant;

use gpui_kit::{
    AnyElement, App, Bounds, DispatchPhase, Element, ElementId, EntityId, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollWheelEvent, Window, point, px, size,
};

use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::radius;
use crate::foundation::tokens::role::scrollbar as bar;
use crate::primitives::surface::{Look, Rounding, paint_look};

use super::physics::{KineticScroll, NESTED_EDGE_EPS, Target, bar_active};

// 绘制中的外层栈：目标在谁的 paint 里画，谁就是它的外层
thread_local! {
    static PAINTING: RefCell<Vec<KineticScroll>> = const { RefCell::new(Vec::new()) };
}

/// 一帧的条：拇指盒、条带盒（拖与悬停的命中区）、拇指可走的行程与最大可滚距离
#[derive(Clone, Copy)]
struct BarFrame {
    thumb: Bounds<Pixels>,
    strip: Bounds<Pixels>,
    track_top: f32,
    travel: f32,
    max: f32,
}

impl BarFrame {
    /// 视口不溢出即没有条
    fn measure(target: &Target) -> Option<Self> {
        let (view, top, max) = target.bar_metrics()?;
        let view_h = f32::from(view.size.height);
        if max <= NESTED_EDGE_EPS || view_h <= 0.0 {
            return None;
        }
        let track_top = f32::from(view.origin.y) + bar::INSET;
        let track_h = (view_h - bar::INSET * 2.0).max(0.0);
        let thumb_h = (track_h * view_h / (view_h + max))
            .max(bar::MIN_THUMB)
            .min(track_h);
        let travel = (track_h - thumb_h).max(0.0);
        let y = track_top + travel * (top / max).clamp(0.0, 1.0);
        let right = f32::from(view.origin.x + view.size.width);
        let strip_w = bar::WIDTH + bar::INSET * 2.0;
        Some(Self {
            thumb: Bounds::new(
                point(px(right - bar::INSET - bar::WIDTH), px(y)),
                size(px(bar::WIDTH), px(thumb_h)),
            ),
            strip: Bounds::new(
                point(px(right - strip_w), view.origin.y),
                size(px(strip_w), view.size.height),
            ),
            track_top,
            travel,
            max,
        })
    }

    /// 指针纵坐标 y、按在拇指上 grab 处时的已滚距离
    fn top_at(&self, y: f32, grab: f32) -> f32 {
        if self.travel <= 0.0 {
            return 0.0;
        }
        ((y - grab - self.track_top) / self.travel).clamp(0.0, 1.0) * self.max
    }
}

/// 包住滚动目标、接管纵向滚轮的轻阻尼容器元素
pub struct KineticSurface {
    scroll: KineticScroll,
    target: Target,
    bar: bool,
    child: AnyElement,
}

impl KineticSurface {
    pub(super) fn new(scroll: KineticScroll, target: Target, child: impl IntoElement) -> Self {
        Self {
            scroll,
            target,
            bar: false,
            child: child.into_any_element(),
        }
    }

    /// 叠一条浮动滚动条（宽 4、离边 4、三态色、可拖）
    pub fn bar(mut self) -> Self {
        self.bar = true;
        self
    }
}

impl IntoElement for KineticSurface {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// prepaint 留给 paint 的：整盒命中区与这一帧的条
pub struct SurfaceFrame {
    hitbox: Hitbox,
    bar: Option<(BarFrame, Hitbox)>,
}

impl Element for KineticSurface {
    type RequestLayoutState = ();
    type PrepaintState = SurfaceFrame;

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
    ) -> SurfaceFrame {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        // 条量在子盒 prepaint 之后：ScrollHandle 与 ListState 的盒与偏移这时才是本帧的
        let bar = self
            .bar
            .then(|| BarFrame::measure(&self.target))
            .flatten()
            .map(|f| (f, window.insert_hitbox(f.strip, HitboxBehavior::Normal)));
        SurfaceFrame { hitbox, bar }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        frame: &mut SurfaceFrame,
        window: &mut Window,
        cx: &mut App,
    ) {
        // 目标在谁的 paint 里画，谁就是它的外层（列表也认：侧栏滚动盒里的会话列表）；deferred 浮层在主树之后画，栈已空
        let outer = PAINTING.with(|p| p.borrow().last().cloned());
        PAINTING.with(|p| p.borrow_mut().push(self.scroll.clone()));
        self.child.paint(window, cx);
        PAINTING.with(|p| p.borrow_mut().pop());

        let view = window.current_view();
        if let Some((bar, strip)) = frame.bar.as_ref() {
            self.paint_bar(*bar, strip, view, window, cx);
        }

        let scroll = self.scroll.clone();
        let target = self.target.clone();
        let hitbox_id = frame.hitbox.id;
        window.on_mouse_event(move |ev: &ScrollWheelEvent, phase, window, cx| {
            // 嵌套内层在 Capture 先裁决：归己即停播；让出则在 Bubble 由外层（监听登记在子树之后，先被调到）接管，内层原生滚动盒零位移
            let handled = match &outer {
                Some(outer) => {
                    phase == DispatchPhase::Capture
                        && hitbox_id.should_handle_scroll(window)
                        && scroll.on_nested_wheel(ev, &target, outer, view, window, cx)
                }
                None => {
                    phase == DispatchPhase::Bubble
                        && hitbox_id.should_handle_scroll(window)
                        && scroll.on_wheel(ev, &target, view, window, cx)
                }
            };
            if handled {
                cx.stop_propagation();
            }
        });
    }
}

impl KineticSurface {
    /// 画拇指，挂悬停、拖条与回落闹钟
    fn paint_bar(
        &self,
        bar: BarFrame,
        strip: &Hitbox,
        view: EntityId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (active, hover) = {
            let s = self.scroll.0.borrow();
            (s.drag.is_some(), s.bar_hover)
        };
        let recent = self.scroll.recently_scrolled(bar_active());
        let tone = if active || recent {
            c::SCROLLBAR_ACTIVE
        } else if hover {
            c::SCROLLBAR_HOVER
        } else {
            c::SCROLLBAR
        };
        paint_look(
            window,
            bar.thumb,
            Rounding::squircle(radius::XS),
            &Look::new().fill(ink(tone, cx)),
            cx,
        );
        if recent && !active {
            self.scroll.arm_bar_alarm(view, cx);
        }

        // 按下：落在拇指上即按住处拖，落在条带别处即让拇指中点跳到指针再拖
        let (scroll, target, strip_id) = (self.scroll.clone(), self.target.clone(), strip.id);
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || ev.button != MouseButton::Left
                || !strip_id.is_hovered(window)
            {
                return;
            }
            let y = f32::from(ev.position.y);
            let thumb_top = f32::from(bar.thumb.origin.y);
            let thumb_h = f32::from(bar.thumb.size.height);
            let grab = if (thumb_top..thumb_top + thumb_h).contains(&y) {
                y - thumb_top
            } else {
                thumb_h / 2.0
            };
            {
                let mut s = scroll.0.borrow_mut();
                s.halt();
                s.drag = Some(grab);
                s.last_input_at = Some(Instant::now());
            }
            if let Target::List(list) = &target {
                list.scrollbar_drag_started();
            }
            target.drag_to(bar.top_at(y, grab));
            cx.notify(view);
            cx.stop_propagation();
        });

        // 拖动跟指针；不拖时只在进出条带时重画
        let (scroll, target, strip_id) = (self.scroll.clone(), self.target.clone(), strip.id);
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let grab = scroll.0.borrow().drag;
            if let Some(grab) = grab {
                if ev.pressed_button == Some(MouseButton::Left) {
                    scroll.0.borrow_mut().last_input_at = Some(Instant::now());
                    target.drag_to(bar.top_at(f32::from(ev.position.y), grab));
                    cx.notify(view);
                    cx.stop_propagation();
                    return;
                }
            }
            let over = strip_id.is_hovered(window);
            let mut s = scroll.0.borrow_mut();
            if s.bar_hover != over {
                s.bar_hover = over;
                cx.notify(view);
            }
        });

        // 松开：收拖
        let (scroll, target) = (self.scroll.clone(), self.target.clone());
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble || scroll.0.borrow().drag.is_none() {
                return;
            }
            {
                let mut s = scroll.0.borrow_mut();
                s.drag = None;
                s.last_input_at = Some(Instant::now());
            }
            if let Target::List(list) = &target {
                list.scrollbar_drag_ended();
            }
            cx.notify(view);
        });
    }
}
