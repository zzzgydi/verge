// [INPUT]: 依赖 gpui-kit（gpui 的 div、relative、AnimationExt 与 RenderOnce），foundation::palette 与 theme 的 ink_alpha（前景墨的透明阶），foundation::tokens 的 skeleton（条高、条距、宽区间、呼吸的不透明度两端 BREATH_LOW · BREATH_HIGH、错相 BREATH_PHASE 与一周秒数 BREATH）与 radius（条的圆角 sm），foundation::motion 的 cycle（同步时钟、帧率封顶 STEP_FPS 的循环）与 still（减弱动效持续效果通道），primitives::surface 的 Look、Rounding、SurfaceExt（条按平滑圆角路径画）。
// [OUTPUT]: 提供 SkeletonText。它是等一段文字时铺的几条骨架线。
// [POS]: components 层的等待原语，CellCode ui/skeleton.rs 的整块呼吸范式：列表与段落等接口时铺骨架（镜像真实布局，落地不跳）。条高 LINE、条距 TEXT_GAP、sm 圆角；前几行宽在 BODY_MIN–100%，末行在 LAST_MIN–LAST_MAX（段落的末行本来不满）。
//        色是前景墨的透明阶：整条的不透明度按余弦在 BREATH_LOW 与 BREATH_HIGH 之间起伏，亮暗与任何底自洽；一周 BREATH 秒，第 i 条错相 i × BREATH_PHASE，由上而下成一道柔和的波。
//        时钟经 motion::cycle 同步、帧率封顶 STEP_FPS，不逐 vsync 重画整窗。减弱动态效果时不呼吸，静止在 BREATH_LOW。宽由 seed 定，渲染之间稳定，同屏几段错落。
//        web 的 .cell-skeleton 仍是扫光，web 照桌面换范式另起一片。MessageRowSkeleton 是带头像的列表行骨架，这件只管没有头像的文字段落。宽归祖先，左右内距由宿主给。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::motion;
use crate::foundation::{
    palette as c,
    theme::ink_alpha,
    tokens::{radius, skeleton as K},
};
use crate::primitives::{dsl::*, surface::Look};

/// 一段文字的骨架：lines 条（缺省 3），末行明显更短
#[derive(IntoElement)]
pub struct SkeletonText {
    seed: usize,
    lines: usize,
}

impl SkeletonText {
    /// seed 决定各条的宽（同屏几段给不同的 seed 即错落）。
    pub fn new(seed: usize) -> Self {
        Self { seed, lines: 3 }
    }
    /// 条数，至少一条。
    pub fn lines(mut self, n: usize) -> Self {
        self.lines = n.max(1);
        self
    }
}

/// seed 与行号定出的 [0, 1) 里的一个数（k 区分用途）
fn pick(seed: usize, i: usize, k: usize) -> f32 {
    ((seed * 37 + i * 53 + k * 71) % 101) as f32 / 101.
}

/// 呼吸到 t（一周的比例）时的不透明度：余弦起伏，t = 0 落在 BREATH_LOW
fn breath(t: f32) -> f32 {
    let wave = 0.5 - 0.5 * (t * std::f32::consts::TAU).cos();
    K::BREATH_LOW + (K::BREATH_HIGH - K::BREATH_LOW) * wave
}

impl RenderOnce for SkeletonText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let still = motion::still(cx);
        let last = self.lines - 1;
        let seed = self.seed;
        // 前景墨按此刻明暗取一次；动画闭包里只乘不透明度
        let ink = ink_alpha(c::FOREGROUND, 1., cx);
        vstack_full(K::TEXT_GAP).children((0..self.lines).map(move |i| {
            let (lo, hi) = if i == last {
                (K::LAST_MIN, K::LAST_MAX)
            } else {
                (K::BODY_MIN, 1.)
            };
            let bar = div()
                .relative()
                .h_n(K::LINE)
                .w(relative(lo + (hi - lo) * pick(seed, i, 0)));
            // 条的面：铺满条盒的一块平滑圆角，不透明度 a
            let face = move |a: f32| {
                div()
                    .absolute()
                    .inset_0()
                    .squircle_look(radius::SM, Look::new().fill(ink.opacity(a)))
            };
            if still {
                return bar.child(face(K::BREATH_LOW)).into_any_element();
            }
            // 相邻条错相成由上而下的波
            let phase = (i as f32 * K::BREATH_PHASE).fract();
            bar.with_animation(
                ("skeleton-breath", seed * 64 + i),
                motion::cycle(K::BREATH),
                move |bar, t| bar.child(face(breath((t - phase).rem_euclid(1.)))),
            )
            .into_any_element()
        }))
    }
}
