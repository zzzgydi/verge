// [INPUT]: 依赖 gpui-kit（gpui 的 Element 外壳、vendor 补进 Window 的 with_glyph_veil 与 GlyphInk · GlyphKeep · GlyphVeil、Global、后台计时器与 refresh_windows），std 的 RandomState（系统随机源取的 SipHash 钥匙），
//          foundation::motion 的 bezier、ease::MONOTONE 与几何通道 shifts，foundation::tokens 的 motion::privacy（过渡秒数 SWEEP 与波的展开 SPREAD），primitives::surface 的 Rounding 与 crate 内的 paint_fill（圆头钉笔画的胶囊与圆点）。
// [OUTPUT]: 提供 on（隐私模式开着没有）、toggle（开合，起一段过渡）、local（整体进度折成按位置错开的那一份）、veiled（把一片界面包进面纱：里面画的每个字都换成圆头钉笔画）、
//           Stroke 与 strokes（一枚字形换成哪几笔，纯函数）与外壳元素 Veiled。
// [POS]: components 层隐私模式的唯一出处，CellCode ui/privacy.rs 的逐式移植，给录屏用：宿主页头行右排第一枚眼睛钮调 toggle。
//        目标是「看得出这里有字、看不出是什么字」，又不糊成一团：像一片圆头圆脑的楔形文字。做法在字形一级，不认哪种控件：veiled 包住一片界面，画它时经 vendor 的 with_glyph_veil 挂一张面纱，
//        那一片里谁画字（会话列表、对话时间线、Agent 停靠 board、输入框），每个字形落笔前都先问面纱；面纱在字形处画几笔代替它，并答原字形留几成浓度。加一片界面只加一处 veiled，画字的代码一行不改。
//        笔画：一枚字形换成一簇圆头钉（一颗圆头接一根胶囊杆，横或竖）加一颗圆点或一根短杆。换成哪一簇由一把钥匙、字形号与横坐标经 SipHash 定：钥匙在每次从全清开启时由系统随机源新取，只在内存里、不落盘；
//        不看纵坐标，竖向滚动时笔画不闪；宽字（中日文）画两簇。只动字：底、图标、图片、卡、光标与选区照旧清晰；emoji 没有字色，浓度不到一半即不画。
//        过渡：开与合都走 motion.privacy 的 SWEEP 秒，是一道按字在窗里的高度先后起步的波（local），原字淡出、笔画从圆头处长出杆。几何通道关着（减弱动效）时一步到位。
//        帧与内存：状态只有一份小 Global（开合、起点、起步时刻、代次、钥匙），不落盘，重开即不遮。过渡期间 toggle 起一条驱动循环每帧 refresh 整窗（缓存视图不 refresh 不重建），落定即退出；中途再点即换代，旧循环见代次不对自己退出。
//        画的一侧不留跨帧状态：面纱是这一帧的一枚闭包，画完即丢；没遮着时 veiled 原样交回子元素，不多一层元素。web 的同义开关是 ui/privacy.tsx（CSS 的 -webkit-text-security）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 隐私模式：录屏时把一片界面里的字换成圆头钉笔画。

use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::foundation::motion::{self, bezier, ease};
use crate::foundation::tokens::motion::privacy::{SPREAD, SWEEP};
use crate::primitives::surface::{Rounding, paint_fill};

/// 笔画的浓度：比原字淡一点，成片时不抢眼
const INK: f32 = 0.78;
/// 杆的粗细（字号的倍数）与下限（点）
const STEM: f32 = 0.15;
const STEM_MIN: f32 = 1.5;
/// 圆头的直径是杆粗的几倍
const HEAD: f32 = 1.75;
/// 一簇笔画占的高（字号的倍数）：自基线往上
const RISE: f32 = 0.68;
/// 一簇至少这么宽（字号的倍数）：窄字（i、l、句点）也换成一整簇
const CELL_MIN: f32 = 0.5;
/// 栅格宽过这么多（字号的倍数）即宽字，画两簇
const WIDE: f32 = 0.85;

/// 驱动循环一拍多久：一帧
const TICK: Duration = Duration::from_millis(16);

/// 开合的状态。进度是时间的纯函数：从 from 走向目标（on 即 1，否则 0），走满全程要 SWEEP 秒
struct Privacy {
    on: bool,
    from: f32,
    since: Instant,
    /// 每次开合加一：旧的驱动循环见它变了即退出
    epoch: u64,
    /// 这一次遮的钥匙：从全清到开启时由系统随机源新取，只在内存里
    key: RandomState,
}

impl Global for Privacy {}

impl Privacy {
    /// 此刻的进度，0 到 1，线性
    fn progress(&self, now: Instant) -> f32 {
        let step = now.saturating_duration_since(self.since).as_secs_f32() / SWEEP;
        if self.on {
            (self.from + step).min(1.)
        } else {
            (self.from - step).max(0.)
        }
    }
}

/// 隐私模式开着没有（过渡的目标）：页头行的眼睛钮按它换 Eye 与 EyeOff
pub fn on(cx: &App) -> bool {
    cx.try_global::<Privacy>().is_some_and(|p| p.on)
}

/// 这一帧的整体进度（0 没遮，1 遮住，线性）与钥匙：没遮着即 None
fn state(cx: &App) -> Option<(f32, RandomState)> {
    let privacy = cx.try_global::<Privacy>()?;
    let progress = privacy.progress(Instant::now());
    (progress > 0.).then(|| (progress, privacy.key.clone()))
}

/// 把整体进度折成某一处的进度：phase 是那一处在波里的位置（0 最先、1 最后），波头到波尾占整段过渡的 SPREAD；出来的值走全站单调曲线
pub fn local(progress: f32, phase: f32) -> f32 {
    let head = SPREAD * phase.clamp(0., 1.);
    bezier(
        ease::MONOTONE,
        ((progress - head) / (1. - SPREAD)).clamp(0., 1.),
    )
}

/// 开合隐私模式：从此刻画着的进度起步走向另一头，并起一条驱动循环每帧 refresh 整窗，落定即退出。几何通道关着时一步到位
pub fn toggle(cx: &mut App) {
    let now = Instant::now();
    let (was_on, at, epoch, key) = cx
        .try_global::<Privacy>()
        .map_or((false, 0., 0, None), |p| {
            (p.on, p.progress(now), p.epoch, Some(p.key.clone()))
        });
    // 换钥匙只在全清时：过渡走到一半又点回来，画着的笔画不跳
    let key = key.filter(|_| at > 0.).unwrap_or_default();
    let on = !was_on;
    let animated = motion::shifts(cx);
    let from = if animated { at } else { f32::from(u8::from(on)) };
    let epoch = epoch + 1;
    cx.set_global(Privacy {
        on,
        from,
        since: now,
        epoch,
        key,
    });
    cx.refresh_windows();
    if !animated {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            // 换了代（中途又点了一次）即退出；否则再画一帧，落定的那一帧画完即退出
            let going = cx.update(|cx| {
                let Some(p) = cx.try_global::<Privacy>() else {
                    return false;
                };
                if p.epoch != epoch {
                    return false;
                }
                let settled = p.progress(Instant::now()) == f32::from(u8::from(p.on));
                cx.refresh_windows();
                !settled
            });
            if !going {
                break;
            }
        }
    })
    .detach();
}

/// splitmix64 的一步：把一个数搅匀
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 一笔：一簇的单位框里（x 向右、y 向下，各 0 到 1）的一根杆，从 from 到 to（横或竖），head 即 from 那一端戴一颗圆头。from 与 to 重合即一颗圆点
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// 起点（戴圆头的那一端）
    pub from: (f32, f32),
    /// 终点
    pub to: (f32, f32),
    /// 起点戴不戴圆头
    pub head: bool,
}

impl Stroke {
    /// 横着的杆（圆点两样都算）
    fn flat(&self) -> bool {
        self.from.1 == self.to.1
    }
}

/// 散列的 16 位折进 lo 到 hi
fn unit(h: u64, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * ((h & 0xFFFF) as f32 / 65535.)
}

/// 一根圆头钉：flat 定横竖，杆至少占半个框，圆头在哪一端由散列定
fn nail(h: u64, flat: bool) -> Stroke {
    let across = unit(h >> 8, 0.08, 0.92);
    let (lo, hi) = if h & 2 == 0 {
        (0.04, unit(h >> 40, 0.6, 1.))
    } else {
        (unit(h >> 40, 0., 0.4), 0.96)
    };
    let (from, to) = if h & 4 == 0 { (lo, hi) } else { (hi, lo) };
    if flat {
        Stroke {
            from: (from, across),
            to: (to, across),
            head: true,
        }
    } else {
        Stroke {
            from: (across, from),
            to: (across, to),
            head: true,
        }
    }
}

/// 一颗圆点
fn dot(h: u64) -> Stroke {
    let at = (unit(h >> 8, 0.1, 0.9), unit(h >> 24, 0.1, 0.9));
    Stroke {
        from: at,
        to: at,
        head: true,
    }
}

/// 一枚字形换成哪几笔：两到三笔，由散列定。第一笔恒是一根圆头钉，其后是与它垂直的另一根钉、一根短杆或一颗圆点；三成的字多一颗圆点
pub fn strokes(hash: u64) -> [Option<Stroke>; 3] {
    let first = nail(hash, hash & 1 == 0);
    let h2 = mix(hash);
    let second = match h2 % 3 {
        0 => nail(h2 >> 2, !first.flat()),
        // 一根短杆：没有圆头，与第一根垂直
        1 => {
            let (across, lo) = (unit(h2 >> 8, 0.15, 0.85), unit(h2 >> 24, 0.05, 0.5));
            let hi = lo + 0.4;
            if first.flat() {
                Stroke {
                    from: (across, lo),
                    to: (across, hi),
                    head: false,
                }
            } else {
                Stroke {
                    from: (lo, across),
                    to: (hi, across),
                    head: false,
                }
            }
        }
        _ => dot(h2),
    };
    let h3 = mix(h2);
    let third = (h3 % 10 < 3).then(|| dot(h3));
    [Some(first), Some(second), third]
}

/// 画一个胶囊：两端圆心是 a 与 b，粗 thick；a 与 b 重合即一颗圆
fn pill(window: &mut Window, a: (f32, f32), b: (f32, f32), thick: f32, color: Hsla) {
    let origin = point(px(a.0.min(b.0) - thick / 2.), px(a.1.min(b.1) - thick / 2.));
    let bounds = Bounds::new(
        origin,
        size(px((a.0 - b.0).abs() + thick), px((a.1 - b.1).abs() + thick)),
    );
    paint_fill(window, bounds, Rounding::capsule(), color);
}

/// 画一簇：单位框落在 cell 上，杆从圆头那一端按 grow（0 到 1）长出
fn cluster(window: &mut Window, cell: Bounds<Pixels>, hash: u64, stem: f32, color: Hsla, grow: f32) {
    let (x0, y0) = (f32::from(cell.origin.x), f32::from(cell.origin.y));
    let (w, h) = (f32::from(cell.size.width), f32::from(cell.size.height));
    // 圆头与杆都收在框里：端点先内缩半个圆头
    let head = stem * HEAD;
    let at = |(u, v): (f32, f32)| {
        (
            x0 + head / 2. + u * (w - head).max(0.),
            y0 + head / 2. + v * (h - head).max(0.),
        )
    };
    for stroke in strokes(hash).into_iter().flatten() {
        let (from, end) = (at(stroke.from), at(stroke.to));
        if stroke.from != stroke.to {
            let tip = (
                from.0 + (end.0 - from.0) * grow,
                from.1 + (end.1 - from.1) * grow,
            );
            pill(window, from, tip, stem, color);
        }
        if stroke.head {
            pill(window, from, from, head, color);
        }
    }
}

/// 这一帧的面纱：progress 是整体进度，floor 是窗的高（波按字形在窗里的高度错开）
fn veil(progress: f32, key: RandomState, floor: f32) -> GlyphVeil {
    Rc::new(move |window: &mut Window, ink: GlyphInk| {
        let e = local(progress, f32::from(ink.origin.y) / floor);
        if e <= 0. {
            return GlyphKeep::from(1.);
        }
        let font = f32::from(ink.font_size);
        let width = f32::from(ink.width);
        let stem = (font * STEM).max(STEM_MIN);
        // emoji 没有字色：取此处继承来的字色
        let base = if ink.color.a > 0. {
            ink.color
        } else {
            window.text_style().color
        };
        let color = base.opacity(INK * e);
        let rise = font * RISE;
        let top = f32::from(ink.origin.y) - rise;
        // 横坐标取整到点：同一处每帧同一副；不看纵坐标，竖向滚动不闪
        let column = f32::from(ink.origin.x).round() as i64 as u64;
        let hash = key.hash_one((ink.glyph, column));
        let clusters = if width > font * WIDE { 2 } else { 1 };
        let span = width.max(font * CELL_MIN) / clusters as f32;
        for i in 0..clusters {
            let cell = Bounds::new(
                point(ink.origin.x + px(span * i as f32), px(top)),
                size(px(span), px(rise)),
            );
            cluster(window, cell, mix(hash ^ i as u64), stem, color, e);
        }
        GlyphKeep::from(1. - e)
    })
}

/// 把一片界面包进面纱：没遮着即原样交回，否则交 Veiled，里面画的每个字都换成笔画
pub fn veiled(child: impl IntoElement, cx: &App) -> AnyElement {
    let child = child.into_any_element();
    match state(cx) {
        None => child,
        Some((progress, key)) => Veiled {
            child,
            progress,
            key,
        }
        .into_any_element(),
    }
}

/// 透明的外壳：排版与预绘原样转给子元素（盒就是子元素的盒），只在画它时挂上面纱。不持任何跨帧的状态
pub struct Veiled {
    child: AnyElement,
    /// 这一帧的整体进度
    progress: f32,
    /// 这一次遮的钥匙
    key: RandomState,
}

impl IntoElement for Veiled {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Veiled {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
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
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let floor = f32::from(window.viewport_size().height).max(1.);
        window.with_glyph_veil(Some(veil(self.progress, self.key.clone(), floor)), |window| {
            self.child.paint(window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn every_veil_has_its_own_key() {
        let (a, b) = (RandomState::new(), RandomState::new());
        let same = (0..64u64)
            .filter(|&i| a.hash_one((7u32, i)) == b.hash_one((7u32, i)))
            .count();
        assert_eq!(same, 0);
        assert_eq!(a.hash_one((7u32, 3u64)), a.clone().hash_one((7u32, 3u64)));
    }
}
