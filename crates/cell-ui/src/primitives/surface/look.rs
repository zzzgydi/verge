// [INPUT]: 依赖 gpui-kit 的 Background、BoxShadow、BorderStyle、Corners、Hsla、Edges、quad 与 vendor 补进 GPUI 的 Window::with_corner_shape、paint_drop_shadows、paint_inset_shadows、with_element_opacity；依赖 foundation::tokens 的 corner、panel；依赖 geometry::corner 的 Radii，geometry::shadow 的 RoundRect。
// [OUTPUT]: 提供 Rounding、Look、Shadow（Look::shadows 的入参）；对 crate 提供 Border；对 surface 提供 paint_back（外影、面体、边，内影可随面一次画）、paint_front（子元素之上的内影，裁切面用）、clip_box（裁切面的内容框、内角与超椭圆指数）。
// [POS]: primitives::surface 的数据与画法，照 CellCode ui/squircle 与 surface 的 GPU 路：面体、边与影交 GPUI 的 Quad 与 Shadow 图元，角是 vendor 的超椭圆 corner-shape（K = 2 即 CSS squircle），CPU 不拼路径。
//        Rounding 只收平滑角半径，一种读法：squircle 直收令牌的圆角数（一切面的角走它，卡形的面取 squircle(radius::CARD)；照 web CSS 半径画的几处读 tokens::radius::css）；capsule 是正圆端头；only 只留几角，quad 把它换回 CSS 半径与 K 交给 GPU；平滑角半径够到短边一半才退成胶囊（正圆弧），与 CellCode squircle::shape 同一条规则；CSS 半径大过短边一半仍是 squircle。
//        Look 定面体、悬停与按下面体、CSS 边、阴影列表与裁切（clip：子元素裁进面自己的圆角）。裁切的面把内影挪到子元素之上（CellCode surface::rim 的画序），贴边的子底盖不住顶边高光。
//        geometry 的 RoundRect 只留给图片管线与气泡的预裁：rect 交出同一条平滑角轮廓。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::tokens::corner;
use crate::geometry::corner::Radii;
use crate::geometry::shadow::RoundRect;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 形与皮：Rounding 定角，Look 定面体、悬停 / 按下面体、CSS 边、CSS 阴影列表与裁切
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// CSS `corner-shape: squircle` 的超椭圆指数（vendor 的 corner_shape，CellCode squircle::SHAPE）
pub(crate) const SQUIRCLE_K: f32 = 2.;

/// 面的角：四角半径（左上、右上、右下、左下）与平滑度（Figma corner smoothing，0 即圆弧）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rounding {
    /// 四角半径，CSS 次序；0 即直角。
    pub radii: Radii,
    /// 平滑度：0 是圆弧，1 是最平滑。
    pub smoothing: f32,
}

impl Rounding {
    /// 直角
    pub const SQUARE: Self = Self {
        radii: [0.; 4],
        smoothing: 0.,
    };

    /// 四角同一半径与平滑度。
    pub const fn new(radius: f32, smoothing: f32) -> Self {
        Self {
            radii: [radius; 4],
            smoothing,
        }
    }

    /// CellCode 的角：radius 是平滑角半径，交 GPU 时 ÷ corner.squircle 成 CSS 半径；一切面的角走它。
    pub const fn squircle(radius: f32) -> Self {
        Self::new(radius, corner::SMOOTHING)
    }

    /// rounded-full：半径取短边一半的正圆端头（圆钮、胶囊、圆点）。这是唯一的圆弧角
    pub const fn capsule() -> Self {
        Self::new(f32::INFINITY, 0.)
    }

    /// 只留 keep 为真的角，其余收成直角（次序同 radii）。贴着容器某几个角的块用它与容器同形
    pub fn only(self, keep: [bool; 4]) -> Self {
        let mut radii = self.radii;
        for (r, k) in radii.iter_mut().zip(keep) {
            if !k {
                *r = 0.;
            }
        }
        Self {
            radii,
            smoothing: self.smoothing,
        }
    }

    /// 盒 bounds（局部坐标，原点为 0）上的平滑圆角矩形：图片管线与气泡的预裁读它
    pub fn rect(self, width: f32, height: f32) -> RoundRect {
        RoundRect {
            x: 0.,
            y: 0.,
            w: width,
            h: height,
            radii: self.radii,
            smoothing: self.smoothing,
        }
    }

    /// 交给 GPU 的四角与超椭圆指数（None 即圆弧）；任一角够到短边一半即整块退成胶囊。
    pub fn quad(self, size: Size<Pixels>) -> (Corners<Pixels>, Option<f32>) {
        let half = f32::from(size.width).min(f32::from(size.height)).max(0.) / 2.;
        let smooth = self.smoothing > 0.;
        let css = self
            .radii
            .map(|r| if smooth { r / corner::SQUIRCLE } else { r });
        // 选形照 CellCode squircle::shape：拿平滑角半径比短边一半，够到才退胶囊；CSS 半径可以大过短边一半（28 高的钮、radius.lg 10 → CSS 17.7），
        // 那仍是 squircle，由 GPU 按盒夹住，不是胶囊
        if self.radii.iter().any(|&r| r >= half) {
            let pill = css.map(|r| if r > 0. { px(half) } else { px(0.) });
            return (corners(pill), None);
        }
        (corners(css.map(px)), smooth.then_some(SQUIRCLE_K))
    }
}

fn corners([tl, tr, br, bl]: [Pixels; 4]) -> Corners<Pixels> {
    Corners {
        top_left: tl,
        top_right: tr,
        bottom_right: br,
        bottom_left: bl,
    }
}

/// 一道 CSS box-shadow：x · y · 模糊半径（= 2σ）· 扩展 · 色 · 内影
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Hsla,
    pub inset: bool,
}

impl Shadow {
    /// 外影（投影、外环）
    pub fn drop(x: f32, y: f32, blur: f32, spread: f32, color: impl Into<Hsla>) -> Self {
        Self {
            x,
            y,
            blur,
            spread,
            color: color.into(),
            inset: false,
        }
    }

    /// 内影（内高光、内环、发丝）
    pub fn inset(x: f32, y: f32, blur: f32, spread: f32, color: impl Into<Hsla>) -> Self {
        Self {
            x,
            y,
            blur,
            spread,
            color: color.into(),
            inset: true,
        }
    }

    /// 外影伸出盒外的四边距离（内影为 0）：裁切祖先据此留余量
    pub fn reach(&self) -> Edges<f32> {
        if self.inset {
            return Edges::default();
        }
        let r = self.blur + self.spread;
        Edges {
            top: (r - self.y).max(0.),
            right: (r + self.x).max(0.),
            bottom: (r + self.y).max(0.),
            left: (r - self.x).max(0.),
        }
    }

    /// GPUI 的 BoxShadow：blur_radius 是高斯的 σ，CSS 的模糊半径是 2σ
    fn gpu(&self) -> BoxShadow {
        BoxShadow {
            color: self.color,
            offset: point(px(self.x), px(self.y)),
            blur_radius: px(self.blur / 2.),
            spread_radius: px(self.spread),
            inset: self.inset,
        }
    }
}

/// CSS border：宽度进布局（同 GPUI border），线画在盒内沿
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Border {
    pub width: f32,
    pub color: Hsla,
}

/// 一副面的长相。shadows 按 CSS 次序：第一道在最上
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub fill: Option<Background>,
    pub hover: Option<Background>,
    pub press: Option<Background>,
    pub(crate) border: Option<Border>,
    pub(crate) shadows: Vec<Shadow>,
    /// 裁切：子元素裁进面自己的圆角（边以内），内影压在子元素之上（CSS overflow: hidden 落在圆角盒上）
    pub clip: bool,
}

impl Look {
    /// 一副空长相：无面体、无边、无影。
    pub fn new() -> Self {
        Self::default()
    }

    /// 静止的面体。
    pub fn fill(mut self, fill: impl Into<Background>) -> Self {
        self.fill = Some(fill.into());
        self
    }

    /// 悬停时换上的面体
    pub fn hover(mut self, fill: impl Into<Background>) -> Self {
        self.hover = Some(fill.into());
        self
    }

    /// 按住时换上的面体（面的元素须带 id）
    pub fn press(mut self, fill: impl Into<Background>) -> Self {
        self.press = Some(fill.into());
        self
    }

    /// CSS border：宽进布局，线画在盒内沿。
    pub fn border(mut self, width: f32, color: impl Into<Hsla>) -> Self {
        self.border = Some(Border {
            width,
            color: color.into(),
        });
        self
    }

    /// 子元素裁进面自己的圆角（vendor 的圆角内容遮罩，CellCode 的 clip_corners）；贴边的子底、滚动内容都按面的角收边
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// 追加阴影（CSS 次序，第一道在最上）
    pub fn shadows(mut self, shadows: impl IntoIterator<Item = Shadow>) -> Self {
        self.shadows.extend(shadows);
        self
    }

    /// 全部外影伸出盒外的最大四边距离
    pub fn reach(&self) -> Edges<f32> {
        self.shadows
            .iter()
            .map(Shadow::reach)
            .fold(Edges::default(), |a, b| Edges {
                top: a.top.max(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
                left: a.left.max(b.left),
            })
    }

    pub(super) fn interactive(&self) -> bool {
        self.hover.is_some() || self.press.is_some()
    }

    fn part(&self, inset: bool) -> Vec<BoxShadow> {
        self.shadows
            .iter()
            .filter(|s| s.inset == inset && s.color.a > 0.)
            .map(Shadow::gpu)
            .collect()
    }
}

/// 画：外影 → 面体与边 → 内影 → 子元素，全在同一条超椭圆角里；裁切的面把内影挪到子元素之后。
pub(super) fn paint_back(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    rounding: Rounding,
    look: &Look,
    face: Option<&Background>,
    opacity: f32,
    insets: bool,
) {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) || opacity <= 0. {
        return;
    }
    let (radii, shape) = rounding.quad(bounds.size);
    window.with_element_opacity(Some(opacity), |window| {
        window.with_corner_shape(shape, |window| {
            let drops = look.part(false);
            if !drops.is_empty() {
                window.paint_drop_shadows(bounds, radii, &drops);
            }
            let border = look.border.filter(|b| b.width > 0. && b.color.a > 0.);
            if face.is_some() || border.is_some() {
                let (w, color) = border.map_or((0., transparent_black()), |b| (b.width, b.color));
                let face = face.cloned().unwrap_or_else(|| transparent_black().into());
                window.paint_quad(quad(bounds, radii, face, px(w), color, BorderStyle::Solid));
            }
            if insets {
                paint_insets(window, bounds, radii, look);
            }
        })
    });
}

/// 子元素之上的一层：裁切的面在这里补内影（顶边高光、底边压暗），贴边的子底盖不住它
pub(super) fn paint_front(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    rounding: Rounding,
    look: &Look,
    opacity: f32,
) {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) || opacity <= 0. {
        return;
    }
    let (radii, shape) = rounding.quad(bounds.size);
    window.with_element_opacity(Some(opacity), |window| {
        window.with_corner_shape(shape, |window| paint_insets(window, bounds, radii, look))
    });
}

/// 内影落在边内（CSS 的 padding box）：盒内缩边宽、角取同心内角
fn paint_insets(window: &mut Window, bounds: Bounds<Pixels>, radii: Corners<Pixels>, look: &Look) {
    let insets = look.part(true);
    if insets.is_empty() {
        return;
    }
    let (inner, radii) = padding_box(bounds, radii, look);
    window.paint_inset_shadows(inner, radii, &insets);
}

fn padding_box(
    bounds: Bounds<Pixels>,
    radii: Corners<Pixels>,
    look: &Look,
) -> (Bounds<Pixels>, Corners<Pixels>) {
    let w = px(look.border.map_or(0., |b| b.width));
    let shrink = |r: Pixels| (r - w).max(px(0.));
    (
        bounds.inset(w),
        Corners {
            top_left: shrink(radii.top_left),
            top_right: shrink(radii.top_right),
            bottom_right: shrink(radii.bottom_right),
            bottom_left: shrink(radii.bottom_left),
        },
    )
}

/// 裁切面的内容框：边以内的盒、同心内角与超椭圆指数（element 拿它推圆角内容遮罩）
pub(super) fn clip_box(
    bounds: Bounds<Pixels>,
    rounding: Rounding,
    look: &Look,
) -> (Bounds<Pixels>, Corners<Pixels>, Option<f32>) {
    let (radii, shape) = rounding.quad(bounds.size);
    let (inner, radii) = padding_box(bounds, radii, look);
    (inner, radii, shape)
}
