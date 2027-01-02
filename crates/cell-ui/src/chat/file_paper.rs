// [INPUT]: 依赖 gpui-kit（gpui 的 div、canvas、SharedString、Hsla、px），foundation::rules 的 file_look 与 PaperArt（纸面画什么、角标写什么、强调色），primitives::dsl，primitives::paint 的 fill、stroke（折角纸张极简版心），primitives::skin::debossed_well，geometry 的 Outline，foundation::theme 的 ink、ink_alpha，foundation::palette。
// [OUTPUT]: 提供 PAPER_W、PAPER_H 与 FilePaperSheet（3:4 极简留白实体折角纸张 + 底部绝对平滑超椭圆压印凹陷槽）。
// [POS]: chat/ 的实体折角纸张视觉切片，与 web chat/file-art.tsx 逐类同构。一份文件是哪一类由宿主装进来的规则定，这里只画；被同级 file.rs（FileCard）、共享文件行与全局搜索文件行共用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    palette as c,
    rules::{PaperArt, file_look},
    theme::{ink, ink_alpha},
};
use crate::geometry::Outline;
use crate::primitives::{
    dsl::*,
    paint::{fill, stroke},
    skin,
};

/// 文件卡内折角纸张尺寸（3:4 比例：44 × 58）；共享列表紧凑行（32 × 42）
pub(super) const PAPER_W: f32 = 44.;
pub(super) const PAPER_H: f32 = 58.;
const COMPACT_W: f32 = 32.;
const COMPACT_H: f32 = 42.;

/// 实体折角纸张文件缩略图：极简留白弱线条 + 底部绝对平滑超椭圆压印凹陷槽
#[derive(IntoElement)]
pub struct FilePaperSheet {
    name: SharedString,
    mime: Option<SharedString>,
    compact: bool,
}

impl FilePaperSheet {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            mime: None,
            compact: false,
        }
    }

    pub fn mime(mut self, mime: Option<impl Into<SharedString>>) -> Self {
        self.mime = mime.map(Into::into);
        self
    }

    /// 紧凑档（32×42）：共享文件列表行、全局搜索文件行用
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

impl RenderOnce for FilePaperSheet {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = file_look(&self.name, self.mime.as_deref().unwrap_or_default());
        let solid = look.accent.is_some();
        let (w, h) = if self.compact {
            (COMPACT_W, COMPACT_H)
        } else {
            (PAPER_W, PAPER_H)
        };
        let paper = ink(c::CARD, cx);
        let edge = ink_alpha(c::FOREGROUND, 0.09, cx);
        let fold_crease = ink_alpha(c::FOREGROUND, 0.08, cx);
        let accent = ink(look.accent.unwrap_or(c::MUTED_FOREGROUND), cx);
        let fold_fill = if solid {
            accent.opacity(0.14)
        } else {
            ink_alpha(c::FOREGROUND, 0.06, cx)
        };
        let weak_line = ink_alpha(c::FOREGROUND, 0.14, cx);
        let faint_line = ink_alpha(c::FOREGROUND, 0.09, cx);
        let accent_soft = accent.opacity(0.55);
        let kind = look.art;
        // 窄纸只画得下四个字
        let badge: String = if self.compact {
            look.badge.chars().take(4).collect()
        } else {
            look.badge
        };

        // 纸张底层矢量画布（平滑切角纸体 + 右上折耳 + 极简大留白弱线条隐喻）
        let art = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                let f = (bw * 0.27).min(12.);
                let r = (bw * 0.14).clamp(4.0, 6.5);

                // 纸体（左下/左上/右下平滑超椭圆角 + 右上折角）
                let k = r * 0.45;
                let mut body = Outline::new();
                body.move_to([r, 0.5]);
                body.line_to([bw - f, 0.5]);
                body.line_to([bw - 0.5, f]);
                body.line_to([bw - 0.5, bh - r]);
                body.cubic_to(
                    [bw - 0.5, bh - k],
                    [bw - k, bh - 0.5],
                    [bw - r, bh - 0.5],
                );
                body.line_to([r, bh - 0.5]);
                body.cubic_to([k, bh - 0.5], [0.5, bh - k], [0.5, bh - r]);
                body.line_to([0.5, r]);
                body.cubic_to([0.5, k], [k, 0.5], [r, 0.5]);
                body.close();
                fill(window, bounds, &body, paper, false);
                stroke(window, bounds, &body, 0.9, edge);

                // 折痕柔影与折耳
                let mut crease = Outline::new();
                crease.move_to([bw - f - 0.5, 1.]);
                crease.line_to([bw - f - 0.5, f + 2.]);
                crease.line_to([bw - 0.5, f + 2.]);
                crease.close();
                fill(window, bounds, &crease, fold_crease, false);

                let mut ear = Outline::new();
                ear.move_to([bw - f, 0.5]);
                ear.line_to([bw - f, f - 1.8]);
                ear.cubic_to([bw - f, f - 0.4], [bw - f + 0.4, f], [bw - f + 1.8, f]);
                ear.line_to([bw - 0.5, f]);
                ear.close();
                fill(window, bounds, &ear, paper, false);
                fill(window, bounds, &ear, fold_fill, false);
                stroke(window, bounds, &ear, 0.85, edge);

                // 上半留白区极简弱线条版心（严格避开底部凹陷槽）
                let left = bw * 0.16;
                let right = bw * 0.82;
                let span = right - left;
                let mut draw_h = |y_ratio: f32, w_ratio: f32, thick: f32, color: Hsla| {
                    let y = bh * y_ratio;
                    let mut ln = Outline::new();
                    ln.move_to([left, y]);
                    ln.line_to([left + span * w_ratio, y]);
                    stroke(window, bounds, &ln, thick, color);
                };

                match kind {
                    PaperArt::Pdf => {
                        draw_h(0.18, 0.28, 1.6, accent_soft);
                        draw_h(0.32, 0.52, 1.1, weak_line);
                        draw_h(0.42, 0.42, 1.0, faint_line);
                    }
                    PaperArt::Document => {
                        draw_h(0.20, 0.36, 1.6, accent_soft);
                        draw_h(0.33, 0.72, 1.1, weak_line);
                        draw_h(0.43, 0.54, 1.0, faint_line);
                    }
                    PaperArt::Sheet => {
                        draw_h(0.22, 0.56, 1.3, accent_soft);
                        draw_h(0.33, 0.74, 1.0, weak_line);
                        draw_h(0.43, 0.64, 1.0, faint_line);
                    }
                    PaperArt::Code => {
                        let cx_pt = bw * 0.5;
                        let cy_pt = bh * 0.35;
                        let d = bw * 0.14;
                        let mut left_br = Outline::new();
                        left_br.move_to([cx_pt - d * 0.5, cy_pt - d * 0.7]);
                        left_br.line_to([cx_pt - d * 1.25, cy_pt]);
                        left_br.line_to([cx_pt - d * 0.5, cy_pt + d * 0.7]);
                        stroke(window, bounds, &left_br, 1.3, accent_soft);
                        let mut right_br = Outline::new();
                        right_br.move_to([cx_pt + d * 0.5, cy_pt - d * 0.7]);
                        right_br.line_to([cx_pt + d * 1.25, cy_pt]);
                        right_br.line_to([cx_pt + d * 0.5, cy_pt + d * 0.7]);
                        stroke(window, bounds, &right_br, 1.3, accent_soft);
                    }
                    PaperArt::Film => {
                        let cx_pt = bw * 0.5;
                        let cy_pt = bh * 0.35;
                        let r_tri = bw * 0.12;
                        let mut tri = Outline::new();
                        tri.move_to([cx_pt - r_tri * 0.6, cy_pt - r_tri]);
                        tri.line_to([cx_pt + r_tri * 1.0, cy_pt]);
                        tri.line_to([cx_pt - r_tri * 0.6, cy_pt + r_tri]);
                        tri.close();
                        fill(window, bounds, &tri, accent_soft, false);
                    }
                    PaperArt::Sound => {
                        let cy_pt = bh * 0.35;
                        for (dx, hh) in [(-4.5_f32, 4.5_f32), (0., 8.5), (4.5, 5.5)] {
                            let scale = if bw < 36. { 0.72 } else { 1.0 };
                            let mut bar = Outline::new();
                            bar.move_to([bw * 0.5 + dx * scale, cy_pt - hh * scale * 0.5]);
                            bar.line_to([bw * 0.5 + dx * scale, cy_pt + hh * scale * 0.5]);
                            stroke(window, bounds, &bar, 1.6 * scale, accent_soft);
                        }
                    }
                    PaperArt::Archive => {
                        let x = bw * 0.5;
                        for y_r in [0.18_f32, 0.27, 0.36, 0.45] {
                            let mut tick = Outline::new();
                            tick.move_to([x - 1.5, bh * y_r]);
                            tick.line_to([x + 1.5, bh * y_r]);
                            stroke(window, bounds, &tick, 1.4, accent_soft);
                        }
                    }
                    PaperArt::Text => {
                        draw_h(0.21, 0.44, 1.4, weak_line);
                        draw_h(0.32, 0.72, 1.0, faint_line);
                        draw_h(0.42, 0.48, 1.0, faint_line);
                    }
                    PaperArt::Plain | PaperArt::Unknown => {
                        draw_h(0.22, 0.40, 1.3, accent_soft);
                        draw_h(0.34, 0.68, 1.0, weak_line);
                        draw_h(0.44, 0.46, 1.0, faint_line);
                    }
                }
            },
        )
        .size_full();

        // 底部绝对平滑超椭圆压印凹陷槽（Letterpress Debossed Well：上内压暗影 + 下唇微反光）
        let well_bg = if solid {
            accent
        } else {
            ink_alpha(
                c::FOREGROUND,
                if kind == PaperArt::Unknown {
                    0.06
                } else {
                    0.09
                },
                cx,
            )
        };
        let well_ink = if solid {
            ink(c::INVERSE, cx)
        } else if kind == PaperArt::Unknown {
            ink(c::MUTED_FOREGROUND, cx)
        } else {
            ink(c::FOREGROUND, cx)
        };
        let well_look = skin::debossed_well(well_bg, solid, cx);

        let well_h = if self.compact { 12. } else { 15. };
        let well_px = if self.compact { 3.5 } else { 4.5 };
        let well_pb = if self.compact { 3.5 } else { 5.0 };
        let well_r = if self.compact { 3.5 } else { 4.5 };
        let font_sz = if self.compact {
            if badge.len() >= 4 { 6.5 } else { 7.2 }
        } else if badge.len() >= 5 {
            7.4
        } else if badge.len() == 4 {
            8.2
        } else {
            9.0
        };

        div()
            .relative()
            .fixed_box()
            .wh(w, h)
            .child(art)
            .child(
                center()
                    .absolute()
                    .left(px(well_px))
                    .right(px(well_px))
                    .bottom(px(well_pb))
                    .h_n(well_h)
                    .child(
                        div()
                            .drawn_type(font_sz, well_h)
                            .text_color(well_ink)
                            .child(badge),
                    )
                    .squircle_look(well_r, well_look),
            )
    }
}
