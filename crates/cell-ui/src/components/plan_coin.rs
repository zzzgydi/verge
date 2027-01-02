// [INPUT]: 依赖 gpui-kit（gpui 的 div、canvas、linear_gradient、linear_color_stop、px），geometry 的 Outline，primitives::paint 的 fill，foundation::palette（azure、sol、excite、neon、inverse、scrim）与 foundation::theme（ink、mix）。
// [OUTPUT]: 提供 PlanCoin、PlanCoinTone（Azure / Sol / Neon）与 PlanCoinSize（Inline 16 / Badge 18 / Md 24 / Lg 32 / Hero 44）。
// [POS]: components 层的会员认证徽标原语（web ui/plan-coin.tsx 的桌面同形）：Twitter/X 风格 8 瓣圆角锯齿认证章 + 居中干脆白对勾 + 柔和斜向受光梯度；蓝色 Azure（$5 / $20）、金黄 Sol（$45）、霓虹粉 Neon（$100），贴于昵称或会员方案标题旁，亮暗模式通用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::{ink, mix},
};
use crate::geometry::Outline;
use crate::primitives::paint;

/// 三档会员认证徽标语义色：Azure 蓝（$5 / $20）、Sol 金黄（$45）、Neon 霓虹粉（$100）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlanCoinTone {
    #[default]
    Azure,
    Sol,
    Neon,
}

impl PlanCoinTone {
    /// 官方章：官方账号、Lucy、官方细胞与认证的人和群同一枚
    pub const OFFICIAL: Self = Self::Neon;
}

/// 认证徽标尺寸档（对齐 web PLAN_COIN_SIZE）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlanCoinSize {
    /// 16px
    Inline,
    /// 18px（昵称右侧缺省）
    #[default]
    Badge,
    /// 24px
    Md,
    /// 32px
    Lg,
    /// 44px
    Hero,
}

impl PlanCoinSize {
    /// 徽标边长（逻辑 px）
    pub const fn px(self) -> f32 {
        match self {
            Self::Inline => 16.0,
            Self::Badge => 18.0,
            Self::Md => 24.0,
            Self::Lg => 32.0,
            Self::Hero => 44.0,
        }
    }
}

/// 经典 Twitter / X 八瓣圆角认证印章外轮廓（22×22 坐标系，与 web plan-coin.tsx SEAL_PATH 逐点一致）
const SEAL_VIEWBOX: f32 = 22.0;
const SEAL_START: [f32; 2] = [20.396, 11.000];
const SEAL_CUBICS: &[([f32; 2], [f32; 2], [f32; 2])] = &[
    ([20.378, 10.354], [20.181, 9.725], [19.826, 9.184]),
    ([19.472, 8.644], [18.974, 8.212], [18.388, 7.938]),
    ([18.611, 7.331], [18.658, 6.674], [18.528, 6.041]),
    ([18.397, 5.407], [18.091, 4.823], [17.646, 4.354]),
    ([17.176, 3.909], [16.593, 3.604], [15.959, 3.472]),
    ([15.326, 3.342], [14.669, 3.389], [14.062, 3.612]),
    ([13.789, 3.025], [13.358, 2.526], [12.817, 2.172]),
    ([12.276, 1.818], [11.647, 1.620], [11.000, 1.604]),
    ([10.354, 1.621], [9.727, 1.817], [9.187, 2.172]),
    ([8.647, 2.527], [8.218, 3.026], [7.947, 3.612]),
    ([7.339, 3.389], [6.680, 3.340], [6.045, 3.472]),
    ([5.410, 3.602], [4.825, 3.908], [4.355, 4.354]),
    ([3.910, 4.824], [3.606, 5.409], [3.477, 6.042]),
    ([3.347, 6.675], [3.397, 7.332], [3.621, 7.938]),
    ([3.034, 8.212], [2.534, 8.643], [2.178, 9.183]),
    ([1.822, 9.723], [1.623, 10.353], [1.604, 11.000]),
    ([1.624, 11.647], [1.822, 12.276], [2.178, 12.817]),
    ([2.534, 13.357], [3.034, 13.789], [3.621, 14.062]),
    ([3.397, 14.668], [3.347, 15.325], [3.477, 15.958]),
    ([3.607, 16.592], [3.910, 17.176], [4.354, 17.646]),
    ([4.824, 18.089], [5.408, 18.393], [6.041, 18.524]),
    ([6.674, 18.656], [7.331, 18.608], [7.938, 18.388]),
    ([8.212, 18.974], [8.643, 19.472], [9.184, 19.827]),
    ([9.724, 20.181], [10.354, 20.378], [11.000, 20.396]),
    ([11.647, 20.380], [12.276, 20.183], [12.817, 19.829]),
    ([13.358, 19.475], [13.789, 18.975], [14.062, 18.389]),
    ([14.666, 18.628], [15.328, 18.685], [15.965, 18.553]),
    ([16.601, 18.421], [17.185, 18.106], [17.645, 17.646]),
    ([18.105, 17.186], [18.421, 16.602], [18.553, 15.965]),
    ([18.685, 15.328], [18.628, 14.666], [18.388, 14.062]),
    ([18.974, 13.788], [19.472, 13.357], [19.827, 12.816]),
    ([20.181, 12.276], [20.378, 11.646], [20.396, 11.000]),
];

/// 居中干脆对勾（22×22 坐标系，与 web plan-coin.tsx CHECK_PATH 逐点一致）
const CHECK_POINTS: &[[f32; 2]] = &[
    [9.662, 14.850],
    [6.233, 11.422],
    [7.526, 10.120],
    [9.598, 12.192],
    [13.998, 7.398],
    [15.345, 8.644],
];

fn seal_outline(side: f32) -> Outline {
    let s = side / SEAL_VIEWBOX;
    let pt = |p: [f32; 2]| [p[0] * s, p[1] * s];
    let mut out = Outline::new();
    out.move_to(pt(SEAL_START));
    for &(c1, c2, to) in SEAL_CUBICS {
        out.cubic_to(pt(c1), pt(c2), pt(to));
    }
    out.close();
    out
}

fn check_outline(side: f32) -> Outline {
    let s = side / SEAL_VIEWBOX;
    let pt = |p: [f32; 2]| [p[0] * s, p[1] * s];
    let mut out = Outline::new();
    out.move_to(pt(CHECK_POINTS[0]));
    for &p in &CHECK_POINTS[1..] {
        out.line_to(pt(p));
    }
    out.close();
    out
}

/// Twitter/X 风格 8 瓣锯齿会员认证徽标（Azure / Sol / Neon × 5 档尺寸）
#[derive(IntoElement)]
pub struct PlanCoin {
    tone: PlanCoinTone,
    size: PlanCoinSize,
}

impl PlanCoin {
    /// 以语义色档造一枚认证徽标（缺省 Badge 18px）
    pub fn new(tone: PlanCoinTone) -> Self {
        Self {
            tone,
            size: PlanCoinSize::Badge,
        }
    }

    /// 尺寸档（Inline 16 / Badge 18 / Md 24 / Lg 32 / Hero 44）
    pub fn size(mut self, size: PlanCoinSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for PlanCoin {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let side = self.size.px();
        let inverse = ink(c::INVERSE, cx);
        let scrim = ink(c::SCRIM, cx);
        // 对应 web plan-coin.tsx SEAL_PALETTE（x1=4,y1=2 → x2=18,y2=20 即 CSS 142° 斜向受光）
        let (top, bottom) = match self.tone {
            PlanCoinTone::Azure => {
                let base = ink(c::AZURE, cx);
                (mix(base, inverse, 0.18), mix(base, scrim, 0.16))
            }
            PlanCoinTone::Sol => {
                let sol = ink(c::SOL, cx);
                let excite = ink(c::EXCITE, cx);
                (mix(sol, inverse, 0.14), mix(excite, scrim, 0.14))
            }
            PlanCoinTone::Neon => {
                let base = ink(c::NEON, cx);
                (mix(base, inverse, 0.18), mix(base, scrim, 0.16))
            }
        };
        let fill = linear_gradient(
            142.,
            linear_color_stop(top, 0.),
            linear_color_stop(bottom, 1.),
        );
        div().flex_none().size(px(side)).child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let s = f32::from(bounds.size.width.min(bounds.size.height));
                    if s <= 0. {
                        return;
                    }
                    paint::fill(window, bounds, &seal_outline(s), fill, false);
                    paint::fill(window, bounds, &check_outline(s), inverse, false);
                },
            )
            .size_full(),
        )
    }
}
