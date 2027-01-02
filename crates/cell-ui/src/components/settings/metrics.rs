// [INPUT]: 依赖 gpui-kit（Div、FluentBuilder、RenderOnce、SharedString、AnyElement、Hsla、relative）、foundation::{palette, theme::ink, tokens::{corner, style, radius, space}}、primitives::{dsl::*, surface::{Look, Rounding, SurfaceExt}} 与父模块 SettingsTone / non_empty。
// [OUTPUT]: 提供外圆内方分段指标堆叠原语：SettingsMetricSegment、SettingsMetricStack 与 SettingsMetricCard。
// [POS]: components/settings 的用量与配额指标卡切片（对齐 Figma 3122:1207：4px 缝隙、外角 radius::CARD、内角 radius::XS），由 settings/mod.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::{corner, radius, space},
};
use crate::primitives::{
    dsl::*,
    surface::{Look, Rounding, SurfaceExt},
};

use super::{SettingsTone, non_empty};

/// 堆叠位置：决定指标卡的四角圆角（外圆内方）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StackPos {
    #[default]
    Single,
    First,
    Middle,
    Last,
}

impl StackPos {
    fn at(index: usize, len: usize) -> Self {
        match (index, len) {
            (_, 0 | 1) => Self::Single,
            (0, _) => Self::First,
            (i, n) if i + 1 == n => Self::Last,
            _ => Self::Middle,
        }
    }

    fn rounding(self) -> Rounding {
        match self {
            Self::Single => Rounding::squircle(radius::CARD),
            Self::First => Rounding {
                radii: [radius::CARD, radius::CARD, radius::XS, radius::XS],
                smoothing: corner::SMOOTHING,
            },
            Self::Middle => Rounding::squircle(radius::XS),
            Self::Last => Rounding {
                radii: [radius::XS, radius::XS, radius::CARD, radius::CARD],
                smoothing: corner::SMOOTHING,
            },
        }
    }
}

/// 多段分类进度条的单项（存储占比等）
#[derive(Clone, Debug)]
pub struct SettingsMetricSegment {
    /// 占总宽比例 0.0..=1.0
    pub ratio: f32,
    /// 该段填充色（由调用方经 theme::ink 取语义色）
    pub color: Hsla,
}

impl SettingsMetricSegment {
    pub fn new(ratio: f32, color: Hsla) -> Self { Self { ratio, color } }
}

/// 分段圆角指标堆叠（Figma 3122:1207）：4px 缝隙，自动赋予外角 radius::CARD、相邻内角 radius::XS
#[derive(IntoElement, Default)]
pub struct SettingsMetricStack {
    cards: Vec<SettingsMetricCard>,
}

impl SettingsMetricStack {
    pub fn new() -> Self { Self::default() }
    pub fn card(mut self, card: SettingsMetricCard) -> Self { self.cards.push(card); self }
    pub fn cards(mut self, cards: impl IntoIterator<Item = SettingsMetricCard>) -> Self {
        self.cards.extend(cards);
        self
    }
}

impl RenderOnce for SettingsMetricStack {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let len = self.cards.len();
        for (i, card) in self.cards.iter_mut().enumerate() {
            card.stack_pos = StackPos::at(i, len);
        }
        vstack_full(space::_4).children(self.cards)
    }
}

/// 用量与配额指标卡（Figma 3122:1207）：标题 + 提示图标 + 右侧等宽数值 + 胶囊单/多段进度轨 + 底部说明
#[derive(IntoElement)]
pub struct SettingsMetricCard {
    title: SharedString,
    subtitle: Option<SharedString>,
    value: Option<SharedString>,
    info: Option<AnyElement>,
    progress: Option<f32>,
    segments: Vec<SettingsMetricSegment>,
    footer: Option<AnyElement>,
    tone: SettingsTone,
    stack_pos: StackPos,
}

impl SettingsMetricCard {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            value: None,
            info: None,
            progress: None,
            segments: Vec::new(),
            footer: None,
            tone: SettingsTone::Muted,
            stack_pos: StackPos::Single,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self { self.subtitle = Some(subtitle.into()); self }
    pub fn value(mut self, value: impl Into<SharedString>) -> Self { self.value = Some(value.into()); self }
    pub fn info(mut self, el: impl IntoElement) -> Self { self.info = Some(el.into_any_element()); self }
    pub fn progress(mut self, pct: f32) -> Self { self.progress = Some(pct.clamp(0., 100.)); self }
    pub fn segments(mut self, segments: Vec<SettingsMetricSegment>) -> Self { self.segments = segments; self }
    pub fn footer(mut self, el: impl IntoElement) -> Self { self.footer = Some(el.into_any_element()); self }
    pub fn tone(mut self, tone: SettingsTone) -> Self { self.tone = tone; self }

    /// 底部纯文本说明（SM regular muted-foreground）
    pub fn footer_text(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.footer = Some(div().child(text).into_any_element());
        }
        self
    }
}

impl RenderOnce for SettingsMetricCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap_n(space::_16)
            .child(
                grow_col_gap(space::_4)
                    .child(
                        hstack(space::_6)
                            .child(label(self.title, style::TITLE, cx))
                            .when_some(self.info, |d, info| {
                                d.child(row().fixed_box().muted_fg(cx).child(info))
                            }),
                    )
                    .when_some(non_empty(self.subtitle), |d, sub| {
                        d.child(muted_label(sub, style::NOTE, cx))
                    }),
            )
            .when_some(non_empty(self.value), |d, val| {
                d.child(label(val, style::BASE_MEDIUM.tabular(), cx).fixed_box())
            });

        let bar = (self.progress.is_some() || !self.segments.is_empty()).then(|| {
            let track = div().flex().w_full().h_n(space::_12);
            let track = if !self.segments.is_empty() {
                track.children(self.segments.into_iter().filter_map(|seg| {
                    let ratio = seg.ratio.clamp(0., 1.);
                    (ratio > 0.).then(|| div().h_full().w(relative(ratio)).bg(seg.color))
                }))
            } else {
                let ratio = self.progress.unwrap_or(0.).clamp(0., 100.) / 100.;
                track.when(ratio > 0., |d| {
                    d.child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .capsule_look(Look::new().fill(ink(c::PRIMARY, cx))),
                    )
                })
            };
            track.capsule_look(Look::new().fill(self.tone.track_fill(cx)).clip())
        });

        let footer = self
            .footer
            .map(|f| div().type_style(style::NOTE).muted_fg(cx).child(f));

        vstack_full(space::_12)
            .p_n(space::_20)
            .fg(cx)
            .child(header)
            .children(bar)
            .children(footer)
            .surface(self.stack_pos.rounding(), Look::new().fill(self.tone.fill(cx)))
    }
}
