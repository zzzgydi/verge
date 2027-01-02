// [INPUT]: 依赖 gpui-kit 的 Element、Styled、Hitbox、ContentMask、鼠标事件、Window::current_view 与 vendor 补进 GPUI 的 with_rounded_content_mask；依赖 look.rs 的 Rounding、Look、paint_back、paint_front、clip_box。
// [OUTPUT]: 提供 Surface。
// [POS]: primitives::surface 的面元素。它包住任一元素，先画 Look（外影、面体、边，GPU 超椭圆角）再交元素画自己与子元素。裁切的面（Look::clip，或 inner 自己 overflow 非 visible）把子元素裁进面自己的圆角（边以内、同心内角，CellCode 的 clip_corners），内影挪到子元素之上。面画在元素自身的溢出裁切之外，元素自裁不切自己的影。悬停与按下的面体由它跟踪。状态一变只 notify 正在画它的那个视图（GPUI Div 同法），不刷整窗，视图缓存不因悬停作废。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use super::look::{Look, Rounding, clip_box, paint_back, paint_front};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// Surface：包住任一元素（Div、Stateful<Div>），先画 Look 再交给它画自己与子元素。
// 面画在元素自身的溢出裁切之外，故元素 overflow_hidden / 滚动也不切掉自己的影
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 一块面：inner 的布局、交互与子元素原样，长相换成按平滑圆角路径画的 look
pub struct Surface<E> {
    inner: E,
    rounding: Rounding,
    look: Look,
}

impl<E: Element + Styled> Surface<E> {
    /// 给 inner 穿上一块面；有边时边宽进 inner 的布局。
    pub fn new(inner: E, rounding: Rounding, look: Look) -> Self {
        let inner = match look.border {
            Some(b) => inner.border(px(b.width)),
            None => inner,
        };
        Self {
            inner,
            rounding,
            look,
        }
    }

    /// 裁切的面：Look 要求裁（clip），或 inner 自己裁溢出（滚动、overflow_hidden）。圆角盒上的 overflow 一律按面的圆角裁
    fn clips(&mut self) -> bool {
        let overflow = &self.inner.style().overflow;
        let clips = |o: Option<Overflow>| o.is_some_and(|o| o != Overflow::Visible);
        self.look.clip || clips(overflow.x) || clips(overflow.y)
    }
}

/// 按住状态：跨帧记在元素状态里（键是元素的 GlobalElementId）
type Pressed = Rc<Cell<bool>>;

impl<E: Element + Styled> Element for Surface<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = (Option<Hitbox>, E::PrepaintState);

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // 悬停 / 按下的命中盒垫在元素自己的命中盒之下，不挡任何人
        let hitbox = self
            .look
            .interactive()
            .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal));
        // 裁切的面：命中与子元素的布局裁在边以内的矩形（圆角在画时由圆角遮罩补）
        let mask = self.clips().then(|| ContentMask {
            bounds: clip_box(bounds, self.rounding, &self.look).0,
        });
        let inner = window.with_content_mask(mask, |window| {
            self.inner
                .prepaint(id, inspector_id, bounds, layout, window, cx)
        });
        (hitbox, inner)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let clips = self.clips();
        let style = self.inner.style();
        let (hidden, opacity) = (
            style.visibility == Some(Visibility::Hidden),
            style.opacity.unwrap_or(1.),
        );
        if !hidden {
            let face = self.face(id, prepaint.0.as_ref(), window);
            paint_back(
                window,
                bounds,
                self.rounding,
                &self.look,
                face.as_ref(),
                opacity,
                !clips,
            );
        }
        if !clips {
            self.inner.paint(
                id,
                inspector_id,
                bounds,
                layout,
                &mut prepaint.1,
                window,
                cx,
            );
            return;
        }
        // 子元素裁进面自己的圆角（边以内、同心内角）；内影随后压在子元素之上
        let (inner, radii, shape) = clip_box(bounds, self.rounding, &self.look);
        window.with_rounded_content_mask(inner, radii, shape, |window| {
            self.inner.paint(
                id,
                inspector_id,
                bounds,
                layout,
                &mut prepaint.1,
                window,
                cx,
            )
        });
        if !hidden {
            paint_front(window, bounds, self.rounding, &self.look, opacity);
        }
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node)
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(&mut prepaint.1, builder)
    }
}

impl<E: Element + Styled> Surface<E> {
    /// 此刻的面体：按住 > 悬停 > 静止；并挂上「状态一变就重画所在视图」的监听
    fn face(
        &self,
        id: Option<&GlobalElementId>,
        hitbox: Option<&Hitbox>,
        window: &mut Window,
    ) -> Option<Background> {
        let Some(hitbox) = hitbox else {
            return self.look.fill;
        };
        let hovered = hitbox.is_hovered(window);
        // 只作废正在画这块面的视图：整窗 refresh 会连带作废一切缓存视图
        let view = window.current_view();
        let watch = hitbox.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && watch.is_hovered(window) != hovered {
                cx.notify(view);
            }
        });
        let pressed = match (self.look.press, id) {
            (Some(_), Some(id)) => {
                let state = window.with_element_state::<Pressed, _>(id, |s, _| {
                    let s = s.unwrap_or_default();
                    (s.clone(), s)
                });
                let (down, target) = (state.clone(), hitbox.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && e.button == MouseButton::Left
                        && target.is_hovered(window)
                    {
                        down.set(true);
                        cx.notify(view);
                    }
                });
                let up = state.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && up.replace(false) {
                        cx.notify(view);
                    }
                });
                state.get()
            }
            _ => false,
        };
        match (pressed, hovered) {
            (true, _) if self.look.press.is_some() => self.look.press,
            (_, true) if self.look.hover.is_some() => self.look.hover,
            _ => self.look.fill,
        }
    }
}

forward!(Surface);

impl<E: Element + Styled> IntoElement for Surface<E> {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
