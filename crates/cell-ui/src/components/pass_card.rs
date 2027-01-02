// [INPUT]: 依赖 gpui-kit（div、StatefulInteractiveElement、MouseButton、ClickEvent、Hsla、AnyElement），components::button::OnClick，components::paper（rim · pass_tear · etched），components::pass_band（Swatch · band_tones · breathe · marquee_layer · ring · stamp），components::ticket::Ticket，components::tip::tip，foundation::icons::Icon，foundation::motion（control · spring_value · tier），foundation::palette（CARD · FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · EXCITE · EXCITE_STRONG · SUCCESS · INFO · INVERSE · HOVER），foundation::theme（ink · ink_alpha），foundation::tokens（role::pass_card · role::line · style · icon · space），foundation::weight，primitives::skin（hairline · selected · shadows_at · stat · well），primitives::soft_edge::fade_end，primitives::surface（Look · Rounding · SurfaceExt）。
// [OUTPUT]: 提供 PassCard、PassCue（Idle · Busy · Done · Unread · Ask）、PassStat（单枚 20pt 指标胶囊数据）、PassBee / PassBeeState（底行 6 格蚀刻蜜蜂槽数据）与 PassCard::height。
// [POS]: components 层的侧栏应用通行证卡，照 CellCode gui_kit/pass_card.rs 1:1 移植：收起 38pt ↔ 展开 99pt（tier::GROW 弹簧）、顶部 28pt 同心 5pt 超椭圆色带（空闲去饱和 0.40、忙态 0.24s 斜条纹、20×20 凸起印章、40pt fade_end 标题、悬停序号↔⋯ 切换、内联重命名插槽）、中段三枚等宽 20pt 统计胶囊（迭代数 · Token · 使用次数，带 tooltip）、内撕线（票孔默认填 outer_face = Ticket::face，严格保留 2a269777e 四面明度阶）与底行 6 格三层蚀刻 Icon::Bee 蜂槽（每格 tier::FADE_IN 弹簧点亮 + >6 的 +N 溢出签）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::components::paper;
use crate::components::pass_band::{self, Swatch};
use crate::components::ticket::Ticket;
use crate::components::tip::tip;
use crate::foundation::{
    icons::Icon,
    motion::{self, tier},
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, role::line as L, role::pass_card as PC},
};
use crate::primitives::{dsl::*, skin, soft_edge, surface::Look};

/// 通行证卡的运行线索态
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PassCue {
    #[default]
    Idle,
    Busy,
    Done,
    Unread,
    Ask,
}

/// 一枚 20pt 统计指标胶囊的数据（迭代次数 / 消耗 Token / 使用次数）
#[derive(Clone, Debug)]
pub struct PassStat {
    pub icon: Icon,
    pub value: SharedString,
    pub tooltip: SharedString,
}

impl PassStat {
    pub fn new(
        icon: Icon,
        value: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
    ) -> Self {
        Self {
            icon,
            value: value.into(),
            tooltip: tooltip.into(),
        }
    }
}

/// 底行蜂槽里一只工蜂的状态
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassBeeState {
    Working,
    Waiting,
    Done,
}

/// 底行蜂槽里一只工蜂的条目
#[derive(Clone, Debug)]
pub struct PassBee {
    pub id: SharedString,
    pub label: SharedString,
    pub state: PassBeeState,
}

/// 侧栏通行证卡（CellCode PassCard 1:1 移植）
#[derive(IntoElement)]
pub struct PassCard {
    id: ElementId,
    title: SharedString,
    serial: usize,
    swatch: Swatch,
    stamp_icon: Icon,
    cue: PassCue,
    selected: bool,
    expanded: bool,
    outer_face: Option<Hsla>,
    stats: Option<[PassStat; 3]>,
    bees: Vec<PassBee>,
    bees_tooltip: Option<SharedString>,
    rename_slot: Option<AnyElement>,
    on_click: Option<OnClick>,
    on_menu: Option<OnClick>,
    on_bees_click: Option<OnClick>,
}

impl PassCard {
    /// 收起高 38pt，展开高 99pt
    pub const COLLAPSED: f32 = PC::COLLAPSED;
    pub const EXPANDED: f32 = PC::EXPANDED;

    /// 按弹簧展开进度 progress ∈ [0, 1] 算当前高度
    pub fn height(progress: f32) -> f32 {
        let p = progress.clamp(0.0, 1.0);
        Self::COLLAPSED + (Self::EXPANDED - Self::COLLAPSED) * p
    }

    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            serial: 1,
            swatch: Swatch::apps(),
            stamp_icon: Icon::Apps,
            cue: PassCue::Idle,
            selected: false,
            expanded: false,
            outer_face: None,
            stats: None,
            bees: Vec::new(),
            bees_tooltip: None,
            rename_slot: None,
            on_click: None,
            on_menu: None,
            on_bees_click: None,
        }
    }

    /// 2 位等宽序号（01、02……），悬停时让位给 ⋯ 菜单钮
    pub fn serial(mut self, serial: usize) -> Self {
        self.serial = serial;
        self
    }

    /// 顶色带色卡（默认 Apps 陶土橙）
    pub fn swatch(mut self, swatch: Swatch) -> Self {
        self.swatch = swatch;
        self
    }

    /// 顶色带左侧 20×20 凸起印章字形
    pub fn stamp_icon(mut self, icon: Icon) -> Self {
        self.stamp_icon = icon;
        self
    }

    /// 运行线索态（Idle / Busy / Done / Unread / Ask）
    pub fn cue(mut self, cue: PassCue) -> Self {
        self.cue = cue;
        self
    }

    /// 当前选中态
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// 展开态（38pt → 99pt 弹簧开合）
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// 外层宿主底色（默认取 Ticket::face(cx)，供内撕线半圆票孔填充）
    pub fn outer_face(mut self, face: Hsla) -> Self {
        self.outer_face = Some(face);
        self
    }

    /// 中段三枚等宽 20pt 统计指标胶囊（迭代次数 / Token / 使用次数）
    pub fn stats(mut self, stats: [PassStat; 3]) -> Self {
        self.stats = Some(stats);
        self
    }

    /// 底行六格蜂槽数据（超过 6 只自动在末格显示 +N）
    pub fn bees(mut self, bees: Vec<PassBee>) -> Self {
        self.bees = bees;
        self
    }

    /// 底行蜂槽提示文案
    pub fn bees_tooltip(mut self, label: impl Into<SharedString>) -> Self {
        self.bees_tooltip = Some(label.into());
        self
    }

    /// 内联重命名输入框插槽：提供时替换顶色带标题文字
    pub fn rename_slot(mut self, input: impl IntoElement) -> Self {
        self.rename_slot = Some(input.into_any_element());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    /// 顶色带右端 ⋯ 菜单钮回调
    pub fn on_menu(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(f));
        self
    }

    /// 底行蜂槽点按回调
    pub fn on_bees_click(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_bees_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for PassCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = motion::spring_value(
            ElementId::from((self.id.clone(), "pass-open")),
            if self.expanded { 1.0 } else { 0.0 },
            tier::GROW,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let k = motion::control(self.id.clone(), self.selected, window, cx);
        let busy = self.cue == PassCue::Busy;

        // 内撕线的孔填外票面的底色，看上去是把内卡剜穿
        let outer_face = self.outer_face.unwrap_or_else(|| Ticket::face(cx));
        let card_face = ink(c::CARD, cx);
        let (band_bg, stripe_color, band_fg) =
            pass_band::band_tones(self.swatch, busy, self.selected, cx);

        // ━━━ 1. 顶部 28pt 同心 5pt 超椭圆色带 ━━━
        let band = render_band(
            self.id.clone(),
            self.title,
            self.serial,
            self.stamp_icon,
            self.cue,
            band_bg,
            stripe_color,
            band_fg,
            k.hover,
            self.rename_slot,
            self.on_menu,
            window,
            cx,
        );

        // ━━━ 2. 展开下半张：3 枚等宽 20pt 统计胶囊 + 内撕线 + 6 格蚀刻蜜蜂槽 ━━━
        let lower = (open > 0.01).then(|| {
            let reach = px(PC::PAD + L::FRAME);
            let stats_el = self
                .stats
                .as_ref()
                .map(|s| stat_row(ElementId::from((self.id.clone(), "stats")), s, cx));
            let bees_el = paint_bees(
                ElementId::from((self.id.clone(), "bees")),
                &self.bees,
                self.bees_tooltip,
                self.on_bees_click,
                window,
                cx,
            );
            col()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .opacity(open)
                .pt_n(PC::GAP)
                .when_some(stats_el, |d, r| d.child(r))
                .child(
                    div()
                        .fixed_box()
                        .mx(-reach)
                        .child(paper::pass_tear(outer_face, card_face, cx)),
                )
                .child(bees_el)
        });

        let mut look = Look::new().fill(card_face);
        if k.on > 0.0 {
            look = look.shadows(skin::shadows_at(skin::selected(cx), k.on));
        }

        let on_click = self.on_click;
        let mut root = col_full()
            .id(self.id.clone())
            .relative()
            .h_n(Self::height(open))
            .p_n(PC::PAD + L::FRAME)
            .cursor_pointer();
        if let Some(f) = on_click {
            root = root.on_click(move |ev, window, cx| f(ev, window, cx));
        }

        k.track(root)
            .child(paper::rim(PC::RADIUS, skin::hairline(cx)))
            .child(band)
            .children(lower)
            .squircle_look(PC::RADIUS, look)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_band(
    id: ElementId,
    title: SharedString,
    serial: usize,
    stamp_icon: Icon,
    cue: PassCue,
    band_bg: Hsla,
    stripe_color: Hsla,
    band_fg: Hsla,
    hover: f32,
    rename_slot: Option<AnyElement>,
    on_menu: Option<OnClick>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let busy = cue == PassCue::Busy;
    let marquee = pass_band::marquee_layer(
        ElementId::from((id.clone(), "band-marquee")),
        band_bg,
        stripe_color,
        PC::BAND_RADIUS,
        false,
        busy,
        window,
        cx,
    );
    let stamp = pass_band::stamp(stamp_icon, ink(c::CARD, cx), band_bg, cx);

    let cue_dot = match cue {
        PassCue::Done => Some(pass_band::ring(ink(c::SUCCESS, cx), tokens::space::_6)),
        PassCue::Unread => Some(pass_band::ring(ink(c::INFO, cx), tokens::space::_6)),
        PassCue::Ask => {
            let alpha = pass_band::breathe(cx);
            Some(pass_band::ring(
                ink_alpha(c::EXCITE, alpha, cx),
                tokens::space::_6,
            ))
        }
        PassCue::Idle | PassCue::Busy => None,
    };

    let mid = if let Some(slot) = rename_slot {
        div().grow().child(slot)
    } else {
        div()
            .relative()
            .grow()
            .overflow_hidden()
            .whitespace_nowrap()
            .type_style(style::LABEL_MEDIUM)
            .text_color(band_fg)
            .child(title)
            .child(soft_edge::fade_end(band_bg))
    };

    // 右端 2 位等宽序号，悬停且有菜单回调时平滑切为 ⋯ 按钮
    let show_menu = on_menu.is_some() && hover > 0.35;
    let tail = if show_menu {
        let on_menu = on_menu.clone();
        click_center_sq(ElementId::from((id, "menu-btn")), PC::STAMP)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                if let Some(f) = &on_menu {
                    f(ev, window, cx);
                }
            })
            .child(Icon::More.el(tokens::icon::XS, band_fg))
            .squircle_look(
                PC::STAMP_RADIUS,
                Look::new().hover(ink_alpha(c::INVERSE, 0.18, cx)),
            )
            .into_any_element()
    } else {
        let serial_text = format!("{:02}", serial.min(99));
        hstack(tokens::space::_4)
            .fixed_box()
            .children(cue_dot)
            .child(
                div()
                    .type_style(style::CAPTION_MEDIUM.tabular())
                    .text_color(Hsla {
                        a: band_fg.a * 0.85,
                        ..band_fg
                    })
                    .child(serial_text),
            )
            .into_any_element()
    };

    row_full(tokens::space::_6)
        .relative()
        .fixed_box()
        .h_n(PC::BAND_HEIGHT)
        .px_n(tokens::space::_4)
        .child(marquee)
        .child(stamp)
        .child(mid)
        .child(tail)
}

/// 中段 3 枚等宽 20pt 统计指标胶囊（等宽数字 + 图标 + Tooltip）
fn stat_row(id: impl Into<ElementId>, stats: &[PassStat; 3], cx: &App) -> Div {
    let id = id.into();
    let fg = ink(c::MUTED_FOREGROUND, cx);
    let glyph_color = ink(c::FAINT_FOREGROUND, cx);
    row_full(tokens::space::_4)
        .fixed_box()
        .children(stats.iter().enumerate().map(|(i, s)| {
            let tip_label = s.tooltip.clone();
            center()
                .id(ElementId::from((id.clone(), format!("stat-{i}"))))
                .grow()
                .h_n(PC::STAT_HEIGHT)
                .px_n(tokens::space::_4)
                .gap_n(tokens::space::_4)
                .type_style(style::CAPTION.tabular())
                .text_color(fg)
                .tooltip(tip(tip_label))
                .child(s.icon.el(tokens::icon::XS, glyph_color))
                .child(div().truncate().child(s.value.clone()))
                .squircle_look(PC::STAT_RADIUS, skin::stat(cx))
        }))
}

/// 底行 6 格蚀刻 Icon::Bee 蜂槽（照 CellCode pass_card::paint_bees）：
/// 空槽为三层物理蚀刻凹印；活跃蜂槽经 tier::FADE_IN 逐格弹簧点亮；超过 6 只在末格渲染 +N 溢出签。
fn paint_bees(
    id: ElementId,
    bees: &[PassBee],
    tooltip_label: Option<SharedString>,
    on_click: Option<OnClick>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let slots = PC::BEE_SLOTS as usize;
    let overflow = bees.len().saturating_sub(slots);
    let visible_slots = if overflow > 0 { slots - 1 } else { slots };

    let mut cells: Vec<AnyElement> = Vec::with_capacity(slots);
    for idx in 0..visible_slots {
        let bee = bees.get(idx);
        let lit = motion::spring_value(
            ElementId::from((id.clone(), format!("bee-lit-{idx}"))),
            if bee.is_some() { 1.0 } else { 0.0 },
            tier::FADE_IN,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let cell = if let Some(b) = bee {
            let active_color = match b.state {
                PassBeeState::Working => ink(c::EXCITE_STRONG, cx),
                PassBeeState::Waiting => ink(c::EXCITE, cx),
                PassBeeState::Done => ink(c::SUCCESS, cx),
            };
            let fg = Hsla {
                a: active_color.a * lit.max(0.15),
                ..active_color
            };
            center()
                .id(ElementId::from((id.clone(), format!("bee-slot-{idx}"))))
                .flex_1()
                .h_n(PC::BEE_ROW)
                .tooltip(tip(b.label.clone()))
                .child(Icon::Bee.el(PC::BEE_ICON, fg))
                .into_any_element()
        } else {
            center()
                .flex_1()
                .h_n(PC::BEE_ROW)
                .child(paper::etched(cx, |color| {
                    Icon::Bee.el(PC::BEE_ICON, color).into_any_element()
                }))
                .into_any_element()
        };
        cells.push(cell);
    }

    if overflow > 0 {
        let more_label = format!("+{}", overflow + 1);
        cells.push(
            center()
                .flex_1()
                .h_n(PC::BEE_ROW)
                .type_style(style::CAPTION_MEDIUM.tabular())
                .tone_fg(c::EXCITE_STRONG, cx)
                .child(more_label)
                .squircle_look(PC::STAT_RADIUS, skin::well(cx))
                .into_any_element(),
        );
    }

    let mut strip = row_full(tokens::space::_2)
        .id(id)
        .fixed_box()
        .h_n(PC::BEE_ROW)
        .children(cells);
    if let Some(tip_text) = tooltip_label {
        strip = strip.tooltip(tip(tip_text));
    }
    if let Some(f) = on_click {
        strip = strip
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                f(ev, window, cx);
            });
    }
    strip
}
