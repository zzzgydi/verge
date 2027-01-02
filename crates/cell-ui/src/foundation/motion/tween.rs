// [INPUT]: 依赖 gpui-kit 的 keyed state、帧调度、Global（presence 在走的时刻）、reduce_motion 与 div 的定位，motion 的 Transition（入场与退场两组）、兄弟 clip 的 Clip 与 spring 的 Spring、登记表 transition（fadeIn · fadeOut · page）与位移 offset::PAGE。
// [OUTPUT]: 提供 tween（限时、可打断，曲线随名）、fade（web 的淡入淡出，减弱动效时照淡）、reveal（浮层进退：入场走这一名的入场、退场走它的 close，返不透明度与位移进度，首帧从 0 起步，入场位移可微过冲、透明度夹 0..1，减弱动效时位移到位、透明度照淡）、presence / Push / Layer（保退场身份的换页：两根 PAGE 范式的弹簧，保速度；Layer::place 是换页层唯一的投影）与 settling（任一处换页还在淡：缓存视图的闸）。
// [POS]: motion 里时间归元素的动词：返回这一帧的数，宿主拿它排版或画。限时段存成兄弟 clip.rs 的 Clip，换页存成兄弟 spring.rs 的 Spring，都在宿主视图的 keyed state 里，不复制导航或业务状态。来回切的几何在 spring.rs，元素配方在 recipes.rs。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::time::{Duration, Instant};

use gpui_kit::{
    App, Div, ElementId, Global, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, px,
};

use super::{Clip, Spring, Transition, offset, transition};

/// web 的淡入淡出：变亮走 fadeIn、变暗走 fadeOut；减弱动效时照样淡（只动透明度）。
pub fn fade(key: impl Into<ElementId>, shown: bool, window: &mut Window, cx: &mut App) -> f32 {
    let t = if shown {
        transition::FADE_IN
    } else {
        transition::FADE_OUT
    };
    run(key, if shown { 1. } else { 0. }, t, true, window, cx)
}

/// 浮层的进退：返回这一帧的（不透明度, 位移）。开走 t 的入场（可微过冲），合走 t.close()（零回弹），半路折返从此刻续走；
/// 透明度夹 0..1，减弱动效时位移到位、透明度照淡。
pub fn reveal(
    key: impl Into<ElementId>,
    shown: bool,
    t: Transition,
    window: &mut Window,
    cx: &mut App,
) -> (f32, f32) {
    let leg = if shown { t } else { t.close() };
    let o = run_from(key, 0., if shown { 1. } else { 0. }, leg, true, window, cx);
    (o.clamp(0., 1.), if cx.reduce_motion() { 1. } else { o })
}

/// 可打断的过渡（CSS transition 的语义）：返回这一帧的值，目标变了从此刻起步并走满 t；减弱动效一步到位。
pub fn tween(
    key: impl Into<ElementId>,
    target: f32,
    t: Transition,
    animated: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let animated = animated && !cx.reduce_motion();
    run(key, target, t, animated, window, cx)
}

/// tween 的本体：首次出现直接落在 target；只认 animated，不看减弱动效（fade 借它保留透明度）
fn run(
    key: impl Into<ElementId>,
    target: f32,
    t: Transition,
    animated: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    run_from(key, target, target, t, animated, window, cx)
}

/// keyed state 里一段 Clip 的步进：首次出现落在 initial，随后朝 target 走
fn run_from(
    key: impl Into<ElementId>,
    initial: f32,
    target: f32,
    t: Transition,
    animated: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let state = window.use_keyed_state(key, cx, |_, _| Clip::settled(initial));
    let now = Instant::now();
    let (value, moving) = state.update(cx, |clip, _| {
        step(clip, target, t, animated, now);
        (clip.at(now), clip.moving(now))
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

/// 一段 Clip 朝 target 走一步：animated 即起步或续走，否则落在 target
fn step(clip: &mut Clip, target: f32, t: Transition, animated: bool, now: Instant) {
    if animated {
        clip.to(target, t, now);
    } else {
        *clip = Clip::settled(target);
    }
}

/// 换页往哪推：Forward 推入（新页自右来）、Back 返回（新页自左来）、Cross 交叉淡化（不移）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Push {
    Forward,
    Back,
    Cross,
}

impl Push {
    /// 从方向的符号换：>0 Forward，<0 Back，0 Cross（宿主按栈深或序号之差给）
    pub fn of(dir: f32) -> Self {
        if dir > 0. {
            Push::Forward
        } else if dir < 0. {
            Push::Back
        } else {
            Push::Cross
        }
    }

    /// 新页起步的相对位移（让出的页走向它的反面）
    fn dir(self) -> f32 {
        match self {
            Push::Forward => 1.,
            Push::Back => -1.,
            Push::Cross => 0.,
        }
    }
}

/// 换页保留的是身份与呈现值，不是第二份路由；宿主仍用原实体/原栈画这一页，经 place 摆上
pub struct Layer<K> {
    pub key: K,
    pub opacity: f32,
    pub offset: f32,
    pub active: bool,
}

impl<K> Layer<K> {
    /// 换页层唯一的投影：铺满宿主高，左右同移 offset × offset::PAGE 并乘不透明度；退场层盖 occlude，不抢鼠标。
    pub fn place(&self, body: impl IntoElement) -> Div {
        let o = self.offset * offset::PAGE;
        let page = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(o))
            .right(px(-o))
            .opacity(self.opacity)
            .child(body);
        if self.active {
            page
        } else {
            page.child(div().absolute().inset_0().occlude())
        }
    }
}

/// 一页的两根弹簧：不透明度与相对位移，都走登记表 page（PAGE 范式，带快出初速）
struct Presence<K> {
    key: K,
    opacity: Spring,
    offset: Spring,
}

/// 换页（web 的 AnimatePresence + PUSH，CellCode presence 的弹簧）：位移与透明度各一根 PAGE 弹簧，打断保速度续走，退场落定才丢身份；
/// 透明度夹 0..1；减弱动效时位移到位、透明度照淡。
pub fn presence<K: Copy + Eq + 'static>(
    key: impl Into<ElementId>,
    target: K,
    push: Push,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Layer<K>> {
    let state = window.use_keyed_state(key, cx, |_, _| {
        vec![Presence {
            key: target,
            opacity: Spring::new(1., transition::PAGE),
            offset: Spring::new(0., transition::PAGE),
        }]
    });
    let now = Instant::now();
    let shift = !cx.reduce_motion();
    let direction = push.dir();
    let (layers, moving) = state.update(cx, |pages, _| {
        if !pages.iter().any(|p| p.key == target) {
            pages.push(Presence {
                key: target,
                opacity: Spring::new(0., transition::PAGE),
                offset: Spring::new(if shift { direction } else { 0. }, transition::PAGE),
            });
        }
        let mut moving = false;
        let mut layers = Vec::new();
        pages.retain_mut(|p| {
            let active = p.key == target;
            // 透明度照淡（减弱动效也走）；位移走几何通道，减弱动效即落位
            let fading = p.opacity.step(if active { 1. } else { 0. }, now);
            let sliding = if shift {
                p.offset.step(if active { 0. } else { -direction }, now)
            } else {
                p.offset.snap(0.);
                false
            };
            moving |= fading || sliding;
            let opacity = p.opacity.value().clamp(0., 1.);
            // 退场页的透明度弹簧会微微冲过 0 再回来：落定才丢
            if active || fading || opacity > 0. {
                layers.push(Layer {
                    key: p.key,
                    opacity,
                    offset: p.offset.value(),
                    active,
                });
                true
            } else {
                false
            }
        });
        // 目标页最后画；退场页不抢占当前页的鼠标入口。
        layers.sort_by_key(|p| p.active);
        (layers, moving)
    });
    if moving {
        cx.set_global(Settling(now));
        window.request_animation_frame();
    }
    layers
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 换页在淡：缓存视图的闸
// GPUI 的视图缓存只认盒、裁切与字样，不认祖先的透明度：重放的绘制带着录下那一帧的浓度。
// 任一处 presence 还在走，缓存视图就直接画；落定那一帧（离上一次在走不到 SETTLE_GRACE）也直接画，终态浓度才录进缓存
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 最近一次有 presence 在走的时刻
struct Settling(Instant);

impl Global for Settling {}

/// 落定后仍算「在淡」的余量：盖住最慢的一帧（Windows 上 30 帧档的两帧）
const SETTLE_GRACE: Duration = Duration::from_millis(80);

/// 有换页还在淡（或刚落定）：宿主此刻不走视图缓存，直接画。presence 在祖先的 render 里先调，子视图同一帧读到
pub fn settling(cx: &App) -> bool {
    cx.try_global::<Settling>()
        .is_some_and(|s| s.0.elapsed() < SETTLE_GRACE)
}
