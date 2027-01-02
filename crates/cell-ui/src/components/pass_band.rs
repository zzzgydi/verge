// [INPUT]: 依赖 gpui-kit（div、canvas、PathBuilder、paint_path、Bounds、Hsla、Background、linear_gradient），foundation::icons::Icon，foundation::motion（elapsed_secs · request_paced_frame · still · STEP_FPS），foundation::palette（TICKET_* · SENDER1..7 · INVERSE · MUTED · CARD），foundation::theme（ink · ink_alpha · mix），foundation::tokens（role::pass_card · role::line · icon · space），foundation::Tone，primitives::skin（raised · hairline），primitives::surface（Look · Rounding · SurfaceExt · paint_quad_smooth）。
// [OUTPUT]: 提供 Swatch（通行证顶色带色板与预设 apps/chat/discover/for_index）；对 crate 内提供 band_tones（静止去饱和 0.40 与忙态满色）、breathe（呼吸相位）、marquee_layer（可复用跑马灯层，PassCard 0.24s 与 Composer 0.923s 共用）、stamp（20×20 凸起印章）与 ring（Done/Unread/Ask 状态点）。
// [POS]: components 层的通行证色带与斜条纹原语，照 CellCode gui_kit/paper/pass_band.rs 1:1 移植。PassCard 顶色带与 MakerComposer 顶 32pt 跑马灯架共用它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    Tone,
    icons::Icon,
    motion, palette as c,
    theme::{ink, ink_alpha, mix},
    tokens::{self, role::pass_card as PC},
};
use crate::primitives::{
    dsl::*,
    skin,
    surface::{Look, Rounding, paint_quad_smooth},
};

/// 通行证顶色带色卡：accent 主色与 ink 字色（均取自令牌 Tone，日夜自动适配）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub accent: Tone,
    pub ink: Tone,
}

impl Swatch {
    pub const fn new(accent: Tone, ink: Tone) -> Self {
        Self { accent, ink }
    }

    /// 应用模块陶土橙（与侧栏 Apps 主票同色）
    pub const fn apps() -> Self {
        Self::new(c::TICKET_APPS, c::TICKET_APPS_INK)
    }

    /// 聊天模块蓝
    pub const fn chat() -> Self {
        Self::new(c::TICKET_CHAT, c::TICKET_CHAT_INK)
    }

    /// 发现模块青绿
    pub const fn discover() -> Self {
        Self::new(c::TICKET_DISCOVER, c::TICKET_DISCOVER_INK)
    }

    /// 按序号稳定轮换的色卡表（全部源自已标定 OKLCH 令牌色，零硬编码十六进制）
    pub const fn for_index(index: usize) -> Self {
        const PALETTE: &[Swatch] = &[
            Swatch::apps(),
            Swatch::new(c::SENDER6, c::INVERSE),
            Swatch::new(c::SENDER4, c::INVERSE),
            Swatch::new(c::SENDER3, c::INVERSE),
            Swatch::new(c::SENDER2, c::INVERSE),
            Swatch::new(c::SENDER5, c::INVERSE),
            Swatch::new(c::SENDER7, c::INVERSE),
            Swatch::new(c::SENDER1, c::INVERSE),
        ];
        PALETTE[index % PALETTE.len()]
    }
}

impl Default for Swatch {
    fn default() -> Self {
        Self::apps()
    }
}

/// 忙态理发店条纹相位（0..1，每节距周期 STRIPE_CYCLE = 0.24s）；减弱动效停在 0
fn phase(cx: &App) -> f32 {
    if motion::still(cx) {
        0.0
    } else {
        (motion::elapsed_secs() / PC::STRIPE_CYCLE).fract()
    }
}

/// 输入区顶架慢速跑马灯条纹相位（0..1，每节距周期 STRIPE_SLOW = 0.923s）；减弱动效停在 0
fn phase_slow(cx: &App) -> f32 {
    if motion::still(cx) {
        0.0
    } else {
        (motion::elapsed_secs() / PC::STRIPE_SLOW).fract()
    }
}

/// 色带微呼吸系数（BREATHE_DIM..1.0，周期 BREATHE_PERIOD = 1.6s）；减弱动效停在 1.0
pub(crate) fn breathe(cx: &App) -> f32 {
    if motion::still(cx) {
        return 1.0;
    }
    let t = (motion::elapsed_secs() / PC::BREATHE_PERIOD).fract();
    let wave = 0.5 + 0.5 * (t * std::f32::consts::TAU).cos();
    PC::BREATHE_DIM + (1.0 - PC::BREATHE_DIM) * wave
}

/// 计算顶色带三色 (底色 bg, 条纹色 stripe, 字色 fg)：
/// 非忙且非选中时向纸灰退回 IDLE_GRAY（0.40）去饱和，选中或运行中回满鲜明色。
pub(crate) fn band_tones(swatch: Swatch, busy: bool, selected: bool, cx: &App) -> (Hsla, Hsla, Hsla) {
    let raw_bg = ink(swatch.accent, cx);
    let fg = ink(swatch.ink, cx);
    let bg = if busy || selected {
        raw_bg
    } else {
        let neutral = ink(c::MUTED, cx);
        mix(raw_bg, neutral, PC::IDLE_GRAY)
    };
    let stripe = ink_alpha(c::INVERSE, PC::STRIPE_ALPHA, cx);
    (bg, stripe, fg)
}

/// 在 bounds 内绘制 45° 斜条纹（理发店斜杆），按 phase ∈ [0, 1) 与节距 pitch 水平平移
fn stripes_in(
    bounds: Bounds<Pixels>,
    phase: f32,
    pitch: f32,
    color: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 0.0 || h <= 0.0 || color.a <= 0.0 || pitch <= 1.0 {
        return;
    }
    let stripe_w = pitch * 0.45;
    let shift = phase.rem_euclid(1.0) * pitch;
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let mut x = -h - pitch + shift;
        let end = w + pitch;
        while x < end {
            let mut pb = PathBuilder::fill();
            pb.move_to(point(px(x0 + x), px(y0 + h)));
            pb.line_to(point(px(x0 + x + stripe_w), px(y0 + h)));
            pb.line_to(point(px(x0 + x + h + stripe_w), px(y0)));
            pb.line_to(point(px(x0 + x + h), px(y0)));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
            x += pitch;
        }
    });
}

/// 在 bounds 内画同心超椭圆哑光色带，可选叠加流动斜条纹（严格裁在色带内）
fn paint_band(
    bounds: Bounds<Pixels>,
    radius: f32,
    bg: Hsla,
    stripe: Option<(f32, Hsla)>,
    window: &mut Window,
) {
    let top_tint = Hsla {
        l: (bg.l + 0.03).min(1.0),
        ..bg
    };
    let fill = linear_gradient(
        180.0,
        linear_color_stop(top_tint, 0.0),
        linear_color_stop(bg, 1.0),
    );
    paint_quad_smooth(
        window,
        bounds,
        Rounding::squircle(radius),
        fill,
        0.0,
        transparent_black(),
    );
    if let Some((ph, stripe_color)) = stripe {
        stripes_in(bounds, ph, PC::STRIPE_PITCH, stripe_color, window);
    }
}

/// 可复用跑马灯色带层：active 为真时按 30fps 驱动斜条纹（slow=false 走 0.24s，slow=true 走 0.923s）
pub(crate) fn marquee_layer(
    id: impl Into<ElementId>,
    bg: Hsla,
    stripe: Hsla,
    radius: f32,
    slow: bool,
    active: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = id.into();
    let ph = if active {
        if !motion::still(cx) {
            motion::request_paced_frame(id, motion::STEP_FPS, window, cx);
        }
        Some((if slow { phase_slow(cx) } else { phase(cx) }, stripe))
    } else {
        None
    };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| paint_band(bounds, radius, bg, ph, window),
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// 20×20 凸起印章（PassCard 顶色带左侧标志位）：纸卡实底 + raised 影 + 平滑小角
pub(crate) fn stamp(glyph: Icon, bg: Hsla, fg: Hsla, cx: &App) -> Div {
    let inner = center_sq(PC::STAMP)
        .child(glyph.el(tokens::icon::XS, fg))
        .squircle_look(
            PC::STAMP_RADIUS,
            Look::new().fill(bg).shadows(skin::raised(cx)),
        );
    div().fixed_box().child(inner)
}

/// 色带状态指示环/圆点（Done / Unread / Ask 用）
pub(crate) fn ring(color: Hsla, size: f32) -> Div {
    div().sq(size).round_full().bg(color)
}
