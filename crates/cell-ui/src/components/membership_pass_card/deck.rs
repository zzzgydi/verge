// [INPUT]: 依赖 gpui-kit（div、canvas、fill、linear_gradient、linear_color_stop、px、point、size、AnyElement、App、Bounds、Hsla、IntoElement、ParentElement、RenderOnce、Window），foundation::{palette, theme::{ink, ink_alpha, is_dark, mix}, tokens::{radius, space}}，primitives::{dsl, surface::Look}，同级 super::{GRID_SEAM_1_Y, GRID_SEAM_2_Y, MembershipPassBackdrop}。
// [OUTPUT]: 提供 MembershipPassDeck（整幅连续全景渐变画布容器）以及单卡独立舞台配色 standalone_gradient。
// [POS]: components::membership_pass_card 的全景画布外壳，将 Plus 银雾 → Pro 峡湾蓝 → Super 琥珀金 → Ultra 霓虹暮紫连为一片无缝光谱，配左侧发丝导轨与外缘 01/02/03 标尺，严格对齐内嵌四卡共有的水平打孔轴。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha, is_dark, mix};
use crate::foundation::tokens::{radius, space};
use crate::primitives::dsl::*;
use crate::primitives::surface::Look;

use super::{GRID_SEAM_1_Y, GRID_SEAM_2_Y, MembershipPassBackdrop};

/// 整幅连续全景渐变画布：包裹多张嵌入式 MembershipPassCard
#[derive(IntoElement)]
pub struct MembershipPassDeck {
    cards: Vec<AnyElement>,
}

impl MembershipPassDeck {
    pub fn new() -> Self {
        Self { cards: Vec::new() }
    }

    pub fn card(mut self, card: impl IntoElement) -> Self {
        self.cards.push(card.into_any_element());
        self
    }
}

impl Default for MembershipPassDeck {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for MembershipPassDeck {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.cards.extend(elements);
    }
}

/// 单卡独立舞台的上下渐变停点（全部走语义调色板，明暗双态）
pub(crate) fn standalone_gradient(backdrop: MembershipPassBackdrop, cx: &App) -> (Hsla, Hsla) {
    let dark = is_dark(cx);
    match (backdrop, dark) {
        (MembershipPassBackdrop::Plus, false) => (
            mix(ink(c::MUTED, cx), ink(c::CARD, cx), 0.3),
            mix(ink(c::MUTED_FOREGROUND, cx), ink(c::SCRIM, cx), 0.32),
        ),
        (MembershipPassBackdrop::Plus, true) => (
            mix(ink(c::FAINT_FOREGROUND, cx), ink(c::SCRIM, cx), 0.62),
            mix(ink(c::MUTED_FOREGROUND, cx), ink(c::SCRIM, cx), 0.72),
        ),
        (MembershipPassBackdrop::Pro, false) => (
            mix(ink(c::STORY_GLOW, cx), ink(c::CARD, cx), 0.25),
            mix(ink(c::AZURE, cx), ink(c::STORY_BASE, cx), 0.55),
        ),
        (MembershipPassBackdrop::Pro, true) => (
            mix(ink(c::STORY_BASE, cx), ink(c::SCRIM, cx), 0.50),
            mix(ink(c::AZURE, cx), ink(c::SCRIM, cx), 0.72),
        ),
        (MembershipPassBackdrop::Super, false) => (
            mix(ink(c::AURA_GOLD, cx), ink(c::SOL_PALE, cx), 0.35),
            mix(ink(c::EXCITE_INK, cx), ink(c::EXCITE, cx), 0.35),
        ),
        (MembershipPassBackdrop::Super, true) => (
            mix(ink(c::EXCITE_INK, cx), ink(c::SCRIM, cx), 0.48),
            mix(ink(c::EXCITE, cx), ink(c::SCRIM, cx), 0.72),
        ),
        (MembershipPassBackdrop::Ultra, false) => (
            mix(ink(c::AURA_PINK, cx), ink(c::NEON_PALE, cx), 0.35),
            mix(ink(c::NEON_DEEP, cx), ink(c::STORY_BASE, cx), 0.30),
        ),
        (MembershipPassBackdrop::Ultra, true) => (
            mix(ink(c::NEON_DEEP, cx), ink(c::SCRIM, cx), 0.46),
            mix(ink(c::NEON, cx), ink(c::SCRIM, cx), 0.72),
        ),
    }
}

/// 全景五停点连续水平光谱（Plus 银雾 → Pro 峡湾蓝 → 香槟桥 → Super 琥珀金 → Ultra 暮紫霓虹）
fn panoramic_stops(cx: &App) -> [Hsla; 5] {
    if is_dark(cx) {
        let scrim = ink(c::SCRIM, cx);
        [
            mix(ink(c::FAINT_FOREGROUND, cx), scrim, 0.66),
            mix(ink(c::STORY_BASE, cx), scrim, 0.56),
            mix(ink(c::AZURE, cx), scrim, 0.62),
            mix(ink(c::EXCITE_INK, cx), scrim, 0.54),
            mix(ink(c::NEON_DEEP, cx), scrim, 0.48),
        ]
    } else {
        [
            mix(ink(c::MUTED, cx), ink(c::STORY_GLOW, cx), 0.38),
            mix(ink(c::AZURE, cx), ink(c::STORY_GLOW, cx), 0.52),
            mix(ink(c::SOL_PALE, cx), ink(c::CARD, cx), 0.38),
            mix(ink(c::AURA_GOLD, cx), ink(c::EXCITE, cx), 0.36),
            mix(ink(c::NEON, cx), ink(c::NEON_DEEP, cx), 0.46),
        ]
    }
}

impl RenderOnce for MembershipPassDeck {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = is_dark(cx);
        let stops = panoramic_stops(cx);
        let top_mist = ink_alpha(
            if dark { c::STORY_LIFT } else { c::CARD },
            if dark { 0.18 } else { 0.42 },
            cx,
        );
        let bot_veil = ink_alpha(c::SCRIM, if dark { 0.52 } else { 0.28 }, cx);
        let clear = Hsla::transparent_black();
        let guide = ink_alpha(c::INVERSE, if dark { 0.20 } else { 0.34 }, cx);
        let tick = ink_alpha(c::INVERSE, if dark { 0.46 } else { 0.64 }, cx);
        let ring = ink_alpha(c::INVERSE, if dark { 0.10 } else { 0.18 }, cx);

        // 连续 4 段无缝水平光谱 + 顶缘日光薄雾 + 底缘丝绒暗影
        let backdrop = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 1.0 || h <= 1.0 {
                    return;
                }
                let seg_w = w / 4.0;
                for i in 0..4 {
                    let x0 = f32::from(bounds.origin.x) + seg_w * i as f32;
                    let x1 = if i == 3 {
                        f32::from(bounds.origin.x) + w
                    } else {
                        f32::from(bounds.origin.x) + seg_w * (i + 1) as f32
                    };
                    let seg_bounds = Bounds::new(
                        point(px(x0), bounds.origin.y),
                        size(px((x1 - x0).max(1.0)), bounds.size.height),
                    );
                    window.paint_quad(gpui_kit::fill(
                        seg_bounds,
                        linear_gradient(
                            90.0,
                            linear_color_stop(stops[i], 0.0),
                            linear_color_stop(stops[i + 1], 1.0),
                        ),
                    ));
                }
                // 顶缘日光薄雾（上 42%）
                let top_bounds = Bounds::new(bounds.origin, size(bounds.size.width, px(h * 0.42)));
                window.paint_quad(gpui_kit::fill(
                    top_bounds,
                    linear_gradient(
                        180.0,
                        linear_color_stop(top_mist, 0.0),
                        linear_color_stop(clear, 1.0),
                    ),
                ));
                // 底缘丝绒托底（下 52%）
                let bot_bounds = Bounds::new(
                    point(bounds.origin.x, bounds.origin.y + px(h * 0.48)),
                    size(bounds.size.width, px(h * 0.52)),
                );
                window.paint_quad(gpui_kit::fill(
                    bot_bounds,
                    linear_gradient(
                        180.0,
                        linear_color_stop(clear, 0.0),
                        linear_color_stop(bot_veil, 1.0),
                    ),
                ));
            },
        )
        .absolute()
        .size_full();

        // 外左唯一发丝导轨 + 右缘全局 01/02/03 标号 + 左右撕裂刻度（严格对齐 GRID_SEAM_1_Y / GRID_SEAM_2_Y）
        let pad_top = space::_24;
        let y1 = pad_top + GRID_SEAM_1_Y;
        let y2 = pad_top + GRID_SEAM_2_Y;

        let index_badge = |text: &'static str, top_px: f32| {
            div()
                .absolute()
                .right(px(space::_10))
                .top(px(top_px))
                .mono()
                .type_style(style::CAPTION)
                .text_color(tick)
                .child(text)
        };
        let tick_mark = |is_left: bool, top_px: f32| {
            let d = div()
                .absolute()
                .top(px(top_px))
                .wh(space::_12, 1.0)
                .bg(tick);
            if is_left {
                d.left(px(space::_12))
            } else {
                d.right(px(space::_10))
            }
        };

        let grid = div()
            .relative()
            .flex()
            .flex_row()
            .items_stretch()
            .w_full()
            .gap_n(space::_14)
            .children(self.cards);

        div()
            .relative()
            .w_full()
            .ptb(pad_top, space::_24)
            .pl_n(space::_28)
            .pr_n(space::_32)
            .squircle_look(radius::SURFACE, Look::new().border(1.0, ring).clip())
            .child(backdrop)
            .child(
                div()
                    .absolute()
                    .top(px(space::_14))
                    .bottom(px(space::_14))
                    .left(px(space::_12))
                    .w_n(1.0)
                    .bg(guide),
            )
            .child(index_badge("01", pad_top + space::_12))
            .child(index_badge("02", y1 + space::_12))
            .child(index_badge("03", y2 + space::_12))
            .child(tick_mark(true, y1))
            .child(tick_mark(false, y1))
            .child(tick_mark(true, y2))
            .child(tick_mark(false, y2))
            .child(grid)
    }
}
