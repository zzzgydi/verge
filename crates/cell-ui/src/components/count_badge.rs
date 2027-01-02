// [INPUT]: 依赖 gpui-kit（gpui 的 div、linear_gradient），primitives::skin 的 raised（贴身短影），primitives::surface 的 Look、Rounding、SurfaceExt（胶囊实底与上半白光），foundation::theme 的 ink、ink_alpha，foundation::palette 的 destructive、destructive-foreground、muted-foreground、primary-foreground 与 inverse（白光只取它的不透明度），foundation::rules 的 badge_text（数怎么写），foundation::tokens 的 home（角标几何、badgeSheen），primitives::dsl 与 tokens::style。
// [OUTPUT]: 提供 CountBadge。入参是 count、muted、alert、dot（不写数的未读点）与 ring（宿主底色的一圈环）。
// [POS]: components 层的数字角标，桌面一端照 CellCode ui/badge.rs 的画法：实底（未静音 destructive、静音 muted-foreground）→ raised 贴身短影 → 上半一抹白光（home.badgeSheen 22% 的 inverse 自顶淡到半高）→ 等宽 medium 数字（未静音白，静音 primary-foreground）；不画 iOS 的斜面高光与结构渐变（那是手机 CCCountBadge 的玻璃，手机不受影响）。消息行头像右上、分类栏计数、sidebar 项、导航轨键帽与发送失败的「!」同一枚。count = None 是「手动标未读」（同一枚底、不写数）。
//        几何照 CellCode ui/badge.rs：高 home.badgeHeight 16、左右 badgePadH 4、字取 CAPTION_MEDIUM；dot 是不写数的一枚，直径 home.badgeDot 8；ring 给了即外包一圈 badgeRing 2 的宿主底色胶囊，把角标从底上剜出来（Apple 的 cutout），环在盒外侧，不吃字宽。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    Tone, palette as c,
    rules::badge_text,
    theme::{ink, ink_alpha},
    tokens::home as H,
};
use crate::primitives::{dsl::*, skin::raised, surface::Look};

/// 数字角标：照 CellCode ui/badge.rs 的实底画法。
#[derive(IntoElement, Default)]
pub struct CountBadge {
    count: Option<u64>,
    muted: bool,
    alert: bool,
    dot: bool,
    ring: Option<Tone>,
}

impl CountBadge {
    /// count = None：手动标未读，不写数
    pub fn new(count: Option<u64>) -> Self {
        Self {
            count,
            ..Default::default()
        }
    }
    /// 静音：着 muted-foreground 而不是 destructive。
    pub fn muted(mut self, m: bool) -> Self {
        self.muted = m;
        self
    }
    /// 「!」角标（发送失败）
    pub fn alert() -> Self {
        Self {
            alert: true,
            ..Default::default()
        }
    }
    /// 未读点：不写数，直径 home.badgeDot（CellCode badge::dot）
    pub fn dot() -> Self {
        Self {
            dot: true,
            ..Default::default()
        }
    }
    /// 压在别的面上（键帽、图标钮）时外包一圈宿主底色的环，把角标剜出来；环宽 home.badgeRing，在盒外侧
    pub fn ring(mut self, host: Tone) -> Self {
        self.ring = Some(host);
        self
    }
}

impl RenderOnce for CountBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = if self.alert {
            "!".to_string()
        } else if self.dot {
            String::new()
        } else {
            self.count.map(badge_text).unwrap_or_default()
        };
        // 静音的灰底随明暗反过来，字也跟着反
        let (tint, digits) = if self.muted && !self.alert {
            (c::MUTED_FOREGROUND, c::PRIMARY_FOREGROUND)
        } else {
            (c::DESTRUCTIVE, c::DESTRUCTIVE_FOREGROUND)
        };
        // 上半一抹白光（CellCode badge-sheen）：纯 GPU 胶囊渐变 Quad，零 CPU 路径细分
        let (sheen, clear) = (
            ink_alpha(c::INVERSE, H::BADGE_SHEEN, cx),
            ink_alpha(c::INVERSE, 0., cx),
        );
        let glaze = div().absolute().inset_0().capsule_look(
            Look::new().fill(linear_gradient(
                180.,
                linear_color_stop(sheen, 0.),
                linear_color_stop(clear, 0.5),
            )),
        );
        let side = if self.dot {
            H::BADGE_DOT
        } else {
            H::BADGE_HEIGHT
        };
        // 实底（未静音 destructive、静音 muted-foreground）加 raised 贴身短影，CellCode badge 的 surface::RAISED
        let badge = center()
            .relative()
            .fixed_box()
            .h_n(side)
            .min_w_n(side)
            .when(!self.dot, |d| d.px_n(H::BADGE_PAD_H))
            .child(glaze)
            .tone_fg(digits, cx)
            .type_style(style::CAPTION_MEDIUM.tabular().in_line(H::BADGE_HEIGHT))
            .when(!text.is_empty(), |d| d.child(div().relative().child(text)))
            .capsule_look(Look::new().fill(ink(tint, cx)).shadows(raised(cx)));
        // 宿主色环：外包一层宿主底色的胶囊，内距即环宽
        match self.ring {
            Some(host) => div()
                .flex()
                .fixed_box()
                .p_n(H::BADGE_RING)
                .child(badge)
                .capsule_look(Look::new().fill(ink(host, cx)))
                .into_any_element(),
            None => badge.into_any_element(),
        }
    }
}
