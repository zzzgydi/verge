// [INPUT]: 依赖 gpui-kit（div、SharedString、IntoElement、ParentElement、Styled、Window、App、relative），foundation::palette（MUTED_FOREGROUND · FAINT_FOREGROUND · FOREGROUND · WARNING · DESTRUCTIVE），foundation::theme::{ink, ink_alpha}，foundation::tokens::{self, role::maker as MK}，primitives::{dsl, surface::Look}。
// [OUTPUT]: 提供 ratio_tone（按比例分档取色：<0.75 中性、0.75..0.90 警告蜂蜜、≥0.90 危险红）与 Meter（精密 4pt 上下文用量进度条 + 等宽读数签）。
// [POS]: maker/ 的上下文与配额用量仪原语，照 CellCode craft/meter.rs 1:1 移植。挂在 MakerComposer 底沿。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    Tone, palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, role::maker as MK},
};
use crate::primitives::{dsl::*, surface::Look};

/// 用量比例 → 语义色档：<0.75 中性前景、0.75..0.90 警告蜂蜜、≥0.90 危险红
pub fn ratio_tone(ratio: f32) -> Tone {
    if ratio >= 0.90 {
        c::DESTRUCTIVE
    } else if ratio >= 0.75 {
        c::WARNING
    } else {
        c::MUTED_FOREGROUND
    }
}

/// 精密用量条（4pt 轨高 + 按比例变色的圆角实条 + 等宽百分比/Token 读数）
#[derive(IntoElement)]
pub struct Meter {
    ratio: f32,
    label: Option<SharedString>,
    readout: Option<SharedString>,
}

impl Meter {
    pub fn new(ratio: f32) -> Self {
        Self {
            ratio: ratio.clamp(0.0, 1.0),
            label: None,
            readout: None,
        }
    }

    /// 左侧语义标签（如 "Context" / "上下文"）
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// 右侧等宽读数（如 "42% · 84K / 200K"）
    pub fn readout(mut self, readout: impl Into<SharedString>) -> Self {
        self.readout = Some(readout.into());
        self
    }
}

impl RenderOnce for Meter {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = ratio_tone(self.ratio);
        let fill_color = ink(tone, cx);
        let track_color = ink_alpha(c::FOREGROUND, 0.08, cx);
        let track = div()
            .relative()
            .flex_1()
            .min_w_n(tokens::space::_48)
            .h_n(MK::COMPOSER_METER_HEIGHT)
            .child(
                div()
                    .h_full()
                    .w(relative(self.ratio.max(if self.ratio > 0.0 { 0.02 } else { 0.0 })))
                    .round_full()
                    .bg(fill_color),
            )
            .capsule_look(Look::new().fill(track_color).clip());

        row_full(tokens::space::_8)
            .when_some(self.label, |d, lbl| {
                d.child(faint_label(lbl, style::CAPTION, cx).fixed_box())
            })
            .child(track)
            .when_some(self.readout, |d, val| {
                d.child(
                    div()
                        .fixed_box()
                        .type_style(style::CAPTION_MEDIUM.tabular())
                        .text_color(if self.ratio >= 0.75 {
                            fill_color
                        } else {
                            ink(c::FAINT_FOREGROUND, cx)
                        })
                        .child(val),
                )
            })
    }
}
