// [INPUT]: 依赖 gpui-kit（div、canvas、Bounds、Hsla、Rgba、Pixels、ShapedLine、SharedString、TextRun、Window、App、fill、point、px、size，macOS/Windows 另用 Fx、FxMode::DreamBubble、TransformationMatrix），std::rc::Rc，std::time::Instant，components::button::OnClick，foundation::icons::Icon，foundation::motion（elapsed_secs · request_paced_frame · shine · spring_chevron · spring_value · still · tier），foundation::palette（CARD · EXCITE · EXCITE_STRONG · INFO · FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · GLYPH · HOVER），foundation::theme（ink · is_dark），foundation::tokens（style · icon · radius · space · role::line · role::maker），foundation::typeface::ui，primitives::{dsl, skin::hairline_strong, surface::{Look, Rounding, paint_quad_smooth}}，maker::think_stream（ThinkStream · preview_thinking）。
// [OUTPUT]: 提供 DreamBubble（思考梦泡主件：ThinkingHeader 扫光 + 24fps 三点正弦波 + 等宽秒表 + 90° 弹簧箭头；活跃态 FxMode::DreamBubble GPU 液态椭圆 + 非 Mac/Win 三层软胶囊退路 + tier::MODAL 0.12→1 缩放 + ThinkStream 180cps 词流速 + 老式 CRT 凸面穹顶逐字扭曲 + 暖冷色散鬼影 + 5.5pt 蜂蜜闪烁光标 + 结束自动塌缩 + 点击展开全文）、ThinkingHeader 与 crt_warp_point。
// [POS]: maker/ 的思考梦泡原语，照 CellCode gui_kit/dream_bubble（mod.rs · shader.rs）与 agent/thinking.rs 1:1 移植。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::time::Instant;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::foundation::{
    icons::Icon,
    motion::{self, tier},
    palette as c,
    theme::{ink, is_dark},
    tokens::{self, role::line as L, role::maker as MK},
    typeface,
};
use crate::maker::think_stream::{ThinkStream, preview_thinking};
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use crate::primitives::surface::{Rounding, paint_quad_smooth};
use crate::primitives::{dsl::*, skin, surface::Look};

const STATIC_PHASE_SECS: f32 = 2.4;

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn color_channels(color: Hsla) -> [f32; 3] {
    let rgba: Rgba = color.into();
    [rgba.r, rgba.g, rgba.b]
}

/// 老式 CRT 凸面穹顶逐字扭曲与粒子反冲微抖坐标计算，返回 (x', y', r², center_bulge)
#[allow(clippy::too_many_arguments)]
pub fn crt_warp_point(
    x: f32,
    y: f32,
    cx: f32,
    cy: f32,
    half_w: f32,
    half_h: f32,
    time: f32,
    kick: f32,
    kick_x: f32,
    reduced: bool,
) -> (f32, f32, f32, f32) {
    let nx = ((x - cx) / half_w.max(1.0)).clamp(-1.35, 1.35);
    let ny = ((y - cy) / half_h.max(1.0)).clamp(-1.35, 1.35);
    let r2 = nx * nx + ny * ny;
    let bulge_pos = 1.0 + 0.085 * (-r2 * 1.65).exp();
    let sx = bulge_pos - 0.045 * ny * ny;
    let sy = bulge_pos - 0.035 * nx * nx;
    let arch = 4.2 * ny * (1.0 - nx * nx * 0.85);
    let center_bulge = 0.94 + 0.22 * (-r2 * 1.75).exp();
    let (wx, wy) = if reduced || kick <= 0.005 {
        (0.0, 0.0)
    } else {
        let local = (1.0 - (nx - kick_x).abs() * 0.55).clamp(0.25, 1.0)
            * (0.45 + 0.55 * (ny * 0.5 + 0.5).clamp(0.0, 1.0));
        let pulse = kick * local;
        (
            (time * 11.0 + ny * 3.0).sin() * 0.42 * pulse,
            -pulse * 0.65 + (time * 9.5 + nx * 2.5).cos() * 0.28 * pulse,
        )
    };
    (
        cx + (x - cx) * sx + wx,
        cy + (y - cy) * sy + arch + wy,
        r2,
        center_bulge,
    )
}

/// 思考三点正弦波（24fps 节拍，照 CellCode thinking_dots）
fn thinking_dots(id: ElementId, color: Hsla, window: &mut Window, cx: &mut App) -> Div {
    let reduced = motion::still(cx);
    if !reduced {
        motion::request_paced_frame(id, MK::DREAM_DOTS_FPS, window, cx);
    }
    let t = if reduced { 0.0 } else { motion::elapsed_secs() };
    let dot_size = tokens::space::_4;
    let dots = (0..3).map(|i| {
        let phase = t * 5.2 - i as f32 * 0.95;
        let lift = if reduced { 0.0 } else { phase.sin().max(0.0) * 2.6 };
        let alpha = if reduced {
            0.65
        } else {
            0.35 + 0.65 * (0.5 + 0.5 * phase.sin())
        };
        div()
            .wh(dot_size, dot_size)
            .round_full()
            .mb_n(lift)
            .bg(Hsla {
                a: color.a * alpha,
                ..color
            })
    });
    div()
        .flex()
        .items_end()
        .h_n(tokens::space::_10)
        .gap_n(tokens::space::_2)
        .children(dots)
}

/// 独立思考头行（可用于首包到达前的瞬态 Thinking… 读秒行，也可内嵌于 DreamBubble）
#[derive(IntoElement)]
pub struct ThinkingHeader {
    id: ElementId,
    label: SharedString,
    elapsed_label: Option<SharedString>,
    live: bool,
    open: bool,
    expandable: bool,
    on_toggle: Option<OnClick>,
}

impl ThinkingHeader {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, live: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            elapsed_label: None,
            live,
            open: false,
            expandable: true,
            on_toggle: None,
        }
    }

    /// 实时或已完成的等宽计时标签（如 "4s"）
    pub fn elapsed(mut self, label: impl Into<SharedString>) -> Self {
        self.elapsed_label = Some(label.into());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn expandable(mut self, expandable: bool) -> Self {
        self.expandable = expandable;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for ThinkingHeader {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let faint = ink(c::FAINT_FOREGROUND, cx);
        let lit = ink(c::EXCITE, cx);

        let lead = if self.live {
            None
        } else {
            Some(Icon::Bulb.el(tokens::icon::SM, ink(c::GLYPH, cx)))
        };

        let title = if self.live {
            motion::shine(
                self.label,
                muted,
                lit,
                ElementId::from((self.id.clone(), "think-shine")),
                cx,
            )
        } else {
            div().text_color(muted).child(self.label).into_any_element()
        };

        let dots = self.live.then(|| {
            thinking_dots(
                ElementId::from((self.id.clone(), "think-dots")),
                muted,
                window,
                cx,
            )
        });

        let chevron = self.expandable.then(|| {
            motion::spring_chevron(
                ElementId::from((self.id.clone(), "think-chev")),
                self.open,
                tokens::icon::XS,
                faint,
                window,
                cx,
            )
        });

        let on_toggle = self.on_toggle;
        let mut bar = hstack(tokens::space::_6)
            .id(self.id)
            .h_n(tokens::role::row::item::HEIGHT)
            .px_n(tokens::space::_8)
            .type_style(style::CHAT)
            .children(lead)
            .child(title)
            .children(dots)
            .when_some(self.elapsed_label, |d, t| {
                d.child(div().type_style(style::LABEL.tabular()).text_color(faint).child(t))
            })
            .children(chevron);

        if let Some(f) = on_toggle {
            bar = bar
                .cursor_pointer()
                .on_click(move |ev, window, cx| f(ev, window, cx));
        }

        bar.squircle_look(tokens::radius::MD, Look::new().hover(ink(c::HOVER, cx)))
    }
}

/// 梦幻泡影：完整思考组件（头行 + 活跃期液态椭圆 GPU/退路泡影与 CRT 凸面扭曲正文 + 完成后点开全文）
#[derive(IntoElement)]
pub struct DreamBubble {
    id: ElementId,
    text: SharedString,
    thinking_label: SharedString,
    thought_label: SharedString,
    elapsed_label: Option<SharedString>,
    live: bool,
    expanded: Option<bool>,
    kick: f32,
    kick_x: f32,
    on_toggle: Option<OnClick>,
    on_span: Option<Rc<dyn Fn(Bounds<Pixels>)>>,
}

impl DreamBubble {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            thinking_label: "Thinking".into(),
            thought_label: "Thought".into(),
            elapsed_label: None,
            live: false,
            expanded: None,
            kick: 0.0,
            kick_x: 0.0,
            on_toggle: None,
            on_span: None,
        }
    }

    /// 本地化标签：运行中文案（如 "Thinking"）与完成文案（如 "Thought for 4s"）
    pub fn labels(
        mut self,
        thinking: impl Into<SharedString>,
        thought: impl Into<SharedString>,
    ) -> Self {
        self.thinking_label = thinking.into();
        self.thought_label = thought.into();
        self
    }

    pub fn elapsed(mut self, label: impl Into<SharedString>) -> Self {
        self.elapsed_label = Some(label.into());
        self
    }

    /// 是否正在实时思考中（活跃时展开液态梦泡，结束时自动塌缩收起）
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    /// 受控展开全文状态；不设时由组件内部 keyed state 管理点击展开/收起
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    /// 粒子反向喷射时的反冲强度 [0, 1] 与水平落点 [-1, 1]
    pub fn recoil(mut self, kick: f32, kick_x: f32) -> Self {
        self.kick = kick;
        self.kick_x = kick_x;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    /// 回报活跃梦泡的屏幕外框，供 ParticleDrive 向底部山丘反向泼洒思考粒子
    pub fn on_span(mut self, f: impl Fn(Bounds<Pixels>) + 'static) -> Self {
        self.on_span = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for DreamBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let local_open =
            window.use_keyed_state((self.id.clone(), "dream-open"), cx, |_, _| false);
        let is_open = self.expanded.unwrap_or_else(|| *local_open.read(cx));

        // 实时思考词流速节拍器（180 cps）
        let stream_state =
            window.use_keyed_state((self.id.clone(), "dream-stream"), cx, |_, _| {
                ThinkStream::new()
            });
        let reduced = motion::still(cx);
        let full_text = self.text.clone();
        let (paced_text, has_more) = if self.live {
            let now = Instant::now();
            stream_state.update(cx, |s, _| {
                let (slice, more) = s.step(&full_text, now, reduced);
                (slice.to_string(), more)
            })
        } else {
            (full_text.to_string(), false)
        };
        if self.live && has_more && !reduced {
            motion::request_paced_frame(
                ElementId::from((self.id.clone(), "dream-stream-pace")),
                MK::DREAM_DOTS_FPS,
                window,
                cx,
            );
        }

        // 梦泡开合弹簧：活跃且未展开全文时张开（tier::MODAL，0.12 → 1.0），完成后平滑塌缩
        let show_orb = self.live && !is_open && !paced_text.trim().is_empty();
        let orb_t = motion::spring_value(
            ElementId::from((self.id.clone(), "dream-orb-open")),
            if show_orb { 1.0 } else { 0.0 },
            tier::MODAL,
            window,
            cx,
        );
        let orb_opacity = orb_t.clamp(0.0, 1.0);
        let orb_scale = MK::DREAM_SCALE_MIN + (1.0 - MK::DREAM_SCALE_MIN) * orb_t.max(0.0);

        let local_toggle = local_open.clone();
        let user_toggle = self.on_toggle.clone();
        let header_label = if self.live {
            self.thinking_label.clone()
        } else {
            self.thought_label.clone()
        };
        let header = ThinkingHeader::new(
            ElementId::from((self.id.clone(), "header")),
            header_label,
            self.live,
        )
        .open(is_open)
        .expandable(!self.text.trim().is_empty())
        .when_some(self.elapsed_label.filter(|_| self.live), |h, e| h.elapsed(e))
        .on_toggle(move |ev, window, cx| {
            local_toggle.update(cx, |v, cx| {
                *v = !*v;
                cx.notify();
            });
            if let Some(f) = &user_toggle {
                f(ev, window, cx);
            }
        });

        // 活跃液态梦泡（含 GPU FxMode::DreamBubble + CRT 逐字扭曲 + 蜂蜜光标）
        let orb_el = (orb_opacity > 0.01).then(|| {
            let (preview, clipped) = preview_thinking(&paced_text, 5, 44);
            let dark = is_dark(cx);
            let card_color = ink(c::CARD, cx);
            let honey = ink(c::EXCITE, cx);
            let honey_strong = ink(c::EXCITE_STRONG, cx);
            let sky = ink(c::INFO, cx);
            let fg = ink(c::FOREGROUND, cx);
            let faint = ink(c::FAINT_FOREGROUND, cx);
            let ui_font = typeface::ui(cx);
            let time = if reduced {
                STATIC_PHASE_SECS
            } else {
                motion::request_paced_frame(
                    ElementId::from((self.id.clone(), "dream-fx-pace")),
                    motion::STEP_FPS,
                    window,
                    cx,
                );
                motion::elapsed_secs()
            };
            let active = self.live;
            let kick = self.kick;
            let kick_x = self.kick_x;
            let on_span = self.on_span.clone();

            let line_count = preview.lines().count().max(1) + usize::from(clipped);
            let leading = style::LABEL.line;
            let bubble_h = (line_count as f32 * leading + MK::DREAM_PAD_Y * 2.0 + 12.0) * orb_opacity;

            let paint_orb = canvas(
                move |bounds, _, _| {
                    if let Some(cb) = &on_span {
                        cb(bounds);
                    }
                },
                move |bounds, _, window, cx| {
                    let _ = cx;
                    let bw = f32::from(bounds.size.width);
                    let bh = f32::from(bounds.size.height);
                    if bw <= 4.0 || bh <= 4.0 {
                        return;
                    }
                    let bleed = MK::DREAM_BLEED;
                    let fx_bounds = Bounds::new(
                        point(bounds.origin.x - px(bleed), bounds.origin.y - px(bleed)),
                        size(
                            bounds.size.width + px(bleed * 2.0),
                            bounds.size.height + px(bleed * 2.0),
                        ),
                    );

                    // 1. 液态泡影底：macOS Metal / Windows DX11 走硬件 FxMode::DreamBubble，其余平台退回三层软胶囊
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    {
                        let surf = color_channels(card_color);
                        let hon = color_channels(honey);
                        let sk = color_channels(sky);
                        let dark_strain = (if dark { 1.0 } else { -1.0 }) * 1.15;
                        let colors = [
                            [surf[0], surf[1], surf[2], dark_strain],
                            [hon[0], hon[1], hon[2], kick.clamp(0.0, 1.0)],
                            [sk[0], sk[1], sk[2], kick_x.clamp(-1.0, 1.0)],
                        ];
                        window.paint_fx(
                            fx_bounds,
                            TransformationMatrix::unit(),
                            px(0.0),
                            Fx {
                                mode: FxMode::DreamBubble,
                                phase: 0.0,
                                time,
                                seed: orb_opacity,
                                amount: orb_opacity,
                                colors,
                            },
                            1.0,
                        );
                    }
                    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                    {
                        let _ = (dark, fx_bounds);
                        let cx_p = f32::from(bounds.origin.x) + bw * 0.5;
                        let cy_p = f32::from(bounds.origin.y) + bh * 0.5;
                        for (scale_f, tint, alpha) in [
                            (1.08, honey, 0.16 * orb_opacity),
                            (1.02, sky, 0.20 * orb_opacity),
                            (0.96, card_color, 0.88 * orb_opacity),
                        ] {
                            let w = bw * scale_f;
                            let h = bh * scale_f;
                            let rect = Bounds::new(
                                point(px(cx_p - w * 0.5), px(cy_p - h * 0.5)),
                                size(px(w), px(h)),
                            );
                            paint_quad_smooth(
                                window,
                                rect,
                                Rounding::capsule(),
                                Hsla { a: tint.a * alpha, ..tint },
                                0.0,
                                transparent_black(),
                            );
                        }
                    }

                    // 2. 老式 CRT 凸面穹顶逐字扭曲 + 暖冷色散鬼影 + 5.5pt 蜂蜜闪烁光标
                    let base_size = px(style::LABEL.size);
                    let mut rows: Vec<(usize, bool, Hsla, ShapedLine)> = Vec::new();
                    let mut raw_lines: Vec<(&str, bool)> = Vec::new();
                    if clipped {
                        raw_lines.push(("…", true));
                    }
                    for l in preview.lines() {
                        raw_lines.push((l, false));
                    }
                    let total_lines = raw_lines.len().max(1);
                    let mut max_w = 0.0_f32;
                    for (ri, (raw, is_ell)) in raw_lines.iter().enumerate() {
                        if raw.is_empty() {
                            continue;
                        }
                        let line_col = if *is_ell { faint } else { fg };
                        let run = TextRun {
                            len: raw.len(),
                            font: ui_font.clone(),
                            color: line_col,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window.text_system().shape_line(
                            SharedString::from((*raw).to_string()),
                            base_size,
                            &[run],
                            None,
                        );
                        max_w = max_w.max(f32::from(shaped.width));
                        rows.push((ri, *is_ell, line_col, shaped));
                    }

                    let inner_w = (bw - MK::DREAM_PAD_X * 2.0).max(40.0);
                    let fit_x = if max_w > inner_w {
                        (inner_w / max_w).clamp(0.65, 1.0)
                    } else {
                        1.0
                    };
                    let cx_p = f32::from(bounds.origin.x) + bw * 0.5;
                    let cy_p = f32::from(bounds.origin.y) + bh * 0.5;
                    let half_w = inner_w * 0.5;
                    let half_h = (bh - MK::DREAM_PAD_Y * 2.0).max(16.0) * 0.5;
                    let left_x = cx_p - max_w * fit_x * 0.5;
                    let start_y = cy_p - (total_lines as f32 * leading) * 0.5;
                    let mut cursor_pos: Option<(f32, f32, f32)> = None;

                    for (ri, is_ell, line_col, shaped) in &rows {
                        let base_y = start_y
                            + *ri as f32 * leading
                            + (leading - f32::from(shaped.ascent) - f32::from(shaped.descent))
                                * 0.5
                            + f32::from(shaped.ascent);
                        for srun in &shaped.runs {
                            for glyph in &srun.glyphs {
                                let gx = left_x + f32::from(glyph.position.x) * fit_x;
                                if gx > cx_p + half_w + 6.0 {
                                    continue;
                                }
                                let (wx, wy, r2, bulge) = crt_warp_point(
                                    gx, base_y, cx_p, cy_p, half_w, half_h, time, kick, kick_x,
                                    reduced,
                                );
                                let px_x = cx_p + (wx - cx_p) * orb_scale;
                                let px_y = cy_p + (wy - cy_p) * orb_scale;
                                let g_size =
                                    px((style::LABEL.size * orb_scale * fit_x * bulge).max(2.0));
                                let edge_fade =
                                    (1.0 - (r2 - 0.92).max(0.0) * 0.35).clamp(0.55, 1.0);
                                let alpha = orb_opacity * edge_fade;
                                let origin = point(px(px_x), px(px_y));
                                if glyph.is_emoji {
                                    let _ =
                                        window.paint_emoji(origin, srun.font_id, glyph.id, g_size);
                                } else {
                                    if !*is_ell && r2 > 0.28 && orb_scale > 0.45 {
                                        let shift = (r2 - 0.28).min(0.95) * 1.04 * orb_scale;
                                        let ga = alpha * 0.246;
                                        let _ = window.paint_glyph(
                                            point(px(px_x - shift), px(px_y)),
                                            srun.font_id,
                                            glyph.id,
                                            g_size,
                                            honey_strong.opacity(ga),
                                        );
                                        let _ = window.paint_glyph(
                                            point(px(px_x + shift), px(px_y)),
                                            srun.font_id,
                                            glyph.id,
                                            g_size,
                                            sky.opacity(ga),
                                        );
                                    }
                                    let _ = window.paint_glyph(
                                        origin,
                                        srun.font_id,
                                        glyph.id,
                                        g_size,
                                        line_col.opacity(alpha),
                                    );
                                }
                            }
                        }
                        if !*is_ell {
                            let end_x = (left_x + f32::from(shaped.width) * fit_x + 2.5 * fit_x)
                                .min(cx_p + half_w + 4.0);
                            let (wx, wy, _, bulge) = crt_warp_point(
                                end_x, base_y, cx_p, cy_p, half_w, half_h, time, kick, kick_x,
                                reduced,
                            );
                            cursor_pos = Some((
                                cx_p + (wx - cx_p) * orb_scale,
                                cy_p + (wy - cy_p) * orb_scale,
                                f32::from(shaped.ascent) * orb_scale * fit_x * bulge,
                            ));
                        }
                    }

                    if active && let Some((cur_x, cur_base, asc)) = cursor_pos {
                        let blink = if reduced {
                            0.85
                        } else {
                            0.25 + 0.75 * (0.5 + 0.5 * (time * 6.4).sin())
                        };
                        let cw = (MK::DREAM_CURSOR * orb_scale).max(1.5);
                        let ch = (asc * 1.05).max(3.0);
                        let rect = Bounds::new(
                            point(px(cur_x), px(cur_base - asc * 0.92)),
                            size(px(cw), px(ch)),
                        );
                        window.paint_quad(fill(
                            rect,
                            honey_strong.opacity(blink * orb_opacity * 0.92),
                        ));
                    }
                },
            )
            .w_full()
            .h_n(bubble_h.max(24.0));

            let click_local = local_open.clone();
            let click_user = self.on_toggle.clone();
            div()
                .id(ElementId::from((self.id.clone(), "dream-orb-hit")))
                .w_full()
                .mt_n(tokens::space::_4)
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    click_local.update(cx, |v, cx| {
                        *v = !*v;
                        cx.notify();
                    });
                    if let Some(f) = &click_user {
                        f(ev, window, cx);
                    }
                })
                .child(paint_orb)
        });

        // 展开后的完整思考原文（左挂 1px 发丝竖线 + 次字色）
        let full_body = (is_open && !self.text.trim().is_empty()).then(|| {
            div()
                .w_full()
                .mt_n(tokens::space::_4)
                .ml_n(tokens::space::_12)
                .pl_n(tokens::space::_12)
                .border_l(px(L::HAIRLINE))
                .border_color(skin::hairline_strong(cx))
                .type_style(style::NOTE)
                .muted_fg(cx)
                .child(self.text)
        });

        col_full()
            .items_start()
            .child(header)
            .children(orb_el)
            .children(full_body)
    }
}
