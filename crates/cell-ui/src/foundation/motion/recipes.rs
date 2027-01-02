// [INPUT]: 依赖 gpui-kit 的 Animation、AnimationElement、AnimationExt（循环的 with_animation）、Element 与 with_element_state（Recipe 自持起步时刻）、App（reduce_motion）、Styled、StyledText、HighlightStyle、Svg、Transformation、radians 与 pulsating_between，motion 的 Transition、bezier、cycle、spring、still、曲线表 ease（shake 段内的 keyboard）、登记表 transition（shake、rise、grow）与位移 offset（rise），theme::mix，tokens 的 motion（扫光一趟 SHIMMER、转圈一周 SPIN、呼吸 motion::pulse）与 role::maker（SHINE_PERIOD · SHINE_BAND），icons 的 Icon::Spinner 与 Icon::ChevronRight。
// [OUTPUT]: 提供 MotionExt（enter · rise · fade_in · shake · throb · breathe）、Recipe（一次性配方的元素）、Enter（含公开的 Enter::shift，浮层与覆盖面板的进退同读）、spin、spinner、shine（逐字扫光）、shimmer（图标流光）与 spring_chevron（90° 弹簧展开箭头）。
// [POS]: motion 里时间归挂载的动词：挂载时放一次的入场、失败的抖动与循环。Zed ui 的 DefaultAnimations 与 CommonAnimationExt 的同形，配方只收 Transition，秒数与曲线随名。值过渡在兄弟 tween.rs。
//        一次性配方（enter、rise、fade_in、shake）走 Recipe：元素状态记起步时刻，不经 GPUI 的 with_animation（它在减弱动效时整段跳）。
//        减弱动效时几何到位、透明度照淡：enter 与 rise 只淡不移，fade_in 照淡，shake 停在终态。
//        挂范式的转场（rise 走 PAGE，enter 常走 MENU）曲线会微过冲：位移照用，透明度一律夹 0..1。
//        循环三件（throb、breathe、spin）与 shine / shimmer 都走 motion::cycle：帧率封顶 STEP_FPS，不逐 vsync 重画整窗；减弱动效时停在静帧。spin 一周 motion.spin（CellCode 0.9 秒）。
//        shake 是 web theme.css 的 animate-shake：左右 SHAKE 五个来回，走满登记表 shake 的秒数，每段 ease::KEYBOARD（CSS 的 animation-timing-function 逐段生效）；宿主每失败一次换一个 id 即重放（web 的 key={shake}）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::{Duration, Instant};

use gpui_kit::{
    Animation, AnimationElement, AnimationExt, AnyElement, App, Bounds, Element, ElementId,
    GlobalElementId, HighlightStyle, Hsla, InspectorElementId, IntoElement, LayoutId,
    ParentElement, Pixels, SharedString, Styled, StyledText, Svg, Transformation, Window, div,
    percentage, pulsating_between, px, radians,
};

use super::{Transition, bezier, cycle, ease, offset, spring, still, transition};
use crate::foundation::icons::Icon;
use crate::foundation::theme::mix;
use crate::foundation::tokens::{
    motion::{self as M, pulse as P},
    role::maker as MK,
};

/// 抖动的左右幅度：间距阶 space 的 4 档（web @keyframes shake 读 --space-4，同值）
const SHAKE: f32 = crate::foundation::tokens::space::_4;
/// 抖动的关键帧：0% · 10% … 90% · 100% 处的位移（web @keyframes shake）
const SHAKE_FRAMES: [f32; 11] = [
    0., -SHAKE, SHAKE, -SHAKE, SHAKE, -SHAKE, SHAKE, -SHAKE, SHAKE, -SHAKE, 0.,
];

/// 进度 t 处的抖动位移：落在哪一段，段内走 ease::KEYBOARD
fn shake_offset(t: f32) -> f32 {
    let x = t.clamp(0., 1.) * 10.;
    let seg = (x as usize).min(9);
    let k = bezier(ease::KEYBOARD, x - seg as f32);
    SHAKE_FRAMES[seg] + (SHAKE_FRAMES[seg + 1] - SHAKE_FRAMES[seg]) * k
}

/// 入场从哪边来、离终点多远（px）。位移落在外边距上，对边同时反向收回，盒的外沿总长不变：兄弟不跟着挪，左上锚与右下锚的绝对定位都推得动。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Enter {
    /// 从下方升上来（菜单、模态的卡、toast）
    FromBelow(f32),
    /// 从上方落下来
    FromAbove(f32),
    /// 从左侧移进来（子菜单）
    FromLeft(f32),
    /// 从右侧移进来（并排与覆盖的 AI 面板）
    FromRight(f32),
}

impl Enter {
    /// 进度 t 处离终点的 (dx, dy)
    fn offset(self, t: f32) -> (f32, f32) {
        let k = 1. - t;
        match self {
            Enter::FromBelow(d) => (0., d * k),
            Enter::FromAbove(d) => (0., -d * k),
            Enter::FromLeft(d) => (-d * k, 0.),
            Enter::FromRight(d) => (d * k, 0.),
        }
    }

    /// 进度 t 处把元素推离终点（外边距，对边反向收回）：t 从 1 退回 0 即原路回落。components::modal、menu、toast 与覆盖面板的进退按进度借它
    pub fn shift<E: Styled>(self, el: E, t: f32) -> E {
        let (dx, dy) = self.offset(t);
        let el = if dx != 0. {
            el.ml(px(dx)).mr(px(-dx))
        } else {
            el
        };
        if dy != 0. {
            el.mt(px(dy)).mb(px(-dy))
        } else {
            el
        }
    }
}

/// 挂载时放一次的入场配方与循环。id 在同一父级里唯一。减弱动效时一次性配方几何到位、透明度照淡，循环停在起点。
pub trait MotionExt: Styled + IntoElement + Sized + 'static {
    /// 淡入并从 from 移到位，走一名转场（web 的 enter：淡入 + 微移）；减弱动效时只淡不移
    fn enter(self, id: impl Into<ElementId>, from: Enter, t: Transition) -> Recipe<Self> {
        Recipe::new(id, self, t.animation(), true, move |el, t| {
            from.shift(el.opacity(t.clamp(0., 1.)), t)
        })
    }

    /// 原地拔起（登记表 rise = PAGE 范式，web RISE 的拔起那一程）：从下方 offset::RISE 升到位并从透明到不透明，不横滑；宿主换 id 即重放（选中一段会话、换到另一段）
    fn rise(self, id: impl Into<ElementId>) -> Recipe<Self> {
        self.enter(id, Enter::FromBelow(offset::RISE), transition::RISE)
    }

    /// 只淡入（遮罩、到达的真图）；减弱动效时照淡
    fn fade_in(self, id: impl Into<ElementId>, t: Transition) -> Recipe<Self> {
        Recipe::new(id, self, t.animation(), true, |el, t| el.opacity(t.clamp(0., 1.)))
    }

    /// 抖一下（web animate-shake）：主动作失败时左右抖五个来回，走满登记表 shake 的秒数；位移落在外边距上，兄弟不挪；减弱动效时不动
    fn shake(self, id: impl Into<ElementId>) -> Recipe<Self> {
        let anim = Animation::new(Duration::from_secs_f32(transition::SHAKE.secs()));
        Recipe::new(id, self, anim, false, |el, t| {
            let dx = shake_offset(t);
            el.ml(px(dx)).mr(px(-dx))
        })
    }

    /// 起伏（发送中的气泡）：不透明度在 0 与 1 之间一趟 SHIMMER 秒地起伏，与发送中扫光同节拍，全应用同一相位
    fn throb(self, id: impl Into<ElementId>) -> AnimationElement<Self> {
        self.with_animation(
            id,
            cycle(M::SHIMMER).with_easing(pulsating_between(0., 1.)),
            |el, v| el.opacity(v),
        )
    }

    /// 呼吸（motion.pulse）：「Agent 在干活」的唯一动效，相位前移四分之一周期，减弱动效时静止在 max。
    fn breathe(self, id: impl Into<ElementId>) -> AnimationElement<Self> {
        let breath = pulsating_between(P::MIN, P::MAX);
        self.with_animation(
            id,
            cycle(P::PERIOD).with_easing(move |d| breath((d + 0.25).fract())),
            |el, v| el.opacity(v),
        )
    }
}

impl<E: Styled + IntoElement + 'static> MotionExt for E {}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 一次性配方：起步时刻存在元素状态里，减弱动效按通道落值
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 挂载时放一次的配方元素：一程走满 anim 的秒数，曲线随名，走完即不再要帧。
/// 减弱动效时几何到位：会淡的配方只放透明度那一半，其余停在终态（GPUI 的 with_animation 在减弱动效时整段跳，故不经它）
pub struct Recipe<E> {
    id: ElementId,
    element: Option<E>,
    anim: Animation,
    fades: bool,
    animator: Box<dyn Fn(E, f32) -> E + 'static>,
}

impl<E> Recipe<E> {
    fn new(
        id: impl Into<ElementId>,
        element: E,
        anim: Animation,
        fades: bool,
        animator: impl Fn(E, f32) -> E + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            element: Some(element),
            anim,
            fades,
            animator: Box::new(animator),
        }
    }
}

impl<E: ParentElement> ParentElement for Recipe<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        if let Some(element) = &mut self.element {
            element.extend(elements);
        }
    }
}

impl<E: Styled + IntoElement + 'static> IntoElement for Recipe<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: Styled + IntoElement + 'static> Element for Recipe<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let reduced = cx.reduce_motion();
        let element = self.element.take().expect("Recipe 每帧只排版一次");
        let (anim, fades, animator) = (&self.anim, self.fades, &self.animator);
        let (mut element, done) = window.with_element_state(
            id.expect("Recipe 自带 id"),
            |start: Option<Instant>, _| {
                let start = start.unwrap_or_else(Instant::now);
                let x = start.elapsed().as_secs_f32() / anim.duration.as_secs_f32().max(1e-3);
                let v = (anim.easing)(x.min(1.));
                let out = match (reduced, fades) {
                    (false, _) => (animator(element, v).into_any_element(), x >= 1.),
                    // 减弱动效：几何到位，透明度照淡
                    (true, true) => (element.opacity(v.clamp(0., 1.)).into_any_element(), x >= 1.),
                    (true, false) => (animator(element, 1.).into_any_element(), true),
                };
                (out, start)
            },
        );
        if !done {
            window.request_animation_frame();
        }
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// 转着的载入圈（web 的 animate-spin）：一圈 motion.spin 秒（CellCode 同值），全应用同一相位；减弱动效时停在起点，即静止的字形
pub fn spin(svg: Svg, id: impl Into<ElementId>) -> AnimationElement<Svg> {
    svg.with_animation(id, cycle(M::SPIN), |svg, t| {
        svg.with_transformation(Transformation::rotate(percentage(t)))
    })
}

/// 载入圈：Spinner 字形经 spin 转起来。转别的字形（Replay）直接调 spin
pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> AnyElement {
    spin(Icon::Spinner.el(size, color), id).into_any_element()
}

/// 逐字扫光（照 CellCode motion::shine）：一道亮带按 SHINE_PERIOD 周期从左扫过整句，每字符按与光带中心的距离在 base 与 lit 间平滑过渡；
/// 减弱动效时退回 base 静字，全应用共享同一相位。
pub fn shine(
    text: impl Into<SharedString>,
    base: Hsla,
    lit: Hsla,
    id: impl Into<ElementId>,
    cx: &App,
) -> AnyElement {
    let text: SharedString = text.into();
    if still(cx) || text.is_empty() {
        return div().text_color(base).child(text).into_any_element();
    }
    let band = MK::SHINE_BAND.max(0.05);
    div()
        .with_animation(id, cycle(MK::SHINE_PERIOD), move |el, raw| {
            // 16 步量化，照 CellCode shine 的低噪扫光节拍
            let t = (raw * 16.0).floor() / 16.0;
            let center = -band + t * (1.0 + 2.0 * band);
            let chars: Vec<(usize, usize)> = text
                .char_indices()
                .map(|(i, c)| (i, i + c.len_utf8()))
                .collect();
            let total = chars.len().max(1) as f32;
            let mut highlights = Vec::with_capacity(chars.len());
            for (idx, (start, end)) in chars.into_iter().enumerate() {
                let u = (idx as f32 + 0.5) / total;
                let dist = ((u - center) / band).abs();
                if dist < 1.0 {
                    let k = 0.5 * (1.0 + (dist * std::f32::consts::PI).cos());
                    let color = mix(base, lit, k * k);
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(color),
                            ..Default::default()
                        },
                    ));
                }
            }
            el.text_color(base)
                .child(StyledText::new(text.clone()).with_highlights(highlights))
        })
        .into_any_element()
}

/// 矢量字形流光（照 CellCode motion::shimmer）：在 base 与 lit 之间按 SHINE_PERIOD 平滑起伏，连接握手与欢迎标用；减弱动效时停在 base
pub fn shimmer(
    svg: Svg,
    base: Hsla,
    lit: Hsla,
    id: impl Into<ElementId>,
    cx: &App,
) -> AnyElement {
    if still(cx) {
        return svg.text_color(base).into_any_element();
    }
    svg.with_animation(
        id,
        cycle(MK::SHINE_PERIOD).with_easing(pulsating_between(0.0, 1.0)),
        move |el, k| el.text_color(mix(base, lit, k)),
    )
    .into_any_element()
}

/// 弹簧展开箭头（照 CellCode paper::spring_chevron）：Icon::ChevronRight 经 transition::GROW 弹簧旋转 0° → 90°
pub fn spring_chevron(
    id: impl Into<ElementId>,
    open: bool,
    size: f32,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let turn = spring(
        id,
        if open { 1.0 } else { 0.0 },
        transition::GROW,
        true,
        window,
        cx,
    );
    Icon::ChevronRight
        .el(size, color)
        .with_transformation(Transformation::rotate(radians(
            turn * std::f32::consts::FRAC_PI_2,
        )))
        .into_any_element()
}
